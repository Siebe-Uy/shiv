//! Mod registries the user added: native `dmm-source` catalogs beside the
//! built-in one. A registry's identity is the origin of its descriptor URL
//! plus its declared `sourceId`, so the same source cannot be added twice
//! under another URL and a moved registry asks for a fresh review.
//!
//! A mod installed from a registry gets the sidecar id
//! `src-<encoded source>-<encoded listing>` and the release's `contentRevision`
//! as its version, so the Installed screen's existing update machinery recognises
//! a newer revision exactly like a catalog date.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};

use md5::Md5;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::addons;
use crate::game::GamePaths;
use crate::install::{self, InstallError};
use crate::sidecar::{self, Sidecar};

pub const ID_PREFIX: &str = "src-";

/// A sidecar id component as the filesystem accepts it: bytes outside
/// `[A-Za-z0-9_]` become `_xx` (two hex digits), `_` itself `__`. The
/// encoding is reversible, so a mod id maps back to its source and
/// listing, and a registry id can never escape `.shiv` or collide with a
/// plain catalog id.
fn encode_id_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => out.push(char::from(byte)),
            b'_' => out.push_str("__"),
            _ => {
                let _ = write!(out, "_{byte:02x}");
            }
        }
    }
    out
}

fn decode_id_component(encoded: &str) -> Option<String> {
    let bytes = encoded.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'_' {
            match (bytes.get(i + 1), bytes.get(i + 2)) {
                (Some(b'_'), _) => {
                    out.push(b'_');
                    i += 2;
                }
                (Some(_), Some(_)) => {
                    let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
                    out.push(u8::from_str_radix(hex, 16).ok()?);
                    i += 3;
                }
                _ => return None,
            }
        } else if bytes[i].is_ascii_alphanumeric() {
            out.push(bytes[i]);
            i += 1;
        } else {
            return None;
        }
    }
    String::from_utf8(out).ok()
}

