//! Installed Mods manager: load order, pak slot editing, enable/disable + conflict prompts,
//! drift/update detection, local & URL installs (`rfd` + `link_target`), and file drag-and-drop.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::tok::{radius, type_};
use rune::{AppHandle, Cursor, El, ScrollSpec, SurfaceFit, TextEdit, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, Switch};
use shiv_api::{Client, DeadlockerClient, ModDto};
use shiv_app::describe;
use shiv_app::game_locator::locate_game;
use shiv_app::link_target::{self, LinkTarget};
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{release_freed_memory, spawn_worker};
use shiv_app::thumbs::PixelBuffer;
use shiv_core::addons;
use shiv_core::complock::{self, PackLoad};
use shiv_core::drift::{self, Drift, Published};
use shiv_core::game;
use shiv_core::install::{
    Inspected, InstallGuard, UpdateMatch, find_update_target, inspect, install_local_with_cancel,
    replace_local_with, uninstall_with,
};
use shiv_core::registry::{AddedSource, Registry, split_mod_id};
use shiv_core::reset::{Backup, latest_backup, restore_previous};
use shiv_core::sidecar::{self, InstalledMod, Move};
use shiv_repair::{OverlayState, overlay_state};

use crate::activity::{ActivityState, RetryTarget};
use crate::conflict::{ConflictOffer, ConflictState};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::thumbs_pool::{ThumbPixels, ThumbPool};
use crate::ui_kit::{self, KICKER, MICRO_MONO, Tone};

const MAX_BLURB_CHARS: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    CompLock,
    GameBanana,
    Registry,
    Manual,
}

#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Debug)]
pub(crate) struct RowItem {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) author: Option<String>,
    pub(crate) version: Option<String>,
    pub(crate) notes: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) thumb_url: Option<String>,
    pub(crate) nsfw: bool,
    pub(crate) enabled: bool,
    pub(crate) partly_enabled: bool,
    pub(crate) source_kind: SourceKind,
    pub(crate) source_label: String,
    pub(crate) drift: Drift,
    pub(crate) unverified: bool,
    pub(crate) can_restore: bool,
    pub(crate) managed: bool,
    pub(crate) pak_summary: String,
    pub(crate) vpks: Vec<(PathBuf, bool)>,
    pub(crate) has_update: bool,
    pub(crate) update_label: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct LocalInstallModal {
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    pub(crate) link_cancel: Option<Arc<AtomicBool>>,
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
    pub(crate) adopt: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
pub(crate) struct RestoreModal {
    pub(crate) mod_id: String,
    pub(crate) name: String,
    pub(crate) current_ver: Option<String>,
    pub(crate) backup: Backup,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveTransferBar {
    pub(crate) pct: u8,
    pub(crate) installing: bool,
}

/// Complete state for the Installed Mods screen, modals, and `DnD` file handling.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct InstalledState {
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    pub(crate) repair_stale: bool,
    pub(crate) rows: Vec<RowItem>,
    pub(crate) pak_inputs: BTreeMap<String, TextEdit>,
    pub(crate) local_source_input: TextEdit,
    pub(crate) local_name_input: TextEdit,
    pub(crate) edit_name_input: TextEdit,
    pub(crate) edit_pak_input: TextEdit,
    pub(crate) edit_notes_input: TextEdit,
    pub(crate) uninstall_confirm: Option<String>,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) transfers: BTreeMap<String, ActiveTransferBar>,
    pub(crate) local_modal: Option<LocalInstallModal>,
    pub(crate) update_file_modal: Option<UpdateFileModal>,
    pub(crate) edit_modal: Option<ModEditModal>,
    pub(crate) restore_modal: Option<RestoreModal>,
    pub(crate) batch_queue: VecDeque<String>,
    pub(crate) batch_running: bool,
    pub(crate) drag_hovering: bool,
    pub(crate) drop_queue: VecDeque<PathBuf>,
    pub(crate) show_nsfw: bool,
    pub(crate) thumbs: ThumbPool,
    pub(crate) thumb_pixels: ThumbPixels,
    raw_mods: Vec<InstalledMod>,
}

impl InstalledState {
    pub(crate) fn new(show_nsfw: bool) -> Self {
        Self {
            loading: false,
            error: None,
            repair_stale: false,
            rows: Vec::new(),
            pak_inputs: BTreeMap::new(),
            local_source_input: TextEdit::new(""),
            local_name_input: TextEdit::new(""),
            edit_name_input: TextEdit::new(""),
            edit_pak_input: TextEdit::new(""),
            edit_notes_input: TextEdit::new(""),
            uninstall_confirm: None,
            banner: None,
            transfers: BTreeMap::new(),
            local_modal: None,
            update_file_modal: None,
            edit_modal: None,
            restore_modal: None,
            batch_queue: VecDeque::new(),
            batch_running: false,
            drag_hovering: false,
            drop_queue: VecDeque::new(),
            show_nsfw,
            thumbs: ThumbPool::new(),
            thumb_pixels: ThumbPixels::new(64),
            raw_mods: Vec::new(),
        }
    }

    pub(crate) fn open_local_modal(&mut self, source: &str, name: &str) {
        source.clone_into(&mut self.local_source_input.text);
        name.clone_into(&mut self.local_name_input.text);
        self.local_modal = Some(LocalInstallModal::default());
    }

    pub(crate) fn open_edit_modal(&mut self, item: &RowItem) {
        item.name.clone_into(&mut self.edit_name_input.text);
        self.edit_pak_input.text.clear();
        item.notes
            .as_deref()
            .unwrap_or("")
            .clone_into(&mut self.edit_notes_input.text);
        self.edit_modal = Some(ModEditModal {
            mod_id: item.id.clone(),
            adopt: !item.managed,
            error: None,
        });
    }

    pub(crate) fn has_modal(&self) -> bool {
        self.local_modal.is_some()
            || self.update_file_modal.is_some()
            || self.edit_modal.is_some()
            || self.restore_modal.is_some()
    }

    pub(crate) fn drain_completed(&mut self) -> bool {
        let items = self.thumbs.drain_completed();
        if items.is_empty() {
            return false;
        }
        for (url, img, blurred) in items {
            self.thumb_pixels.insert_with_blur(
                url,
                img.width(),
                img.height(),
                img.rgba().to_vec(),
                blurred.as_ref(),
            );
        }
        true
    }

