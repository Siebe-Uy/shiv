//! Slot allocation, pak placement, sidecar recording, and mod uninstallation.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::addons::{self, AddonsError, PakKind, parse_pak};
use crate::game::{self, GamePaths};
use crate::reset;
use crate::sidecar::{self, InstalledMod, Sidecar, SidecarError};

use super::archive::{StagedVpk, Staging, collect_vpks};
use super::replace::{source_name, vpk_paths};
use super::{
    DISABLED_EXT, InstallError, InstallGuard, InstallMode, InstallPermit, Limits, ModMeta,
    SHIV_DIR, SlotChoice, SlotOccupant, SlotPlaced, TMP_DIR, find_existing_sidecar,
    install_with_limits_cancel_source, io_err, look_alike, tally_disk_write,
};

#[allow(
    clippy::too_many_arguments,
    reason = "internal helper threading precomputed notes, slot mode, and cached mod group"
)]
pub(super) fn install_files_to(
    files: &[PathBuf],
    meta: ModMeta,
    notes: Option<String>,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    reserved: Option<u32>,
    choice: Option<SlotChoice>,
    pre_grouped: Option<Vec<InstalledMod>>,
    permit: InstallPermit<'_>,
) -> Result<SlotPlaced, InstallError> {
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    let addons_dir = paths.addons.as_path();
    clean_stale_staging(addons_dir);
    let old = find_existing_sidecar(addons_dir, &meta.mod_id)?;

    let staging = Staging::create(addons_dir)?;
    for file in files {
        let name = file
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .ok_or(InstallError::UnsupportedArchive)?;
        if !is_plain_vpk_name(name) {
            return Err(InstallError::UnsupportedArchive);
        }
        let copied = fs::copy(file, staging.path().join(name)).map_err(io_err(file))?;
        tally_disk_write(copied);
    }
    let staged = collect_vpks(staging.path())?;
    match reserved {
        None => place_and_record_with_notes(addons_dir, &staged, meta, notes, None, old).map(
            |sidecar| SlotPlaced {
                sidecar,
                moved: Vec::new(),
                replaced: Vec::new(),
            },
        ),
        Some(reserved) => place_in_slots(
            addons_dir,
            &staged,
            meta,
            reserved,
            choice,
            pre_grouped,
            permit,
        ),
    }
}

/// The slots `staged` wants under `reserved`: its own `pakNN` where NN is
/// within the pack's range, else `None` for a free slot above it.
fn wanted_slots(staged: &[StagedVpk], reserved: u32) -> Vec<Option<u32>> {
    staged
        .iter()
        .map(|v| v.original.filter(|n| (1..=reserved).contains(n)))
        .collect()
}

