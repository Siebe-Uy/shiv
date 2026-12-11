// SPDX-License-Identifier: GPL-3.0-only
//! Shiv's repair API: [`analyze`] previews, [`apply`] writes.
//!
//! The orchestration follows Deadlock Mod Manager's (GPL-3.0)
//! `mod_manager/manager/localization/{health,receipt,history}.rs`, without its
//! profiles, manifest, Tauri events or review dialog:
//!
//! - [`analyze`] checks every installed mod on its own against the installed
//!   game (`health.rs::check_mod`) and reports what a repair would change. It
//!   reads files only.
//! - [`apply`] builds one repair package for all loaded mods, with repairs on
//!   for exactly the requested ones (`build_learning_history`), and writes it
//!   to `game/citadel/shiv_repair/pak01_dir.vpk`. A `Game citadel/shiv_repair`
//!   search path placed before `citadel/addons` makes the game load it ahead
//!   of the mods. Mod VPKs are never modified. Every existing file `apply`
//!   replaces or rewrites (the previous package, its receipt and learned game
//!   data, `gameinfo.gi`) is copied with [`create_backup_set`] first. A failed
//!   write restores that set, and [`restore_last`] undoes the last apply.
//! - A receipt beside the package records the inputs it was built from, so a
//!   later [`analyze`] reports the mods as fixed only while the package still
//!   matches them (`receipt.rs`).

use crate::error::RepairError;
use crate::gameinfo::{self, OVERLAY_DIR};
use crate::localization_overlay::asset_compatibility::{
    RepairKind as AssetRepairKind, WarningKind as AssetWarningKind,
};
use crate::localization_overlay::vdata_compatibility::{
    RepairKind as DataRepairKind, WarningReason,
};
use crate::localization_overlay::{
    self, CompiledDataBaseline, CompiledDataConflict, GameIndex, HeroIdReassignment,
    LocalizationConflict, LocalizationModInput, LocalizationOverlayAnalysis,
    LocalizationOverlayApplyResult, LocalizationOverlayPlan, LocalizationResolution,
    OVERLAY_VPK_NAME, RepairPlanProgress, RepairPlanStage, StandaloneMod, animation_contract,
    hud_compatibility,
};
use crate::mod_health::{
    self, CompatibilityChoice, FixModsStatus, ModFindings, ModHealthSource, ModHealthStatus,
    ModHealthSymptom,
};
use crate::repair_backup::{
    BackupSummary, create_backup_set, delete_backup_set, latest_backup_set, list_backup_sets,
    prune_backups, restore_backup_set, restore_backup_set_except, saved_file, validate_backup_name,
};
use crate::vdata_history::{BaselineStatus, VdataHistoryIndex};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use shiv_core::addons::InstalledVpk;
use shiv_core::game::{self, GamePaths};
use shiv_core::install::{InstallError, InstallGuard};
use shiv_core::sidecar;
use shiv_core::timestamp::rfc3339_utc_now;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// Increment when repair rules or output change, so packages count as stale.
/// Starts from the old app's `REPAIR_REVISION` at the time of the port.
const REPAIR_REVISION: u32 = 41;
const RECEIPT_NAME: &str = "shiv-repair.json";
const PREFS_NAME: &str = "repair-prefs.json";
const RESOLUTIONS_NAME: &str = "repair-resolutions.json";
const MAX_PREFS_BYTES: u64 = 1024 * 1024;
const MAX_RESOLUTIONS_BYTES: u64 = 4 * 1024 * 1024;
/// Game data tables learned from the installed game (old `history.rs`), so a
/// later game update can still tell mod edits from old game values.
const HISTORY_NAME: &str = "observed-history.bin";
const DISABLED_EXT: &str = ".disabled";

/// A mod as Shiv groups it: the sidecar's mod id, or `file:<vpk name>` (the
/// enabled-form file name) for a VPK without a sidecar.
pub type ModId = String;

/// The verdict the repair screen shows for a mod.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RepairStatus {
    /// Nothing to repair (including mods with nothing the engine checks).
    Works,
    /// Repairs are available; [`ModHealth::changes`] lists them.
    Fixable,
    /// Repairs are available, though some problems remain unaddressed.
    PartlyFixable,
    /// Problems remain that no repair addresses; the author must update it.
    NeedsUpdate,
    /// The current repair package already holds this mod's repairs.
    Fixed,
    /// User opted out of repairing this mod ("Use original files").
    OriginalFiles,
    /// The mod could not be read; [`ModHealth::error`] says why.
    NotChecked,
}

/// One mod's health and what repairing it would change.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModHealth {
    pub mod_id: ModId,
    /// Sidecar name, or the file name for a VPK without a sidecar.
    pub name: String,
    /// The mod's VPK file names as they are on disk.
    pub files: Vec<String>,
    pub enabled: bool,
    pub status: RepairStatus,
    /// One line for the list, e.g. "1 repair available".
    pub summary: String,
    /// What the repair package changes for this mod, one line per repaired
    /// file or row, e.g. "`scripts/heroes.vdata_c`: restore game data the mod
    /// leaves out". Empty when there is nothing to repair.
    pub changes: Vec<String>,
    /// Problems the repair does not address.
    pub remaining: Vec<String>,
    /// Individual warnings recorded for this mod (including informational ones),
    /// exported in diagnostics JSON so bug reports show exact warning details
    /// even before a combined review is run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// The engine's detailed verdict (counts, symptoms); `None` when not checked.
    pub detail: Option<mod_health::ModHealth>,
}

impl ModHealth {
    /// True when the engine warns this mod still carries a post-repair crash risk.
    #[must_use]
    pub fn has_crash_risk(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.remaining_symptoms.contains(&ModHealthSymptom::CrashRisk))
    }

    /// True when the repair package can improve this mod (`Fixable` or `PartlyFixable`).
    #[must_use]
    pub const fn is_repairable(&self) -> bool {
        matches!(
            self.status,
            RepairStatus::Fixable | RepairStatus::PartlyFixable
        )
    }

    /// Categories of issues the repair package resolves for this mod.
    #[must_use]
    pub fn fix_symptoms(&self) -> &[ModHealthSymptom] {
        self.detail
            .as_ref()
            .map_or(&[], |d| d.fix_symptoms.as_slice())
    }

    /// Categories of issues that remain after repair (or need an author update).
    #[must_use]
    pub fn remaining_symptoms(&self) -> &[ModHealthSymptom] {
        self.detail
            .as_ref()
            .map_or(&[], |d| d.remaining_symptoms.as_slice())
    }

    /// Number of automated repairs available/applied.
    #[must_use]
    pub fn repairs_count(&self) -> u32 {
        self.detail.as_ref().map_or(0, |d| d.repairs)
    }

    /// Number of unaddressed warnings reported for this mod.
    #[must_use]
    pub fn warnings_count(&self) -> u32 {
        self.detail.as_ref().map_or(0, |d| d.warnings)
    }
}

/// Per-profile user repair preferences (`addons/.shiv/repair-prefs.json`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepairPrefs {
    #[serde(default)]
    pub opted_out: BTreeSet<ModId>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedResolutions {
    #[serde(default)]
    resolutions: Vec<LocalizationResolution>,
}

/// Progress reported during [`scan_with_progress`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProgress {
    pub checked: usize,
    pub total: usize,
}

/// Two or more enabled mods containing the same VPK resource path (`winner` has lowest pak).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileOverlap {
    pub path: String,
    pub winner_mod_id: ModId,
    pub winner_name: String,
    pub winner_pak: u32,
    pub shadowed: Vec<ShadowedMod>,
}

/// One lower-priority mod shadowed by [`FileOverlap::winner_mod_id`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadowedMod {
    pub mod_id: ModId,
    pub name: String,
    pub pak: u32,
}

/// Flattened engine warning item for Compatibility Review & diagnostics export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewWarningItem {
    pub category: String,
    pub mod_id: Option<ModId>,
    pub mod_name: Option<String>,
    pub file_path: String,
    pub detail: String,
}

/// Full cross-mod analysis produced on demand by [`analyze_combined`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CombinedReview {
    pub game_build: Option<u32>,
    pub mod_names: BTreeMap<ModId, String>,
    pub localization_conflicts: Vec<LocalizationConflict>,
    pub compiled_data_conflicts: Vec<CompiledDataConflict>,
    pub hero_id_reassignments: Vec<HeroIdReassignment>,
    pub hud_checks: Vec<hud_compatibility::HudCheck>,
    pub animation_checks: Vec<animation_contract::AnimationDependencyCheck>,
    pub baselines: Vec<CompiledDataBaseline>,
    pub warnings: Vec<ReviewWarningItem>,
    pub file_overlaps: Vec<FileOverlap>,
    pub saved_resolutions: Vec<LocalizationResolution>,
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct FixReport {
    pub status: FixModsStatus,
    /// Mods whose repairs are now in the package.
    pub fixed: Vec<ModId>,
    /// Requested mods that were not repaired, with the reason.
    pub skipped: Vec<(ModId, String)>,
    /// The package written, or `None` when there was nothing to repair (any
    /// previous package was then removed).
    pub overlay: Option<PathBuf>,
    /// `gameinfo.gi` gained the `Game citadel/shiv_repair` mount.
    pub gameinfo_changed: bool,
    /// Backup set written before anything changed (`files/<name>` plus
    /// `repair.json` with each file's folder); [`restore_last`] undoes this
    /// apply from it. `None` when nothing on disk changed.
    pub backup: Option<PathBuf>,
    pub packed_files: usize,
    /// Choices the old app asked the player to review; Shiv applies the
    /// game's own load order for them and reports them here.
    pub notes: Vec<String>,
}

/// Whether the repair package on disk still matches the installed mods and game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OverlayState {
    Absent,
    Current,
    /// Mods or the game changed since [`apply`]; the package may now repair
    /// files that are gone or changed. Apply again (or with no mods) to fix it.
    Stale,
}

/// Directory storing timestamped repair backups for `paths`.
#[must_use]
pub fn backups_dir(paths: &GamePaths) -> PathBuf {
    backup_dir(paths)
}

/// `game/citadel` of the install.
fn citadel(paths: &GamePaths) -> PathBuf {
    paths.root.join("game").join("citadel")
}

/// Folder that holds the repair package, its receipt and learned game data.
#[must_use]
pub fn overlay_dir(paths: &GamePaths) -> PathBuf {
    citadel(paths).join(OVERLAY_DIR)
}

fn backup_dir(paths: &GamePaths) -> PathBuf {
    citadel(paths).join("shiv_repair_backups")
}

fn legacy_backup_dir(paths: &GamePaths) -> PathBuf {
    paths.addons.join(".shiv").join("repair-backups")
}

const KEEP_BACKUPS: usize = 5;

fn acquire_guard(addons: &Path) -> Result<InstallGuard, RepairError> {
    InstallGuard::acquire(addons).map_err(|err| match err {
        InstallError::AlreadyInstalling => {
            RepairError::InvalidInput("Another mod install or repair is already in progress".into())
        }
        InstallError::Io { source, .. } => RepairError::Io(source),
        other => RepairError::InvalidInput(other.to_string()),
    })
}

/// The installed game build (`ClientVersion` in `game/citadel/steam.inf`).
/// Pass it to [`analyze`]; [`apply`] reads it itself.
#[must_use]
pub fn game_build(paths: &GamePaths) -> Option<u64> {
    fs::read_to_string(citadel(paths).join("steam.inf"))
        .ok()?
        .lines()
        .find_map(|line| {
            line.trim()
                .strip_prefix("ClientVersion=")
                .and_then(|version| version.trim().parse().ok())
        })
}

fn version(build_id: u64) -> Option<u32> {
    u32::try_from(build_id).ok().filter(|build| *build != 0)
}

// ---------------------------------------------------------------------------
// Installed mods

struct Installed {
    id: ModId,
    name: String,
    files: Vec<String>,
    enabled: bool,
    vpks: Vec<InstalledVpk>,
}

impl Installed {
    fn input(&self) -> LocalizationModInput {
        LocalizationModInput {
            mod_id: self.id.clone(),
            vpks: self.vpks.iter().map(|vpk| vpk.file.clone()).collect(),
        }
    }

    /// VPKs the game loads: enabled `pakNN_dir.vpk` files.
    fn mounted(&self) -> impl Iterator<Item = (u32, &InstalledVpk)> {
        self.vpks
            .iter()
            .filter(|vpk| vpk.enabled)
            .filter_map(|vpk| Some((vpk.pak?, vpk)))
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn installed(addons_dir: &Path) -> Result<Vec<Installed>, RepairError> {
    // `sidecar::group` hides listing errors; probe the directory once instead
    // of calling `addons::list` twice.
    match fs::read_dir(addons_dir) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(RepairError::InvalidInput(error.to_string())),
    }
    Ok(sidecar::group(addons_dir)
        .into_iter()
        .map(|group| {
            let files: Vec<String> = group.vpks.iter().map(|vpk| file_name(&vpk.file)).collect();
            let (id, name) = if let Some(sidecar) = &group.sidecar {
                (sidecar.mod_id.clone(), sidecar.name.clone())
            } else {
                let first = files.first().cloned().unwrap_or_default();
                let stem = first.strip_suffix(DISABLED_EXT).unwrap_or(&first);
                (format!("file:{stem}"), stem.to_owned())
            };
            Installed {
                id,
                name,
                files,
                enabled: group.vpks.iter().any(|vpk| vpk.enabled),
                vpks: group.vpks,
            }
        })
        .collect())
}

/// Every loaded VPK in engine order (pak number), one input each, as in the
/// old `inventory::mounted_inputs`.
fn mounted(installed: &[Installed]) -> Vec<(u32, &str, &InstalledVpk)> {
    let mut mounted: Vec<_> = installed
        .iter()
        .flat_map(|m| m.mounted().map(move |(pak, vpk)| (pak, m.id.as_str(), vpk)))
        .collect();
    mounted.sort_by_key(|(pak, _, _)| *pak);
    mounted
}

// ---------------------------------------------------------------------------
// Receipt and learned history (old `receipt.rs`, `history.rs`)

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct InputStamp {
    mod_id: String,
    file: String,
    length: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Receipt {
    revision: u32,
    game_build: Option<u32>,
    inputs: Vec<InputStamp>,
    fixed: BTreeSet<ModId>,
    overlay_hash: Option<String>,
    #[serde(default)]
    overlay_len: Option<u64>,
    #[serde(default)]
    overlay_modified: Option<SystemTime>,
}

/// Lightweight fingerprint of everything a Repair check depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateSignature {
    game_build: Option<u32>,
    inputs: Vec<InputStamp>,
    overlay_state: OverlayState,
    can_undo: bool,
    has_package: bool,
    prefs_stamp: Option<(u64, Option<SystemTime>)>,
    resolutions_stamp: Option<(u64, Option<SystemTime>)>,
}

/// Single-pass Repair scan result: health verdicts plus overlay and undo state.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    pub mods: Vec<ModHealth>,
    pub overlay_state: OverlayState,
    pub can_undo: bool,
    pub has_package: bool,
}