#[derive(Debug, thiserror::Error)]
pub enum RegistryError {
    #[error("{0}")]
    Refused(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not read the source list: {0}")]
    Parse(#[source] serde_json::Error),
    #[error(transparent)]
    Install(Box<InstallError>),
    #[error(transparent)]
    Sidecar(Box<sidecar::SidecarError>),
}

impl From<InstallError> for RegistryError {
    fn from(err: InstallError) -> Self {
        Self::Install(Box::new(err))
    }
}

impl From<sidecar::SidecarError> for RegistryError {
    fn from(err: sidecar::SidecarError) -> Self {
        Self::Sidecar(Box::new(err))
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<RegistryError>() <= 40);

const fn default_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedSource {
    pub descriptor_url: String,
    pub origin: String,
    pub source_id: String,
    pub name: String,
    /// The origins the reviewed descriptor declared, kept with the saved
    /// source so an install can check a resolver's answer against exactly
    /// what the user reviewed. Empty for a source saved before origins were
    /// recorded (Shiv 0.2.0 and older): such a list still loads, and a
    /// re-review replaces the entry (see [`Registry::add`]).
    #[serde(default)]
    pub api_origins: Vec<String>,
    #[serde(default)]
    pub download_origins: Vec<String>,
    /// Whether Shiv fetches and lists mods from this registry. Defaults to `true`
    /// for entries saved before toggles existed.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

impl AddedSource {
    /// Saved before Shiv recorded the reviewed origins (0.2.0 and older):
    /// reviewing the same source again replaces it instead of being refused.
    #[must_use]
    pub fn predates_origins(&self) -> bool {
        self.api_origins.is_empty() && self.download_origins.is_empty()
    }

    #[must_use]
    pub fn api_origins(&self) -> Vec<String> {
        self.api_origins.clone()
    }

    #[must_use]
    pub fn download_origins(&self) -> Vec<String> {
        self.download_origins.clone()
    }

    #[must_use]
    pub fn mod_id_of(&self, listing_id: &str) -> String {
        format!(
            "{ID_PREFIX}{}-{}",
            encode_id_component(&self.source_id),
            encode_id_component(listing_id)
        )
    }
}

/// Differences between a saved [`AddedSource`] and a freshly fetched live descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDescriptorUpdate {
    pub origin: String,
    pub source_id: String,
    pub descriptor_url: String,
    pub previous_name: String,
    pub next_name: String,
    pub previous_api_origins: Vec<String>,
    pub next_api_origins: Vec<String>,
    pub previous_download_origins: Vec<String>,
    pub next_download_origins: Vec<String>,
    /// Newly declared API origins not present in the reviewed saved entry.
    pub added_api_origins: Vec<String>,
    /// Newly declared download origins not present in the reviewed saved entry.
    pub added_download_origins: Vec<String>,
}

impl SourceDescriptorUpdate {
    /// True when the live descriptor requests any origin the user has not yet reviewed.
    #[must_use]
    pub fn expands_trust(&self) -> bool {
        !self.added_api_origins.is_empty() || !self.added_download_origins.is_empty()
    }

    /// Combined deduplicated list of newly requested origins across API and download lists.
    #[must_use]
    pub fn added_origins(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for o in self
            .added_download_origins
            .iter()
            .chain(self.added_api_origins.iter())
        {
            if !out
                .iter()
                .any(|existing: &&str| existing.eq_ignore_ascii_case(o))
            {
                out.push(o.as_str());
            }
        }
        out
    }

    /// Combined deduplicated list of previously reviewed origins.
    #[must_use]
    pub fn previous_origins(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for o in self
            .previous_download_origins
            .iter()
            .chain(self.previous_api_origins.iter())
        {
            if !out
                .iter()
                .any(|existing: &&str| existing.eq_ignore_ascii_case(o))
            {
                out.push(o.as_str());
            }
        }
        out
    }
}

fn newly_added_origins(previous: &[String], next: &[String]) -> Vec<String> {
    let mut added = Vec::new();
    for cand in next {
        let known = previous.iter().any(|p| p.eq_ignore_ascii_case(cand));
        let seen = added.iter().any(|a: &String| a.eq_ignore_ascii_case(cand));
        if !known && !seen {
            added.push(cand.clone());
        }
    }
    added
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    path: PathBuf,
    sources: Vec<AddedSource>,
}

impl Registry {
    /// The reviewed sources, or an empty registry when none are saved yet.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Parse`] when the saved list is not the JSON shape
    /// expected; [`RegistryError::Io`] when it cannot be read.
    pub fn load(paths: &GamePaths) -> Result<Self, RegistryError> {
        let path = paths.root.join("shiv-sources.json");
        let sources = match fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice::<Vec<AddedSource>>(&bytes).map_err(RegistryError::Parse)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(source) => return Err(RegistryError::Io { path, source }),
        };
        Ok(Self { path, sources })
    }

    #[must_use]
    pub fn sources(&self) -> &[AddedSource] {
        &self.sources
    }

    #[must_use]
    pub fn find(&self, origin: &str, source_id: &str) -> Option<&AddedSource> {
        self.sources
            .iter()
            .find(|s| s.origin == origin && s.source_id == source_id)
    }

    #[must_use]
    pub fn by_mod_id(&self, mod_id: &str) -> Option<&AddedSource> {
        let (source_id, _) = split_mod_id(mod_id)?;
        self.sources.iter().find(|s| s.source_id == source_id)
    }

    /// Remember a reviewed source. The origin of its descriptor plus the
    /// declared `sourceId` is its identity: the same pair twice is a
    /// duplicate, whatever URL it was reviewed from — except over an entry
    /// saved before origins were recorded, which the new review replaces.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Refused`] naming the existing entry when the pair is
    /// already added; [`RegistryError::Io`] when the list cannot be saved.
    pub fn add(&mut self, source: AddedSource) -> Result<(), RegistryError> {
        if let Some(existing) = self.find(&source.origin, &source.source_id)
            && !existing.predates_origins()
        {
            return Err(RegistryError::Refused(format!(
                "{} is already added from {}",
                existing.name, existing.descriptor_url
            )));
        }
        self.sources
            .retain(|s| !(s.origin == source.origin && s.source_id == source.source_id));
        self.sources.push(source);
        self.sort_sources();
        self.save()
    }

    /// Compare a saved source against a freshly fetched live descriptor without
    /// mutating state. Returns `None` when the source is unknown or unchanged.
    #[must_use]
    pub fn inspect_descriptor_update(
        &self,
        origin: &str,
        source_id: &str,
        name: &str,
        api_origins: &[String],
        download_origins: &[String],
    ) -> Option<SourceDescriptorUpdate> {
        let existing = self.find(origin, source_id)?;
        let changed = existing.name != name
            || existing.api_origins != api_origins
            || existing.download_origins != download_origins;
        if !changed {
            return None;
        }
        Some(SourceDescriptorUpdate {
            origin: existing.origin.clone(),
            source_id: existing.source_id.clone(),
            descriptor_url: existing.descriptor_url.clone(),
            previous_name: existing.name.clone(),
            next_name: name.to_owned(),
            previous_api_origins: existing.api_origins.clone(),
            next_api_origins: api_origins.to_vec(),
            previous_download_origins: existing.download_origins.clone(),
            next_download_origins: download_origins.to_vec(),
            added_api_origins: newly_added_origins(&existing.api_origins, api_origins),
            added_download_origins: newly_added_origins(
                &existing.download_origins,
                download_origins,
            ),
        })
    }

    /// Apply safe, non-trust-expanding updates (display name edits or origin
    /// narrowing) automatically; when the live descriptor requests any new
    /// unreviewed origin, leave the saved source untouched on disk and return
    /// `Ok(Some(update))` for explicit user review.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Io`] or [`RegistryError::Parse`] when saving a safe update fails.
    pub fn sync_safe_descriptor(
        &mut self,
        origin: &str,
        source_id: &str,
        name: &str,
        api_origins: &[String],
        download_origins: &[String],
    ) -> Result<Option<SourceDescriptorUpdate>, RegistryError> {
        let Some(update) =
            self.inspect_descriptor_update(origin, source_id, name, api_origins, download_origins)
        else {
            return Ok(None);
        };
        if update.expands_trust() {
            return Ok(Some(update));
        }
        let _ = self.approve_descriptor_update(&update)?;
        Ok(None)
    }

    /// Persist a user-reviewed [`SourceDescriptorUpdate`] (name and declared origins).
    ///
    /// Returns `true` when the saved entry was updated.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Io`] or [`RegistryError::Parse`] when saving fails.
    pub fn approve_descriptor_update(
        &mut self,
        update: &SourceDescriptorUpdate,
    ) -> Result<bool, RegistryError> {
        let Some(source) = self
            .sources
            .iter_mut()
            .find(|s| s.origin == update.origin && s.source_id == update.source_id)
        else {
            return Ok(false);
        };
        let name_changed = source.name != update.next_name;
        let origins_changed = source.api_origins != update.next_api_origins
            || source.download_origins != update.next_download_origins;
        if !name_changed && !origins_changed {
            return Ok(false);
        }
        source.name.clone_from(&update.next_name);
        source.api_origins.clone_from(&update.next_api_origins);
        source
            .download_origins
            .clone_from(&update.next_download_origins);
        if name_changed {
            self.sort_sources();
        }
        self.save()?;
        Ok(true)
    }

    fn sort_sources(&mut self) {
        self.sources.sort_by(|a, b| {
            a.name
                .bytes()
                .map(|b| b.to_ascii_lowercase())
                .cmp(b.name.bytes().map(|b| b.to_ascii_lowercase()))
        });
    }

    /// Forget a reviewed source; removing one that is not there succeeds.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Io`] when the list cannot be saved.
    pub fn remove(&mut self, origin: &str, source_id: &str) -> Result<(), RegistryError> {
        let before = self.sources.len();
        self.sources
            .retain(|s| !(s.origin == origin && s.source_id == source_id));
        if self.sources.len() == before {
            return Ok(());
        }
        self.save()
    }

    /// Enable or disable a saved source without removing it.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Io`] or [`RegistryError::Parse`] when saving fails.
    pub fn set_enabled(
        &mut self,
        origin: &str,
        source_id: &str,
        enabled: bool,
    ) -> Result<(), RegistryError> {
        let Some(source) = self
            .sources
            .iter_mut()
            .find(|s| s.origin == origin && s.source_id == source_id)
        else {
            return Ok(());
        };
        if source.enabled == enabled {
            return Ok(());
        }
        source.enabled = enabled;
        self.save()
    }

    /// Apply a batch of `(origin, source_id, enabled)` states to matching saved
    /// sources, saving once when any state changed.
    ///
    /// # Errors
    ///
    /// [`RegistryError::Io`] or [`RegistryError::Parse`] when saving fails.
    pub fn apply_enabled(
        &mut self,
        states: &[(String, String, bool)],
    ) -> Result<(), RegistryError> {
        let mut changed = false;
        for (origin, source_id, enabled) in states {
            if let Some(source) = self
                .sources
                .iter_mut()
                .find(|s| s.origin == *origin && s.source_id == *source_id)
                && source.enabled != *enabled
            {
                source.enabled = *enabled;
                changed = true;
            }
        }
        if !changed {
            return Ok(());
        }
        self.save()
    }

    fn save(&self) -> Result<(), RegistryError> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(|source| RegistryError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
        }
        let json = serde_json::to_vec_pretty(&self.sources).map_err(RegistryError::Parse)?;
        crate::fs_util::write_atomic(&self.path, &json).map_err(|source| RegistryError::Io {
            path: self.path.clone(),
            source,
        })
    }
}

/// The source a registry mod id names: `src-<encoded source>-<encoded
/// listing>` splits into its parts; anything else is not a registry mod.
#[must_use]
pub fn split_mod_id(mod_id: &str) -> Option<(String, String)> {
    let body = mod_id.strip_prefix(ID_PREFIX)?;
    let (source, listing) = body.split_once('-')?;
    let source = decode_id_component(source)?;
    let listing = decode_id_component(listing)?;
    Some((source, listing))
}

/// Whether `installed` predates `current`: a registry records opaque
/// content revisions, so any difference is an update. A sidecar without a
/// version predates the registry and updates too.
#[must_use]
pub fn revision_is_newer(installed: Option<&str>, current: &str) -> bool {
    installed.is_none_or(|old| old != current)
}

/// Whether a download's bytes were checked against a published checksum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadTrust {
    /// A published checksum matched the bytes.
    Verified,
    /// Nothing was published to check. The bytes are installed anyway.
    Unverified,
}