    pub(crate) fn updatable_ids(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| r.has_update)
            .map(|r| r.id.clone())
            .collect()
    }

    pub(crate) fn seed_showcase(&mut self) {
        self.loading = false;
        self.error = None;
        self.repair_stale = false;
        self.rows = vec![
            RowItem {
                id: "complock-hud".into(),
                name: "HUD++".into(),
                author: Some("HoppCX & jcStani".into()),
                version: Some("6860".into()),
                notes: Some("Cumulative damage variant".into()),
                description: None,
                thumb_url: None,
                nsfw: false,
                enabled: true,
                partly_enabled: false,
                source_kind: SourceKind::CompLock,
                source_label: "CompLock".into(),
                drift: Drift::Pristine,
                unverified: false,
                can_restore: false,
                managed: true,
                pak_summary: "pak01".into(),
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
            },
            RowItem {
                id: "mod-0".into(),
                name: "Haze Crimson Coat".into(),
                author: Some("creator_0".into()),
                version: Some("2026-11-28".into()),
                notes: None,
                description: Some("High-contrast crimson trenchcoat texture overhaul for Haze calibrated for clarity.".into()),
                thumb_url: None,
                nsfw: false,
                enabled: true,
                partly_enabled: false,
                source_kind: SourceKind::GameBanana,
                source_label: "GameBanana".into(),
                drift: Drift::UpdateAvailable,
                unverified: false,
                can_restore: true,
                managed: true,
                pak_summary: "pak08".into(),
                vpks: Vec::new(),
                has_update: true,
                update_label: Some("2026-12-01".into()),
            },
            RowItem {
                id: "local-custom".into(),
                name: "Custom Menu Music".into(),
                author: None,
                version: None,
                notes: Some("Installed from local archive".into()),
                description: None,
                thumb_url: None,
                nsfw: false,
                enabled: false,
                partly_enabled: false,
                source_kind: SourceKind::Manual,
                source_label: "Manual".into(),
                drift: Drift::Pristine,
                unverified: false,
                can_restore: false,
                managed: true,
                pak_summary: "pak09".into(),
                vpks: Vec::new(),
                has_update: false,
                update_label: None,
            },
        ];
        self.pak_inputs.clear();
        self.pak_inputs
            .insert("complock-hud".into(), TextEdit::new("1"));
        self.pak_inputs.insert("mod-0".into(), TextEdit::new("2"));
        self.pak_inputs
            .insert("local-custom".into(), TextEdit::new("3"));
    }
}

type OpenLocalDetailFn<S> = fn(&mut S, String, Vec<(PathBuf, bool)>, Option<String>);

/// Host hooks wiring Installed actions to Catalog/Browse, Activity, Conflict, CompLock, and Launch.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut InstalledState,
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) pack_store: fn(&S) -> Arc<PackStore>,
    pub(crate) catalog_snapshot: fn(&S) -> Vec<ModDto>,
    pub(crate) open_browse_mod: fn(&mut S, &str),
    pub(crate) open_local_detail: OpenLocalDetailFn<S>,
    pub(crate) open_gb_link: fn(&mut S, bool, String),
    pub(crate) open_repair: fn(&mut S),
    pub(crate) update_browse_mod: fn(&mut S, String),
    pub(crate) on_mods_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn reload<S: 'static>(s: &mut S, refresh_pack: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let pack_store = (hooks.pack_store)(s);
    let pack = pack_store.current();
    let st = write(s);
    if st.loading {
        return;
    }
    st.loading = true;
    st.error = None;

    if refresh_pack {
        let cb_handle = handle.clone();
        PackStore::refresh_if_due(&pack_store, move || {
            cb_handle.update(move |app, _| {
                reload(app, false, hooks);
            });
        });
    }

    spawn_worker(
        "shiv-rune-installed-load",
        move || -> Result<(Vec<InstalledMod>, Vec<RowItem>, bool), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let grouped = sidecar::group(&paths.addons);
            let reg_sources = Registry::load(&paths)
                .map(|r| r.sources().to_vec())
                .unwrap_or_default();
            let stale = overlay_state(&paths) == OverlayState::Stale;

            let mut rows = Vec::with_capacity(grouped.len());
            for (idx, m) in grouped.iter().enumerate() {
                let row_item = build_row_item(m, idx, &paths.addons, &catalog, &reg_sources, &pack);
                rows.push(row_item);
            }
            Ok((grouped, rows, stale))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                st.loading = false;
                match res {
                    Ok(Ok((raw, rows, stale))) => {
                        st.repair_stale = stale;
                        st.pak_inputs.clear();
                        for (idx, r) in rows.iter().enumerate() {
                            st.pak_inputs
                                .insert(r.id.clone(), TextEdit::new(format!("{}", idx + 1)));
                        }
                        st.raw_mods = raw;
                        st.rows = rows;
                    }
                    Ok(Err(err)) | Err(err) => st.error = Some(err),
                }
            });
        },
    );
}

fn inspect_complock_facts(
    m: &InstalledMod,
    sc: Option<&sidecar::Sidecar>,
) -> (Option<String>, Option<complock::BuilderPak>) {
    let mut complock_title = None;
    let mut builder_pak = None;
    for v in &m.vpks {
        let info = complock::inspect_vpk(&v.file, sc);
        if complock_title.is_none()
            && let Some(ident) = info.identity
        {
            complock_title = Some(ident.title);
        }
        if builder_pak.is_none() && info.builder_pak.is_some() {
            builder_pak = info.builder_pak;
        }
        if complock_title.is_some() && builder_pak.is_some() {
            break;
        }
    }
    (complock_title, builder_pak)
}

fn build_row_item(
    m: &InstalledMod,
    _idx: usize,
    addons_dir: &Path,
    catalog: &[ModDto],
    reg_sources: &[AddedSource],
    pack: &PackLoad,
) -> RowItem {
    let sc = m.sidecar.as_ref();
    let id = sc.map_or_else(
        || {
            m.vpks
                .first()
                .and_then(|v| v.file.file_name())
                .and_then(|n| n.to_str())
                .map_or_else(|| "unmanaged".to_owned(), |n| format!("file:{n}"))
        },
        |s| s.mod_id.clone(),
    );
    let (complock_title, builder_pak) = inspect_complock_facts(m, sc);
    let is_complock_vpk = complock_title.is_some() || builder_pak.is_some();

    let name = sc.map_or_else(
        || {
            builder_pak
                .map(|b| b.display_name().to_owned())
                .or_else(|| complock_title.clone())
                .unwrap_or_else(|| {
                    m.vpks
                        .first()
                        .and_then(|v| v.file.file_stem())
                        .and_then(|n| n.to_str())
                        .unwrap_or("Unmanaged VPK")
                        .to_owned()
                })
        },
        |s| s.name.clone(),
    );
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
    let description = cat_match
        .and_then(|c| c.description.as_deref())
        .map(describe::to_plain_text)
        .map(|plain| plain.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|s| !s.is_empty());
    let pak_nums: Vec<String> = m
        .vpks
        .iter()
        .filter_map(|v| v.pak.map(|n| format!("pak{n:02}")))
        .collect();
    let pak_summary = if pak_nums.is_empty() {
        format!("{} file(s)", m.vpks.len())
    } else {
        pak_nums.join(", ")
    };

    let enabled_cnt = m.vpks.iter().filter(|v| v.enabled).count();
    let partly_enabled = enabled_cnt > 0 && enabled_cnt < m.vpks.len();
    let can_restore = sc.is_some() && latest_backup(addons_dir, &id).is_some();

    RowItem {
        id,
        name,
        author: cat_match.and_then(|c| c.author.clone()),
        version: sc.and_then(|s| s.version_label.clone().or_else(|| s.version.clone())),
        notes: sc.and_then(|s| s.notes.clone()),
        description,
        thumb_url: sc
            .and_then(|s| s.thumbnail_url.clone())
            .or_else(|| cat_match.and_then(|c| c.thumbnail_url.clone())),
        nsfw: sc
            .and_then(|s| s.nsfw)
            .or_else(|| cat_match.map(|c| c.is_nsfw))
            .unwrap_or(false),
        enabled: m.is_enabled(),
        partly_enabled,
        source_kind,
        source_label,
        drift: drift_state,
        unverified: sc.is_some_and(|s| s.unverified == Some(true)),
        can_restore,
        managed: sc.is_some(),
        pak_summary,
        vpks: m.vpks.iter().map(|v| (v.file.clone(), v.enabled)).collect(),
        has_update,
        update_label,
    }
}

