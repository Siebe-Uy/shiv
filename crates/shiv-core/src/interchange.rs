//! The Deadlock Mod Interchange format (v1): a manager-neutral description
//! of an installed mod library, read and written by Deadlock Mod Manager and
//! Grimoire. An export is a folder holding `mod-interchange.json` and the
//! VPKs under `files/`; an import takes a bundle folder (or the manifest's
//! path) and installs the mods it does not already have.
//!
//! The rules come from the format's RFC: a bundle is untrusted input (its
//! file paths must stay inside it), one broken entry costs that entry only,
//! files that already sit in the addons folder are adopted in place instead
//! of copied, imported mods land after the installed ones in their relative
//! order, the source files are never changed, and which document key became
//! which mod is remembered so a re-import does not duplicate anything.
//!
//! Shiv supports exporting active profile metadata and crosshair convars
//! into `profiles` / `crosshairs` sections alongside mods, and can extract
//! bundled crosshairs on import when requested.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::addons;
use crate::game::GamePaths;
use crate::install;
use crate::sidecar::{self, Sidecar, SidecarError};
use crate::timestamp::iso8601_utc;

/// The manifest every bundle holds, and the only file a reader needs first.
pub const MANIFEST: &str = "mod-interchange.json";
/// Upper bound on `mod-interchange.json` so a hostile or corrupt file cannot exhaust memory.
const MAX_MANIFEST_BYTES: usize = 16 * 1024 * 1024;
/// The value of `format` every document carries.
pub const FORMAT: &str = "deadlock-mod-interchange";
/// The major version this module reads and writes.
pub const VERSION: u32 = 1;

/// The bundle's file name prefix: `deadlock-mods-export-<stamp>`.
pub const EXPORT_PREFIX: &str = "deadlock-mods-export-";

