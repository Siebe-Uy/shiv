//! The GitHub releases client that feeds Shiv's self-updater.
//!
//! [`latest_release`] parses the `releases/latest` answer with the
//! transport injected, so the tests stub it; [`release_json`] and
//! [`asset_signature`] are the live transports, their hops pinned to
//! [`API_ORIGIN`] and [`ASSET_ORIGINS`].

use crate::error::ApiError;
#[cfg(not(target_arch = "wasm32"))]
use crate::http::{get_with_redirects, shared_api_agent, shared_download_agent};

/// The repository Shiv's releases are published to.
pub const UPDATES_REPO: &str = "baxter-society/shiv";

/// The minisign public key every release asset must be signed by before the
/// updater applies it.
pub const UPDATE_PUBLIC_KEY: &str = "RWRBFL2rWnh5xRpO+dgNtgShd31XGeGD1EUEqnx4tnsTdjvNmWQvbrhN";

/// The origin the release-metadata call is pinned to.
pub const API_ORIGIN: &str = "https://api.github.com";

/// The origins an asset or its `.minisig` may be fetched from: the link
/// starts on `github.com` and redirects to
/// `release-assets.githubusercontent.com` or
/// `objects.githubusercontent.com`.
pub const ASSET_ORIGINS: &[&str] = &[
    "https://github.com",
    "https://objects.githubusercontent.com",
    "https://release-assets.githubusercontent.com",
];

/// The origin CompLock's GitHub Pages mirror is fetched from.
pub const COMPLOCK_MIRROR_ORIGIN: &str = "https://baxter-society.github.io";

/// Rolling non-app release tag publishing signed Mod Repair assets.
pub const REPAIR_DATA_TAG: &str = "repair-data";

/// A release answer with its asset list stays far under this.
const RELEASE_JSON_LIMIT: u64 = 2 * 1024 * 1024;

/// A `.sha256` file is one `sha256sum` line.
const SIGNATURE_LIMIT: u64 = 1024;

/// More assets than any release ships: a bound on a hostile answer.
const MAX_ASSETS: usize = 64;

pub struct Release {
    /// The tag, for example `v0.6.1`.
    pub tag: String,
    /// The generated release notes (markdown).
    pub notes: String,
    /// The downloadable files of the release.
    pub assets: Vec<ReleaseAsset>,
}

/// Conditional release metadata fetch outcome (`If-None-Match`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseFetch {
    Modified { body: String, etag: Option<String> },
    NotModified,
}

/// Result of checking GitHub's latest release endpoint with optional `ETag` revalidation.
pub enum ReleaseCheck {
    Modified {
        release: Release,
        etag: Option<String>,
    },
    NotModified,
}

impl Release {
    /// The asset named `name`, if the release publishes one.
    #[must_use]
    pub fn asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|asset| asset.name == name)
    }
}

/// One downloadable file of a [`Release`].
pub struct ReleaseAsset {
    /// The file name, for example `Shiv-0.6.1-x86_64.AppImage`.
    pub name: String,
    /// The absolute download URL.
    pub url: String,
}

/// True when `tag` (`vX.Y.Z`, the `v` optional) is strictly newer than
/// `current` (also `X.Y.Z`). A tag that does not parse is never newer:
/// a malformed or pre-release tag cannot nag anyone into updating.
#[must_use]
pub fn tag_is_newer(tag: &str, current: &str) -> bool {
    match (triple(tag), triple(current)) {
        (Some(tag), Some(current)) => tag > current,
        _ => false,
    }
}

/// True when `tag` (`vX.Y.Z`, the `v` optional) is equal to or newer than
/// `minimum` (also `X.Y.Z`). A version that does not parse returns `false`.
#[must_use]
pub fn tag_is_at_least(tag: &str, minimum: &str) -> bool {
    match (triple(tag), triple(minimum)) {
        (Some(tag), Some(minimum)) => tag >= minimum,
        _ => false,
    }
}