/// [`install_files_in_slots`]'s placement. `choice` of `None` with a foreign
/// pak on a wanted slot returns [`InstallError::NeedsChoice`] before a rename.
fn place_in_slots(
    addons_dir: &Path,
    staged: &[StagedVpk],
    meta: ModMeta,
    reserved: u32,
    choice: Option<SlotChoice>,
    pre_grouped: Option<Vec<InstalledMod>>,
    permit: InstallPermit<'_>,
) -> Result<SlotPlaced, InstallError> {
    if staged.is_empty() {
        return Err(InstallError::NoVpk);
    }
    let wanted = wanted_slots(staged, reserved);
    let claimed: BTreeSet<u32> = wanted.iter().flatten().copied().collect();
    let incoming = staged_by_slot(staged, reserved);
    let mut mods = pre_grouped.unwrap_or_else(|| sidecar::group(addons_dir));
    let occupants = occupants_in(&mods, &incoming, &meta.mod_id, &claimed);
    if !occupants.is_empty() && choice.is_none() {
        return Err(InstallError::NeedsChoice(occupants));
    }

    // Check free capacity above `reserved` before deleting any look-alike
    // occupants so Replace fails atomically on AddonsFull.
    let used = crate::pak_slot::occupied(addons_dir)?;
    let look_alikes: Vec<SlotOccupant> = if choice == Some(SlotChoice::Replace) {
        occupants
            .iter()
            .filter(|occupant| occupant.look_alike)
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let replaced_slots: BTreeSet<u32> = look_alikes.iter().map(|o| o.slot).collect();
    let above_slots: Vec<u32> = reserved.checked_add(1).map_or_default(|start| {
        (start..=addons::PAK_CAPACITY)
            .filter(|n| !used.contains(n) && !claimed.contains(n))
            .collect()
    });
    let to_move_count = mods
        .iter()
        .flat_map(|m| &m.vpks)
        .filter(|v| {
            v.pak
                .is_some_and(|n| claimed.contains(&n) && !replaced_slots.contains(&n))
        })
        .count();
    let unslotted_count = wanted.iter().filter(|s| s.is_none()).count();
    if to_move_count + unslotted_count > above_slots.len() {
        return Err(InstallError::AddonsFull);
    }

    let replaced = if look_alikes.is_empty() {
        Vec::new()
    } else {
        let names = remove_occupants(addons_dir, &mods, &look_alikes)?;
        for m in &mut mods {
            m.vpks
                .retain(|v| v.pak.is_none_or(|n| !replaced_slots.contains(&n)));
            if let Some(sc) = m.sidecar.as_mut() {
                sc.vpks.retain(|vname| {
                    parse_pak(vname).is_none_or(|(n, _)| !replaced_slots.contains(&n))
                });
            }
        }
        mods.retain(|m| !m.vpks.is_empty());
        names
    };
    let foreign_slots: BTreeSet<u32> = occupants.iter().map(|o| o.slot).collect();
    let mut above = above_slots.into_iter();
    let mut moves: Vec<(&addons::InstalledVpk, u32)> = Vec::new();
    let mut relocated = Vec::new();
    for vpk in mods.iter().flat_map(|m| &m.vpks) {
        if vpk.pak.is_some_and(|n| claimed.contains(&n)) {
            let to = above.next().ok_or(InstallError::AddonsFull)?;
            if vpk.pak.is_some_and(|n| foreign_slots.contains(&n))
                && let Some(name) = vpk.file.file_name().and_then(|n| n.to_str())
            {
                relocated.push(format!("{name} to pak{to:02}_dir.vpk"));
            }
            moves.push((vpk, to));
        }
    }
    let mut numbers = Vec::with_capacity(staged.len());
    for slot in &wanted {
        numbers.push(match slot {
            Some(n) => *n,
            None => above.next().ok_or(InstallError::AddonsFull)?,
        });
    }
    sidecar::renumber(addons_dir, &mods, &moves, permit)?;
    // Moving aside may have renamed this mod's own earlier files.
    let old = match sidecar::read(addons_dir, &meta.mod_id) {
        Ok(s) => s,
        Err(SidecarError::Parse { .. }) => None,
        Err(e) => return Err(e.into()),
    };
    let sidecar = place_numbered(addons_dir, staged, &numbers, meta, None, old)?;
    Ok(SlotPlaced {
        sidecar,
        moved: relocated,
        replaced,
    })
}

fn staged_by_slot(staged: &[StagedVpk], reserved: u32) -> BTreeMap<u32, &Path> {
    staged
        .iter()
        .filter_map(|v| {
            v.original
                .filter(|n| (1..=reserved).contains(n))
                .map(|n| (n, v.file.as_path()))
        })
        .collect()
}

pub(super) fn foreign_occupants(
    mods: &[InstalledMod],
    files: &[PathBuf],
    mod_id: &str,
    reserved: u32,
) -> Vec<SlotOccupant> {
    let incoming: BTreeMap<u32, &Path> = files
        .iter()
        .filter_map(|file| {
            let name = file.file_name().and_then(|n| n.to_str())?;
            let (n, kind) = parse_pak(name)?;
            matches!(kind, PakKind::Dir)
                .then_some(n)
                .filter(|n| (1..=reserved).contains(n))
                .map(|n| (n, file.as_path()))
        })
        .collect();
    let claimed: BTreeSet<u32> = incoming.keys().copied().collect();
    occupants_in(mods, &incoming, mod_id, &claimed)
}

fn occupants_in(
    mods: &[InstalledMod],
    incoming: &BTreeMap<u32, &Path>,
    mod_id: &str,
    claimed: &BTreeSet<u32>,
) -> Vec<SlotOccupant> {
    let mut occupants = Vec::new();
    for m in mods {
        if m.sidecar.as_ref().is_some_and(|s| s.mod_id == mod_id) {
            continue;
        }
        let label = m.sidecar.as_ref().map(|s| s.name.clone());
        for vpk in &m.vpks {
            let Some(slot) = vpk.pak.filter(|n| claimed.contains(n)) else {
                continue;
            };
            let Some(file) = vpk.file.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let remote = incoming.get(&slot).map_or_default(|p| vpk_paths(p));
            occupants.push(SlotOccupant {
                file: file.to_owned(),
                slot,
                label: label.clone().unwrap_or_else(|| file.to_owned()),
                look_alike: look_alike(&vpk_paths(&vpk.file), &remote),
            });
        }
    }
    occupants.sort_by_key(|o| o.slot);
    occupants
}

fn remove_occupants(
    addons_dir: &Path,
    mods: &[InstalledMod],
    occupants: &[SlotOccupant],
) -> Result<Vec<String>, InstallError> {
    let slots: BTreeSet<u32> = occupants.iter().map(|o| o.slot).collect();
    let mut replaced = Vec::new();
    for m in mods {
        let mut dropped = false;
        for vpk in &m.vpks {
            if vpk.pak.is_some_and(|n| slots.contains(&n)) {
                remove_if_exists(&vpk.file)?;
                for chunk in &vpk.chunks {
                    remove_if_exists(chunk)?;
                }
                if let Some(name) = vpk.file.file_name().and_then(|n| n.to_str()) {
                    replaced.push(name.to_owned());
                }
                dropped = true;
            }
        }
        let Some(sidecar) = &m.sidecar else {
            continue;
        };
        if !dropped {
            continue;
        }
        let mut updated = sidecar.clone();
        let keep: Vec<bool> = sidecar
            .vpks
            .iter()
            .map(|name| parse_pak(name).is_none_or(|(n, _)| !slots.contains(&n)))
            .collect();
        updated.vpks = sidecar
            .vpks
            .iter()
            .zip(&keep)
            .filter(|&(_, &k)| k)
            .map(|(name, _)| name.clone())
            .collect();
        if let Some(stamps) = &sidecar.stamps
            && stamps.len() == sidecar.vpks.len()
        {
            updated.stamps = Some(
                stamps
                    .iter()
                    .zip(&keep)
                    .filter(|&(_, &k)| k)
                    .map(|(&stamp, _)| stamp)
                    .collect(),
            );
        }
        if updated.vpks.is_empty() {
            sidecar::remove(addons_dir, &sidecar.mod_id)?;
        } else if updated.vpks.len() != sidecar.vpks.len() {
            sidecar::write(addons_dir, &updated)?;
        }
    }
    Ok(replaced)
}

struct RecordSpec {
    meta: ModMeta,
    notes: Option<String>,
    source: Option<String>,
    old: Option<(PathBuf, Sidecar)>,
    mode: InstallMode,
}

/// The shared tail of the install paths: give the staged VPKs free pak
/// slots, move them in and record the sidecar, then drop the replaced
/// files of an earlier version of the same mod.
pub(super) fn place_and_record(
    addons_dir: &Path,
    staged: &[StagedVpk],
    meta: ModMeta,
    source: Option<String>,
    old: Option<(PathBuf, Sidecar)>,
) -> Result<Sidecar, InstallError> {
    place_and_record_with_mode(
        addons_dir,
        staged,
        meta,
        None,
        source,
        old,
        InstallMode::Replace,
    )
}

fn place_and_record_with_notes(
    addons_dir: &Path,
    staged: &[StagedVpk],
    meta: ModMeta,
    notes: Option<String>,
    source: Option<String>,
    old: Option<(PathBuf, Sidecar)>,
) -> Result<Sidecar, InstallError> {
    place_and_record_with_mode(
        addons_dir,
        staged,
        meta,
        notes,
        source,
        old,
        InstallMode::Replace,
    )
}

pub(super) fn place_and_record_with_mode(
    addons_dir: &Path,
    staged: &[StagedVpk],
    meta: ModMeta,
    notes: Option<String>,
    source: Option<String>,
    old: Option<(PathBuf, Sidecar)>,
    mode: InstallMode,
) -> Result<Sidecar, InstallError> {
    if staged.is_empty() {
        return Err(InstallError::NoVpk);
    }
    let (target_dir, numbers) = if mode == InstallMode::Append
        && let Some((ref old_dir, _)) = old
    {
        (old_dir.clone(), allocate_paks(old_dir, staged.len())?)
    } else {
        match allocate_paks(addons_dir, staged.len()) {
            Ok(numbers) => (addons_dir.to_path_buf(), numbers),
            Err(InstallError::AddonsFull) => {
                let (shard, dir, numbers) =
                    crate::pak_slot::allocate_shard_slots(addons_dir, staged.len()).map_err(
                        |err| match err {
                            AddonsError::Full { .. } => InstallError::AddonsFull,
                            other => InstallError::from(other),
                        },
                    )?;
                if shard > 1 {
                    fs::create_dir_all(&dir).map_err(io_err(&dir))?;
                }
                (dir, numbers)
            }
            Err(err) => return Err(err),
        }
    };
    place_numbered_with_spec(
        &target_dir,
        staged,
        &numbers,
        RecordSpec {
            meta,
            notes,
            source,
            old,
            mode,
        },
    )
}

/// Move `staged` in on `numbers` (one per VPK), record the sidecar, then
/// stash the replaced files of `old` for Restore previous.
fn place_numbered(
    addons_dir: &Path,
    staged: &[StagedVpk],
    numbers: &[u32],
    meta: ModMeta,
    source: Option<String>,
    old: Option<Sidecar>,
) -> Result<Sidecar, InstallError> {
    place_numbered_with_spec(
        addons_dir,
        staged,
        numbers,
        RecordSpec {
            meta,
            notes: None,
            source,
            old: old.map(|sc| (addons_dir.to_path_buf(), sc)),
            mode: InstallMode::Replace,
        },
    )
}

fn place_numbered_with_spec(
    addons_dir: &Path,
    staged: &[StagedVpk],
    numbers: &[u32],
    spec: RecordSpec,
) -> Result<Sidecar, InstallError> {
    let RecordSpec {
        meta,
        notes,
        source,
        old,
        mode,
    } = spec;
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut new_names = Vec::with_capacity(staged.len());
    let mut placed: Vec<Vec<PathBuf>> = Vec::with_capacity(staged.len());
    for (vpk, number) in staged.iter().zip(numbers) {
        let dir_name = format!("pak{number:02}_dir.vpk");
        let mut files = vec![addons_dir.join(&dir_name)];
        plan.push((vpk.file.clone(), addons_dir.join(&dir_name)));
        for (digits, chunk) in &vpk.chunks {
            let to = addons_dir.join(format!("pak{number:02}_{digits}.vpk"));
            files.push(to.clone());
            plan.push((chunk.clone(), to));
        }
        new_names.push(dir_name);
        placed.push(files);
    }

    let mut moved: Vec<PathBuf> = Vec::new();
    let rollback = |moved: &[PathBuf]| {
        for p in moved {
            let _ = crate::fs_util::remove_file_readonly(p);
        }
    };
    for (from, to) in &plan {
        if let Err(e) = move_into_place(from, to) {
            rollback(&moved);
            return Err(e);
        }
        moved.push(to.clone());
    }

    let stamps = match placed
        .iter()
        .map(|files| sidecar::Stamp::of_files(files.iter().map(PathBuf::as_path)))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(stamps) => stamps,
        Err(e) => {
            rollback(&moved);
            return Err(e.into());
        }
    };
    let old_sc = old.as_ref().map(|(_, s)| s);
    let new_sidecar = build_placed_sidecar(meta, notes, source, old_sc, mode, new_names, stamps);
    if let Err(e) = sidecar::write(addons_dir, &new_sidecar) {
        rollback(&moved);
        return Err(e.into());
    }

    if mode == InstallMode::Replace
        && let Some((old_dir, old)) = old
    {
        if old_dir == addons_dir {
            if !replaced_files_kept(addons_dir, &old, &new_sidecar.vpks) {
                for name in &old.vpks {
                    if !new_sidecar.vpks.contains(name) {
                        let _ = remove_pak_files(addons_dir, name);
                    }
                }
            }
        } else {
            for name in &old.vpks {
                let _ = remove_pak_files(&old_dir, name);
            }
            let _ = sidecar::remove(&old_dir, &new_sidecar.mod_id);
        }
    }
    ensure_addons_mounted(addons_dir);
    Ok(new_sidecar)
}