#[derive(Debug, thiserror::Error)]
pub enum InterchangeError {
    #[error("{0:?} is not an interchange bundle: expected a folder or a mod-interchange.json")]
    NotABundle(PathBuf),
    #[error("the bundle is version {0}; Shiv reads version 1")]
    Version(u32),
    #[error("the manifest says format {0:?}, not {FORMAT:?}")]
    WrongFormat(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("could not read {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("{0} already holds a bundle")]
    DestinationExists(PathBuf),
    #[error(transparent)]
    Install(Box<install::InstallError>),
    #[error(transparent)]
    Sidecar(Box<SidecarError>),
}

impl From<install::InstallError> for InterchangeError {
    fn from(err: install::InstallError) -> Self {
        Self::Install(Box::new(err))
    }
}

impl From<SidecarError> for InterchangeError {
    fn from(err: SidecarError) -> Self {
        Self::Sidecar(Box::new(err))
    }
}

// Windows `PathBuf` (`Wtf8Buf`) is 32 B, so two `{ path, source }` variants take 48 B.
#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<InterchangeError>() <= 40);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<InterchangeError>() <= 48);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub format: String,
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contents: Option<Vec<String>>,
    pub mods: Vec<InterchangeMod>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<InterchangeProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crosshairs: Vec<InterchangeCrosshair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceInfo {
    pub manager: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manager_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeMod {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub order: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
    #[serde(default)]
    pub files: Vec<InterchangeFile>,
    /// Manager-private data; Shiv writes its own mod id and reads only its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Origin {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeFile {
    /// The VPK file name (`pak01_dir.vpk`).
    pub name: String,
    /// Relative to the bundle folder, forward slashes, inside it.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default = "yes")]
    pub selected: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InterchangeProfile {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub mods: Vec<ProfileEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crosshair_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autoexec: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileEntry {
    pub mod_key: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub order: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InterchangeCrosshair {
    pub key: String,
    pub name: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub convars: BTreeMap<String, String>,
}

/// The folder holding the manifest of the bundle `path` points at (the
/// folder itself, or the folder holding a `mod-interchange.json`).
///
/// # Errors
///
/// [`InterchangeError::NotABundle`] when `path` is neither a bundle folder
/// nor a manifest file inside one.
pub fn bundle_dir(path: &Path) -> Result<PathBuf, InterchangeError> {
    let dir = if path.is_file() {
        let parent = path.parent();
        let is_manifest = path.file_name().is_some_and(|n| n == MANIFEST);
        match (parent, is_manifest) {
            (Some(parent), true) => parent.to_path_buf(),
            _ => return Err(InterchangeError::NotABundle(path.to_path_buf())),
        }
    } else if path.join(MANIFEST).is_file() {
        path.to_path_buf()
    } else {
        return Err(InterchangeError::NotABundle(path.to_path_buf()));
    };
    Ok(dir)
}

/// Read and validate the manifest of the bundle `path` points at.
///
/// # Errors
///
/// [`InterchangeError::NotABundle`] as for [`bundle_dir`];
/// [`InterchangeError::Io`] when the manifest cannot be read;
/// [`InterchangeError::Parse`] when it is not the JSON shape the format
/// defines, or names a file outside the bundle.
pub fn read_manifest(path: &Path) -> Result<(PathBuf, Document), InterchangeError> {
    let dir = bundle_dir(path)?;
    let manifest = dir.join(MANIFEST);
    let io_manifest = |source| InterchangeError::Io {
        path: manifest.clone(),
        source,
    };
    let file = File::open(&manifest).map_err(io_manifest)?;
    let mut bytes = Vec::new();
    file.take(u64::try_from(MAX_MANIFEST_BYTES).unwrap_or(u64::MAX) + 1)
        .read_to_end(&mut bytes)
        .map_err(io_manifest)?;
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(InterchangeError::Io {
            path: manifest,
            source: io::Error::new(
                io::ErrorKind::InvalidData,
                format!("manifest exceeds {MAX_MANIFEST_BYTES} byte limit"),
            ),
        });
    }
    let doc: Document =
        serde_json::from_slice(&bytes).map_err(|source| InterchangeError::Parse {
            path: manifest.clone(),
            source,
        })?;
    if doc.format != FORMAT {
        return Err(InterchangeError::WrongFormat(doc.format));
    }
    if doc.version != VERSION {
        return Err(InterchangeError::Version(doc.version));
    }
    Ok((dir, doc))
}

/// Resolve a manifest file path against the bundle folder and refuse
/// anything that would leave it: no absolute paths, no `..`, forward
/// slashes only, no empty or `.` segments, and no symlinks below `dir`.
#[must_use]
pub fn bundle_file(dir: &Path, path: &str) -> Option<PathBuf> {
    if path.contains('\\') || path.is_empty() {
        return None;
    }
    let relative = Path::new(path);
    if relative.is_absolute() {
        return None;
    }
    let mut cur = dir.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                cur.push(part);
                if let Ok(meta) = fs::symlink_metadata(&cur)
                    && meta.file_type().is_symlink()
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if cur.exists()
        && let (Ok(root), Ok(target)) = (fs::canonicalize(dir), fs::canonicalize(&cur))
        && !target.starts_with(&root)
    {
        return None;
    }
    Some(cur)
}

/// The SHA-256 of a file's bytes, lowercase hex.
#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB hash buffer avoids per-file heap allocation"
)]
fn sha256_of(path: &Path) -> Result<String, InterchangeError> {
    let mut file = File::open(path).map_err(|source| InterchangeError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|source| InterchangeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(crate::hex_lower(&hasher.finalize()))
}

/// A `GameBanana` reference the exporting side can supply for a mod Shiv
/// installed from the catalog: the submission id and whether it is a Sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRef {
    pub submission_id: String,
    pub is_audio: bool,
}

/// What an export did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExportReport {
    /// The bundle folder that was written.
    pub root: PathBuf,
    /// Mod names written to the bundle.
    pub exported: Vec<String>,
    /// Mod names not written, with the reason.
    pub skipped: Vec<(String, String)>,
}

/// Unix seconds now.
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A folder nobody wrote yet: two exports in the same second bump the
/// stamp instead of colliding (and a frozen clock stops at a thousand).
fn unique_folder(root: PathBuf) -> PathBuf {
    if !root.exists() {
        return root;
    }
    let stem = root
        .file_name()
        .and_then(|n| n.to_str())
        .map_or(EXPORT_PREFIX.to_owned(), str::to_owned);
    for bump in 1..1000u64 {
        let next = root.with_file_name(format!("{stem}-{bump}"));
        if !next.exists() {
            return next;
        }
    }
    root
}

/// Summary of an interchange bundle manifest for previewing before import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundlePreview {
    pub root: PathBuf,
    pub manager: String,
    pub profile_name: Option<String>,
    pub mod_count: usize,
    pub enabled_count: usize,
    pub profile_count: usize,
    pub crosshair_count: usize,
    pub warnings: Vec<String>,
}

/// Read the manifest of `path` and summarize its contents without hashing or
/// copying VPKs.
///
/// # Errors
///
/// Same errors as [`read_manifest`].
pub fn inspect(path: &Path) -> Result<BundlePreview, InterchangeError> {
    let (root, doc) = read_manifest(path)?;
    let (manager, profile_name) = match doc.source {
        Some(s) => (
            s.manager,
            s.profile_name
                .map(|p| p.trim().to_owned())
                .filter(|p| !p.is_empty()),
        ),
        None => (String::new(), None),
    };
    let enabled_count = doc.mods.iter().filter(|m| m.enabled).count();
    Ok(BundlePreview {
        root,
        manager,
        profile_name,
        mod_count: doc.mods.len(),
        enabled_count,
        profile_count: doc.profiles.len(),
        crosshair_count: doc.crosshairs.len(),
        warnings: doc.warnings,
    })
}

/// Write the installed library of `addons` (the active profile's state:
/// enabled and load order) into a new bundle under `dest`, which must not
/// hold one yet. `remote_of` maps a sidecar's mod id to the `GameBanana`
/// submission (the loaded catalog knows it); a mod without one is exported
/// as a local mod keyed by the hash of its primary VPK, which stays stable
/// across exports. Source files are copied, never moved.
///
/// # Errors
///
/// [`InterchangeError::DestinationExists`] when the new bundle folder
/// already holds a manifest; [`InterchangeError::Io`] when the folder or a
/// copy fails. Mods that cannot be exported are skipped into the report,
/// not errors.
pub fn export(
    addons: &Path,
    dest: &Path,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    export_with_profile(addons, dest, None, remote_of)
}

/// Like [`export`], recording `profile_name` on `source.profileName` in the manifest.
///
/// # Errors
///
/// As [`export`].
pub fn export_with_profile(
    addons: &Path,
    dest: &Path,
    profile_name: Option<&str>,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    let root = dest.join(format!("{EXPORT_PREFIX}{}", unix_now()));
    let root = unique_folder(root);
    fs::create_dir_all(&root).map_err(|source| InterchangeError::Io {
        path: root.clone(),
        source,
    })?;
    if root.join(MANIFEST).exists() {
        return Err(InterchangeError::DestinationExists(root));
    }
    export_into_with_profile(addons, &root, profile_name, remote_of)
}

/// [`export`] into `root`, a folder that exists and holds no bundle yet.
///
/// # Errors
///
/// As [`export`].
pub fn export_into(
    addons: &Path,
    root: &Path,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    export_into_with_profile(addons, root, None, remote_of)
}

/// Like [`export_with_profile`], also writing `profiles` and `crosshairs`
/// sections into the bundle manifest when provided.
///
/// # Errors
///
/// As [`export`].
pub fn export_with_extras(
    addons: &Path,
    dest: &Path,
    profile_name: Option<&str>,
    profiles: Vec<InterchangeProfile>,
    crosshairs: Vec<InterchangeCrosshair>,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    let root = dest.join(format!("{EXPORT_PREFIX}{}", unix_now()));
    let root = unique_folder(root);
    fs::create_dir_all(&root).map_err(|source| InterchangeError::Io {
        path: root.clone(),
        source,
    })?;
    if root.join(MANIFEST).exists() {
        return Err(InterchangeError::DestinationExists(root));
    }
    export_into_with_extras(addons, &root, profile_name, profiles, crosshairs, remote_of)
}

/// [`export_into`] recording an optional `profile_name` in the manifest.
///
/// # Errors
///
/// As [`export`].
pub fn export_into_with_profile(
    addons: &Path,
    root: &Path,
    profile_name: Option<&str>,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    export_into_with_extras(
        addons,
        root,
        profile_name,
        Vec::new(),
        Vec::new(),
        remote_of,
    )
}

fn build_export_profiles(
    profiles: Vec<InterchangeProfile>,
    entries: &[InterchangeMod],
) -> Vec<InterchangeProfile> {
    profiles
        .into_iter()
        .map(|mut prof| {
            if prof.mods.is_empty() && !entries.is_empty() {
                prof.mods = entries
                    .iter()
                    .map(|e| ProfileEntry {
                        mod_key: e.key.clone(),
                        enabled: e.enabled,
                        order: e.order,
                    })
                    .collect();
            }
            prof
        })
        .collect()
}

/// [`export_into_with_profile`], also writing `profiles` and `crosshairs`
/// sections when provided.
///
/// # Errors
///
/// As [`export`].
pub fn export_into_with_extras(
    addons: &Path,
    root: &Path,
    profile_name: Option<&str>,
    profiles: Vec<InterchangeProfile>,
    crosshairs: Vec<InterchangeCrosshair>,
    remote_of: &dyn Fn(&str) -> Option<RemoteRef>,
) -> Result<ExportReport, InterchangeError> {
    if root.join(MANIFEST).exists() {
        return Err(InterchangeError::DestinationExists(root.to_path_buf()));
    }
    let mods = sidecar::group_all_shards(addons);
    let io_err = |path: PathBuf| move |source| InterchangeError::Io { path, source };
    let files_dir = root.join("files");
    fs::create_dir_all(&files_dir).map_err(io_err(files_dir.clone()))?;

    let mut report = ExportReport {
        root: root.to_path_buf(),
        ..ExportReport::default()
    };
    let mut entries: Vec<InterchangeMod> = Vec::new();
    let mut order = 0i64;
    for m in &mods {
        let name = m
            .sidecar
            .as_ref()
            .map_or_else(|| first_file_name(m), display_name);
        if m.vpks.is_empty() {
            report.skipped.push((name, "no VPK files on disk".into()));
            continue;
        }
        let index = entries.len();
        let folder = format!("{:04}-{}", index, slug(&name));
        let dir = files_dir.join(&folder);
        fs::create_dir_all(&dir).map_err(io_err(dir.clone()))?;
        let files = match exported_files(m, &dir, root) {
            Ok(files) if files.is_empty() => {
                let _ = fs::remove_dir_all(&dir);
                report.skipped.push((name, "no readable VPK".into()));
                continue;
            }
            Ok(files) => files,
            Err(why) => {
                let _ = fs::remove_dir_all(&dir);
                report
                    .skipped
                    .push((name, format!("could not export it: {why}")));
                continue;
            }
        };
        let enabled = m.is_enabled();
        let remote = m.sidecar.as_ref().and_then(|s| remote_of(&s.mod_id));
        let primary_hash = files.first().and_then(|f| f.sha256.clone());
        let entry = interchange_mod(
            ExportMod {
                installed: m,
                name: &name,
                enabled,
                order,
                remote,
                primary_hash: primary_hash.as_deref(),
            },
            files,
        );
        order += 1;
        entries.push(entry);
        report.exported.push(name);
    }

    let mut contents = vec!["mods".to_owned()];
    let built_profiles = build_export_profiles(profiles, &entries);
    if !built_profiles.is_empty() {
        contents.push("profiles".to_owned());
    }
    if !crosshairs.is_empty() {
        contents.push("crosshairs".to_owned());
    }

    let document = Document {
        format: FORMAT.into(),
        version: VERSION,
        created_at: Some(iso8601_utc(unix_now())),
        source: Some(SourceInfo {
            manager: "shiv".into(),
            manager_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            profile_name: profile_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
        }),
        contents: Some(contents),
        mods: entries,
        profiles: built_profiles,
        crosshairs,
        warnings: report
            .skipped
            .iter()
            .map(|(name, why)| format!("{name}: {why}"))
            .collect(),
    };
    // Written last and atomically so a crash never leaves a half-built bundle looking complete.
    let manifest_path = root.join(MANIFEST);
    let json = serde_json::to_vec_pretty(&document).map_err(|source| InterchangeError::Parse {
        path: manifest_path.clone(),
        source,
    })?;
    crate::fs_util::write_atomic(&manifest_path, &json).map_err(io_err(manifest_path))?;
    Ok(report)
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB copy buffer avoids per-file heap allocation"
)]
fn copy_and_hash(source: &Path, target: &Path) -> Result<(String, u64), String> {
    let mut reader = File::open(source).map_err(|e| format!("copying failed: {e}"))?;
    let mut writer = File::create(target).map_err(|e| format!("copying failed: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("copying failed: {e}")),
        };
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("copying failed: {e}"))?;
        hasher.update(&buf[..n]);
        size = size.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    Ok((crate::hex_lower(&hasher.finalize()), size))
}

