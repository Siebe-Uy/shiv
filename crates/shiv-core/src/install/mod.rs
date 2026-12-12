//! Install and uninstall mods from zip, rar and 7z archives.
//!
//! The archive is extracted (only `.vpk` entries) into a staging directory inside
//! `<addons>/.shiv/tmp`, which lives on the same filesystem as `addons` so the final
//! moves are renames. Every entry path is validated before anything is written, the
//! staged VPKs are renamed to free `pakNN_dir.vpk` slots, and the sidecar is written
//! last. Entry-path validation is adapted from the old manager's `archive_extractor.rs`.

use std::cell::Cell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::addons::AddonsError;
use crate::game::{self, GamePaths};
use crate::sidecar::{self, Sidecar, SidecarError};

pub(super) const DISABLED_EXT: &str = ".disabled";
pub(super) const SHIV_DIR: &str = ".shiv";
pub(super) const TMP_DIR: &str = "tmp";

mod archive;
mod guard;
mod place;
mod replace;

pub use guard::{InstallGuard, InstallPermit};
pub use place::{
    install_local, install_local_with, install_local_with_cancel, uninstall, uninstall_with,
};
pub use replace::{
    BACKUP_DIR, Inspected, MatchReason, OVERLAP_THRESHOLD, Replaced, UpdateMatch, alike,
    find_update_target, inspect, look_alike, name_key, overlap, replace_local, replace_local_with,
    twin,
};

#[cfg(test)]
use archive::StagedVpk;
use archive::{Budget, Format, Staging, collect_vpks, detect_format, extract, extract_with_budget};
use place::{
    clean_stale_staging, foreign_occupants, install_files_to, place_and_record,
    place_and_record_with_mode,
};
#[cfg(test)]
use replace::plan_replacement;

#[cfg(test)]
use crate::addons;
#[cfg(all(test, unix))]
use guard::{LOCK_EX, LOCK_NB, LOCK_UN, flock};

thread_local! {
    static DISK_BYTES_WRITTEN: Cell<u64> = const { Cell::new(0) };
}

/// Bytes the install paths have written to disk on the calling thread
/// since the last [`reset_disk_bytes_written`]: staged extraction of an
/// archive and copied source files each add exactly what they wrote.
/// Files move into place with renames, which write nothing, so an
/// install that extracts an archive once counts each of its bytes
/// exactly once. `install_writes_each_archive_byte_once` pins that
/// number, and `install_writes_are_counted_and_placement_renames`
/// scans this module's source so a write site outside
/// `tally_disk_write` cannot appear unnoticed.
pub fn disk_bytes_written() -> u64 {
    DISK_BYTES_WRITTEN.with(Cell::get)
}

/// Zero the calling thread's [`disk_bytes_written`] counter.
pub fn reset_disk_bytes_written() {
    DISK_BYTES_WRITTEN.with(|c| c.set(0));
}

pub(super) fn tally_disk_write(bytes: u64) {
    DISK_BYTES_WRITTEN.with(|c| c.set(c.get() + bytes));
}

/// Default cap on total extracted bytes (decompression-bomb guard).
pub const MAX_EXTRACTED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
/// Default cap on archive entries.
pub const MAX_ENTRIES: usize = 100_000;
/// Bytes staged per file write while extracting, and the size of the read
/// buffer under the zip reader. The archive readers hand out small reads
/// (the zip entry reader returns 8 KiB a call), and writing them as they
/// come costs tens of thousands of small file writes on a large archive;
/// staging them into writes of this size measured 2.2× faster end to end
/// (`tests/install_probe.rs`, `docs/perf-results.md`).
const ENTRY_COPY_BYTES: usize = 256 * 1024;

/// What to do with a pak that already occupies a slot the pack names.
///
/// [`SlotChoice::Move`] moves that pak to the lowest free number above the
/// pack, and the pack takes the slot. [`SlotChoice::Replace`] removes a
/// look-alike and moves every other occupant the same way, so a plain
/// foreign pak is never deleted. `None` at [`install_files_in_slots`] does
/// neither: the call returns [`InstallError::NeedsChoice`] and leaves every
/// file where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotChoice {
    /// Move the occupant above the pack.
    Move,
    /// Remove look-alike occupants. Every other occupant is moved.
    Replace,
}

/// A pak sitting on a slot a pack install wants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotOccupant {
    /// `pakNN_dir.vpk` as it is on disk.
    pub file: String,
    pub slot: u32,
    /// The mod's name, or [`Self::file`] when the pak has no sidecar.
    pub label: String,
    /// The on-disk tree is at least half contained in the incoming pak, or
    /// each tree is at least three fifths of the other.
    pub look_alike: bool,
}