fn published_for_mod(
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

fn classify_source(
    sc: Option<&sidecar::Sidecar>,
    reg_sources: &[AddedSource],
    is_complock_vpk: bool,
) -> (SourceKind, String) {
    let Some(s) = sc else {
        return if is_complock_vpk {
            (SourceKind::CompLock, "CompLock".into())
        } else {
            (SourceKind::Manual, "Manual".into())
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
            (SourceKind::Manual, "Manual".into())
        };
    }
    (SourceKind::GameBanana, "GameBanana".into())
}

fn compute_update_info(
    sc: Option<&sidecar::Sidecar>,
    cat_match: Option<&ModDto>,
    published: Option<&Published>,
    drift_state: Drift,
) -> (bool, Option<String>) {
    if published.is_some() && drift_state == Drift::UpdateAvailable {
        return (true, Some("New build".into()));
    }
    if let (Some(s), Some(dto)) = (sc, cat_match)
        && let (Some(inst_v), Some(cat_v)) = (s.version.as_deref(), dto.version())
        && cat_v != inst_v
    {
        return (true, Some(cat_v.to_owned()));
    }
    (false, None)
}

pub(crate) fn toggle_mod<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_conf = hooks.write_conflict;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let catalog = (hooks.catalog_snapshot)(s);
    let st = write(s);
    let Some(row_item) = st.rows.iter().find(|r| r.id == mod_id).cloned() else {
        return;
    };
    let target_enable = !row_item.enabled;
    let idx = st.rows.iter().position(|r| r.id == mod_id);
    let raw_match = idx.and_then(|i| st.raw_mods.get(i).cloned());
    let Some(installed) = raw_match else {
        return;
    };

    if target_enable && row_item.managed {
        let conflicting = sidecar::conflicts_with(&st.raw_mods, &mod_id, |mid| {
            catalog
                .iter()
                .find(|c| c.id == mid)
                .map(|c| (c.hero.clone(), c.category.clone()))
        });
        if !conflicting.is_empty() {
            write_conf(s).queue_offer(ConflictOffer {
                new_id: mod_id,
                new_name: row_item.name,
                enable_id: Some(
                    installed
                        .sidecar
                        .as_ref()
                        .map_or_else(String::new, |s| s.mod_id.clone()),
                ),
                conflicts: conflicting,
            });
            return;
        }
    }

    let on_changed = hooks.on_mods_changed;
    spawn_worker(
        "shiv-rune-mod-toggle",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err("Close Deadlock before enabling or disabling mods.".into());
            }
            for vpk in &installed.vpks {
                addons::set_enabled(vpk, target_enable).map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| {
                if let Ok(Err(err)) | Err(err) = res {
                    write(app).banner = Some((Tone::Danger, err));
                }
                on_changed(app);
                reload(app, false, hooks);
            });
        },
    );
}

pub(crate) fn move_order<S: 'static>(s: &mut S, mod_id: &str, mv: Move, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(idx) = st.rows.iter().position(|r| r.id == mod_id) else {
        return;
    };
    let raw_mods = st.raw_mods.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-mod-move",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if game::running_at(&paths.root) {
                return Err("Close Deadlock before changing load order.".into());
            }
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            sidecar::move_mod(&paths.addons, &raw_mods, idx, mv, guard.permit())
                .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                if let Ok(Err(err)) | Err(err) = res {
                    write(app).banner = Some((Tone::Danger, err));
                }
                on_changed(app);
                reload(app, false, hooks);
            });
        },
    );
}

fn submit_pak_slot<S: 'static>(s: &mut S, mod_id: &str, hooks: Hooks<S>) {
    let write = hooks.write;
    let raw = write(s)
        .pak_inputs
        .get(mod_id)
        .map(|e| e.text.clone())
        .unwrap_or_default();
    if let Ok(pos) = raw.trim().parse::<usize>()
        && pos > 0
    {
        move_order(s, mod_id, Move::To(pos - 1), hooks);
    }
}

fn confirm_uninstall<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(idx) = st.rows.iter().position(|r| r.id == mod_id) else {
        return;
    };
    let Some(raw_mod) = st.raw_mods.get(idx).cloned() else {
        return;
    };
    let title = st.rows[idx].name.clone();
    let src = st.rows[idx].source_label.clone();
    st.uninstall_confirm = None;
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-uninstall",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            uninstall_with(&raw_mod, || game::running_at(&paths.root), guard.permit())
                .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                match res {
                    Ok(Ok(())) => {
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::Removed,
                            title,
                            "Uninstalled mod files cleanly.".to_owned(),
                            None,
                            None,
                            Some(src),
                            Some(mod_id),
                            None,
                        );
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => write(app).banner = Some((Tone::Danger, err)),
                }
                reload(app, false, hooks);
            });
        },
    );
}

fn open_restore_modal<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(row_item) = write(s).rows.iter().find(|r| r.id == mod_id).cloned() else {
        return;
    };
    spawn_worker(
        "shiv-rune-backup-peek",
        move || -> Option<Backup> {
            let paths = locate_game().ok()?;
            latest_backup(&paths.addons, &mod_id)
        },
        move |backup| {
            handle.update(move |app, _| {
                if let Ok(Some(bk)) = backup {
                    write(app).restore_modal = Some(RestoreModal {
                        mod_id: row_item.id,
                        name: row_item.name,
                        current_ver: row_item.version,
                        backup: bk,
                    });
                } else {
                    write(app).banner = Some((Tone::Warn, "Backup no longer available.".into()));
                }
            });
        },
    );
}

fn run_restore<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).restore_modal = None;
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-restore",
        move || -> Result<String, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let sc = restore_previous(
                &paths,
                &mod_id,
                || game::running_at(&paths.root),
                guard.permit(),
            )
            .map_err(|e| e.to_string())?;
            Ok(sc.name)
        },
        move |res| {
            handle.update(move |app, _| {
                match res {
                    Ok(Ok(name)) => {
                        write(app).banner =
                            Some((Tone::Ok, format!("Restored previous \"{name}\".")));
                        write_act(app).record_entry(
                            shiv_core::activity::ActivityKind::Restored,
                            name,
                            "Restored previous local backup.".to_owned(),
                            None,
                            None,
                            None,
                            None,
                            None,
                        );
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => write(app).banner = Some((Tone::Danger, err)),
                }
                reload(app, false, hooks);
            });
        },
    );
}