/// The mod's VPKs and sibling chunks copied into `dir` under their enabled
/// names, or why copying stopped. Empty means nothing was readable.
fn exported_files(
    m: &sidecar::InstalledMod,
    dir: &Path,
    root: &Path,
) -> Result<Vec<InterchangeFile>, String> {
    let mut files: Vec<InterchangeFile> = Vec::new();
    for vpk in &m.vpks {
        for source in std::iter::once(&vpk.file).chain(&vpk.chunks) {
            let raw = source
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if raw.is_empty() {
                return Err("a file has no readable name".into());
            }
            // The enabled form of the name: a disabled VPK rides along as the
            // mod's file (the mod's `enabled` carries the on/off state, not
            // `selected: false`).
            let file_name = raw.strip_suffix(".disabled").unwrap_or(raw).to_owned();
            let target = dir.join(&file_name);
            let (sha, size) = copy_and_hash(source, &target)?;
            files.push(InterchangeFile {
                name: file_name,
                path: url_path_name(&target, root),
                sha256: Some(sha),
                size: Some(size),
                selected: true,
            });
        }
    }
    Ok(files)
}

struct ExportMod<'a> {
    installed: &'a sidecar::InstalledMod,
    name: &'a str,
    enabled: bool,
    order: i64,
    remote: Option<RemoteRef>,
    primary_hash: Option<&'a str>,
}

