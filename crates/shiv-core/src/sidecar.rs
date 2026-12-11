//! Sidecar metadata linking installed VPKs to an API mod id and version.
//!
//! Files live in `<addons>/.shiv/<mod_id>.json`. `Sidecar::vpks` holds the
//! enabled-form file names (no `.disabled` suffix) so toggling a mod never
//! breaks the link.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

use serde::{Deserialize, Serialize};

use crate::addons::{self, AddonsError, InstalledVpk};
use crate::install::InstallPermit;

pub(crate) const DIR: &str = ".shiv";
const DISABLED_EXT: &str = ".disabled";

#[derive(Debug, thiserror::Error)]
pub enum SidecarError {
    #[error("invalid mod id {0:?}: only [A-Za-z0-9_-] allowed, non-empty")]
    InvalidModId(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("corrupt sidecar {path}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(transparent)]
    Addons(Box<AddonsError>),
    #[error("no such mod, or it is already managed by Shiv")]
    NotAdoptable,
    #[error("pak number {0} is outside 01..=99")]
    BadPak(u32),
    #[error("setting pak {pak} would push another VPK past 99")]
    PakPush { pak: u32 },
    #[error("the mods list has two VPKs on the same pak number")]
    DuplicatePak(u32),
    #[error("pak {0} is still named by a sidecar whose file is gone")]
    StalePak(u32),
    #[error("mod {0:?} is already linked to another installed mod")]
    AlreadyLinked(String),
    #[error("only unmanaged or local mods can be linked")]
    NotLinkable,
    #[error("reorder list does not match the movable mods on disk")]
    InvalidReorder,
}

impl From<AddonsError> for SidecarError {
    fn from(err: AddonsError) -> Self {
        Self::Addons(Box::new(err))
    }
}

// Windows `PathBuf` (`Wtf8Buf`) is 32 B, so two `{ path, source }` variants take 48 B.
#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<SidecarError>() <= 40);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<SidecarError>() <= 48);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sidecar {
    pub mod_id: String,
    pub name: String,
    pub version: Option<String>,
    /// Human-readable version or release date (`YYYY-MM-DD`, `"1.0.0"`), when
    /// `version` carries an opaque revision id or checksum; omitted from JSON
    /// when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_label: Option<String>,
    pub thumbnail_url: Option<String>,
    /// VPK file names without the `.disabled` suffix.
    pub vpks: Vec<String>,
    /// Whether the catalog marked the mod NSFW when it was installed.
    /// `None` in sidecars written before this field existed (unknown); not
    /// written when `None`, so older Shiv builds read new sidecars too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
    /// The hero the catalog lists the mod for, when it was installed. Together
    /// with `category` it tells which mods replace the same thing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Free text the user wrote about the mod. Not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// File name of the local file the mod was last installed or updated
    /// from; used to recognise a newer copy of the same file. Not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// What each of `vpks` looked like on disk when Shiv placed it, in the
    /// same order: the [`Stamp`] a later look compares against to tell a
    /// pristine install from a replaced or patched one. `None` in sidecars
    /// written before this field existed and for adopted mods (Shiv did not
    /// place their files); not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamps: Option<Vec<Stamp>>,
    /// `Some(true)` when the download that placed these files published no
    /// checksum. Absent for a checked download, a local file, and sidecars
    /// written before the flag existed. Not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unverified: Option<bool>,
    /// Download archive filenames installed for this mod, in install order.
    /// Absent in sidecars written before this field existed and for local or
    /// adopted mods; not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    /// User override locking this mod's pak load-order slot during reorders.
    /// `None` defers to the mod's default (`CompLock` mods default locked;
    /// other mods default unlocked). Not written when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_locked: Option<bool>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<Sidecar>() <= 352);

/// One installed VPK as it lay on disk: the bytes of the dir VPK and its
/// chunks together, and the latest modification time among them, in
/// nanoseconds since the Unix epoch. Renames (enable, disable, load order)
/// keep both; a file replaced, patched or partly rewritten changes the
/// time, and almost always the size. Read from metadata only, so taking
/// one costs no read of the bytes (the install wall-clock gate,
/// docs/perf-results.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub modified_ns: u64,
}

impl Stamp {
    /// The stamp of a dir VPK and its chunk files.
    ///
    /// # Errors
    ///
    /// [`SidecarError::Io`] when a file's metadata cannot be read.
    pub fn of_files<'a>(files: impl IntoIterator<Item = &'a Path>) -> Result<Stamp, SidecarError> {
        let mut stamp = Stamp {
            size: 0,
            modified_ns: 0,
        };
        for file in files {
            let meta = fs::metadata(file).map_err(|source| SidecarError::Io {
                path: file.to_path_buf(),
                source,
            })?;
            stamp.size += meta.len();
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
            stamp.modified_ns = stamp.modified_ns.max(modified);
        }
        Ok(stamp)
    }

    /// The stamp of an installed VPK as it lies now.
    ///
    /// # Errors
    ///
    /// As [`Stamp::of_files`].
    pub fn of_vpk(vpk: &InstalledVpk) -> Result<Stamp, SidecarError> {
        Stamp::of_files(
            std::iter::once(vpk.file.as_path()).chain(vpk.chunks.iter().map(PathBuf::as_path)),
        )
    }
}

/// Prefix of the ids Shiv gives mods that do not come from the catalog: a VPK
/// or archive installed from a local file, or a hand-added pak adopted in place.
pub const LOCAL_PREFIX: &str = "local-";

/// Whether `mod_id` names a local mod (see [`LOCAL_PREFIX`]), which has no
/// catalog entry, detail page or updates.
#[must_use]
pub fn is_local(mod_id: &str) -> bool {
    mod_id.starts_with(LOCAL_PREFIX)
}

