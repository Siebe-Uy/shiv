//! Mod profiles: separate addons folders you can switch between.
//!
//! Each profile owns a whole folder under `citadel/shiv_profiles/<id>/`, and
//! the game's `citadel/addons` is a symlink to the active one. The symlink is
//! the truth about which profile is active; `profiles.json` only holds the
//! display names. Everything lives inside `citadel/`, so moves are renames on
//! one filesystem and the game, health checks and installs follow the link
//! without knowing about profiles.
//!
//! Callers must not switch while Deadlock runs (the UI checks).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::game::GamePaths;

pub use crate::profile_gameinfo::{
    GameinfoPresetKind, ProfileGameinfo, load_profile_gameinfo, save_active_gameinfo,
};

const DIR: &str = "shiv_profiles";
const INDEX: &str = "profiles.json";
pub const DEFAULT_ID: &str = "default";
const MAX_NAME: usize = 40;
const MAX_DESCRIPTION: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("profiles need symlinks, which this platform does not support here")]
    Unsupported,
    #[error(
        "the addons folder is a link Shiv did not create ({0}); remove it or move its target before using profiles"
    )]
    ForeignLink(PathBuf),
    #[error("the profile name {0:?} is not usable: use 1 to 40 visible characters")]
    BadName(String),
    #[error("profile description must be at most {MAX_DESCRIPTION} visible characters")]
    BadDescription,
    #[error("a profile named {0:?} already exists")]
    NameTaken(String),
    #[error("there is no such profile")]
    Unknown,
    #[error("the active profile cannot be deleted; switch to another first")]
    DeleteActive,
    #[error("mod {0:?} was not found in this profile")]
    ModNotFound(String),
    #[error(transparent)]
    Addons(Box<crate::addons::AddonsError>),
    #[error(transparent)]
    Install(Box<crate::install::InstallError>),
    #[error(transparent)]
    Perf(Box<crate::perf::PerfError>),
    #[error("file error: {0}")]
    Io(#[from] io::Error),
}

impl From<crate::addons::AddonsError> for ProfileError {
    fn from(err: crate::addons::AddonsError) -> Self {
        Self::Addons(Box::new(err))
    }
}

impl From<crate::install::InstallError> for ProfileError {
    fn from(err: crate::install::InstallError) -> Self {
        Self::Install(Box::new(err))
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ProfileError>() <= 32);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub last_used: Option<String>,
}

/// Summary of one mod inside a profile, ordered as Source 2 loads mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileModEntry {
    pub mod_id: String,
    pub name: String,
    pub version: Option<String>,
    pub enabled: bool,
    pub pak_numbers: Vec<u32>,
    pub size_bytes: u64,
    pub source_name: Option<String>,
    pub is_audio: bool,
}

/// Counts, disk footprint, and ordered mod list for a single profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileSummary {
    pub total_mods: usize,
    pub enabled_mods: usize,
    pub total_bytes: u64,
    pub mods: Vec<ProfileModEntry>,
    pub gameinfo: Option<ProfileGameinfo>,
}

/// Difference between a base profile (typically the active profile) and a target profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileDiff {
    /// Mods present in `target` that are absent in `base`.
    pub added: Vec<ProfileModEntry>,
    /// Mods present in `base` that are absent in `target`.
    pub removed: Vec<ProfileModEntry>,
    /// Mods present in both whose enabled state differs: `(target_entry, base_enabled)`.
    pub toggled: Vec<(ProfileModEntry, bool)>,
    /// True when `target`'s `gameinfo.gi` config differs from `base`'s.
    pub gameinfo_differs: bool,
}

impl ProfileDiff {
    /// True when both profiles contain the same mods with identical enabled states
    /// and matching `gameinfo.gi` snapshots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.toggled.is_empty()
            && !self.gameinfo_differs
    }
}