/// The entry for one installed mod: the key from its `GameBanana` reference
/// when known, else `local:sha256:<hash>` of its primary VPK, so the same
/// mod gets the same key in every export and importers can spot a
/// re-import.
fn interchange_mod(ctx: ExportMod<'_>, files: Vec<InterchangeFile>) -> InterchangeMod {
    let sc = ctx.installed.sidecar.as_ref();
    let key = match (ctx.remote.as_ref(), ctx.primary_hash) {
        (Some(r), _) => format!(
            "gamebanana:{}:{}",
            if r.is_audio { "sound" } else { "mod" },
            r.submission_id
        ),
        (None, Some(hash)) => format!("local:sha256:{hash}"),
        (None, None) => "local:".into(),
    };
    let origin = ctx.remote.map(|r| Origin {
        provider: "gamebanana".into(),
        submission_type: Some(if r.is_audio { "sound" } else { "mod" }.into()),
        submission_id: Some(r.submission_id.clone()),
        file_id: None,
        file_name: None,
        local_id: None,
    });
    InterchangeMod {
        key,
        name: ctx.name.to_owned(),
        enabled: ctx.enabled,
        order: ctx.order,
        origin,
        author: None,
        description: sc.and_then(|s| s.notes.clone()),
        category: sc.and_then(|s| s.category.clone()),
        hero: sc.and_then(|s| s.hero.clone()),
        thumbnail_url: sc.and_then(|s| s.thumbnail_url.clone()),
        link: None,
        nsfw: sc.and_then(|s| s.nsfw),
        files,
        extensions: sc.map(|s| {
            let mut shiv = serde_json::Map::new();
            shiv.insert(
                "modId".to_owned(),
                serde_json::Value::String(s.mod_id.clone()),
            );
            if let Some(version) = &s.version {
                shiv.insert(
                    "version".to_owned(),
                    serde_json::Value::String(version.clone()),
                );
            }
            if let Some(label) = &s.version_label {
                shiv.insert(
                    "versionLabel".to_owned(),
                    serde_json::Value::String(label.clone()),
                );
            }
            let mut root = serde_json::Map::new();
            root.insert("shiv".to_owned(), serde_json::Value::Object(shiv));
            serde_json::Value::Object(root)
        }),
    }
}