/// A fresh local mod id (`local-<unix seconds>-<n>`) no sidecar in `addons` uses.
#[must_use]
pub fn new_local_id(addons: &Path) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    unused_local_id(&addons.join(DIR), secs)
}

/// The counter runs over u32, so a name no sidecar uses exists.
#[allow(
    clippy::expect_used,
    reason = "the counter is bounded by u32, so an unused id exists"
)]
fn unused_local_id(dir: &Path, secs: u64) -> String {
    (0..u32::MAX)
        .map(|n| format!("{LOCAL_PREFIX}{secs}-{n}"))
        .find(|id| !dir.join(format!("{id}.json")).exists())
        .expect("an unused local id")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledMod {
    pub sidecar: Option<Sidecar>,
    pub vpks: Vec<InstalledVpk>,
}

impl InstalledMod {
    /// The lowest pak number among its VPKs: where it sits in the load order
    /// (`u32::MAX` when none of them has a pak number).
    #[must_use]
    pub fn load_position(&self) -> u32 {
        self.vpks
            .iter()
            .filter_map(|v| v.pak)
            .min()
            .unwrap_or(u32::MAX)
    }

    /// Whether the mod counts as switched on: it has VPKs and all are enabled.
    #[must_use]
    pub fn is_enabled(&self) -> bool {
        !self.vpks.is_empty() && self.vpks.iter().all(|v| v.enabled)
    }
}

/// Enabled mods, other than `mod_id`, that the catalog lists for the same hero
/// and category: they replace the same thing, so only one can win in game.
/// Mods without a recorded hero (hand-added, or installed before it was
/// recorded) never count.
#[must_use]
pub fn conflicts<'a>(
    mods: &'a [InstalledMod],
    mod_id: &str,
    hero: &str,
    category: Option<&str>,
) -> Vec<&'a Sidecar> {
    mods.iter()
        .filter(|m| m.is_enabled())
        .filter_map(|m| m.sidecar.as_ref())
        .filter(|s| {
            s.mod_id != mod_id
                && s.hero.as_deref() == Some(hero)
                && s.category.as_deref() == category
        })
        .collect()
}

/// `(mod id, display name)` of the enabled mods that conflict with `mod_id`.
/// `kind_of` supplies a mod's `(hero, category)` when its sidecar records none
/// (installed before they were recorded), usually from the catalog.
pub fn conflicts_with(
    mods: &[InstalledMod],
    mod_id: &str,
    kind_of: impl Fn(&str) -> Option<(Option<String>, Option<String>)>,
) -> Vec<(String, String)> {
    let Some(me) = mods
        .iter()
        .filter_map(|m| m.sidecar.as_ref())
        .find(|s| s.mod_id == mod_id)
    else {
        return Vec::new();
    };
    let fallback = if me.hero.is_none() {
        kind_of(mod_id)
    } else {
        None
    };
    let my_hero = me
        .hero
        .as_deref()
        .or_else(|| fallback.as_ref().and_then(|(h, _)| h.as_deref()));
    let Some(hero) = my_hero else {
        return Vec::new();
    };
    let my_category = me
        .category
        .as_deref()
        .or_else(|| fallback.as_ref().and_then(|(_, c)| c.as_deref()));

    mods.iter()
        .filter(|m| m.is_enabled())
        .filter_map(|m| m.sidecar.as_ref())
        .filter(|s| {
            if s.mod_id == mod_id {
                return false;
            }
            if let Some(cand_hero) = s.hero.as_deref() {
                cand_hero == hero && s.category.as_deref() == my_category
            } else if let Some((Some(cand_hero), cand_cat)) = kind_of(&s.mod_id) {
                cand_hero == hero && cand_cat.as_deref() == my_category
            } else {
                false
            }
        })
        .map(|s| {
            let label = if s.name.is_empty() {
                &s.mod_id
            } else {
                &s.name
            };
            (s.mod_id.clone(), label.clone())
        })
        .collect()
}

fn validate(mod_id: &str) -> Result<(), SidecarError> {
    let ok = !mod_id.is_empty()
        && mod_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(SidecarError::InvalidModId(mod_id.to_owned()))
    }
}

fn path_for(addons: &Path, mod_id: &str) -> PathBuf {
    addons.join(DIR).join(format!("{mod_id}.json"))
}

const MAX_SIDECAR_BYTES: usize = 512 * 1024;

fn read_file(path: &Path) -> Result<Option<Sidecar>, SidecarError> {
    let bytes = match crate::fs_util::read_regular_bytes_limited(path, MAX_SIDECAR_BYTES) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(SidecarError::Io {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|source| SidecarError::Parse {
            path: path.to_path_buf(),
            source,
        })
}

/// Read the sidecar for `mod_id`. Missing is `Ok(None)`; corrupt is an error.
///
/// # Errors
///
/// [`SidecarError::InvalidModId`] when the id cannot name a file;
/// [`SidecarError::Parse`] when the sidecar exists but is not valid JSON
/// for a sidecar; [`SidecarError::Io`] when it cannot be read.
pub fn read(addons: &Path, mod_id: &str) -> Result<Option<Sidecar>, SidecarError> {
    validate(mod_id)?;
    read_file(&path_for(addons, mod_id))
}

/// Write the sidecar atomically (temp file in the same directory, then rename).
///
/// # Errors
///
/// [`SidecarError::InvalidModId`] when the id cannot name a file;
/// [`SidecarError::Io`] when the temp file cannot be written or renamed —
/// the temp file is removed then.
pub fn write(addons: &Path, sidecar: &Sidecar) -> Result<(), SidecarError> {
    validate(&sidecar.mod_id)?;
    let dir = addons.join(DIR);
    let io_err = |path: &Path, source| SidecarError::Io {
        path: path.to_path_buf(),
        source,
    };
    fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
    let json = serde_json::to_vec_pretty(sidecar).map_err(|source| SidecarError::Parse {
        path: dir.clone(),
        source,
    })?;
    let final_path = path_for(addons, &sidecar.mod_id);
    crate::fs_util::write_atomic(&final_path, &json).map_err(|e| io_err(&final_path, e))
}

/// Delete the sidecar file. Missing is success.
///
/// # Errors
///
/// [`SidecarError::InvalidModId`] when the id cannot name a file;
/// [`SidecarError::Io`] when the file exists and cannot be removed.
pub fn remove(addons: &Path, mod_id: &str) -> Result<(), SidecarError> {
    validate(mod_id)?;
    let path = path_for(addons, mod_id);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(SidecarError::Io { path, source }),
    }
}