/// Compare `target` against `base` (pure, zero disk I/O).
#[must_use]
pub fn diff_summaries(base: &ProfileSummary, target: &ProfileSummary) -> ProfileDiff {
    let base_by_id: std::collections::HashMap<&str, &ProfileModEntry> =
        base.mods.iter().map(|m| (m.mod_id.as_str(), m)).collect();
    let target_ids: std::collections::HashSet<&str> =
        target.mods.iter().map(|m| m.mod_id.as_str()).collect();

    let mut added = Vec::new();
    let mut toggled = Vec::new();
    for m in &target.mods {
        match base_by_id.get(m.mod_id.as_str()) {
            None => added.push(m.clone()),
            Some(base_m) if base_m.enabled != m.enabled => {
                toggled.push((m.clone(), base_m.enabled));
            }
            Some(_) => {}
        }
    }
    let removed = base
        .mods
        .iter()
        .filter(|m| !target_ids.contains(m.mod_id.as_str()))
        .cloned()
        .collect();
    let gameinfo_differs = base.gameinfo != target.gameinfo;
    ProfileDiff {
        added,
        removed,
        toggled,
        gameinfo_differs,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profiles {
    pub active: String,
    pub profiles: Vec<Profile>,
}

#[derive(Serialize, Deserialize, Default)]
struct Index {
    #[serde(default)]
    profiles: Vec<Profile>,
}

/// Whether this platform can use profiles.
#[must_use]
pub const fn supported() -> bool {
    cfg!(any(unix, windows))
}

fn root(paths: &GamePaths) -> PathBuf {
    paths.addons.with_file_name(DIR)
}

fn is_safe_id(id: &str) -> bool {
    !id.starts_with('.') && crate::fs_util::is_plain_filename(id) && id != INDEX
}

fn folder(paths: &GamePaths, id: &str) -> PathBuf {
    root(paths).join(id)
}

fn safe_folder(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    is_safe_id(id).then(|| root(paths).join(id))
}

/// Validated folder for profile `id`, or `None` when `id` is not a safe profile id.
#[must_use]
pub fn folder_of(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    safe_folder(paths, id)
}

/// Validate that `name` can be used for a new profile (not blank/overlong/taken).
///
/// # Errors
///
/// [`ProfileError::BadName`] or [`ProfileError::NameTaken`], or the [`load`] errors.
pub fn check_new_name(paths: &GamePaths, name: &str) -> Result<String, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    Ok(name)
}

/// Create a hidden temporary staging folder under `shiv_profiles/` for
/// transactional profile imports (ignored by [`load`]).
///
/// # Errors
///
/// [`ProfileError::Unsupported`] on platforms without usable symlinks;
/// [`ProfileError::Io`] when creating the folder fails.
pub fn staging_dir(paths: &GamePaths) -> Result<PathBuf, ProfileError> {
    if !supported() {
        return Err(ProfileError::Unsupported);
    }
    let parent = root(paths);
    fs::create_dir_all(&parent)?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut n = 0usize;
    loop {
        let candidate = parent.join(format!(".import-{secs}-{n}"));
        if !candidate.exists() {
            fs::create_dir_all(&candidate)?;
            return Ok(candidate);
        }
        n += 1;
    }
}

/// Promote a staged `.import-*` folder under `shiv_profiles/` into a real
/// named profile without deleting `staged` on validation errors.
///
/// # Errors
///
/// [`ProfileError::BadName`], [`ProfileError::NameTaken`],
/// [`ProfileError::Unknown`] if `staged` is not a direct staging folder inside
/// `shiv_profiles/`, or [`ProfileError::Io`] on rename/index write failure.
pub fn commit_staged(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
) -> Result<Profile, ProfileError> {
    commit_staged_with_description(paths, staged, name, None)
}

/// Like [`commit_staged`], attaching an optional validated description.
///
/// # Errors
///
/// As [`commit_staged`], plus [`ProfileError::BadDescription`].
pub fn commit_staged_with_description(
    paths: &GamePaths,
    staged: &Path,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    let parent = root(paths);
    let valid_name = staged
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".import-") && crate::fs_util::is_plain_filename(n));
    let valid_dir = staged.parent() == Some(parent.as_path())
        && valid_name
        && fs::symlink_metadata(staged)
            .is_ok_and(|m| m.is_dir() && !crate::fs_util::is_dir_link(&m));
    if !valid_dir {
        return Err(ProfileError::Unknown);
    }
    let id = unique_id(paths, &name);
    let dest = folder(paths, &id);
    fs::rename(staged, &dest)?;
    let now = crate::timestamp::rfc3339_utc_now();
    match add(
        paths,
        Profile {
            id,
            name,
            description,
            created_at: Some(now),
            last_used: None,
        },
    ) {
        Ok(profile) => Ok(profile),
        Err(e) => {
            let _ = fs::rename(&dest, staged);
            Err(e)
        }
    }
}