/// Check `downloaded` against the checksums a catalog or registry published.
///
/// A SHA-256, an MD5, or both must match, or the file is deleted and the
/// download is refused. No checksum at all is [`DownloadTrust::Unverified`].
/// The file stays, and the caller shows that it was not checked.
///
/// # Errors
///
/// [`RegistryError::Refused`] when a published checksum does not match —
/// the download is deleted then; [`RegistryError::Io`] when it cannot be read.
pub fn check_download(
    downloaded: &Path,
    published_sha256: Option<&str>,
    published_md5: Option<&str>,
) -> Result<DownloadTrust, RegistryError> {
    let sha = published(published_sha256);
    let md5 = published(published_md5);
    if sha.is_none() && md5.is_none() {
        return Ok(DownloadTrust::Unverified);
    }
    let (actual_sha, actual_md5) = stream_digests(downloaded, sha.is_some(), md5.is_some())?;
    if let Some(expected) = sha
        && !actual_sha.eq_ignore_ascii_case(expected)
    {
        fs::remove_file(downloaded).ok();
        return Err(RegistryError::Refused(
            "the download does not match the checksum the registry published".into(),
        ));
    }
    if let Some(expected) = md5
        && !actual_md5.eq_ignore_ascii_case(expected)
    {
        fs::remove_file(downloaded).ok();
        return Err(RegistryError::Refused(
            "the download does not match the checksum published for it".into(),
        ));
    }
    Ok(DownloadTrust::Verified)
}

