// SPDX-License-Identifier: GPL-3.0-only
// Adapted from Deadlock Mod Manager's `mod_manager/repair_backup.rs` (GPL-3.0).
// Shiv has one flat addons folder, so the shard locators, profile folders and
// `VpkSnapshot` of the original are replaced by bare VPK file names and a local
// rollback list.

use crate::error::RepairError as Error;
use serde::{Deserialize, Serialize};
use shiv_core::timestamp::compact_utc_now;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const REPAIR_BACKUP_PREFIX: &str = "addons-backup-repair-";

/// Index format written by this version. Version 1 (no `version` field)
/// listed bare `files` only; version 2 adds `entries` with each file's target
/// folder, so a backup set can be restored without knowing where it came from.
const INDEX_VERSION: u32 = 2;
const INDEX_NAME: &str = "repair.json";

fn legacy_version() -> u32 {
    1
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupEntry {
    name: String,
    /// Folder the file lives in.
    target: PathBuf,
    /// Whether the file existed when the backup was taken. Restoring removes
    /// files that did not.
    existed: bool,
    /// Whether `target` existed; restoring removes it again when it is empty.
    target_existed: bool,
    #[serde(default)]
    modified: Option<SystemTime>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RepairBackupIndex {
    #[serde(default = "legacy_version")]
    version: u32,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    entries: Vec<BackupEntry>,
}

/// Accept only a bare file name (`pak03_dir.vpk`), never a path.
fn bare_file_name(value: &str) -> Result<&str, Error> {
    if value.is_empty()
        || Path::new(value).file_name().and_then(|name| name.to_str()) != Some(value)
    {
        return Err(Error::InvalidInput(format!(
            "Invalid VPK file name: {value}"
        )));
    }
    Ok(value)
}

/// Copy `files` (bare names inside `addons`) into a new, timestamped backup
/// folder under `directory`. The folder appears atomically: it is staged under
/// a temporary name and renamed once every copy is synced.
///
/// # Errors
///
/// Returns an error if a file name is invalid or duplicated, a source file is
/// missing, or filesystem I/O / index serialization fails.
pub fn create_repair_backup(
    addons: &Path,
    directory: &Path,
    files: &[String],
) -> Result<PathBuf, Error> {
    let targets: Vec<(&Path, &str)> = files.iter().map(|f| (addons, f.as_str())).collect();
    write_backup(directory, &targets, true, &[])
}

/// Back up `targets` (folder, bare file name), which may live in different
/// folders, into one new timestamped folder under `directory`. Files that do
/// not exist are recorded as absent, so [`restore_backup_set`] removes them
/// again; their names must still be unique within the set. `new_dirs` are
/// target folders the caller created for the change being backed up; a
/// restore removes them again once they are empty.
///
/// # Errors
///
/// Returns an error if a target filename is invalid or duplicated, a path is
/// non-regular, or staging/copying/renaming fails.
pub fn create_backup_set(
    directory: &Path,
    targets: &[(&Path, &str)],
    new_dirs: &[&Path],
) -> Result<PathBuf, Error> {
    write_backup(directory, targets, false, new_dirs)
}

fn write_backup(
    directory: &Path,
    targets: &[(&Path, &str)],
    require_existing: bool,
    new_dirs: &[&Path],
) -> Result<PathBuf, Error> {
    fs::create_dir_all(directory)?;
    let name = format!("{REPAIR_BACKUP_PREFIX}{}", compact_utc_now());
    let staging = tempfile::Builder::new()
        .prefix(".repair-")
        .tempdir_in(directory)?;
    let files_dir = staging.path().join("files");
    fs::create_dir_all(&files_dir)?;
    let mut entries: Vec<BackupEntry> = Vec::new();
    for (target, file) in targets {
        let file = bare_file_name(file)?;
        if entries.iter().any(|entry| entry.name == file) {
            return Err(Error::InvalidInput(format!(
                "Backup lists {file} more than once"
            )));
        }
        let source = target.join(file);
        let metadata = match fs::metadata(&source) {
            Ok(metadata) if metadata.is_file() => Some(metadata),
            Ok(_) => {
                return Err(Error::InvalidInput(format!(
                    "{} is not a file",
                    source.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && !require_existing => None,
            Err(error) => return Err(error.into()),
        };
        if metadata.is_some() {
            let destination = files_dir.join(file);
            fs::copy(&source, &destination)?;
            OpenOptions::new()
                .write(true)
                .open(destination)?
                .sync_all()?;
        }
        entries.push(BackupEntry {
            name: file.to_owned(),
            target: target.to_path_buf(),
            existed: metadata.is_some(),
            target_existed: target.is_dir() && !new_dirs.contains(target),
            modified: metadata.and_then(|metadata| metadata.modified().ok()),
        });
    }
    let index = RepairBackupIndex {
        version: INDEX_VERSION,
        files: targets.iter().map(|(_, file)| (*file).to_owned()).collect(),
        entries,
    };
    let index_path = staging.path().join(INDEX_NAME);
    fs::write(
        &index_path,
        serde_json::to_vec_pretty(&index)
            .map_err(|error| Error::BackupCreationFailed(error.to_string()))?,
    )?;
    OpenOptions::new()
        .write(true)
        .open(index_path)?
        .sync_all()?;
    let destination = directory.join(name);
    let staged = staging.keep();
    if let Err(error) = fs::rename(&staged, &destination) {
        // Best effort: the staged copy is useless without its final name.
        let _ = fs::remove_dir_all(&staged);
        return Err(error.into());
    }
    Ok(destination)
}

fn read_index(backup: &Path) -> Result<RepairBackupIndex, Error> {
    serde_json::from_slice(&fs::read(backup.join(INDEX_NAME))?)
        .map_err(|error| Error::BackupRestoreFailed(error.to_string()))
}

/// What [`restore_backup_set`] put back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreOutcome {
    /// Files written back from the backup.
    pub restored: Vec<PathBuf>,
    /// Files removed because they did not exist when the backup was taken.
    pub removed: Vec<PathBuf>,
}

/// Put every file of a [`create_backup_set`] backup back where it was,
/// overwriting the current file, and remove files that did not exist then.
/// Files whose bytes already match are left alone (their timestamp is reset).
/// Every copy is staged and synced beside its target before the first one
/// replaces anything, and each replacement is a rename. Restored files get
/// their original modification time.
///
/// # Errors
///
/// Returns an error if the backup index is missing/unsupported/invalid or
/// restoring any target file fails.
pub fn restore_backup_set(backup: &Path) -> Result<RestoreOutcome, Error> {
    restore_backup_set_except(backup, &[])
}

/// Whether `folder/name` and `path` name the same file, comparing the folders
/// after resolving links and `..` where they exist.
fn same_file_path(folder: &Path, name: &str, path: &Path) -> bool {
    if path.file_name().and_then(|n| n.to_str()) != Some(name) {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    match (fs::canonicalize(folder), fs::canonicalize(parent)) {
        (Ok(a), Ok(b)) => a == b,
        _ => folder == parent,
    }
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB compare buffers avoid per-file heap allocation"
)]
fn files_equal(a: &Path, b: &Path) -> bool {
    use std::io::Read as _;
    let (Ok(meta_a), Ok(meta_b)) = (fs::metadata(a), fs::metadata(b)) else {
        return false;
    };
    if !meta_a.is_file() || !meta_b.is_file() || meta_a.len() != meta_b.len() {
        return false;
    }
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else {
        return false;
    };
    let mut buf_a = [0u8; 64 * 1024];
    let mut buf_b = [0u8; 64 * 1024];
    loop {
        let Ok(na) = fa.read(&mut buf_a) else {
            return false;
        };
        if na == 0 {
            return fb.read(&mut buf_b[..1]).is_ok_and(|nb| nb == 0);
        }
        if fb.read_exact(&mut buf_b[..na]).is_err() || buf_a[..na] != buf_b[..na] {
            return false;
        }
    }
}

/// A file as a [`create_backup_set`] backup recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedFile {
    /// Where the file belongs, as the backup recorded it.
    pub path: PathBuf,
    /// Its bytes when the backup was taken; `None` when it did not exist.
    pub bytes: Option<Vec<u8>>,
    pub modified: Option<SystemTime>,
}

/// The backed-up copy of `path` in `backup`, or `None` when the set does not
/// list it.
///
/// # Errors
///
/// Returns an error if reading or parsing `repair.json`, validating entry
/// filenames, or reading the backed-up bytes fails.
pub fn saved_file(backup: &Path, path: &Path) -> Result<Option<SavedFile>, Error> {
    let index = read_index(backup)?;
    for entry in &index.entries {
        let name = bare_file_name(&entry.name)?;
        if !same_file_path(&entry.target, name, path) {
            continue;
        }
        let bytes = if entry.existed {
            Some(fs::read(backup.join("files").join(name))?)
        } else {
            None
        };
        return Ok(Some(SavedFile {
            path: entry.target.join(name),
            bytes,
            modified: entry.modified,
        }));
    }
    Ok(None)
}

/// [`restore_backup_set`] for every file except those at `skip`, which the
/// caller restores in its own way.
///
/// # Errors
///
/// Returns an error if the backup index is invalid/legacy or staging,
/// persisting, removing, or setting timestamps fails.
pub fn restore_backup_set_except(backup: &Path, skip: &[&Path]) -> Result<RestoreOutcome, Error> {
    let index = read_index(backup)?;
    if index.version < INDEX_VERSION || index.entries.is_empty() {
        return Err(Error::BackupRestoreFailed(format!(
            "{} does not record where its files belong",
            backup.display()
        )));
    }
    let mut staged = Vec::new();
    let mut touch = Vec::new();
    let mut removals = Vec::new();
    for entry in &index.entries {
        let name = bare_file_name(&entry.name)?;
        let destination = entry.target.join(name);
        if skip
            .iter()
            .any(|path| same_file_path(&entry.target, name, path))
        {
            continue;
        }
        if !entry.existed {
            if destination.exists() {
                removals.push(destination);
            }
            continue;
        }
        let source = backup.join("files").join(name);
        if files_equal(&source, &destination) {
            touch.push((destination, entry.modified));
            continue;
        }
        fs::create_dir_all(&entry.target)?;
        let mut file = tempfile::NamedTempFile::new_in(&entry.target)?;
        let mut src = fs::File::open(&source)?;
        std::io::copy(&mut src, &mut file)?;
        fs::set_permissions(file.path(), fs::metadata(&source)?.permissions())?;
        if let Some(modified) = entry.modified {
            file.as_file().set_modified(modified)?;
        }
        file.as_file().sync_all()?;
        staged.push((file, destination));
    }
    let mut outcome = RestoreOutcome::default();
    for (file, destination) in staged {
        file.persist(&destination)
            .map_err(|error| Error::BackupRestoreFailed(error.error.to_string()))?;
        outcome.restored.push(destination);
    }
    for (destination, modified) in touch {
        if let Some(modified) = modified
            && fs::metadata(&destination)?.modified().ok() != Some(modified)
        {
            OpenOptions::new()
                .write(true)
                .open(&destination)?
                .set_modified(modified)?;
        }
    }
    for destination in removals {
        fs::remove_file(&destination)?;
        outcome.removed.push(destination);
    }
    for entry in index.entries.iter().filter(|entry| !entry.target_existed) {
        // Fails while anything else is inside, which is what we want.
        let _ = fs::remove_dir(&entry.target);
    }
    Ok(outcome)
}

/// The newest restorable [`create_backup_set`] backup under `directory`.
///
/// # Errors
///
/// Returns an error if reading `directory` fails (missing directory yields `Ok(None)`).
pub fn latest_backup_set(directory: &Path) -> Result<Option<PathBuf>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut candidates = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        let is_backup = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(REPAIR_BACKUP_PREFIX));
        if is_backup {
            candidates.push(path);
        }
    }
    // The timestamp in the name is fixed width, so names sort by time.
    candidates.sort();
    Ok(candidates.into_iter().rev().find(|path| {
        read_index(path)
            .is_ok_and(|index| index.version >= INDEX_VERSION && !index.entries.is_empty())
    }))
}

/// Summary metadata for one restorable backup set on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSummary {
    pub name: String,
    pub path: PathBuf,
    pub created_label: String,
    pub file_count: usize,
    pub total_bytes: u64,
    pub files: Vec<String>,
}