/// Record a mod Shiv did not install (no sidecar) as a local mod named
/// `name`, so it can be named, noted and kept together. Only a sidecar is
/// written: the mod's files are not moved, renamed or changed.
///
/// # Errors
///
/// [`SidecarError::NotAdoptable`] when the mod already has a sidecar or has
/// no VPK files; the write errors as for [`write`].
pub fn adopt(
    addons: &Path,
    m: &InstalledMod,
    name: &str,
    notes: Option<String>,
) -> Result<Sidecar, SidecarError> {
    let mut vpks: Vec<String> = m.vpks.iter().filter_map(enabled_name).collect();
    vpks.sort();
    vpks.dedup();
    if m.sidecar.is_some() || vpks.is_empty() {
        return Err(SidecarError::NotAdoptable);
    }
    let sidecar = Sidecar {
        mod_id: new_local_id(addons),
        name: name.trim().to_owned(),
        version: None,
        version_label: None,
        thumbnail_url: None,
        vpks,
        nsfw: Some(false),
        hero: None,
        category: None,
        notes: notes.filter(|n| !n.trim().is_empty()),
        source: None,
        stamps: None,
        unverified: None,
        files: None,
        position_locked: None,
    };
    write(addons, &sidecar)?;
    Ok(sidecar)
}

/// Catalog or `GameBanana` metadata used to link an unmanaged or local mod in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkMeta {
    pub mod_id: String,
    pub name: String,
    pub version: Option<String>,
    pub version_label: Option<String>,
    pub thumbnail_url: Option<String>,
    pub nsfw: Option<bool>,
    pub hero: Option<String>,
    pub category: Option<String>,
}

/// Link an unmanaged or local (`local-*`) mod to a catalog/`GameBanana` mod
/// without moving or modifying its VPK files on disk.
///
/// Preserves existing notes, source, stamps, file records, and position lock
/// when migrating a `local-*` sidecar. Refuses before touching disk when
/// `meta.mod_id` is invalid, the mod has no VPKs, the mod is already linked to
/// a non-local id, or another installed mod already owns `meta.mod_id`.
///
/// # Errors
///
/// [`SidecarError::InvalidModId`], [`SidecarError::NotLinkable`],
/// [`SidecarError::AlreadyLinked`], or I/O/parse errors from reading or writing
/// sidecars.
pub fn link_mod(addons: &Path, m: &InstalledMod, meta: LinkMeta) -> Result<Sidecar, SidecarError> {
    validate(&meta.mod_id)?;
    let mut vpks: Vec<String> = m.vpks.iter().filter_map(enabled_name).collect();
    vpks.sort();
    vpks.dedup();
    if vpks.is_empty() {
        return Err(SidecarError::NotLinkable);
    }
    if let Some(existing) = &m.sidecar
        && !is_local(&existing.mod_id)
    {
        return Err(SidecarError::NotLinkable);
    }
    if read(addons, &meta.mod_id)?.is_some()
        || addons::overflow_shards(addons)
            .into_iter()
            .any(|(_, dir)| matches!(read(&dir, &meta.mod_id), Ok(Some(_))))
    {
        return Err(SidecarError::AlreadyLinked(meta.mod_id));
    }

    let shard_dir = shard_dir_of(addons, m);
    let prev = m.sidecar.as_ref();
    let trimmed_name = meta.name.trim();
    let name = if trimmed_name.is_empty() {
        prev.map(|s| s.name.clone())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| meta.mod_id.clone())
    } else {
        trimmed_name.to_owned()
    };
    let sidecar = Sidecar {
        mod_id: meta.mod_id,
        name,
        version: meta.version,
        version_label: meta.version_label,
        thumbnail_url: meta.thumbnail_url,
        vpks,
        nsfw: meta.nsfw,
        hero: meta.hero,
        category: meta.category,
        notes: prev.and_then(|s| s.notes.clone()),
        source: prev.and_then(|s| s.source.clone()),
        stamps: prev.and_then(|s| s.stamps.clone()),
        unverified: prev.and_then(|s| s.unverified),
        files: prev.and_then(|s| s.files.clone()),
        position_locked: prev.and_then(|s| s.position_locked),
    };
    write(&shard_dir, &sidecar)?;
    if let Some(old) = prev {
        let _ = remove(&shard_dir, &old.mod_id);
    }
    Ok(sidecar)
}

/// Persist or clear the load-order position lock for `mod_id` in its sidecar.
///
/// # Errors
///
/// [`SidecarError::NotAdoptable`] when no sidecar exists for `mod_id`;
/// otherwise read/write errors as for [`read`] and [`write`].
pub fn set_position_locked(
    addons: &Path,
    mod_id: &str,
    locked: Option<bool>,
) -> Result<Sidecar, SidecarError> {
    let mut sidecar = read(addons, mod_id)?.ok_or(SidecarError::NotAdoptable)?;
    if sidecar.position_locked == locked {
        return Ok(sidecar);
    }
    sidecar.position_locked = locked;
    write(addons, &sidecar)?;
    Ok(sidecar)
}