fn published(checksum: Option<&str>) -> Option<&str> {
    checksum.map(str::trim).filter(|text| !text.is_empty())
}

fn stream_digests(
    path: &Path,
    want_sha256: bool,
    want_md5: bool,
) -> Result<(String, String), RegistryError> {
    use std::io::Read as _;
    let io_err = |source| RegistryError::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut file = fs::File::open(path).map_err(io_err)?;
    let mut sha = want_sha256.then(Sha256::new);
    let mut md5 = want_md5.then(Md5::new);
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(io_err)?;
        if n == 0 {
            break;
        }
        let chunk = &buf[..n];
        if let Some(h) = &mut sha {
            h.update(chunk);
        }
        if let Some(h) = &mut md5 {
            h.update(chunk);
        }
    }
    let sha_hex = sha.map_or_else(String::new, |h| crate::hex_lower(&h.finalize()));
    let md5_hex = md5.map_or_else(String::new, |h| crate::hex_lower(&h.finalize()));
    Ok((sha_hex, md5_hex))
}

/// Where a downloaded registry artifact waits for its SHA-256 check: a
/// published checksum the bytes must match, or the download is deleted
/// and refused. `None` published means this function has nothing to check.
/// Installs use [`check_download`], which reports that case as
/// [`DownloadTrust::Unverified`].
///
/// # Errors
///
/// [`RegistryError::Refused`] when the bytes do not match the published
/// checksum — the download is deleted then; [`RegistryError::Io`] when it
/// cannot be read.
pub fn verify_download(
    downloaded: &Path,
    published_sha256: Option<&str>,
) -> Result<(), RegistryError> {
    let Some(expected) = published(published_sha256) else {
        return Ok(());
    };
    let (actual, _) = stream_digests(downloaded, true, false)?;
    if !actual.eq_ignore_ascii_case(expected) {
        fs::remove_file(downloaded).ok();
        return Err(RegistryError::Refused(
            "the download does not match the checksum the registry published".into(),
        ));
    }
    Ok(())
}

