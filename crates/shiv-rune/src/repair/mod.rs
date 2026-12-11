//! Mod Repair state, filters, multi-select, showcase fixtures, and host hooks.

mod compat_cards;
mod conflicts;
mod health_view;
pub(crate) mod view;
pub(crate) mod worker;

use std::collections::{BTreeMap, BTreeSet};

use rune::{AppHandle, TextEdit};
use shiv_core::health::{Finding, FindingKind, QuarantinedFile};
use shiv_repair::mod_health::{ModHealth as DetailModHealth, ModHealthSource, ModHealthStatus};
use shiv_repair::{
    BackupSummary, CombinedReview, FileOverlap, LocalizationResolution, ModHealth,
    ModHealthSymptom, ModId, OverlayState, RepairStatus, ShadowedMod, StateSignature,
};

use crate::ui_kit::Tone;

pub(crate) use view::{dialog_view, view};
pub(crate) use worker::scan_if_needed;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RepairTab {
    Compatibility,
    Conflicts,
    HealthAndBackups,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusFilter {
    All,
    Attention,
    Fixable,
    Repaired,
    NeedsUpdate,
    Works,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ConflictFilter {
    #[default]
    All,
    Localization,
    Data,
    Overlaps,
    Diagnostics,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    Remove,
    Undo,
    RepairCrashRisk(ModId),
    RestoreBackup(String),
    DeleteBackup(String),
    QuarantineBroken,
}

#[derive(Clone, Debug)]
pub(crate) struct ProgressState {
    pub(crate) label: String,
    pub(crate) fraction: Option<f32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum RepairPhase {
    #[default]
    Idle,
    Scanning,
    Busy,
    AnalyzingReview,
}

impl RepairPhase {
    pub(crate) const fn is_active(self) -> bool {
        !matches!(self, Self::Idle)
    }

    pub(crate) const fn is_scanning_or_busy(self) -> bool {
        matches!(self, Self::Scanning | Self::Busy)
    }

    pub(crate) const fn is_scanning(self) -> bool {
        matches!(self, Self::Scanning)
    }

    pub(crate) const fn is_analyzing_review(self) -> bool {
        matches!(self, Self::AnalyzingReview)
    }
}

/// Complete state for the Mod Repair screen (compatibility, conflicts/overlaps, folder health & backups).
pub(crate) struct RepairState {
    pub(crate) phase: RepairPhase,
    pub(crate) tab: RepairTab,
    pub(crate) filter: StatusFilter,
    pub(crate) search: TextEdit,
    pub(crate) conflict_filter: ConflictFilter,
    pub(crate) conflict_search: TextEdit,
    pub(crate) mods: Vec<ModHealth>,
    pub(crate) selected_mods: BTreeSet<String>,
    pub(crate) expanded_mods: BTreeSet<String>,
    pub(crate) expanded_backups: BTreeSet<String>,
    pub(crate) game_build: Option<u64>,
    pub(crate) overlay_state: OverlayState,
    pub(crate) can_undo: bool,
    pub(crate) has_package: bool,
    pub(crate) review: Option<CombinedReview>,
    pub(crate) draft_resolutions: BTreeMap<String, LocalizationResolution>,
    pub(crate) folder_findings: Vec<Finding>,
    pub(crate) quarantined: Vec<QuarantinedFile>,
    pub(crate) backups: Vec<BackupSummary>,
    pub(crate) progress: Option<ProgressState>,
    pub(crate) notes: Vec<String>,
    pub(crate) confirm: Option<ConfirmAction>,
    pub(crate) result_banner: Option<(Tone, String, Vec<String>)>,
    pub(crate) last_sig: Option<StateSignature>,
}

impl RepairState {
    pub(crate) fn new() -> Self {
        Self {
            phase: RepairPhase::Idle,
            tab: RepairTab::Compatibility,
            filter: StatusFilter::All,
            search: TextEdit::new(""),
            conflict_filter: ConflictFilter::All,
            conflict_search: TextEdit::new(""),
            mods: Vec::new(),
            selected_mods: BTreeSet::new(),
            expanded_mods: BTreeSet::new(),
            expanded_backups: BTreeSet::new(),
            game_build: None,
            overlay_state: OverlayState::Absent,
            can_undo: false,
            has_package: false,
            review: None,
            draft_resolutions: BTreeMap::new(),
            folder_findings: Vec::new(),
            quarantined: Vec::new(),
            backups: Vec::new(),
            progress: None,
            notes: Vec::new(),
            confirm: None,
            result_banner: None,
            last_sig: None,
        }
    }

    pub(crate) fn fixable_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.enabled && m.is_repairable())
            .count()
    }

    pub(crate) fn safe_fixable_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.enabled && m.is_repairable() && !m.has_crash_risk())
            .count()
    }

    pub(crate) fn repaired_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.enabled && m.status == RepairStatus::Fixed)
            .count()
    }

    pub(crate) fn attention_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| {
                m.enabled
                    && matches!(
                        m.status,
                        RepairStatus::Fixable
                            | RepairStatus::PartlyFixable
                            | RepairStatus::NeedsUpdate
                            | RepairStatus::NotChecked
                    )
            })
            .count()
    }

    pub(crate) fn works_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.status == RepairStatus::Works)
            .count()
    }

    pub(crate) fn needs_update_count(&self) -> usize {
        self.mods
            .iter()
            .filter(|m| m.status == RepairStatus::NeedsUpdate)
            .count()
    }

    pub(crate) fn broken_enabled_ids(&self) -> Vec<ModId> {
        self.mods
            .iter()
            .filter(|m| m.enabled && (m.status == RepairStatus::NeedsUpdate || m.has_crash_risk()))
            .map(|m| m.mod_id.clone())
            .collect()
    }

    pub(crate) fn folder_issue_count(&self) -> usize {
        self.folder_findings.len()
    }

    pub(crate) fn review_badge_count(&self) -> usize {
        self.review.as_ref().map_or(0, |r| {
            r.localization_conflicts.len() + r.compiled_data_conflicts.len() + r.file_overlaps.len()
        })
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.confirm.is_some()
    }

    pub(crate) fn invalidate_signature(&mut self) {
        self.last_sig = None;
    }

    pub(crate) fn clear_review(&mut self) {
        self.review = None;
        self.draft_resolutions.clear();
    }

    pub(crate) fn prune_selection(&mut self) {
        let valid: BTreeSet<&str> = self.mods.iter().map(|m| m.mod_id.as_str()).collect();
        self.selected_mods.retain(|id| valid.contains(id.as_str()));
    }

    pub(crate) fn toggle_select_mod(&mut self, id: &str) {
        if !self.selected_mods.remove(id) {
            self.selected_mods.insert(id.to_owned());
        }
    }

    pub(crate) fn select_all_visible(&mut self) {
        let ids: Vec<String> = self
            .filtered_sorted_mods()
            .into_iter()
            .map(|m| m.mod_id.clone())
            .collect();
        self.selected_mods.extend(ids);
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected_mods.clear();
    }

    pub(crate) fn selected_repairable_ids(&self) -> Vec<ModId> {
        self.mods
            .iter()
            .filter(|m| {
                m.enabled
                    && self.selected_mods.contains(&m.mod_id)
                    && (m.is_repairable() || m.status == RepairStatus::OriginalFiles)
            })
            .map(|m| m.mod_id.clone())
            .collect()
    }

    pub(crate) fn selected_disableable_ids(&self) -> Vec<ModId> {
        self.mods
            .iter()
            .filter(|m| m.enabled && self.selected_mods.contains(&m.mod_id))
            .map(|m| m.mod_id.clone())
            .collect()
    }

    pub(crate) fn selected_opt_out_ids(&self) -> Vec<ModId> {
        self.mods
            .iter()
            .filter(|m| {
                m.enabled
                    && self.selected_mods.contains(&m.mod_id)
                    && (m.is_repairable() || m.status == RepairStatus::Fixed)
            })
            .map(|m| m.mod_id.clone())
            .collect()
    }

    pub(crate) fn toggle_expanded_mod(&mut self, id: &str) {
        if !self.expanded_mods.remove(id) {
            self.expanded_mods.insert(id.to_owned());
        }
    }

    pub(crate) fn toggle_expanded_backup(&mut self, name: &str) {
        if !self.expanded_backups.remove(name) {
            self.expanded_backups.insert(name.to_owned());
        }
    }

    pub(crate) fn health_map(&self) -> BTreeMap<String, (RepairStatus, bool)> {
        self.mods
            .iter()
            .filter(|m| m.status != RepairStatus::Works)
            .map(|m| (m.mod_id.clone(), (m.status, m.has_crash_risk())))
            .collect()
    }

    pub(crate) fn filtered_sorted_mods(&self) -> Vec<&ModHealth> {
        let query = self.search.text.trim().to_ascii_lowercase();
        let mut out: Vec<&ModHealth> = self
            .mods
            .iter()
            .filter(|m| matches_filter(m, self.filter))
            .filter(|m| {
                query.is_empty()
                    || m.name.to_ascii_lowercase().contains(&query)
                    || m.mod_id.to_ascii_lowercase().contains(&query)
                    || m.files
                        .iter()
                        .any(|f| f.to_ascii_lowercase().contains(&query))
            })
            .collect();
        out.sort_by(|a, b| {
            severity_rank(a)
                .cmp(&severity_rank(b))
                .then_with(|| b.enabled.cmp(&a.enabled))
                .then_with(|| {
                    a.name
                        .to_ascii_lowercase()
                        .cmp(&b.name.to_ascii_lowercase())
                })
        });
        out
    }

    pub(crate) fn safe_apply_targets(&self, extra: Option<&str>) -> Vec<ModId> {
        let mut out: Vec<ModId> = self
            .mods
            .iter()
            .filter(|m| {
                m.enabled
                    && ((m.is_repairable() && !m.has_crash_risk())
                        || m.status == RepairStatus::Fixed
                        || extra == Some(m.mod_id.as_str()))
            })
            .map(|m| m.mod_id.clone())
            .collect();
        if let Some(id) = extra
            && !out.iter().any(|x| x == id)
        {
            out.push(id.to_owned());
        }
        out
    }

    pub(crate) fn apply_targets_for_selected(&self, selected: &[ModId]) -> Vec<ModId> {
        let mut out: Vec<ModId> = self
            .mods
            .iter()
            .filter(|m| {
                m.enabled
                    && (m.status == RepairStatus::Fixed
                        || selected.iter().any(|id| id == &m.mod_id))
            })
            .map(|m| m.mod_id.clone())
            .collect();
        for id in selected {
            if !out.iter().any(|x| x == id) {
                out.push(id.clone());
            }
        }
        out
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.phase = RepairPhase::Idle;
        self.tab = RepairTab::Compatibility;
        self.filter = StatusFilter::All;
        self.conflict_filter = ConflictFilter::All;
        self.selected_mods.clear();
        self.expanded_backups.clear();
        self.game_build = Some(6120);
        self.overlay_state = OverlayState::Stale;
        self.can_undo = true;
        self.has_package = true;
        self.notes = vec![
            "2 text or data entries are changed by more than one mod; the mod loaded first wins"
                .into(),
        ];
        self.mods = showcase_mods();
        self.folder_findings = vec![Finding {
            kind: FindingKind::PartialDownload,
            file: Some("citadel/addons/pak19_dir.vpk.part".into()),
            detail: "Leftover from an interrupted download or write".into(),
        }];
        self.backups = vec![BackupSummary {
            name: "addons-backup-repair-20261203T175500Z".into(),
            path: "citadel/shiv_repair_backups/addons-backup-repair-20261203T175500Z".into(),
            created_label: "2026-12-03 17:55:00 UTC".into(),
            file_count: 3,
            total_bytes: 18 * 1024 * 1024,
            files: vec!["pak01_dir.vpk".into(), "gameinfo.gi".into()],
        }];
        self.review = Some(CombinedReview {
            game_build: Some(6120),
            mod_names: BTreeMap::from([
                ("haze-crimson".into(), "Haze Crimson Coat".into()),
                ("complock-hud".into(), "HUD++".into()),
            ]),
            localization_conflicts: Vec::new(),
            compiled_data_conflicts: Vec::new(),
            hero_id_reassignments: Vec::new(),
            hud_checks: Vec::new(),
            animation_checks: Vec::new(),
            baselines: Vec::new(),
            warnings: Vec::new(),
            file_overlaps: vec![FileOverlap {
                path: "materials/models/haze/coat.vmat_c".into(),
                winner_mod_id: "complock-hud".into(),
                winner_name: "HUD++".into(),
                winner_pak: 1,
                shadowed: vec![ShadowedMod {
                    mod_id: "haze-crimson".into(),
                    name: "Haze Crimson Coat".into(),
                    pak: 8,
                }],
            }],
            saved_resolutions: Vec::new(),
        });
    }
}