fn run_edit_save<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(modal) = st.edit_modal.clone() else {
        return;
    };
    let new_name = st.edit_name_input.text.trim().to_owned();
    let new_notes = (!st.edit_notes_input.text.trim().is_empty())
        .then(|| st.edit_notes_input.text.trim().to_owned());
    let pak_num = parse_pak_input(&st.edit_pak_input.text);
    let raw_idx = st.rows.iter().position(|r| r.id == modal.mod_id);
    let raw_mod = raw_idx.and_then(|i| st.raw_mods.get(i).cloned());
    let raw_all = st.raw_mods.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-edit-mod",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let sc = if modal.adopt {
                let target = raw_mod.ok_or_else(|| "Mod missing.".to_owned())?;
                sidecar::adopt(&paths.addons, &target, &new_name, new_notes)
                    .map_err(|e| e.to_string())?
            } else {
                sidecar::edit(&paths.addons, &modal.mod_id, &new_name, new_notes)
                    .map_err(|e| e.to_string())?
            };
            if let Some(slot) = pak_num
                && let Some(idx) = raw_idx
            {
                let mut mods = raw_all;
                if mods[idx].sidecar.is_none() {
                    mods[idx].sidecar = Some(sc);
                }
                let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
                sidecar::set_pak(&paths.addons, &mods, idx, slot, guard.permit())
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(())) => {
                    write(app).edit_modal = None;
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = &mut write(app).edit_modal {
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

fn parse_pak_input(raw: &str) -> Option<u32> {
    let t = raw.trim().trim_start_matches("pak").trim_start_matches('0');
    if t.is_empty() {
        return None;
    }
    t.parse::<u32>().ok().filter(|&n| (1..=99).contains(&n))
}

fn browse_local_file<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    spawn_worker(
        "shiv-rune-pick-mod",
        || {
            rfd::FileDialog::new()
                .add_filter("Mod archive or VPK", &["vpk", "zip", "rar", "7z"])
                .pick_file()
        },
        move |picked| {
            if let Ok(Some(path)) = picked {
                handle.update(move |app, _| {
                    let st = write(app);
                    st.local_source_input.text = path.display().to_string();
                    if let Some(modal) = &mut st.local_modal {
                        modal.error = None;
                    }
                });
            }
        },
    );
}

fn submit_url_install<S: 'static>(
    _s: &mut S,
    url: String,
    custom_name: String,
    key: String,
    cancel: Arc<AtomicBool>,
    handle: AppHandle<S>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let ui_h = handle.clone();
    let done_key = key.clone();
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-url-install",
        move || -> Result<sidecar::Sidecar, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
            let fname = url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("mod.zip");
            let dest = tempdir.path().join(fname);
            let h = handle.clone();
            let tk = key;
            Client::new("https://gamebanana.com")
                .fetch_cancellable(
                    &url,
                    &dest,
                    &cancel,
                    move |done, total| {
                        let tk2 = tk.clone();
                        h.update(move |app, _| {
                            write_act(app).update_progress(&tk2, done, total);
                        });
                    },
                    None,
                )
                .map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            install_local_with_cancel(
                &dest,
                &custom_name,
                &paths,
                || game::running_at(&paths.root),
                &cancel,
                guard.permit(),
            )
            .map_err(|e| e.to_string())
        },
        move |res| {
            ui_h.update(move |app, _| match res {
                Ok(Ok(sc)) => {
                    write(app).local_modal = None;
                    write_act(app).finish_transfer_ok(
                        &done_key,
                        shiv_core::activity::ActivityKind::Installed,
                        format!("Installed {}", sc.name),
                        None,
                        None,
                        Some(sc.mod_id),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    let cancelled = err == "Cancelled";
                    write_act(app).finish_transfer_failed(&done_key, cancelled, err.clone());
                    if let Some(m) = &mut write(app).local_modal {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

fn submit_file_install<S: 'static>(
    raw: &str,
    custom_name: String,
    handle: AppHandle<S>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let on_changed = hooks.on_mods_changed;
    let resolved_path = expand_local_path(raw);

    spawn_worker(
        "shiv-rune-local-install",
        move || -> Result<sidecar::Sidecar, String> {
            let resolved_name = if custom_name.trim().is_empty() {
                complock::detect_builder_pak(&resolved_path, None)
                    .map(|b| b.display_name().to_owned())
                    .unwrap_or(custom_name)
            } else {
                custom_name
            };
            let paths = locate_game().map_err(|e| e.to_string())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            let cancel = AtomicBool::new(false);
            install_local_with_cancel(
                &resolved_path,
                &resolved_name,
                &paths,
                || game::running_at(&paths.root),
                &cancel,
                guard.permit(),
            )
            .map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(sc)) => {
                    write(app).local_modal = None;
                    write(app).banner = Some((Tone::Ok, format!("Installed \"{}\".", sc.name)));
                    write_act(app).record_entry(
                        shiv_core::activity::ActivityKind::Installed,
                        sc.name,
                        "Installed from local file.".to_owned(),
                        None,
                        None,
                        Some("Manual".into()),
                        Some(sc.mod_id),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = &mut write(app).local_modal {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

fn submit_local_install<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let raw = st.local_source_input.text.trim().to_owned();
    let custom_name = st.local_name_input.text.trim().to_owned();
    let Some(modal) = &mut st.local_modal else {
        return;
    };
    if modal.busy {
        return;
    }
    if raw.is_empty() {
        modal.error = Some("Choose a file path or paste a mod link.".into());
        return;
    }

    match link_target::classify(&raw) {
        Ok(Some(LinkTarget::GameBananaPage { audio, remote_id })) => {
            st.local_modal = None;
            (hooks.open_gb_link)(s, audio, remote_id);
            return;
        }
        Ok(Some(LinkTarget::DeadlockerPage { slug })) => {
            modal.busy = true;
            modal.error = None;
            let open_gb = hooks.open_gb_link;
            spawn_worker(
                "shiv-rune-deadlocker",
                move || {
                    let url = DeadlockerClient::default()
                        .mod_link(&slug)
                        .map_err(|e| e.to_string())?;
                    link_target::classify(&url)?.ok_or_else(|| "Unrecognized mod link.".to_owned())
                },
                move |res| {
                    handle.update(move |app, _| match res {
                        Ok(Ok(LinkTarget::GameBananaPage { audio, remote_id })) => {
                            write(app).local_modal = None;
                            open_gb(app, audio, remote_id);
                        }
                        Ok(Ok(_)) => {
                            if let Some(m) = &mut write(app).local_modal {
                                m.busy = false;
                                m.error = Some("Unsupported target link.".into());
                            }
                        }
                        Ok(Err(err)) | Err(err) => {
                            if let Some(m) = &mut write(app).local_modal {
                                m.busy = false;
                                m.error = Some(err);
                            }
                        }
                    });
                },
            );
            return;
        }
        Ok(Some(
            LinkTarget::Download { url }
            | LinkTarget::ManagerInstall {
                archive_url: url, ..
            },
        )) => {
            let cancel = Arc::new(AtomicBool::new(false));
            modal.busy = true;
            modal.error = None;
            modal.link_cancel = Some(Arc::clone(&cancel));
            let key = format!("link-{}", raw.len());
            let title = if custom_name.is_empty() {
                url.rsplit('/')
                    .next()
                    .unwrap_or("Downloaded mod")
                    .to_owned()
            } else {
                custom_name.clone()
            };
            write_act(s).start_transfer(
                key.clone(),
                title,
                "Downloading",
                Some("Link".into()),
                RetryTarget::Link,
            );
            submit_url_install(s, url, custom_name, key, cancel, handle, hooks);
            return;
        }
        Ok(None) => {}
        Err(err) => {
            modal.error = Some(err);
            return;
        }
    }

    modal.busy = true;
    modal.error = None;
    submit_file_install(&raw, custom_name, handle, hooks);
}

fn expand_local_path(raw: &str) -> PathBuf {
    let mut trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
    {
        trimmed = inner.trim();
    }
    let trimmed = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

/// Handles dropped files cleanly via `install::inspect` + `find_update_target`.
pub(crate) fn enqueue_dropped_files<S: 'static>(s: &mut S, paths: &[PathBuf], hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    st.drag_hovering = false;
    for p in paths {
        st.drop_queue.push_back(p.clone());
    }
    process_next_drop(s, hooks);
}

pub(crate) fn process_next_drop<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).has_modal() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(file) = st.drop_queue.pop_front() else {
        return;
    };
    let raw_mods = st.raw_mods.clone();

    spawn_worker(
        "shiv-rune-inspect-drop",
        move || -> Result<(PathBuf, Inspected, Option<UpdateMatch>), String> {
            let gp = locate_game().map_err(|e| e.to_string())?;
            let insp = inspect(&file, &gp).map_err(|e| e.to_string())?;
            let matched = find_update_target(&raw_mods, &insp);
            Ok((file, insp, matched))
        },
        move |res| {
            handle.update(move |app, _| {
                let st = write(app);
                match res {
                    Ok(Ok((file, insp, Some(um)))) => {
                        if let Some(target_row) = st.rows.get(um.index).cloned() {
                            st.update_file_modal = Some(UpdateFileModal {
                                file,
                                target_id: target_row.id,
                                target_name: target_row.name,
                                reason: format!("{:?}", um.reason),
                                allow_new: true,
                                busy: false,
                                error: None,
                            });
                            return;
                        }
                        st.open_local_modal(&file.display().to_string(), &insp.name);
                    }
                    Ok(Ok((file, insp, None))) => {
                        st.open_local_modal(&file.display().to_string(), &insp.name);
                    }
                    Ok(Err(err)) | Err(err) => {
                        st.banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

fn run_replace_local<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    let Some(modal) = st.update_file_modal.as_mut() else {
        return;
    };
    if modal.busy {
        return;
    }
    let file = modal.file.clone();
    let tid = modal.target_id.clone();
    let tname = modal.target_name.clone();
    modal.busy = true;
    modal.error = None;
    let raw_target = st
        .rows
        .iter()
        .position(|r| r.id == tid)
        .and_then(|i| st.raw_mods.get(i).cloned());
    let on_changed = hooks.on_mods_changed;

    spawn_worker(
        "shiv-rune-replace-local",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            let target = raw_target.ok_or_else(|| "Target mod missing.".to_owned())?;
            let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
            replace_local_with(
                &file,
                &target,
                &paths,
                || game::running_at(&paths.root),
                guard.permit(),
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| match res {
                Ok(Ok(())) => {
                    write(app).update_file_modal = None;
                    write(app).banner = Some((Tone::Ok, format!("Updated \"{tname}\" from file.")));
                    write_act(app).record_entry(
                        shiv_core::activity::ActivityKind::Replaced,
                        tname,
                        "Replaced local VPK cleanly.".to_owned(),
                        None,
                        None,
                        Some("Manual".into()),
                        Some(tid),
                        None,
                    );
                    on_changed(app);
                    reload(app, false, hooks);
                    process_next_drop(app, hooks);
                }
                Ok(Err(err)) | Err(err) => {
                    if let Some(m) = &mut write(app).update_file_modal {
                        m.busy = false;
                        m.error = Some(err);
                    }
                }
            });
        },
    );
}

pub(crate) fn run_update_all<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let ids = write(s).updatable_ids();
    let st = write(s);
    if ids.is_empty() || st.batch_running {
        return;
    }
    st.batch_queue = ids.into_iter().collect();
    st.batch_running = true;
    pump_batch_queue(s, hooks);
}

pub(crate) fn pump_batch_queue<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    if !st.batch_running {
        return;
    }
    if let Some(next_id) = st.batch_queue.pop_front() {
        (hooks.update_browse_mod)(s, next_id);
    } else {
        st.batch_running = false;
    }
}

fn installed_header_actions<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let updatable = state.updatable_ids().len();
    let mut actions = row().gap(8.0).center_y();
    if updatable > 0 {
        let mut all_btn = Button::new(format!("Update all ({updatable})"))
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| run_update_all(s, hooks));
        if game_running || state.batch_running {
            all_btn = all_btn.state(rune_kit::State::Disabled);
        }
        actions = actions.child(el().key("inst-update-all").child(all_btn.build(kit)));
    }
    actions
        .child(
            el().key("inst-check-updates").child(
                Button::new("Check for updates")
                    .icon(&icons::REFRESH)
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| reload(s, true, hooks))
                    .build(kit),
            ),
        )
        .child({
            let mut add_btn = Button::new("Install a mod")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).open_local_modal("", ""));
            if game_running {
                add_btn = add_btn.state(rune_kit::State::Disabled);
            }
            el().key("inst-add-mod").child(add_btn.build(kit))
        })
}

pub(crate) fn view<S: 'static>(
    state: &InstalledState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_repair = hooks.open_repair;
    let actions = installed_header_actions(state, game_running, kit, hooks);

    let sub = format!("{} mod(s) in citadel/addons", state.rows.len());
    let mut page = col()
        .key("installed-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(ui_kit::page_header(
            i18n::installed_title(),
            Some(&sub),
            p,
            actions,
        ));

    if game_running {
        page = page.child(ui_kit::banner::<S>(
            "inst-running",
            Tone::Warn,
            "Deadlock is running \u{2014} load order, enable toggles, and uninstalls are locked.",
            None,
            None,
            None,
            p,
            kit,
        ));
    }
    if state.repair_stale {
        page = page.child(ui_kit::banner(
            "inst-repair-stale",
            Tone::Warn,
            "Repair overlay is out of date.",
            Some("Your installed mods changed since the repair VPK was last built.".into()),
            Some(("Open Repair", Box::new(move |s: &mut S| open_repair(s)))),
            None,
            p,
            kit,
        ));
    }
    if let Some((tone, msg)) = &state.banner {
        page = page.child(ui_kit::banner(
            "inst-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).banner = None)),
            p,
            kit,
        ));
    }
    if let Some(err) = state.error.as_deref() {
        page = page.child(ui_kit::banner(
            "inst-error",
            Tone::Danger,
            "Could not list installed mods",
            Some(err.to_owned()),
            Some((
                i18n::retry(),
                Box::new(move |s: &mut S| reload(s, false, hooks)),
            )),
            None,
            p,
            kit,
        ));
    }

    let list_el = if state.loading && state.rows.is_empty() {
        el().w_full().grow(1.0).center().child(
            text("Loading installed mods...")
                .font(type_::BODY)
                .color(p.text_muted),
        )
    } else if state.rows.is_empty() {
        el().w_full().grow(1.0).center().child(
            text("No mods installed yet. Browse the catalog or drop a VPK/archive here.")
                .font(type_::BODY)
                .color(p.text_muted),
        )
    } else {
        let mut col_list = col().w_full().gap(10.0).pr(6.0);
        for (idx, item) in state.rows.iter().enumerate() {
            col_list = col_list.child(mod_card(state, item, idx, game_running, p, kit, hooks));
        }
        col()
            .key("installed-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .child(col_list)
    };

    let _ = release_freed_memory;
    page.child(list_el)
}

fn build_title_row(item: &RowItem, p: &Palette) -> El {
    let source_pill = match item.source_kind {
        SourceKind::CompLock => ui_kit::pill(
            &item.source_label,
            p.accent_soft,
            p.accent.alpha(0.45),
            p.accent,
        ),
        SourceKind::GameBanana => ui_kit::pill(&item.source_label, p.pill, p.border, p.text_muted),
        SourceKind::Registry => ui_kit::pill(&item.source_label, p.ok_soft, p.ok.alpha(0.45), p.ok),
        SourceKind::Manual => ui_kit::pill(&item.source_label, p.pill, p.border, p.text_subtle),
    };

    let mut title_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(
            text(item.name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(if item.enabled { p.text } else { p.text_muted })
                .shrink()
                .truncate(),
        )
        .child(source_pill);
    if item.nsfw {
        title_row = title_row.child(ui_kit::pill(
            "NSFW",
            p.danger_soft,
            p.danger.alpha(0.5),
            p.danger,
        ));
    }
    if item.unverified {
        title_row = title_row.child(ui_kit::pill(
            "Unverified",
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        ));
    }
    match item.drift {
        Drift::Modified => title_row.child(ui_kit::pill(
            "Modified",
            p.warn_soft,
            p.warn.alpha(0.45),
            p.warn,
        )),
        Drift::UpdateAvailable => title_row.child(ui_kit::pill(
            "Update available",
            p.ok_soft,
            p.ok.alpha(0.45),
            p.ok,
        )),
        Drift::Retired => title_row.child(ui_kit::pill(
            "Retired",
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        )),
        Drift::Pristine | Drift::Untracked => title_row,
    }
}

fn mod_card<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let id = item.id.clone();
    let thumb = build_thumb_slot(state, item, p);
    let slot_controls = build_slot_controls(state, item, idx, game_running, p, kit, hooks);
    let title_row = build_title_row(item, p);

    let blurb = item
        .notes
        .clone()
        .filter(|n| !n.trim().is_empty())
        .or_else(|| item.description.clone())
        .unwrap_or_else(|| {
            let mut parts = Vec::new();
            if let Some(a) = &item.author {
                parts.push(a.clone());
            }
            if let Some(v) = &item.version {
                parts.push(v.clone());
            }
            if item.partly_enabled {
                parts.push("Partly enabled".into());
            }
            parts.push(item.pak_summary.clone());
            parts.join("  \u{b7}  ")
        });
    let clipped_blurb: String = blurb.chars().take(MAX_BLURB_CHARS).collect();

    let open_id = item.id.clone();
    let open_name = item.name.clone();
    let open_vpks = item.vpks.clone();
    let open_ver = item.version.clone();
    let open_kind = item.source_kind;
    let open_browse = hooks.open_browse_mod;
    let open_local = hooks.open_local_detail;

    let info_col = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(5.0)
        .cursor(Cursor::Pointer)
        .child(title_row)
        .child(
            text(clipped_blurb)
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .truncate(),
        )
        .on_press(move |s: &mut S| {
            if matches!(open_kind, SourceKind::GameBanana | SourceKind::Registry) {
                open_browse(s, &open_id);
            } else {
                open_local(s, open_name.clone(), open_vpks.clone(), open_ver.clone());
            }
        });

    let actions = build_card_actions(state, item, game_running, p, kit, hooks);

    let toggle_id = id.clone();
    let mut toggle = Switch::new(item.enabled)
        .label(format!("Enable {}", item.name))
        .hide_label()
        .on_toggle(move |s: &mut S| toggle_mod(s, toggle_id.clone(), hooks));
    if game_running {
        toggle = toggle.state(rune_kit::State::Disabled);
    }

    row()
        .key(format!("inst-row-{id}"))
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .center_y()
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .hover_fill(p.surface_raised)
        .child(slot_controls)
        .child(el().key(format!("inst-sw-{id}")).child(toggle.build(kit)))
        .child(thumb)
        .child(info_col)
        .child(actions)
}

fn build_thumb_slot(state: &InstalledState, item: &RowItem, p: &Palette) -> El {
    let obscure = item.nsfw && !state.show_nsfw;
    let mut box_el = el()
        .size(96.0, 54.0)
        .clip_rounded(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .center();
    if let Some(url) = item.thumb_url.as_deref().filter(|u| !u.is_empty()) {
        if let Some(px) = state.thumb_pixels.get_display(url, obscure) {
            box_el = box_el.pixels_fit(px, SurfaceFit::Fill);
        } else {
            state.thumbs.request_with_blur(url, obscure);
            box_el = box_el.child(icon(&icons::CUBE, 18.0).color(p.text_subtle));
        }
    } else {
        box_el = box_el.child(icon(&icons::CUBE, 18.0).color(p.text_subtle));
    }
    box_el
}

fn build_slot_controls<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    idx: usize,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id_sub = item.id.clone();
    let id_ed = item.id.clone();
    let id_up = item.id.clone();
    let id_dn = item.id.clone();
    let fallback_edit = TextEdit::new(format!("{}", idx + 1));
    let edit_ref = state.pak_inputs.get(&item.id).unwrap_or(&fallback_edit);

    let slot_input = el().w(44.0).child(
        ui_kit::InputSpec::new("slot-in", edit_ref, "#", move |s: &mut S| {
            write(s)
                .pak_inputs
                .entry(id_ed.clone())
                .or_insert_with(|| TextEdit::new(""))
        })
        .height(28.0)
        .read_only(game_running)
        .on_submit(move |s: &mut S, _| submit_pak_slot(s, &id_sub, hooks))
        .build(p, kit),
    );

    row().gap(4.0).center_y().child(slot_input).child(
        col()
            .gap(2.0)
            .child(
                el().size(20.0, 14.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(3.0)
                    .hover_fill(p.pill_hover)
                    .child(icon(&icons::ARROW_UP, 10.0).color(p.text_muted))
                    .on_press(move |s: &mut S| {
                        if !game_running {
                            move_order(s, &id_up, Move::Up, hooks);
                        }
                    }),
            )
            .child(
                el().size(20.0, 14.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(3.0)
                    .hover_fill(p.pill_hover)
                    .child(icon(&icons::ARROW_DOWN, 10.0).color(p.text_muted))
                    .on_press(move |s: &mut S| {
                        if !game_running {
                            move_order(s, &id_dn, Move::Down, hooks);
                        }
                    }),
            ),
    )
}

fn build_card_actions<S: 'static>(
    state: &InstalledState,
    item: &RowItem,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let id = item.id.clone();

    if let Some(tr) = state.transfers.get(&id) {
        return col()
            .w(160.0)
            .gap(4.0)
            .child(
                text(if tr.installing {
                    "Installing...".to_owned()
                } else {
                    format!("Downloading {}%", tr.pct)
                })
                .font(MICRO_MONO)
                .color(p.accent),
            )
            .child(
                Progress::new((!tr.installing).then_some(f32::from(tr.pct) / 100.0)).build(kit),
            );
    }

    if state.uninstall_confirm.as_deref() == Some(id.as_str()) {
        let keep_cb = write;
        let del_id = id.clone();
        return row()
            .gap(6.0)
            .center_y()
            .child(text("Delete files?").font(type_::LABEL).color(p.danger))
            .child(
                Button::new("Keep")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| keep_cb(s).uninstall_confirm = None)
                    .build(kit),
            )
            .child(
                Button::new("Delete")
                    .variant(ButtonVariant::Danger)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| confirm_uninstall(s, del_id.clone(), hooks))
                    .build(kit),
            );
    }

    let mut r = row().gap(6.0).center_y();
    if item.has_update {
        let upd_id = id.clone();
        let upd_cb = hooks.update_browse_mod;
        let mut ubtn = Button::new(
            item.update_label
                .as_deref()
                .map_or_else(|| "Update".to_owned(), |v| format!("Update to {v}")),
        )
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| upd_cb(s, upd_id.clone()));
        if game_running {
            ubtn = ubtn.state(rune_kit::State::Disabled);
        }
        r = r.child(ubtn.build(kit));
    }
    if item.can_restore {
        let res_id = id.clone();
        r = r.child(
            Button::new("Restore previous")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| open_restore_modal(s, res_id.clone(), hooks))
                .build(kit),
        );
    }
    let ed_item = item.clone();
    r = r
        .child(
            Button::new(if item.managed { "Edit" } else { "Adopt" })
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).open_edit_modal(&ed_item))
                .build(kit),
        )
        .child({
            let un_id = id.clone();
            let mut dbtn = Button::new("")
                .icon(&icons::TRASH)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).uninstall_confirm = Some(un_id.clone()));
            if game_running {
                dbtn = dbtn.state(rune_kit::State::Disabled);
            }
            dbtn.build(kit).label("Uninstall mod").help("Uninstall mod")
        });
    r
}

