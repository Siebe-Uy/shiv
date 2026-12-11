//! `gameinfo.gi` resolution, backups, classification, and read/apply entrypoints.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use kv_parser::{ParseOptions, SourceDocument, SourceKind, SourceSite};
use serde::{Deserialize, Serialize};

use crate::game::GamePaths;

use super::catalog::path_key;
use super::edit::{edit, write_atomic};
use super::{BACKUP_SUFFIX, ConfigEntry, GAMEINFO_RECORD, ORIGINAL_SUFFIX, PerfError, io_err};

static GAMEINFO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serialize read-modify-replace operations on `gameinfo.gi` across the
/// installer, performance editor, mount repair, and vanilla launcher.
/// Never acquire `install::INSTALL_LOCK` while holding this guard.
pub(crate) fn lock_gameinfo() -> std::sync::MutexGuard<'static, ()> {
    GAMEINFO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn parse_options() -> ParseOptions {
    // Source 2 reads backslashes literally in gameinfo.gi.
    ParseOptions {
        allow_escape_sequences: false,
        ..ParseOptions::default()
    }
}

/// A symlinked file is read and written through to its target.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, PerfError> {
    crate::fs_util::resolve_file(path).map_err(io_err("resolve", path))
}

pub(crate) fn read_text(path: &Path) -> Result<String, PerfError> {
    let bytes = fs::read(path).map_err(io_err("read", path))?;
    String::from_utf8(bytes).map_err(|_| PerfError::NotText(path.to_path_buf()))
}

pub(crate) fn parse_doc(path: &Path, text: &str) -> Result<SourceDocument, PerfError> {
    SourceDocument::parse(text, parse_options())
        .map_err(|e| PerfError::unparsable(path, e.to_string()))
}

/// The site's path below the root key, or `None` for the root itself.
pub(crate) fn rel(site: &SourceSite) -> Option<&[String]> {
    site.path.split_first().map(|(_, rest)| rest)
}

/// Every value set in `gameinfo.gi`, as the file is now (a game update
/// rewrites it). Paths are below the `GameInfo` root; a key set more than
/// once reads as its last value, at its first position. `FileSystem` is not
/// a setting and is left out.
///
/// # Errors
///
/// [`PerfError::NotText`] when the file is not UTF-8; [`PerfError::Unparsable`]
/// when it is not a `KeyValues` document; [`PerfError::Io`] when it cannot be
/// read.
pub fn read_current(paths: &GamePaths) -> Result<Vec<ConfigEntry>, PerfError> {
    let path = resolve(&paths.gameinfo)?;
    let text = read_text(&path)?;
    let doc = parse_doc(&path, &text)?;
    let mut out: Vec<ConfigEntry> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for site in &doc.sites {
        let SourceKind::Scalar { value, .. } = &site.kind else {
            continue;
        };
        let Some(rel) = rel(site).filter(|r| !r.is_empty()) else {
            continue;
        };
        if rel.len() < 2 || rel[0].eq_ignore_ascii_case("FileSystem") {
            continue;
        }
        let key = path_key(rel);
        if let Some(&i) = seen.get(&key) {
            out[i].value = Some(value.clone());
        } else {
            seen.insert(key, out.len());
            out.push(ConfigEntry {
                path: rel.to_vec(),
                value: Some(value.clone()),
            });
        }
    }
    Ok(out)
}

/// Write `entries` into `gameinfo.gi`, changing only those paths. The file
/// as it was is copied to `gameinfo.gi.bak` first, and to `gameinfo.gi.shiv-orig`
/// the first time and again when the file on disk is a [`GameinfoState::Reset`].
/// The new text replaces the file through a temp file, keeping its permissions.
/// A read-only file, a file Shiv can't parse, or an entry it can't write safely
/// fails without touching anything. Applying values the file already has writes
/// nothing to `gameinfo.gi`.
///
/// # Errors
///
/// [`PerfError::ReadOnly`], [`PerfError::NotText`] or [`PerfError::Unparsable`]
/// for a file Shiv cannot safely edit — with nothing touched;
/// [`PerfError::Entry`] when a requested path cannot be written as asked;
/// [`PerfError::Io`] when the backup or replacement fails.
pub fn apply(paths: &GamePaths, entries: &[ConfigEntry]) -> Result<(), PerfError> {
    let _guard = lock_gameinfo();
    if crate::vanilla::is_active(paths) {
        return Err(PerfError::VanillaActive);
    }
    let path = resolve(&paths.gameinfo)?;
    let text = read_text(&path)?;
    let edited = edit(&path, &text, entries)?;
    if edited == text {
        return Ok(());
    }
    if let Some(error) = edit_error(&path) {
        return Err(if error.kind() == io::ErrorKind::PermissionDenied {
            PerfError::ReadOnly(path)
        } else {
            io_err("open", &path)(error)
        });
    }
    let meta = fs::metadata(&path).map_err(io_err("read", &path))?;
    let permissions = meta.permissions();
    backup_gameinfo(paths, &path, &text, &edited, &permissions)
        .map_err(io_err("replace", &path))?;
    write_atomic(&path, edited.as_bytes(), Some(permissions.clone()))?;
    if let Err(err) = store_gameinfo_record(&paths.addons, &edited, &edited) {
        let _ = write_atomic(&path, text.as_bytes(), Some(permissions));
        return Err(err);
    }
    Ok(())
}

