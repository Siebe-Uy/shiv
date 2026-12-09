//! Mod Profiles state, showcase fixtures, modal state, and host hooks.

pub(crate) mod view;
pub(crate) mod worker;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use rune::{AppHandle, TextEdit};
use shiv_api::{ModDto, SharedProfileMod};
use shiv_core::interchange::BundlePreview;
use shiv_core::migrate::DetectedManager;
use shiv_core::profiles::{self, Profile, ProfileModEntry, ProfileSummary};

use crate::ui_kit::Tone;

pub(crate) use view::{modal_view, quick_switcher, topbar_picker_overlay, topbar_switcher, view};
pub(crate) use worker::refresh;

#[derive(Clone, Debug)]
pub(crate) struct ProfileRow {
    pub(crate) profile: Profile,
    pub(crate) summary: ProfileSummary,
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
    pub(crate) error: Option<String>,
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
    pub(crate) shareable_mods: Vec<SharedProfileMod>,
    pub(crate) load_order: Vec<String>,
    pub(crate) excluded_names: Vec<String>,
    pub(crate) busy: bool,
    pub(crate) generated_code: Option<String>,
    pub(crate) copied: bool,
    pub(crate) error: Option<String>,
}

/// Interactive state for Mod Profiles and Sidebar/TopBar quick-switchers.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct ProfilesState {
    pub(crate) supported: bool,
    pub(crate) set_up: bool,
    pub(crate) busy: bool,
    pub(crate) active_id: String,
    pub(crate) rows: Vec<ProfileRow>,
    pub(crate) expanded_ids: BTreeSet<String>,
    pub(crate) deleting_id: Option<String>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) picker_open: bool,
    pub(crate) edit_name_input: TextEdit,
    pub(crate) edit_desc_input: TextEdit,
    pub(crate) import_share_code_input: TextEdit,
    pub(crate) import_name_input: TextEdit,
    pub(crate) import_desc_input: TextEdit,
    pub(crate) edit_modal: Option<EditProfileModal>,
    pub(crate) import_modal: Option<ImportModal>,
    pub(crate) share_modal: Option<ShareCodeModal>,
}

impl ProfilesState {
    pub(crate) fn new() -> Self {
        Self {
            supported: profiles::supported(),
            set_up: false,
            busy: false,
            active_id: String::new(),
            rows: Vec::new(),
            expanded_ids: BTreeSet::new(),
            deleting_id: None,
            banner: None,
            picker_open: false,
            edit_name_input: TextEdit::new(""),
            edit_desc_input: TextEdit::new(""),
            import_share_code_input: TextEdit::new(""),
            import_name_input: TextEdit::new(""),
            import_desc_input: TextEdit::new(""),
            edit_modal: None,
            import_modal: None,
            share_modal: None,
        }
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.edit_modal.is_some() || self.import_modal.is_some() || self.share_modal.is_some()
    }