fn showcase_mods() -> Vec<ModHealth> {
    vec![
        ModHealth {
            mod_id: "haze-crimson".into(),
            name: "Haze Crimson Coat".into(),
            files: vec!["pak08_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::Fixable,
            summary: "2 repairs available".into(),
            changes: vec![
                "scripts/heroes.vdata_c: restore game data the mod leaves out".into(),
                "resource/localization/citadel_heroes_english.txt: restore game text the mod leaves out".into(),
            ],
            remaining: Vec::new(),
            warnings: Vec::new(),
            error: None,
            detail: Some(DetailModHealth {
                mod_id: "haze-crimson".into(),
                status: ModHealthStatus::Fixable,
                symptoms: vec![ModHealthSymptom::GameData, ModHealthSymptom::Appearance],
                fix_symptoms: vec![ModHealthSymptom::GameData, ModHealthSymptom::Appearance],
                remaining_symptoms: Vec::new(),
                repairs: 2,
                warnings: 0,
                game_build: Some(6120),
                checked_at: "2026-12-03T18:00:00Z".into(),
                source: ModHealthSource::Standalone,
            }),
        },
        ModHealth {
            mod_id: "seven-legacy".into(),
            name: "Seven Legacy Skeleton".into(),
            files: vec!["pak11_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::PartlyFixable,
            summary: "1 repair available; some problems remain".into(),
            changes: vec![
                "models/heroes/gigawatt.vmdl_c: update material bindings".into(),
            ],
            remaining: vec!["Crash risk problems remain until the author updates the mod".into()],
            warnings: Vec::new(),
            error: None,
            detail: Some(DetailModHealth {
                mod_id: "seven-legacy".into(),
                status: ModHealthStatus::PartlyFixable,
                symptoms: vec![ModHealthSymptom::Appearance, ModHealthSymptom::CrashRisk],
                fix_symptoms: vec![ModHealthSymptom::Appearance],
                remaining_symptoms: vec![ModHealthSymptom::CrashRisk],
                repairs: 1,
                warnings: 1,
                game_build: Some(6120),
                checked_at: "2026-12-03T18:00:00Z".into(),
                source: ModHealthSource::Standalone,
            }),
        },
        ModHealth {
            mod_id: "complock-hud".into(),
            name: "HUD++".into(),
            files: vec!["pak01_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::Fixed,
            summary: "Repaired".into(),
            changes: vec!["scripts/abilities.vdata_c: retain dependency".into()],
            remaining: Vec::new(),
            warnings: Vec::new(),
            error: None,
            detail: None,
        },
        ModHealth {
            mod_id: "broken-vpk".into(),
            name: "Corrupt Pack".into(),
            files: vec!["pak15_dir.vpk".into()],
            enabled: true,
            status: RepairStatus::NotChecked,
            summary: "Could not be checked".into(),
            changes: Vec::new(),
            remaining: Vec::new(),
            warnings: Vec::new(),
            error: Some("Invalid VPK header signature at offset 0".into()),
            detail: None,
        },
    ]
}

fn matches_filter(m: &ModHealth, filter: StatusFilter) -> bool {
    match filter {
        StatusFilter::All => true,
        StatusFilter::Attention => matches!(
            m.status,
            RepairStatus::Fixable
                | RepairStatus::PartlyFixable
                | RepairStatus::NeedsUpdate
                | RepairStatus::NotChecked
                | RepairStatus::OriginalFiles
        ),
        StatusFilter::Fixable => m.is_repairable() || m.status == RepairStatus::OriginalFiles,
        StatusFilter::Repaired => m.status == RepairStatus::Fixed,
        StatusFilter::NeedsUpdate => {
            matches!(
                m.status,
                RepairStatus::NeedsUpdate | RepairStatus::NotChecked
            )
        }
        StatusFilter::Works => m.status == RepairStatus::Works,
    }
}

fn severity_rank(m: &ModHealth) -> u8 {
    if m.has_crash_risk() {
        return 0;
    }
    match m.status {
        RepairStatus::NeedsUpdate => 1,
        RepairStatus::NotChecked => 2,
        RepairStatus::PartlyFixable => 3,
        RepairStatus::Fixable => 4,
        RepairStatus::OriginalFiles => 5,
        RepairStatus::Fixed => 6,
        RepairStatus::Works => 7,
    }
}

/// Host callbacks connecting Repair to Launch, Installed, Settings, and Activity updates.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut RepairState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) set_auto_fix: fn(&mut S, bool),
    pub(crate) on_repair_changed: fn(&mut S, String, Vec<String>),
    pub(crate) on_scan_updated: fn(&mut S),
    pub(crate) open_installed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}
