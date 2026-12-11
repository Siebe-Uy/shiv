//! Startup boot sequence, live catalog loading, Omarchy theme reload, and CompLock builder bridge.

use std::path::PathBuf;
use std::sync::Arc;

use rune::{AppHandle, TextEdit, Tx};
use shiv_api::{Client, GameBananaClient, fetch_hero_icons};
use shiv_app::builder_bridge::{
    BuilderBridge, BuilderInstallAction, BuilderInstallEvent, BuilderKind, PendingBuilderUpload,
};
use shiv_app::catalog_cache;
use shiv_app::game_locator::set_game_root_override;
use shiv_app::ipc::InstanceServer;
use shiv_app::runtime::{open_system_link, release_freed_memory, spawn_worker};
use shiv_app::source_filter::{self, SourceKey};
use shiv_core::activity::{self as core_activity, ActivityKind};
use shiv_core::settings::{self as core_settings, AppSettings};
use shiv_core::steam_user::discover_accounts;

use crate::browse::{BrowseViewMode, CatalogBundle, LoadStatus, build_catalog_bundle};
use crate::os_theme::{self, OmarchyTheme};
use crate::prefs::{self, AppSettingsSaver, PrefsSaver, UiPrefs};
use crate::probe::ActiveProbe;
use crate::state_settings::format_steam_launch_cmd;
use crate::state_sources::{SourceMeta, fetch_sources_blocking};
use crate::{
    BootPhase, DEFAULT_API_URL, PendingBuilderModal, Screen, State, browse, browse_hooks, i18n,
    installed, installed_hooks, launch, launch_hooks, perf_hooks, performance, profiles,
    profiles_hooks, repair, repair_hooks, ui_kit, updater,
};

struct CatalogLoadData {
    bundle: Option<CatalogBundle>,
    source_meta: Option<SourceMeta>,
}

struct BootPayload {
    prefs: UiPrefs,
    app_settings: AppSettings,
    gb_enabled: bool,
    src_filter: SourceKey,
    activity_path: Option<PathBuf>,
    activity_entries: Vec<core_activity::ActivityEntry>,
    steam_accounts: Vec<shiv_core::steam_user::SteamAccount>,
    omarchy_theme: Option<OmarchyTheme>,
    uri_registered: bool,
    instance_server: Option<Arc<InstanceServer>>,
    rpc_steam_launch_cmd: String,
}