/// Record that `mod_id`'s download had no checksum to check.
///
/// # Errors
///
/// The read and write errors of [`read`] and [`write`].
pub fn mark_unverified(addons: &Path, mod_id: &str) -> Result<(), SidecarError> {
    let Some(mut sidecar) = read(addons, mod_id)? else {
        return Ok(());
    };
    if sidecar.unverified == Some(true) {
        return Ok(());
    }
    sidecar.unverified = Some(true);
    write(addons, &sidecar)
}

/// Record the downloaded archive file names installed for `mod_id`.
///
/// When `append` is `true`, new non-empty names are appended in order without
/// duplicating existing entries; when `false`, the recorded list is replaced.
///
/// # Errors
///
/// The read and write errors of [`read`] and [`write`].
pub fn record_files(
    addons: &Path,
    mod_id: &str,
    files: &[String],
    append: bool,
) -> Result<(), SidecarError> {
    let Some(mut sidecar) = read(addons, mod_id)? else {
        return Ok(());
    };
    let mut merged = if append {
        sidecar.files.clone().unwrap_or_default()
    } else {
        Vec::new()
    };
    for name in files {
        let trimmed = name.trim();
        if trimmed.is_empty() || merged.iter().any(|existing| existing == trimmed) {
            continue;
        }
        merged.push(trimmed.to_owned());
    }
    let next = (!merged.is_empty()).then_some(merged);
    if sidecar.files == next {
        return Ok(());
    }
    sidecar.files = next;
    write(addons, &sidecar)
}

/// Change the display name and notes of the mod `mod_id`. Only its sidecar
/// is rewritten; an empty name falls back to the id on screen.
///
/// # Errors
///
/// [`SidecarError::NotAdoptable`] when there is no sidecar to edit; the
/// read and write errors as for [`read`] and [`write`].
pub fn edit(
    addons: &Path,
    mod_id: &str,
    name: &str,
    notes: Option<String>,
) -> Result<Sidecar, SidecarError> {
    let mut sidecar = read(addons, mod_id)?.ok_or(SidecarError::NotAdoptable)?;
    name.trim().clone_into(&mut sidecar.name);
    sidecar.notes = notes.filter(|n| !n.trim().is_empty());
    write(addons, &sidecar)?;
    Ok(sidecar)
}

fn enabled_name(vpk: &InstalledVpk) -> Option<String> {
    let name = vpk.file.file_name()?.to_str()?;
    Some(name.strip_suffix(DISABLED_EXT).unwrap_or(name).to_owned())
}

/// All sidecars in `<addons>/.shiv`; only `<valid-id>.json` files are considered
/// and corrupt ones are skipped.
fn read_all(addons: &Path) -> Vec<Sidecar> {
    let Ok(entries) = fs::read_dir(addons.join(DIR)) else {
        return Vec::new();
    };
    let mut out = BTreeMap::new();
    for entry in entries.flatten() {
        let is_file = entry
            .file_type()
            .is_ok_and(|ft| ft.is_file() || (ft.is_symlink() && entry.path().is_file()));
        if !is_file {
            continue;
        }
        let path = entry.path();
        let Some(id) = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        if validate(id).is_err() {
            continue;
        }
        if let Ok(Some(s)) = read_file(&path)
            && s.mod_id == id
        {
            out.insert(s.mod_id.clone(), s);
        }
    }
    out.into_values().collect()
}

/// Group installed VPKs by sidecar. Sidecar mods come first (by mod id), then
/// unknown VPKs (by file name), each alone. A sidecar with no VPKs on disk is
/// omitted. Never fails: unreadable or corrupt sidecars leave their VPKs unknown.
pub fn group(addons: &Path) -> Vec<InstalledMod> {
    let Ok(vpks) = addons::list(addons) else {
        return Vec::new();
    };
    let mut by_name: HashMap<String, (usize, InstalledVpk)> = HashMap::with_capacity(vpks.len());
    let mut dupes: Vec<(String, usize, InstalledVpk)> = Vec::new();
    for (idx, v) in vpks.into_iter().enumerate() {
        if let Some(name) = enabled_name(&v) {
            match by_name.entry(name) {
                Entry::Vacant(e) => {
                    e.insert((idx, v));
                }
                Entry::Occupied(e) => {
                    dupes.push((e.key().clone(), idx, v));
                }
            }
        }
    }
    let mut out = Vec::new();
    for s in read_all(addons) {
        let mut mine: Vec<(usize, InstalledVpk)> = Vec::new();
        for name in &s.vpks {
            if let Some(entry) = by_name.remove(name) {
                mine.push(entry);
            }
        }
        if !dupes.is_empty() {
            dupes.retain(|(name, idx, v)| {
                if s.vpks.iter().any(|w| w == name) {
                    mine.push((*idx, v.clone()));
                    false
                } else {
                    true
                }
            });
        }
        if !mine.is_empty() {
            if mine.len() > 1 {
                mine.sort_by_key(|(idx, _)| *idx);
            }
            out.push(InstalledMod {
                sidecar: Some(s),
                vpks: mine.into_iter().map(|(_, v)| v).collect(),
            });
        }
    }
    let mut leftover: Vec<(String, usize, InstalledVpk)> = by_name
        .into_iter()
        .map(|(name, (idx, v))| (name, idx, v))
        .chain(dupes)
        .collect();
    leftover.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.extend(leftover.into_iter().map(|(_, _, v)| InstalledMod {
        sidecar: None,
        vpks: vec![v],
    }));
    // Load order: the engine mounts the lowest pak number first. The sort is
    // stable, so mods without a pak number stay last in the order above.
    out.sort_by_key(InstalledMod::load_position);
    out
}

