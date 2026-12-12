//! Update inspection, VPK overlap matching, and backup-preserving local replacement.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::addons;
use crate::game::{self, GamePaths};
use crate::sidecar::{self, InstalledMod, Sidecar};

use super::archive::{Format, StagedVpk, Staging, collect_vpks, detect_format, extract};
use super::place::{
    clean_stale_staging, ensure_addons_mounted, is_plain_vpk_name, move_into_place,
};
use super::{DISABLED_EXT, InstallError, InstallGuard, InstallPermit, Limits, SHIV_DIR, io_err};

/// What a local file would install, read before anything in `addons` changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspected {
    /// The file name (`cool_mod_v2.zip`).
    pub source: String,
    /// The file stem, the default name for a new mod.
    pub name: String,
    /// Number of dir VPKs it holds.
    pub vpk_count: usize,
    /// Inner paths of all its VPKs (empty when they cannot be parsed).
    pub paths: BTreeSet<String>,
    /// Detected CompLock web-builder pak inside the file, if any.
    pub builder_pak: Option<crate::complock::BuilderPak>,
}

/// Why a file was taken for a newer version of an installed mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchReason {
    /// Same file name as the mod was installed or last updated from.
    SameSource,
    /// The file name matches the mod's name.
    SameName,
    /// The VPKs replace mostly the same game files.
    SameFiles,
    /// Both the incoming file and the installed mod are the same CompLock web-builder pak kind.
    BuilderPak(crate::complock::BuilderPak),
}

/// An installed mod a dropped file most likely updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateMatch {
    /// Index into the `mods` slice given to [`find_update_target`].
    pub index: usize,
    pub reason: MatchReason,
}

/// Share of inner paths two VPK sets must have in common (Jaccard index)
/// to count as the same mod.
pub const OVERLAP_THRESHOLD: f64 = 0.5;

/// Extract `file` into a scratch dir and read what it holds. Nothing in
/// `addons` changes (the scratch dir is removed again).
///
/// # Errors
///
/// [`InstallError::UnsupportedArchive`] when the file is no recognised
/// archive; [`InstallError::NoVpk`] when it holds no VPK;
/// [`InstallError::UnsafePath`] and [`InstallError::TooLarge`] as for
/// extraction; [`InstallError::Io`] for read failures.
pub fn inspect(file: &Path, paths: &GamePaths) -> Result<Inspected, InstallError> {
    let format = detect_format(file)?;
    if matches!(format, Format::Vpk) {
        let (paths, builder_pak) =
            crate::complock::inspect_vpk_paths_and_builder(file).unwrap_or_default();
        return Ok(Inspected {
            source: source_name(file).unwrap_or_default(),
            name: file_stem(file),
            vpk_count: 1,
            paths,
            builder_pak,
        });
    }
    let addons_dir = paths.addons.as_path();
    clean_stale_staging(addons_dir);
    let staging = Staging::create(addons_dir)?;
    extract(
        format,
        file,
        staging.path(),
        Limits::default(),
        &AtomicBool::new(false),
    )?;
    let staged = collect_vpks(staging.path())?;
    if staged.is_empty() {
        return Err(InstallError::NoVpk);
    }
    let mut inner = BTreeSet::new();
    let mut builder_pak = None;
    for vpk in &staged {
        if let Some((paths, builder)) = crate::complock::inspect_vpk_paths_and_builder(&vpk.file) {
            inner.extend(paths);
            if builder_pak.is_none() {
                builder_pak = builder;
            }
        }
    }
    Ok(Inspected {
        source: source_name(file).unwrap_or_default(),
        name: file_stem(file),
        vpk_count: staged.len(),
        paths: inner,
        builder_pak,
    })
}