fn build_placed_sidecar(
    meta: ModMeta,
    notes: Option<String>,
    source: Option<String>,
    old: Option<&Sidecar>,
    mode: InstallMode,
    new_names: Vec<String>,
    stamps: Vec<sidecar::Stamp>,
) -> Sidecar {
    let append_prev = (mode == InstallMode::Append).then_some(old).flatten();
    let (vpks, combined_stamps, sidecar_source, recorded_files, unverified) =
        if let Some(prev) = append_prev {
            let mut vpks = Vec::with_capacity(prev.vpks.len() + new_names.len());
            vpks.extend(prev.vpks.iter().cloned());
            vpks.extend(new_names);
            let combined_stamps = prev
                .stamps
                .as_ref()
                .filter(|prev_stamps| prev_stamps.len() == prev.vpks.len())
                .map(|prev_stamps| {
                    let mut all = Vec::with_capacity(prev_stamps.len() + stamps.len());
                    all.extend(prev_stamps.iter().copied());
                    all.extend(stamps);
                    all
                });
            (
                vpks,
                combined_stamps,
                source.or_else(|| prev.source.clone()),
                prev.files.clone(),
                prev.unverified,
            )
        } else {
            (new_names, Some(stamps), source, None, None)
        };
    Sidecar {
        mod_id: meta.mod_id,
        name: meta.name,
        version: meta.version,
        version_label: meta.version_label,
        thumbnail_url: meta.thumbnail_url,
        vpks,
        nsfw: Some(meta.nsfw),
        hero: meta.hero,
        category: meta.category,
        notes: notes.or_else(|| old.and_then(|s| s.notes.clone())),
        source: sidecar_source,
        stamps: combined_stamps,
        unverified,
        files: recorded_files,
        position_locked: old.and_then(|s| s.position_locked),
    }
}

