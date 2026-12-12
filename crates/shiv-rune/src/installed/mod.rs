//! Installed Mods manager: Store-aligned Grid & List views, search & enabled/disabled filters,
//! multi-select bulk actions, drag-and-drop Load Order dialog with pak rename preview & position
//! locking, GameBanana linking for unknown/local mods, and file drag-and-drop.

mod cards;
pub(crate) mod complock_meta;
mod reorder;
mod view;
#[cfg(not(target_arch = "wasm32"))]
mod worker;
#[cfg(target_arch = "wasm32")]
mod worker {
    use super::Hooks;
    use shiv_core::complock;
    use shiv_core::sidecar::{self, InstalledMod, Move};
    use std::path::PathBuf;

    pub(crate) fn reload<S: 'static>(_s: &mut S, _refresh_pack: bool, _hooks: Hooks<S>) {}
    pub(super) fn inspect_complock_facts(
        _m: &InstalledMod,
        _sc: Option<&sidecar::Sidecar>,
    ) -> (Option<String>, Option<complock::BuilderPak>) {
        (None, None)
    }
    pub(crate) fn toggle_mod<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
        let st = (hooks.write)(s);
        if let Some(row) = st.rows.iter_mut().find(|r| r.id == mod_id) {
            row.enabled = !row.enabled;
        }
    }
    pub(super) fn run_bulk_set_enabled<S: 'static>(s: &mut S, enable: bool, hooks: Hooks<S>) {
        let st = (hooks.write)(s);
        let selected = st.selected_ids.clone();
        for row in &mut st.rows {
            if selected.contains(&row.id) {
                row.enabled = enable;
            }
        }
    }
    pub(super) fn run_delete_confirmed<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn move_order<S: 'static>(_s: &mut S, _mod_id: &str, _mv: Move, _hooks: Hooks<S>) {}
    pub(super) fn apply_reorder_modal<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(super) fn submit_link_gamebanana<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(super) fn open_restore_modal<S: 'static>(_s: &mut S, _mod_id: String, _hooks: Hooks<S>) {}
    pub(crate) fn open_restore_modal_for_id<S: 'static>(
        _s: &mut S,
        _mod_id: String,
        _hooks: Hooks<S>,
    ) {
    }
    pub(super) fn run_restore<S: 'static>(_s: &mut S, _mod_id: String, _hooks: Hooks<S>) {}
    pub(super) fn run_edit_save<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(super) fn parse_pak_input(raw: &str) -> Option<u32> {
        let s = raw.trim().trim_start_matches("pak");
        s.parse::<u32>().ok().filter(|&n| (1..=999).contains(&n))
    }
    pub(super) fn browse_local_file<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(super) fn submit_local_install<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn enqueue_dropped_files<S: 'static>(
        _s: &mut S,
        _paths: &[PathBuf],
        _hooks: Hooks<S>,
    ) {
    }
    pub(super) fn process_next_drop<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(super) fn run_replace_local<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn run_update_all<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn pump_batch_queue<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
}

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::{AppHandle, TextEdit};
use rune_kit::SortableState;
use rustc_hash::FxHashMap;
use shiv_api::ModDto;
use shiv_app::builder_bridge::BuilderKind;
use shiv_app::describe;
use shiv_app::pack_store::PackStore;
use shiv_core::complock::{self, BuilderPak, PackLoad};
use shiv_core::drift::{self, Drift, Published};
use shiv_core::registry::{AddedSource, split_mod_id};
use shiv_core::reset::{Backup, latest_backup};
use shiv_core::sidecar::{self, InstalledMod};
use shiv_core::vpk_inspect::ConflictReport;
use shiv_repair::RepairStatus;

use crate::activity::ActivityState;
use crate::browse::{BrowseState, BrowseViewMode};
use crate::conflict::ConflictState;
use crate::i18n;
use crate::ui_kit::Tone;
pub(crate) use reorder::ReorderModal;
use worker::inspect_complock_facts;

