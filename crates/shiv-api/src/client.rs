use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ureq::Agent;

use crate::dto::{
    DownloadFile, DownloadsResponse, ModDto, ShareProfileRequest, ShareProfileResponse,
    SharedProfile, SharedProfileMod, SharedProfilePayload, parse_catalog_reader,
};
use crate::error::ApiError;
use crate::http::{
    encode_segment, get_with_redirects, post_json_with_redirects, shared_api_agent,
    shared_download_agent,
};

const JSON_LIMIT: u64 = 64 * 1024 * 1024;
const PROFILE_JSON_LIMIT: u64 = 2 * 1024 * 1024;
const MAX_SHARED_MODS: usize = 500;
const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Blocking HTTP client for the Deadlock Mods API and artifact downloads.
pub struct Client {
    base: String,
    api: Agent,
}

struct LimitedReader<R> {
    inner: R,
    remaining: u64,
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            return if self.inner.read(&mut probe)? == 0 {
                Ok(0)
            } else {
                Err(io::Error::other(format!(
                    "response exceeds {JSON_LIMIT} byte limit"
                )))
            };
        }
        let max = buf
            .len()
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let n = self.inner.read(&mut buf[..max])?;
        self.remaining -= u64::try_from(n).unwrap_or(u64::MAX);
        Ok(n)
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

impl Client {
    /// Construct a client targeting `base_url`.
    #[must_use]
    pub fn new(base_url: &str) -> Client {
        Client {
            base: base_url.trim_end_matches('/').to_string(),
            api: shared_api_agent(),
        }
    }

    fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, ApiError> {
        let mut resp = get_with_redirects(&self.api, url, &[], None)?;
        if resp.body().content_length().is_some_and(|n| n > JSON_LIMIT) {
            return Err(ApiError::Network(format!(
                "response exceeds {JSON_LIMIT} byte limit"
            )));
        }
        let reader = LimitedReader {
            inner: resp.body_mut().as_reader(),
            remaining: JSON_LIMIT,
        };
        serde_json::from_reader(BufReader::with_capacity(64 * 1024, reader)).map_err(|e| {
            if e.is_io() {
                ApiError::Network(e.to_string())
            } else {
                ApiError::Parse(e.to_string())
            }
        })
    }

    /// The whole catalog (`GET /v2/mods` takes no parameters). Use
    /// [`crate::apply_query`] for search, sort and paging. Rows that fail to
    /// deserialize (missing id/remoteId/name, null in a required field) are skipped
    /// in a single streaming pass without buffering into an intermediate DOM.
    ///
    /// # Errors
    ///
    /// [`ApiError::Http`] when the server answers a non-2xx status,
    /// [`ApiError::Network`] when the transport fails, [`ApiError::Parse`]
    /// when the body is not the JSON shape expected.
    pub fn list_mods(&self) -> Result<Vec<ModDto>, ApiError> {
        let url = format!("{}/v2/mods", self.base);
        let mut resp = get_with_redirects(&self.api, &url, &[], None)?;
        let content_length = resp.body().content_length();
        if content_length.is_some_and(|n| n > JSON_LIMIT) {
            return Err(ApiError::Network(format!(
                "response exceeds {JSON_LIMIT} byte limit"
            )));
        }
        let hint = content_length.map_or(2048, |n| {
            usize::try_from((n / 900).clamp(64, 32_768)).unwrap_or(2048)
        });
        let reader = LimitedReader {
            inner: resp.body_mut().as_reader(),
            remaining: JSON_LIMIT,
        };
        parse_catalog_reader(reader, hint)
    }

    /// Download files for a mod, with URLs exactly as the API returns them
    /// (possibly mirrored).
    ///
    /// # Errors
    ///
    /// [`ApiError::Http`], [`ApiError::Network`] or [`ApiError::Parse`], as
    /// [`Client::list_mods`].
    pub fn downloads(&self, id: &str) -> Result<Vec<DownloadFile>, ApiError> {
        let url = format!("{}/v2/mods/{}/downloads", self.base, encode_segment(id));
        Ok(self.get_json::<DownloadsResponse>(&url)?.downloads)
    }