fn read_index(paths: &GamePaths) -> Index {
    let mut index: Index = fs::read(root(paths).join(INDEX))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    index.profiles.retain(|p| is_safe_id(&p.id));
    index
}

fn write_index(paths: &GamePaths, index: &Index) -> Result<(), ProfileError> {
    let path = root(paths).join(INDEX);
    let bytes = serde_json::to_vec_pretty(index).map_err(io::Error::other)?;
    crate::fs_util::write_atomic(&path, &bytes)?;
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    crate::fs_util::create_dir_junction(target, at)
}

#[cfg(not(any(unix, windows)))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

#[cfg(unix)]
fn point_addons(paths: &GamePaths, id: &str) -> io::Result<()> {
    let target = Path::new(DIR).join(id);
    let tmp = paths.addons.with_file_name("addons.shiv-link");
    let _ = fs::remove_file(&tmp);
    link(&target, &tmp)?;
    fs::rename(&tmp, &paths.addons).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(windows)]
fn point_addons(paths: &GamePaths, id: &str) -> io::Result<()> {
    let target = folder(paths, id);
    let tmp = paths.addons.with_file_name("addons.shiv-link");
    let old = paths.addons.with_file_name("addons.shiv-old");
    if let Ok(meta) = fs::symlink_metadata(&tmp)
        && crate::fs_util::is_dir_link(&meta)
    {
        let _ = crate::fs_util::remove_dir_link(&tmp);
    }
    if let Ok(meta) = fs::symlink_metadata(&old)
        && crate::fs_util::is_dir_link(&meta)
    {
        let _ = crate::fs_util::remove_dir_link(&old);
    }
    link(&target, &tmp)?;
    let had_existing = match fs::symlink_metadata(&paths.addons) {
        Ok(meta) if crate::fs_util::is_dir_link(&meta) => {
            fs::rename(&paths.addons, &old).inspect_err(|_| {
                let _ = crate::fs_util::remove_dir_link(&tmp);
            })?;
            true
        }
        Ok(_) => {
            let _ = crate::fs_util::remove_dir_link(&tmp);
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "addons is not a directory link",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => {
            let _ = crate::fs_util::remove_dir_link(&tmp);
            return Err(e);
        }
    };
    if let Err(err) = fs::rename(&tmp, &paths.addons) {
        if had_existing {
            let _ = fs::rename(&old, &paths.addons);
        }
        let _ = crate::fs_util::remove_dir_link(&tmp);
        return Err(err);
    }
    if had_existing {
        let _ = crate::fs_util::remove_dir_link(&old);
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn point_addons(_paths: &GamePaths, _id: &str) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

fn same_dir_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if cfg!(windows)
        && let (Some(sa), Some(sb)) = (a.to_str(), b.to_str())
    {
        return sa.eq_ignore_ascii_case(sb);
    }
    false
}

fn active_id(paths: &GamePaths) -> Option<String> {
    let target = fs::read_link(&paths.addons).ok()?;
    let target = if target.is_relative() {
        paths.addons.parent()?.join(target)
    } else {
        target
    };
    let target = crate::fs_util::strip_windows_verbatim(&target);
    let root_dir = crate::fs_util::strip_windows_verbatim(&root(paths));
    let parent = target.parent()?;
    let matches_root = same_dir_path(parent, &root_dir)
        || fs::canonicalize(&root_dir)
            .ok()
            .map(|c| crate::fs_util::strip_windows_verbatim(&c))
            .is_some_and(|c| same_dir_path(parent, &c));
    matches_root
        .then(|| {
            target
                .file_name()?
                .to_str()
                .filter(|id| is_safe_id(id))
                .map(str::to_owned)
        })
        .flatten()
}

fn slug(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let s = s
        .split('-')
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if s.is_empty() { "profile".into() } else { s }
}

fn unique_id(paths: &GamePaths, name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while folder(paths, &id).exists() {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

fn clean_name(name: &str) -> Result<String, ProfileError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ProfileError::BadName(name.to_owned()));
    }
    Ok(name.to_owned())
}

fn clean_description(description: Option<&str>) -> Result<Option<String>, ProfileError> {
    let Some(raw) = description else {
        return Ok(None);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(ProfileError::BadDescription);
    }
    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' => ' ',
            other => other,
        })
        .collect();
    if normalized.chars().count() > MAX_DESCRIPTION {
        return Err(ProfileError::BadDescription);
    }
    Ok(Some(normalized))
}