/// The `X.Y.Z` of a `vX.Y.Z` (the `v` optional), as a comparable triple.
fn triple(version: &str) -> Option<(u64, u64, u64)> {
    let rest = version.strip_prefix('v').unwrap_or(version);
    let mut parts = rest.split('.');
    let major = number(parts.next()?)?;
    let minor = number(parts.next()?)?;
    let patch = number(parts.next()?)?;
    parts.next().is_none().then_some((major, minor, patch))
}

fn number(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse().ok()
}

/// The latest release; `fetch` receives the API URL and returns the
/// JSON body, so the tests inject a stub.
///
/// # Errors
///
/// [`ApiError::Parse`] when the body is not a release of the expected
/// shape: a JSON object with a `tag_name` string and an `assets` array
/// whose entries carry `name` and `browser_download_url` strings.
pub fn latest_release(
    fetch: impl FnOnce(&str) -> Result<String, ApiError>,
) -> Result<Release, ApiError> {
    let url = format!("{API_ORIGIN}/repos/{UPDATES_REPO}/releases/latest");
    parse_release(&fetch(&url)?)
}

/// The latest release with optional `ETag` (`If-None-Match`) revalidation.
///
/// # Errors
///
/// Propagates fetch failures and [`ApiError::Parse`] when a modified body
/// does not match the expected GitHub release schema.
pub fn latest_release_cached(
    etag: Option<&str>,
    fetch: impl FnOnce(&str, Option<&str>) -> Result<ReleaseFetch, ApiError>,
) -> Result<ReleaseCheck, ApiError> {
    let url = format!("{API_ORIGIN}/repos/{UPDATES_REPO}/releases/latest");
    match fetch(&url, etag)? {
        ReleaseFetch::NotModified => Ok(ReleaseCheck::NotModified),
        ReleaseFetch::Modified { body, etag } => Ok(ReleaseCheck::Modified {
            release: parse_release(&body)?,
            etag,
        }),
    }
}

/// The live `fetch` behind [`latest_release`]: a GET bearing
/// `user_agent` (GitHub refuses requests without one), pinned to
/// [`API_ORIGIN`], the body capped.
///
/// # Errors
///
/// [`ApiError::Http`] for a non-2xx answer; [`ApiError::Network`] for a
/// transport failure or an oversized body; [`ApiError::Parse`] for a
/// non-UTF-8 body.
#[cfg(not(target_arch = "wasm32"))]
pub fn release_json(url: &str, user_agent: &str) -> Result<String, ApiError> {
    pinned_text(
        url,
        &[API_ORIGIN.to_owned()],
        user_agent,
        RELEASE_JSON_LIMIT,
    )
}

/// Conditional GET pinned to [`API_ORIGIN`] sending `If-None-Match` when `etag` is valid.
///
/// # Errors
///
/// [`ApiError::Http`] for non-2xx/304 responses; [`ApiError::Network`] for transport/size limits;
/// [`ApiError::RedirectRefused`] for disallowed origins; [`ApiError::Parse`] for non-UTF-8 bodies.
#[cfg(not(target_arch = "wasm32"))]
pub fn release_json_conditional(
    url: &str,
    user_agent: &str,
    etag: Option<&str>,
) -> Result<ReleaseFetch, ApiError> {
    pinned_conditional_text(
        url,
        &[API_ORIGIN.to_owned()],
        user_agent,
        etag,
        RELEASE_JSON_LIMIT,
    )
}

/// The `.minisig` text of an asset, pinned to [`ASSET_ORIGINS`].
///
/// # Errors
///
/// As [`release_json`].
#[cfg(not(target_arch = "wasm32"))]
pub fn asset_signature(url: &str) -> Result<String, ApiError> {
    pinned_text(url, &asset_origins(), "shiv", SIGNATURE_LIMIT)
}

/// Download a text release asset (such as CompLock's `meta.json` or
/// `pack-data.json`), pinned to [`ASSET_ORIGINS`] on every hop and capped
/// at `limit` bytes.
///
/// # Errors
///
/// [`ApiError::Http`] for a non-2xx answer; [`ApiError::Network`] for a
/// transport failure or a body exceeding `limit`;
/// [`ApiError::RedirectRefused`] when `url` or any redirect target sits
/// outside [`ASSET_ORIGINS`]; [`ApiError::Parse`] when the body is not valid
/// UTF-8.
#[cfg(not(target_arch = "wasm32"))]
pub fn release_asset_text(url: &str, user_agent: &str, limit: u64) -> Result<String, ApiError> {
    pinned_text(url, &asset_origins(), user_agent, limit)
}