/// Return the shard directory holding `m` (falling back to `addons`).
#[must_use]
pub fn shard_dir_of(addons: &Path, m: &InstalledMod) -> PathBuf {
    m.vpks
        .first()
        .and_then(|v| v.file.parent())
        .map_or_else(|| addons.to_path_buf(), Path::to_path_buf)
}

/// Find which shard directory under `addons` holds `mod_id`'s sidecar.
#[must_use]
pub fn find_mod_dir(addons: &Path, mod_id: &str) -> PathBuf {
    if matches!(read(addons, mod_id), Ok(Some(_))) {
        return addons.to_path_buf();
    }
    for (_shard, dir) in addons::overflow_shards(addons) {
        if matches!(read(&dir, mod_id), Ok(Some(_))) {
            return dir;
        }
    }
    addons.to_path_buf()
}

/// Group all installed mods across `addons` and any overflow shards (`addons2`..=`addons10`)
/// in Source 2 load order (shard 1 first, then shard 2..=10).
#[must_use]
pub fn group_all_shards(addons: &Path) -> Vec<InstalledMod> {
    let mut out = group(addons);
    for (_shard, dir) in addons::overflow_shards(addons) {
        out.extend(group(&dir));
    }
    out
}

/// Where [`move_mod`] puts a mod in the load order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    /// One place earlier.
    Up,
    /// One place later.
    Down,
    /// The very first place: it wins every conflict.
    Top,
    /// A 0-based place among the movable mods; past the last means last.
    To(usize),
}

/// Move `mods[index]` in the load order by renumbering paks, and keep the
/// sidecars pointing at the renamed files. `mods` is a [`group`] result.
/// Mods without a pak number (hand-added under another name) cannot move and
/// are not counted. Moving past either end does nothing. If recording the
/// new names fails, the file renames are undone.
///
/// # Errors
///
/// [`SidecarError::Addons`] when the renumbering plan cannot be built or a
/// rename fails — renames already done are undone; [`SidecarError::Io`]
/// when a sidecar cannot be rewritten.
pub fn move_mod(
    addons: &Path,
    mods: &[InstalledMod],
    index: usize,
    to: Move,
    _permit: InstallPermit<'_>,
) -> Result<(), SidecarError> {
    let Some(target_mod) = mods.get(index) else {
        return Ok(());
    };
    let shard_dir = shard_dir_of(addons, target_mod);
    let shard_mods: Vec<&InstalledMod> = mods
        .iter()
        .filter(|m| shard_dir_of(addons, m) == shard_dir)
        .collect();
    let mut order: Vec<&InstalledMod> = shard_mods
        .iter()
        .copied()
        .filter(|m| m.load_position() != u32::MAX)
        .collect();
    let Some(from) = order.iter().position(|o| std::ptr::eq(*o, target_mod)) else {
        return Ok(());
    };
    let target = match to {
        Move::Up => from.saturating_sub(1),
        Move::Down => (from + 1).min(order.len() - 1),
        Move::Top => 0,
        Move::To(n) => n.min(order.len() - 1),
    };
    if target == from {
        return Ok(());
    }
    let moved = order.remove(from);
    order.insert(target, moved);

    let flat: Vec<InstalledVpk> = order
        .iter()
        .flat_map(|m| {
            let mut vpks = m.vpks.clone();
            vpks.sort_by_key(|v| v.pak);
            vpks
        })
        .collect();
    let plan = addons::plan_reorder(&flat)?;
    apply_plan(&shard_dir, &order, &plan)
}

/// Give `mods[index]`'s VPKs `pak` as their pak numbers. A mod with several
/// VPKs takes `pak`, `pak + 1`, ... in its load order; every VPK of another
/// mod with a number at or above `pak` moves up by that many places, and
/// everything below stays, so no other mod changes its relative order. Files
/// are renamed in two phases and the sidecars are kept pointing at them,
/// with the same rollback as [`move_mod`]. A number outside `01..=99`, or one
/// that would push another VPK past 99 ([`SidecarError::PakPush`]), fails
/// before anything changes. Like [`move_mod`], a mod without a pak number
/// (a hand-added file under another name) is not movable and the call is a
/// no-op.
///
/// `mods` must come from [`group`], which never puts two VPKs on one pak
/// number; a slice that does is refused with [`SidecarError::DuplicatePak`]
/// instead of planning a rename that would overwrite a file.
///
/// # Errors
///
/// [`SidecarError::BadPak`] for a number outside `01..=99`;
/// [`SidecarError::PakPush`] when the move would push another VPK past 99;
/// [`SidecarError::DuplicatePak`] for a `mods` slice `group` did not build;
/// [`SidecarError::StalePak`] when a target number is named by a sidecar
/// whose file is not in `mods`;
/// the rename and sidecar errors as for [`move_mod`]. Every refusal happens
/// before the first rename.
pub fn set_pak(
    addons: &Path,
    mods: &[InstalledMod],
    index: usize,
    pak: u32,
    _permit: InstallPermit<'_>,
) -> Result<(), SidecarError> {
    let Some(target) = mods.get(index).filter(|m| m.load_position() != u32::MAX) else {
        return Ok(());
    };
    let shard_dir = shard_dir_of(addons, target);
    // Range first, so the block arithmetic below cannot overflow: a `pak`
    // within 01..=99 plus any VPK count stays far below `u64::MAX`.
    if pak == 0 || pak > addons::PAK_CAPACITY {
        return Err(SidecarError::BadPak(pak));
    }
    let take = u32::try_from(target.vpks.iter().filter(|v| v.pak.is_some()).count())
        .map_err(|_| SidecarError::PakPush { pak })?;
    if u64::from(pak) + u64::from(take) - 1 > u64::from(addons::PAK_CAPACITY) {
        return Err(SidecarError::PakPush { pak });
    }
    let shard_order: Vec<&InstalledMod> = mods
        .iter()
        .filter(|m| m.load_position() != u32::MAX && shard_dir_of(addons, m) == shard_dir)
        .collect();
    let mut ranked: Vec<(&InstalledVpk, bool)> = Vec::new();
    for m in &shard_order {
        let own = std::ptr::eq(*m, target);
        let mut vpks: Vec<&InstalledVpk> = m.vpks.iter().filter(|v| v.pak.is_some()).collect();
        vpks.sort_by_key(|v| v.pak);
        ranked.extend(vpks.into_iter().map(|v| (v, own)));
    }
    debug_assert!(ranked.iter().any(|(_, own)| *own), "target is ranked");
    let mut numbers: Vec<u32> = Vec::with_capacity(ranked.len());
    let mut nth = 0u32;
    for (v, own) in &ranked {
        let old = pak_of(v);
        let n = if *own {
            nth += 1;
            pak + nth - 1
        } else if old >= pak {
            old + take
        } else {
            old
        };
        if n > addons::PAK_CAPACITY {
            return Err(SidecarError::PakPush { pak });
        }
        numbers.push(n);
    }
    // Two VPKs landing on one number means the slice broke the invariant
    // `group` guarantees (two mods claiming the same pak number). A plan
    // with duplicate targets would rename one file onto another, so it
    // is refused before anything changes.
    let mut assigned = numbers.clone();
    assigned.sort_unstable();
    if assigned.windows(2).any(|w| w[0] == w[1]) {
        return Err(SidecarError::DuplicatePak(pak));
    }
    let occupied = crate::pak_slot::occupied(&shard_dir)?;
    let held: BTreeSet<u32> = ranked.iter().filter_map(|(v, _)| v.pak).collect();
    if let Some(&n) = numbers
        .iter()
        .find(|n| occupied.contains(n) && !held.contains(n))
    {
        return Err(SidecarError::StalePak(n));
    }
    let refs: Vec<&InstalledVpk> = ranked.iter().map(|(v, _)| *v).collect();
    let plan = addons::plan_renumber(&refs, &numbers)?;
    apply_plan(&shard_dir, &shard_order, &plan)
}