fn collect_profile_dirs(paths: &GamePaths, id: &str) -> Result<Vec<PathBuf>, ProfileError> {
    let dir = if is_set_up(paths) {
        safe_folder(paths, id)
            .filter(|d| d.is_dir())
            .ok_or(ProfileError::Unknown)?
    } else if id == DEFAULT_ID {
        paths.addons.clone()
    } else {
        return Err(ProfileError::Unknown);
    };

    let mut dirs = Vec::new();
    if is_set_up(paths) {
        dirs.push(dir.clone());
        let is_active = active_id(paths).as_deref() == Some(id);
        let shards_root = dir.join(".shards");
        for shard in 2..=crate::addons::MAX_SHARDS {
            if let Some(name) = crate::addons::shard_name(shard) {
                let stored = shards_root.join(&name);
                if stored.is_dir() {
                    dirs.push(stored);
                } else if is_active
                    && let Some(live) = crate::addons::shard_dir(&paths.addons, shard)
                    && live.is_dir()
                {
                    dirs.push(live);
                }
            }
        }
    } else {
        for (_shard, sdir) in crate::addons::existing_shards(&paths.addons) {
            dirs.push(sdir);
        }
    }
    Ok(dirs)
}

/// Inspect a profile's mods in Source 2 load order along with enabled count and disk usage.
///
/// # Errors
///
/// Returns [`ProfileError::Unknown`] if `id` is not a valid existing profile directory.
pub fn inspect_profile(paths: &GamePaths, id: &str) -> Result<ProfileSummary, ProfileError> {
    let dirs = collect_profile_dirs(paths, id)?;
    let grouped: Vec<crate::sidecar::InstalledMod> =
        dirs.iter().flat_map(|d| crate::sidecar::group(d)).collect();
    let mut mods = Vec::with_capacity(grouped.len());
    let mut enabled_mods = 0usize;
    let mut total_bytes = 0u64;

    for m in grouped {
        let enabled = m.vpks.iter().any(|v| v.enabled);
        if enabled {
            enabled_mods += 1;
        }
        let mut pak_numbers: Vec<u32> = m.vpks.iter().filter_map(|v| v.pak).collect();
        pak_numbers.sort_unstable();
        pak_numbers.dedup();

        let mut mod_bytes = 0u64;
        for v in &m.vpks {
            if let Ok(meta) = fs::metadata(&v.file) {
                mod_bytes = mod_bytes.saturating_add(meta.len());
            }
            for chunk in &v.chunks {
                if let Ok(meta) = fs::metadata(chunk) {
                    mod_bytes = mod_bytes.saturating_add(meta.len());
                }
            }
        }
        total_bytes = total_bytes.saturating_add(mod_bytes);

        let entry = if let Some(sc) = &m.sidecar {
            ProfileModEntry {
                mod_id: sc.mod_id.clone(),
                name: sc.name.clone(),
                version: sc
                    .version_label
                    .clone()
                    .or_else(|| sc.version.clone())
                    .filter(|s| !s.is_empty()),
                enabled,
                pak_numbers,
                size_bytes: mod_bytes,
                source_name: sc.source.clone(),
                is_audio: sc.category.as_deref().is_some_and(|c| {
                    let lc = c.to_ascii_lowercase();
                    lc.contains("audio")
                        || lc.contains("sound")
                        || lc.contains("music")
                        || lc.contains("vo")
                }),
            }
        } else {
            let first = m
                .vpks
                .first()
                .and_then(|v| v.file.file_name())
                .map_or_default(|n| n.to_string_lossy().into_owned());
            let stem = first.strip_suffix(".disabled").unwrap_or(&first);
            ProfileModEntry {
                mod_id: format!("file:{stem}"),
                name: stem.to_owned(),
                version: None,
                enabled,
                pak_numbers,
                size_bytes: mod_bytes,
                source_name: None,
                is_audio: false,
            }
        };
        mods.push(entry);
    }

    mods.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| {
                let pa = a.pak_numbers.first().copied().unwrap_or(u32::MAX);
                let pb = b.pak_numbers.first().copied().unwrap_or(u32::MAX);
                pa.cmp(&pb)
            })
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });

    Ok(ProfileSummary {
        total_mods: mods.len(),
        enabled_mods,
        total_bytes,
        mods,
        gameinfo: crate::profile_gameinfo::load_profile_gameinfo(paths, id),
    })
}