fn display_name(s: &Sidecar) -> String {
    if s.name.is_empty() {
        s.mod_id.clone()
    } else {
        s.name.clone()
    }
}

fn first_file_name(m: &sidecar::InstalledMod) -> String {
    m.vpks
        .first()
        .and_then(|v| v.file.file_name())
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

/// `mod-313-dir-vpk` from `QOL Lock`: lowercase ASCII alphanumerics kept,
/// everything else folded to a `-`, falling back to `"mod"` when empty.
fn slug(name: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.extend(c.to_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "mod".to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The manifest path of `file` relative to `root`, forward slashes.
fn url_path_name(file: &Path, root: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

/// What an import did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportReport {
    /// Mod names installed.
    pub installed: Vec<String>,
    /// Mod names adopted in place (their files were already on disk).
    pub adopted: Vec<String>,
    /// Mod names not imported, with the reason.
    pub skipped: Vec<(String, String)>,
}

/// Where the interchange ledger lives: beside the sidecars, per profile.
fn ledger_path(addons: &Path) -> PathBuf {
    addons.join(".shiv").join("interchange.json")
}

/// The remembered `key -> mod id` mapping of earlier imports.
fn read_ledger(addons: &Path) -> BTreeMap<String, String> {
    fs::read(ledger_path(addons))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn write_ledger(addons: &Path, ledger: &BTreeMap<String, String>) -> Result<(), InterchangeError> {
    let dir = addons.join(".shiv");
    let path = ledger_path(addons);
    fs::create_dir_all(&dir).map_err(|source| InterchangeError::Io {
        path: dir.clone(),
        source,
    })?;
    let json = serde_json::to_vec_pretty(ledger).map_err(|source| InterchangeError::Parse {
        path: path.clone(),
        source,
    })?;
    crate::fs_util::write_atomic(&path, &json)
        .map_err(|source| InterchangeError::Io { path, source })
}

/// Import the bundle `path` points at (its folder, or its manifest) into
/// the active profile. `known` maps an interchange key to a Shiv mod id
/// that already exists (usually through the loaded catalog), so a
/// `GameBanana` mod the user already has is recognised without the ledger.
///
/// Following the format's rules, nothing here deletes or moves source
/// files: a mod whose VPKs are already in the addons folder byte for byte
/// is adopted in place, and everything else is copied in and installed
/// after the mods already there, keeping the bundle's relative order.
/// One broken or unknown entry costs that entry only; the report says why
/// each skip happened.
///
/// # Errors
///
/// The manifest errors as for [`read_manifest`]; [`InterchangeError::Install`]
/// carrying [`install::InstallError::GameRunning`] before anything is
/// touched; [`InterchangeError::Io`] for a failure that stops the whole
/// import. Broken entries are skips in the report, not errors.
pub fn import(
    path: &Path,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    known: &dyn Fn(&str) -> Option<String>,
) -> Result<ImportReport, InterchangeError> {
    import_into(path, &paths.addons, paths, game_running, known)
}

/// Like [`import`], targeting a specific addons/profile directory `addons`
/// instead of `paths.addons`.
///
/// # Errors
///
/// Same errors as [`import`].
pub fn import_into(
    path: &Path,
    addons: &Path,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    known: &dyn Fn(&str) -> Option<String>,
) -> Result<ImportReport, InterchangeError> {
    let (dir, doc) = read_manifest(path)?;
    if game_running() {
        return Err(install::InstallError::GameRunning.into());
    }
    let guard = install::InstallGuard::acquire(addons)?;
    let overridden_paths;
    let target_paths = if addons == paths.addons {
        paths
    } else {
        overridden_paths = GamePaths {
            addons: addons.to_path_buf(),
            ..paths.clone()
        };
        &overridden_paths
    };
    let mut report = ImportReport::default();
    let mut ledger = read_ledger(addons);

    let mut mods: Vec<&InterchangeMod> = doc.mods.iter().collect();
    mods.sort_by_key(|m| m.order);

    // Snapshot unmanaged VPKs (and their sibling chunks) once before the loop;
    // newly installed mods carry sidecars, so the unmanaged set only shrinks.
    let unmanaged: Vec<addons::InstalledVpk> = sidecar::group(addons)
        .into_iter()
        .filter(|installed| installed.sidecar.is_none())
        .flat_map(|installed| installed.vpks)
        .collect();
    let pool_files: Vec<(usize, &Path)> = unmanaged
        .iter()
        .enumerate()
        .flat_map(|(vpk_idx, vpk)| {
            std::iter::once((vpk_idx, vpk.file.as_path()))
                .chain(vpk.chunks.iter().map(move |c| (vpk_idx, c.as_path())))
        })
        .collect();
    let mut adopted_flags = vec![false; pool_files.len()];
    let mut cached_hashes = vec![None; pool_files.len()];
    let mut by_size: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (idx, &(_, file_path)) in pool_files.iter().enumerate() {
        let Ok(meta) = fs::metadata(file_path) else {
            continue;
        };
        by_size.entry(meta.len()).or_default().push(idx);
    }

    let mut pool = UnmanagedPool {
        vpks: &unmanaged,
        files: &pool_files,
        by_size: &by_size,
        used: &mut adopted_flags,
        hashes: &mut cached_hashes,
    };
    for m in &mods {
        import_entry(
            &dir,
            target_paths,
            m,
            &mut pool,
            &game_running,
            known,
            guard.permit(),
            &mut ledger,
            &mut report,
        );
    }
    write_ledger(addons, &ledger)?;
    Ok(report)
}

#[allow(
    clippy::too_many_arguments,
    reason = "coordinates bundle validation, pool adoption, ledger, and report per mod"
)]
fn import_entry(
    dir: &Path,
    paths: &GamePaths,
    m: &InterchangeMod,
    pool: &mut UnmanagedPool<'_>,
    game_running: &impl Fn() -> bool,
    known: &dyn Fn(&str) -> Option<String>,
    permit: install::InstallPermit<'_>,
    ledger: &mut BTreeMap<String, String>,
    report: &mut ImportReport,
) {
    let addons = paths.addons.as_path();
    let name = if m.name.trim().is_empty() {
        "Unnamed mod".to_owned()
    } else {
        m.name.trim().to_owned()
    };
    let selected: Vec<&InterchangeFile> = m.files.iter().filter(|f| f.selected).collect();
    if selected.is_empty() {
        report
            .skipped
            .push((name, "no selected VPK files in the bundle".into()));
        return;
    }
    // Local ids are only unique per folder (`local-<seconds>-<n>`), so a
    // re-imported Shiv extension matches only when the sidecar name also matches.
    let shiv_ext = m.extensions.as_ref().and_then(|e| e.get("shiv"));
    let mine = shiv_ext
        .and_then(|s| s.get("modId"))
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .filter(|id| {
            !sidecar::is_local(id)
                || sidecar::read(addons, id).is_ok_and(|s| s.is_some_and(|s| s.name == name))
        });
    let known_id = known(&m.key);
    let existing = known_id
        .as_deref()
        .or_else(|| ledger.get(&m.key).map(String::as_str))
        .or(mine.as_deref());
    if existing.is_some_and(|id| sidecar::read(addons, id).is_ok_and(|s| s.is_some())) {
        report.skipped.push((name, "already installed".into()));
        return;
    }
    let files = match validate_bundle_files(dir, &selected) {
        Ok(files) => files,
        Err(why) => {
            report.skipped.push((name, why));
            return;
        }
    };
    let preferred_id = known_id.or(mine).filter(|id| {
        !sidecar::is_local(id)
            && !id.is_empty()
            && !id.starts_with('.')
            && crate::fs_util::is_plain_filename(id)
    });
    match adopt_or_install(
        paths,
        m,
        &name,
        preferred_id,
        &files,
        pool,
        game_running,
        permit,
    ) {
        Ok((true, id)) => {
            report.adopted.push(name);
            ledger.insert(m.key.clone(), id);
        }
        Ok((false, id)) => {
            report.installed.push(name);
            ledger.insert(m.key.clone(), id);
        }
        Err(text) => report.skipped.push((name, text)),
    }
}

fn validate_bundle_files(
    dir: &Path,
    selected: &[&InterchangeFile],
) -> Result<Vec<(PathBuf, Option<String>)>, String> {
    let mut files = Vec::with_capacity(selected.len());
    for f in selected {
        let Some(p) = bundle_file(dir, &f.path) else {
            return Err(format!("{} does not stay inside the bundle", f.path));
        };
        if !p.is_file() {
            return Err(format!("{} is missing from the bundle", f.path));
        }
        if let Some(expected_size) = f.size {
            let meta = fs::metadata(&p).map_err(|e| format!("{} cannot be read: {e}", f.path))?;
            if meta.len() != expected_size {
                return Err(format!(
                    "{} is {} bytes, manifest declares {expected_size}",
                    f.path,
                    meta.len()
                ));
            }
        }
        let checked_hash = if let Some(expected_sha) = f.sha256.as_deref() {
            let actual = sha256_of(&p).map_err(|e| format!("{} cannot be hashed: {e}", f.path))?;
            if !actual.eq_ignore_ascii_case(expected_sha.trim()) {
                return Err(format!("{} checksum mismatch", f.path));
            }
            Some(actual)
        } else {
            None
        };
        files.push((p, checked_hash));
    }
    Ok(files)
}

struct UnmanagedPool<'a> {
    vpks: &'a [addons::InstalledVpk],
    files: &'a [(usize, &'a Path)],
    by_size: &'a BTreeMap<u64, Vec<usize>>,
    used: &'a mut [bool],
    hashes: &'a mut [Option<String>],
}