/// Renders active Installed modals or drag-and-drop overlay over the entire window.
pub(crate) fn overlay_view<S: 'static>(
    state: &InstalledState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if state.drag_hovering {
        return Some(drop_overlay(p));
    }
    if let Some(m) = &state.local_modal {
        return Some(local_install_dialog(state, m, p, kit, hooks));
    }
    if let Some(m) = &state.update_file_modal {
        return Some(update_file_dialog(m, p, kit, hooks));
    }
    if let Some(m) = &state.edit_modal {
        return Some(edit_mod_dialog(state, m, p, kit, hooks));
    }
    if let Some(m) = &state.restore_modal {
        return Some(restore_dialog(m, p, kit, hooks));
    }
    None
}

fn drop_overlay(p: &Palette) -> El {
    el().key("drop-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .center()
        .fill(p.sunken.alpha(0.84))
        .child(
            col()
                .padding(32.0)
                .gap(10.0)
                .center_y()
                .radius(radius::MD)
                .fill(p.surface_raised)
                .border(2.0, p.accent)
                .child(icon(&icons::FOLDER, 32.0).color(p.accent))
                .child(
                    text("Drop .vpk, .zip, .rar, or .7z to install or update")
                        .font(ui_kit::CARD_TITLE)
                        .color(p.text),
                ),
        )
}

fn local_install_dialog<S: 'static>(
    state: &InstalledState,
    modal: &LocalInstallModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text("INSTALL LOCAL MOD OR LINK")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    el().grow(1.0).min_w(0.0).child(
                        ui_kit::InputSpec::new(
                            "local-src-in",
                            &state.local_source_input,
                            "Archive path, .vpk path, or URL...",
                            move |s: &mut S| &mut write(s).local_source_input,
                        )
                        .on_submit(move |s: &mut S, _| submit_local_install(s, hooks))
                        .build(p, kit),
                    ),
                )
                .child(
                    Button::new("Browse...")
                        .variant(ButtonVariant::Outline)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| browse_local_file(s, hooks))
                        .build(kit),
                ),
        )
        .child(
            ui_kit::InputSpec::new(
                "local-name-in",
                &state.local_name_input,
                "Optional display name...",
                move |s: &mut S| &mut write(s).local_name_input,
            )
            .build(p, kit),
        );

    let card = if let Some(err) = &modal.error {
        card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        )
    } else {
        card
    };

    let card = card.child(ui_kit::modal_footer(vec![
        Button::new("Cancel")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                if let Some(m) = write(s).local_modal.take()
                    && let Some(c) = m.link_cancel
                {
                    c.store(true, Ordering::Relaxed);
                }
            })
            .build(kit),
        {
            let mut b = Button::new(if modal.busy {
                "Installing..."
            } else {
                "Install"
            })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| submit_local_install(s, hooks));
            if modal.busy {
                b = b.state(rune_kit::State::Disabled);
            }
            b.build(kit)
        },
    ]));

    ui_kit::modal_backdrop(
        "local-install-dlg",
        520.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).local_modal = None;
        })),
    )
}