/// Enable or disable `mod_id` inside profile `profile_id` (active or inactive)
/// across all of its shards.
///
/// # Errors
///
/// Returns [`ProfileError::Unknown`] if `profile_id` does not exist,
/// [`ProfileError::ModNotFound`] if `mod_id` is not in that profile, or
/// [`ProfileError::Addons`] / [`ProfileError::Io`] on rename errors.
pub fn set_mod_enabled(
    paths: &GamePaths,
    profile_id: &str,
    mod_id: &str,
    enabled: bool,
) -> Result<(), ProfileError> {
    let dirs = collect_profile_dirs(paths, profile_id)?;
    for dir in dirs {
        for m in crate::sidecar::group(&dir) {
            let matched = if let Some(sc) = &m.sidecar {
                sc.mod_id == mod_id
            } else if let Some(first) = m.vpks.first() {
                let name = first
                    .file
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned());
                let stem = name.strip_suffix(".disabled").unwrap_or(&name);
                format!("file:{stem}") == mod_id
            } else {
                false
            };
            if matched {
                for vpk in &m.vpks {
                    crate::addons::set_enabled(vpk, enabled)?;
                }
                return Ok(());
            }
        }
    }
    Err(ProfileError::ModNotFound(mod_id.to_owned()))
}

/// Whether profiles are turned on: `addons` is a link to one of ours.
#[must_use]
pub fn is_set_up(paths: &GamePaths) -> bool {
    supported() && active_id(paths).is_some()
}

/// How many mods a profile holds (grouped via sidecar or unmanaged VPK).
#[must_use]
pub fn mod_count(paths: &GamePaths, id: &str) -> usize {
    let Ok(dirs) = collect_profile_dirs(paths, id) else {
        return 0;
    };
    dirs.iter().map(|d| crate::sidecar::group(d).len()).sum()
}

fn adopt_existing_addons(paths: &GamePaths, index: &mut Index) -> Result<(), ProfileError> {
    let _guard = crate::install::InstallGuard::probe_and_lock_in_process(&paths.addons)?;
    let (id, name) = if index.profiles.is_empty() && !folder(paths, DEFAULT_ID).exists() {
        (DEFAULT_ID.to_owned(), "Default".to_owned())
    } else {
        (unique_id(paths, "Recovered"), "Recovered".to_owned())
    };
    let dest = folder(paths, &id);
    fs::rename(&paths.addons, &dest)?;
    let _ = adopt_real_shards(paths, &id);
    let now = crate::timestamp::rfc3339_utc_now();
    index.profiles.push(Profile {
        id: id.clone(),
        name,
        description: None,
        created_at: Some(now.clone()),
        last_used: Some(now),
    });
    let keep_id = if index.profiles.len() == 1 {
        id
    } else {
        index
            .profiles
            .iter()
            .find(|p| p.id != id)
            .map_or(id, |p| p.id.clone())
    };
    if let Err(e) = point_addons(paths, &keep_id) {
        let _ = fs::rename(&dest, &paths.addons);
        return Err(e.into());
    }
    sync_profile_shard_links(paths, &keep_id);
    let _ = crate::mount::sync_shard_mounts(paths);
    Ok(())
}