/// Restore `gameinfo.gi` from `.shiv-orig` (or `.bak` if `.shiv-orig` is absent),
/// keeping the `Game citadel/addons` mount when `gameinfo.gi` currently mounts addons.
/// Returns `Ok(false)` when neither backup file exists.
///
/// # Errors
///
/// Same error contract as [`apply`].
pub fn restore_original(paths: &GamePaths) -> Result<bool, PerfError> {
    let _guard = lock_gameinfo();
    if crate::vanilla::is_active(paths) {
        return Err(PerfError::VanillaActive);
    }
    let path = resolve(&paths.gameinfo)?;
    let orig = sibling(&path, ORIGINAL_SUFFIX);
    let bak = sibling(&path, BACKUP_SUFFIX);
    let backup = if orig.exists() {
        &orig
    } else if bak.exists() {
        &bak
    } else {
        return Ok(false);
    };
    let text = read_text(&path)?;
    let restored = read_text(backup)?;
    let _ = parse_doc(backup, &restored)?;
    let restored = preserve_live_search_paths(&path, &text, backup, restored)?;
    if let Some(error) = edit_error(&path) {
        return Err(if error.kind() == io::ErrorKind::PermissionDenied {
            PerfError::ReadOnly(path)
        } else {
            io_err("open", &path)(error)
        });
    }
    let permissions = fs::metadata(&path)
        .map_err(io_err("read", &path))?
        .permissions();
    crate::fs_util::write_atomic_with_permissions(&bak, text.as_bytes(), Some(permissions.clone()))
        .map_err(io_err("replace", &path))?;
    write_atomic(&path, restored.as_bytes(), Some(permissions.clone()))?;
    if let Err(err) = store_gameinfo_record(&paths.addons, &restored, &restored) {
        let _ = write_atomic(&path, text.as_bytes(), Some(permissions));
        return Err(err);
    }
    Ok(true)
}

/// Write `.shiv-orig` (when absent or when the file on disk is a
/// [`GameinfoState::Reset`]) and rolling `.bak` beside `resolved_path`.
pub(crate) fn backup_gameinfo(
    paths: &GamePaths,
    resolved_path: &Path,
    text: &str,
    edited: &str,
    permissions: &fs::Permissions,
) -> io::Result<()> {
    let original = sibling(resolved_path, ORIGINAL_SUFFIX);
    let written = load_gameinfo_record(&paths.addons).map(|r| r.stamp);
    let state = classify_gameinfo(text, edited, written);
    if !original.exists() || state == GameinfoState::Reset {
        crate::fs_util::write_atomic_with_permissions(
            &original,
            text.as_bytes(),
            Some(permissions.clone()),
        )?;
    }
    crate::fs_util::write_atomic_with_permissions(
        &sibling(resolved_path, BACKUP_SUFFIX),
        text.as_bytes(),
        Some(permissions.clone()),
    )
}

