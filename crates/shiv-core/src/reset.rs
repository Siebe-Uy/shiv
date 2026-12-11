//! Reset to release and Restore previous (issue #21): put back the version a
//! mod's source publishes, keeping the files it replaces so the reset can
//! be undone.
//!
//! A reset moves the mod's current files (dir VPKs, chunks, `.disabled`
//! names as they are) and a copy of its sidecar into
//! `<addons>/.shiv/backup/reset/<mod id>/<unix ns>/`, runs the caller's
//! install — the same download, verify and install path the mod came
//! through, so there is no second installer — and then returns the mod to
//! its load position and enabled state. A failed install moves the files
//! back. A catalog or GameBanana update stashes the files it replaces into
//! that same folder, after their pak numbers are already taken, so Restore
//! previous swaps those too. Restore previous swaps: the newest backup's
//! files return under their old names, and the files they displace become a
//! backup in turn. Both refuse while the game runs, before anything moves.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::addons;
use crate::game::GamePaths;
use crate::sidecar::{self, InstalledMod, Sidecar, SidecarError};

const RESET_DIR: &str = ".shiv/backup/reset";
const MANIFEST: &str = "manifest.json";

#[derive(Debug, thiserror::Error)]
pub enum ResetError {
    #[error("Deadlock is running")]
    GameRunning,
    #[error("no installed mod {0}")]
    NotFound(String),
    #[error("no earlier version of {0} is kept")]
    NoBackup(String),
    #[error("{0} is taken by another mod")]
    SlotTaken(String),
    #[error("the release did not install: {0}")]
    Install(String),
    #[error(transparent)]
    Sidecar(Box<SidecarError>),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl From<SidecarError> for ResetError {
    fn from(err: SidecarError) -> Self {
        Self::Sidecar(Box::new(err))
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ResetError>() <= 40);

/// The files a reset or restore moved aside, and how to put them back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// The backup's folder under `<addons>/.shiv/backup/reset/<mod id>/`.
    #[serde(skip)]
    pub dir: PathBuf,
    /// The sidecar the files belonged to.
    pub sidecar: Sidecar,
    /// The file names as they lay in addons, `.disabled` included.
    pub files: Vec<String>,
}

/// Reset `mod_id` to its release: back its files up, run `install` (which
/// installs the release under the same mod id), then restore the load
/// position and the enabled state it had. Returns the backup the replaced
/// files went to.
///
/// # Errors
///
/// [`ResetError::GameRunning`] before anything moves;
/// [`ResetError::NotFound`] when no installed mod has the id;
/// [`ResetError::Install`] when `install` fails — the files are back then;
/// the io and sidecar errors of moving files and writing the backup.
pub fn reset_with(
    paths: &GamePaths,
    mod_id: &str,
    game_running: impl Fn() -> bool,
    install: impl FnOnce() -> Result<(), String>,
    permit: crate::install::InstallPermit<'_>,
) -> Result<Backup, ResetError> {
    if game_running() {
        return Err(ResetError::GameRunning);
    }
    let addons = paths.addons.as_path();
    let current = find(addons, mod_id)?;
    let position = current.load_position();
    let was_disabled = !current.vpks.is_empty() && current.vpks.iter().all(|v| !v.enabled);
    let backup = move_aside(addons, &current)?;
    let _ = sidecar::remove(addons, mod_id);
    if let Err(e) = install() {
        let _ = put_back(addons, &backup);
        return Err(ResetError::Install(e));
    }
    settle(addons, mod_id, position, was_disabled, permit)?;
    Ok(backup)
}

/// Restore the newest backup of `mod_id`: its files return under their old
/// names with their sidecar, and the mod's current files become a backup
/// themselves (so a second restore swaps back).
///
/// # Errors
///
/// [`ResetError::GameRunning`] before anything moves;
/// [`ResetError::NoBackup`] when nothing is kept for the mod;
/// [`ResetError::SlotTaken`] when another mod took one of the old names —
/// nothing is changed then; the io and sidecar errors of moving files.
pub fn restore_previous(
    paths: &GamePaths,
    mod_id: &str,
    game_running: impl Fn() -> bool,
    _permit: crate::install::InstallPermit<'_>,
) -> Result<Sidecar, ResetError> {
    if game_running() {
        return Err(ResetError::GameRunning);
    }
    let addons = paths.addons.as_path();
    let previous =
        latest_backup(addons, mod_id).ok_or_else(|| ResetError::NoBackup(mod_id.into()))?;
    for name in &previous.files {
        if !crate::fs_util::is_plain_filename(name) {
            return Err(ResetError::SlotTaken(name.clone()));
        }
    }
    let current = find(addons, mod_id).ok();
    let own: std::collections::HashSet<PathBuf> = current
        .iter()
        .flat_map(|m| {
            m.vpks
                .iter()
                .flat_map(|v| std::iter::once(v.file.clone()).chain(v.chunks.iter().cloned()))
        })
        .collect();
    let own_slots: std::collections::BTreeSet<u32> = current
        .iter()
        .flat_map(|m| m.vpks.iter().filter_map(|v| v.pak))
        .chain(
            current
                .iter()
                .filter_map(|m| m.sidecar.as_ref())
                .flat_map(|s| {
                    s.vpks
                        .iter()
                        .filter_map(|v| crate::addons::parse_pak(v).map(|(n, _)| n))
                }),
        )
        .collect();
    let occupied = crate::pak_slot::occupied(addons).map_err(SidecarError::from)?;
    for name in &previous.files {
        let p = addons.join(name);
        let counterpart = counterpart_path(addons, name);
        let file_taken = (p.exists() && !own.contains(&p))
            || (counterpart.exists() && !own.contains(&counterpart));
        let enabled = name
            .strip_suffix(crate::addons::DISABLED_EXT)
            .unwrap_or(name);
        let slot_taken = crate::addons::parse_pak(enabled)
            .is_some_and(|(n, _)| occupied.contains(&n) && !own_slots.contains(&n));
        if file_taken || slot_taken {
            return Err(ResetError::SlotTaken(name.clone()));
        }
    }
    let displaced = match &current {
        Some(m) => Some(move_aside(addons, m)?),
        None => None,
    };
    if previous.sidecar.mod_id != mod_id {
        let _ = sidecar::remove(addons, mod_id);
    }
    if let Err(e) = put_back(addons, &previous) {
        if let Some(d) = &displaced {
            let _ = put_back(addons, d);
        }
        return Err(e);
    }
    Ok(previous.sidecar)
}

fn counterpart_path(addons: &Path, name: &str) -> PathBuf {
    match name.strip_suffix(crate::addons::DISABLED_EXT) {
        Some(enabled) => addons.join(enabled),
        None => addons.join(format!("{name}{}", crate::addons::DISABLED_EXT)),
    }
}

/// The newest backup kept for `mod_id`, if any (including legacy `replace_local` folders).
#[must_use]
pub fn latest_backup(addons: &Path, mod_id: &str) -> Option<Backup> {
    let root = addons.join(RESET_DIR).join(safe(mod_id));
    let mut dirs: Vec<PathBuf> = fs::read_dir(root)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let entry = e.ok()?;
            entry
                .file_type()
                .is_ok_and(|t| t.is_dir())
                .then(|| entry.path())
        })
        .filter(|p| p.join(MANIFEST).is_file())
        .collect();
    dirs.sort();
    if let Some(dir) = dirs.pop()
        && let Ok(text) = fs::read_to_string(dir.join(MANIFEST))
        && let Ok(mut backup) = serde_json::from_str::<Backup>(&text)
    {
        backup.dir = dir;
        return Some(backup);
    }
    latest_legacy_backup(addons, mod_id)
}