fn stamp(mod_id: &str, path: &Path) -> io::Result<InputStamp> {
    let metadata = fs::metadata(path)?;
    Ok(InputStamp {
        mod_id: mod_id.to_owned(),
        file: file_name(path),
        length: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

fn stamps(installed: &[Installed]) -> io::Result<Vec<InputStamp>> {
    let mut out = Vec::new();
    for (_, mod_id, vpk) in mounted(installed) {
        out.push(stamp(mod_id, &vpk.file)?);
        for chunk in &vpk.chunks {
            out.push(stamp(mod_id, chunk)?);
        }
    }
    Ok(out)
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB hash buffer avoids per-file heap allocation"
)]
fn digest(path: &Path) -> io::Result<Option<String>> {
    let mut file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let length = file.read(&mut buffer)?;
        if length == 0 {
            break;
        }
        hasher.update(&buffer[..length]);
    }
    Ok(Some(crate::hex_lower(&hasher.finalize())))
}

fn load_receipt(dir: &Path) -> Option<Receipt> {
    let bytes = fs::read(dir.join(RECEIPT_NAME)).ok()?;
    match serde_json::from_slice::<Receipt>(&bytes) {
        Ok(receipt) if receipt.revision == REPAIR_REVISION => Some(receipt),
        _ => None,
    }
}

impl Receipt {
    fn is_current(&self, game_build: Option<u32>, inputs: &[InputStamp], overlay: &Path) -> bool {
        if self.revision != REPAIR_REVISION
            || self.game_build != game_build
            || self.inputs != inputs
            || self.overlay_hash.is_none()
        {
            return false;
        }
        let Ok(meta) = fs::metadata(overlay) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        if let (Some(expected_len), Some(expected_mod)) = (self.overlay_len, self.overlay_modified)
            && meta.len() == expected_len
            && meta.modified().ok() == Some(expected_mod)
        {
            return true;
        }
        digest(overlay).ok().flatten() == self.overlay_hash
    }
}

fn mounts_overlay(paths: &GamePaths) -> bool {
    fs::read_to_string(&paths.gameinfo)
        .ok()
        .and_then(|text| gameinfo::mounts_overlay(&text).ok())
        .unwrap_or(false)
}

fn overlay_state_for(
    paths: &GamePaths,
    version: Option<u32>,
    installed: &[Installed],
    mounted_overlay: bool,
) -> (OverlayState, BTreeSet<ModId>) {
    let dir = overlay_dir(paths);
    let overlay = dir.join(OVERLAY_VPK_NAME);
    if !overlay.is_file() {
        return (OverlayState::Absent, BTreeSet::new());
    }
    if !mounted_overlay {
        return (OverlayState::Stale, BTreeSet::new());
    }
    let Some(receipt) = load_receipt(&dir) else {
        return (OverlayState::Stale, BTreeSet::new());
    };
    let Ok(inputs) = stamps(installed) else {
        return (OverlayState::Stale, BTreeSet::new());
    };
    if receipt.is_current(version, &inputs, &overlay) {
        (OverlayState::Current, receipt.fixed)
    } else {
        (OverlayState::Stale, BTreeSet::new())
    }
}

/// Whether the package on disk is mounted and still matches the installed mods and game.
#[must_use]
pub fn overlay_state(paths: &GamePaths) -> OverlayState {
    let dir = overlay_dir(paths);
    if !dir.join(OVERLAY_VPK_NAME).is_file() {
        return OverlayState::Absent;
    }
    let mounted = mounts_overlay(paths);
    if !mounted {
        return OverlayState::Stale;
    }
    let Ok(installed) = installed(&paths.addons) else {
        return OverlayState::Stale;
    };
    let ver = game_build(paths).and_then(version);
    overlay_state_for(paths, ver, &installed, true).0
}

fn file_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let meta = fs::metadata(path).ok()?;
    meta.is_file().then(|| (meta.len(), meta.modified().ok()))
}

fn read_bounded(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= limit).then_some(bytes)
}

fn prefs_path(paths: &GamePaths) -> PathBuf {
    paths.addons.join(".shiv").join(PREFS_NAME)
}

fn resolutions_path(paths: &GamePaths) -> PathBuf {
    paths.addons.join(".shiv").join(RESOLUTIONS_NAME)
}

/// Load per-profile repair opt-outs (`addons/.shiv/repair-prefs.json`).
#[must_use]
pub fn load_prefs(paths: &GamePaths) -> RepairPrefs {
    read_bounded(&prefs_path(paths), MAX_PREFS_BYTES)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Set or clear the `"Use original files"` opt-out for `mod_id` in this profile.
///
/// # Errors
///
/// Returns an error if acquiring the install lock or writing `repair-prefs.json` fails.
pub fn set_mod_opted_out(
    paths: &GamePaths,
    mod_id: &str,
    opted_out: bool,
) -> Result<RepairPrefs, RepairError> {
    let _guard = acquire_guard(&paths.addons)?;
    let mut prefs = load_prefs(paths);
    if opted_out {
        prefs.opted_out.insert(mod_id.to_owned());
    } else {
        prefs.opted_out.remove(mod_id);
    }
    let path = prefs_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(&prefs)
        .map_err(|e| RepairError::InvalidInput(format!("Could not encode repair prefs: {e}")))?;
    write_atomic(&path, &bytes, None)?;
    Ok(prefs)
}

/// Load per-profile conflict resolutions (`addons/.shiv/repair-resolutions.json`).
#[must_use]
pub fn load_resolutions(paths: &GamePaths) -> Vec<LocalizationResolution> {
    read_bounded(&resolutions_path(paths), MAX_RESOLUTIONS_BYTES)
        .and_then(|bytes| serde_json::from_slice::<SavedResolutions>(&bytes).ok())
        .map_or_else(Vec::new, |s| s.resolutions)
}

/// Save per-profile conflict resolutions (`addons/.shiv/repair-resolutions.json`),
/// keeping the latest entry per `conflict_key`.
///
/// # Errors
///
/// Returns an error if acquiring the install lock or writing the file fails.
pub fn save_resolutions(
    paths: &GamePaths,
    resolutions: &[LocalizationResolution],
) -> Result<(), RepairError> {
    let _guard = acquire_guard(&paths.addons)?;
    let mut deduped: BTreeMap<String, LocalizationResolution> = BTreeMap::new();
    for res in resolutions {
        if !res.conflict_key.trim().is_empty() {
            deduped.insert(res.conflict_key.clone(), res.clone());
        }
    }
    let saved = SavedResolutions {
        resolutions: deduped.into_values().collect(),
    };
    let path = resolutions_path(paths);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(&saved).map_err(|e| {
        RepairError::InvalidInput(format!("Could not encode conflict choices: {e}"))
    })?;
    write_atomic(&path, &bytes, None)?;
    Ok(())
}

/// Fast fingerprint of everything a full [`scan`] reads: installed pak stamps,
/// game build, overlay freshness, undo/package flags, and per-profile repair settings.
///
/// # Errors
///
/// Returns an error when the addons folder cannot be listed.
pub fn state_signature(paths: &GamePaths) -> Result<StateSignature, RepairError> {
    let installed = installed(&paths.addons)?;
    let inputs = stamps(&installed)?;
    let ver = game_build(paths).and_then(version);
    let mounted = mounts_overlay(paths);
    let has_overlay = overlay_dir(paths).join(OVERLAY_VPK_NAME).is_file();
    let (state, _) = overlay_state_for(paths, ver, &installed, mounted);
    Ok(StateSignature {
        game_build: ver,
        inputs,
        overlay_state: state,
        can_undo: can_undo(paths),
        has_package: has_overlay || mounted,
        prefs_stamp: file_stamp(&prefs_path(paths)),
        resolutions_stamp: file_stamp(&resolutions_path(paths)),
    })
}

fn load_history(dir: &Path) -> VdataHistoryIndex {
    match fs::read(dir.join(HISTORY_NAME)) {
        Ok(bytes) => VdataHistoryIndex::from_bytes(&bytes).unwrap_or_else(|error| {
            log::warn!("Ignoring unreadable learned game data: {error}");
            VdataHistoryIndex::default()
        }),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("Could not read learned game data: {error}");
            }
            VdataHistoryIndex::default()
        }
    }
}

/// Replace `path` with `bytes` through a synced temp file in the same folder.
pub(crate) fn write_atomic(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), RepairError> {
    let parent = path
        .parent()
        .ok_or_else(|| RepairError::InvalidInput(format!("{} has no parent", path.display())))?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    if let Some(permissions) = permissions {
        fs::set_permissions(staged.path(), permissions)?;
    } else {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(staged.path(), fs::Permissions::from_mode(0o644))?;
        }
    }
    staged
        .persist(path)
        .map_err(|error| RepairError::Io(error.error))?;
    Ok(())
}

fn remove_if_exists(path: &Path) -> Result<(), RepairError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

// ---------------------------------------------------------------------------
// Player-facing text

fn symptom_label(symptom: ModHealthSymptom) -> &'static str {
    match symptom {
        ModHealthSymptom::CameraAim => "Camera and aim",
        ModHealthSymptom::Animations => "Animation",
        ModHealthSymptom::Appearance => "Material and texture",
        ModHealthSymptom::Model => "Model",
        ModHealthSymptom::GameData => "Game data",
        ModHealthSymptom::CrashRisk => "Crash risk",
    }
}

fn asset_repair_label(kind: &AssetRepairKind) -> &'static str {
    match kind {
        AssetRepairKind::AnimationSkeleton | AssetRepairKind::AnimationSkeletonRebased => {
            "match the animation skeleton to the current hero"
        }
        AssetRepairKind::AnimationInterface => "update the animation interface",
        AssetRepairKind::AnimationClipTracks => "reorder animation clip tracks",
        AssetRepairKind::AnimationRigRebase => "rebase animations onto the current rig",
        AssetRepairKind::CameraInterface => "update the camera interface",
        AssetRepairKind::CameraControls => "update camera controls",
        AssetRepairKind::CameraAttachmentFrame => "fix the camera attachment",
        AssetRepairKind::MaterialBindings => "update material bindings",
        AssetRepairKind::ModelRelocation => "move the model to its current path",
        AssetRepairKind::TaggedSounds => "update sound tags",
    }
}

fn data_repair_label(kind: &DataRepairKind) -> &'static str {
    match kind {
        DataRepairKind::HeroDevelopmentState => "keep the hero's current availability",
        DataRepairKind::InheritedDefinition => "add a definition the game now requires",
        DataRepairKind::RetainedDependency => "keep an entry the mod depends on",
        DataRepairKind::CurrentReference => "point a reference at its current target",
        DataRepairKind::EnumMapEntry => "update a value the game renamed",
        DataRepairKind::RestoredGameData => "restore game data the mod leaves out",
        DataRepairKind::RestoredGameText => "restore game text the mod leaves out",
    }
}

/// One line per repair the package makes for `mod_id`.
fn changes(analysis: &LocalizationOverlayAnalysis, mod_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |line: String| {
        if !out.contains(&line) {
            out.push(line);
        }
    };
    for repair in analysis.asset_repairs.iter().filter(|r| r.mod_id == mod_id) {
        push(format!(
            "{}: {}",
            repair.file_path,
            asset_repair_label(&repair.kind)
        ));
    }
    for repair in analysis.data_repairs.iter().filter(|r| r.mod_id == mod_id) {
        let label = data_repair_label(&repair.kind);
        if repair.row_name.is_empty() {
            push(format!("{}: {label}", repair.file_path));
        } else {
            push(format!(
                "{} ({}): {label}",
                repair.file_path, repair.row_name
            ));
        }
    }
    out
}

/// One line per warning recorded for `mod_id` on loaded files.
fn warning_lines(analysis: &LocalizationOverlayAnalysis, mod_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |line: String| {
        if !out.contains(&line) {
            out.push(line);
        }
    };
    for warning in analysis
        .asset_warnings
        .iter()
        .filter(|w| w.mod_id == mod_id && !analysis.unloaded_models.contains(&w.file_path))
    {
        let tag = if mod_health::affects_mod(analysis, warning) {
            ""
        } else {
            " [informational]"
        };
        push(format!(
            "{}: {:?} ({}){tag}",
            warning.file_path, warning.kind, warning.detail
        ));
    }
    for warning in analysis.data_warnings.iter().filter(|w| w.mod_id == mod_id) {
        if warning.row_name.is_empty() {
            push(format!(
                "{}: {:?} ({})",
                warning.file_path, warning.kind, warning.field_path
            ));
        } else {
            push(format!(
                "{} ({}): {:?} ({})",
                warning.file_path, warning.row_name, warning.kind, warning.field_path
            ));
        }
    }
    for warning in analysis
        .parse_warnings
        .iter()
        .filter(|w| w.mod_id == mod_id)
    {
        let detail = warning.error.clone().unwrap_or_else(|| {
            format!("Skipped {} unreadable line(s)", warning.skipped_lines.len())
        });
        push(format!(
            "{}: LocalizationParse ({detail})",
            warning.file_path
        ));
    }
    out
}