/// Why `path` cannot be replaced the way [`apply`] writes it, or `None` when
/// the replace can proceed. This does not write.
///
/// `FILE_ATTRIBUTE_READONLY` (and a Unix mode with no write bits) makes that
/// replace return access denied, so it is reported and left set.
///
/// On Windows, a `GENERIC_WRITE` open can still fail with
/// `ERROR_SHARING_VIOLATION` when the attribute is clear because another handle
/// (such as Steam or the game) opened the file with
/// `FILE_SHARE_READ | FILE_SHARE_DELETE` and without `FILE_SHARE_WRITE`.
/// In that case, an atomic sibling rename can still succeed if `DELETE` access
/// is allowed and the parent directory accepts new temp files, without touching
/// `path`.
pub(crate) fn edit_error(path: &Path) -> Option<io::Error> {
    let resolved = match crate::fs_util::resolve_file(path) {
        Ok(p) => p,
        Err(error) => return Some(error),
    };
    let meta = match fs::metadata(&resolved) {
        Ok(meta) => meta,
        Err(error) => return Some(error),
    };
    if meta.permissions().readonly() {
        return Some(io::Error::new(io::ErrorKind::PermissionDenied, "read-only"));
    }
    match fs::OpenOptions::new().append(true).open(&resolved) {
        Ok(_) => None,
        Err(error) => sharing_replace_error(&resolved, error),
    }
}

#[cfg(not(windows))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches the Windows sharing-violation probe which returns None when rename can proceed"
)]
fn sharing_replace_error(_path: &Path, error: io::Error) -> Option<io::Error> {
    Some(error)
}

#[cfg(windows)]
fn sharing_replace_error(path: &Path, error: io::Error) -> Option<io::Error> {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;

    if error.raw_os_error() != Some(ERROR_SHARING_VIOLATION) {
        return Some(error);
    }
    if let Err(del_err) = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
    {
        return Some(del_err);
    }
    crate::fs_util::probe_writable_dir(path).err()
}

pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Where `apply` keeps `gameinfo.gi` as it was before Shiv changed it.
#[must_use]
pub fn original_backup_path(paths: &GamePaths) -> PathBuf {
    sibling(&paths.gameinfo, ORIGINAL_SUFFIX)
}

/// What [`classify_gameinfo`] says about the file on disk. The names and the
/// order are CompLock's `Gi` (Core.cs): same text, then the recorded write,
/// then whether the addons mount is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameinfoState {
    /// [`paths_same`] holds: the file is the expected text, or the same
    /// outside `SearchPaths` and it mounts `citadel/addons`.
    Ok,
    /// The file is still the bytes Shiv recorded, and the expected text has moved.
    Outdated,
    /// Not our bytes, and the addons mount is gone (a game update rewrote the file).
    Reset,
    /// Not our bytes, and the addons mount is still there.
    Edited,
}

/// Size and CRC-32 of a `gameinfo.gi` Shiv wrote. Compared the way CompLock
/// compares `GiSize` and `GiCrc`: UTF-8 length, then the IEEE CRC of those bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameinfoStamp {
    pub size: u64,
    pub crc: u32,
}

/// The recorded write plus the text it was checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameinfoRecord {
    pub stamp: GameinfoStamp,
    pub expected: Option<String>,
}

/// [`GameinfoStamp`] of `text` (its UTF-8 bytes).
#[must_use]
pub fn gameinfo_stamp(text: &str) -> GameinfoStamp {
    GameinfoStamp {
        size: text.len() as u64,
        crc: crate::complock::crc32(text.as_bytes()),
    }
}

fn normalize_eol(text: &str, crlf: bool) -> Cow<'_, str> {
    if crlf {
        if !text.contains('\n')
            || text
                .match_indices('\n')
                .all(|(i, _)| i > 0 && text.as_bytes()[i - 1] == b'\r')
        {
            Cow::Borrowed(text)
        } else {
            Cow::Owned(text.replace("\r\n", "\n").replace('\n', "\r\n"))
        }
    } else if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Splice the live `FileSystem/SearchPaths` `{ ... }` block into `target_text`