fn parse_legacy_backup_dir(dir_name: &str, safe_id: &str) -> Option<(u64, u32)> {
    let (secs_raw, rest) = dir_name.split_once('-')?;
    if secs_raw.is_empty() || !secs_raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let secs = secs_raw.parse::<u64>().ok()?;
    let seq = if rest == safe_id {
        0
    } else if let Some(sfx) = rest.strip_prefix(safe_id).and_then(|r| r.strip_prefix('-'))
        && !sfx.is_empty()
        && sfx.bytes().all(|b| b.is_ascii_digit())
    {
        sfx.parse::<u32>().ok()?
    } else {
        return None;
    };
    Some((secs, seq))
}

fn is_backup_vpk_name(name: &str) -> bool {
    let base = name
        .strip_suffix(crate::addons::DISABLED_EXT)
        .unwrap_or(name);
    crate::fs_util::is_plain_filename(name)
        && base.len() > ".vpk".len()
        && base
            .get(base.len() - 4..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".vpk"))
}

fn latest_legacy_backup(addons: &Path, mod_id: &str) -> Option<Backup> {
    let backup_root = addons
        .join(crate::sidecar::DIR)
        .join(crate::install::BACKUP_DIR);
    let safe_id = safe(mod_id);
    let mut candidates: Vec<(u64, u32, PathBuf, Vec<String>)> = fs::read_dir(backup_root)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                return None;
            }
            let path = entry.path();
            let dir_name = entry.file_name().to_str()?.to_owned();
            let (secs, seq) = parse_legacy_backup_dir(&dir_name, &safe_id)?;
            let mut vpk_files: Vec<String> = fs::read_dir(&path)
                .ok()?
                .flatten()
                .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
                .filter_map(|f| f.file_name().into_string().ok())
                .filter(|n| is_backup_vpk_name(n))
                .collect();
            if vpk_files.is_empty() {
                return None;
            }
            vpk_files.sort();
            Some((secs, seq, path, vpk_files))
        })
        .collect();
    candidates.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    let (_, _, dir, files) = candidates.pop()?;
    let mut vpks: Vec<String> = files
        .iter()
        .filter_map(|n| {
            let base = n.strip_suffix(crate::addons::DISABLED_EXT).unwrap_or(n);
            match addons::parse_pak(base) {
                Some((_, addons::PakKind::Chunk(_))) => None,
                _ => Some(base.to_owned()),
            }
        })
        .collect();
    vpks.sort();
    let sidecar = match sidecar::read(addons, mod_id).ok().flatten() {
        Some(mut sc) => {
            sc.vpks = vpks;
            sc.stamps = None;
            sc
        }
        None => Sidecar {
            mod_id: mod_id.to_owned(),
            name: mod_id.to_owned(),
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks,
            nsfw: Some(false),
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    };
    Some(Backup {
        dir,
        sidecar,
        files,
    })
}