/// The profiles, setting profiles up on first use: a real `addons` folder
/// becomes the "Default" profile and `addons` turns into a link to it.
///
/// # Errors
///
/// [`ProfileError::Unsupported`] on a filesystem without usable symlinks;
/// [`ProfileError::ForeignLink`] when `addons` is a link Shiv did not
/// create; [`ProfileError::Io`] when the setup writes fail.
pub fn load(paths: &GamePaths) -> Result<Profiles, ProfileError> {
    if !supported() {
        return Err(ProfileError::Unsupported);
    }
    fs::create_dir_all(root(paths))?;
    let mut index = read_index(paths);
    let mut changed = false;

    let before = index.profiles.len();
    index
        .profiles
        .retain(|p| safe_folder(paths, &p.id).is_some_and(|dir| dir.is_dir()));
    changed |= index.profiles.len() != before;
    for entry in fs::read_dir(root(paths))?.flatten() {
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let is_dir = entry
            .file_type()
            .is_ok_and(|ft| ft.is_dir() || (ft.is_symlink() && entry.path().is_dir()));
        if is_safe_id(&id) && is_dir && !index.profiles.iter().any(|p| p.id == id) {
            index.profiles.push(Profile {
                name: id.clone(),
                id,
                description: None,
                created_at: None,
                last_used: None,
            });
            changed = true;
        }
    }

    let meta = fs::symlink_metadata(&paths.addons);
    match meta {
        Ok(m) if crate::fs_util::is_dir_link(&m) => {
            if active_id(paths).is_none() {
                return Err(ProfileError::ForeignLink(paths.addons.clone()));
            }
        }
        Ok(m) if m.is_dir() => {
            adopt_existing_addons(paths, &mut index)?;
            changed = true;
        }
        Ok(_) => return Err(ProfileError::ForeignLink(paths.addons.clone())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let id = index
                .profiles
                .first()
                .map_or(DEFAULT_ID, |p| p.id.as_str())
                .to_owned();
            let dir = folder(paths, &id);
            fs::create_dir_all(&dir)?;
            if !index.profiles.iter().any(|p| p.id == id) {
                let now = crate::timestamp::rfc3339_utc_now();
                index.profiles.push(Profile {
                    id: id.clone(),
                    name: "Default".into(),
                    description: None,
                    created_at: Some(now.clone()),
                    last_used: Some(now),
                });
                changed = true;
            }
            point_addons(paths, &id)?;
        }
        Err(e) => return Err(e.into()),
    }

    if changed {
        write_index(paths, &index)?;
    }
    let active = active_id(paths).ok_or_else(|| ProfileError::ForeignLink(paths.addons.clone()))?;
    Ok(Profiles {
        active,
        profiles: index.profiles,
    })
}

fn find<'a>(profiles: &'a Profiles, id: &str) -> Result<&'a Profile, ProfileError> {
    profiles
        .profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or(ProfileError::Unknown)
}

fn check_free(profiles: &Profiles, name: &str, except: Option<&str>) -> Result<(), ProfileError> {
    let taken = profiles
        .profiles
        .iter()
        .any(|p| Some(p.id.as_str()) != except && p.name.eq_ignore_ascii_case(name));
    if taken {
        Err(ProfileError::NameTaken(name.to_owned()))
    } else {
        Ok(())
    }
}

/// A new, empty profile.
///
/// # Errors
///
/// [`ProfileError::BadName`] for an unusable name; [`ProfileError::NameTaken`]
/// when one like it exists; [`ProfileError::Io`] when the folder or index
/// write fails.
pub fn create(paths: &GamePaths, name: &str) -> Result<Profile, ProfileError> {
    create_with_description(paths, name, None)
}