/// Give single VPKs new pak numbers, leaving every other file where it is:
/// each `(vpk, number)` renames that VPK with its chunks to `pakNN`, and the
/// sidecars in `mods` (a [`group`] result) follow. The numbers must be within
/// `01..=99`, unique, and free (or held by a VPK in `moves`). Same rollback as
/// [`move_mod`].
///
/// # Errors
///
/// [`SidecarError::BadPak`] for a number outside `01..=99`;
/// [`SidecarError::DuplicatePak`] when two moves target the same number;
/// [`SidecarError::StalePak`] when a target number is occupied by another file
/// or sidecar not in `moves`; otherwise as [`move_mod`].
pub fn renumber(
    addons: &Path,
    mods: &[InstalledMod],
    moves: &[(&InstalledVpk, u32)],
    _permit: InstallPermit<'_>,
) -> Result<(), SidecarError> {
    if moves.is_empty() {
        return Ok(());
    }
    let (vpks, numbers): (Vec<&InstalledVpk>, Vec<u32>) = moves.iter().copied().unzip();
    let mut seen = BTreeSet::new();
    for &n in &numbers {
        if n == 0 || n > addons::PAK_CAPACITY {
            return Err(SidecarError::BadPak(n));
        }
        if !seen.insert(n) {
            return Err(SidecarError::DuplicatePak(n));
        }
    }
    let occupied = crate::pak_slot::occupied(addons)?;
    let held: BTreeSet<u32> = vpks.iter().filter_map(|v| v.pak).collect();
    if let Some(&n) = numbers
        .iter()
        .find(|n| occupied.contains(n) && !held.contains(n))
    {
        return Err(SidecarError::StalePak(n));
    }
    let plan = addons::plan_renumber(&vpks, &numbers)?;
    let order: Vec<&InstalledMod> = mods.iter().collect();
    apply_plan(addons, &order, &plan)
}

/// One planned pak file rename produced by [`plan_reorder_mods`] or [`apply_reorder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PakRenamePreview {
    /// Index of the owning mod in the `mods` slice passed to the planner.
    pub mod_index: usize,
    pub mod_id: String,
    pub mod_name: String,
    /// Current dir VPK file name on disk (preserving `.disabled` when disabled).
    pub from_name: String,
    /// Resulting dir VPK file name on disk (preserving `.disabled` when disabled).
    pub to_name: String,
    pub from_pak: u32,
    pub to_pak: u32,
    pub disabled: bool,
    pub chunk_count: usize,
}

struct ShardReorderPlan<'a> {
    shard_dir: PathBuf,
    order: Vec<&'a InstalledMod>,
    plan: addons::ReorderPlan,
    held: BTreeSet<u32>,
    targets: Vec<u32>,
}