/// Validate that `name` is a bare active repair backup directory name.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] if `name` contains path separators, `..`,
/// or does not begin with [`REPAIR_BACKUP_PREFIX`].
pub fn validate_backup_name(name: &str) -> Result<&str, Error> {
    let bare = bare_file_name(name)?;
    if !bare.starts_with(REPAIR_BACKUP_PREFIX) {
        return Err(Error::InvalidInput(format!(
            "Invalid backup directory name: {name}"
        )));
    }
    Ok(bare)
}

fn format_backup_label(name: &str) -> String {
    let suffix = name.strip_prefix(REPAIR_BACKUP_PREFIX).unwrap_or(name);
    let b = suffix.as_bytes();
    // Compact UTC stamps look like `20261120T123456123456789Z`.
    if b.len() >= 15
        && b[8] == b'T'
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[9..15].iter().all(u8::is_ascii_digit)
    {
        return format!(
            "{}-{}-{} {}:{}:{} UTC",
            &suffix[0..4],
            &suffix[4..6],
            &suffix[6..8],
            &suffix[9..11],
            &suffix[11..13],
            &suffix[13..15],
        );
    }
    suffix.to_owned()
}

/// List restorable version-2 repair backup sets under `directory`, newest first.
///
/// # Errors
///
/// Returns an error when reading `directory` fails (missing directory yields empty vec).
pub fn list_backup_sets(directory: &Path) -> Result<Vec<BackupSummary>, Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut items = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(REPAIR_BACKUP_PREFIX) {
            continue;
        }
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        let Ok(index) = read_index(&path) else {
            continue;
        };
        if index.version < INDEX_VERSION || index.entries.is_empty() {
            continue;
        }
        let files: Vec<String> = index.entries.iter().map(|e| e.name.clone()).collect();
        let files_dir = path.join("files");
        let mut total_bytes = 0u64;
        for f in &files {
            if let Ok(m) = fs::metadata(files_dir.join(f)) {
                total_bytes = total_bytes.saturating_add(m.len());
            }
        }
        items.push(BackupSummary {
            created_label: format_backup_label(&name),
            name,
            path,
            file_count: files.len(),
            total_bytes,
            files,
        });
    }
    items.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(items)
}