pub(super) const MAX_BLURB_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    CompLock,
    GameBanana,
    Registry,
    Manual,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StatusFilter {
    #[default]
    All,
    Enabled,
    Disabled,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "flat UI row projection avoids nested option wrappers per mod row"
)]
#[derive(Clone, Debug)]
pub(crate) struct RowItem {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) author: Option<String>,
    pub(crate) hero: Option<String>,
    pub(crate) category: Option<String>,
    pub(crate) is_audio: bool,
    pub(crate) version: Option<String>,
    pub(crate) notes: Option<String>,
    pub(crate) display_blurb: String,
    pub(crate) thumb_url: Option<String>,
    pub(crate) pak_label: Option<String>,
    pub(crate) pak_numbers: Vec<u32>,
    pub(crate) position_locked: bool,
    pub(crate) nsfw: bool,
    pub(crate) enabled: bool,
    pub(crate) source_kind: SourceKind,
    pub(crate) source_label: String,
    pub(crate) drift: Drift,
    pub(crate) unverified: bool,
    pub(crate) can_restore: bool,
    pub(crate) managed: bool,
    pub(crate) vpks: Vec<(PathBuf, bool)>,
    pub(crate) has_update: bool,
    pub(crate) update_label: Option<String>,
    pub(crate) builder_pak: Option<BuilderPak>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<RowItem>() <= 368);

impl RowItem {
    /// True when this mod can be linked to a `GameBanana` page (unmanaged VPK or local manual mod).
    pub(crate) fn can_link_gamebanana(&self) -> bool {
        !self.managed || self.source_kind == SourceKind::Manual
    }
}

#[derive(Clone)]
pub(crate) struct LocalInstallModal {
    pub(crate) source_input: TextEdit,
    pub(crate) name_input: TextEdit,
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    pub(crate) link_cancel: Option<Arc<AtomicBool>>,
}