/// The installed mod `new` most likely is a newer version of, if any. Local
/// mods (installed from a file or adopted), hand-added paks, and CompLock
/// HP Bars / Hitsound paks of the same kind are candidates; other catalog mods
/// update through the catalog. Hand-added paks match only by content (or
/// builder-pak kind). Checks, in order: matching CompLock builder-pak kind,
/// same source file name, file name equal to the mod name, then the largest
/// inner-path overlap of at least [`OVERLAP_THRESHOLD`]. A mod with a
/// different VPK count never matches.
#[must_use]
pub fn find_update_target(mods: &[InstalledMod], new: &Inspected) -> Option<UpdateMatch> {
    if let Some(incoming) = new.builder_pak
        && let Some((index, _)) = mods.iter().enumerate().find(|(_, m)| {
            m.vpks.len() == new.vpk_count
                && m.vpks.iter().any(|v| {
                    crate::complock::detect_builder_pak(&v.file, m.sidecar.as_ref())
                        .is_some_and(|existing| existing.same_kind(incoming))
                })
        })
    {
        return Some(UpdateMatch {
            index,
            reason: MatchReason::BuilderPak(incoming),
        });
    }
    let candidates: Vec<(usize, &InstalledMod)> = mods
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.vpks.len() == new.vpk_count
                && m.sidecar
                    .as_ref()
                    .is_none_or(|s| sidecar::is_local(&s.mod_id))
        })
        .collect();
    let source = name_key(&new.source);
    let stem = name_key(&new.name);
    let by_key = |reason: MatchReason, key: &dyn Fn(&Sidecar) -> Option<String>, want: &str| {
        if want.is_empty() {
            return None;
        }
        candidates.iter().find_map(|(i, m)| {
            let sc = m.sidecar.as_ref()?;
            (key(sc).map(|k| name_key(&k)).as_deref() == Some(want))
                .then_some(UpdateMatch { index: *i, reason })
        })
    };
    if let Some(m) = by_key(MatchReason::SameSource, &|s| s.source.clone(), &source) {
        return Some(m);
    }
    if let Some(m) = by_key(MatchReason::SameName, &|s| Some(s.name.clone()), &stem) {
        return Some(m);
    }
    if new.paths.is_empty() {
        return None;
    }
    candidates
        .iter()
        .filter_map(|(i, m)| {
            let old: BTreeSet<String> = m.vpks.iter().flat_map(|v| vpk_paths(&v.file)).collect();
            let score = overlap(&old, &new.paths);
            (score >= OVERLAP_THRESHOLD).then_some((*i, score))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(index, _)| UpdateMatch {
            index,
            reason: MatchReason::SameFiles,
        })
}

/// The on-disk tree shares at least half its paths with `incoming`
/// (CompLock `Alike`: `common > 0 && common * 2 >= local`).
#[must_use]
pub fn alike(local: &BTreeSet<String>, incoming: &BTreeSet<String>) -> bool {
    let common = local.intersection(incoming).count();
    common > 0 && common.saturating_mul(2) >= local.len()
}

/// Each tree is at least three fifths the other (CompLock `Twin`).
#[must_use]
pub fn twin(local: &BTreeSet<String>, incoming: &BTreeSet<String>) -> bool {
    let common = local.intersection(incoming).count();
    common > 0
        && at_least_ratio(common, local.len(), 5, 3)
        && at_least_ratio(common, incoming.len(), 5, 3)
}

/// [`alike`] or [`twin`]. A small local tree mostly contained in a large
/// pak is a look-alike even when the Jaccard index is far under
/// [`OVERLAP_THRESHOLD`].
#[must_use]
pub fn look_alike(local: &BTreeSet<String>, incoming: &BTreeSet<String>) -> bool {
    if local.is_empty() || incoming.is_empty() {
        return false;
    }
    let common = local.intersection(incoming).count();
    common > 0
        && (at_least_ratio(common, local.len(), 2, 1)
            || (at_least_ratio(common, local.len(), 5, 3)
                && at_least_ratio(common, incoming.len(), 5, 3)))
}

fn at_least_ratio(common: usize, total: usize, num: usize, den: usize) -> bool {
    common.saturating_mul(num) >= total.saturating_mul(den)
}

/// Jaccard index of two path sets (0 when both are empty).
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "file counts are far below 2^53; the ratio needs a float"
)]
pub fn overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 0.0;
    }
    let common = a.intersection(b).count();
    let union = a.len() + b.len() - common;
    common as f64 / union as f64
}