/// A new, empty profile with an optional description.
///
/// # Errors
///
/// As [`create`], plus [`ProfileError::BadDescription`].
pub fn create_with_description(
    paths: &GamePaths,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let profiles = load(paths)?;
    check_free(&profiles, &name, None)?;
    let id = unique_id(paths, &name);
    fs::create_dir_all(folder(paths, &id))?;
    let now = crate::timestamp::rfc3339_utc_now();
    append_profile(
        paths,
        profiles.profiles,
        Profile {
            id,
            name,
            description,
            created_at: Some(now),
            last_used: None,
        },
    )
}

fn append_profile(
    paths: &GamePaths,
    mut list: Vec<Profile>,
    profile: Profile,
) -> Result<Profile, ProfileError> {
    list.push(profile.clone());
    write_index(paths, &Index { profiles: list })?;
    Ok(profile)
}

fn add(paths: &GamePaths, profile: Profile) -> Result<Profile, ProfileError> {
    let index = read_index(paths);
    append_profile(paths, index.profiles, profile)
}

/// A new profile holding a copy of `id`'s mods. Files are copied (on
/// copy-on-write filesystems this costs no extra space) and never linked,
/// because repairs rewrite VPKs in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile; the name and io
/// errors as for [`create`].
pub fn duplicate(paths: &GamePaths, id: &str, name: &str) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    let source = find(&profiles, id)?;
    check_free(&profiles, &name, None)?;
    let new_id = unique_id(paths, &name);
    let dest = folder(paths, &new_id);
    if profiles.active == id {
        adopt_real_shards(paths, id)?;
        sync_profile_shard_links(paths, id);
        let _ = crate::profile_gameinfo::save_profile_gameinfo_for(paths, id, None);
    }
    if let Err(e) = copy_tree(&folder(paths, id), &dest) {
        let _ = fs::remove_dir_all(&dest);
        return Err(e.into());
    }
    let description = source.description.clone();
    let now = crate::timestamp::rfc3339_utc_now();
    append_profile(
        paths,
        profiles.profiles,
        Profile {
            id: new_id,
            name,
            description,
            created_at: Some(now),
            last_used: None,
        },
    )
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    let inside_shiv = from.file_name().is_some_and(|n| n == ".shiv");
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        if inside_shiv
            && entry.file_name().to_str().is_some_and(|name| {
                matches!(
                    name,
                    "lock" | "tmp" | "repair-backups" | "reset-backups" | "staging" | "quarantine"
                )
            })
        {
            continue;
        }
        let target = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Rename a profile in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::BadName`] and [`ProfileError::NameTaken`] as for
/// [`create`]; [`ProfileError::Io`] when the index write fails.
pub fn rename(paths: &GamePaths, id: &str, name: &str) -> Result<(), ProfileError> {
    let name = clean_name(name)?;
    let profiles = load(paths)?;
    find(&profiles, id)?;
    check_free(&profiles, &name, Some(id))?;
    let mut index = read_index(paths);
    if let Some(p) = index.profiles.iter_mut().find(|p| p.id == id) {
        p.name = name;
    }
    write_index(paths, &index)
}

/// Update a profile's display name and optional description in place.
///
/// # Errors
///
/// [`ProfileError::Unknown`], [`ProfileError::BadName`],
/// [`ProfileError::BadDescription`], [`ProfileError::NameTaken`], or [`ProfileError::Io`].
pub fn update(
    paths: &GamePaths,
    id: &str,
    name: &str,
    description: Option<&str>,
) -> Result<Profile, ProfileError> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let profiles = load(paths)?;
    find(&profiles, id)?;
    check_free(&profiles, &name, Some(id))?;
    let mut index = read_index(paths);
    let mut updated = None;
    if let Some(p) = index.profiles.iter_mut().find(|p| p.id == id) {
        p.name = name;
        p.description = description;
        updated = Some(p.clone());
    }
    write_index(paths, &index)?;
    updated.ok_or(ProfileError::Unknown)
}

/// Delete a profile and its mods. The active profile cannot be deleted.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::DeleteActive`] when it is the active one;
/// [`ProfileError::Io`] when the removal or index write fails.
pub fn delete(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let profiles = load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Err(ProfileError::DeleteActive);
    }
    let dir = safe_folder(paths, id).ok_or(ProfileError::Unknown)?;
    fs::remove_dir_all(dir)?;
    let mut index = read_index(paths);
    index.profiles.retain(|p| p.id != id);
    write_index(paths, &index)
}