impl LocalInstallModal {
    fn new(source: &str, name: &str) -> Self {
        Self {
            source_input: TextEdit::new(source),
            name_input: TextEdit::new(name),
            error: None,
            busy: false,
            link_cancel: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct UpdateFileModal {
    pub(crate) file: PathBuf,
    pub(crate) target_id: String,
    pub(crate) target_name: String,
    pub(crate) reason: String,
    pub(crate) allow_new: bool,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct ModEditModal {
    pub(crate) mod_id: String,
    pub(crate) source_kind: SourceKind,
    pub(crate) adopt: bool,
    pub(crate) position_locked: bool,
    pub(crate) name_input: TextEdit,
    pub(crate) pak_input: TextEdit,
    pub(crate) notes_input: TextEdit,
    pub(crate) error: Option<String>,
}

impl ModEditModal {
    pub(crate) fn can_link_gb(&self) -> bool {
        self.adopt || self.source_kind == SourceKind::Manual
    }
}

#[derive(Clone)]
pub(crate) struct LinkGameBananaModal {
    pub(crate) mod_id: String,
    pub(crate) mod_name: String,
    pub(crate) vpk_summary: String,
    pub(crate) url_input: TextEdit,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct DeleteConfirmModal {
    pub(crate) targets: Vec<(String, String)>,
    pub(crate) busy: bool,
}

#[derive(Clone)]
pub(crate) struct RestoreModal {
    pub(crate) mod_id: String,
    pub(crate) name: String,
    pub(crate) current_ver: Option<String>,
    pub(crate) backup: Backup,
}

/// Mutually exclusive Installed screen modal dialogs.
#[allow(
    clippy::large_enum_variant,
    reason = "stored inside Option<Box<InstalledModal>> so idle state pays 8 bytes and open modals avoid double-boxing"
)]
pub(crate) enum InstalledModal {
    Conflicts,
    Local(LocalInstallModal),
    UpdateFile(UpdateFileModal),
    Edit(ModEditModal),
    LinkGameBanana(LinkGameBananaModal),
    DeleteConfirm(DeleteConfirmModal),
    Restore(RestoreModal),
    Reorder(ReorderModal),
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveTransferBar {
    pub(crate) pct: u8,
    pub(crate) installing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum InstalledLoadPhase {
    #[default]
    Idle,
    Loading,
    Error(String),
}

impl InstalledLoadPhase {
    pub(crate) const fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) enum BatchQueueState {
    #[default]
    Idle,
    Running(VecDeque<String>),
}

impl BatchQueueState {
    pub(crate) const fn is_running(&self) -> bool {
        matches!(self, Self::Running(_))
    }
}

/// Complete state for the Installed Mods screen, modals, multi-select, and `DnD` handling.
#[allow(
    clippy::struct_excessive_bools,
    reason = "four orthogonal UI/disk flags: bulk_busy, repair_stale, drag_hovering, and show_nsfw"
)]
pub(crate) struct InstalledState {
    pub(crate) load_phase: InstalledLoadPhase,
    pub(crate) bulk_busy: bool,
    pub(crate) repair_stale: bool,
    pub(crate) health_by_id: BTreeMap<String, (RepairStatus, bool)>,
    pub(crate) rows: Vec<RowItem>,
    pub(crate) filtered: Vec<usize>,
    pub(crate) status_filter: StatusFilter,
    pub(crate) search: TextEdit,
    pub(crate) selected_ids: BTreeSet<String>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) conflicts: Option<ConflictReport>,
    pub(crate) conflict_counts: BTreeMap<String, usize>,
    pub(crate) transfers: BTreeMap<String, ActiveTransferBar>,
    pub(crate) modal: Option<Box<InstalledModal>>,
    pub(crate) reorder_sortable: SortableState,
    pub(crate) batch_queue: BatchQueueState,
    pub(crate) drag_hovering: bool,
    pub(crate) drop_queue: VecDeque<PathBuf>,
    pub(crate) show_nsfw: bool,
    pub(crate) list_version: u64,
    pub(crate) addons_dir: PathBuf,
    id_to_index: FxHashMap<String, usize>,
    raw_mods: Vec<InstalledMod>,
}

impl InstalledState {
    pub(crate) fn new(show_nsfw: bool) -> Self {
        Self {
            load_phase: InstalledLoadPhase::Idle,
            bulk_busy: false,
            repair_stale: false,
            health_by_id: BTreeMap::new(),
            rows: Vec::new(),
            filtered: Vec::new(),
            status_filter: StatusFilter::All,
            search: TextEdit::new(""),
            selected_ids: BTreeSet::new(),
            banner: None,
            conflicts: None,
            conflict_counts: BTreeMap::new(),
            transfers: BTreeMap::new(),
            modal: None,
            reorder_sortable: SortableState::new(),
            batch_queue: BatchQueueState::Idle,
            drag_hovering: false,
            drop_queue: VecDeque::new(),
            show_nsfw,
            list_version: 0,
            addons_dir: PathBuf::new(),
            id_to_index: FxHashMap::default(),
            raw_mods: Vec::new(),
        }
    }

    pub(crate) fn bump_list_version(&mut self) {
        self.list_version = self.list_version.wrapping_add(1);
    }

    pub(crate) fn virtual_version(&self, view_mode: BrowseViewMode, cols: usize) -> u64 {
        let view_bit = match view_mode {
            BrowseViewMode::Grid => 0_u64,
            BrowseViewMode::List => 1_u64,
        };
        let filter_bits = match self.status_filter {
            StatusFilter::All => 0_u64,
            StatusFilter::Enabled => 1_u64,
            StatusFilter::Disabled => 2_u64,
        };
        self.list_version
            ^ ((self.filtered.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15))
            ^ ((cols as u64) << 32)
            ^ (view_bit << 40)
            ^ (u64::from(self.show_nsfw) << 41)
            ^ (filter_bits << 42)
            ^ ((self.selected_ids.len() as u64) << 44)
    }

    fn rebuild_index(&mut self) {
        self.id_to_index.clear();
        self.id_to_index.reserve(self.rows.len());
        for (idx, row) in self.rows.iter().enumerate() {
            self.id_to_index.entry(row.id.clone()).or_insert(idx);
        }
    }

    pub(crate) fn apply_filter(&mut self) {
        let needle = self.search.text.trim().to_ascii_lowercase();
        self.filtered.clear();
        self.filtered.reserve(self.rows.len());
        for (idx, item) in self.rows.iter().enumerate() {
            let status_ok = match self.status_filter {
                StatusFilter::All => true,
                StatusFilter::Enabled => item.enabled,
                StatusFilter::Disabled => !item.enabled,
            };
            if !status_ok {
                continue;
            }
            if !needle.is_empty() && !row_matches_query(item, &needle) {
                continue;
            }
            self.filtered.push(idx);
        }
        self.bump_list_version();
    }

    pub(crate) fn set_status_filter(&mut self, filter: StatusFilter) {
        if self.status_filter != filter {
            self.status_filter = filter;
            self.apply_filter();
        }
    }

    pub(crate) fn enabled_disabled_counts(&self) -> (usize, usize) {
        let enabled = self.rows.iter().filter(|r| r.enabled).count();
        (enabled, self.rows.len().saturating_sub(enabled))
    }

    pub(crate) fn set_rows(
        &mut self,
        rows: Vec<RowItem>,
        raw_mods: Vec<InstalledMod>,
        addons_dir: PathBuf,
    ) {
        self.addons_dir = addons_dir;
        self.raw_mods = raw_mods;
        self.rows = rows;
        self.rebuild_index();
        self.selected_ids
            .retain(|id| self.id_to_index.contains_key(id));
        self.apply_filter();
    }

    pub(crate) fn set_health_map(&mut self, health: BTreeMap<String, (RepairStatus, bool)>) {
        if self.health_by_id != health {
            self.health_by_id = health;
            self.bump_list_version();
        }
    }

    pub(crate) fn fixable_count(&self) -> usize {
        self.health_by_id
            .values()
            .filter(|(st, _)| matches!(st, RepairStatus::Fixable | RepairStatus::PartlyFixable))
            .count()
    }

    pub(crate) fn index_of(&self, id: &str) -> Option<usize> {
        if let Some(&idx) = self.id_to_index.get(id)
            && self.rows.get(idx).is_some_and(|r| r.id == id)
        {
            return Some(idx);
        }
        self.rows.iter().position(|r| r.id == id)
    }

    pub(crate) fn filtered_row_key(&self, filtered_idx: usize) -> Cow<'_, str> {
        self.filtered
            .get(filtered_idx)
            .and_then(|&idx| self.rows.get(idx))
            .map_or(Cow::Borrowed("missing"), |r| Cow::Borrowed(r.id.as_str()))
    }

    pub(crate) fn grid_row_key(&self, row_idx: usize, cols: usize) -> Cow<'_, str> {
        let start = row_idx.saturating_mul(cols);
        self.filtered
            .get(start)
            .and_then(|&idx| self.rows.get(idx))
            .map_or_else(
                || Cow::Owned(format!("inst-grid-row-{row_idx}")),
                |r| Cow::Owned(format!("inst-grid-{cols}-{}", r.id)),
            )
    }