fn find(addons: &Path, mod_id: &str) -> Result<InstalledMod, ResetError> {
    sidecar::group(addons)
        .into_iter()
        .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == mod_id))
        .ok_or_else(|| ResetError::NotFound(mod_id.into()))
}

fn move_aside(addons: &Path, m: &InstalledMod) -> Result<Backup, ResetError> {
    let Some(sidecar) = m.sidecar.clone() else {
        return Err(ResetError::NotFound(String::new()));
    };
    let files: Vec<PathBuf> = m
        .vpks
        .iter()
        .flat_map(|v| std::iter::once(v.file.clone()).chain(v.chunks.iter().cloned()))
        .collect();
    write_backup(addons, &sidecar, &files)
}

pub(crate) fn stash_files(
    addons: &Path,
    sidecar: &Sidecar,
    files: &[PathBuf],
) -> Result<(), ResetError> {
    if files.is_empty() {
        return Ok(());
    }
    write_backup(addons, sidecar, files)?;
    Ok(())
}

fn unique_stamp_dir(root: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut dir = root.join(format!("{nanos:020}"));
    let mut n = 0u32;
    while dir.exists() {
        n += 1;
        dir = root.join(format!("{nanos:020}-{n}"));
    }
    dir
}

pub(crate) fn adopt_replaced_backup(
    addons: &Path,
    key_mod_id: &str,
    previous_sidecar: &Sidecar,
    retired_dir: &Path,
    retired_files: &[String],
) -> Result<PathBuf, ResetError> {
    if retired_files.is_empty() {
        return Ok(retired_dir.to_path_buf());
    }
    let root = addons.join(RESET_DIR).join(safe(key_mod_id));
    fs::create_dir_all(&root).map_err(io(&root))?;
    let dir = unique_stamp_dir(&root);
    if fs::rename(retired_dir, &dir).is_err() {
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        for name in retired_files {
            let from = retired_dir.join(name);
            let to = dir.join(name);
            fs::rename(&from, &to).map_err(io(&from))?;
        }
        let _ = fs::remove_dir(retired_dir);
    }
    let mut sorted_files = retired_files.to_vec();
    sorted_files.sort();
    let backup = Backup {
        dir: dir.clone(),
        sidecar: previous_sidecar.clone(),
        files: sorted_files,
    };
    let manifest =
        serde_json::to_vec_pretty(&backup).map_err(|e| io(&dir)(std::io::Error::other(e)))?;
    crate::fs_util::write_atomic(&dir.join(MANIFEST), &manifest).map_err(io(&dir))?;
    Ok(dir)
}