fn describe(
    m: &Installed,
    detail: mod_health::ModHealth,
    changes: Vec<String>,
    warnings: Vec<String>,
) -> ModHealth {
    let repairs = detail.repairs;
    let plural = if repairs == 1 { "" } else { "s" };
    let (status, summary) = match detail.status {
        ModHealthStatus::Works => (
            RepairStatus::Works,
            "Works with the current game".to_owned(),
        ),
        ModHealthStatus::NotCovered => (
            RepairStatus::Works,
            "Nothing in this mod needs checking".to_owned(),
        ),
        ModHealthStatus::Fixable => (
            RepairStatus::Fixable,
            format!("{repairs} repair{plural} available"),
        ),
        ModHealthStatus::OriginalFiles => (
            RepairStatus::OriginalFiles,
            "Using original files (opted out)".to_owned(),
        ),
        ModHealthStatus::PartlyFixable => (
            RepairStatus::PartlyFixable,
            format!("{repairs} repair{plural} available; some problems remain"),
        ),
        ModHealthStatus::Fixed => (RepairStatus::Fixed, "Repaired".to_owned()),
        ModHealthStatus::NeedsUpdate => (
            RepairStatus::NeedsUpdate,
            "Needs an update from its author".to_owned(),
        ),
    };
    let remaining = detail
        .remaining_symptoms
        .iter()
        .map(|symptom| {
            format!(
                "{} problems remain until the author updates the mod",
                symptom_label(*symptom)
            )
        })
        .collect();
    ModHealth {
        mod_id: m.id.clone(),
        name: m.name.clone(),
        files: m.files.clone(),
        enabled: m.enabled,
        status,
        summary,
        changes,
        remaining,
        warnings,
        error: None,
        detail: Some(detail),
    }
}

fn not_checked(m: &Installed, reason: String) -> ModHealth {
    ModHealth {
        mod_id: m.id.clone(),
        name: m.name.clone(),
        files: m.files.clone(),
        enabled: m.enabled,
        status: RepairStatus::NotChecked,
        summary: "Could not be checked".to_owned(),
        changes: Vec::new(),
        remaining: Vec::new(),
        warnings: Vec::new(),
        error: Some(reason),
        detail: None,
    }
}

/// What the old app paused launch for (`requires_review`). Shiv has no review
/// dialog: the package keeps the game's own load order for these, so they are
/// reported instead.
fn review_notes(analysis: &LocalizationOverlayAnalysis) -> Vec<String> {
    let mut notes = Vec::new();
    let mut note = |count: usize, text: &str| {
        if count > 0 {
            notes.push(format!("{count} {text}"));
        }
    };
    note(
        analysis.conflicts.len() + analysis.compiled_data_conflicts.len(),
        "text or data entries are changed by more than one mod; the mod loaded first wins",
    );
    note(
        analysis
            .baselines
            .iter()
            .filter(|baseline| baseline.evidence.status != BaselineStatus::Matched)
            .count(),
        "game data files could not be matched to a known game build; the mod's values were kept",
    );
    note(
        analysis.snapshot_warnings.len() + analysis.parse_warnings.len(),
        "text files could not be read completely",
    );
    note(
        analysis
            .asset_warnings
            .iter()
            .filter(|warning| {
                warning.kind == AssetWarningKind::OverlappingModel
                    && !analysis.unloaded_models.contains(&warning.file_path)
            })
            .count(),
        "models are replaced by more than one mod",
    );
    note(
        analysis
            .data_warnings
            .iter()
            .filter(|warning| {
                matches!(
                    warning.reason,
                    WarningReason::CompetingDefinitions | WarningReason::UnreadableResource
                )
            })
            .count(),
        "game data definitions compete or could not be read",
    );
    notes
}

// ---------------------------------------------------------------------------
// analyze / apply

const MAX_ANALYSIS_WORKERS: usize = 2;

enum ObservedMod {
    Uncovered,
    Standalone(ModId, StandaloneMod),
}

fn precheck_mod(
    m: &Installed,
) -> Result<Option<localization_overlay::LocalizationModInput>, RepairError> {
    let input = m.input();
    if localization_overlay::has_checkable_resources(&input)? {
        Ok(Some(input))
    } else {
        Ok(None)
    }
}

fn observe_prechecked_mod(
    game: &Arc<GameIndex>,
    prechecked: Result<Option<localization_overlay::LocalizationModInput>, RepairError>,
    id: &ModId,
    observed: &mut VdataHistoryIndex,
    version: Option<u32>,
    recorded: &mut BTreeSet<String>,
) -> Result<ObservedMod, RepairError> {
    let Some(input) = prechecked? else {
        return Ok(ObservedMod::Uncovered);
    };
    let (standalone, _) = StandaloneMod::observe(game, input, observed, version, recorded)?;
    Ok(ObservedMod::Standalone(id.clone(), standalone))
}

#[cfg(test)]
fn observe_mod(
    game: &Arc<GameIndex>,
    m: &Installed,
    observed: &mut VdataHistoryIndex,
    version: Option<u32>,
    recorded: &mut BTreeSet<String>,
) -> Result<ObservedMod, RepairError> {
    let prechecked = precheck_mod(m);
    observe_prechecked_mod(game, prechecked, &m.id, observed, version, recorded)
}

type ModCheckOutcome = Result<(ModFindings, Vec<String>, Vec<String>), RepairError>;

fn analyse_observed(
    item: Result<ObservedMod, RepairError>,
    observed: &VdataHistoryIndex,
) -> ModCheckOutcome {
    match item? {
        ObservedMod::Uncovered => Ok((ModFindings::uncovered(), Vec::new(), Vec::new())),
        ObservedMod::Standalone(id, standalone) => {
            let plan = standalone.analyse(observed)?;
            Ok((
                ModFindings::from_analysis(&plan.analysis, &id, true),
                changes(&plan.analysis, &id),
                warning_lines(&plan.analysis, &id),
            ))
        }
    }
}

fn analyse_queue(
    queue: &Mutex<std::iter::Enumerate<std::vec::IntoIter<Result<ObservedMod, RepairError>>>>,
    observed: &VdataHistoryIndex,
    mut emit: impl FnMut(usize, ModCheckOutcome) -> bool,
) {
    loop {
        let next = queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .next();
        let Some((index, item)) = next else {
            break;
        };
        if !emit(index, analyse_observed(item, observed)) {
            break;
        }
    }
}