/// Download CompLock mirror JSON metadata (`meta.json`, `pack-data.json`, or
/// `enhanced.json`), pinned to [`COMPLOCK_MIRROR_ORIGIN`] on every hop and
/// capped at `limit` bytes.
///
/// # Errors
///
/// [`ApiError::Http`] for a non-2xx answer; [`ApiError::Network`] for a
/// transport failure or a body exceeding `limit`;
/// [`ApiError::RedirectRefused`] when `url` or any redirect target sits
/// outside [`COMPLOCK_MIRROR_ORIGIN`]; [`ApiError::Parse`] when the body is
/// not valid UTF-8.
#[cfg(not(target_arch = "wasm32"))]
pub fn complock_mirror_text(url: &str, user_agent: &str, limit: u64) -> Result<String, ApiError> {
    pinned_text(url, &[COMPLOCK_MIRROR_ORIGIN.to_owned()], user_agent, limit)
}

/// Download URL for `file_name` in the rolling [`REPAIR_DATA_TAG`] release.
#[must_use]
pub fn repair_data_asset_url(file_name: &str) -> String {
    format!("https://github.com/{UPDATES_REPO}/releases/download/{REPAIR_DATA_TAG}/{file_name}")
}

/// Download a binary release asset (such as `vdata-history.bin.lzma2`), pinned
/// to [`ASSET_ORIGINS`] on every hop and capped at `limit` bytes.
///
/// # Errors
///
/// [`ApiError::Http`] for a non-2xx answer; [`ApiError::Network`] for a
/// transport failure or a body exceeding `limit`; [`ApiError::RedirectRefused`]
/// when `url` or any redirect target sits outside [`ASSET_ORIGINS`].
#[cfg(not(target_arch = "wasm32"))]
pub fn release_asset_bytes(url: &str, user_agent: &str, limit: u64) -> Result<Vec<u8>, ApiError> {
    pinned_bytes(url, &asset_origins(), user_agent, limit)
}

fn asset_origins() -> Vec<String> {
    ASSET_ORIGINS
        .iter()
        .map(|origin| (*origin).to_owned())
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn pinned_bytes(
    url: &str,
    origins: &[String],
    user_agent: &str,
    limit: u64,
) -> Result<Vec<u8>, ApiError> {
    let agent = shared_download_agent();
    let mut resp = get_with_redirects(&agent, url, &[("user-agent", user_agent)], Some(origins))?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| ApiError::Network(e.to_string()))
}

#[cfg(not(target_arch = "wasm32"))]
fn pinned_text(
    url: &str,
    origins: &[String],
    user_agent: &str,
    limit: u64,
) -> Result<String, ApiError> {
    let agent = shared_api_agent();
    let mut resp = get_with_redirects(&agent, url, &[("user-agent", user_agent)], Some(origins))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| ApiError::Network(e.to_string()))?;
    String::from_utf8(bytes).map_err(|e| ApiError::Parse(e.utf8_error().to_string()))
}

fn sanitize_header_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty() && !trimmed.chars().any(char::is_control)).then(|| trimmed.to_owned())
}

#[cfg(not(target_arch = "wasm32"))]
fn pinned_conditional_text(
    url: &str,
    origins: &[String],
    user_agent: &str,
    etag: Option<&str>,
    limit: u64,
) -> Result<ReleaseFetch, ApiError> {
    let agent = shared_api_agent();
    let clean_etag = etag.and_then(sanitize_header_token);
    let mut headers = vec![("user-agent", user_agent)];
    if let Some(ref val) = clean_etag {
        headers.push(("if-none-match", val.as_str()));
    }
    let mut resp = match get_with_redirects(&agent, url, &headers, Some(origins)) {
        Ok(resp) => resp,
        Err(ApiError::Http { status: 304, .. }) => return Ok(ReleaseFetch::NotModified),
        Err(err) => return Err(err),
    };
    if resp.status().as_u16() == 304 {
        return Ok(ReleaseFetch::NotModified);
    }
    let next_etag = resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_header_token);
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| ApiError::Network(e.to_string()))?;
    let body = String::from_utf8(bytes).map_err(|e| ApiError::Parse(e.utf8_error().to_string()))?;
    Ok(ReleaseFetch::Modified {
        body,
        etag: next_etag,
    })
}