fn update_file_dialog<S: 'static>(
    modal: &UpdateFileModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let file_as_new = modal.file.clone();
    let mut actions = vec![
        Button::new("Cancel")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| {
                write(s).update_file_modal = None;
                process_next_drop(s, hooks);
            })
            .build(kit),
    ];
    if modal.allow_new {
        actions.push(
            Button::new("Install as new mod")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| {
                    let st = write(s);
                    st.update_file_modal = None;
                    st.open_local_modal(&file_as_new.display().to_string(), "");
                })
                .build(kit),
        );
    }
    actions.push(
        Button::new(if modal.busy {
            "Updating..."
        } else {
            "Replace existing"
        })
        .variant(ButtonVariant::Submit)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| run_replace_local(s, hooks))
        .build(kit),
    );

    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text("UPDATE MATCHING MOD")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(modal.target_name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(
            text(format!(
                "Matched {} ({}). Replace existing files while keeping its pak slot and notes?",
                modal.file.display(),
                modal.reason
            ))
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
        );
    if let Some(err) = &modal.error {
        card = card.child(
            text(err.clone())
                .font(type_::LABEL)
                .color(p.danger)
                .w_full()
                .wrap(),
        );
    }
    card = card.child(ui_kit::modal_footer(actions));

    ui_kit::modal_backdrop::<S>("update-file-dlg", 500.0, p, card, None)
}

