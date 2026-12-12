//! Mod Profiles state, showcase fixtures, modal state, and host hooks.

pub(crate) mod modals;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod share_worker;
#[cfg(target_arch = "wasm32")]
pub(crate) mod share_worker {
    use super::{Hooks, ShareFormat, ShareOutcome};
    use crate::i18n;
    use shiv_core::modprofile::{self, EncodeMode, ModHint, ModProfileDoc, ModRef, PortableMod};
    use shiv_core::perf::Tier;
    use shiv_core::profiles::GameinfoPresetKind;
    use std::path::PathBuf;

    pub(crate) fn fetch_share_code<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn pick_modprofile_file<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn load_modprofile_file<S: 'static>(_s: &mut S, _path: PathBuf, _hooks: Hooks<S>) {}
    pub(crate) fn run_share_import<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn copy_share_code<S: 'static>(s: &mut S, hooks: Hooks<S>) {
        if let Some(m) = (hooks.write)(s).share_modal_mut() {
            m.copied = true;
        }
    }
    pub(crate) fn generate_share_output<S: 'static>(s: &mut S, hooks: Hooks<S>) {
        let Some(m) = (hooks.write)(s).share_modal_mut() else {
            return;
        };
        if !matches!(m.format, ShareFormat::Mp1Code) {
            m.error = Some("File & DMM exports require the desktop app.".to_owned());
            return;
        }
        let mut doc = ModProfileDoc::new(m.profile_name.clone());
        doc.mods = m
            .selected_indices
            .iter()
            .filter_map(|&idx| m.shareable_items.get(idx))
            .enumerate()
            .map(|(order, item)| PortableMod {
                source: "gamebanana".to_owned(),
                mod_ref: ModRef::GameBanana {
                    submission_id: item.shared.remote_id.parse().unwrap_or(1000),
                    file_id: 1,
                    section: item.shared.submission_type.clone(),
                    vpk_index: None,
                    vpk_stem: None,
                },
                enabled: true,
                priority: u32::try_from(order + 1).unwrap_or(u32::MAX),
                hint: Some(ModHint {
                    name: Some(item.name.clone()),
                    ..ModHint::default()
                }),
            })
            .collect();
        match modprofile::encode_share_code(&doc, EncodeMode::PortableShare) {
            Ok(code) => {
                let char_count = code.len();
                m.outcome = Some(ShareOutcome::Mp1Code { code, char_count });
                m.error = None;
            }
            Err(err) => m.error = Some(err.to_string()),
        }
    }
    pub(crate) fn preset_label(preset: GameinfoPresetKind) -> &'static str {
        match preset {
            GameinfoPresetKind::Stock | GameinfoPresetKind::Custom => {
                i18n::profiles_gameinfo_custom()
            }
            GameinfoPresetKind::CompLock => i18n::complock_title(),
            GameinfoPresetKind::Pretty => i18n::perf_tier_label(Tier::Pretty),
            GameinfoPresetKind::Balanced => i18n::perf_tier_label(Tier::Balanced),
            GameinfoPresetKind::Sweaty => i18n::perf_tier_label(Tier::Sweaty),
            GameinfoPresetKind::Potato => i18n::perf_tier_label(Tier::Potato),
        }
    }
}
pub(crate) mod view;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod worker;
#[cfg(target_arch = "wasm32")]
pub(crate) mod worker {
    use super::{Hooks, ProfileRow};
    use shiv_core::profiles::{Profile, ProfileSummary};
    use std::path::PathBuf;