/// A file or mod name reduced for comparison: extension dropped, lowercase
/// letters and digits only, and trailing version digits (with a `v` before
/// them) removed. `Cool Mod v1.2.zip` and `cool_mod_v13.7z` both give
/// `coolmod`. Returns "" when less than three characters are left.
pub fn name_key(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let stem = [".vpk", ".zip", ".rar", ".7z"]
        .iter()
        .find_map(|ext| lower.strip_suffix(ext))
        .unwrap_or(&lower);
    let mut key: String = stem.chars().filter(char::is_ascii_alphanumeric).collect();
    let digits = key.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits < key.len() {
        key.truncate(digits);
        if key.ends_with('v') {
            key.pop();
        }
    }
    if key.len() < 3 { String::new() } else { key }
}

/// The result of [`replace_local`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    pub sidecar: Sidecar,
    /// Where the old files were moved, inside `<addons>/.shiv/backup`.
    pub backup: PathBuf,
}

/// Replace the files of the local or hand-added mod `target` with the VPKs
/// in `file`, in place: each new VPK takes the pak name (and enabled state)
/// of the old one it replaces, so the load order does not change. The name
/// and notes stay; a hand-added pak gets a sidecar named after the file. The
/// old files are moved to `<addons>/.shiv/backup/<stamp>-<id>/`, not deleted.
///
/// # Errors
///
/// [`InstallError::GameRunning`] and [`InstallError::NotLocal`] before
/// anything is touched; the extraction errors as for [`inspect`]; the io,
/// addons and sidecar errors while moving and recording.
pub fn replace_local(
    file: &Path,
    target: &InstalledMod,
    paths: &GamePaths,
) -> Result<Replaced, InstallError> {
    let guard = InstallGuard::acquire(&paths.addons)?;
    let root = paths.root.clone();
    replace_local_with(
        file,
        target,
        paths,
        move || game::running_at(&root),
        guard.permit(),
    )
}

/// [`replace_local`] with an injectable running-game check.
///
/// # Errors
///
/// As [`replace_local`].
pub fn replace_local_with(
    file: &Path,
    target: &InstalledMod,
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
    _permit: InstallPermit<'_>,
) -> Result<Replaced, InstallError> {
    if game_running() {
        return Err(InstallError::GameRunning);
    }
    if target.vpks.is_empty() {
        return Err(InstallError::NotLocal);
    }
    let non_local_id = target
        .sidecar
        .as_ref()
        .filter(|s| !sidecar::is_local(&s.mod_id))
        .map(|s| s.mod_id.clone());
    let addons_dir = paths.addons.as_path();
    clean_stale_staging(addons_dir);
    let format = detect_format(file)?;
    let staging = Staging::create(addons_dir)?;
    extract(
        format,
        file,
        staging.path(),
        Limits::default(),
        &AtomicBool::new(false),
    )?;
    let staged = collect_vpks(staging.path())?;
    if staged.is_empty() {
        return Err(InstallError::NoVpk);
    }
    let incoming_builder = staged
        .iter()
        .find_map(|vpk| crate::complock::detect_builder_pak(&vpk.file, None));
    if non_local_id.is_some() {
        let Some(incoming) = incoming_builder else {
            return Err(InstallError::NotLocal);
        };
        let same_kind = target.vpks.iter().any(|v| {
            crate::complock::detect_builder_pak(&v.file, target.sidecar.as_ref())
                .is_some_and(|existing| existing.same_kind(incoming))
        });
        if !same_kind {
            return Err(InstallError::NotLocal);
        }
    }
    let mut old: Vec<&addons::InstalledVpk> = target.vpks.iter().collect();
    old.sort_by(|a, b| {
        (a.pak.unwrap_or(u32::MAX), &a.file).cmp(&(b.pak.unwrap_or(u32::MAX), &b.file))
    });
    let plan = plan_replacement(&staged, &old)?;

    let id = match &target.sidecar {
        Some(sc) => sc.mod_id.clone(),
        None => file_stem(&old[0].file),
    };
    let backup = backup_dir(addons_dir, &id)?;
    let swap = apply_replacement_swap(&plan, &backup)?;

    let source = source_name(file);
    let sc = match build_replacement_sidecar(
        addons_dir,
        file,
        target,
        &plan,
        source,
        incoming_builder,
    ) {
        Ok(sc) => sc,
        Err(e) => {
            swap.undo(&backup);
            return Err(e);
        }
    };
    if let Err(e) = sidecar::write(addons_dir, &sc) {
        swap.undo(&backup);
        return Err(e.into());
    }
    if let Some(old_id) = non_local_id
        && old_id != sc.mod_id
        && let Err(e) = sidecar::remove(addons_dir, &old_id)
    {
        let _ = sidecar::remove(addons_dir, &sc.mod_id);
        swap.undo(&backup);
        return Err(e.into());
    }
    let final_backup = adopt_replaced_backup_for(addons_dir, target, &sc, &plan, &backup);
    ensure_addons_mounted(addons_dir);
    Ok(Replaced {
        sidecar: sc,
        backup: final_backup,
    })
}