/// Install the downloaded artifact of a registry listing's current release:
/// the sidecar id names the listing, the version records the content
/// revision, and the file name the download came under becomes the
/// `source`, so a hand-pulled copy of the same release is recognised as
/// the same mod.
///
/// # Errors
///
/// [`RegistryError::Install`] carrying the install failures (a running
/// game, a full addons folder, an unreadable archive); [`RegistryError::Io`]
/// when the sidecar cannot be recorded.
#[allow(
    clippy::too_many_arguments,
    reason = "bundles the registry install inputs into one explicit call"
)]
pub fn install_registry_mod(
    paths: &GamePaths,
    source: &AddedSource,
    listing_id: &str,
    listing_title: &str,
    content_revision: &str,
    version_label: Option<&str>,
    thumbnail_url: Option<&str>,
    nsfw: bool,
    artifact_file_name: &str,
    downloaded: &Path,
    enabled: bool,
    permit: install::InstallPermit<'_>,
) -> Result<Sidecar, RegistryError> {
    let meta = install::ModMeta {
        mod_id: source.mod_id_of(listing_id),
        name: listing_title.to_owned(),
        version: Some(content_revision.to_owned()),
        version_label: version_label.map(str::to_owned),
        thumbnail_url: thumbnail_url.map(str::to_owned),
        nsfw,
        hero: None,
        category: Some("registry".to_owned()),
    };
    let sc = install::install_with(
        downloaded,
        meta,
        paths,
        || crate::game::running_at(&paths.root),
        permit,
    )?;
    if !enabled {
        disable_by_id(paths, &sc.mod_id)?;
    }
    let mut with_source = sc.clone();
    with_source.source = Some(artifact_file_name.to_owned());
    sidecar::write(&paths.addons, &with_source)?;
    Ok(with_source)
}

fn disable_by_id(paths: &GamePaths, mod_id: &str) -> Result<(), RegistryError> {
    let mods = sidecar::group(&paths.addons);
    let Some(installed) = mods
        .iter()
        .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == mod_id))
    else {
        return Ok(());
    };
    for vpk in &installed.vpks {
        addons::set_enabled(vpk, false).map_err(|e| RegistryError::Refused(e.to_string()))?;
    }
    Ok(())
}

/// The sidecars of the registry mods in `mods`, keyed by listing id.
#[must_use]
pub fn installed_from(mods: &[sidecar::InstalledMod]) -> BTreeMap<String, &Sidecar> {
    mods.iter()
        .filter_map(|m| {
            let s = m.sidecar.as_ref()?;
            let (_, listing) = split_mod_id(&s.mod_id)?;
            Some((listing, s))
        })
        .collect()
}