/// Make `id` the active profile. The game must not be running.
///
/// # Errors
///
/// [`ProfileError::Unknown`] when `id` matches no profile;
/// [`ProfileError::Io`] when the `addons` link cannot be replaced.
pub fn switch(paths: &GamePaths, id: &str) -> Result<(), ProfileError> {
    let profiles = load(paths)?;
    find(&profiles, id)?;
    if profiles.active == id {
        return Ok(());
    }
    safe_folder(paths, id).ok_or(ProfileError::Unknown)?;
    let _guard = crate::install::InstallGuard::acquire(&paths.addons)?;
    crate::profile_gameinfo::save_profile_gameinfo_for(paths, &profiles.active, None)?;
    adopt_real_shards(paths, &profiles.active)?;
    point_addons(paths, id)?;
    sync_profile_shard_links(paths, id);
    if let Err(err) = crate::profile_gameinfo::apply_target_gameinfo(paths, id) {
        let _ = point_addons(paths, &profiles.active);
        sync_profile_shard_links(paths, &profiles.active);
        return Err(err);
    }
    let _ = crate::mount::sync_shard_mounts(paths);
    let mut index = read_index(paths);
    if let Some(p) = index.profiles.iter_mut().find(|p| p.id == id) {
        p.last_used = Some(crate::timestamp::rfc3339_utc_now());
        let _ = write_index(paths, &index);
    }
    Ok(())
}

fn shard_storage_dir(paths: &GamePaths, id: &str, shard: u32) -> Option<PathBuf> {
    let name = crate::addons::shard_name(shard)?;
    Some(folder(paths, id).join(".shards").join(name))
}

fn adopt_real_shards(paths: &GamePaths, active_id: &str) -> io::Result<()> {
    for shard in 2..=crate::addons::MAX_SHARDS {
        let Some(live) = crate::addons::shard_dir(&paths.addons, shard) else {
            continue;
        };
        let Ok(meta) = fs::symlink_metadata(&live) else {
            continue;
        };
        if meta.is_dir()
            && !crate::fs_util::is_dir_link(&meta)
            && let Some(dest) = shard_storage_dir(paths, active_id, shard)
        {
            if !dest.exists() {
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&live, &dest)?;
            } else if dest.is_dir() {
                copy_tree(&live, &dest)?;
                fs::remove_dir_all(&live)?;
            }
        }
    }
    Ok(())
}

fn sync_profile_shard_links(paths: &GamePaths, id: &str) {
    for shard in 2..=crate::addons::MAX_SHARDS {
        let Some(live) = crate::addons::shard_dir(&paths.addons, shard) else {
            continue;
        };
        let Some(stored) = shard_storage_dir(paths, id, shard) else {
            continue;
        };
        if let Ok(meta) = fs::symlink_metadata(&live)
            && crate::fs_util::is_dir_link(&meta)
        {
            #[cfg(windows)]
            let _ = crate::fs_util::remove_dir_link(&live);
            #[cfg(not(windows))]
            let _ = fs::remove_file(&live);
        }
        if stored.is_dir() && !live.exists() {
            #[cfg(unix)]
            {
                let rel = Path::new(DIR)
                    .join(id)
                    .join(".shards")
                    .join(crate::addons::shard_name(shard).unwrap_or_default());
                let _ = link(&rel, &live);
            }
            #[cfg(windows)]
            {
                let _ = link(&stored, &live);
            }
        }
    }
}

#[cfg(all(test, any(unix, windows)))]
#[path = "profiles_tests.rs"]
mod tests;