/// Mount `citadel/addons` once a mod is on disk. Idempotent. A missing or
/// unreadable `gameinfo.gi`, or a vanilla session, leaves the installed mod
/// in place; the health check still reports a missing mount.
pub(super) fn ensure_addons_mounted(addons: &Path) {
    let Some(paths) = game_paths_of_addons(addons) else {
        return;
    };
    let _ = crate::mount::sync_shard_mounts(&paths);
}

pub(super) fn game_paths_of_addons(addons: &Path) -> Option<GamePaths> {
    let citadel = addons.parent()?;
    let game = citadel.parent()?;
    if !citadel
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("citadel"))
        || !game
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("game"))
    {
        return None;
    }
    let root = game.parent()?.to_path_buf();
    Some(GamePaths::from_root(root))
}

fn replaced_files_kept(addons_dir: &Path, old: &Sidecar, kept: &[String]) -> bool {
    let mut files = Vec::new();
    for name in &old.vpks {
        if kept.contains(name) {
            continue;
        }
        let Ok(found) = existing_pak_family(addons_dir, name) else {
            return false;
        };
        files.extend(found);
    }
    reset::stash_files(addons_dir, old, &files).is_ok()
}

fn existing_pak_family(dir: &Path, name: &str) -> Result<Vec<PathBuf>, InstallError> {
    if !is_plain_vpk_name(name) {
        return Ok(Vec::new());
    }
    let dir_pak_number = match parse_pak(name) {
        Some((number, PakKind::Dir)) => Some(number),
        _ => None,
    };
    let mut out = Vec::new();
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(io_err(dir)(e)),
    };
    for entry in entries {
        let entry = entry.map_err(io_err(dir))?;
        let file_name = entry.file_name();
        let Some(n) = file_name.to_str() else {
            continue;
        };
        let enabled = n.strip_suffix(DISABLED_EXT).unwrap_or(n);
        let matches_self = enabled == name;
        let matches_chunk = dir_pak_number.is_some_and(
            |number| matches!(parse_pak(enabled), Some((c, PakKind::Chunk(_))) if c == number),
        );
        if !matches_self && !matches_chunk {
            continue;
        }
        let path = entry.path();
        let is_file = entry
            .file_type()
            .is_ok_and(|ft| ft.is_file() || (ft.is_symlink() && path.is_file()));
        if is_file {
            out.push(path);
        }
    }
    Ok(out)
}