/// Adopt the mod in place when all its selected VPKs (including full chunk sets)
/// already sit unmanaged in the addons folder byte for byte; otherwise install
/// the files as a new mod. `Ok(true, id)` means adopted. Errors are per-entry
/// strings, so one bad mod never stops the import.
#[allow(
    clippy::too_many_arguments,
    reason = "adoption/install fallback carries paths, entry metadata, pool, and permit"
)]
fn adopt_or_install(
    paths: &GamePaths,
    m: &InterchangeMod,
    name: &str,
    preferred_id: Option<String>,
    files: &[(PathBuf, Option<String>)],
    pool: &mut UnmanagedPool<'_>,
    game_running: &dyn Fn() -> bool,
    permit: install::InstallPermit<'_>,
) -> Result<(bool, String), String> {
    let addons = paths.addons.as_path();
    let install_fallback = || {
        let paths_only: Vec<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
        install_from_bundle(
            paths,
            m,
            name,
            preferred_id,
            &paths_only,
            game_running,
            permit,
        )
        .map(|sc| (false, sc.mod_id))
        .map_err(|e| e.to_string())
    };
    let mut matched_pool_indices: Vec<usize> = Vec::with_capacity(files.len());
    for (file, known_hash) in files {
        let want = match fs::metadata(file) {
            Ok(meta) => meta.len(),
            Err(_) => return Err(format!("{} cannot be read", file.display())),
        };
        let mut found = None;
        if let Some(indices) = pool.by_size.get(&want) {
            let file_hash = match known_hash {
                Some(h) => Ok(h.clone()),
                None => sha256_of(file),
            };
            if let Ok(a) = file_hash {
                for &idx in indices {
                    if pool.used[idx] || matched_pool_indices.contains(&idx) {
                        continue;
                    }
                    let cached = match &pool.hashes[idx] {
                        Some(h) => Ok(h.as_str()),
                        None => match sha256_of(pool.files[idx].1) {
                            Ok(h) => {
                                pool.hashes[idx] = Some(h);
                                Ok(pool.hashes[idx].as_deref().unwrap_or_default())
                            }
                            Err(e) => Err(e),
                        },
                    };
                    if let Ok(b) = cached
                        && a == b
                    {
                        found = Some(idx);
                        break;
                    }
                }
            }
        }
        let Some(idx) = found else {
            return install_fallback();
        };
        matched_pool_indices.push(idx);
    }

    // Never half-adopt a multi-chunk VPK: every VPK touched must have its dir
    // file and all sibling chunks matched in this entry.
    let mut matched_vpks: Vec<usize> = Vec::new();
    for &pool_idx in &matched_pool_indices {
        let vpk_idx = pool.files[pool_idx].0;
        if !matched_vpks.contains(&vpk_idx) {
            matched_vpks.push(vpk_idx);
        }
    }
    for &vpk_idx in &matched_vpks {
        let expected_files = 1 + pool.vpks[vpk_idx].chunks.len();
        let matched_count = matched_pool_indices
            .iter()
            .filter(|&&p_idx| pool.files[p_idx].0 == vpk_idx)
            .count();
        if matched_count != expected_files {
            return install_fallback();
        }
    }

    let adoptable: Vec<addons::InstalledVpk> = matched_vpks
        .iter()
        .map(|&idx| pool.vpks[idx].clone())
        .collect();
    let group = sidecar::InstalledMod {
        sidecar: None,
        vpks: adoptable,
    };
    let sc =
        sidecar::adopt(addons, &group, name, m.description.clone()).map_err(|e| e.to_string())?;
    for idx in matched_pool_indices {
        pool.used[idx] = true;
    }
    for vpk in &group.vpks {
        if vpk.enabled != m.enabled {
            let _ = addons::set_enabled(vpk, m.enabled);
        }
    }
    Ok((true, sc.mod_id))
}