    pub(crate) fn refresh<S: 'static>(_s: &mut S, _auto_load_if_setup: bool, _hooks: Hooks<S>) {}
    pub(crate) fn enable_profiles<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn submit_edit_modal<S: 'static>(s: &mut S, hooks: Hooks<S>) {
        let p = (hooks.write)(s);
        let Some(modal) = p.edit_modal_mut() else {
            return;
        };
        let name = modal.name_input.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let desc = modal.desc_input.text.trim().to_owned();
        let desc_opt = (!desc.is_empty()).then_some(desc);
        let editing_id = modal.profile_id.clone();
        let clone_from_id = modal.clone_from_id.clone();
        if let Some(id) = editing_id {
            if let Some(row) = p.rows.iter_mut().find(|r| r.profile.id == id) {
                row.profile.name = name;
                row.profile.description = desc_opt;
            }
        } else {
            let id = format!("preview-{}", p.rows.len() + 1);
            let summary = clone_from_id
                .as_deref()
                .and_then(|src| p.rows.iter().find(|r| r.profile.id == src))
                .map_or_else(ProfileSummary::default, |r| r.summary.clone());
            p.rows.push(ProfileRow {
                profile: Profile {
                    id,
                    name,
                    description: desc_opt,
                    created_at: Some("2026-12-12T00:00:00Z".into()),
                    last_used: None,
                },
                summary,
            });
        }
        p.close_modals();
    }
    pub(crate) fn toggle_profile_mod<S: 'static>(
        s: &mut S,
        profile_id: String,
        mod_id: String,
        enable: bool,
        hooks: Hooks<S>,
    ) {
        let p = (hooks.write)(s);
        if let Some(row) = p.rows.iter_mut().find(|r| r.profile.id == profile_id) {
            if let Some(m) = row.summary.mods.iter_mut().find(|m| m.mod_id == mod_id) {
                m.enabled = enable;
            }
            row.summary.enabled_mods = row.summary.mods.iter().filter(|m| m.enabled).count();
        }
    }
    pub(crate) fn switch_profile<S: 'static>(s: &mut S, id: String, hooks: Hooks<S>) {
        let p = (hooks.write)(s);
        p.active_id = id;
    }
    pub(crate) fn duplicate_profile<S: 'static>(
        s: &mut S,
        source_id: String,
        source_name: &str,
        hooks: Hooks<S>,
    ) {
        let p = (hooks.write)(s);
        let copy_name = p.next_copy_name(source_name);
        if let Some(src) = p.rows.iter().find(|r| r.profile.id == source_id).cloned() {
            let id = format!("preview-{}", p.rows.len() + 1);
            p.rows.push(ProfileRow {
                profile: Profile {
                    id,
                    name: copy_name,
                    description: src.profile.description,
                    created_at: Some("2026-12-12T00:00:00Z".into()),
                    last_used: None,
                },
                summary: src.summary,
            });
        }
    }
    pub(crate) fn delete_profile<S: 'static>(
        s: &mut S,
        id: String,
        _name: String,
        hooks: Hooks<S>,
    ) {
        let p = (hooks.write)(s);
        if p.active_id != id {
            p.rows.retain(|r| r.profile.id != id);
        }
        p.close_modals();
    }
    pub(crate) fn fetch_share_code<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn open_profile_folder<S: 'static>(_s: &mut S, _id: String, _hooks: Hooks<S>) {}
    pub(crate) fn export_profile_bundle<S: 'static>(
        _s: &mut S,
        _profile_id: String,
        _profile_name: String,
        _hooks: Hooks<S>,
    ) {
    }
    pub(crate) fn pick_interchange_bundle<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn run_bundle_import<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn scan_detected_managers<S: 'static>(_s: &mut S, _hooks: Hooks<S>) {}
    pub(crate) fn load_detected_bundle<S: 'static>(_s: &mut S, _path: PathBuf, _hooks: Hooks<S>) {}
}

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::{AppHandle, TextEdit};
use shiv_api::{ModDto, SharedProfileMod};
use shiv_core::interchange::BundlePreview;
use shiv_core::migrate::DetectedManager;
use shiv_core::modprofile::{GrimoireCrosshair, LocalModRecord};
use shiv_core::profiles::{
    self, Profile, ProfileDiff, ProfileGameinfo, ProfileModEntry, ProfileSummary,
};

use crate::ui_kit::Tone;

pub(crate) use modals::modal_view;
pub(crate) use view::{collapsed_switcher, picker_overlay, quick_switcher, topbar_switcher, view};
pub(crate) use worker::refresh;