fn analyse_mods(
    observing: Vec<Result<ObservedMod, RepairError>>,
    observed: &VdataHistoryIndex,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Vec<ModCheckOutcome> {
    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(MAX_ANALYSIS_WORKERS);
    analyse_on(workers, observing, observed, on_progress)
}

fn analyse_on(
    workers: usize,
    observing: Vec<Result<ObservedMod, RepairError>>,
    observed: &VdataHistoryIndex,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Vec<ModCheckOutcome> {
    let count = observing.len();
    on_progress(ScanProgress {
        checked: 0,
        total: count,
    });
    if workers <= 1 || count <= 1 {
        return observing
            .into_iter()
            .enumerate()
            .map(|(i, item)| {
                let res = analyse_observed(item, observed);
                on_progress(ScanProgress {
                    checked: i + 1,
                    total: count,
                });
                res
            })
            .collect();
    }
    let queue = Mutex::new(observing.into_iter().enumerate());
    let (sender, receiver) = std::sync::mpsc::channel();
    let mut slots: Vec<Option<ModCheckOutcome>> =
        std::iter::repeat_with(|| None).take(count).collect();
    std::thread::scope(|scope| {
        let mut started = 0usize;
        for _ in 0..workers.min(count) {
            let sender = sender.clone();
            let queue = &queue;
            let worker = std::thread::Builder::new().spawn_scoped(scope, move || {
                analyse_queue(queue, observed, |index, outcome| {
                    sender.send((index, outcome)).is_ok()
                });
            });
            match worker {
                Ok(_) => started += 1,
                Err(error) => {
                    log::warn!("Could not start a repair analysis worker: {error}");
                    break;
                }
            }
        }
        drop(sender);
        if started == 0 {
            let mut done = 0usize;
            analyse_queue(&queue, observed, |index, outcome| {
                if let Some(slot) = slots.get_mut(index) {
                    *slot = Some(outcome);
                }
                done += 1;
                on_progress(ScanProgress {
                    checked: done,
                    total: count,
                });
                true
            });
        } else {
            for (done, (index, outcome)) in receiver.into_iter().enumerate() {
                if let Some(slot) = slots.get_mut(index) {
                    *slot = Some(outcome);
                }
                on_progress(ScanProgress {
                    checked: done + 1,
                    total: count,
                });
            }
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.unwrap_or_else(|| {
                Err(RepairError::InvalidInput(
                    "repair analysis worker stopped before reporting a result".into(),
                ))
            })
        })
        .collect()
}

/// Checks every installed mod, enabled or not, on its own against the
/// installed game and returns its verdict and what a repair would change.
/// Reads files only: nothing is written, renamed or created. `build_id` is
/// [`game_build`] (0 when unknown). A mod that cannot be read is reported as
/// [`RepairStatus::NotChecked`]; an unreadable addons folder yields no rows.
#[must_use]
pub fn analyze(paths: &GamePaths, build_id: u64) -> Vec<ModHealth> {
    let _cache_scope = localization_overlay::enter_cache_scope();
    let installed = match installed(&paths.addons) {
        Ok(installed) => installed,
        Err(error) => {
            log::warn!("Could not list mods for a repair check: {error}");
            return Vec::new();
        }
    };
    let mounted = mounts_overlay(paths);
    let version = version(build_id);
    let (_, applied) = overlay_state_for(paths, version, &installed, mounted);
    analyze_installed(paths, &installed, version, &applied, &|_| {})
}

/// Single-pass repair scan returning mod health verdicts, overlay status, and
/// undo/package flags without re-reading the addons folder or `Receipt` multiple times.
///
/// # Errors
///
/// Returns an error when the addons folder cannot be listed.
pub fn scan(paths: &GamePaths, build_id: u64) -> Result<ScanReport, RepairError> {
    scan_with_progress(paths, build_id, &|_| {})
}

/// Like [`scan`], reporting per-mod progress via `on_progress`.
///
/// # Errors
///
/// Returns an error when the addons folder cannot be listed.
pub fn scan_with_progress(
    paths: &GamePaths,
    build_id: u64,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Result<ScanReport, RepairError> {
    let _cache_scope = localization_overlay::enter_cache_scope();
    let installed = installed(&paths.addons)?;
    let mounted = mounts_overlay(paths);
    let has_overlay = overlay_dir(paths).join(OVERLAY_VPK_NAME).is_file();
    let version = version(build_id);
    let (overlay_state, applied) = overlay_state_for(paths, version, &installed, mounted);
    let mods = analyze_installed(paths, &installed, version, &applied, on_progress);
    Ok(ScanReport {
        mods,
        overlay_state,
        can_undo: can_undo(paths),
        has_package: has_overlay || mounted,
    })
}

fn analyze_installed(
    paths: &GamePaths,
    installed: &[Installed],
    version: Option<u32>,
    applied: &BTreeSet<ModId>,
    on_progress: &(dyn Fn(ScanProgress) + Sync),
) -> Vec<ModHealth> {
    if installed.is_empty() {
        return Vec::new();
    }
    let prefs = load_prefs(paths);
    let prechecked: Vec<_> = installed.iter().map(precheck_mod).collect();
    let outcomes: Vec<ModCheckOutcome> = if prechecked.iter().any(|res| matches!(res, Ok(Some(_))))
    {
        let game = match GameIndex::open(&citadel(paths)) {
            Ok(game) => Arc::new(game),
            Err(error) => {
                let reason = format!("Could not read the game files: {error}");
                return installed
                    .iter()
                    .map(|m| not_checked(m, reason.clone()))
                    .collect();
            }
        };
        // Learned only in memory here; `apply` saves what it learns.
        let mut observed = load_history(&overlay_dir(paths));
        // Decoded once for all mods here and freed when the check returns.
        let _embedded = VdataHistoryIndex::embedded();
        let mut recorded = BTreeSet::new();
        // Learn every mod's game tables sequentially before parallel analyses borrow `observed`.
        let observing: Vec<_> = installed
            .iter()
            .zip(prechecked)
            .map(|(m, check)| {
                observe_prechecked_mod(&game, check, &m.id, &mut observed, version, &mut recorded)
            })
            .collect();
        analyse_mods(observing, &observed, on_progress)
    } else {
        on_progress(ScanProgress {
            checked: installed.len(),
            total: installed.len(),
        });
        prechecked
            .into_iter()
            .map(|res| match res {
                Ok(_) => Ok((ModFindings::uncovered(), Vec::new(), Vec::new())),
                Err(error) => Err(error),
            })
            .collect()
    };
    let checked_at = rfc3339_utc_now();
    let mut out = Vec::with_capacity(installed.len());
    for (m, outcome) in installed.iter().zip(outcomes) {
        match outcome {
            Ok((findings, changes, warnings)) => {
                let choice = if applied.contains(&m.id) {
                    CompatibilityChoice::Enabled
                } else if prefs.opted_out.contains(&m.id) {
                    CompatibilityChoice::OriginalFiles
                } else {
                    CompatibilityChoice::Unset
                };
                let detail = findings.health(
                    &m.id,
                    choice,
                    version,
                    &checked_at,
                    ModHealthSource::Standalone,
                );
                out.push(describe(m, detail, changes, warnings));
            }
            Err(error) => {
                log::warn!("Skipped repair check for mod {}: {error}", m.id);
                out.push(not_checked(m, error.to_string()));
            }
        }
    }
    out
}

/// Repairs exactly `mods` (repairs of mods not listed are dropped; an empty
/// list removes the package). Refuses while the game runs. See the module
/// docs for what is written and backed up.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] if Deadlock is running, or an error
/// when listing mods, building the repair plan, backing up targets, or writing
/// the package fails (failed writes are rolled back from the backup set).
pub fn apply(paths: &GamePaths, mods: &[ModId]) -> Result<FixReport, RepairError> {
    apply_with(paths, mods, || game::running_at(&paths.root))
}

struct ApplyOutputs<'a> {
    dir: &'a Path,
    overlay: &'a Path,
    gameinfo_path: &'a Path,
    staged: Option<tempfile::TempPath>,
    has_result: bool,
    learned: Option<VdataHistoryIndex>,
    new_gameinfo: Option<String>,
    gameinfo_permissions: Option<fs::Permissions>,
    version: Option<u32>,
    stamps: Vec<InputStamp>,
    selected: BTreeSet<ModId>,
}

fn select_repairable_mods(
    installed: &[Installed],
    mods: &[ModId],
) -> (BTreeSet<ModId>, Vec<(ModId, String)>) {
    let mut selected = BTreeSet::new();
    let mut skipped = Vec::new();
    for id in mods {
        match installed.iter().find(|m| &m.id == id) {
            None => skipped.push((id.clone(), "Not installed".to_owned())),
            Some(m) if m.mounted().next().is_none() => skipped.push((
                id.clone(),
                "The game does not load this mod; enable it first".to_owned(),
            )),
            Some(_) => {
                selected.insert(id.clone());
            }
        }
    }
    (selected, skipped)
}

fn filter_valid_resolutions(
    analysis: &LocalizationOverlayAnalysis,
    resolutions: &[LocalizationResolution],
) -> Vec<LocalizationResolution> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for res in resolutions {
        if !seen.insert(&res.conflict_key) {
            continue;
        }
        if let Some(conflict) = analysis
            .conflicts
            .iter()
            .find(|c| c.key == res.conflict_key)
        {
            if res.use_vanilla {
                if conflict.vanilla_value.is_some() {
                    out.push(res.clone());
                }
                continue;
            }
            let valid_candidate = conflict.candidates.iter().any(|c| {
                res.winner_mod_id.as_deref() == Some(c.mod_id.as_str())
                    && res
                        .winner_source_vpk
                        .as_deref()
                        .is_none_or(|v| v == c.source_vpk)
            });
            if valid_candidate {
                out.push(res.clone());
            }
        } else if let Some(conflict) = analysis
            .compiled_data_conflicts
            .iter()
            .find(|c| c.key == res.conflict_key)
        {
            if res.use_vanilla {
                if conflict.existed_in_vanilla {
                    out.push(res.clone());
                }
                continue;
            }
            let valid_candidate = conflict.candidates.iter().any(|c| {
                res.winner_mod_id.as_deref() == Some(c.mod_id.as_str())
                    && res
                        .winner_source_vpk
                        .as_deref()
                        .is_none_or(|v| v == c.source_vpk)
            });
            if valid_candidate {
                out.push(res.clone());
            }
        }
    }
    out
}

fn stage_overlay_archive(
    dir: &Path,
    plan: Option<&LocalizationOverlayPlan>,
    selected: &BTreeSet<ModId>,
    resolutions: &[LocalizationResolution],
) -> Result<
    (
        Option<LocalizationOverlayApplyResult>,
        Option<tempfile::TempPath>,
    ),
    RepairError,
> {
    let Some(plan) = plan.filter(|_| !selected.is_empty()) else {
        return Ok((None, None));
    };
    fs::create_dir_all(dir)?;
    let active = filter_valid_resolutions(&plan.analysis, resolutions);
    // The packer replaces this path; staged beside the package so the
    // final rename stays on one filesystem.
    let path = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
    let written = plan.write(&path, &active)?;
    if written.has_overlay {
        Ok((Some(written), Some(path)))
    } else {
        Ok((None, None))
    }
}

fn write_apply_outputs(outputs: ApplyOutputs<'_>) -> Result<(), RepairError> {
    // Package, learned data, receipt, then the mount.
    if let Some(staged) = outputs.staged {
        staged
            .persist(outputs.overlay)
            .map_err(|error| RepairError::Io(error.error))?;
    } else {
        remove_if_exists(outputs.overlay)?;
    }
    if let Some(observed) = outputs.learned {
        // Learning is reproducible; a failed save must not fail the repair.
        match observed.to_bytes() {
            Ok(bytes) => {
                if let Err(error) = write_atomic(&outputs.dir.join(HISTORY_NAME), &bytes, None) {
                    log::warn!("Could not save learned game data: {error}");
                }
            }
            Err(error) => log::warn!("Could not encode learned game data: {error}"),
        }
    }
    if outputs.has_result {
        let overlay_meta = fs::metadata(outputs.overlay).ok();
        let receipt = Receipt {
            revision: REPAIR_REVISION,
            game_build: outputs.version,
            inputs: outputs.stamps,
            fixed: outputs.selected,
            overlay_hash: digest(outputs.overlay)?,
            overlay_len: overlay_meta.as_ref().map(fs::Metadata::len),
            overlay_modified: overlay_meta.and_then(|m| m.modified().ok()),
        };
        let bytes = serde_json::to_vec_pretty(&receipt).map_err(|error| {
            RepairError::InvalidInput(format!("Could not record the repair package: {error}"))
        })?;
        write_atomic(&outputs.dir.join(RECEIPT_NAME), &bytes, None)?;
    } else {
        remove_if_exists(&outputs.dir.join(RECEIPT_NAME))?;
    }
    if let Some(text) = outputs.new_gameinfo {
        write_atomic(
            outputs.gameinfo_path,
            text.as_bytes(),
            outputs.gameinfo_permissions,
        )?;
    }
    Ok(())
}

fn rollback_failed_apply(backup: Option<&PathBuf>, cause: &RepairError) {
    let Some(backup) = backup else {
        return;
    };
    match restore_backup_set(backup) {
        Ok(_) => {
            if let Err(cleanup) = fs::remove_dir_all(backup) {
                log::warn!("Could not remove the rolled-back backup: {cleanup}");
            }
        }
        Err(rollback) => log::error!(
            "Repair failed ({cause}) and rolling back failed ({rollback}); the previous files are in {}",
            backup.display()
        ),
    }
}

struct BuiltApplyPlan {
    plan: Option<LocalizationOverlayPlan>,
    learned: Option<VdataHistoryIndex>,
    notes: Vec<String>,
    new_gameinfo: Option<String>,
    gameinfo_permissions: Option<fs::Permissions>,
}

struct ApplyPlanInputs<'a> {
    citadel: &'a Path,
    dir: &'a Path,
    gameinfo_path: &'a Path,
    inputs: &'a [LocalizationModInput],
    version: Option<u32>,
}

fn build_apply_plan(
    ctx: ApplyPlanInputs<'_>,
    selected: &mut BTreeSet<ModId>,
    skipped: &mut Vec<(ModId, String)>,
    on_progress: &(dyn Fn(RepairPlanProgress) + Sync),
) -> Result<BuiltApplyPlan, RepairError> {
    let mut plan = None;
    let mut learned = None;
    let mut notes = Vec::new();
    // Decoded once for this repair and freed when it returns.
    let _embedded = VdataHistoryIndex::embedded();
    if !selected.is_empty() {
        let (built, observed, changed) = LocalizationOverlayPlan::build_learning_history(
            ctx.citadel,
            ctx.inputs,
            load_history(ctx.dir),
            ctx.version,
            selected,
            on_progress,
        )?;
        for id in selected.clone() {
            let repaired = built.analysis.asset_repairs.iter().any(|r| r.mod_id == id)
                || built.analysis.data_repairs.iter().any(|r| r.mod_id == id);
            if !repaired {
                selected.remove(&id);
                skipped.push((id, "Nothing to repair".to_owned()));
            }
        }
        notes = review_notes(&built.analysis);
        learned = changed.then_some(observed);
        plan = Some(built);
    }
    let mut new_gameinfo = None;
    let mut gameinfo_permissions = None;
    if !selected.is_empty() {
        let text = fs::read_to_string(ctx.gameinfo_path)?;
        new_gameinfo = gameinfo::with_overlay(&text)?;
        gameinfo_permissions = Some(fs::metadata(ctx.gameinfo_path)?.permissions());
    }
    Ok(BuiltApplyPlan {
        plan,
        learned,
        notes,
        new_gameinfo,
        gameinfo_permissions,
    })
}

fn without_overlay_if_present(
    gameinfo_path: &Path,
) -> Result<(Option<String>, Option<fs::Permissions>), RepairError> {
    match fs::read_to_string(gameinfo_path) {
        Ok(text) => {
            let updated = gameinfo::without_overlay(&text)?;
            let perms = updated
                .is_some()
                .then(|| fs::metadata(gameinfo_path).map(|m| m.permissions()))
                .transpose()?;
            Ok((updated, perms))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok((None, None)),
        Err(error) => Err(error.into()),
    }
}

/// [`apply`] with an injectable running-game check.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] when `game_running()` reports true, or
/// the same listing, planning, backup, and write errors as [`apply`].
pub fn apply_with(
    paths: &GamePaths,
    mods: &[ModId],
    game_running: impl Fn() -> bool,
) -> Result<FixReport, RepairError> {
    apply_with_progress(paths, mods, None, game_running, &|_| {})
}

/// [`apply_with`] accepting optional conflict resolutions (falling back to
/// saved resolutions on disk when `None`) and reporting stage progress.
///
/// # Errors
///
/// As [`apply_with`].
pub fn apply_with_progress(
    paths: &GamePaths,
    mods: &[ModId],
    resolutions: Option<&[LocalizationResolution]>,
    game_running: impl Fn() -> bool,
    on_progress: &(dyn Fn(RepairPlanProgress) + Sync),
) -> Result<FixReport, RepairError> {
    let _cache_scope = localization_overlay::enter_cache_scope();
    // Checked first before taking the lock (and creating `.shiv/lock`): nothing
    // may be written while the game runs.
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let _guard = acquire_guard(&paths.addons)?;
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let installed = installed(&paths.addons)?;
    let citadel = citadel(paths);
    let dir = overlay_dir(paths);
    let overlay = dir.join(OVERLAY_VPK_NAME);
    let version = game_build(paths).and_then(version);

    let (mut selected, mut skipped) = select_repairable_mods(&installed, mods);
    let inputs: Vec<LocalizationModInput> = mounted(&installed)
        .into_iter()
        .map(|(_, mod_id, vpk)| LocalizationModInput {
            mod_id: mod_id.to_owned(),
            vpks: vec![vpk.file.clone()],
        })
        .collect();
    let stamps = stamps(&installed)?;

    // Build and validate everything before the first write.
    let BuiltApplyPlan {
        plan,
        learned,
        notes,
        mut new_gameinfo,
        mut gameinfo_permissions,
    } = build_apply_plan(
        ApplyPlanInputs {
            citadel: &citadel,
            dir: &dir,
            gameinfo_path: &paths.gameinfo,
            inputs: &inputs,
            version,
        },
        &mut selected,
        &mut skipped,
        on_progress,
    )?;

    on_progress(RepairPlanProgress {
        stage: RepairPlanStage::WritingPackage,
        checked: 0,
        total: 1,
    });
    let saved_resolutions;
    let effective_resolutions = match resolutions {
        Some(list) => list,
        None => {
            saved_resolutions = load_resolutions(paths);
            &saved_resolutions
        }
    };

    // Removes the package folder again if this call created it and leaves it
    // empty (nothing to repair, or a rolled-back write).
    let dir_guard = DirGuard {
        dir: dir.clone(),
        existed: dir.is_dir(),
    };
    let (result, staged) =
        stage_overlay_archive(&dir, plan.as_ref(), &selected, effective_resolutions)?;
    if result.is_none() {
        // Nothing to package: remove any leftover mount and receipt too.
        selected.clear();
        (new_gameinfo, gameinfo_permissions) = without_overlay_if_present(&paths.gameinfo)?;
    }

    // Back up, in one set, every file this call may replace, create or
    // remove; absent files are recorded so a restore removes them again.
    let mut targets: Vec<(&Path, &str)> = vec![(&dir, OVERLAY_VPK_NAME), (&dir, RECEIPT_NAME)];
    if learned.is_some() {
        targets.push((&dir, HISTORY_NAME));
    }
    let gameinfo_name = file_name(&paths.gameinfo);
    let gameinfo_dir = paths.gameinfo.parent().unwrap_or(&citadel);
    if new_gameinfo.is_some() {
        targets.push((gameinfo_dir, &gameinfo_name));
    }
    let writes = result.is_some()
        || new_gameinfo.is_some()
        || targets.iter().any(|(d, n)| d.join(n).is_file());
    // Re-check before modifying anything on disk: the game may have launched during planning.
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let backup = if writes {
        let new_dirs: Vec<&Path> = if dir_guard.existed {
            Vec::new()
        } else {
            vec![&dir]
        };
        Some(create_backup_set(&backup_dir(paths), &targets, &new_dirs)?)
    } else {
        None
    };

    let gameinfo_changed = new_gameinfo.is_some();
    let packed_files = result.as_ref().map_or(0, |result| result.packed_files);
    let fixed: Vec<ModId> = selected.iter().cloned().collect();
    if let Some(error) = write_apply_outputs(ApplyOutputs {
        dir: &dir,
        overlay: &overlay,
        gameinfo_path: &paths.gameinfo,
        staged,
        has_result: result.is_some(),
        learned,
        new_gameinfo,
        gameinfo_permissions,
        version,
        stamps,
        selected,
    })
    .err()
    {
        rollback_failed_apply(backup.as_ref(), &error);
        return Err(error);
    }
    on_progress(RepairPlanProgress {
        stage: RepairPlanStage::WritingPackage,
        checked: 1,
        total: 1,
    });
    if backup.is_some()
        && let Err(error) = prune_backups(&backup_dir(paths), KEEP_BACKUPS)
    {
        log::warn!("Could not prune repair backups: {error}");
    }

    Ok(FixReport {
        status: FixModsStatus::Applied,
        fixed,
        skipped,
        overlay: result.is_some().then_some(overlay),
        gameinfo_changed,
        backup,
        packed_files,
        notes,
    })
}

struct DirGuard {
    dir: PathBuf,
    existed: bool,
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        if !self.existed {
            // Fails while the folder holds anything, which is what we want.
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

/// What [`restore_last`] put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreReport {
    /// The backup that was restored, renamed with a `restored-` prefix so the
    /// next undo goes one repair further back.
    pub backup: PathBuf,
    pub restored: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
}

/// Whether [`restore_last`] has a repair to undo (a backup set not yet restored).
#[must_use]
pub fn can_undo(paths: &GamePaths) -> bool {
    latest_backup_set(&backup_dir(paths)).is_ok_and(|backup| backup.is_some())
        || latest_backup_set(&legacy_backup_dir(paths)).is_ok_and(|backup| backup.is_some())
}

/// Undo the last [`apply`] (or [`remove_package`]): puts back the package,
/// receipt and learned data exactly as they were before it, and removes files
/// it created. `gameinfo.gi` is not put back whole, since Performance or a
/// game update may have rewritten it since: only the repair mount is undone,
/// i.e. the `Game citadel/shiv_repair` line is removed again (or added back
/// after [`remove_package`]) in the current file, and nothing else in it
/// changes (its previous text goes to [`gameinfo_backup_path`]). If the file
/// is gone, the saved copy is put back. Refuses while the game runs.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] if Deadlock is running,
/// [`RepairError::BackupRestoreFailed`] when no undo backup exists or
/// restoring files fails, or I/O/gameinfo errors.
pub fn restore_last(paths: &GamePaths) -> Result<RestoreReport, RepairError> {
    restore_last_with(paths, || game::running_at(&paths.root))
}

fn restore_resolved_backup(
    paths: &GamePaths,
    root: &Path,
    backup: PathBuf,
) -> Result<RestoreReport, RepairError> {
    // Plan the mount edit before anything is written, then restore the backup
    // files before mutating `gameinfo.gi` so a failed restore leaves gameinfo untouched.
    let mount = undo_mount(paths, &backup)?;
    let skip_storage = match &mount {
        MountUndo::RestoreWhole => Vec::new(),
        MountUndo::Leave(stored) | MountUndo::Rewrite { stored, .. } => vec![stored.clone()],
    };
    let skip: Vec<&Path> = skip_storage.iter().map(PathBuf::as_path).collect();
    let outcome = restore_backup_set_except(&backup, &skip)?;
    let mut restored = Vec::new();
    if let MountUndo::Rewrite { text, modified, .. } = mount {
        rewrite_gameinfo(paths, &text)?;
        if let Some(modified) = modified {
            // Byte-identical to the file before the repair: keep its timestamp too.
            fs::OpenOptions::new()
                .write(true)
                .open(&paths.gameinfo)?
                .set_modified(modified)?;
        }
        restored.push(paths.gameinfo.clone());
    }
    restored.extend(outcome.restored);
    let consumed = root.join(format!("restored-{}", file_name(&backup)));
    let backup = match fs::rename(&backup, &consumed) {
        Ok(()) => consumed,
        Err(error) => {
            // Restoring the same set again is harmless: matching files are skipped.
            log::warn!("Could not mark {} as restored: {error}", backup.display());
            backup
        }
    };
    if let Err(error) = prune_backups(root, KEEP_BACKUPS) {
        log::warn!("Could not prune repair backups: {error}");
    }
    Ok(RestoreReport {
        backup,
        restored,
        removed: outcome.removed,
    })
}

/// [`restore_last`] with an injectable running-game check.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] when `game_running()` reports true, or
/// the same backup and `gameinfo.gi` errors as [`restore_last`].
pub fn restore_last_with(
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
) -> Result<RestoreReport, RepairError> {
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let _guard = acquire_guard(&paths.addons)?;
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let primary = backup_dir(paths);
    let (root, backup) = if let Some(backup) = latest_backup_set(&primary)? {
        (primary, backup)
    } else {
        let legacy = legacy_backup_dir(paths);
        let Some(backup) = latest_backup_set(&legacy)? else {
            return Err(RepairError::BackupRestoreFailed(
                "There is no repair to undo".to_owned(),
            ));
        };
        (legacy, backup)
    };
    restore_resolved_backup(paths, &root, backup)
}

/// List restorable repair backups for `paths`, newest first.
///
/// # Errors
///
/// Returns an error if the backups directory cannot be listed.
pub fn list_backups(paths: &GamePaths) -> Result<Vec<BackupSummary>, RepairError> {
    let mut items = list_backup_sets(&backup_dir(paths))?;
    if items.is_empty() {
        items = list_backup_sets(&legacy_backup_dir(paths))?;
    }
    Ok(items)
}

/// Restore a specific named backup set (`addons-backup-repair-...`).
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] while Deadlock runs, [`RepairError::InvalidInput`]
/// on unsafe names, or backup/restore errors.
pub fn restore_backup_by_name_with(
    paths: &GamePaths,
    name: &str,
    game_running: impl Fn() -> bool,
) -> Result<RestoreReport, RepairError> {
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let bare = validate_backup_name(name)?;
    let _guard = acquire_guard(&paths.addons)?;
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let primary = backup_dir(paths);
    let legacy = legacy_backup_dir(paths);
    let (root, backup) = if primary.join(bare).is_dir() {
        let p = primary.join(bare);
        (primary, p)
    } else if legacy.join(bare).is_dir() {
        let p = legacy.join(bare);
        (legacy, p)
    } else {
        return Err(RepairError::BackupRestoreFailed(format!(
            "Backup {bare} does not exist"
        )));
    };
    if fs::symlink_metadata(&backup)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(true)
    {
        return Err(RepairError::InvalidInput(format!(
            "Refusing symlinked backup folder {bare}"
        )));
    }
    restore_resolved_backup(paths, &root, backup)
}

/// Delete a specific named repair backup set.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] while Deadlock runs, [`RepairError::InvalidInput`]
/// on invalid names or symlinks, or I/O errors.
pub fn delete_backup_with(
    paths: &GamePaths,
    name: &str,
    game_running: impl Fn() -> bool,
) -> Result<(), RepairError> {
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let _guard = acquire_guard(&paths.addons)?;
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let primary = backup_dir(paths);
    if primary.join(name).exists() {
        delete_backup_set(&primary, name)
    } else {
        delete_backup_set(&legacy_backup_dir(paths), name)
    }
}

/// Inspect enabled VPK directories in ascending Source 2 pak order and return any
/// resource paths touched by more than one distinct mod.
///
/// # Errors
///
/// Returns an error if the addons directory cannot be listed.
pub fn scan_file_overlaps(paths: &GamePaths) -> Result<Vec<FileOverlap>, RepairError> {
    let installed = installed(&paths.addons)?;
    let name_of: BTreeMap<String, String> = installed
        .iter()
        .map(|m| (m.id.clone(), m.name.clone()))
        .collect();
    let mut owners: BTreeMap<String, (String, Vec<(ModId, u32)>)> = BTreeMap::new();

    for (pak, mod_id, vpk) in mounted(&installed) {
        let Ok(entries) = vpk_parser::VpkParser::parse_directory_from_file(&vpk.file) else {
            continue;
        };
        let mod_id_owned = mod_id.to_owned();
        for entry in entries {
            if shiv_core::vpk_inspect::is_non_conflicting_metadata(&entry.full_path) {
                continue;
            }
            let normalized = if entry.full_path.contains('\\') {
                std::borrow::Cow::Owned(entry.full_path.replace('\\', "/"))
            } else {
                std::borrow::Cow::Borrowed(entry.full_path.as_str())
            };
            let trimmed = normalized.trim_start_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_ascii_lowercase();
            let slot = owners
                .entry(key)
                .or_insert_with(|| (trimmed.to_owned(), Vec::new()));
            if !slot
                .1
                .iter()
                .any(|(existing_id, _)| existing_id == &mod_id_owned)
            {
                slot.1.push((mod_id_owned.clone(), pak));
            }
        }
    }

    let mut overlaps = Vec::new();
    for (_key, (display_path, list)) in owners {
        let Some((winner_id, winner_pak)) = list.first() else {
            continue;
        };
        if list.len() <= 1 {
            continue;
        }
        let winner_name = name_of
            .get(winner_id)
            .cloned()
            .unwrap_or_else(|| winner_id.clone());
        let shadowed = list[1..]
            .iter()
            .map(|(id, pak)| ShadowedMod {
                mod_id: id.clone(),
                name: name_of.get(id).cloned().unwrap_or_else(|| id.clone()),
                pak: *pak,
            })
            .collect();
        overlaps.push(FileOverlap {
            path: display_path,
            winner_mod_id: winner_id.clone(),
            winner_name,
            winner_pak: *winner_pak,
            shadowed,
        });
    }
    overlaps.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(overlaps)
}

fn collect_review_warnings(
    analysis: &LocalizationOverlayAnalysis,
    names: &BTreeMap<ModId, String>,
) -> Vec<ReviewWarningItem> {
    let mut out = Vec::new();
    let label = |id: &str| names.get(id).cloned();

    for w in &analysis.snapshot_warnings {
        out.push(ReviewWarningItem {
            category: "Localization Snapshot".to_owned(),
            mod_id: Some(w.mod_id.clone()),
            mod_name: label(&w.mod_id),
            file_path: w.file_path.clone(),
            detail: format!(
                "{} of {} tokens differ from historical baseline",
                w.changed_tokens, w.total_tokens
            ),
        });
    }
    for w in &analysis.parse_warnings {
        let detail = w
            .error
            .clone()
            .unwrap_or_else(|| format!("Skipped {} unreadable line(s)", w.skipped_lines.len()));
        out.push(ReviewWarningItem {
            category: "Localization Parse".to_owned(),
            mod_id: Some(w.mod_id.clone()),
            mod_name: label(&w.mod_id),
            file_path: w.file_path.clone(),
            detail,
        });
    }
    for w in &analysis.asset_warnings {
        if w.kind == AssetWarningKind::OverlappingModel
            && analysis.unloaded_models.contains(&w.file_path)
        {
            continue;
        }
        out.push(ReviewWarningItem {
            category: format!("{:?}", w.kind),
            mod_id: Some(w.mod_id.clone()),
            mod_name: label(&w.mod_id),
            file_path: w.file_path.clone(),
            detail: w.detail.clone(),
        });
    }
    for w in &analysis.data_warnings {
        out.push(ReviewWarningItem {
            category: format!("{:?}", w.kind),
            mod_id: Some(w.mod_id.clone()),
            mod_name: label(&w.mod_id),
            file_path: w.file_path.clone(),
            detail: format!(
                "{} ({:?}, row {}, target {} {})",
                w.field_path, w.reason, w.row_name, w.target_file, w.target_row
            ),
        });
    }
    out
}

/// Run a full read-only combined compatibility review across enabled mods
/// (conflicts, cross-mod file overlaps, hero ID reassignments, HUD & animation
/// checks, baseline statuses, and engine warnings).
///
/// # Errors
///
/// Returns an error when installed mods or game files cannot be inspected.
pub fn analyze_combined(
    paths: &GamePaths,
    selected_mods: &[ModId],
    on_progress: &(dyn Fn(RepairPlanProgress) + Sync),
) -> Result<CombinedReview, RepairError> {
    let _cache_scope = localization_overlay::enter_cache_scope();
    let installed = installed(&paths.addons)?;
    let mod_names: BTreeMap<ModId, String> = installed
        .iter()
        .map(|m| (m.id.clone(), m.name.clone()))
        .collect();
    let inputs: Vec<LocalizationModInput> = mounted(&installed)
        .into_iter()
        .map(|(_, mod_id, vpk)| LocalizationModInput {
            mod_id: mod_id.to_owned(),
            vpks: vec![vpk.file.clone()],
        })
        .collect();
    let version = game_build(paths).and_then(version);
    if inputs.is_empty() {
        return Ok(CombinedReview {
            game_build: version,
            mod_names,
            localization_conflicts: Vec::new(),
            compiled_data_conflicts: Vec::new(),
            hero_id_reassignments: Vec::new(),
            hud_checks: Vec::new(),
            animation_checks: Vec::new(),
            baselines: Vec::new(),
            warnings: Vec::new(),
            file_overlaps: Vec::new(),
            saved_resolutions: load_resolutions(paths),
        });
    }

    let _embedded = VdataHistoryIndex::embedded();
    let citadel_dir = citadel(paths);
    let selected: BTreeSet<ModId> = selected_mods.iter().cloned().collect();
    let (mut plan, _, _) = LocalizationOverlayPlan::build_learning_history(
        &citadel_dir,
        &inputs,
        load_history(&overlay_dir(paths)),
        version,
        &selected,
        on_progress,
    )?;
    plan.analysis.refresh_hud_console(&citadel_dir);
    let warnings = collect_review_warnings(&plan.analysis, &mod_names);
    let file_overlaps = scan_file_overlaps(paths)?;
    let saved_resolutions = load_resolutions(paths);

    Ok(CombinedReview {
        game_build: version,
        mod_names,
        localization_conflicts: plan.analysis.conflicts,
        compiled_data_conflicts: plan.analysis.compiled_data_conflicts,
        hero_id_reassignments: plan.analysis.hero_id_reassignments,
        hud_checks: plan.analysis.hud_checks,
        animation_checks: plan.analysis.animation_checks,
        baselines: plan.analysis.baselines,
        warnings,
        file_overlaps,
        saved_resolutions,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiagnosticsReport<'a> {
    game_build: Option<u64>,
    overlay_state: OverlayState,
    mods: &'a [ModHealth],
    #[serde(skip_serializing_if = "Option::is_none")]
    review: Option<&'a CombinedReview>,
}

/// Format current Repair verdicts (and optional combined review) as pretty JSON
/// for clipboard diagnostics export.
#[must_use]
pub fn format_diagnostics_json(
    game_build: Option<u64>,
    overlay_state: OverlayState,
    mods: &[ModHealth],
    review: Option<&CombinedReview>,
) -> String {
    let report = DiagnosticsReport {
        game_build,
        overlay_state,
        mods,
        review,
    };
    serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".to_owned())
}

/// How [`restore_last`] treats `gameinfo.gi`.
enum MountUndo {
    /// Restore the saved copy like every other file: the set does not list
    /// `gameinfo.gi`, holds no copy of it, or the file is gone now.
    RestoreWhole,
    /// Leave the current file alone: it already mounts the package exactly
    /// when the saved copy did (or the mount cannot be added back). The path
    /// is where the backup set recorded it.
    Leave(PathBuf),
    /// Write `text`: the current file with only the mount undone. `modified`
    /// is the saved copy's timestamp when `text` is byte-identical to it.
    Rewrite {
        stored: PathBuf,
        text: String,
        modified: Option<SystemTime>,
    },
}

fn undo_mount(paths: &GamePaths, backup: &Path) -> Result<MountUndo, RepairError> {
    let Some(saved) = saved_file(backup, &paths.gameinfo)? else {
        return Ok(MountUndo::RestoreWhole);
    };
    let Some(saved_bytes) = saved.bytes.as_deref() else {
        return Ok(MountUndo::RestoreWhole);
    };
    let current = match fs::read_to_string(&paths.gameinfo) {
        Ok(text) => text,
        // Gone: the saved copy is better than nothing.
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(MountUndo::RestoreWhole);
        }
        Err(error) => return Err(error.into()),
    };
    let saved_mounts = std::str::from_utf8(saved_bytes)
        .ok()
        .and_then(|text| gameinfo::mounts_overlay(text).ok())
        .unwrap_or(false);
    let text = if saved_mounts {
        // Mods no longer load (no addons mount): there is nothing to re-mount for.
        gameinfo::with_overlay(&current).unwrap_or_else(|error| {
            log::warn!("Not mounting the repair package again: {error}");
            None
        })
    } else {
        // Fails (and so does the undo) when a mount cannot be removed safely.
        gameinfo::without_overlay(&current)?
    };
    Ok(match text {
        None => MountUndo::Leave(saved.path),
        Some(text) => {
            let modified = saved.modified.filter(|_| text.as_bytes() == saved_bytes);
            MountUndo::Rewrite {
                stored: saved.path,
                text,
                modified,
            }
        }
    })
}

/// Suffix of Shiv's copy of `gameinfo.gi` taken before the repair screen
/// rewrites it (Undo, Remove). A name of its own, so a `.bak` from another
/// tool (or Performance's rolling one) is never overwritten.
const GAMEINFO_BACKUP_SUFFIX: &str = ".shiv-repair.bak";

/// Where [`rewrite_gameinfo`] keeps the file as it was.
#[must_use]
pub fn gameinfo_backup_path(paths: &GamePaths) -> PathBuf {
    let mut name = paths.gameinfo.clone().into_os_string();
    name.push(GAMEINFO_BACKUP_SUFFIX);
    PathBuf::from(name)
}

/// Replace `gameinfo.gi` with `text`, keeping its permissions; the file as it
/// was goes to [`gameinfo_backup_path`] first.
fn rewrite_gameinfo(paths: &GamePaths, text: &str) -> Result<(), RepairError> {
    let current = fs::read(&paths.gameinfo)?;
    let permissions = fs::metadata(&paths.gameinfo)?.permissions();
    write_atomic(
        &gameinfo_backup_path(paths),
        &current,
        Some(permissions.clone()),
    )?;
    write_atomic(&paths.gameinfo, text.as_bytes(), Some(permissions))
}

/// What [`remove_package`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveReport {
    /// Backup set of everything removed or changed; [`restore_last`] puts it back.
    pub backup: PathBuf,
    /// Files deleted from the package folder.
    pub removed: Vec<PathBuf>,
    /// `gameinfo.gi` lost its `Game citadel/shiv_repair` line.
    pub gameinfo_changed: bool,
}

/// Whether a repair package is on disk or mounted by `gameinfo.gi`.
#[must_use]
pub fn has_package(paths: &GamePaths) -> bool {
    overlay_dir(paths).join(OVERLAY_VPK_NAME).is_file() || mounts_overlay(paths)
}

/// Remove the repair package entirely, whatever the mods' state: drops the
/// `Game citadel/shiv_repair` line from `gameinfo.gi` (nothing else in it
/// changes) and deletes the package, its receipt and learned data, then the
/// folder if nothing else is in it. Refuses when the folder or one of those
/// files is a link or not what Shiv wrote, and when a mount cannot be removed
/// safely, before anything is written.
/// Everything removed is backed up first with [`create_backup_set`], so
/// [`restore_last`] can put it back; a failed write restores that set.
/// Refuses while the game runs.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] if Deadlock is running,
/// [`RepairError::InvalidInput`] if no package exists or a target path is a
/// symlink/non-regular file, or [`RepairError::Gameinfo`] / I/O errors.
pub fn remove_package(paths: &GamePaths) -> Result<RemoveReport, RepairError> {
    remove_package_with(paths, || game::running_at(&paths.root))
}

/// [`remove_package`] with an injectable running-game check.
///
/// # Errors
///
/// Returns [`RepairError::GameRunning`] when `game_running()` reports true, or
/// the same validation, backup, and removal errors as [`remove_package`].
pub fn remove_package_with(
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
) -> Result<RemoveReport, RepairError> {
    if game_running() {
        return Err(RepairError::GameRunning);
    }
    let dir = overlay_dir(paths);
    // Only the files Shiv writes there, never whatever else the folder holds,
    // and never through a link.
    let mut files: Vec<&str> = Vec::new();
    match fs::symlink_metadata(&dir) {
        Ok(meta) if meta.is_dir() => {
            for name in [OVERLAY_VPK_NAME, RECEIPT_NAME, HISTORY_NAME] {
                match fs::symlink_metadata(dir.join(name)) {
                    Ok(meta) if meta.is_file() => files.push(name),
                    Ok(_) => {
                        return Err(RepairError::InvalidInput(format!(
                            "{} is not a regular file; remove it by hand",
                            dir.join(name).display()
                        )));
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error.into()),
                }
            }
        }
        Ok(_) => {
            return Err(RepairError::InvalidInput(format!(
                "{} is not a folder (a link or a file); remove it by hand",
                dir.display()
            )));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let new_gameinfo = match fs::read_to_string(&paths.gameinfo) {
        Ok(text) => gameinfo::without_overlay(&text)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    if files.is_empty() && new_gameinfo.is_none() {
        return Err(RepairError::InvalidInput(
            "There is no repair package to remove".to_owned(),
        ));
    }
    let _guard = acquire_guard(&paths.addons)?;
    if game_running() {
        return Err(RepairError::GameRunning);
    }

    let gameinfo_name = file_name(&paths.gameinfo);
    let citadel = citadel(paths);
    let gameinfo_dir = paths.gameinfo.parent().unwrap_or(&citadel);
    let mut targets: Vec<(&Path, &str)> = files.iter().map(|f| (dir.as_path(), *f)).collect();
    if new_gameinfo.is_some() {
        targets.push((gameinfo_dir, &gameinfo_name));
    }
    let backup = create_backup_set(&backup_dir(paths), &targets, &[])?;

    let gameinfo_changed = new_gameinfo.is_some();
    let mut removed = Vec::new();
    let mut write = || -> Result<(), RepairError> {
        // Unmount first, so the game never mounts a half-removed folder.
        if let Some(text) = &new_gameinfo {
            rewrite_gameinfo(paths, text)?;
        }
        for file in &files {
            let path = dir.join(file);
            remove_if_exists(&path)?;
            removed.push(path);
        }
        if !files.is_empty()
            && let Err(error) = fs::remove_dir(&dir)
        {
            // Files Shiv did not put there keep the folder.
            log::warn!("Could not remove {}: {error}", dir.display());
        }
        Ok(())
    };
    if let Err(error) = write() {
        match restore_backup_set(&backup) {
            Ok(_) => {
                if let Err(cleanup) = fs::remove_dir_all(&backup) {
                    log::warn!("Could not remove the rolled-back backup: {cleanup}");
                }
            }
            Err(rollback) => log::error!(
                "Removing the repair package failed ({error}) and rolling back failed ({rollback}); the previous files are in {}",
                backup.display()
            ),
        }
        return Err(error);
    }
    if let Err(error) = prune_backups(&backup_dir(paths), KEEP_BACKUPS) {
        log::warn!("Could not prune repair backups: {error}");
    }
    Ok(RemoveReport {
        backup,
        removed,
        gameinfo_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::localization_overlay::tests::compiled_resource;
    use shiv_core::sidecar::{self, Sidecar};
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::time::SystemTime;
    use vpkmanager::pack_directory;
    use vpkmanager::source2::kv3::Value as Kv3Value;

    const HEROES: &str = "scripts/heroes.vdata_c";
    const GAMEINFO: &str = "\"GameInfo\"\n{\n\tgame \"Deadlock\"\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame                citadel/addons\n\t\t\tMod                 citadel\n\t\t\tWrite               citadel\n\t\t\tGame                citadel\n\t\t\tMod                 core\n\t\t\tWrite               core\n\t\t\tGame                core\n\t\t}\n\t}\n}\n";

    struct Fixture {
        _temp: tempfile::TempDir,
        paths: GamePaths,
    }

    impl Fixture {
        fn citadel(&self) -> PathBuf {
            self.paths.root.join("game").join("citadel")
        }
        fn overlay(&self) -> PathBuf {
            self.citadel().join("shiv_repair").join("pak01_dir.vpk")
        }
    }

    fn hero(id: i64) -> Kv3Value {
        Kv3Value::Object(vec![("m_HeroID".to_string(), Kv3Value::Int(id))])
    }

    fn pack(scratch: &Path, rows: Vec<(String, Kv3Value)>, output: &Path) {
        let file = scratch.join(HEROES);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, compiled_resource(rows)).unwrap();
        pack_directory(scratch, output).unwrap();
    }

    /// A tiny install: the game ships two heroes, an installed mod carries an
    /// outdated copy of the table that lacks the newer hero. The engine's
    /// `RestoredGameData` repair puts the missing row back.
    fn fixture() -> Fixture {
        let temp = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(temp.path().join("Deadlock"));
        let citadel = paths.root.join("game").join("citadel");
        fs::create_dir_all(&paths.addons).unwrap();
        fs::write(citadel.join("steam.inf"), "ClientVersion=100\n").unwrap();
        fs::write(&paths.gameinfo, GAMEINFO).unwrap();
        pack(
            &temp.path().join("game-src"),
            vec![("hero_a".into(), hero(1)), ("hero_new".into(), hero(2))],
            &citadel.join("pak01_dir.vpk"),
        );
        pack(
            &temp.path().join("mod-src"),
            vec![("hero_a".into(), hero(1))],
            &paths.addons.join("pak01_dir.vpk"),
        );
        sidecar::write(
            &paths.addons,
            &Sidecar {
                mod_id: "data".into(),
                name: "Data mod".into(),
                version: None,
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
        .unwrap();
        Fixture { _temp: temp, paths }
    }

    /// Every file (bytes and mtime) and every folder under `root`, except
    /// paths under `skip`.
    fn snapshot_except(
        root: &Path,
        skip: Option<&Path>,
    ) -> BTreeMap<PathBuf, Option<(Vec<u8>, SystemTime)>> {
        let mut out = BTreeMap::new();
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if skip.is_some_and(|skip| path.starts_with(skip))
                    || (path.file_name() == Some(std::ffi::OsStr::new("lock"))
                        && path.parent().and_then(Path::file_name)
                            == Some(std::ffi::OsStr::new(".shiv")))
                {
                    continue;
                }
                if path.is_dir() {
                    out.insert(path.clone(), None);
                    pending.push(path);
                } else {
                    let modified = fs::metadata(&path).unwrap().modified().unwrap();
                    out.insert(path.clone(), Some((fs::read(&path).unwrap(), modified)));
                }
            }
        }
        out
    }

    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<(Vec<u8>, SystemTime)>> {
        snapshot_except(root, None)
    }

    fn only(report: &[ModHealth]) -> &ModHealth {
        assert_eq!(report.len(), 1, "{report:?}");
        &report[0]
    }

    #[test]
    fn preview_does_not_modify_files() {
        let fx = fixture();
        let before = snapshot(&fx.paths.root);
        let report = analyze(&fx.paths, 100);
        assert_eq!(snapshot(&fx.paths.root), before);

        let health = only(&report);
        assert_eq!(health.mod_id, "data");
        assert_eq!(health.name, "Data mod");
        assert_eq!(health.status, RepairStatus::Fixable, "{health:?}");
        assert!(
            health.changes.iter().any(|c| c.contains(HEROES)),
            "{:?}",
            health.changes
        );
    }

    #[test]
    fn apply_creates_backup_and_changes_file() {
        let fx = fixture();
        let gameinfo = fs::read(&fx.paths.gameinfo).unwrap();
        let mod_vpk = fs::read(fx.paths.addons.join("pak01_dir.vpk")).unwrap();

        let report = apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert_eq!(report.status, FixModsStatus::Applied);
        assert_eq!(report.fixed, ["data"]);
        assert_eq!(report.overlay.as_deref(), Some(fx.overlay().as_path()));
        assert!(report.gameinfo_changed);
        assert!(fx.overlay().is_file());
        let package = source2_model::vpk_extract::VpkArchive::open(&fx.overlay()).unwrap();
        assert!(package.list_entries().iter().any(|e| e == HEROES));

        // gameinfo.gi changed by one mount line, and its original is backed up.
        let edited = fs::read_to_string(&fx.paths.gameinfo).unwrap();
        assert!(crate::gameinfo::mounts_overlay(&edited).unwrap());
        let backup = report.backup.clone().unwrap();
        let saved = backup.join("files").join("gameinfo.gi");
        assert_eq!(fs::read(saved).unwrap(), gameinfo);
        // The mod itself is never edited.
        assert_eq!(
            fs::read(fx.paths.addons.join("pak01_dir.vpk")).unwrap(),
            mod_vpk
        );
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixed);

        // Applying again replaces the package; the previous one is backed up.
        let first = fs::read(fx.overlay()).unwrap();
        let again = apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert!(!again.gameinfo_changed);
        assert_eq!(
            fs::read(again.backup.unwrap().join("files").join("pak01_dir.vpk")).unwrap(),
            first
        );
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixed);
    }

    #[test]
    fn apply_refuses_while_the_game_runs() {
        let fx = fixture();
        let before = snapshot(&fx.paths.root);
        assert!(matches!(
            apply_with(&fx.paths, &["data".into()], || true),
            Err(RepairError::GameRunning)
        ));
        assert_eq!(snapshot(&fx.paths.root), before);
    }

    #[test]
    fn applying_no_mods_removes_the_package_after_backing_it_up() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let package = fs::read(fx.overlay()).unwrap();
        let report = apply_with(&fx.paths, &[], || false).unwrap();
        assert!(report.fixed.is_empty());
        assert_eq!(report.overlay, None);
        assert!(!fx.overlay().exists());
        assert_eq!(
            fs::read(report.backup.unwrap().join("files").join("pak01_dir.vpk")).unwrap(),
            package
        );
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixable);
    }

    #[test]
    fn unknown_or_disabled_mods_are_skipped() {
        let fx = fixture();
        let report = apply_with(&fx.paths, &["missing".into()], || false).unwrap();
        assert!(report.fixed.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "missing");
        assert_eq!(report.backup, None);
        // Nothing was repaired, so nothing is created: no empty package folder.
        assert!(!fx.citadel().join("shiv_repair").exists());
        assert!(!backup_dir(&fx.paths).exists());
    }

    #[test]
    fn a_mod_with_nothing_to_repair_leaves_no_folder_behind() {
        let fx = fixture();
        // The game's own table: the mod matches the game, so nothing to fix.
        pack(
            &fx._temp.path().join("same-src"),
            vec![("hero_a".into(), hero(1)), ("hero_new".into(), hero(2))],
            &fx.paths.addons.join("pak01_dir.vpk"),
        );
        let before = snapshot(&fx.paths.root);
        let report = apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert!(report.fixed.is_empty(), "{report:?}");
        assert_eq!(
            report.skipped,
            [("data".to_owned(), "Nothing to repair".to_owned())]
        );
        assert_eq!(snapshot(&fx.paths.root), before);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_write_after_the_package_rolls_back_to_the_previous_state() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        // The game update reverted gameinfo.gi, so the next apply must mount
        // the package again; make that last write fail.
        fs::write(&fx.paths.gameinfo, GAMEINFO).unwrap();
        let citadel = fx.citadel();
        let mode = fs::metadata(&citadel).unwrap().permissions().mode();
        fs::set_permissions(&citadel, fs::Permissions::from_mode(0o555)).unwrap();
        if tempfile::NamedTempFile::new_in(&citadel).is_ok() {
            fs::set_permissions(&citadel, fs::Permissions::from_mode(mode)).unwrap();
            eprintln!("skipped: permissions are not enforced (running as root?)");
            return;
        }
        // A package on disk that the new one cannot match, so the rollback
        // must really put the old bytes back over the new package.
        fs::write(fx.overlay(), b"previous package").unwrap();
        let before = snapshot(&fx.paths.root);
        let previous = fs::read(fx.overlay()).unwrap();
        let result = apply_with(&fx.paths, &["data".into()], || false);
        let after = snapshot(&fx.paths.root);
        fs::set_permissions(&citadel, fs::Permissions::from_mode(mode)).unwrap();
        assert!(matches!(result, Err(RepairError::Io(_))), "{result:?}");
        assert_eq!(after, before);
        assert_eq!(fs::read(fx.overlay()).unwrap(), previous);
    }

    #[test]
    fn restore_last_undoes_an_apply_exactly() {
        let fx = fixture();
        let backups = backup_dir(&fx.paths);
        let before = snapshot(&fx.paths.root);
        assert!(!can_undo(&fx.paths));
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert_ne!(snapshot_except(&fx.paths.root, Some(&backups)), before);
        assert!(can_undo(&fx.paths));

        assert!(matches!(
            restore_last_with(&fx.paths, || true),
            Err(RepairError::GameRunning)
        ));
        let report = restore_last_with(&fx.paths, || false).unwrap();
        assert!(report.restored.contains(&fx.paths.gameinfo), "{report:?}");
        assert!(report.removed.contains(&fx.overlay()), "{report:?}");
        // Everything is as before, plus the rolling backup of the file as Undo
        // found it.
        let bak = gameinfo_backup_path(&fx.paths);
        assert!(crate::gameinfo::mounts_overlay(&fs::read_to_string(&bak).unwrap()).unwrap());
        fs::remove_file(bak).unwrap();
        assert_eq!(snapshot_except(&fx.paths.root, Some(&backups)), before);
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixable);

        // That repair is undone; there is nothing further back.
        assert!(!can_undo(&fx.paths));
        assert!(matches!(
            restore_last_with(&fx.paths, || false),
            Err(RepairError::BackupRestoreFailed(_))
        ));
    }

    /// A Performance-style edit after the repair, elsewhere in the file.
    fn edit_convars(text: &str) -> String {
        text.replace(
            "\tgame \"Deadlock\"\n",
            "\tgame \"Deadlock\"\n\tConVars\n\t{\n\t\tfps_max 240 // perf\n\t}\n",
        )
    }

    #[test]
    fn undo_keeps_settings_changed_after_the_repair() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let mounted = fs::read_to_string(&fx.paths.gameinfo).unwrap();
        let tuned = edit_convars(&mounted);
        assert_ne!(tuned, mounted);
        fs::write(&fx.paths.gameinfo, &tuned).unwrap();

        restore_last_with(&fx.paths, || false).unwrap();
        let after = fs::read_to_string(&fx.paths.gameinfo).unwrap();
        // Only the mount line went; the later setting survives.
        assert_eq!(after, edit_convars(GAMEINFO));
        assert!(!crate::gameinfo::mounts_overlay(&after).unwrap());
        assert!(!fx.overlay().exists());
        assert_eq!(
            fs::read_to_string(gameinfo_backup_path(&fx.paths)).unwrap(),
            tuned
        );
    }

    #[cfg(unix)]
    #[test]
    fn undo_after_a_game_update_removes_only_the_mount_line() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        // The update rewrote the file (CRLF, a new entry) and kept the mount.
        let updated = fs::read_to_string(&fx.paths.gameinfo)
            .unwrap()
            .replace(
                "\t\t\tGame                core\n",
                "\t\t\tGame                core\n\t\t\tGame                citadel_new\n",
            )
            .replace('\n', "\r\n");
        fs::write(&fx.paths.gameinfo, &updated).unwrap();
        fs::set_permissions(&fx.paths.gameinfo, fs::Permissions::from_mode(0o640)).unwrap();

        restore_last_with(&fx.paths, || false).unwrap();
        let after = fs::read_to_string(&fx.paths.gameinfo).unwrap();
        assert_eq!(
            after,
            updated.replace("\t\t\tGame                citadel/shiv_repair\r\n", "")
        );
        assert!(after.contains("citadel_new"));
        let mode = fs::metadata(&fx.paths.gameinfo)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o640);
    }

    #[test]
    fn undo_leaves_a_file_without_the_mount_untouched() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        // A game update replaced gameinfo.gi and dropped the mount.
        let replaced = edit_convars(GAMEINFO);
        fs::write(&fx.paths.gameinfo, &replaced).unwrap();
        let modified = fs::metadata(&fx.paths.gameinfo)
            .unwrap()
            .modified()
            .unwrap();

        let report = restore_last_with(&fx.paths, || false).unwrap();
        assert!(!report.restored.contains(&fx.paths.gameinfo), "{report:?}");
        assert_eq!(fs::read_to_string(&fx.paths.gameinfo).unwrap(), replaced);
        assert_eq!(
            fs::metadata(&fx.paths.gameinfo)
                .unwrap()
                .modified()
                .unwrap(),
            modified
        );
        assert!(!gameinfo_backup_path(&fx.paths).exists());
        assert!(!fx.overlay().exists());
    }

    #[test]
    fn remove_package_unmounts_deletes_and_can_be_undone() {
        let fx = fixture();
        let dir = fx.citadel().join("shiv_repair");
        assert!(!has_package(&fx.paths));
        assert!(matches!(
            remove_package_with(&fx.paths, || false),
            Err(RepairError::InvalidInput(_))
        ));
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert!(has_package(&fx.paths));
        // A Performance edit after the repair stays through remove and undo.
        let tuned = edit_convars(&fs::read_to_string(&fx.paths.gameinfo).unwrap());
        fs::write(&fx.paths.gameinfo, &tuned).unwrap();
        let package = fs::read(fx.overlay()).unwrap();

        let before = snapshot(&fx.paths.root);
        assert!(matches!(
            remove_package_with(&fx.paths, || true),
            Err(RepairError::GameRunning)
        ));
        assert_eq!(snapshot(&fx.paths.root), before);

        let report = remove_package_with(&fx.paths, || false).unwrap();
        assert!(report.gameinfo_changed);
        assert!(report.removed.contains(&fx.overlay()), "{report:?}");
        assert!(!dir.exists());
        assert!(!has_package(&fx.paths));
        assert_eq!(overlay_state(&fx.paths), OverlayState::Absent);
        assert_eq!(
            fs::read_to_string(&fx.paths.gameinfo).unwrap(),
            edit_convars(GAMEINFO)
        );
        assert_eq!(
            fs::read(report.backup.join("files").join("pak01_dir.vpk")).unwrap(),
            package
        );
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixable);

        // Undo puts the package back and mounts it again, keeping the edit.
        restore_last_with(&fx.paths, || false).unwrap();
        assert_eq!(fs::read(fx.overlay()).unwrap(), package);
        assert_eq!(fs::read_to_string(&fx.paths.gameinfo).unwrap(), tuned);
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixed);
    }

    #[test]
    fn remove_package_also_drops_a_mount_without_a_package() {
        let fx = fixture();
        let mounted = crate::gameinfo::with_overlay(GAMEINFO).unwrap().unwrap();
        fs::write(&fx.paths.gameinfo, mounted).unwrap();
        assert!(has_package(&fx.paths));
        let report = remove_package_with(&fx.paths, || false).unwrap();
        assert!(report.gameinfo_changed && report.removed.is_empty());
        assert_eq!(fs::read_to_string(&fx.paths.gameinfo).unwrap(), GAMEINFO);
    }

    #[test]
    fn remove_and_undo_never_touch_another_tools_bak() {
        let fx = fixture();
        let foreign = fx.citadel().join("gameinfo.gi.bak");
        fs::write(&foreign, b"another tool's backup").unwrap();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        remove_package_with(&fx.paths, || false).unwrap();
        restore_last_with(&fx.paths, || false).unwrap();
        restore_last_with(&fx.paths, || false).unwrap();
        assert_eq!(fs::read(&foreign).unwrap(), b"another tool's backup");
        assert!(gameinfo_backup_path(&fx.paths).is_file());
    }

    #[test]
    fn remove_package_deletes_only_shivs_files() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let dir = fx.citadel().join("shiv_repair");
        fs::write(dir.join("notes.txt"), b"mine").unwrap();
        let report = remove_package_with(&fx.paths, || false).unwrap();
        assert!(!fx.overlay().exists());
        assert!(!dir.join(RECEIPT_NAME).exists());
        assert_eq!(fs::read(dir.join("notes.txt")).unwrap(), b"mine");
        assert!(
            report
                .removed
                .iter()
                .all(|p| p.file_name().unwrap() != "notes.txt")
        );
    }

    #[cfg(unix)]
    #[test]
    fn remove_package_refuses_a_linked_folder() {
        let fx = fixture();
        let elsewhere = fx._temp.path().join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::write(elsewhere.join(OVERLAY_VPK_NAME), b"not ours").unwrap();
        std::os::unix::fs::symlink(&elsewhere, fx.citadel().join("shiv_repair")).unwrap();
        let before = snapshot(&fx.paths.root);
        assert!(matches!(
            remove_package_with(&fx.paths, || false),
            Err(RepairError::InvalidInput(_))
        ));
        assert_eq!(snapshot(&fx.paths.root), before);
        assert_eq!(
            fs::read(elsewhere.join(OVERLAY_VPK_NAME)).unwrap(),
            b"not ours"
        );
    }

    #[test]
    fn remove_package_refuses_a_mount_it_cannot_remove_safely() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        // Hand-edited: the mount gained a condition and shares its line.
        let text = fs::read_to_string(&fx.paths.gameinfo).unwrap().replace(
            "Game                citadel/shiv_repair\n\t\t\tGame                citadel/addons",
            "Game citadel/shiv_repair [$WIN32] Game citadel/addons",
        );
        assert!(crate::gameinfo::mounts_overlay(&text).unwrap());
        fs::write(&fx.paths.gameinfo, &text).unwrap();
        let before = snapshot(&fx.paths.root);
        assert!(matches!(
            remove_package_with(&fx.paths, || false),
            Err(RepairError::Gameinfo(_))
        ));
        assert!(matches!(
            restore_last_with(&fx.paths, || false),
            Err(RepairError::Gameinfo(_))
        ));
        // Nothing was deleted while the game would still mount the package.
        assert_eq!(snapshot(&fx.paths.root), before);
    }

    #[test]
    fn undo_puts_a_deleted_gameinfo_back() {
        let fx = fixture();
        let original = fs::read(&fx.paths.gameinfo).unwrap();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        fs::remove_file(&fx.paths.gameinfo).unwrap();
        let report = restore_last_with(&fx.paths, || false).unwrap();
        assert!(report.restored.contains(&fx.paths.gameinfo), "{report:?}");
        assert_eq!(fs::read(&fx.paths.gameinfo).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn undo_matches_gameinfo_through_another_spelling_of_its_folder() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let tuned = edit_convars(&fs::read_to_string(&fx.paths.gameinfo).unwrap());
        fs::write(&fx.paths.gameinfo, &tuned).unwrap();
        // The same file reached through a link to its folder.
        let alias = fx._temp.path().join("citadel-link");
        std::os::unix::fs::symlink(fx.citadel(), &alias).unwrap();
        let mut paths = fx.paths.clone();
        paths.gameinfo = alias.join("gameinfo.gi");
        restore_last_with(&paths, || false).unwrap();
        assert_eq!(
            fs::read_to_string(&fx.paths.gameinfo).unwrap(),
            edit_convars(GAMEINFO)
        );
    }

    #[test]
    fn restore_last_steps_back_one_apply_at_a_time() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let backups = backup_dir(&fx.paths);
        let after_first = snapshot_except(&fx.paths.root, Some(&backups));
        apply_with(&fx.paths, &[], || false).unwrap();
        assert!(!fx.overlay().exists());
        assert!(!has_package(&fx.paths));
        restore_last_with(&fx.paths, || false).unwrap();
        let bak = gameinfo_backup_path(&fx.paths);
        assert!(!crate::gameinfo::mounts_overlay(&fs::read_to_string(&bak).unwrap()).unwrap());
        fs::remove_file(bak).unwrap();
        assert_eq!(snapshot_except(&fx.paths.root, Some(&backups)), after_first);
        assert_eq!(only(&analyze(&fx.paths, 100)).status, RepairStatus::Fixed);
    }

    #[test]
    fn empty_apply_unmounts_gameinfo_so_has_package_is_false() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert!(has_package(&fx.paths));
        apply_with(&fx.paths, &[], || false).unwrap();
        assert!(!fx.overlay().exists());
        assert!(!has_package(&fx.paths));
        assert!(
            !crate::gameinfo::mounts_overlay(&fs::read_to_string(&fx.paths.gameinfo).unwrap())
                .unwrap()
        );
    }

    #[test]
    fn overlay_state_is_stale_when_gameinfo_does_not_mount_overlay() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        assert_eq!(overlay_state(&fx.paths), OverlayState::Current);
        let unmounted =
            crate::gameinfo::without_overlay(&fs::read_to_string(&fx.paths.gameinfo).unwrap())
                .unwrap()
                .unwrap();
        fs::write(&fx.paths.gameinfo, unmounted).unwrap();
        assert_eq!(overlay_state(&fx.paths), OverlayState::Stale);
    }

    #[test]
    fn restore_last_falls_back_to_legacy_addons_backups() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let primary = backup_dir(&fx.paths);
        let legacy = legacy_backup_dir(&fx.paths);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::rename(&primary, &legacy).unwrap();

        assert!(can_undo(&fx.paths));
        restore_last_with(&fx.paths, || false).unwrap();
        assert!(!fx.overlay().exists());
        assert!(!can_undo(&fx.paths));
    }

    #[test]
    fn apply_refuses_when_install_lock_is_held_by_another_process() {
        let fx = fixture();
        let lock_dir = fx.paths.addons.join(".shiv");
        fs::create_dir_all(&lock_dir).unwrap();
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_dir.join("lock"))
            .unwrap();
        lock_file.try_lock().unwrap();
        assert!(matches!(
            apply_with(&fx.paths, &["data".into()], || false),
            Err(RepairError::InvalidInput(_))
        ));
    }

    #[test]
    fn receipt_metadata_fast_path_skips_sha256_until_size_or_mtime_changes() {
        let fx = fixture();
        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let overlay = fx.overlay();
        let meta = fs::metadata(&overlay).unwrap();
        let mtime = meta.modified().unwrap();
        let len = meta.len() as usize;

        // Same length + restored mtime: fast path considers it current without re-hashing.
        fs::write(&overlay, vec![b'x'; len]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&overlay)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
        assert_eq!(overlay_state(&fx.paths), OverlayState::Current);

        // Changed length invalidates fast path and triggers digest verification -> Stale.
        fs::write(&overlay, vec![b'x'; len + 1]).unwrap();
        assert_eq!(overlay_state(&fx.paths), OverlayState::Stale);
    }

    #[test]
    fn scan_returns_consistent_single_pass_report_and_signature() {
        let fx = fixture();
        let sig_before = state_signature(&fx.paths).unwrap();
        let report_before = scan(&fx.paths, 100).unwrap();
        assert_eq!(report_before.overlay_state, OverlayState::Absent);
        assert_eq!(only(&report_before.mods).status, RepairStatus::Fixable);

        apply_with(&fx.paths, &["data".into()], || false).unwrap();
        let sig_after = state_signature(&fx.paths).unwrap();
        assert_ne!(sig_before, sig_after);
        let report_after = scan(&fx.paths, 100).unwrap();
        assert_eq!(report_after.overlay_state, OverlayState::Current);
        assert!(report_after.can_undo);
        assert!(report_after.has_package);
        assert_eq!(only(&report_after.mods).status, RepairStatus::Fixed);
    }

    #[test]
    fn parallel_analysis_matches_sequential_order_and_results() {
        let fx = fixture();
        let game = Arc::new(GameIndex::open(&citadel(&fx.paths)).unwrap());
        let mods = installed(&fx.paths.addons).unwrap();
        assert_eq!(mods.len(), 1);

        let build_batch = || {
            let mut observed = VdataHistoryIndex::default();
            let mut recorded = BTreeSet::new();
            let first = observe_mod(&game, &mods[0], &mut observed, Some(100), &mut recorded);
            let second = Ok(ObservedMod::Uncovered);
            let third = Err(RepairError::InvalidInput("synthetic error".into()));
            let fourth = observe_mod(&game, &mods[0], &mut observed, Some(100), &mut recorded);
            (vec![first, second, third, fourth], observed)
        };

        type Summary = Result<(ModFindings, Vec<String>, Vec<String>), String>;
        let summarize = |outcomes: Vec<ModCheckOutcome>| -> Vec<Summary> {
            outcomes
                .into_iter()
                .map(|r| r.map_err(|e| e.to_string()))
                .collect()
        };

        let (batch_seq, obs_seq) = build_batch();
        let seq = summarize(analyse_on(1, batch_seq, &obs_seq, &|_| {}));

        let (batch_par, obs_par) = build_batch();
        let par = summarize(analyse_on(2, batch_par, &obs_par, &|_| {}));

        let (batch_zero, obs_zero) = build_batch();
        let zero = summarize(analyse_on(0, batch_zero, &obs_zero, &|_| {}));

        assert_eq!(par, seq);
        assert_eq!(zero, seq);
        assert!(matches!(&par[0], Ok((_, ch, _)) if !ch.is_empty()));
        assert!(
            matches!(&par[1], Ok((f, ch, w)) if *f == ModFindings::uncovered() && ch.is_empty() && w.is_empty())
        );
        assert!(matches!(&par[2], Err(msg) if msg.contains("synthetic error")));
        assert!(matches!(&par[3], Ok((_, ch, _)) if !ch.is_empty()));
    }

    #[test]
    fn opt_out_prefs_resolutions_overlaps_backups_and_progress_work() {
        let fx = fixture();
        let sig_before = state_signature(&fx.paths).unwrap();
        set_mod_opted_out(&fx.paths, "data", true).unwrap();
        let sig_opted_out = state_signature(&fx.paths).unwrap();
        assert_ne!(sig_before, sig_opted_out);

        let mut scan_events = Vec::new();
        let scan_mu = std::sync::Mutex::new(&mut scan_events);
        let rep = scan_with_progress(&fx.paths, 100, &|p| {
            scan_mu.lock().unwrap().push((p.checked, p.total));
        })
        .unwrap();
        assert_eq!(only(&rep.mods).status, RepairStatus::OriginalFiles);
        assert!(scan_events.last().is_some_and(|&(c, t)| c == 1 && t == 1));

        set_mod_opted_out(&fx.paths, "data", false).unwrap();
        // Stale resolution saved on disk must be filtered gracefully instead of aborting apply.
        save_resolutions(
            &fx.paths,
            &[LocalizationResolution {
                conflict_key: "nonexistent::token".into(),
                winner_mod_id: Some("data".into()),
                winner_value: Some("x".into()),
                winner_source_vpk: Some("pak01_dir.vpk".into()),
                use_vanilla: false,
            }],
        )
        .unwrap();
        assert_eq!(load_resolutions(&fx.paths).len(), 1);

        let stages = std::sync::Mutex::new(Vec::new());
        apply_with_progress(&fx.paths, &["data".into()], None, || false, &|p| {
            stages.lock().unwrap().push(p.stage);
        })
        .unwrap();
        let stages = stages.into_inner().unwrap();
        assert!(stages.contains(&RepairPlanStage::CheckingMods));
        assert!(stages.contains(&RepairPlanStage::WritingPackage));

        let backups = list_backups(&fx.paths).unwrap();
        assert_eq!(backups.len(), 1);
        let bname = backups[0].name.clone();
        assert!(restore_backup_by_name_with(&fx.paths, "../bad", || false).is_err());
        restore_backup_by_name_with(&fx.paths, &bname, || false).unwrap();
        assert!(!fx.overlay().exists());

        // Add a second mod touching the same path to test file overlaps & diagnostics.
        pack(
            &fx._temp.path().join("mod2-src"),
            vec![("hero_a".into(), hero(1))],
            &fx.paths.addons.join("pak02_dir.vpk"),
        );
        let overlaps = scan_file_overlaps(&fx.paths).unwrap();
        assert_eq!(overlaps.len(), 1);
        assert_eq!(overlaps[0].winner_pak, 1);
        assert_eq!(overlaps[0].shadowed.len(), 1);
        assert_eq!(overlaps[0].shadowed[0].pak, 2);

        let review = analyze_combined(&fx.paths, &["data".into()], &|_| {}).unwrap();
        assert_eq!(review.file_overlaps.len(), 1);
        let diag =
            format_diagnostics_json(Some(100), OverlayState::Absent, &rep.mods, Some(&review));
        let parsed: serde_json::Value = serde_json::from_str(&diag).unwrap();
        assert_eq!(parsed["gameBuild"], 100);
        assert_eq!(parsed["review"]["fileOverlaps"][0]["winnerPak"], 1);
    }

    #[test]
    fn diagnostics_json_includes_per_mod_warnings_without_review_and_omits_when_empty() {
        let with_warnings = ModHealth {
            mod_id: "m1".into(),
            name: "Warned".into(),
            files: vec!["pak01_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::Works,
            summary: "Works".into(),
            changes: Vec::new(),
            remaining: Vec::new(),
            warnings: vec![
                "models/hero.vmdl_c: MissingResource (models/hero.vnmgraph) [informational]".into(),
            ],
            error: None,
            detail: None,
        };
        let without_warnings = ModHealth {
            mod_id: "m2".into(),
            name: "Clean".into(),
            files: vec!["pak02_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::Works,
            summary: "Works".into(),
            changes: Vec::new(),
            remaining: Vec::new(),
            warnings: Vec::new(),
            error: None,
            detail: None,
        };
        let diag = format_diagnostics_json(
            Some(6899),
            OverlayState::Current,
            &[with_warnings, without_warnings],
            None,
        );
        let parsed: serde_json::Value = serde_json::from_str(&diag).unwrap();
        assert!(parsed.get("review").is_none());
        assert_eq!(
            parsed["mods"][0]["warnings"][0],
            "models/hero.vmdl_c: MissingResource (models/hero.vnmgraph) [informational]"
        );
        assert!(parsed["mods"][1].get("warnings").is_none());
    }

    fn pack_raw_files(scratch: &Path, files: &[&str], output: &Path) {
        for rel in files {
            let p = scratch.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, rel.as_bytes()).unwrap();
        }
        pack_directory(scratch, output).unwrap();
    }

    #[test]
    fn scan_file_overlaps_ignores_vpk_metadata_and_os_junk() {
        let temp = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(temp.path().join("Deadlock"));
        fs::create_dir_all(&paths.addons).unwrap();

        pack_raw_files(
            &temp.path().join("pak01-src"),
            &["addoninfo.txt", "modinfo.json", "materials/Thumbs.db"],
            &paths.addons.join("pak01_dir.vpk"),
        );
        pack_raw_files(
            &temp.path().join("pak02-src"),
            &["addoninfo.txt", "modinfo.json", "materials/Thumbs.db"],
            &paths.addons.join("pak02_dir.vpk"),
        );

        let overlaps = scan_file_overlaps(&paths).unwrap();
        assert!(
            overlaps.is_empty(),
            "metadata-only files must not report overlaps: {overlaps:?}"
        );

        pack_raw_files(
            &temp.path().join("pak01-real-src"),
            &[
                "addoninfo.txt",
                "modinfo.json",
                "materials/Thumbs.db",
                "panorama/layout/citadel_hud_top_bar_player.vxml_c",
            ],
            &paths.addons.join("pak01_dir.vpk"),
        );
        pack_raw_files(
            &temp.path().join("pak17-real-src"),
            &["panorama/layout/citadel_hud_top_bar_player.vxml_c"],
            &paths.addons.join("pak17_dir.vpk"),
        );

        let overlaps = scan_file_overlaps(&paths).unwrap();
        assert_eq!(overlaps.len(), 1);
        assert_eq!(
            overlaps[0].path,
            "panorama/layout/citadel_hud_top_bar_player.vxml_c"
        );
        assert_eq!(overlaps[0].winner_pak, 1);
        assert_eq!(overlaps[0].shadowed.len(), 1);
        assert_eq!(overlaps[0].shadowed[0].pak, 17);
    }
}