impl State {
    pub(crate) fn open_builder(&mut self, kind: BuilderKind) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let slot = Arc::clone(&self.builder_bridge);
        let err_handle = handle.clone();
        spawn_worker(
            "shiv-builder-open",
            move || -> Result<(), String> {
                let mut guard = slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let bridge = if let Some(existing) = guard.as_ref() {
                    Arc::clone(existing)
                } else {
                    let ev_handle = handle.clone();
                    let created = BuilderBridge::start(Arc::new(move |upload| {
                        ev_handle.update(move |app, _| app.on_builder_upload_received(upload));
                    }))
                    .map_err(|e| e.to_string())?;
                    *guard = Some(Arc::clone(&created));
                    created
                };
                drop(guard);
                let url = bridge.builder_url(kind);
                open_system_link(&url)
            },
            move |res| {
                if let Ok(Err(err)) | Err(err) = res {
                    let msg = i18n::complock_builder_open_failed(&err);
                    err_handle.update(move |app, _| {
                        app.perf.pack_banner = Some((ui_kit::Tone::Danger, msg));
                    });
                }
            },
        );
    }

    fn on_builder_upload_received(&mut self, upload: PendingBuilderUpload) {
        if let Some(prev) = self.pending_builder_upload.take() {
            spawn_worker(
                "shiv-builder-discard",
                move || BuilderBridge::discard_pending(&prev.upload),
                |_| {},
            );
        }
        self.pending_builder_upload = Some(PendingBuilderModal {
            upload,
            busy: false,
            error: None,
        });
    }

    pub(crate) fn confirm_builder_upload(&mut self) {
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let Some(modal) = self.pending_builder_upload.as_mut() else {
            return;
        };
        if modal.busy {
            return;
        }
        modal.busy = true;
        modal.error = None;
        let upload = modal.upload.clone();
        spawn_worker(
            "shiv-builder-apply",
            move || BuilderBridge::apply_pending(&upload),
            move |res| {
                handle.update(move |app, _| match res {
                    Ok(Ok(ev)) => {
                        app.pending_builder_upload = None;
                        app.on_builder_pak_installed(ev);
                    }
                    Ok(Err(err)) | Err(err) => {
                        if let Some(m) = app.pending_builder_upload.as_mut() {
                            m.busy = false;
                            m.error = Some(err);
                        }
                    }
                });
            },
        );
    }

    pub(crate) fn cancel_builder_upload(&mut self) {
        if self.pending_builder_upload.as_ref().is_some_and(|m| m.busy) {
            return;
        }
        if let Some(modal) = self.pending_builder_upload.take() {
            spawn_worker(
                "shiv-builder-discard",
                move || BuilderBridge::discard_pending(&modal.upload),
                |_| {},
            );
        }
    }

    pub(crate) fn open_builder_restore_modal(&mut self, mod_id: String, fallback_name: String) {
        installed::open_restore_modal_for_id(self, mod_id, fallback_name, installed_hooks());
    }

    fn on_builder_pak_installed(&mut self, ev: BuilderInstallEvent) {
        let msg = match ev.action {
            BuilderInstallAction::Installed => i18n::complock_builder_installed(&ev.name),
            BuilderInstallAction::Updated => i18n::complock_builder_updated(&ev.name),
        };
        let act_kind = match ev.action {
            BuilderInstallAction::Installed => ActivityKind::Installed,
            BuilderInstallAction::Updated => ActivityKind::Replaced,
        };
        self.activity.record_entry(
            act_kind,
            ev.name,
            msg.clone(),
            ev.pak,
            None,
            Some(i18n::nav_complock().into()),
            Some(format!("complock-{}", ev.kind.as_str())),
            None,
        );
        self.perf.pack_banner = Some((ui_kit::Tone::Ok, msg.clone()));
        self.installed.banner = Some((ui_kit::Tone::Ok, msg));
        self.on_mods_changed();
        performance::refresh_disk_state(self, false, perf_hooks());
        installed::reload(self, false, installed_hooks());
    }

    pub(crate) fn update_installed_mod(&mut self, id: String) {
        if id.starts_with(shiv_core::complock::MOD_PREFIX) {
            let pack_snapshot = self.pack_store.current();
            let resolved = self.complock.selected_pak_for(&id).or_else(|| {
                pack_snapshot
                    .all_mod_paks()
                    .into_iter()
                    .find(|(mid, _)| mid == &id)
                    .map(|(_, pak)| (pak.title.clone(), pak.clone()))
            });
            if let Some((title, pak)) = resolved {
                performance::install_pack(
                    self,
                    performance::PackInstallRequest {
                        mod_id: id,
                        title,
                        pak,
                        auto_stage_fov: self.complock.fov_value.clone(),
                        is_update: true,
                    },
                    pack_snapshot,
                    perf_hooks(),
                );
            } else if self.installed.batch_queue.is_running() {
                installed::pump_batch_queue(self, installed_hooks());
            } else {
                self.set_screen(Screen::CompLock);
            }
            return;
        }
        browse::start_install(self, id, browse_hooks());
    }

    pub(crate) fn boot_from_ready(&mut self, handle: AppHandle<State>) {
        self.handle = Some(handle.clone());
        if self.boot != BootPhase::Minimal {
            return;
        }
        self.boot = BootPhase::Booting;
        let ipc_enabled = matches!(self.probe, ActiveProbe::None);
        let ipc_handle = handle.clone();
        spawn_worker(
            "shiv-rune-boot",
            move || {
                let prefs_path = prefs::default_path();
                let prefs = prefs_path
                    .as_deref()
                    .map_or_else(UiPrefs::default, prefs::load_from);
                let app_settings = core_settings::load();
                set_game_root_override(
                    app_settings
                        .game_path_override
                        .as_deref()
                        .map(PathBuf::from),
                );
                let gb_enabled = source_filter::load_gamebanana_enabled();
                let src_filter = source_filter::load();
                let activity_path = core_activity::default_path();
                let activity_entries = activity_path
                    .as_deref()
                    .map_or_default(core_activity::load_from);
                let steam_accounts = discover_accounts();
                let omarchy_theme = os_theme::load_omarchy_theme();
                let uri_registered = shiv_core::uri_handler::is_registered();
                if let shiv_app::update_target::Target::Swap(exe_path) =
                    shiv_app::update_target::detect_target()
                {
                    shiv_app::update_target::sweep_stale_artifacts(&exe_path);
                }
                let uri_handle = ipc_handle.clone();
                let focus_handle = ipc_handle;
                let instance_server = ipc_enabled
                    .then(|| {
                        InstanceServer::start_with_focus(
                            Arc::new(move |uri| {
                                let h = uri_handle.clone();
                                uri_handle.update(move |s, _| {
                                    s.handle_incoming_uri(uri);
                                    h.focus();
                                });
                            }),
                            Arc::new(move || {
                                focus_handle.focus();
                            }),
                        )
                        .ok()
                    })
                    .flatten();
                let rpc_steam_launch_cmd = format_steam_launch_cmd();
                BootPayload {
                    prefs,
                    app_settings,
                    gb_enabled,
                    src_filter,
                    activity_path,
                    activity_entries,
                    steam_accounts,
                    omarchy_theme,
                    uri_registered,
                    instance_server,
                    rpc_steam_launch_cmd,
                }
            },
            move |res| {
                if let Ok(boot) = res {
                    handle.update(move |s, tx| {
                        s.apply_boot_payload(boot, tx);
                    });
                }
            },
        );
    }

    fn apply_boot_payload(&mut self, boot: BootPayload, tx: &mut Tx) {
        let prefs_path = prefs::default_path();
        self.prefs_saver = PrefsSaver::new(prefs_path);
        self.app_saver = AppSettingsSaver::new(true);
        self.apply_scene_prefs(boot.prefs);
        tx.set_color_scheme(boot.prefs.mode.to_rune());

        self.settings_ui.uri_registered = boot.uri_registered;
        self.instance_server = boot.instance_server;

        self.settings_ui.game_path_input = TextEdit::new(
            boot.app_settings
                .game_path_override
                .as_deref()
                .unwrap_or(""),
        );
        self.settings_ui.steam_id_input = TextEdit::new(
            boot.app_settings
                .tracker
                .player_id_override
                .as_deref()
                .unwrap_or(""),
        );
        self.settings_ui.steam_accounts = boot.steam_accounts;
        self.settings_ui.rpc_steam_launch_cmd = boot.rpc_steam_launch_cmd;
        if matches!(self.probe, ActiveProbe::None) {
            let next = Screen::from_startup(boot.app_settings.effective_startup_screen());
            if !self.boot.is_sample() && self.screen == Screen::CompLock && next != Screen::CompLock
            {
                self.complock.trim_previews();
            }
            self.screen = next;
            if !self.boot.is_sample() && self.screen == Screen::CompLock {
                self.complock.enter_live();
            }
        }
        let nsfw = boot.app_settings.show_nsfw_by_default;
        self.browse.favorites = boot.app_settings.favorite_mods.clone();
        self.browse.view_mode = if boot.prefs.browse_list_view {
            BrowseViewMode::List
        } else {
            BrowseViewMode::Grid
        };
        self.complock.apply_ui_prefs(&boot.app_settings.complock);
        self.config.hydrate_from_settings(&boot.app_settings);
        let current_ver = env!("CARGO_PKG_VERSION");
        if let Some(prev) = boot.app_settings.last_seen_version.as_deref()
            && shiv_api::tag_is_newer(current_ver, prev)
        {
            self.settings_ui.updated_from_version = Some(prev.to_owned());
        }
        self.app_settings = boot.app_settings;
        if self.app_settings.last_seen_version.as_deref() != Some(current_ver) {
            self.app_settings.last_seen_version = Some(current_ver.to_owned());
            self.save_app_settings();
        }
        self.omarchy_theme = boot.omarchy_theme;
        self.apply_fonts(tx);
        self.browse.gamebanana_enabled = boot.gb_enabled;
        self.browse.set_source(boot.src_filter);
        self.browse.set_show_nsfw(nsfw);
        self.installed.show_nsfw = nsfw;
        self.activity
            .load_history_data(boot.activity_path, boot.activity_entries);
        self.sync_discord_rpc();
        self.start_live_load();
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn refresh_omarchy_theme(&mut self) {
        use crate::theme::{FontChoice, ThemeId};

        if self.boot.is_sample()
            || self.omarchy_refreshing
            || (self.prefs.theme != ThemeId::System
                && self.prefs.font != FontChoice::System
                && self.screen != Screen::Settings)
        {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.omarchy_refreshing = true;
        spawn_worker(
            "shiv-rune-omarchy",
            os_theme::load_omarchy_theme,
            move |res| {
                handle.update(move |s, tx| {
                    s.omarchy_refreshing = false;
                    if let Ok(next) = res
                        && s.omarchy_theme != next
                    {
                        s.omarchy_theme = next;
                        if s.prefs.font == FontChoice::System {
                            s.apply_fonts(tx);
                        }
                    }
                });
            },
        );
    }

    /// Worker body: pushes cached catalog immediately, then refreshes via conditional API or GameBanana fallback.
    fn load_catalog_blocking(
        api_url: &str,
        catalog_handle: &AppHandle<State>,
    ) -> Result<CatalogLoadData, String> {
        let use_disk_cache = api_url == DEFAULT_API_URL;
        let mut cached_etag = None;
        let mut cached_mods = None;
        if use_disk_cache && let Some(cached) = catalog_cache::load() {
            cached_etag = cached.etag;
            let live_mods = cached.mods.clone();
            cached_mods = Some(cached.mods);
            let cached_bundle = build_catalog_bundle(live_mods, Vec::new());
            catalog_handle.update(move |s, tx| {
                s.browse.apply_loaded_bundle(cached_bundle, Vec::new());
                s.flush_pending_clipboard();
                if !matches!(s.probe, ActiveProbe::None) {
                    tx.request_poll();
                }
            });
        }
        let had_cache = cached_mods.is_some();

        let client = Client::new(api_url);
        let live_result = client.list_mods_conditional(cached_etag.as_deref());
        let src = fetch_sources_blocking().ok();
        let (loaded, source_meta) = match src {
            Some(s) => (
                s.loaded,
                Some(SourceMeta {
                    detected: s.detected,
                    saved: s.saved,
                    raw_listings: s.raw_listings,
                    counts: s.counts,
                    pending_updates: s.pending_updates,
                }),
            ),
            None => (Vec::new(), None),
        };

        let bundle = match live_result {
            Ok(Some(resp)) => {
                if use_disk_cache && !resp.mods.is_empty() {
                    let _ = catalog_cache::save(resp.etag.as_deref(), &resp.mods);
                }
                Some(build_catalog_bundle(resp.mods, loaded))
            }
            Ok(None) => {
                if !had_cache {
                    return Err(
                        "server returned 304 Not Modified without a local catalog cache".to_owned(),
                    );
                }
                if !loaded.is_empty()
                    && let Some(mods) = cached_mods
                {
                    Some(build_catalog_bundle(mods, loaded))
                } else {
                    None
                }
            }
            Err(err) => {
                if had_cache {
                    if !loaded.is_empty()
                        && let Some(mods) = cached_mods
                    {
                        Some(build_catalog_bundle(mods, loaded))
                    } else {
                        None
                    }
                } else if use_disk_cache
                    && let Ok(gb_mods) = GameBananaClient::default().list_deadlock_mods(5)
                    && !gb_mods.is_empty()
                {
                    let _ = catalog_cache::save(None, &gb_mods);
                    Some(build_catalog_bundle(gb_mods, loaded))
                } else {
                    return Err(err.to_string());
                }
            }
        };
        release_freed_memory();
        Ok(CatalogLoadData {
            bundle,
            source_meta,
        })
    }

    fn start_live_load(&mut self) {
        if matches!(self.boot, BootPhase::Sample | BootPhase::Live) {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.boot = BootPhase::Live;
        self.browse.status = LoadStatus::Loading;
        let api_url = self.api_url.clone();
        let catalog_handle = handle.clone();
        let done_handle = handle.clone();
        let started = spawn_worker(
            "shiv-rune-catalog",
            move || Self::load_catalog_blocking(&api_url, &catalog_handle),
            move |result| {
                done_handle.update(move |s, tx| match result {
                    Ok(Ok(data)) => {
                        let listings = if let Some(meta) = data.source_meta {
                            s.settings_ui.detected_game_path = meta.detected;
                            s.settings_ui.game_path_error = None;
                            s.settings_ui.saved_sources = meta.saved;
                            s.settings_ui.source_counts = meta.counts;
                            s.set_pending_source_updates(meta.pending_updates);
                            meta.raw_listings
                        } else {
                            Vec::new()
                        };
                        if let Some(bundle) = data.bundle {
                            s.browse.apply_loaded_bundle(bundle, listings);
                        }
                        if s.screen == Screen::Installed || !s.installed.rows.is_empty() {
                            installed::reload(s, false, installed_hooks());
                        }
                        s.flush_pending_clipboard();
                        if !matches!(s.probe, ActiveProbe::None) {
                            tx.request_poll();
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        s.browse.status = LoadStatus::Error(err);
                        s.flush_pending_clipboard();
                    }
                });
            },
        );
        if !started {
            self.boot = BootPhase::Booting;
            self.browse.status = LoadStatus::Error(i18n::browse_err_spawn_catalog().into());
        }

        if matches!(self.probe, ActiveProbe::None) {
            let hero_handle = handle.clone();
            let _ = spawn_worker(
                "shiv-rune-hero-icons",
                || fetch_hero_icons().ok(),
                move |res| {
                    if let Ok(Some(icons)) = res {
                        hero_handle.update(move |s, _| {
                            s.browse.set_hero_icons(icons);
                        });
                    }
                },
            );
            self.refresh_complock_pack(false);
            browse::refresh_installed_ids(self, browse_hooks());
            launch::check_health(self, false, launch_hooks());
            if shiv_core::profiles::supported() {
                profiles::refresh(self, true, profiles_hooks());
            }
            self.refresh_screen_data(self.screen);
            if self.app_settings.auto_check_updates {
                updater::check_for_updates(
                    self,
                    true,
                    Arc::clone(&self.pack_store),
                    |s| &mut s.updater,
                    None,
                    Some(handle),
                );
            }
        }
    }

    pub(crate) fn retry_load(s: &mut Self) {
        s.browse.thumbs.clear();
        s.browse.thumb_pixels.clear_and_trim();
        if !s.boot.is_sample() {
            s.boot = BootPhase::Booting;
            s.start_live_load();
        }
    }

    pub(crate) fn on_mods_changed(&mut self) {
        browse::refresh_installed_ids(self, browse_hooks());
        launch::check_health(self, true, launch_hooks());
        if self.screen == Screen::Installed || !self.installed.rows.is_empty() {
            installed::reload(self, false, installed_hooks());
        }
        if matches!(self.screen, Screen::CompLock | Screen::Performance) {
            performance::refresh_disk_state(self, self.screen == Screen::Performance, perf_hooks());
        }
        if self.screen == Screen::Repair {
            repair::scan_if_needed(self, true, repair_hooks());
        }
        if self.installed.batch_queue.is_running() {
            installed::pump_batch_queue(self, installed_hooks());
        }
        if self.profiles.availability.is_set_up() && self.screen == Screen::Profiles {
            profiles::refresh(self, true, profiles_hooks());
        }
    }
}