/// Install a local `.vpk` file, or a zip, rar or 7z archive holding VPKs, as
/// a local mod named `name` (see [`sidecar::LOCAL_PREFIX`]). The source file
/// is copied or extracted, never moved or changed; it gets free pak slots
/// exactly like a catalog download.
///
/// # Errors
///
/// As [`install_with_limits`].
pub fn install_local(file: &Path, name: &str, paths: &GamePaths) -> Result<Sidecar, InstallError> {
    let guard = InstallGuard::acquire(&paths.addons)?;
    let root = paths.root.clone();
    install_local_with(
        file,
        name,
        paths,
        move || game::running_at(&root),
        guard.permit(),
    )
}

/// [`install_local`] with an injectable running-game check.
///
/// # Errors
///
/// As [`install_with_limits`].
pub fn install_local_with(
    file: &Path,
    name: &str,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    let cancel = AtomicBool::new(false);
    install_local_with_cancel(file, name, paths, game_running, &cancel, permit)
}

/// [`install_local_with`] that aborts cleanly when `cancel` flips to `true`.
///
/// # Errors
///
/// As [`install_with_limits`], plus [`InstallError::Cancelled`].
pub fn install_local_with_cancel(
    file: &Path,
    name: &str,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    cancel: &AtomicBool,
    permit: InstallPermit<'_>,
) -> Result<Sidecar, InstallError> {
    let fallback = file
        .file_stem()
        .map_or_default(|s| s.to_string_lossy().into_owned());
    let name = match name.trim() {
        "" => fallback,
        n => n.to_owned(),
    };
    let meta = ModMeta {
        mod_id: sidecar::new_local_id(&paths.addons),
        name,
        version: None,
        version_label: None,
        thumbnail_url: None,
        nsfw: false,
        hero: None,
        category: None,
    };
    install_with_limits_cancel_source(
        file,
        meta,
        source_name(file),
        paths,
        game_running,
        Limits::default(),
        cancel,
        permit,
    )
}