    /// Fetch a DMM shared profile (`GET /v2/profiles/{id}`).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Parse`] if `id` is empty/malformed, the payload
    /// exceeds bounds, or the schema version is unsupported; [`ApiError::Http`]
    /// or [`ApiError::Network`] on server/transport failures.
    pub fn get_profile(&self, id: &str) -> Result<SharedProfile, ApiError> {
        let trimmed = id.trim();
        if trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed.chars().any(char::is_control)
            || trimmed.contains(['/', '\\', '?'])
        {
            return Err(ApiError::Parse("invalid shared profile code".into()));
        }
        let url = format!("{}/v2/profiles/{}", self.base, encode_segment(trimmed));
        let mut resp = get_with_redirects(&self.api, &url, &[], None)?;
        if resp
            .body()
            .content_length()
            .is_some_and(|n| n > PROFILE_JSON_LIMIT)
        {
            return Err(ApiError::Network(format!(
                "profile response exceeds {PROFILE_JSON_LIMIT} byte limit"
            )));
        }
        let reader = LimitedReader {
            inner: resp.body_mut().as_reader(),
            remaining: PROFILE_JSON_LIMIT,
        };
        let profile: SharedProfile =
            serde_json::from_reader(BufReader::new(reader)).map_err(|e| {
                if e.is_io() {
                    ApiError::Network(e.to_string())
                } else {
                    ApiError::Parse(e.to_string())
                }
            })?;
        if !matches!(profile.version.as_str(), "1" | "2" | "3") {
            return Err(ApiError::Parse(format!(
                "unsupported profile version {}",
                profile.version
            )));
        }
        if profile.payload.mods.len() > MAX_SHARED_MODS {
            return Err(ApiError::Parse(format!(
                "shared profile exceeds {MAX_SHARED_MODS} mod limit"
            )));
        }
        Ok(profile)
    }

    /// Upload a v3 profile snapshot to DMM's public sharing endpoint (`POST /v2/profiles`)
    /// and return its share ID. Uses a constant non-identifying `hardwareId` (`"shiv"`).
    ///
    /// # Errors
    ///
    /// Returns [`ApiError::Parse`] if inputs fail validation or JSON fails,
    /// [`ApiError::Http`] or [`ApiError::Network`] if the request fails or the
    /// API reports `status: "error"`.
    pub fn share_profile(
        &self,
        name: &str,
        mods: Vec<SharedProfileMod>,
        load_order: Vec<String>,
    ) -> Result<String, ApiError> {
        let trimmed = name.trim();
        if trimmed.is_empty() || mods.is_empty() || mods.len() > MAX_SHARED_MODS {
            return Err(ApiError::Parse(
                "profile must have a non-empty name and at least one catalog mod".into(),
            ));
        }
        let req_body = ShareProfileRequest {
            hardware_id: "shiv".to_owned(),
            name: trimmed.to_owned(),
            version: "3".to_owned(),
            profile: SharedProfile {
                version: "3".to_owned(),
                payload: SharedProfilePayload { mods, load_order },
            },
        };
        let bytes = serde_json::to_vec(&req_body).map_err(|e| ApiError::Parse(e.to_string()))?;
        let url = format!("{}/v2/profiles", self.base);
        let mut resp = post_json_with_redirects(&self.api, &url, &bytes)?;
        let reader = LimitedReader {
            inner: resp.body_mut().as_reader(),
            remaining: PROFILE_JSON_LIMIT,
        };
        let answer: ShareProfileResponse = serde_json::from_reader(BufReader::new(reader))
            .map_err(|e| {
                if e.is_io() {
                    ApiError::Network(e.to_string())
                } else {
                    ApiError::Parse(e.to_string())
                }
            })?;
        if answer.status == "success"
            && let Some(id) = answer.id.filter(|s| !s.trim().is_empty())
        {
            return Ok(id);
        }
        Err(ApiError::Network(
            answer
                .error
                .unwrap_or_else(|| "profile sharing failed".to_owned()),
        ))
    }

    /// `Ok(None)` when the server answers 304 for `etag`; otherwise the new
    /// `ETag` (empty if the server sent none) and the raw body.
    ///
    /// # Errors
    ///
    /// [`ApiError::Http`] for a non-2xx answer other than 304,
    /// [`ApiError::Network`] when the transport or body read fails.
    pub fn perf_catalog(&self, etag: Option<&str>) -> Result<Option<(String, Vec<u8>)>, ApiError> {
        let url = format!("{}/v2/perf-catalog", self.base);
        let headers: Vec<(&str, &str)> = etag.map_or_else(Vec::new, |e| vec![("If-None-Match", e)]);
        let mut resp = get_with_redirects(&self.api, &url, &headers, None)?;
        if resp.status().as_u16() == 304 {
            return Ok(None);
        }
        let new_etag = resp
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let body = resp
            .body_mut()
            .with_config()
            .limit(JSON_LIMIT)
            .read_to_vec()
            .map_err(|e| ApiError::Network(e.to_string()))?;
        Ok(Some((new_etag, body)))
    }