fn write_backup(addons: &Path, sidecar: &Sidecar, files: &[PathBuf]) -> Result<Backup, ResetError> {
    let root = addons.join(RESET_DIR).join(safe(&sidecar.mod_id));
    let dir = unique_stamp_dir(&root);
    fs::create_dir_all(&dir).map_err(io(&dir))?;
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for file in files {
        let to = dir.join(file_name(file));
        if let Err(e) = fs::rename(file, &to) {
            for (from, to) in moved.iter().rev() {
                let _ = fs::rename(to, from);
            }
            let _ = fs::remove_dir(&dir);
            return Err(io(file)(e));
        }
        moved.push((file.clone(), to));
    }
    let backup = Backup {
        dir: dir.clone(),
        sidecar: sidecar.clone(),
        files: files.iter().map(|f| file_name(f)).collect(),
    };
    let manifest =
        serde_json::to_vec_pretty(&backup).map_err(|e| io(&dir)(std::io::Error::other(e)))?;
    if let Err(e) = crate::fs_util::write_atomic(&dir.join(MANIFEST), &manifest) {
        for (from, to) in moved.iter().rev() {
            let _ = fs::rename(to, from);
        }
        let _ = fs::remove_dir(&dir);
        return Err(io(&dir)(e));
    }
    Ok(backup)
}

fn put_back(addons: &Path, backup: &Backup) -> Result<(), ResetError> {
    for name in &backup.files {
        if !crate::fs_util::is_plain_filename(name) {
            return Err(ResetError::SlotTaken(name.clone()));
        }
        let to = addons.join(name);
        if to.exists() {
            return Err(ResetError::SlotTaken(name.clone()));
        }
    }
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    for name in &backup.files {
        let from = backup.dir.join(name);
        let to = addons.join(name);
        if let Err(e) = fs::rename(&from, &to) {
            for (orig_from, orig_to) in moved.iter().rev() {
                let _ = fs::rename(orig_to, orig_from);
            }
            return Err(io(&from)(e));
        }
        moved.push((from, to));
    }
    if let Err(e) = sidecar::write(addons, &backup.sidecar) {
        for (orig_from, orig_to) in moved.iter().rev() {
            let _ = fs::rename(orig_to, orig_from);
        }
        return Err(e.into());
    }
    let _ = fs::remove_file(backup.dir.join(MANIFEST));
    let _ = fs::remove_dir(&backup.dir);
    Ok(())
}

/// After the release installed: back to the load position the mod had, and
/// disabled again when it was.
fn settle(
    addons: &Path,
    mod_id: &str,
    position: u32,
    was_disabled: bool,
    permit: crate::install::InstallPermit<'_>,
) -> Result<(), ResetError> {
    let mods = sidecar::group(addons);
    if let Some(index) = mods
        .iter()
        .position(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == mod_id))
        && position != u32::MAX
        && mods[index].load_position() != position
    {
        sidecar::set_pak(addons, &mods, index, position, permit)?;
    }
    if was_disabled {
        for v in &find(addons, mod_id)?.vpks {
            addons::set_enabled(v, false).map_err(SidecarError::from)?;
        }
    }
    Ok(())
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> ResetError + '_ {
    move |source| ResetError::Io {
        path: path.to_path_buf(),
        source,
    }
}
