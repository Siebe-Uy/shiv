//! Mod Profiles state, showcase fixtures, modal state, and host hooks.

pub(crate) mod modals;
pub(crate) mod view;
pub(crate) mod worker;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::{AppHandle, TextEdit};
use shiv_api::{ModDto, SharedProfileMod};
use shiv_core::interchange::BundlePreview;
use shiv_core::migrate::DetectedManager;
use shiv_core::profiles::{self, Profile, ProfileDiff, ProfileModEntry, ProfileSummary};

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

#[derive(Clone, Debug)]
pub(crate) struct ResolvedShareMod {
    pub(crate) dto: ModDto,
    pub(crate) shared: SharedProfileMod,
}

#[derive(Clone, Debug)]
pub(crate) struct SharePreview {
    pub(crate) schema_version: String,
    pub(crate) total_mods: usize,
    pub(crate) matched: Vec<ResolvedShareMod>,
    pub(crate) missing_remote_ids: Vec<String>,
}

pub(crate) struct ImportModal {
    pub(crate) tab: ImportTab,
    pub(crate) share_code_input: TextEdit,
    pub(crate) name_input: TextEdit,
    pub(crate) desc_input: TextEdit,
    pub(crate) bundle_path: Option<PathBuf>,
    pub(crate) bundle_preview: Option<BundlePreview>,
    pub(crate) bundle_dest: BundleDest,
    pub(crate) apply_crosshair: bool,
    pub(crate) share_preview: Option<SharePreview>,
    pub(crate) detected_managers: Vec<DetectedManager>,
    pub(crate) detect_ran: bool,
    pub(crate) busy: bool,
    pub(crate) progress: Option<(usize, usize, String)>,
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) error: Option<String>,
}

pub(crate) struct ShareCodeModal {
    pub(crate) profile_name: String,
    pub(crate) shareable_items: Vec<(String, SharedProfileMod)>,
    pub(crate) selected_indices: BTreeSet<usize>,
    pub(crate) excluded_names: Vec<String>,
    pub(crate) busy: bool,
    pub(crate) generated_code: Option<String>,
    pub(crate) copied: bool,
    pub(crate) error: Option<String>,
}

impl ShareCodeModal {
    pub(crate) fn toggle_item(&mut self, idx: usize) {
        if idx < self.shareable_items.len() && !self.selected_indices.remove(&idx) {
            self.selected_indices.insert(idx);
        }
    }

    pub(crate) fn selected_payload(&self) -> (Vec<SharedProfileMod>, Vec<String>) {
        let mut mods = Vec::with_capacity(self.selected_indices.len());
        let mut load_order = Vec::with_capacity(self.selected_indices.len());
        for &idx in &self.selected_indices {
            if let Some((_, shared)) = self.shareable_items.get(idx) {
                if !load_order.contains(&shared.remote_id) {
                    load_order.push(shared.remote_id.clone());
                }
                mods.push(shared.clone());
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
    pub(crate) search: TextEdit,
    pub(crate) expanded_ids: BTreeSet<String>,
    pub(crate) drawer_tabs: BTreeMap<String, DrawerTab>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) picker_open: bool,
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
            search: TextEdit::new(""),
            expanded_ids: BTreeSet::new(),
            drawer_tabs: BTreeMap::new(),
            banner: None,
            picker_open: false,
            modal: None,
        }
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
        self.modal = Some(Box::new(ProfileModal::Import(ImportModal {
            tab: ImportTab::Bundle,
            share_code_input: TextEdit::new(""),
            name_input: TextEdit::new(""),
            desc_input: TextEdit::new(""),
            bundle_path: None,
            bundle_preview: None,
            bundle_dest: BundleDest::NewProfile,
            apply_crosshair: true,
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
        let profile_name = row.profile.name.clone();
        let mut shareable_items = Vec::new();
        let mut excluded_names = Vec::new();

        for entry in &row.summary.mods {
            if let Some(dto) = catalog.iter().find(|c| c.id == entry.mod_id) {
                let st = if dto.is_audio { "sound" } else { "mod" };
                shareable_items.push((
                    entry.name.clone(),
                    SharedProfileMod {
                        remote_id: dto.remote_id.clone(),
                        submission_type: Some(st.to_owned()),
                        selected_download: None,
                        selected_downloads: None,
                        file_tree: None,
                    },
                ));
            } else {
                excluded_names.push(entry.name.clone());
            }
        }
        let selected_indices: BTreeSet<usize> = (0..shareable_items.len()).collect();

        self.close_modals();
        self.modal = Some(Box::new(ProfileModal::Share(ShareCodeModal {
            profile_name,
            shareable_items,
            selected_indices,
            excluded_names,
            busy: false,
            generated_code: None,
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