fn mod_display_key(m: &InstalledMod) -> (String, String) {
    if let Some(sc) = &m.sidecar {
        let name = if sc.name.trim().is_empty() {
            sc.mod_id.clone()
        } else {
            sc.name.clone()
        };
        return (sc.mod_id.clone(), name);
    }
    let file_name = m
        .vpks
        .first()
        .and_then(|v| v.file.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("unmanaged");
    let stem = m
        .vpks
        .first()
        .and_then(|v| v.file.file_stem())
        .and_then(|n| n.to_str())
        .unwrap_or(file_name);
    (format!("file:{file_name}"), stem.to_owned())
}

fn build_single_shard_reorder_plan<'a>(
    shard_dir: PathBuf,
    mods: &'a [InstalledMod],
    indices: &[usize],
    pinned_paks: &BTreeMap<usize, Vec<u32>>,
    previews: &mut Vec<PakRenamePreview>,
) -> Result<ShardReorderPlan<'a>, SidecarError> {
    let mut shard_pool = BTreeSet::new();
    let mut order_refs: Vec<&InstalledMod> = Vec::with_capacity(indices.len());
    let mut mod_vpks: Vec<(usize, Vec<&InstalledVpk>)> = Vec::with_capacity(indices.len());

    for &idx in indices {
        let m = &mods[idx];
        order_refs.push(m);
        let mut vpks: Vec<&InstalledVpk> = m.vpks.iter().filter(|v| v.pak.is_some()).collect();
        vpks.sort_by_key(|v| v.pak);
        for v in &vpks {
            let n = pak_of(v);
            if !shard_pool.insert(n) {
                return Err(SidecarError::DuplicatePak(n));
            }
        }
        mod_vpks.push((idx, vpks));
    }

    let mut claimed_pinned = BTreeSet::new();
    let mut normalized_pins: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for &(idx, ref vpks) in &mod_vpks {
        let Some(targets) = pinned_paks.get(&idx) else {
            continue;
        };
        if targets.len() != vpks.len() {
            return Err(SidecarError::InvalidReorder);
        }
        let mut sorted = targets.clone();
        sorted.sort_unstable();
        for &n in &sorted {
            if !shard_pool.contains(&n) {
                return Err(SidecarError::InvalidReorder);
            }
            if !claimed_pinned.insert(n) {
                return Err(SidecarError::DuplicatePak(n));
            }
        }
        normalized_pins.insert(idx, sorted);
    }

    let mut unlocked_pool = shard_pool
        .iter()
        .copied()
        .filter(|n| !claimed_pinned.contains(n));

    let mut ranked_refs: Vec<&InstalledVpk> = Vec::with_capacity(shard_pool.len());
    let mut target_paks: Vec<u32> = Vec::with_capacity(shard_pool.len());
    for &(idx, ref vpks) in &mod_vpks {
        let pin_targets = normalized_pins.get(&idx);
        for (pos, &vpk) in vpks.iter().enumerate() {
            let Some(to_pak) =
                pin_targets.map_or_else(|| unlocked_pool.next(), |pin| pin.get(pos).copied())
            else {
                return Err(SidecarError::InvalidReorder);
            };
            ranked_refs.push(vpk);
            target_paks.push(to_pak);
            let from_pak = pak_of(vpk);
            if from_pak != to_pak {
                let from_name = vpk
                    .file
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_owned();
                let to_name = format!("pak{to_pak:02}{}", from_name.get(5..).unwrap_or("_dir.vpk"));
                let (mod_id, mod_name) = mod_display_key(&mods[idx]);
                previews.push(PakRenamePreview {
                    mod_index: idx,
                    mod_id,
                    mod_name,
                    from_name,
                    to_name,
                    from_pak,
                    to_pak,
                    disabled: !vpk.enabled,
                    chunk_count: vpk.chunks.len(),
                });
            }
        }
    }

    let plan = addons::plan_renumber(&ranked_refs, &target_paks)?;
    Ok(ShardReorderPlan {
        shard_dir,
        order: order_refs,
        plan,
        held: shard_pool,
        targets: target_paks,
    })
}

fn build_shard_reorder_plans<'a>(
    addons: &Path,
    mods: &'a [InstalledMod],
    desired_indices: &[usize],
    pinned_paks: &BTreeMap<usize, Vec<u32>>,
) -> Result<(Vec<ShardReorderPlan<'a>>, Vec<PakRenamePreview>), SidecarError> {
    let movable: BTreeSet<usize> = mods
        .iter()
        .enumerate()
        .filter_map(|(idx, m)| (m.load_position() != u32::MAX).then_some(idx))
        .collect();
    if pinned_paks.keys().any(|idx| !movable.contains(idx)) {
        return Err(SidecarError::InvalidReorder);
    }
    let mut seen_indices = BTreeSet::new();
    for &idx in desired_indices {
        if !movable.contains(&idx) || !seen_indices.insert(idx) {
            return Err(SidecarError::InvalidReorder);
        }
    }
    if seen_indices.len() != movable.len() {
        return Err(SidecarError::InvalidReorder);
    }

    let mut shard_order: Vec<PathBuf> = Vec::new();
    let mut by_shard: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for &idx in desired_indices {
        let dir = shard_dir_of(addons, &mods[idx]);
        if !by_shard.contains_key(&dir) {
            shard_order.push(dir.clone());
        }
        by_shard.entry(dir).or_default().push(idx);
    }

    let mut plans = Vec::with_capacity(shard_order.len());
    let mut previews = Vec::new();
    for shard_dir in shard_order {
        if let Some(indices) = by_shard.remove(&shard_dir) {
            plans.push(build_single_shard_reorder_plan(
                shard_dir,
                mods,
                &indices,
                pinned_paks,
                &mut previews,
            )?);
        }
    }
    Ok((plans, previews))
}

/// Preview the exact pak file renames that [`apply_reorder`] will perform for
/// `desired_indices` while pinning every mod in `pinned_paks` to its target
/// pak number(s) within its shard. Does not touch the filesystem.
///
/// # Errors
///
/// [`SidecarError::InvalidReorder`] when `desired_indices` is not a permutation
/// of the movable mods in `mods` or `pinned_paks` names an invalid mod, wrong
/// VPK count, or slot outside the shard's pool; [`SidecarError::DuplicatePak`]
/// when two VPKs or two pinned targets share a pak number;
/// [`SidecarError::Addons`] when a rename cannot be planned.
pub fn plan_reorder_mods(
    addons: &Path,
    mods: &[InstalledMod],
    desired_indices: &[usize],
    pinned_paks: &BTreeMap<usize, Vec<u32>>,
) -> Result<Vec<PakRenamePreview>, SidecarError> {
    let (_, previews) = build_shard_reorder_plans(addons, mods, desired_indices, pinned_paks)?;
    Ok(previews)
}