fn edit_mod_dialog<S: 'static>(
    state: &InstalledState,
    modal: &ModEditModal,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let mut card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(if modal.adopt {
                "ADOPT UNMANAGED VPK"
            } else {
                "EDIT MOD METADATA"
            })
            .font(KICKER)
            .color(p.text_subtle),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-name",
                &state.edit_name_input,
                "Mod display name...",
                move |s: &mut S| &mut write(s).edit_name_input,
            )
            .build(p, kit),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-pak",
                &state.edit_pak_input,
                "Optional pak number (01-99)...",
                move |s: &mut S| &mut write(s).edit_pak_input,
            )
            .build(p, kit),
        )
        .child(
            ui_kit::InputSpec::new(
                "edit-mod-notes",
                &state.edit_notes_input,
                "Personal notes...",
                move |s: &mut S| &mut write(s).edit_notes_input,
            )
            .build(p, kit),
        );
    if let Some(err) = &modal.error {
        card = card.child(text(err.clone()).font(type_::LABEL).color(p.danger));
    }
    card = card.child(ui_kit::modal_footer(vec![
        Button::new("Cancel")
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| write(s).edit_modal = None)
            .build(kit),
        Button::new(if modal.adopt { "Adopt" } else { "Save" })
            .variant(ButtonVariant::Submit)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| run_edit_save(s, hooks))
            .build(kit),
    ]));

    ui_kit::modal_backdrop(
        "edit-mod-dlg",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).edit_modal = None)),
    )
}