/// Delete a validated non-symlink backup set folder inside `directory`.
///
/// # Errors
///
/// Returns [`Error::InvalidInput`] on invalid backup names or symlinks, or I/O errors.
pub fn delete_backup_set(directory: &Path, name: &str) -> Result<(), Error> {
    let bare = validate_backup_name(name)?;
    let target = directory.join(bare);
    let meta = fs::symlink_metadata(&target)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(Error::InvalidInput(format!(
            "{} is not a real backup directory",
            target.display()
        )));
    }
    fs::remove_dir_all(&target)?;
    Ok(())
}

/// Remove `restored-*` backup sets and prune active `addons-backup-repair-*`
/// sets down to the newest `keep` entries.
pub fn prune_backups(directory: &Path, keep: usize) -> Result<(), Error> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut active = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with("restored-") {
            let _ = fs::remove_dir_all(&path);
        } else if name.starts_with(REPAIR_BACKUP_PREFIX) {
            active.push(path);
        }
    }
    active.sort();
    let drop_count = active.len().saturating_sub(keep);
    for old in active.into_iter().take(drop_count) {
        let _ = fs::remove_dir_all(&old);
    }
    Ok(())
}

/// Copy a backup's files back into `addons`. Refuses to overwrite anything:
/// the caller removes the repaired files first. On failure every file this
/// call created is removed again.
///
/// # Errors
///
/// Returns [`RepairError::BackupRestoreFailed`] if any destination file
/// already exists or reading the index fails, or an I/O error during copy.
pub fn restore_repair_backup(backup: &Path, addons: &Path) -> Result<(), Error> {
    let index = read_index(backup)?;
    let mut copies = Vec::new();
    for file in &index.files {
        let file = bare_file_name(file)?;
        let destination = addons.join(file);
        if destination.exists() {
            return Err(Error::BackupRestoreFailed(format!(
                "Repair restore would overwrite {}",
                destination.display()
            )));
        }
        copies.push((backup.join("files").join(file), destination));
    }
    fs::create_dir_all(addons)?;
    let mut created: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<(), Error> {
        for (source, destination) in &copies {
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(destination)?;
            created.push(destination.clone());
            std::io::copy(&mut fs::File::open(source)?, &mut output)?;
            output.sync_all()?;
        }
        Ok(())
    })();
    if result.is_err() {
        for path in &created {
            let _ = fs::remove_file(path);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_then_restore_round_trips() {
        let root = tempfile::tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        fs::write(addons.join("pak01_dir.vpk"), b"original").unwrap();

        let backup = create_repair_backup(
            &addons,
            &root.path().join("backups"),
            &["pak01_dir.vpk".to_string()],
        )
        .unwrap();
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(REPAIR_BACKUP_PREFIX)
        );

        fs::remove_file(addons.join("pak01_dir.vpk")).unwrap();
        restore_repair_backup(&backup, &addons).unwrap();
        assert_eq!(fs::read(addons.join("pak01_dir.vpk")).unwrap(), b"original");
    }

    #[test]
    fn restore_refuses_to_overwrite() {
        let root = tempfile::tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        fs::write(addons.join("pak01_dir.vpk"), b"original").unwrap();
        let backup = create_repair_backup(
            &addons,
            &root.path().join("backups"),
            &["pak01_dir.vpk".to_string()],
        )
        .unwrap();
        assert!(matches!(
            restore_repair_backup(&backup, &addons),
            Err(Error::BackupRestoreFailed(_))
        ));
    }

    #[test]
    fn rejects_paths_instead_of_file_names() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["../pak01_dir.vpk", "sub/pak01_dir.vpk", ""] {
            assert!(matches!(
                create_repair_backup(root.path(), &root.path().join("b"), &[bad.to_string()]),
                Err(Error::InvalidInput(_))
            ));
        }
    }

    #[test]
    fn backup_sets_restore_over_current_files_across_folders() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("kept.txt"), b"original").unwrap();
        let backup = create_backup_set(
            &root.path().join("backups"),
            &[(&a, "kept.txt"), (&b, "new.vpk")],
            &[],
        )
        .unwrap();
        let modified = fs::metadata(a.join("kept.txt"))
            .unwrap()
            .modified()
            .unwrap();

        fs::write(a.join("kept.txt"), b"changed").unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(b.join("new.vpk"), b"created later").unwrap();
        let outcome = restore_backup_set(&backup).unwrap();
        assert_eq!(outcome.restored, [a.join("kept.txt")]);
        assert_eq!(outcome.removed, [b.join("new.vpk")]);
        assert_eq!(fs::read(a.join("kept.txt")).unwrap(), b"original");
        assert_eq!(
            fs::metadata(a.join("kept.txt"))
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        // `b` did not exist when the backup was taken, so it goes again.
        assert!(!b.exists());
        // Restoring twice changes nothing.
        assert_eq!(
            restore_backup_set(&backup).unwrap(),
            RestoreOutcome::default()
        );
        assert_eq!(
            latest_backup_set(&root.path().join("backups")).unwrap(),
            Some(backup)
        );
    }

    #[test]
    fn version_one_backups_restore_only_through_the_addons_path() {
        let root = tempfile::tempdir().unwrap();
        let backup = root.path().join(format!("{REPAIR_BACKUP_PREFIX}old"));
        fs::create_dir_all(backup.join("files")).unwrap();
        fs::write(backup.join("files").join("pak01_dir.vpk"), b"v1").unwrap();
        fs::write(
            backup.join("repair.json"),
            br#"{"files":["pak01_dir.vpk"]}"#,
        )
        .unwrap();
        assert!(matches!(
            restore_backup_set(&backup),
            Err(Error::BackupRestoreFailed(_))
        ));
        assert_eq!(latest_backup_set(root.path()).unwrap(), None);
        let addons = root.path().join("addons");
        restore_repair_backup(&backup, &addons).unwrap();
        assert_eq!(fs::read(addons.join("pak01_dir.vpk")).unwrap(), b"v1");
    }

    #[test]
    fn backup_sets_reject_duplicate_names() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        assert!(matches!(
            create_backup_set(root.path(), &[(&a, "x.vpk"), (&b, "x.vpk")], &[]),
            Err(Error::InvalidInput(_))
        ));
    }

    #[test]
    fn prune_backups_keeps_newest_and_drops_restored_dirs() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        for name in [
            "addons-backup-repair-20260101T000001Z",
            "addons-backup-repair-20260101T000002Z",
            "addons-backup-repair-20260101T000003Z",
            "addons-backup-repair-20260101T000004Z",
            "restored-addons-backup-repair-20260101T000000Z",
        ] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        prune_backups(dir, 2).unwrap();
        assert!(
            !dir.join("restored-addons-backup-repair-20260101T000000Z")
                .exists()
        );
        assert!(!dir.join("addons-backup-repair-20260101T000001Z").exists());
        assert!(!dir.join("addons-backup-repair-20260101T000002Z").exists());
        assert!(dir.join("addons-backup-repair-20260101T000003Z").exists());
        assert!(dir.join("addons-backup-repair-20260101T000004Z").exists());
    }

    #[test]
    fn list_and_delete_backup_sets_validate_and_summarize() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("pak01_dir.vpk"), b"12345").unwrap();
        let backups = root.path().join("backups");
        let b1 = create_backup_set(&backups, &[(&a, "pak01_dir.vpk")], &[]).unwrap();
        let b1_name = b1.file_name().unwrap().to_str().unwrap().to_owned();

        let listed = list_backup_sets(&backups).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, b1_name);
        assert_eq!(listed[0].file_count, 1);
        assert_eq!(listed[0].total_bytes, 5);
        assert!(listed[0].created_label.ends_with("UTC"));

        assert!(matches!(
            delete_backup_set(&backups, "../backups"),
            Err(Error::InvalidInput(_))
        ));
        assert!(matches!(
            delete_backup_set(&backups, "other-dir"),
            Err(Error::InvalidInput(_))
        ));

        delete_backup_set(&backups, &b1_name).unwrap();
        assert!(list_backup_sets(&backups).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_backup_dirs_are_ignored_by_list_latest_and_prune() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a");
        fs::create_dir_all(&a).unwrap();
        fs::write(a.join("pak01_dir.vpk"), b"12345").unwrap();

        let outside = root.path().join("outside");
        let b_out = create_backup_set(&outside, &[(&a, "pak01_dir.vpk")], &[]).unwrap();

        let backups = root.path().join("backups");
        fs::create_dir_all(&backups).unwrap();
        std::os::unix::fs::symlink(
            &b_out,
            backups.join("addons-backup-repair-20260101T000001Z"),
        )
        .unwrap();
        std::os::unix::fs::symlink(&b_out, backups.join("restored-20260101T000001Z")).unwrap();

        assert!(list_backup_sets(&backups).unwrap().is_empty());
        assert!(latest_backup_set(&backups).unwrap().is_none());

        prune_backups(&backups, 0).unwrap();
        assert!(
            b_out.exists(),
            "target of symlinked backup must not be pruned"
        );
    }
}