/// Apply a full load-order permutation (`desired_indices`) while pinning every
/// mod in `pinned_paks` to its target pak number(s) within its shard. Validates
/// every shard against [`crate::pak_slot::occupied`] before renaming the first
/// file and rolls back on failure.
///
/// # Errors
///
/// As [`plan_reorder_mods`], plus [`SidecarError::StalePak`] when a target slot
/// is held by an orphaned sidecar, and rename/sidecar I/O errors as for
/// [`move_mod`].
pub fn apply_reorder(
    addons: &Path,
    mods: &[InstalledMod],
    desired_indices: &[usize],
    pinned_paks: &BTreeMap<usize, Vec<u32>>,
    _permit: InstallPermit<'_>,
) -> Result<Vec<PakRenamePreview>, SidecarError> {
    let (plans, previews) = build_shard_reorder_plans(addons, mods, desired_indices, pinned_paks)?;
    for shard in &plans {
        if shard.plan.moves.is_empty() {
            continue;
        }
        let occupied = crate::pak_slot::occupied(&shard.shard_dir)?;
        if let Some(&n) = shard
            .targets
            .iter()
            .find(|n| occupied.contains(n) && !shard.held.contains(n))
        {
            return Err(SidecarError::StalePak(n));
        }
    }
    for shard in &plans {
        if !shard.plan.moves.is_empty() {
            apply_plan(&shard.shard_dir, &shard.order, &shard.plan)?;
        }
    }
    Ok(previews)
}

/// The pak number of a ranked VPK. `ranked` only holds pak-numbered VPKs
/// (the loop that builds it filters `pak.is_some()`), so this cannot fail;
/// a panic here would mean the plan is built on a broken invariant.
#[allow(
    clippy::expect_used,
    reason = "ranked only holds pak-numbered VPKs; the filter is where it is built"
)]
fn pak_of(v: &addons::InstalledVpk) -> u32 {
    v.pak.expect("ranked holds pak-numbered VPKs")
}

#[derive(Serialize)]
struct SidecarRef<'a> {
    mod_id: &'a str,
    name: &'a str,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version_label: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thumbnail_url: &'a Option<String>,
    vpks: &'a [String],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nsfw: &'a Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hero: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    category: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notes: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: &'a Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stamps: &'a Option<Vec<Stamp>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unverified: &'a Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    files: &'a Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position_locked: &'a Option<bool>,
}

fn write_with_vpks_buf(
    dir: &Path,
    s: &Sidecar,
    vpks: &[String],
    json_buf: &mut Vec<u8>,
) -> Result<(), SidecarError> {
    validate(&s.mod_id)?;
    let io_err = |path: &Path, source| SidecarError::Io {
        path: path.to_path_buf(),
        source,
    };
    json_buf.clear();
    let view = SidecarRef {
        mod_id: &s.mod_id,
        name: &s.name,
        version: &s.version,
        version_label: &s.version_label,
        thumbnail_url: &s.thumbnail_url,
        vpks,
        nsfw: &s.nsfw,
        hero: &s.hero,
        category: &s.category,
        notes: &s.notes,
        source: &s.source,
        stamps: &s.stamps,
        unverified: &s.unverified,
        files: &s.files,
        position_locked: &s.position_locked,
    };
    serde_json::to_writer_pretty(&mut *json_buf, &view).map_err(|source| SidecarError::Parse {
        path: dir.to_path_buf(),
        source,
    })?;
    let final_path = dir.join(format!("{}.json", s.mod_id));
    crate::fs_util::write_atomic(&final_path, json_buf).map_err(|e| io_err(&final_path, e))
}

/// Apply `plan`'s renames, then keep the sidecars in `order` pointing at the
/// renamed files. On a failed sidecar write, the renames and the sidecars
/// written so far are undone.
fn apply_plan(
    addons: &Path,
    order: &[&InstalledMod],
    plan: &addons::ReorderPlan,
) -> Result<(), SidecarError> {
    addons::apply_moves(&plan.moves)?;

    let renames: HashMap<&str, &str> = plan
        .names
        .iter()
        .map(|(old, new)| (old.as_str(), new.as_str()))
        .collect();
    let dir = addons.join(DIR);
    let mut dir_created = false;
    let mut json_buf = Vec::with_capacity(512);
    let mut new_vpks: Vec<String> = Vec::new();
    let mut written: Vec<&Sidecar> = Vec::new();
    for s in order.iter().filter_map(|m| m.sidecar.as_ref()) {
        if !s
            .vpks
            .iter()
            .any(|name| renames.get(name.as_str()).is_some_and(|&new| new != name))
        {
            continue;
        }
        if !dir_created {
            fs::create_dir_all(&dir).map_err(|source| SidecarError::Io {
                path: dir.clone(),
                source,
            })?;
            dir_created = true;
        }
        new_vpks.clear();
        for name in &s.vpks {
            let next = renames.get(name.as_str()).copied().unwrap_or(name.as_str());
            new_vpks.push(next.to_owned());
        }
        if let Err(e) = write_with_vpks_buf(&dir, s, &new_vpks, &mut json_buf) {
            for old in written {
                let _ = write_with_vpks_buf(&dir, old, &old.vpks, &mut json_buf);
            }
            let undo: Vec<_> = plan
                .moves
                .iter()
                .map(|(f, t)| (t.clone(), f.clone()))
                .collect();
            let _ = addons::apply_moves(&undo);
            return Err(e);
        }
        written.push(s);
    }
    Ok(())
}