    pub(crate) fn close_modals(&mut self) {
        self.picker_open = false;
        self.edit_modal = None;
        if let Some(m) = &self.import_modal {
            m.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.import_modal = None;
        self.share_modal = None;
    }

    pub(crate) fn active_row(&self) -> Option<&ProfileRow> {
        self.rows.iter().find(|r| r.profile.id == self.active_id)
    }

    pub(crate) fn active_name(&self) -> Option<&str> {
        self.active_row().map(|r| r.profile.name.as_str())
    }

    pub(crate) fn active_mod_count(&self) -> usize {
        self.active_row().map_or(0, |r| r.summary.total_mods)
    }

    pub(crate) fn toggle_expanded(&mut self, id: &str) {
        if !self.expanded_ids.remove(id) {
            self.expanded_ids.insert(id.to_owned());
        }
    }

    pub(crate) fn open_create_modal(&mut self) {
        self.picker_open = false;
        self.edit_name_input = TextEdit::new("");
        self.edit_desc_input = TextEdit::new("");
        self.edit_modal = Some(EditProfileModal {
            profile_id: None,
            error: None,
        });
    }

    pub(crate) fn open_edit_modal(&mut self, id: &str) {
        let Some(row) = self.rows.iter().find(|r| r.profile.id == id) else {
            return;
        };
        self.picker_open = false;
        self.edit_name_input = TextEdit::new(&row.profile.name);
        self.edit_desc_input = TextEdit::new(row.profile.description.as_deref().unwrap_or(""));
        self.edit_modal = Some(EditProfileModal {
            profile_id: Some(row.profile.id.clone()),
            error: None,
        });
    }

    pub(crate) fn open_import_modal(&mut self) {
        self.picker_open = false;
        self.import_share_code_input = TextEdit::new("");
        self.import_name_input = TextEdit::new("");
        self.import_desc_input = TextEdit::new("");
        self.import_modal = Some(ImportModal {
            tab: ImportTab::Bundle,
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
        });
    }

    pub(crate) fn open_share_modal(&mut self, id: &str, catalog: &[ModDto]) {
        let Some(row) = self.rows.iter().find(|r| r.profile.id == id) else {
            return;
        };
        let mut shareable_mods = Vec::new();
        let mut load_order = Vec::new();
        let mut excluded_names = Vec::new();

        for entry in &row.summary.mods {
            if let Some(dto) = catalog.iter().find(|c| c.id == entry.mod_id) {
                let st = if dto.is_audio { "sound" } else { "mod" };
                if !load_order.contains(&dto.remote_id) {
                    load_order.push(dto.remote_id.clone());
                }
                shareable_mods.push(SharedProfileMod {
                    remote_id: dto.remote_id.clone(),
                    submission_type: Some(st.to_owned()),
                    selected_download: None,
                    selected_downloads: None,
                    file_tree: None,
                });
            } else {
                excluded_names.push(entry.name.clone());
            }
        }

        self.picker_open = false;
        self.share_modal = Some(ShareCodeModal {
            profile_name: row.profile.name.clone(),
            shareable_mods,
            load_order,
            excluded_names,
            busy: false,
            generated_code: None,
            copied: false,
            error: None,
        });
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
        self.supported = true;
        self.set_up = true;
        self.active_id = "default".into();
        self.expanded_ids.clear();
        self.expanded_ids.insert("default".into());
        self.rows = vec![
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
                    mods: vec![
                        ProfileModEntry {
                            mod_id: "complock-hud".into(),
                            name: "HUD++".into(),
                            version: Some("6860".into()),
                            enabled: true,
                            pak_numbers: vec![1],
                            size_bytes: 4 * 1024 * 1024,
                            source_name: None,
                            is_audio: false,
                        },
                        ProfileModEntry {
                            mod_id: "mod-0".into(),
                            name: "Haze Crimson Coat".into(),
                            version: Some("2.1".into()),
                            enabled: true,
                            pak_numbers: vec![8],
                            size_bytes: 120 * 1024 * 1024,
                            source_name: None,
                            is_audio: false,
                        },
                        ProfileModEntry {
                            mod_id: "mod-4".into(),
                            name: "Lash Ringmaster Audio".into(),
                            version: Some("1.0".into()),
                            enabled: false,
                            pak_numbers: vec![12],
                            size_bytes: 60 * 1024 * 1024,
                            source_name: None,
                            is_audio: true,
                        },
                    ],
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
                    mods: vec![ProfileModEntry {
                        mod_id: "complock-hpbars".into(),
                        name: "CompLock HP Bars".into(),
                        version: Some("1.4".into()),
                        enabled: true,
                        pak_numbers: vec![2],
                        size_bytes: 6 * 1024 * 1024,
                        source_name: None,
                        is_audio: false,
                    }],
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
                    total_mods: 5,
                    enabled_mods: 4,
                    total_bytes: 410 * 1024 * 1024,
                    mods: Vec::new(),
                },
            },
        ];
    }
}

/// Host callbacks connecting profile mutations to Installed, Repair, Browse, and Launch reloads.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut ProfilesState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) api_url: fn(&S) -> String,
    pub(crate) catalog_snapshot: fn(&S) -> Arc<Vec<ModDto>>,
    pub(crate) on_switched: fn(&mut S),
    pub(crate) open_profiles_screen: fn(&mut S),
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