fn restore_dialog<S: 'static>(modal: &RestoreModal, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let id = modal.mod_id.clone();
    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text("RESTORE PREVIOUS BACKUP")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(modal.name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(
            text(format!(
                "Swap current version ({}) with backed up version ({})?",
                modal.current_ver.as_deref().unwrap_or("current"),
                modal
                    .backup
                    .sidecar
                    .version_label
                    .as_deref()
                    .unwrap_or("backup")
            ))
            .font(type_::LABEL)
            .color(p.text_muted)
            .w_full()
            .wrap(),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).restore_modal = None)
                .build(kit),
            Button::new("Restore backup")
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| run_restore(s, id.clone(), hooks))
                .build(kit),
        ]));

    ui_kit::modal_backdrop(
        "restore-dlg",
        460.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).restore_modal = None)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_vpk_v1(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
        let mut tree = Vec::new();
        let mut blobs = Vec::new();
        for (ext, dir, name, data) in entries {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            tree.extend_from_slice(dir.as_bytes());
            tree.push(0);
            tree.extend_from_slice(name.as_bytes());
            tree.push(0);
            tree.extend_from_slice(&complock::crc32(data).to_le_bytes());
            tree.extend_from_slice(&0u16.to_le_bytes());
            tree.extend_from_slice(&0x7fffu16.to_le_bytes());
            let off = u32::try_from(blobs.len()).expect("test blob offset");
            let len = u32::try_from(data.len()).expect("test blob length");
            tree.extend_from_slice(&off.to_le_bytes());
            tree.extend_from_slice(&len.to_le_bytes());
            tree.extend_from_slice(&0xffffu16.to_le_bytes());
            blobs.extend_from_slice(data);
            tree.push(0);
            tree.push(0);
        }
        tree.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let tree_len = u32::try_from(tree.len()).expect("test tree len");
        out.extend_from_slice(&tree_len.to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(&blobs);
        out
    }

    fn dummy_sidecar(addons: &Path, mod_id: &str, name: &str, vpk_name: &str) -> sidecar::Sidecar {
        let vpk_path = addons.join(vpk_name);
        let stamp = sidecar::Stamp::of_files([vpk_path.as_path()]).expect("stamp vpk");
        sidecar::Sidecar {
            mod_id: mod_id.into(),
            name: name.into(),
            version: Some("rev-1".into()),
            version_label: Some("1.0".into()),
            thumbnail_url: None,
            vpks: vec![vpk_name.into()],
            nsfw: None,
            hero: None,
            category: None,
            notes: None,
            source: None,
            stamps: Some(vec![stamp]),
            unverified: None,
        }
    }

    #[test]
    fn custom_registry_and_catalog_mods_with_complock_addoninfo_keep_their_source_and_are_not_retired()
     {
        let dir = tempfile::tempdir().expect("tempdir");
        let addons = dir.path();
        let retired_addoninfo = b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"No Sound - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n}\n";
        let vpk_bytes = test_vpk_v1(&[("txt", " ", "addoninfo", retired_addoninfo)]);

        let reg_src = AddedSource {
            descriptor_url: "https://mods.example.com/dmm-source.json".into(),
            origin: "https://mods.example.com".into(),
            source_id: "luxus-packs".into(),
            name: "Luxus Registry".into(),
            api_origins: vec!["https://mods.example.com".into()],
            download_origins: vec!["https://mods.example.com".into()],
            enabled: true,
        };
        let reg_mod_id = reg_src.mod_id_of("no-sound");
        std::fs::write(addons.join("pak10_dir.vpk"), &vpk_bytes).expect("write reg vpk");
        sidecar::write(
            addons,
            &dummy_sidecar(addons, &reg_mod_id, "No Sound", "pak10_dir.vpk"),
        )
        .expect("write reg sidecar");

        std::fs::write(addons.join("pak11_dir.vpk"), &vpk_bytes).expect("write gb vpk");
        sidecar::write(
            addons,
            &dummy_sidecar(addons, "gb-9999", "Thicker Outlines", "pak11_dir.vpk"),
        )
        .expect("write gb sidecar");

        std::fs::write(addons.join("pak12_dir.vpk"), &vpk_bytes).expect("write unmanaged vpk");

        let grouped = sidecar::group(addons);
        let pack = complock::baked_pack();
        let sources = [reg_src];

        let reg_mod = grouped
            .iter()
            .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == reg_mod_id))
            .expect("registry mod grouped");
        let reg_row = build_row_item(reg_mod, 0, addons, &[], &sources, &pack);
        assert_eq!(reg_row.source_kind, SourceKind::Registry);
        assert_eq!(reg_row.source_label, "Luxus Registry");
        assert_eq!(reg_row.drift, Drift::Pristine);

        let gb_mod = grouped
            .iter()
            .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == "gb-9999"))
            .expect("gb mod grouped");
        let gb_row = build_row_item(gb_mod, 1, addons, &[], &sources, &pack);
        assert_eq!(gb_row.source_kind, SourceKind::GameBanana);
        assert_eq!(gb_row.drift, Drift::Pristine);

        let manual_mod = grouped
            .iter()
            .find(|m| m.sidecar.is_none())
            .expect("unmanaged mod grouped");
        let manual_row = build_row_item(manual_mod, 2, addons, &[], &sources, &pack);
        assert_eq!(manual_row.source_kind, SourceKind::CompLock);
        assert_eq!(manual_row.drift, Drift::Retired);
    }
}