/// A pack install that finished, including which paks moved or were removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotPlaced {
    pub sidecar: Sidecar,
    /// `pak05_dir.vpk to pak08_dir.vpk`, for occupants that were moved.
    pub moved: Vec<String>,
    /// File names of occupants that were removed.
    pub replaced: Vec<String>,
}

/// The sentence a finished install shows. Empty when nothing moved or was removed.
#[must_use]
pub fn slot_note(placed: &SlotPlaced) -> String {
    let mut parts = Vec::new();
    if !placed.replaced.is_empty() {
        parts.push(format!("Replaced: {}.", placed.replaced.join(", ")));
    }
    if !placed.moved.is_empty() {
        parts.push(format!("Moved: {}.", placed.moved.join(", ")));
    }
    parts.join(" ")
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("Deadlock is running; close the game before changing mods")]
    GameRunning,
    #[error("already installing in another shiv")]
    AlreadyInstalling,
    #[error("install cancelled")]
    Cancelled,
    #[error("unsupported file (expected a .vpk, or a zip, rar or 7z archive)")]
    UnsupportedArchive,
    #[error("the archive contains no .vpk file")]
    NoVpk,
    #[error("unsafe path in archive: {0}")]
    UnsafePath(String),
    #[error("the addons folder already holds 99 paks")]
    AddonsFull,
    #[error("archive expands beyond the extraction limit")]
    TooLarge,
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("zip error: {0}")]
    Zip(#[source] Box<zip::result::ZipError>),
    #[cfg(not(target_arch = "wasm32"))]
    #[error("rar error: {0}")]
    Rar(#[source] Box<unrar::error::UnrarError>),
    #[cfg(target_arch = "wasm32")]
    #[error("rar extraction is not supported in WebAssembly")]
    RarUnsupported,
    #[error("7z error: {0}")]
    SevenZ(#[source] Box<sevenz_rust2::Error>),
    #[error(transparent)]
    Addons(Box<AddonsError>),
    #[error(transparent)]
    Sidecar(Box<SidecarError>),
    #[error("only mods installed from a file or adopted can be updated from a file")]
    NotLocal,
    #[error("the new file has {new} VPK(s) but the mod has {old}; install it as a new mod instead")]
    VpkCountMismatch { old: usize, new: usize },
    /// A pak this mod does not own is on a slot the pack names. Nothing was renamed.
    #[error("other mods use slots this pack needs")]
    NeedsChoice(Vec<SlotOccupant>),
}

macro_rules! impl_boxed_from {
    ($($src:ty => $variant:ident),+ $(,)?) => {
        $(
            impl From<$src> for InstallError {
                fn from(err: $src) -> Self {
                    Self::$variant(Box::new(err))
                }
            }
        )+
    };
}

impl_boxed_from!(
    zip::result::ZipError => Zip,
    sevenz_rust2::Error => SevenZ,
    AddonsError => Addons,
    SidecarError => Sidecar,
);

#[cfg(not(target_arch = "wasm32"))]
impl_boxed_from!(unrar::error::UnrarError => Rar);

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<InstallError>() <= 40);

pub(super) fn io_err(path: &Path) -> impl FnOnce(io::Error) -> InstallError + '_ {
    move |source| InstallError::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[derive(Debug, Clone)]
pub struct ModMeta {
    pub mod_id: String,
    pub name: String,
    pub version: Option<String>,
    pub version_label: Option<String>,
    pub thumbnail_url: Option<String>,
    /// Marked NSFW in the catalog (recorded in the sidecar).
    pub nsfw: bool,
    pub hero: Option<String>,
    pub category: Option<String>,
}

/// Extraction limits; injectable so tests do not need huge archives.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_entries: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: MAX_EXTRACTED_BYTES,
            max_entries: MAX_ENTRIES,
        }
    }
}

/// How installing archives for a `mod_id` handles an existing sidecar on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InstallMode {
    /// Replace any previously installed VPKs of `meta.mod_id` (stashing them
    /// for Restore previous). Used for fresh installs and updates.
    #[default]
    Replace,
    /// Keep previously installed VPKs of `meta.mod_id` on disk and append the
    /// newly extracted VPKs to the same sidecar.
    Append,
}