/// Remove all of a mod's VPK files (including disabled forms and chunk files when it
/// has a sidecar) and its sidecar. A mod without a sidecar loses only its own VPK files.
///
/// # Errors
///
/// [`InstallError::GameRunning`] before anything is removed;
/// [`InstallError::Io`] when a removal fails.
pub fn uninstall(m: &InstalledMod) -> Result<(), InstallError> {
    let addons = m
        .vpks
        .first()
        .and_then(|v| v.file.parent())
        .ok_or_else(|| InstallError::Io {
            path: PathBuf::from("addons"),
            source: io::Error::new(io::ErrorKind::NotFound, "the mod has no pak file"),
        })?;
    let guard = InstallGuard::acquire(addons)?;
    let root = install_root(addons);
    uninstall_with(m, move || game::running_at(&root), guard.permit())
}

pub(super) fn install_root(addons: &Path) -> PathBuf {
    addons
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map_or_else(|| addons.to_path_buf(), Path::to_path_buf)
}

/// [`uninstall`] with an injectable running-game check; refuses before touching anything.
///
/// # Errors
///
/// As [`uninstall`].
pub fn uninstall_with(
    m: &InstalledMod,
    game_running: impl Fn() -> bool,
    _permit: InstallPermit<'_>,
) -> Result<(), InstallError> {
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    let Some(sc) = &m.sidecar else {
        for vpk in &m.vpks {
            let name = vpk.file.file_name().and_then(|n| n.to_str());
            match (name, vpk.file.parent()) {
                (Some(n), Some(dir)) => {
                    remove_pak_files(dir, n.strip_suffix(DISABLED_EXT).unwrap_or(n))?;
                }
                _ => remove_if_exists(&vpk.file)?,
            }
        }
        return Ok(());
    };
    // Validates the id too, so it cannot be used to escape `.shiv`.
    let valid_id = !sc.mod_id.is_empty()
        && sc
            .mod_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !valid_id {
        return Err(SidecarError::InvalidModId(sc.mod_id.clone()).into());
    }
    let Some(dir) = m.vpks.first().and_then(|v| v.file.parent()) else {
        return Ok(());
    };
    // Sidecar content is untrusted: only plain `*.vpk` names inside `dir` are acted on.
    let mut names: BTreeSet<String> = sc
        .vpks
        .iter()
        .filter(|n| is_plain_vpk_name(n))
        .cloned()
        .collect();
    for vpk in &m.vpks {
        if let Some(n) = vpk.file.file_name().and_then(|n| n.to_str()) {
            names.insert(n.strip_suffix(DISABLED_EXT).unwrap_or(n).to_owned());
        }
    }
    for name in &names {
        remove_pak_files(dir, name)?;
    }
    remove_if_exists(&dir.join(SHIV_DIR).join(format!("{}.json", sc.mod_id)))
}