    pub(crate) fn toggle_select(&mut self, id: &str) {
        if !self.selected_ids.remove(id) && self.id_to_index.contains_key(id) {
            self.selected_ids.insert(id.to_owned());
        }
        self.bump_list_version();
    }

    pub(crate) fn select_all_visible(&mut self) {
        for &idx in &self.filtered {
            if let Some(row) = self.rows.get(idx) {
                self.selected_ids.insert(row.id.clone());
            }
        }
        self.bump_list_version();
    }

    pub(crate) fn clear_selection(&mut self) {
        if !self.selected_ids.is_empty() {
            self.selected_ids.clear();
            self.bump_list_version();
        }
    }

    pub(crate) fn selected_enable_disable_counts(&self) -> (usize, usize) {
        let mut can_enable = 0_usize;
        let mut can_disable = 0_usize;
        for id in &self.selected_ids {
            if let Some(idx) = self.index_of(id) {
                if self.rows[idx].enabled {
                    can_disable += 1;
                } else {
                    can_enable += 1;
                }
            }
        }
        (can_enable, can_disable)
    }

    pub(crate) fn local_modal_mut(&mut self) -> Option<&mut LocalInstallModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::Local(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn update_file_modal_mut(&mut self) -> Option<&mut UpdateFileModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::UpdateFile(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn edit_modal(&self) -> Option<&ModEditModal> {
        match self.modal.as_deref() {
            Some(InstalledModal::Edit(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn edit_modal_mut(&mut self) -> Option<&mut ModEditModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::Edit(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn link_gb_modal(&self) -> Option<&LinkGameBananaModal> {
        match self.modal.as_deref() {
            Some(InstalledModal::LinkGameBanana(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn link_gb_modal_mut(&mut self) -> Option<&mut LinkGameBananaModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::LinkGameBanana(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn delete_confirm_modal(&self) -> Option<&DeleteConfirmModal> {
        match self.modal.as_deref() {
            Some(InstalledModal::DeleteConfirm(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn delete_confirm_modal_mut(&mut self) -> Option<&mut DeleteConfirmModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::DeleteConfirm(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn reorder_modal(&self) -> Option<&ReorderModal> {
        match self.modal.as_deref() {
            Some(InstalledModal::Reorder(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn reorder_modal_mut(&mut self) -> Option<&mut ReorderModal> {
        match self.modal.as_deref_mut() {
            Some(InstalledModal::Reorder(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn open_conflicts_modal(&mut self) {
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::Conflicts));
    }

    pub(crate) fn open_update_file_modal(&mut self, modal: UpdateFileModal) {
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::UpdateFile(modal)));
    }

    pub(crate) fn open_restore_modal(&mut self, modal: RestoreModal) {
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::Restore(modal)));
    }

    pub(crate) fn open_delete_confirm_single(&mut self, mod_id: &str) {
        let Some(idx) = self.index_of(mod_id) else {
            return;
        };
        let row = &self.rows[idx];
        let modal = DeleteConfirmModal {
            targets: vec![(row.id.clone(), row.name.clone())],
            busy: false,
        };
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::DeleteConfirm(modal)));
    }

    pub(crate) fn open_delete_confirm_selected(&mut self) {
        let targets: Vec<(String, String)> = self
            .rows
            .iter()
            .filter(|r| self.selected_ids.contains(&r.id))
            .map(|r| (r.id.clone(), r.name.clone()))
            .collect();
        if !targets.is_empty() {
            self.close_modal();
            self.modal = Some(Box::new(InstalledModal::DeleteConfirm(
                DeleteConfirmModal {
                    targets,
                    busy: false,
                },
            )));
        }
    }

    pub(crate) fn open_local_modal(&mut self, source: &str, name: &str) {
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::Local(LocalInstallModal::new(
            source, name,
        ))));
    }

    pub(crate) fn open_edit_modal_by_id(&mut self, mod_id: &str) {
        let Some(idx) = self.index_of(mod_id) else {
            return;
        };
        let item = &self.rows[idx];
        let modal = ModEditModal {
            mod_id: item.id.clone(),
            source_kind: item.source_kind,
            adopt: !item.managed,
            position_locked: item.position_locked,
            name_input: TextEdit::new(&item.name),
            pak_input: TextEdit::new(""),
            notes_input: TextEdit::new(item.notes.as_deref().unwrap_or("")),
            error: None,
        };
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::Edit(modal)));
    }

    pub(crate) fn open_link_gb_modal_by_id(&mut self, mod_id: &str) {
        let Some(idx) = self.index_of(mod_id) else {
            return;
        };
        let item = &self.rows[idx];
        if !item.can_link_gamebanana() {
            return;
        }
        let vpk_summary = item
            .vpks
            .iter()
            .filter_map(|(p, _)| p.file_name().and_then(|n| n.to_str()))
            .collect::<Vec<_>>()
            .join(", ");
        let modal = LinkGameBananaModal {
            mod_id: item.id.clone(),
            mod_name: item.name.clone(),
            vpk_summary,
            url_input: TextEdit::new(""),
            busy: false,
            error: None,
        };
        self.close_modal();
        self.modal = Some(Box::new(InstalledModal::LinkGameBanana(modal)));
    }

    pub(crate) fn open_reorder_modal(&mut self) {
        self.close_modal();
        self.reorder_sortable = SortableState::new();
        self.modal = Some(Box::new(InstalledModal::Reorder(
            ReorderModal::from_installed(&self.addons_dir, &self.rows, &self.raw_mods),
        )));
    }

    pub(crate) fn close_modal(&mut self) {
        match self.modal.as_deref() {
            Some(InstalledModal::Local(m)) => {
                if let Some(cancel) = &m.link_cancel {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            }
            Some(InstalledModal::Reorder(_)) => {
                self.reorder_sortable = SortableState::new();
            }
            _ => {}
        }
        self.modal = None;
    }

    pub(crate) fn close_active_modal(&mut self) -> bool {
        if self.modal.is_none()
            || matches!(self.modal.as_deref(), Some(InstalledModal::UpdateFile(_)))
        {
            return false;
        }
        self.close_modal();
        true
    }

    pub(crate) fn set_conflicts(&mut self, mut report: ConflictReport) {
        report.conflicts.clear();
        report.conflicts.shrink_to_fit();
        let mut counts = BTreeMap::new();
        for pair in &report.pairs {
            *counts.entry(pair.loser_id.clone()).or_insert(0) += pair.file_count;
        }
        self.conflict_counts = counts;
        self.conflicts = Some(report);
        self.bump_list_version();
    }

    pub(crate) const fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub(crate) fn updatable_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.has_update)
            .map(|r| r.id.clone())
            .collect()
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.load_phase = InstalledLoadPhase::Idle;
        self.repair_stale = false;
        self.status_filter = StatusFilter::All;
        self.search.text.clear();
        self.selected_ids.clear();
        self.rows = vec![
            RowItem {
                id: "complock-hud".into(),
                name: "CompLock HUD++".into(),
                author: Some("CompLock".into()),
                hero: None,
                category: Some("HUD".into()),
                is_audio: false,
                version: Some(i18n::complock_build_version("6860")),
                notes: Some("Cumulative damage variant".into()),
                display_blurb: "Cumulative damage variant".into(),
                thumb_url: None,
                pak_label: Some("pak01".into()),
                pak_numbers: vec![1],
                position_locked: true,
                nsfw: false,
                enabled: true,
                source_kind: SourceKind::CompLock,
                source_label: "CompLock".into(),
                drift: Drift::Pristine,
                unverified: false,
                can_restore: false,
                managed: true,
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
                builder_pak: None,
            },
            RowItem {
                id: "mod-0".into(),
                name: "Haze Crimson Coat".into(),
                author: Some("Artist".into()),
                hero: Some("Haze".into()),
                category: Some("Skins".into()),
                is_audio: false,
                version: Some("2026-11-28".into()),
                notes: None,
                display_blurb: "High-contrast crimson trenchcoat texture overhaul for Haze.".into(),
                thumb_url: None,
                pak_label: Some("pak02".into()),
                pak_numbers: vec![2],
                position_locked: false,
                nsfw: false,
                enabled: true,
                source_kind: SourceKind::GameBanana,
                source_label: "GameBanana".into(),
                drift: Drift::UpdateAvailable,
                unverified: false,
                can_restore: true,
                managed: true,
                vpks: Vec::new(),
                has_update: true,
                update_label: Some("2026-12-01".into()),
                builder_pak: None,
            },
            RowItem {
                id: "file:pak03_dir.vpk".into(),
                name: "Custom Menu Music".into(),
                author: None,
                hero: None,
                category: Some("Music".into()),
                is_audio: true,
                version: None,
                notes: Some("Dropped manually into addons".into()),
                display_blurb: "Dropped manually into addons".into(),
                thumb_url: None,
                pak_label: Some("pak03".into()),
                pak_numbers: vec![3],
                position_locked: false,
                nsfw: false,
                enabled: false,
                source_kind: SourceKind::Manual,
                source_label: "Manual".into(),
                drift: Drift::Untracked,
                unverified: false,
                can_restore: false,
                managed: false,
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
                builder_pak: None,
            },
        ];
        self.health_by_id.clear();
        self.health_by_id
            .insert("complock-hud".into(), (RepairStatus::Fixed, false));
        self.health_by_id
            .insert("mod-0".into(), (RepairStatus::Fixable, false));
        self.rebuild_index();
        self.apply_filter();
    }
}

fn row_matches_query(item: &RowItem, needle: &str) -> bool {
    item.name.to_ascii_lowercase().contains(needle)
        || item.source_label.to_ascii_lowercase().contains(needle)
        || item
            .author
            .as_deref()
            .is_some_and(|a| a.to_ascii_lowercase().contains(needle))
        || item
            .hero
            .as_deref()
            .is_some_and(|h| h.to_ascii_lowercase().contains(needle))
        || item
            .notes
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains(needle))
        || item
            .pak_label
            .as_deref()
            .is_some_and(|p| p.to_ascii_lowercase().contains(needle))
}

type OpenLocalDetailFn<S> = fn(&mut S, &RowItem);

/// Host hooks wiring Installed actions to Catalog/Browse, Activity, Conflict, CompLock, and Launch.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) read: fn(&S) -> &InstalledState,
    pub(crate) write: fn(&mut S) -> &mut InstalledState,
    pub(crate) read_browse: fn(&S) -> &BrowseState,
    pub(crate) set_view_mode: fn(&mut S, BrowseViewMode),
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) pack_store: fn(&S) -> Arc<PackStore>,
    pub(crate) catalog_snapshot: fn(&S) -> Arc<Vec<ModDto>>,
    pub(crate) open_browse_mod: fn(&mut S, &str),
    pub(crate) open_local_detail: OpenLocalDetailFn<S>,
    pub(crate) open_gb_link: fn(&mut S, bool, String),
    pub(crate) open_repair: fn(&mut S),
    pub(crate) refresh_pack: fn(&mut S, bool),
    pub(crate) update_browse_mod: fn(&mut S, String),
    pub(crate) open_builder: fn(&mut S, BuilderKind),
    pub(crate) on_mods_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) use view::{overlay_view, view};
pub(crate) use worker::{
    enqueue_dropped_files, open_restore_modal_for_id, pump_batch_queue, reload,
};

fn format_pak_label(paks: &[u32]) -> Option<String> {
    let first = *paks.first()?;
    if paks.len() == 1 {
        Some(format!("pak{first:02}"))
    } else {
        Some(format!("pak{first:02}+{}", paks.len() - 1))
    }
}

fn format_display_blurb(
    m: &InstalledMod,
    cat_match: Option<&ModDto>,
    notes: Option<&str>,
    version: Option<&str>,
) -> String {
    let raw = notes
        .filter(|n| !n.trim().is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| {
            cat_match
                .and_then(|c| c.description.as_deref())
                .and_then(|d| describe::compact_blurb(d, MAX_BLURB_CHARS))
        })
        .unwrap_or_else(|| {
            let pak_nums: Vec<String> = m
                .vpks
                .iter()
                .filter_map(|v| v.pak.map(|n| format!("pak{n:02}")))
                .collect();
            let pak_summary = if pak_nums.is_empty() {
                i18n::installed_file_count(m.vpks.len())
            } else {
                pak_nums.join(", ")
            };
            let enabled_cnt = m.vpks.iter().filter(|v| v.enabled).count();
            let partly_enabled = enabled_cnt > 0 && enabled_cnt < m.vpks.len();
            let mut parts: Vec<&str> = Vec::new();
            if let Some(a) = cat_match.and_then(|c| c.author.as_deref()) {
                parts.push(a);
            }
            if let Some(v) = version {
                parts.push(v);
            }
            if partly_enabled {
                parts.push(i18n::installed_partly_enabled());
            }
            parts.push(&pak_summary);
            parts.join("  \u{b7}  ")
        });
    match raw.char_indices().nth(MAX_BLURB_CHARS) {
        Some((cut, _)) => raw[..cut].to_owned(),
        None => raw,
    }
}

fn extract_row_facets(
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let author = cat_match
        .and_then(|c| c.author.clone())
        .filter(|a| !a.trim().is_empty());
    let hero = sc
        .and_then(|s| s.hero.clone())
        .or_else(|| cat_match.and_then(|c| c.hero.clone()))
        .filter(|h| !h.trim().is_empty());
    let category = sc
        .and_then(|s| s.category.clone())
        .or_else(|| cat_match.and_then(|c| c.category.clone()))
        .filter(|c| !c.trim().is_empty());
    let is_audio = cat_match.is_some_and(crate::browse::is_audio_mod)
        || category.as_deref().is_some_and(|c| {
            c.to_ascii_lowercase().contains("sound") || c.eq_ignore_ascii_case("music")
        });
    (author, hero, category, is_audio)
}

fn resolve_raw_row_name(
    m: &InstalledMod,
    sc: Option<&sidecar::Sidecar>,
    complock_title: Option<&str>,
    builder_pak: Option<BuilderPak>,
) -> String {
    sc.map_or_else(
        || {
            builder_pak
                .map(|b| b.display_name().to_owned())
                .or_else(|| complock_title.map(ToOwned::to_owned))
                .unwrap_or_else(|| {
                    m.vpks
                        .first()
                        .and_then(|v| v.file.file_stem())
                        .and_then(|n| n.to_str())
                        .unwrap_or_else(|| i18n::installed_unmanaged_vpk())
                        .to_owned()
                })
        },
        |s| s.name.clone(),
    )
}

fn resolve_row_id(m: &InstalledMod, sc: Option<&sidecar::Sidecar>) -> String {
    sc.map_or_else(
        || {
            m.vpks
                .first()
                .and_then(|v| v.file.file_name())
                .and_then(|n| n.to_str())
                .map_or_else(|| "unmanaged".to_owned(), |n| format!("file:{n}"))
        },
        |s| s.mod_id.clone(),
    )
}

fn collect_sorted_paks(m: &InstalledMod) -> (Vec<u32>, Option<String>) {
    let mut pak_numbers: Vec<u32> = m.vpks.iter().filter_map(|v| v.pak).collect();
    pak_numbers.sort_unstable();
    let pak_label = format_pak_label(&pak_numbers);
    (pak_numbers, pak_label)
}

pub(super) fn build_row_item(
    m: &InstalledMod,
    _idx: usize,
    addons_dir: &Path,
    catalog: &[ModDto],
    reg_sources: &[AddedSource],
    pack: &PackLoad,
) -> RowItem {
    let sc = m.sidecar.as_ref();
    let id = resolve_row_id(m, sc);
    let (complock_title, builder_pak) = inspect_complock_facts(m, sc);
    let is_complock_vpk = complock_title.is_some() || builder_pak.is_some();

    let mut name = resolve_raw_row_name(m, sc, complock_title.as_deref(), builder_pak);
    let mut version = sc.and_then(|s| s.version_label.clone().or_else(|| s.version.clone()));
    let notes = sc.and_then(|s| s.notes.clone());
    let cat_match = sc.and_then(|s| catalog.iter().find(|c| c.id == s.mod_id));
    let (source_kind, source_label) = classify_source(sc, reg_sources, is_complock_vpk);
    let published = published_for_mod(
        &id,
        sc,
        cat_match,
        complock_title.as_deref(),
        builder_pak.is_some(),
        pack,
    );
    let drift_state = drift::state(
        drift::files_untouched(m),
        sc.and_then(|s| s.version.as_deref()),
        &published,
    );
    let (has_update, update_label) =
        compute_update_info(sc, cat_match, Some(&published), drift_state);
    let mut thumb_url = sc
        .and_then(|s| s.thumbnail_url.clone())
        .filter(|u| !u.trim().is_empty())
        .or_else(|| {
            cat_match
                .and_then(shiv_api::ModDto::effective_thumbnail_url)
                .map(ToOwned::to_owned)
        });

    let (pak_numbers, pak_label) = collect_sorted_paks(m);
    let position_locked = sc
        .and_then(|s| s.position_locked)
        .unwrap_or(source_kind == SourceKind::CompLock);
    let (mut author, hero, mut category, mut is_audio) = extract_row_facets(sc, cat_match);

    let mut blurb_override = None;
    if source_kind == SourceKind::CompLock {
        let cl = complock_meta::resolve(
            &id,
            &name,
            complock_title.as_deref(),
            builder_pak,
            version.as_deref(),
            notes.as_deref(),
            pack,
            MAX_BLURB_CHARS,
        );
        name = cl.name;
        version = cl.version;
        thumb_url = thumb_url.or(cl.thumb_url);
        author = author.or(cl.author);
        category = complock_meta::non_complock_category(category).or(cl.category);
        is_audio = is_audio || cl.is_audio;
        blurb_override = cl.compact_blurb;
    }

    let blurb_notes = notes
        .as_deref()
        .filter(|n| !n.trim().is_empty())
        .or(blurb_override.as_deref());
    let display_blurb = format_display_blurb(m, cat_match, blurb_notes, version.as_deref());

    RowItem {
        id: id.clone(),
        name,
        author,
        hero,
        category,
        is_audio,
        version,
        notes,
        display_blurb,
        thumb_url,
        pak_label,
        pak_numbers,
        position_locked,
        nsfw: sc
            .and_then(|s| s.nsfw)
            .or_else(|| cat_match.map(|c| c.is_nsfw))
            .unwrap_or(false),
        enabled: m.is_enabled(),
        source_kind,
        source_label,
        drift: drift_state,
        unverified: sc.is_some_and(|s| s.unverified == Some(true)),
        can_restore: sc.is_some() && latest_backup(addons_dir, &id).is_some(),
        managed: sc.is_some(),
        vpks: m.vpks.iter().map(|v| (v.file.clone(), v.enabled)).collect(),
        has_update,
        update_label,
        builder_pak,
    }
}

pub(super) fn published_for_mod(
    id: &str,
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
    complock_title: Option<&str>,
    is_builder: bool,
    pack: &PackLoad,
) -> Published {
    if complock::is_legacy_generated_id(id) {
        return Published::Unknown;
    }
    if id.starts_with(complock::MOD_PREFIX) {
        return pack.published(id);
    }
    if split_mod_id(id).is_some() {
        return cat_match
            .and_then(ModDto::version)
            .map_or(Published::Unknown, |ver| {
                Published::Current(std::iter::once(ver.to_owned()).collect())
            });
    }
    if sc.is_some_and(|s| !sidecar::is_local(&s.mod_id)) || is_builder {
        return Published::Unknown;
    }
    complock_title.map_or(Published::Unknown, |t| pack.published_for_title(t))
}

pub(super) fn classify_source(
    sc: Option<&sidecar::Sidecar>,
    reg_sources: &[AddedSource],
    is_complock_vpk: bool,
) -> (SourceKind, String) {
    let Some(s) = sc else {
        return if is_complock_vpk {
            (SourceKind::CompLock, "CompLock".into())
        } else {
            (SourceKind::Manual, i18n::manual_label().into())
        };
    };
    if s.mod_id.starts_with(complock::MOD_PREFIX) || complock::is_legacy_generated_id(&s.mod_id) {
        return (SourceKind::CompLock, "CompLock".into());
    }
    if let Some((source_id, _)) = split_mod_id(&s.mod_id) {
        let label = reg_sources
            .iter()
            .find(|src| src.source_id == source_id)
            .map_or(source_id, |src| src.name.clone());
        return (SourceKind::Registry, label);
    }
    if sidecar::is_local(&s.mod_id) {
        return if is_complock_vpk {
            (SourceKind::CompLock, "CompLock".into())
        } else {
            (SourceKind::Manual, i18n::manual_label().into())
        };
    }
    (SourceKind::GameBanana, "GameBanana".into())
}

pub(super) fn compute_update_info(
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
    published: Option<&Published>,
    drift_state: Drift,
) -> (bool, Option<String>) {
    if published.is_some() && drift_state == Drift::UpdateAvailable {
        return (true, Some(i18n::installed_new_build().into()));
    }
    if let (Some(s), Some(dto)) = (sc, cat_match)
        && let (Some(inst_v), Some(cat_v)) = (s.version.as_deref(), dto.version())
        && cat_v != inst_v
    {
        return (true, Some(cat_v.to_owned()));
    }
    (false, None)
}