fn parse_release(json: &str) -> Result<Release, ApiError> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| ApiError::Parse(e.to_string()))?;
    let tag = string_field(&value, "tag_name")?;
    let notes = value
        .get("body")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let assets = value
        .get("assets")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| ApiError::Parse("release carries no assets array".into()))?;
    if assets.len() > MAX_ASSETS {
        return Err(ApiError::Parse(format!(
            "release lists {} assets, more than the bound of {MAX_ASSETS}",
            assets.len()
        )));
    }
    let mut parsed = Vec::new();
    for asset in assets {
        parsed.push(ReleaseAsset {
            name: string_field(asset, "name")?,
            url: string_field(asset, "browser_download_url")?,
        });
    }
    Ok(Release {
        tag,
        notes,
        assets: parsed,
    })
}

fn string_field(value: &serde_json::Value, field: &str) -> Result<String, ApiError> {
    value
        .get(field)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| ApiError::Parse(format!("release field is missing: {field}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    // No `"#` may appear inside: it would close the raw string.
    const RELEASE: &str = r#"{
        "tag_name": "v0.6.1",
        "body": "Features and fixes:\n- one\n- two",
        "assets": [
            {"name": "Shiv-0.6.1-x86_64.AppImage",
             "browser_download_url": "https://github.com/baxter-society/shiv/releases/download/v0.6.1/Shiv-0.6.1-x86_64.AppImage"},
            {"name": "Shiv-0.6.1-x86_64.AppImage.sha256",
             "browser_download_url": "https://github.com/baxter-society/shiv/releases/download/v0.6.1/Shiv-0.6.1-x86_64.AppImage.sha256"}
        ]
    }"#;

    #[test]
    fn a_release_parses_its_tag_notes_and_assets() {
        let release = super::parse_release(RELEASE).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(release.tag, "v0.6.1");
        assert_eq!(release.notes, "Features and fixes:\n- one\n- two");
        let asset = release.asset("Shiv-0.6.1-x86_64.AppImage");
        assert!(asset.is_some_and(|a| a.url.contains("/download/v0.6.1/")));
        assert!(release.asset("Shiv-0.6.1-x86_64.flatpak").is_none());
    }

    #[test]
    fn a_release_without_a_body_has_empty_notes() {
        let json = RELEASE.replace("\"body\": \"Features and fixes:\\n- one\\n- two\",", "");
        let release = super::parse_release(&json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(release.notes, "");
    }

    #[test]
    fn a_release_without_a_tag_name_or_assets_is_refused() {
        assert!(super::parse_release("{}").is_err());
        assert!(super::parse_release(r#"{"tag_name": "v0.6.1"}"#).is_err());
        assert!(super::parse_release("not json").is_err());
    }

    #[test]
    fn latest_release_hands_the_fetch_the_pinned_url() {
        let mut seen = String::new();
        let release = super::latest_release(|url| {
            seen = url.to_owned();
            Ok(RELEASE.to_owned())
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            seen,
            "https://api.github.com/repos/baxter-society/shiv/releases/latest"
        );
        assert_eq!(release.tag, "v0.6.1");
    }

    #[test]
    fn tag_is_newer_compares_versions_not_strings() {
        assert!(tag_is_newer("v0.10.0", "0.9.9"));
        assert!(!tag_is_newer("v0.9.10", "0.10.0"));
        assert!(tag_is_newer("0.6.1", "v0.6.0"));
        assert!(!tag_is_newer("v0.6.0", "0.6.0"));
        assert!(!tag_is_newer("v0.5.9", "0.6.0"));
    }

    #[test]
    fn a_tag_that_does_not_parse_is_never_newer() {
        assert!(!tag_is_newer("v0.6.1-rc1", "0.6.0"));
        assert!(!tag_is_newer("complock-data", "0.6.1"));
        assert!(!tag_is_newer("complock-data", "0.0.0"));
        assert!(!tag_is_newer("repair-data", "0.6.0"));
        assert!(!tag_is_newer("latest", "0.6.0"));
        assert!(!tag_is_newer("", "0.6.0"));
        assert!(!tag_is_newer("v0.6.1", "dev"));
        assert!(!tag_is_newer("v0.6.1.2", "0.6.0"));
    }

    #[test]
    fn tag_is_at_least_checks_inclusive_semver_order() {
        assert!(tag_is_at_least("v0.7.0", "0.7.0"));
        assert!(tag_is_at_least("0.7.0", "v0.7.0"));
        assert!(tag_is_at_least("v0.10.0", "0.9.9"));
        assert!(!tag_is_at_least("v0.6.1", "0.7.0"));
        assert!(!tag_is_at_least("complock-data", "0.7.0"));
        assert!(!tag_is_at_least("v0.7.0-rc1", "0.7.0"));
        assert!(!tag_is_at_least("v0.7.0", ""));
    }

    #[test]
    fn release_asset_text_and_pinned_text_enforce_origins_redirects_and_size_caps() {
        let err = release_asset_text("https://evil.example/meta.json", "shiv", 1024).unwrap_err();
        assert!(matches!(err, ApiError::RedirectRefused(_)), "{err:?}");
        assert!(!err.to_string().contains("could not parse"), "{err}");

        let mirror_http_err = complock_mirror_text(
            "http://baxter-society.github.io/complock/enhanced.json",
            "shiv",
            1024,
        )
        .unwrap_err();
        assert!(
            matches!(mirror_http_err, ApiError::RedirectRefused(_)),
            "{mirror_http_err:?}"
        );
        let mirror_userinfo_err = complock_mirror_text(
            "https://baxter-society.github.io@evil.example/complock/meta.json",
            "shiv",
            1024,
        )
        .unwrap_err();
        assert!(
            matches!(mirror_userinfo_err, ApiError::RedirectRefused(_)),
            "{mirror_userinfo_err:?}"
        );
        let mirror_evil_err =
            complock_mirror_text("https://evil.example/enhanced.json", "shiv", 1024).unwrap_err();
        assert!(
            matches!(mirror_evil_err, ApiError::RedirectRefused(_)),
            "{mirror_evil_err:?}"
        );

        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub");
        let origin = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok(req) = server.recv() else { return };
                let resp = match req.url() {
                    "/ok" => tiny_http::Response::from_string("hello").with_status_code(200),
                    "/big" => {
                        tiny_http::Response::from_string("0123456789abcdef").with_status_code(200)
                    }
                    "/redirect-evil" => tiny_http::Response::from_string("")
                        .with_status_code(302)
                        .with_header(
                            tiny_http::Header::from_bytes("Location", "https://evil.example/x")
                                .unwrap(),
                        ),
                    _ => tiny_http::Response::from_string("").with_status_code(404),
                };
                let _ = req.respond(resp);
            }
        });
        let origins = vec![origin.clone()];

        let ok = pinned_text(&format!("{origin}/ok"), &origins, "shiv", 16)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ok, "hello");

        let too_big = pinned_text(&format!("{origin}/big"), &origins, "shiv", 8).unwrap_err();
        assert!(matches!(too_big, ApiError::Network(_)), "{too_big:?}");

        let cross_origin =
            pinned_text(&format!("{origin}/redirect-evil"), &origins, "shiv", 16).unwrap_err();
        assert!(
            matches!(cross_origin, ApiError::RedirectRefused(_)),
            "{cross_origin:?}"
        );
        assert!(
            !cross_origin.to_string().contains("could not parse"),
            "{cross_origin}"
        );
    }

    #[test]
    fn latest_release_cached_handles_not_modified_and_etag_forwarding() {
        let mut seen_etag = None;
        let check = latest_release_cached(Some("\"abc\""), |_, etag| {
            seen_etag = etag.map(str::to_owned);
            Ok(ReleaseFetch::NotModified)
        })
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(seen_etag.as_deref(), Some("\"abc\""));
        assert!(matches!(check, ReleaseCheck::NotModified));

        let modified = latest_release_cached(None, |_, _| {
            Ok(ReleaseFetch::Modified {
                body: RELEASE.to_owned(),
                etag: Some("\"def\"".to_owned()),
            })
        })
        .unwrap_or_else(|e| panic!("{e}"));
        match modified {
            ReleaseCheck::Modified { release, etag } => {
                assert_eq!(release.tag, "v0.6.1");
                assert_eq!(etag.as_deref(), Some("\"def\""));
            }
            ReleaseCheck::NotModified => panic!("expected modified"),
        }
    }

    #[test]
    fn asset_origins_allow_exact_github_release_hosts_and_refuse_others() {
        let origins = asset_origins();
        for allowed in [
            "https://github.com/baxter-society/shiv/releases/download/v0.11.2/Shiv-0.11.2-x64-portable.exe",
            "https://github.com/baxter-society/shiv/releases/download/v0.11.2/Shiv-0.11.2-x64-portable.exe.sha256",
            "https://objects.githubusercontent.com/github-production-release-asset-2e65be/asset",
            "https://release-assets.githubusercontent.com/github-production-release-asset/1458007301/abc",
        ] {
            assert!(
                crate::native::origin_allowed(allowed, &origins),
                "expected allowed: {allowed}"
            );
        }
        for refused in [
            "http://github.com/baxter-society/shiv/releases/download/v0.11.2/a.exe",
            "http://release-assets.githubusercontent.com/a",
            "http://objects.githubusercontent.com/a",
            "https://raw.githubusercontent.com/baxter-society/shiv/main/a",
            "https://evil-release-assets.githubusercontent.com/a",
            "https://release-assets.githubusercontent.com.evil.example/a",
            "https://release-assets.githubusercontent.com@evil.example/a",
            "https://evil.example/release-assets.githubusercontent.com/a",
        ] {
            assert!(
                !crate::native::origin_allowed(refused, &origins),
                "expected refused: {refused}"
            );
        }
    }

    #[test]
    fn repair_data_asset_url_is_pinned_to_asset_origins() {
        let url = repair_data_asset_url("vdata-history.bin.lzma2");
        assert_eq!(
            url,
            "https://github.com/baxter-society/shiv/releases/download/repair-data/vdata-history.bin.lzma2"
        );
        assert!(crate::native::origin_allowed(&url, &asset_origins()));
    }

    #[test]
    fn release_asset_bytes_enforces_origin_and_size_caps() {
        let err = release_asset_bytes(
            "https://evil.example/baxter-society/shiv/releases/download/repair-data/vdata-history.bin.lzma2",
            "shiv",
            1024,
        )
        .unwrap_err();
        assert!(matches!(err, ApiError::RedirectRefused(_)), "{err:?}");

        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub");
        let origin = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        std::thread::spawn(move || {
            for _ in 0..2 {
                let Ok(req) = server.recv() else { return };
                let resp = match req.url() {
                    "/ok.bin" => {
                        tiny_http::Response::from_data(vec![1u8, 2, 3, 4]).with_status_code(200)
                    }
                    "/big.bin" => {
                        tiny_http::Response::from_data(vec![7u8; 32]).with_status_code(200)
                    }
                    _ => tiny_http::Response::from_string("").with_status_code(404),
                };
                let _ = req.respond(resp);
            }
        });
        let origins = vec![origin.clone()];

        let ok = pinned_bytes(&format!("{origin}/ok.bin"), &origins, "shiv", 16)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ok, vec![1u8, 2, 3, 4]);

        let too_big = pinned_bytes(&format!("{origin}/big.bin"), &origins, "shiv", 8).unwrap_err();
        assert!(matches!(too_big, ApiError::Network(_)), "{too_big:?}");
    }
}