fn install_from_bundle(
    paths: &GamePaths,
    m: &InterchangeMod,
    name: &str,
    preferred_id: Option<String>,
    files: &[PathBuf],
    game_running: &dyn Fn() -> bool,
    permit: install::InstallPermit<'_>,
) -> Result<Sidecar, install::InstallError> {
    let shiv_ext = m.extensions.as_ref().and_then(|e| e.get("shiv"));
    let ext_str = |key: &str| {
        shiv_ext
            .and_then(|s| s.get(key))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let meta = install::ModMeta {
        mod_id: preferred_id.unwrap_or_else(|| sidecar::new_local_id(&paths.addons)),
        name: name.to_owned(),
        version: ext_str("version"),
        version_label: ext_str("versionLabel"),
        thumbnail_url: m.thumbnail_url.clone().filter(|u| !u.is_empty()),
        nsfw: m.nsfw.unwrap_or(false),
        hero: m.hero.clone(),
        category: m.category.clone(),
    };
    let notes = m
        .description
        .as_ref()
        .filter(|d| !d.trim().is_empty())
        .cloned();
    let sc = install::install_files_with_notes(files, meta, notes, paths, game_running, permit)?;
    if !m.enabled {
        for vpk_name in &sc.vpks {
            let vpk = addons::InstalledVpk {
                file: paths.addons.join(vpk_name),
                pak: None,
                enabled: true,
                chunks: Vec::new(),
            };
            let _ = addons::set_enabled(&vpk, false);
        }
    }
    Ok(sc)
}

/// Extract the active (or first) valid crosshair config from an interchange
/// bundle's `crosshairs` list.
///
/// # Errors
///
/// Same errors as [`read_manifest`].
pub fn import_crosshair(
    path: &Path,
) -> Result<Option<crate::crosshair::CrosshairConfig>, InterchangeError> {
    let (_, doc) = read_manifest(path)?;
    let chosen = doc
        .crosshairs
        .iter()
        .find(|c| c.active)
        .or_else(|| doc.crosshairs.first());
    Ok(chosen.and_then(|c| crate::crosshair::from_convar_map(&c.convars)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_files_ride_disabled_vpks_along_under_enabled_names() {
        let work = tempfile::tempdir().expect("tempdir");
        let source = work.path().join("pak02_dir.vpk.disabled");
        std::fs::write(&source, b"vpk-bytes").expect("write source");
        let root = work.path().join("bundle");
        let dir = root.join("files/0000-test-mod");
        std::fs::create_dir_all(&dir).expect("make bundle dir");
        let m = sidecar::InstalledMod {
            sidecar: None,
            vpks: vec![addons::InstalledVpk {
                file: source,
                pak: Some(2),
                enabled: false,
                chunks: Vec::new(),
            }],
        };

        let files = exported_files(&m, &dir, &root).expect("exported");

        assert_eq!(files.len(), 1, "one VPK in, one file out");
        assert_eq!(
            files[0].name, "pak02_dir.vpk",
            "the disabled suffix rides along as the enabled name"
        );
        assert!(
            files[0].selected,
            "the mod's enabled flag carries the on/off state, not a per-file selected"
        );
        assert_eq!(files[0].path, "files/0000-test-mod/pak02_dir.vpk");
        assert_eq!(
            files[0].size,
            Some(u64::try_from(b"vpk-bytes".len()).expect("size"))
        );
        let copied = dir.join("pak02_dir.vpk");
        assert_eq!(
            std::fs::read(&copied).expect("read copy"),
            b"vpk-bytes",
            "the bytes land under the enabled name"
        );
        let sha = sha256_of(&copied).expect("hash the copy");
        assert_eq!(
            files[0].sha256.as_deref(),
            Some(sha.as_str()),
            "the recorded hash is of the copied file"
        );
    }

    #[test]
    fn oversized_manifest_is_refused_within_cap() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = dir.path().join(MANIFEST);
        let padding = "a".repeat(MAX_MANIFEST_BYTES + 32);
        std::fs::write(&manifest, padding).expect("write oversized manifest");
        let err = read_manifest(dir.path()).unwrap_err();
        assert!(
            matches!(err, InterchangeError::Io { ref source, .. } if source.kind() == io::ErrorKind::InvalidData),
            "{err:?}"
        );
    }

    #[test]
    fn export_with_extras_and_import_crosshair_round_trip() {
        let work = tempfile::tempdir().expect("tempdir");
        let root = work.path().join("game");
        let addons = root.join("citadel").join("addons");
        let bundle_dir = work.path().join("bundle");
        fs::create_dir_all(&addons).expect("addons");
        fs::create_dir_all(&bundle_dir).expect("bundle");
        fs::write(addons.join("pak01_dir.vpk"), b"vpk-bytes").expect("vpk");
        sidecar::write(
            &addons,
            &Sidecar {
                mod_id: "mod-comp-1".into(),
                name: "Comp HUD".into(),
                version: Some("1.0".into()),
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
                files: None,
                position_locked: None,
            },
        )
        .expect("sidecar");

        let cfg = crate::crosshair::CrosshairConfig {
            gap: -2.0,
            width: 5.0,
            ..crate::crosshair::CrosshairConfig::default()
        };
        let profile = InterchangeProfile {
            key: "default".to_owned(),
            name: "Comp".to_owned(),
            active: true,
            description: None,
            mods: Vec::new(),
            crosshair_key: Some("active".to_owned()),
            autoexec: None,
        };
        let ch = InterchangeCrosshair {
            key: "active".to_owned(),
            name: "Active".to_owned(),
            active: true,
            convars: crate::crosshair::to_convar_map(&cfg),
        };
        export_into_with_extras(
            &addons,
            &bundle_dir,
            Some("Comp"),
            vec![profile],
            vec![ch],
            &|_| None,
        )
        .expect("export with extras");

        let preview = inspect(&bundle_dir).expect("inspect");
        assert_eq!(preview.profile_count, 1);
        assert_eq!(preview.crosshair_count, 1);
        let (_dir, doc) = read_manifest(&bundle_dir).expect("read manifest");
        assert_eq!(doc.mods.len(), 1);
        assert_eq!(doc.profiles[0].mods.len(), 1);
        assert_eq!(doc.profiles[0].mods[0].mod_key, doc.mods[0].key);
        assert_eq!(
            import_crosshair(&bundle_dir).expect("import crosshair"),
            Some(cfg)
        );
    }
}