/// so perf restores and profile switches keep Grimoire, DMM, Deadworks, and
/// user search paths intact.
pub(crate) fn preserve_live_search_paths(
    live_path: &Path,
    live_text: &str,
    target_path: &Path,
    target_text: String,
) -> Result<String, PerfError> {
    let live_doc = parse_doc(live_path, live_text)?;
    let target_doc = parse_doc(target_path, &target_text)?;
    let unparsable_live = |e: kv_parser::KvError| PerfError::unparsable(live_path, e.to_string());
    let unparsable_target =
        |e: kv_parser::KvError| PerfError::unparsable(target_path, e.to_string());
    let live_sp = crate::health::search_paths_object(&live_doc).map_err(unparsable_live)?;
    let target_sp = crate::health::search_paths_object(&target_doc).map_err(unparsable_target)?;
    let live_mounted = crate::health::mounts_addons_in(&live_doc).map_err(unparsable_live)?;
    if let (Some((_, l_open, l_close)), Some((_, t_open, t_close))) = (live_sp, target_sp) {
        let live_block = &live_text[l_open..=l_close];
        let normalized_block = normalize_eol(live_block, target_text.contains("\r\n"));
        let mut out = String::with_capacity(
            target_text.len() - (t_close + 1 - t_open) + normalized_block.len(),
        );
        out.push_str(&target_text[..t_open]);
        out.push_str(&normalized_block);
        out.push_str(&target_text[t_close + 1..]);
        let _ = parse_doc(target_path, &out)?;
        return Ok(out);
    }
    if live_mounted && target_sp.is_none() {
        return Err(PerfError::unparsable(
            target_path,
            "gameinfo.gi has no FileSystem/SearchPaths section".to_owned(),
        ));
    }
    Ok(target_text)
}

/// CompLock's `Gi` choice (Core.cs): [`paths_same`] is `Ok`; otherwise a
/// recorded write whose size and CRC match `current` is `Outdated`; otherwise
/// an addons mount is `Edited` and its absence is `Reset`.
#[must_use]
pub fn classify_gameinfo(
    current: &str,
    expected: &str,
    written: Option<GameinfoStamp>,
) -> GameinfoState {
    if paths_same(current, expected) {
        return GameinfoState::Ok;
    }
    let stamp = gameinfo_stamp(current);
    if written.is_some_and(|w| w == stamp) {
        return GameinfoState::Outdated;
    }
    let has_addons = SourceDocument::parse(current, parse_options())
        .ok()
        .and_then(|doc| crate::health::mounts_any_addons_in(&doc).ok())
        .unwrap_or(false);
    if has_addons {
        GameinfoState::Edited
    } else {
        GameinfoState::Reset
    }
}

/// CompLock's `GameinfoPaths.Same`: identical text, or the same bytes outside
/// the `SearchPaths` block while `current` mounts `citadel/addons`.
#[must_use]
pub fn paths_same(current: &str, expected: &str) -> bool {
    if current == expected {
        return true;
    }
    let Ok(current_doc) = SourceDocument::parse(current, parse_options()) else {
        return false;
    };
    let Ok(expected_doc) = SourceDocument::parse(expected, parse_options()) else {
        return false;
    };
    let Ok(Some((c_start, _, c_close))) = crate::health::search_paths_object(&current_doc) else {
        return false;
    };
    let Ok(Some((e_start, _, e_close))) = crate::health::search_paths_object(&expected_doc) else {
        return false;
    };
    if current[..c_start] != expected[..e_start]
        || current[c_close + 1..] != expected[e_close + 1..]
    {
        return false;
    }
    crate::health::mounts_addons_in(&current_doc).unwrap_or(false)
}

/// The record from the last [`store_gameinfo_record`], if it is readable.
#[must_use]
pub fn load_gameinfo_record(addons: &Path) -> Option<GameinfoRecord> {
    let bytes = fs::read(record_path(addons)).ok()?;
    let raw: GameinfoRecordFile = serde_json::from_slice(&bytes).ok()?;
    Some(GameinfoRecord {
        stamp: GameinfoStamp {
            size: raw.size,
            crc: raw.crc,
        },
        expected: raw.expected,
    })
}

/// Remember `written` (size and CRC) and the `expected` text it was judged
/// against.
///
/// # Errors
///
/// [`PerfError::Io`] when the record cannot be written.
pub fn store_gameinfo_record(
    addons: &Path,
    written: &str,
    expected: &str,
) -> Result<(), PerfError> {
    let stamp = gameinfo_stamp(written);
    let file = GameinfoRecordFile {
        size: stamp.size,
        crc: stamp.crc,
        expected: Some(expected.to_owned()),
    };
    let path = record_path(addons);
    let bytes = serde_json::to_vec(&file)
        .map_err(|e| PerfError::io("encode", &path, io::Error::other(e)))?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_err("create", dir))?;
    }
    write_atomic(&path, &bytes, None)
}

fn record_path(addons: &Path) -> PathBuf {
    addons.join(".shiv").join(GAMEINFO_RECORD)
}

#[derive(Debug, Serialize, Deserialize)]
struct GameinfoRecordFile {
    size: u64,
    crc: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected: Option<String>,
}