/// Install an archive ([`install_with`] with the real running-game check).
///
/// # Errors
///
/// As [`install_with_limits`].
pub fn install(archive: &Path, meta: ModMeta, paths: &GamePaths) -> Result<Sidecar, InstallError> {
    let guard = InstallGuard::acquire(&paths.addons)?;
    let root = paths.root.clone();
    install_with(
        archive,
        meta,
        paths,
        move || game::running_at(&root),
        guard.permit(),
    )
}

/// [`install`] with an injectable running-game check.
///
/// # Errors
///
/// As [`install_with_limits`].
pub fn install_with(
    archive: &Path,
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_with_limits(
        archive,
        meta,
        paths,
        game_running,
        Limits::default(),
        permit,
    )
}

/// [`install_with`] that aborts extraction and leaves the disk untouched once
/// `cancel` flips to `true`.
///
/// # Errors
///
/// As [`install_with_limits`], plus [`InstallError::Cancelled`].
pub fn install_with_cancel(
    archive: &Path,
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    cancel: &AtomicBool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_with_limits_cancel(
        archive,
        meta,
        paths,
        game_running,
        Limits::default(),
        cancel,
        permit,
    )
}

/// [`install_with`] with explicit extraction limits. Nothing is written
/// while the game runs; a refusal leaves the disk untouched.
///
/// # Errors
///
/// [`InstallError::GameRunning`] before anything is written;
/// [`InstallError::UnsupportedArchive`] when the file is no recognised
/// archive; [`InstallError::NoVpk`] when it holds no VPK;
/// [`InstallError::UnsafePath`] for an archive entry that escapes staging;
/// [`InstallError::TooLarge`] beyond `limits`; [`InstallError::AddonsFull`]
/// when every pak number is taken; the archive, io, addons and sidecar
/// errors for their respective failures.
pub fn install_with_limits(
    archive: &Path,
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    limits: Limits,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    let cancel = AtomicBool::new(false);
    install_with_limits_cancel(archive, meta, paths, game_running, limits, &cancel, permit)
}

/// [`install_with_limits`] that stops when `cancel` turns `true`.
///
/// # Errors
///
/// As [`install_with_limits`], plus [`InstallError::Cancelled`].
pub fn install_with_limits_cancel(
    archive: &Path,
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    limits: Limits,
    cancel: &AtomicBool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_with_limits_cancel_source(
        archive,
        meta,
        None,
        paths,
        game_running,
        limits,
        cancel,
        permit,
    )
}

pub(super) fn find_existing_sidecar(
    addons_dir: &Path,
    mod_id: &str,
) -> Result<Option<(PathBuf, Sidecar)>, InstallError> {
    for (_shard, dir) in crate::addons::existing_shards(addons_dir) {
        match sidecar::read(&dir, mod_id) {
            Ok(Some(sc)) => return Ok(Some((dir, sc))),
            Ok(None) | Err(SidecarError::Parse { .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal worker helper carrying optional local source name"
)]
pub(super) fn install_with_limits_cancel_source(
    archive: &Path,
    meta: ModMeta,
    source: Option<String>,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    limits: Limits,
    cancel: &AtomicBool,
    _permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallError::Cancelled);
    }
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    let addons_dir = paths.addons.as_path();
    clean_stale_staging(addons_dir);
    let format = detect_format(archive)?;

    // Validate mod id before writing; ignore a corrupt old sidecar so reinstall stays unblocked.
    let old = find_existing_sidecar(addons_dir, &meta.mod_id)?;

    let staging = Staging::create(addons_dir)?;
    extract(format, archive, staging.path(), limits, cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallError::Cancelled);
    }
    let staged = collect_vpks(staging.path())?;
    place_and_record(addons_dir, &staged, meta, source, old)
}

/// Install one or more mod archives as a single mod entry (`meta.mod_id`).
///
/// Each archive is validated and extracted into its own staging subdirectory
/// so identically named `pakNN_dir.vpk` files across archives never collide.
/// Under [`InstallMode::Append`], previously installed VPKs of `meta.mod_id`
/// stay on disk and the new VPKs are appended to the sidecar.
///
/// # Errors
///
/// As [`install_archives_with_limits_cancel`].
pub fn install_archives_with_cancel(
    archives: &[PathBuf],
    meta: ModMeta,
    mode: InstallMode,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    cancel: &AtomicBool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_archives_with_limits_cancel(
        archives,
        meta,
        mode,
        paths,
        game_running,
        Limits::default(),
        cancel,
        permit,
    )
}