#[derive(Clone, Debug)]
pub(crate) struct ProfileRow {
    pub(crate) profile: Profile,
    pub(crate) summary: ProfileSummary,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DrawerTab {
    #[default]
    Mods,
    Diff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImportTab {
    Bundle,
    ShareCode,
    Detect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BundleDest {
    NewProfile,
    ActiveProfile,
}

pub(crate) struct EditProfileModal {
    pub(crate) profile_id: Option<String>,
    pub(crate) clone_from_id: Option<String>,
    pub(crate) switch_after: bool,
    pub(crate) name_input: TextEdit,
    pub(crate) desc_input: TextEdit,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct DeleteProfileModal {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) total_mods: usize,
    pub(crate) total_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolveStatus {
    Exact,
    Upgraded,
    AlreadyInVault,
    Unresolvable,
}

#[derive(Clone, Debug)]
pub(crate) struct ResolvedPreviewMod {
    pub(crate) display_name: String,
    pub(crate) status: ResolveStatus,
    pub(crate) enabled: bool,
    pub(crate) dto: Option<ModDto>,
    pub(crate) shared: Option<SharedProfileMod>,
    pub(crate) file_id: Option<u64>,
    pub(crate) file_label: Option<String>,
    pub(crate) expected_sha256: Option<String>,
    pub(crate) vault_record: Option<LocalModRecord>,
}

#[derive(Clone, Debug)]
pub(crate) struct SharePreview {
    pub(crate) schema_version: String,
    pub(crate) entries: Vec<ResolvedPreviewMod>,
    pub(crate) gameinfo: Option<ProfileGameinfo>,
    pub(crate) crosshair: Option<GrimoireCrosshair>,
    pub(crate) autoexec_commands: Vec<String>,
}

impl SharePreview {
    pub(crate) fn download_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.status, ResolveStatus::Exact | ResolveStatus::Upgraded))
            .count()
    }

    pub(crate) fn vault_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.status == ResolveStatus::AlreadyInVault)
            .count()
    }

    pub(crate) fn unresolvable_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| e.status == ResolveStatus::Unresolvable)
            .count()
    }

    pub(crate) fn importable_count(&self) -> usize {
        self.download_count() + self.vault_count()
    }

    pub(crate) fn has_opted_in_extensions(
        &self,
        apply_gameinfo: bool,
        apply_crosshair: bool,
        apply_autoexec: bool,
    ) -> bool {
        (apply_gameinfo && self.gameinfo.is_some())
            || (apply_crosshair && self.crosshair.is_some())
            || (apply_autoexec && !self.autoexec_commands.is_empty())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImportApplyOptions {
    pub(crate) gameinfo: bool,
    pub(crate) crosshair: bool,
    pub(crate) autoexec: bool,
}

impl Default for ImportApplyOptions {
    fn default() -> Self {
        Self {
            gameinfo: true,
            crosshair: true,
            autoexec: false,
        }
    }
}

pub(crate) struct ImportModal {
    pub(crate) request_gen: u64,
    pub(crate) tab: ImportTab,
    pub(crate) share_code_input: TextEdit,
    pub(crate) name_input: TextEdit,
    pub(crate) desc_input: TextEdit,
    pub(crate) bundle_path: Option<PathBuf>,
    pub(crate) bundle_preview: Option<BundlePreview>,
    pub(crate) bundle_dest: BundleDest,
    pub(crate) apply: ImportApplyOptions,
    pub(crate) share_preview: Option<SharePreview>,
    pub(crate) detected_managers: Vec<DetectedManager>,
    pub(crate) detect_ran: bool,
    pub(crate) busy: bool,
    pub(crate) progress: Option<(usize, usize, String)>,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShareFormat {
    #[default]
    Mp1Code,
    ModProfileFile,
    DmmHosted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShareOutcome {
    Mp1Code { code: String, char_count: usize },
    ModProfileSaved { path: PathBuf },
    DmmCode { code: String },
}

#[derive(Clone, Debug)]
pub(crate) struct ShareableMod {
    pub(crate) mod_id: String,
    pub(crate) name: String,
    pub(crate) shared: SharedProfileMod,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShareIncludeOptions {
    pub(crate) gameinfo: bool,
    pub(crate) crosshair: bool,
}

pub(crate) struct ShareCodeModal {
    pub(crate) request_gen: u64,
    pub(crate) profile_id: String,
    pub(crate) profile_name: String,
    pub(crate) format: ShareFormat,
    pub(crate) shareable_items: Vec<ShareableMod>,
    pub(crate) selected_indices: BTreeSet<usize>,
    pub(crate) excluded_names: Vec<String>,
    pub(crate) include: ShareIncludeOptions,
    pub(crate) busy: bool,
    pub(crate) outcome: Option<ShareOutcome>,
    pub(crate) copied: bool,
    pub(crate) error: Option<String>,
}

impl ShareCodeModal {
    pub(crate) fn toggle_item(&mut self, idx: usize) {
        if idx < self.shareable_items.len() && !self.selected_indices.remove(&idx) {
            self.selected_indices.insert(idx);
        }
        self.outcome = None;
        self.copied = false;
        self.error = None;
    }

    pub(crate) fn selected_mod_ids(&self) -> BTreeSet<String> {
        self.selected_indices
            .iter()
            .filter_map(|&idx| {
                self.shareable_items
                    .get(idx)
                    .map(|item| item.mod_id.clone())
            })
            .collect()
    }

    pub(crate) fn selected_payload(&self) -> (Vec<SharedProfileMod>, Vec<String>) {
        let mut mods = Vec::with_capacity(self.selected_indices.len());
        let mut load_order = Vec::with_capacity(self.selected_indices.len());
        for &idx in &self.selected_indices {
            if let Some(item) = self.shareable_items.get(idx) {
                if !load_order.contains(&item.shared.remote_id) {
                    load_order.push(item.shared.remote_id.clone());
                }
                mods.push(item.shared.clone());
            }
        }
        (mods, load_order)
    }
}

/// Mutually exclusive Profiles modal dialogs.
#[allow(
    clippy::large_enum_variant,
    reason = "stored inside Option<Box<ProfileModal>> so idle state pays 8 bytes and open modals avoid double-boxing"
)]
pub(crate) enum ProfileModal {
    Edit(EditProfileModal),
    Delete(DeleteProfileModal),
    Import(ImportModal),
    Share(ShareCodeModal),
}

/// Interactive state for Mod Profiles and Sidebar/TopBar quick-switchers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProfilesAvailability {
    Unsupported,
    NotSetUp { busy: bool },
    Ready { busy: bool },
}

impl ProfilesAvailability {
    pub(crate) const fn is_supported(self) -> bool {
        !matches!(self, Self::Unsupported)
    }

    pub(crate) const fn is_set_up(self) -> bool {
        matches!(self, Self::Ready { .. })
    }

    pub(crate) const fn is_busy(self) -> bool {
        matches!(
            self,
            Self::NotSetUp { busy: true } | Self::Ready { busy: true }
        )
    }

    pub(crate) const fn set_busy(&mut self, next: bool) {
        match self {
            Self::Unsupported => {}
            Self::NotSetUp { busy } | Self::Ready { busy } => *busy = next,
        }
    }

    pub(crate) const fn mark_ready(&mut self) {
        if !matches!(self, Self::Unsupported) {
            *self = Self::Ready { busy: false };
        }
    }

    pub(crate) const fn mark_not_set_up(&mut self) {
        if !matches!(self, Self::Unsupported) {
            *self = Self::NotSetUp { busy: false };
        }
    }
}

pub(crate) struct ProfilesState {
    pub(crate) availability: ProfilesAvailability,
    pub(crate) active_id: String,
    pub(crate) rows: Vec<ProfileRow>,
    pub(crate) vault_bytes: u64,
    pub(crate) search: TextEdit,
    pub(crate) expanded_ids: BTreeSet<String>,
    pub(crate) drawer_tabs: BTreeMap<String, DrawerTab>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) picker_open: bool,
    pub(crate) switching_to: Option<String>,
    pub(crate) next_modal_gen: u64,
    pub(crate) modal: Option<Box<ProfileModal>>,
}