pub(super) fn remove_if_exists(path: &Path) -> Result<(), InstallError> {
    match crate::fs_util::remove_file_readonly(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io_err(path)(e)),
    }
}

/// Remove `name` (enabled form), its `.disabled` form and, for `pakNN_dir.vpk`, the
/// `pakNN_<digits>.vpk[.disabled]` chunk files next to it.
pub(super) fn remove_pak_files(dir: &Path, name: &str) -> Result<(), InstallError> {
    for path in existing_pak_family(dir, name)? {
        remove_if_exists(&path)?;
    }
    Ok(())
}

/// A single plain path component ending in `.vpk`: no separators, `..`, or absolute paths.
pub(super) fn is_plain_vpk_name(name: &str) -> bool {
    let mut comps = Path::new(name).components();
    let plain_component = matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(c)), None) if c == name
    );
    let vpk_extension = Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vpk"));
    plain_component && !name.contains('\\') && vpk_extension
}

/// Remove staging dirs left by a crashed run: owned by another process and over an hour old.
pub(super) fn clean_stale_staging(addons_dir: &Path) {
    const MAX_AGE: Duration = Duration::from_secs(3600);
    let tmp_root = addons_dir.join(SHIV_DIR).join(TMP_DIR);
    let Ok(entries) = fs::read_dir(&tmp_root) else {
        return;
    };
    let me = std::process::id().to_string();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.split('-').next() == Some(me.as_str()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let old = meta
            .modified()
            .ok()
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age > MAX_AGE);
        if meta.is_dir() && old {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let _ = fs::remove_dir(&tmp_root);
    let _ = fs::remove_dir(addons_dir.join(SHIV_DIR));
}

fn allocate_paks(addons_dir: &Path, count: usize) -> Result<Vec<u32>, InstallError> {
    match crate::pak_slot::free_slots(addons_dir, count) {
        Ok(numbers) => Ok(numbers),
        Err(AddonsError::Full { .. }) => Err(InstallError::AddonsFull),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn move_into_place(from: &Path, to: &Path) -> Result<(), InstallError> {
    let counterpart = match to.file_name().and_then(|n| n.to_str()) {
        Some(name) if let Some(enabled) = name.strip_suffix(DISABLED_EXT) => {
            to.with_file_name(enabled)
        }
        _ => {
            let mut os = to.as_os_str().to_os_string();
            os.push(DISABLED_EXT);
            PathBuf::from(os)
        }
    };
    if to.exists() || counterpart.exists() {
        return Err(io_err(to)(io::Error::from(io::ErrorKind::AlreadyExists)));
    }
    fs::rename(from, to).map_err(io_err(to))
}