/// [`install_archives_with_cancel`] with explicit extraction limits shared
/// across all archives in the batch.
///
/// # Errors
///
/// As [`install_with_limits_cancel`], plus [`InstallError::NoVpk`] when
/// `archives` is empty or any selected archive contains no VPK.
#[allow(
    clippy::too_many_arguments,
    reason = "public multi-archive install entrypoint mirroring install_with_limits_cancel"
)]
pub fn install_archives_with_limits_cancel(
    archives: &[PathBuf],
    meta: ModMeta,
    mode: InstallMode,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    limits: Limits,
    cancel: &AtomicBool,
    _permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallError::Cancelled);
    }
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    if archives.is_empty() {
        return Err(InstallError::NoVpk);
    }
    let formats: Vec<Format> = archives
        .iter()
        .map(|archive| detect_format(archive))
        .collect::<Result<Vec<_>, _>>()?;

    let addons_dir = paths.addons.as_path();
    clean_stale_staging(addons_dir);

    // Validate mod id before writing; ignore a corrupt old sidecar so reinstall stays unblocked.
    let old = find_existing_sidecar(addons_dir, &meta.mod_id)?;

    let staging = Staging::create(addons_dir)?;
    let mut budget = Budget {
        remaining: limits.max_bytes,
        exceeded: false,
    };
    let mut staged = Vec::new();
    for (idx, (archive, format)) in archives.iter().zip(formats).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let sub = staging.path().join(format!("{idx:04}"));
        fs::create_dir_all(&sub).map_err(io_err(&sub))?;
        extract_with_budget(format, archive, &sub, limits, &mut budget, cancel)?;
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let found = collect_vpks(&sub)?;
        if found.is_empty() {
            return Err(InstallError::NoVpk);
        }
        staged.extend(found);
    }
    place_and_record_with_mode(addons_dir, &staged, meta, None, None, old, mode)
}

/// Install several plain VPK files (already extracted, for example from an
/// interchange bundle) as one mod. Works like [`install_with`], minus the
/// archive step: the files are copied into staging under their own names,
/// so a pak-named VPK keeps its chunks (its `pakNN_<digits>.vpk` siblings
/// must be in `files` too).
///
/// # Errors
///
/// [`InstallError::GameRunning`] before anything is written;
/// [`InstallError::NoVpk`] when no file is a VPK; the io, addons and
/// sidecar errors as for [`install_with_limits`].
pub fn install_files(
    files: &[PathBuf],
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_files_to(
        files,
        meta,
        None,
        paths,
        game_running,
        None,
        None,
        None,
        permit,
    )
    .map(|placed| placed.sidecar)
}

pub(crate) fn install_files_with_notes(
    files: &[PathBuf],
    meta: ModMeta,
    notes: Option<String>,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    install_files_to(
        files,
        meta,
        notes,
        paths,
        game_running,
        None,
        None,
        None,
        permit,
    )
    .map(|placed| placed.sidecar)
}

/// Like [`install_files`], for a pack whose paks have a fixed load order
/// (CompLock: HUD++ is pak01): every VPK named `pakNN_dir.vpk` with NN in
/// `1..=reserved` goes to slot NN, whatever order the pack's paks are
/// installed in. A VPK of this same mod already in a wanted slot is moved
/// aside and then dropped with the old version. A VPK of another mod is
/// left untouched when `choice` is `None`, and the call returns
/// [`InstallError::NeedsChoice`]. [`SlotChoice::Move`] moves that pak to the
/// lowest free slot above `reserved` (its sidecar kept in step).
/// [`SlotChoice::Replace`] removes a look-alike and moves every other
/// occupant the same way. Other VPKs of the pack get free slots above
/// `reserved`. `permit`
/// is the install lock.
///
/// # Errors
///
/// As [`install_files`]; [`InstallError::NeedsChoice`] before anything is
/// renamed; [`InstallError::AddonsFull`] when nothing above `reserved` is
/// free for a VPK that has to move.
pub fn install_files_in_slots(
    files: &[PathBuf],
    meta: ModMeta,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    reserved: u32,
    choice: Option<SlotChoice>,
    permit: InstallPermit<'_>,
) -> Result<SlotPlaced, InstallError> {
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    let pre_grouped = if choice.is_none() {
        let mods = sidecar::group(&paths.addons);
        let occupants = foreign_occupants(&mods, files, &meta.mod_id, reserved);
        if !occupants.is_empty() {
            return Err(InstallError::NeedsChoice(occupants));
        }
        Some(mods)
    } else {
        None
    };
    install_files_to(
        files,
        meta,
        None,
        paths,
        || false,
        Some(reserved),
        choice,
        pre_grouped,
        permit,
    )
}

#[cfg(test)]
mod tests;