impl ProfilesState {
    pub(crate) fn new() -> Self {
        Self {
            availability: if profiles::supported() {
                ProfilesAvailability::NotSetUp { busy: false }
            } else {
                ProfilesAvailability::Unsupported
            },
            active_id: String::new(),
            rows: Vec::new(),
            vault_bytes: 0,
            search: TextEdit::new(""),
            expanded_ids: BTreeSet::new(),
            drawer_tabs: BTreeMap::new(),
            banner: None,
            picker_open: false,
            switching_to: None,
            next_modal_gen: 0,
            modal: None,
        }
    }

    pub(crate) fn bump_modal_gen(&mut self) -> u64 {
        self.next_modal_gen = self.next_modal_gen.wrapping_add(1);
        self.next_modal_gen
    }

    pub(crate) const fn has_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub(crate) fn edit_modal_mut(&mut self) -> Option<&mut EditProfileModal> {
        match self.modal.as_deref_mut() {
            Some(ProfileModal::Edit(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn import_modal(&self) -> Option<&ImportModal> {
        match self.modal.as_deref() {
            Some(ProfileModal::Import(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn import_modal_mut(&mut self) -> Option<&mut ImportModal> {
        match self.modal.as_deref_mut() {
            Some(ProfileModal::Import(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn share_modal(&self) -> Option<&ShareCodeModal> {
        match self.modal.as_deref() {
            Some(ProfileModal::Share(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn share_modal_mut(&mut self) -> Option<&mut ShareCodeModal> {
        match self.modal.as_deref_mut() {
            Some(ProfileModal::Share(m)) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn close_modal(&mut self) {
        if let Some(ProfileModal::Import(m)) = self.modal.as_deref() {
            m.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.modal = None;
    }

    pub(crate) fn close_modals(&mut self) {
        self.picker_open = false;
        self.close_modal();
    }

    pub(crate) fn active_row(&self) -> Option<&ProfileRow> {
        self.rows.iter().find(|r| r.profile.id == self.active_id)
    }

    pub(crate) fn active_name(&self) -> Option<&str> {
        self.active_row().map(|r| r.profile.name.as_str())
    }

    pub(crate) fn show_quick_switcher(&self) -> bool {
        self.rows.len() > 1 && self.active_name().is_some()
    }

    pub(crate) fn active_mod_count(&self) -> usize {
        self.active_row().map_or(0, |r| r.summary.total_mods)
    }

    pub(crate) fn total_disk_bytes(&self) -> u64 {
        self.rows
            .iter()
            .fold(0u64, |acc, r| acc.saturating_add(r.summary.total_bytes))
    }

    pub(crate) fn filtered_rows(&self) -> Vec<&ProfileRow> {
        let needle = self.search.text.trim().to_ascii_lowercase();
        let mut out: Vec<&ProfileRow> = self
            .rows
            .iter()
            .filter(|r| {
                needle.is_empty()
                    || r.profile.name.to_ascii_lowercase().contains(&needle)
                    || r.profile
                        .description
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&needle))
                    || r.summary
                        .mods
                        .iter()
                        .any(|m| m.name.to_ascii_lowercase().contains(&needle))
            })
            .collect();
        // Always float the active profile to the top for clarity.
        out.sort_by_key(|r| usize::from(r.profile.id != self.active_id));
        out
    }

    pub(crate) fn diff_against_active(&self, row: &ProfileRow) -> Option<ProfileDiff> {
        if row.profile.id == self.active_id {
            return None;
        }
        let active = self.active_row()?;
        Some(profiles::diff_summaries(&active.summary, &row.summary))
    }

    pub(crate) fn drawer_tab_for(&self, id: &str) -> DrawerTab {
        self.drawer_tabs.get(id).copied().unwrap_or(DrawerTab::Mods)
    }

    pub(crate) fn set_drawer_tab(&mut self, id: &str, tab: DrawerTab) {
        self.expanded_ids.insert(id.to_owned());
        self.drawer_tabs.insert(id.to_owned(), tab);
    }

    pub(crate) fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded_ids.remove(id) {
            self.expanded_ids.insert(id.to_owned());
        }
    }

    pub(crate) fn open_create_modal(&mut self) {
        self.close_modals();
        self.modal = Some(Box::new(ProfileModal::Edit(EditProfileModal {
            profile_id: None,
            clone_from_id: None,
            switch_after: false,
            name_input: TextEdit::new(""),
            desc_input: TextEdit::new(""),
            error: None,
        })));
    }

    pub(crate) fn open_edit_modal(&mut self, id: &str) {
        let Some(row) = self.rows.iter().find(|r| r.profile.id == id) else {
            return;
        };
        let pid = row.profile.id.clone();
        let name = row.profile.name.clone();
        let desc = row.profile.description.clone().unwrap_or_default();
        self.close_modals();
        self.modal = Some(Box::new(ProfileModal::Edit(EditProfileModal {
            profile_id: Some(pid),
            clone_from_id: None,
            switch_after: false,
            name_input: TextEdit::new(&name),
            desc_input: TextEdit::new(&desc),
            error: None,
        })));
    }

    pub(crate) fn open_delete_modal(&mut self, id: &str) {
        let Some(row) = self.rows.iter().find(|r| r.profile.id == id) else {
            return;
        };
        if row.profile.id == self.active_id {
            return;
        }
        let del = DeleteProfileModal {
            id: row.profile.id.clone(),
            name: row.profile.name.clone(),
            total_mods: row.summary.total_mods,
            total_bytes: row.summary.total_bytes,
        };
        self.close_modals();
        self.modal = Some(Box::new(ProfileModal::Delete(del)));
    }

    pub(crate) fn open_import_modal(&mut self) {
        self.close_modals();
        let request_gen = self.bump_modal_gen();
        self.modal = Some(Box::new(ProfileModal::Import(ImportModal {
            request_gen,
            tab: ImportTab::Bundle,
            share_code_input: TextEdit::new(""),
            name_input: TextEdit::new(""),
            desc_input: TextEdit::new(""),
            bundle_path: None,
            bundle_preview: None,
            bundle_dest: BundleDest::NewProfile,
            apply: ImportApplyOptions::default(),
            share_preview: None,
            detected_managers: Vec::new(),
            detect_ran: false,
            busy: false,
            progress: None,
            cancel: Arc::new(AtomicBool::new(false)),
            error: None,
        })));
    }

    pub(crate) fn open_share_modal(&mut self, id: &str, catalog: &[ModDto]) {
        let Some(row) = self.rows.iter().find(|r| r.profile.id == id) else {
            return;
        };
        let profile_id = row.profile.id.clone();
        let profile_name = row.profile.name.clone();
        let include_gameinfo = row.summary.gameinfo.is_some();
        let mut shareable_items = Vec::new();
        let mut excluded_names = Vec::new();

        for entry in &row.summary.mods {
            if let Some(dto) = catalog.iter().find(|c| c.id == entry.mod_id) {
                let st = if dto.is_audio { "sound" } else { "mod" };
                shareable_items.push(ShareableMod {
                    mod_id: entry.mod_id.clone(),
                    name: entry.name.clone(),
                    shared: SharedProfileMod {
                        remote_id: dto.remote_id.clone(),
                        submission_type: Some(st.to_owned()),
                        selected_download: None,
                        selected_downloads: None,
                        file_tree: None,
                    },
                });
            } else if let Some(remote_id) = entry
                .mod_id
                .strip_prefix("gb-")
                .filter(|s| s.parse::<u64>().is_ok())
            {
                let st = if entry.is_audio { "sound" } else { "mod" };
                shareable_items.push(ShareableMod {
                    mod_id: entry.mod_id.clone(),
                    name: entry.name.clone(),
                    shared: SharedProfileMod {
                        remote_id: remote_id.to_owned(),
                        submission_type: Some(st.to_owned()),
                        selected_download: None,
                        selected_downloads: None,
                        file_tree: None,
                    },
                });
            } else {
                excluded_names.push(entry.name.clone());
            }
        }
        let selected_indices: BTreeSet<usize> = (0..shareable_items.len()).collect();

        self.close_modals();
        let request_gen = self.bump_modal_gen();
        self.modal = Some(Box::new(ProfileModal::Share(ShareCodeModal {
            request_gen,
            profile_id,
            profile_name,
            format: ShareFormat::Mp1Code,
            shareable_items,
            selected_indices,
            excluded_names,
            include: ShareIncludeOptions {
                gameinfo: include_gameinfo,
                crosshair: false,
            },
            busy: false,
            outcome: None,
            copied: false,
            error: None,
        })));
    }

    pub(crate) fn next_copy_name(&self, base_name: &str) -> String {
        let stem = base_name.trim();
        let first = format!("{stem} copy");
        if !self
            .rows
            .iter()
            .any(|r| r.profile.name.eq_ignore_ascii_case(&first))
        {
            return first;
        }
        let mut n = 2usize;
        loop {
            let cand = format!("{stem} copy {n}");
            if !self
                .rows
                .iter()
                .any(|r| r.profile.name.eq_ignore_ascii_case(&cand))
            {
                return cand;
            }
            n += 1;
        }
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.availability = ProfilesAvailability::Ready { busy: false };
        self.active_id = "default".into();
        self.search.text.clear();
        self.expanded_ids.clear();
        self.expanded_ids.insert("default".into());
        self.drawer_tabs.clear();
        self.rows = showcase_rows();
        self.vault_bytes = 192 * 1024 * 1024;
    }
}

fn showcase_mod(
    mod_id: &str,
    name: &str,
    version: &str,
    enabled: bool,
    pak: u32,
    size_mb: u64,
    is_audio: bool,
) -> ProfileModEntry {
    ProfileModEntry {
        mod_id: mod_id.into(),
        name: name.into(),
        version: Some(version.into()),
        enabled,
        pak_numbers: vec![pak],
        size_bytes: size_mb * 1024 * 1024,
        source_name: None,
        is_audio,
    }
}

fn showcase_rows() -> Vec<ProfileRow> {
    let hud = showcase_mod("complock-hud", "HUD++", "6860", true, 1, 4, false);
    let haze = showcase_mod("mod-0", "Haze Crimson Coat", "2.1", true, 8, 120, false);
    let lash = showcase_mod("mod-4", "Lash Ringmaster Audio", "1.0", false, 12, 60, true);
    let hp = showcase_mod(
        "complock-hpbars",
        "CompLock HP Bars",
        "1.4",
        true,
        2,
        8,
        false,
    );
    vec![
        ProfileRow {
            profile: Profile {
                id: "default".into(),
                name: "Default".into(),
                description: Some("Daily driver skins, clean HUD, and repaired vdata".into()),
                created_at: Some("2026-10-14T18:00:00Z".into()),
                last_used: Some("2026-12-03T21:15:00Z".into()),
            },
            summary: ProfileSummary {
                total_mods: 3,
                enabled_mods: 2,
                total_bytes: 184 * 1024 * 1024,
                mods: vec![hud.clone(), haze.clone(), lash],
                gameinfo: None,
            },
        },
        ProfileRow {
            profile: Profile {
                id: "comp".into(),
                name: "Competitive".into(),
                description: Some("Zero clutter FPS preset with HP bars".into()),
                created_at: Some("2026-11-01T10:30:00Z".into()),
                last_used: Some("2026-11-29T19:45:00Z".into()),
            },
            summary: ProfileSummary {
                total_mods: 2,
                enabled_mods: 2,
                total_bytes: 12 * 1024 * 1024,
                mods: vec![hud, hp],
                gameinfo: None,
            },
        },
        ProfileRow {
            profile: Profile {
                id: "testing".into(),
                name: "Skin Testing".into(),
                description: None,
                created_at: Some("2026-11-20T08:00:00Z".into()),
                last_used: None,
            },
            summary: ProfileSummary {
                total_mods: 1,
                enabled_mods: 1,
                total_bytes: 120 * 1024 * 1024,
                mods: vec![haze],
                gameinfo: None,
            },
        },
    ]
}

/// Host callbacks connecting profile mutations to Installed, Repair, Browse, and Launch reloads.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ProfilesState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) api_url: fn(&S) -> String,
    pub(crate) catalog_snapshot: fn(&S) -> Arc<Vec<ModDto>>,
    pub(crate) on_switched: fn(&mut S),
    pub(crate) open_profiles_screen: fn(&mut S),
    pub(crate) open_installed_screen: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn short_date(raw: Option<&str>) -> Option<&str> {
    raw.and_then(|s| s.get(..10))
        .filter(|d| d.len() == 10 && d.as_bytes()[4] == b'-' && d.as_bytes()[7] == b'-')
}