fn adopt_replaced_backup_for(
    addons_dir: &Path,
    target: &InstalledMod,
    sc: &Sidecar,
    plan: &ReplacementPlan,
    backup: &Path,
) -> PathBuf {
    let retired_files: Vec<String> = plan
        .retire
        .iter()
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
        .collect();
    let previous_sidecar = target.sidecar.clone().unwrap_or_else(|| {
        let mut vpks = plan.dir_names.clone();
        vpks.sort();
        Sidecar {
            mod_id: sc.mod_id.clone(),
            name: sc.name.clone(),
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
        }
    });
    crate::reset::adopt_replaced_backup(
        addons_dir,
        &sc.mod_id,
        &previous_sidecar,
        backup,
        &retired_files,
    )
    .unwrap_or_else(|_| backup.to_path_buf())
}

struct ReplacementSwap {
    retired: Vec<(PathBuf, PathBuf)>,
    placed: Vec<PathBuf>,
}

impl ReplacementSwap {
    fn undo(&self, backup: &Path) {
        for p in &self.placed {
            let _ = crate::fs_util::remove_file_readonly(p);
        }
        for (from, to) in &self.retired {
            let _ = fs::rename(to, from);
        }
        let _ = fs::remove_dir(backup);
    }
}

fn apply_replacement_swap(
    plan: &ReplacementPlan,
    backup: &Path,
) -> Result<ReplacementSwap, InstallError> {
    let mut swap = ReplacementSwap {
        retired: Vec::new(),
        placed: Vec::new(),
    };
    for from in &plan.retire {
        let Some(name) = from.file_name() else {
            continue;
        };
        let to = backup.join(name);
        if let Err(e) = fs::rename(from, &to) {
            swap.undo(backup);
            return Err(io_err(from)(e));
        }
        swap.retired.push((from.clone(), to));
    }
    for (from, to) in &plan.place {
        if let Err(e) = move_into_place(from, to) {
            swap.undo(backup);
            return Err(e);
        }
        swap.placed.push(to.clone());
    }
    Ok(swap)
}

fn build_replacement_sidecar(
    addons_dir: &Path,
    file: &Path,
    target: &InstalledMod,
    plan: &ReplacementPlan,
    source: Option<String>,
    incoming_builder: Option<crate::complock::BuilderPak>,
) -> Result<Sidecar, InstallError> {
    let stamps_for = |vpks: &[String]| -> Result<Option<Vec<sidecar::Stamp>>, InstallError> {
        let mut out = Vec::with_capacity(vpks.len());
        for name in vpks {
            let Some(files) = plan.placed_by_name.get(name) else {
                return Ok(None);
            };
            out.push(sidecar::Stamp::of_files(
                files.iter().map(PathBuf::as_path),
            )?);
        }
        Ok(Some(out))
    };
    if let Some(mut sc) = target.sidecar.clone() {
        if !sidecar::is_local(&sc.mod_id) {
            // Promoting a non-local builder pak (e.g. default `complock-hpbars`)
            // to a local mod prevents Update all from overwriting custom files.
            sc.mod_id = sidecar::new_local_id(addons_dir);
            if let Some(bp) = incoming_builder {
                bp.display_name().clone_into(&mut sc.name);
            }
            sc.version = None;
            sc.version_label = None;
            sc.thumbnail_url = None;
            sc.hero = None;
            sc.category = None;
            sc.unverified = None;
            sc.files = None;
        }
        sc.source = source;
        sc.stamps = stamps_for(&sc.vpks)?;
        Ok(sc)
    } else {
        let mut vpks = plan.dir_names.clone();
        vpks.sort();
        let stamps = stamps_for(&vpks)?;
        let name =
            incoming_builder.map_or_else(|| file_stem(file), |bp| bp.display_name().to_owned());
        Ok(Sidecar {
            mod_id: sidecar::new_local_id(addons_dir),
            name,
            version: None,
            version_label: None,
            thumbnail_url: None,
            vpks,
            nsfw: Some(false),
            hero: None,
            category: None,
            notes: None,
            source,
            stamps,
            unverified: None,
            files: None,
            position_locked: None,
        })
    }
}