    /// Stream `url` to `dest` via `<dest>.part`, renaming on success. The
    /// partial file is removed on any error. `progress(done, total)` is called
    /// after each chunk; `total` is the Content-Length when known.
    ///
    /// # Errors
    ///
    /// As [`Client::fetch_cancellable`]; this variant never returns
    /// [`ApiError::Cancelled`].
    pub fn fetch(
        &self,
        url: &str,
        dest: &Path,
        progress: impl FnMut(u64, Option<u64>),
    ) -> Result<(), ApiError> {
        self.fetch_cancellable(url, dest, &AtomicBool::new(false), progress, None)
    }

    /// A small JSON GET, bounded like the API calls; a download resolver's
    /// answer is one URL.
    ///
    /// # Errors
    ///
    /// [`ApiError::Http`] when the server answers a non-2xx status,
    /// [`ApiError::Network`] when the transport or body read fails.
    pub fn fetch_json_bytes(&self, url: &str) -> Result<Vec<u8>, ApiError> {
        let mut resp = get_with_redirects(&self.api, url, &[], None)?;
        resp.body_mut()
            .with_config()
            .limit(JSON_LIMIT)
            .read_to_vec()
            .map_err(|e| ApiError::Network(e.to_string()))
    }

    /// [`Client::fetch`] that stops with [`ApiError::Cancelled`] once `cancel`
    /// is set. The flag is checked before each chunk; stalled reads time out
    /// after the per-read timeout so a dead socket cannot hang indefinitely.
    /// With `allowed_origins`, every hop of `url` — the first one included —
    /// must stay inside the list; `None` is for mod downloads, which a
    /// registry may host anywhere.
    ///
    /// # Errors
    ///
    /// [`ApiError::Cancelled`] once the flag is seen; [`ApiError::Http`] for
    /// a non-2xx answer; [`ApiError::Network`] for a transport failure or size
    /// overflow; [`ApiError::Io`] when the partial file cannot be written or
    /// renamed; [`ApiError::EmptyDownload`] and [`ApiError::Incomplete`] when
    /// the body contradicts its Content-Length. Any error removes the partial
    /// file.
    pub fn fetch_cancellable(
        &self,
        url: &str,
        dest: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64, Option<u64>),
        allowed_origins: Option<&[String]>,
    ) -> Result<(), ApiError> {
        let part = part_path(dest);
        let result = Self::fetch_to_part(url, &part, cancel, progress, allowed_origins)
            .and_then(|()| fs::rename(&part, dest).map_err(ApiError::from));
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    #[allow(
        clippy::large_stack_arrays,
        reason = "64 KiB read buffer avoids heap allocation"
    )]
    fn fetch_to_part(
        url: &str,
        part: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64, Option<u64>),
        allowed_origins: Option<&[String]>,
    ) -> Result<(), ApiError> {
        let cancelled = || cancel.load(Ordering::Relaxed);
        if cancelled() {
            return Err(ApiError::Cancelled);
        }
        let download = shared_download_agent();
        let mut resp = get_with_redirects(&download, url, &[], allowed_origins)?;
        let total = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if let Some(expected) = total
            && expected > MAX_DOWNLOAD_BYTES
        {
            return Err(ApiError::Network(format!(
                "download exceeds {MAX_DOWNLOAD_BYTES} byte limit ({expected} bytes)"
            )));
        }
        let mut reader = resp.body_mut().as_reader();
        let mut file = BufWriter::with_capacity(256 * 1024, File::create(part)?);
        let mut buf = [0u8; 64 * 1024];
        let mut done: u64 = 0;
        loop {
            if cancelled() {
                return Err(ApiError::Cancelled);
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ApiError::Network(e.to_string())),
            };
            done = done.saturating_add(n as u64);
            if done > MAX_DOWNLOAD_BYTES {
                return Err(ApiError::Network(format!(
                    "download exceeded {MAX_DOWNLOAD_BYTES} byte limit"
                )));
            }
            if let Some(expected) = total
                && done > expected
            {
                return Err(ApiError::Incomplete {
                    received: done,
                    expected,
                });
            }
            file.write_all(&buf[..n])?;
            progress(done, total);
        }
        file.flush()?;
        let file = file
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?;
        file.sync_all()?;
        if done == 0 {
            return Err(ApiError::EmptyDownload);
        }
        match total {
            Some(expected) if expected != done => Err(ApiError::Incomplete {
                received: done,
                expected,
            }),
            _ => Ok(()),
        }
    }
}