/// The moves one replacement makes: the staged files into the slots the old
/// files vacate, the old files into the backup, and the enabled names the
/// new sidecar lists.
pub(super) struct ReplacementPlan {
    pub(super) place: Vec<(PathBuf, PathBuf)>,
    pub(super) retire: Vec<PathBuf>,
    pub(super) dir_names: Vec<String>,
    pub(super) placed_by_name: BTreeMap<String, Vec<PathBuf>>,
}

/// The swap plan pairing each staged VPK with the old slot it takes over,
/// or why no safe pairing exists. `old` is sorted by pak number and name,
/// matching the staged order.
pub(super) fn plan_replacement(
    staged: &[StagedVpk],
    old: &[&addons::InstalledVpk],
) -> Result<ReplacementPlan, InstallError> {
    if old.len() != staged.len() {
        return Err(InstallError::VpkCountMismatch {
            old: old.len(),
            new: staged.len(),
        });
    }
    let mut plan = ReplacementPlan {
        place: Vec::new(),
        retire: Vec::new(),
        dir_names: Vec::new(),
        placed_by_name: BTreeMap::new(),
    };
    for (new, old) in staged.iter().zip(old) {
        let dir = old.file.parent().ok_or(InstallError::NotLocal)?;
        let name = old
            .file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(InstallError::NotLocal)?;
        let enabled_name = name.strip_suffix(DISABLED_EXT).unwrap_or(name);
        if !is_plain_vpk_name(enabled_name) {
            return Err(InstallError::NotLocal);
        }
        let suffix = if old.enabled { "" } else { DISABLED_EXT };
        let dest_dir = dir.join(format!("{enabled_name}{suffix}"));
        let mut group = vec![dest_dir.clone()];
        plan.place.push((new.file.clone(), dest_dir));
        if !new.chunks.is_empty() {
            let Some(number) = old.pak else {
                return Err(InstallError::UnsafePath(format!(
                    "{enabled_name} has no pak number for the new chunk files"
                )));
            };
            for (digits, chunk) in &new.chunks {
                let dest_chunk = dir.join(format!("pak{number:02}_{digits}.vpk{suffix}"));
                group.push(dest_chunk.clone());
                plan.place.push((chunk.clone(), dest_chunk));
            }
        }
        plan.placed_by_name.insert(enabled_name.to_owned(), group);
        plan.dir_names.push(enabled_name.to_owned());
        plan.retire.push(old.file.clone());
        plan.retire.extend(old.chunks.iter().cloned());
    }
    Ok(plan)
}

/// A fresh `<addons>/.shiv/backup/<unix secs>-<id>[-n]` directory.
fn backup_dir(addons_dir: &Path, id: &str) -> Result<PathBuf, InstallError> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let root = addons_dir.join(SHIV_DIR).join(BACKUP_DIR);
    fs::create_dir_all(&root).map_err(io_err(&root))?;
    for n in 0u32.. {
        let name = if n == 0 {
            format!("{secs}-{safe}")
        } else {
            format!("{secs}-{safe}-{n}")
        };
        let dir = root.join(name);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_err(&dir)(e)),
        }
    }
    unreachable!("an unused backup dir")
}

/// Directory under `<addons>/.shiv` that keeps the files an update replaced.
pub const BACKUP_DIR: &str = "backup";

pub(super) fn source_name(file: &Path) -> Option<String> {
    file.file_name().map(|n| n.to_string_lossy().into_owned())
}

fn file_stem(file: &Path) -> String {
    let name = file
        .file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned());
    let name = name.strip_suffix(DISABLED_EXT).unwrap_or(&name).to_owned();
    Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or(name)
}

/// Inner file paths of one dir VPK; empty when it cannot be parsed.
pub(super) fn vpk_paths(file: &Path) -> BTreeSet<String> {
    vpk_parser::VpkParser::parse_directory_from_file(file).map_or_default(|entries| {
        entries
            .into_iter()
            .map(|e| e.full_path.to_ascii_lowercase())
            .collect()
    })
}
