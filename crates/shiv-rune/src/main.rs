//! Shiv desktop client (Rune) powered by `rune-kit` and `rune-i18n`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

#[cfg(feature = "perf-diag")]
#[global_allocator]
static ALLOC: procwatch::alloc::Counting = procwatch::alloc::Counting::system();

mod activity;
mod browse;
mod cli_runner;
mod clipboard;
mod complock;
mod conflict;
mod crosshair;
mod detail_tabs;
mod i18n;
mod icons;
mod installed;
mod launch;
mod mod_cards;
mod os_theme;
mod performance;
mod prefs;
mod probe;
mod profiles;
mod repair;
mod samples;
mod scenes;
mod settings;
mod shell;
mod state_hooks;
mod state_settings;
mod state_sources;
mod theme;
mod thumbs_pool;
mod ui_kit;
mod updater;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{App, AppHandle, AppSpec, GpuMemoryPolicy, TextEdit, Tx, Waker};
use shiv_api::{Client, GameBananaClient, fetch_hero_icons};
use shiv_app::builder_bridge::{
    BuilderBridge, BuilderInstallAction, BuilderInstallEvent, BuilderKind, PendingBuilderUpload,
};
use shiv_app::catalog_cache;
use shiv_app::game_locator::set_game_root_override;
use shiv_app::ipc::InstanceServer;
use shiv_app::link_target::{ClipboardTarget, LinkTarget, classify};
use shiv_app::pack_store::PackStore;
use shiv_app::rpc::RpcController;
use shiv_app::runtime::{
    SerialWriter, open_system_link, release_freed_memory, spawn_worker, tune_allocator,
};
use shiv_app::source_filter::{self, SourceKey};
use shiv_core::activity::{self as core_activity, ActivityKind};
use shiv_core::settings::{self as core_settings, AppSettings, StartupScreen};
use shiv_core::steam_user::discover_accounts;

use crate::activity::{ActivityState, RetryTarget};
use crate::browse::{BrowseState, BrowseViewMode, CatalogBundle, LoadStatus, build_catalog_bundle};
use crate::clipboard::{ClipboardState, ResolvedClipboard};
use crate::complock::CompLockState;
use crate::conflict::ConflictState;
use crate::crosshair::CrosshairState;
use crate::installed::InstalledState;
use crate::launch::LaunchState;
use crate::os_theme::OmarchyTheme;
use crate::performance::PerfState;
use crate::prefs::{AppSettingsSaver, PrefsSaver, UiPrefs};
use crate::probe::{ActiveProbe, FrameProbeMode, FrameRecorder, ScrollProbe, SearchProbe};
use crate::profiles::ProfilesState;
use crate::repair::RepairState;
use crate::settings::SettingsUiState;
use crate::settings::theme_picker::ThemePickerEvent;
pub(crate) use crate::state_hooks::{
    activity_hooks, browse_hooks, complock_hooks, conflict_hooks, crosshair_hooks, installed_hooks,
    launch_hooks, perf_hooks, profiles_hooks, repair_hooks,
};
use crate::state_hooks::{on_key_capture_event, on_window_focus};
use crate::state_settings::format_steam_launch_cmd;
use crate::state_sources::{SourceMeta, fetch_sources_blocking};
use crate::theme::{CachedTheme, DEFAULT_MONO_FAMILY, DEFAULT_SANS_FAMILY};
use crate::updater::UpdaterState;

const DEFAULT_API_URL: &str = "https://api.deadlockmods.app/api";
const MIN_WINDOW_W: f32 = 820.0;
const MIN_WINDOW_H: f32 = 620.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Screen {
    #[default]
    Browse,
    Installed,
    Crosshair,
    CompLock,
    Performance,
    Repair,
    Profiles,
    Activity,
    Settings,
}

impl Screen {
    const fn from_startup(startup: StartupScreen) -> Self {
        match startup {
            StartupScreen::Browse => Self::Browse,
            StartupScreen::Installed => Self::Installed,
            StartupScreen::Crosshair => Self::Crosshair,
            StartupScreen::Complock => Self::CompLock,
            StartupScreen::Performance => Self::Performance,
            StartupScreen::Repair => Self::Repair,
            StartupScreen::Profiles => Self::Profiles,
            StartupScreen::Activity => Self::Activity,
        }
    }
}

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

pub(crate) struct PendingBuilderModal {
    pub(crate) upload: PendingBuilderUpload,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BootPhase {
    #[default]
    Minimal,
    Booting,
    Live,
    Sample,
}

impl BootPhase {
    pub(crate) const fn is_sample(self) -> bool {
        matches!(self, Self::Sample)
    }

    pub(crate) const fn is_live(self) -> bool {
        matches!(self, Self::Live)
    }
}

pub(crate) struct State {
    pub(crate) api_url: String,
    pub(crate) screen: Screen,
    pub(crate) pack_store: Arc<PackStore>,
    pub(crate) prefs: UiPrefs,
    pub(crate) prefs_saver: PrefsSaver,
    pub(crate) app_settings: AppSettings,
    pub(crate) app_saver: AppSettingsSaver,
    pub(crate) source_writer: SerialWriter,
    pub(crate) rpc_controller: RpcController,
    pub(crate) settings_ui: SettingsUiState,
    pub(crate) browse: BrowseState,
    pub(crate) installed: InstalledState,
    pub(crate) crosshair: CrosshairState,
    pub(crate) complock: CompLockState,
    pub(crate) perf: PerfState,
    pub(crate) repair: RepairState,
    pub(crate) profiles: ProfilesState,
    pub(crate) activity: ActivityState,
    pub(crate) conflict: ConflictState,
    pub(crate) launch: LaunchState,
    pub(crate) updater: UpdaterState,
    pub(crate) clipboard: ClipboardState,
    pub(crate) pending_clipboard: Option<ResolvedClipboard>,
    pub(crate) pending_uri: Option<String>,
    pub(crate) instance_server: Option<Arc<InstanceServer>>,
    pub(crate) omarchy_theme: Option<OmarchyTheme>,
    #[cfg(target_os = "linux")]
    pub(crate) omarchy_refreshing: bool,
    pub(crate) theme_cache: RefCell<Option<CachedTheme>>,
    pub(crate) boot: BootPhase,
    pub(crate) builder_bridge: Arc<Mutex<Option<Arc<BuilderBridge>>>>,
    pub(crate) pending_builder_upload: Option<PendingBuilderModal>,
    pub(crate) handle: Option<AppHandle<State>>,
    pub(crate) probe: ActiveProbe,
}

impl State {
    fn minimal(api_url: String, pending_uri: Option<String>, probe: ActiveProbe) -> Self {
        let app_settings = AppSettings::default();
        let prefs = UiPrefs::default();
        let pack_store = Arc::new(PackStore::system(env!("CARGO_PKG_VERSION")));
        Self {
            api_url,
            screen: Screen::Browse,
            pack_store: Arc::clone(&pack_store),
            prefs,
            prefs_saver: PrefsSaver::new(None),
            settings_ui: SettingsUiState::new(&app_settings),
            app_settings,
            app_saver: AppSettingsSaver::new(false),
            source_writer: SerialWriter::new(),
            rpc_controller: RpcController::new(),
            browse: BrowseState::new(),
            installed: InstalledState::new(false),
            crosshair: CrosshairState::new(),
            complock: CompLockState::with_store(pack_store),
            perf: PerfState::new(),
            repair: RepairState::new(),
            profiles: ProfilesState::new(),
            activity: ActivityState::new(),
            conflict: ConflictState::new(),
            launch: LaunchState::new(),
            updater: UpdaterState::new(),
            clipboard: ClipboardState::default(),
            pending_clipboard: None,
            pending_uri,
            instance_server: None,
            omarchy_theme: None,
            #[cfg(target_os = "linux")]
            omarchy_refreshing: false,
            theme_cache: RefCell::new(None),
            boot: BootPhase::Minimal,
            builder_bridge: Arc::new(Mutex::new(None)),
            pending_builder_upload: None,
            handle: None,
            probe,
        }
    }

    pub(crate) fn apply_scene_prefs(&mut self, prefs: UiPrefs) {
        self.prefs = prefs;
        i18n::apply_locale(prefs.lang);
    }

    pub(crate) fn save_app_settings(&self) {
        if !self.boot.is_sample() {
            self.app_saver.schedule_save(self.app_settings.clone());
        }
    }

    pub(crate) fn has_active_modal(&self) -> bool {
        self.pending_builder_upload.is_some()
            || self.settings_ui.active_source_update.is_some()
            || self.launch.dialog_open
            || self.conflict.has_modal()
            || self.browse.has_modal()
            || self.repair.has_modal()
            || self.profiles.has_modal()
            || self.installed.has_modal()
    }

    pub(crate) fn set_screen(&mut self, next: Screen) {
        if self.screen == next {
            return;
        }
        if self.screen == Screen::Browse && next != Screen::Browse {
            self.browse.close_menus();
        }
        if self.screen == Screen::Settings && next != Screen::Settings {
            self.settings_ui.open_popover = None;
            let _ = self.settings_ui.theme_picker.step(ThemePickerEvent::Closed);
        }
        if !self.boot.is_sample() && self.screen == Screen::CompLock {
            self.complock.trim_previews();
        }
        if !self.boot.is_sample() && self.screen == Screen::Performance {
            self.perf.drop_heavy_caches();
        }
        self.screen = next;
        if !self.boot.is_sample() && next == Screen::CompLock {
            self.complock.enter_live();
        }
        self.refresh_screen_data(next);
    }

    fn refresh_screen_data(&mut self, screen: Screen) {
        match screen {
            Screen::Installed => {
                self.refresh_complock_pack(false);
                installed::reload(self, false, installed_hooks());
            }
            Screen::Crosshair => crosshair::reload(self, false, crosshair_hooks()),
            Screen::CompLock | Screen::Performance => {
                self.refresh_complock_pack(false);
                performance::refresh_disk_state(self, screen == Screen::Performance, perf_hooks());
            }
            Screen::Repair => repair::scan_if_needed(self, false, repair_hooks()),
            Screen::Profiles => profiles::refresh(self, true, profiles_hooks()),
            Screen::Browse | Screen::Activity | Screen::Settings => {}
        }
    }

    pub(crate) fn refresh_complock_pack(&mut self, force: bool) {
        if self.boot.is_sample() || !matches!(self.probe, ActiveProbe::None) {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let store = Arc::clone(&self.pack_store);
        let cb = move || {
            handle.update(|s, _| {
                s.on_pack_store_updated();
            });
        };
        if force {
            PackStore::refresh(&store, cb);
        } else {
            PackStore::refresh_if_due(&store, cb);
        }
    }

    fn on_pack_store_updated(&mut self) {
        let changed = self.complock.sync_from_store();
        if changed || matches!(self.screen, Screen::CompLock | Screen::Performance) {
            performance::refresh_disk_state(self, false, perf_hooks());
        }
        if self.screen == Screen::Installed || (changed && !self.installed.rows.is_empty()) {
            installed::reload(self, false, installed_hooks());
        }
    }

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
            } else if self.installed.batch_running {
                installed::pump_batch_queue(self, installed_hooks());
            } else {
                self.set_screen(Screen::CompLock);
            }
            return;
        }
        browse::start_install(self, id, browse_hooks());
    }

    fn boot_from_ready(&mut self, handle: AppHandle<State>) {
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
        if self.boot.is_sample()
            || self.omarchy_refreshing
            || (self.prefs.theme != theme::ThemeId::System
                && self.prefs.font != theme::FontChoice::System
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
                        if s.prefs.font == theme::FontChoice::System {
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
        if self.installed.batch_running {
            installed::pump_batch_queue(self, installed_hooks());
        }
        if self.profiles.set_up && self.screen == Screen::Profiles {
            profiles::refresh(self, true, profiles_hooks());
        }
    }

    pub(crate) fn on_profiles_switched(&mut self) {
        self.repair.invalidate_signature();
        self.repair.clear_review();
        self.perf.discard_all();
        self.on_mods_changed();
        performance::refresh_disk_state(self, false, perf_hooks());
        if self.screen != Screen::Repair {
            repair::scan_if_needed(self, true, repair_hooks());
        }
        crosshair::reload(self, true, crosshair_hooks());
        self.reload_game_and_sources();
    }

    pub(crate) fn open_browse_mod_from(&mut self, mod_id: &str, origin: browse::DetailOrigin) {
        self.browse.open_catalog_detail_from(mod_id, origin);
        self.set_screen(Screen::Browse);
    }

    pub(crate) fn open_browse_mod(&mut self, mod_id: &str) {
        self.open_browse_mod_from(mod_id, browse::DetailOrigin::Browse);
    }

    pub(crate) fn open_installed_detail(&mut self, item: &installed::RowItem) {
        let pack = self.pack_store.current();
        let builder_kind = item.builder_pak.map(|bp| match bp {
            shiv_core::complock::BuilderPak::HpBars { .. } => BuilderKind::HpBars,
            shiv_core::complock::BuilderPak::Hitsound => BuilderKind::Hitsound,
        });
        let (name, gallery, description, meta) =
            if item.source_kind == installed::SourceKind::CompLock {
                let cl = installed::complock_meta::resolve_from_row(item, &pack, 140);
                let mut gallery = cl.gallery;
                if gallery.is_empty()
                    && let Some(tu) = item.thumb_url.as_ref()
                    && !tu.trim().is_empty()
                {
                    gallery.push(tu.clone());
                }
                let meta = browse::LocalDetailMeta {
                    mod_id: item.id.clone(),
                    source_label: item.source_label.clone(),
                    is_complock: true,
                    is_audio: item.is_audio || cl.is_audio,
                    author: cl.author.or_else(|| item.author.clone()),
                    category: cl.category.or_else(|| {
                        installed::complock_meta::non_complock_category(item.category.clone())
                    }),
                    version: cl.version.or_else(|| item.version.clone()),
                    updated: cl.updated,
                    fps_avg: cl.fps_avg,
                    fps_low: cl.fps_low,
                    source_url: cl.source_url,
                    has_update: item.has_update,
                    builder_kind,
                };
                (cl.name, gallery, cl.full_description, meta)
            } else {
                let gallery = item
                    .thumb_url
                    .as_ref()
                    .filter(|u| !u.trim().is_empty())
                    .cloned()
                    .into_iter()
                    .collect();
                let meta = browse::LocalDetailMeta {
                    mod_id: item.id.clone(),
                    source_label: item.source_label.clone(),
                    is_complock: false,
                    is_audio: item.is_audio,
                    author: item.author.clone(),
                    category: item.category.clone(),
                    version: item.version.clone(),
                    updated: None,
                    fps_avg: None,
                    fps_low: None,
                    source_url: None,
                    has_update: item.has_update,
                    builder_kind,
                };
                (item.name.clone(), gallery, item.notes.clone(), meta)
            };
        self.browse.open_local_detail(
            meta,
            name,
            gallery,
            description.as_deref(),
            item.vpks.clone(),
            browse::DetailOrigin::Installed,
        );
        self.set_screen(Screen::Browse);
    }

    pub(crate) fn close_browse_detail(&mut self) {
        let origin = self.browse.detail_origin;
        self.browse.close_detail();
        if origin == browse::DetailOrigin::Installed {
            self.set_screen(Screen::Installed);
        }
    }

    pub(crate) fn cancel_transfer(&mut self, key: &str) {
        if self.browse.active_installs.contains_key(key) {
            self.browse.cancel_install(key);
        }
        self.perf.cancel_pack(key);
        self.activity.mark_cancelling(key);
    }

    pub(crate) fn retry_transfer(&mut self, key: String, target: RetryTarget) {
        match target {
            RetryTarget::Browse => browse::start_install(self, key, browse_hooks()),
            RetryTarget::CompLock => self.set_screen(Screen::CompLock),
            RetryTarget::Link => {
                self.installed
                    .open_local_modal("", i18n::installed_clipboard_retry_title());
                self.set_screen(Screen::Installed);
            }
            RetryTarget::None => {}
        }
    }

    pub(crate) fn flush_pending_clipboard(&mut self) {
        if self.browse.status == LoadStatus::Loading {
            return;
        }
        if let Some(pending) = self.pending_clipboard.take() {
            self.open_clipboard_target(pending);
        }
        if let Some(uri) = self.pending_uri.take() {
            self.handle_incoming_uri(uri);
        }
    }

    fn handle_incoming_uri(&mut self, uri: String) {
        if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
            self.pending_uri = Some(uri);
            return;
        }
        match classify(&uri) {
            Ok(Some(LinkTarget::ManagerInstall {
                archive_url,
                audio,
                mod_id,
            })) => {
                if let Some(ref remote_id) = mod_id
                    && let Some(id) = self
                        .browse
                        .bundle
                        .mods
                        .iter()
                        .find(|m| m.remote_id == *remote_id && m.is_audio == audio)
                        .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                    browse::start_install(self, id, browse_hooks());
                    return;
                }
                self.installed.open_local_modal(&archive_url, "");
                self.set_screen(Screen::Installed);
            }
            Ok(Some(LinkTarget::GameBananaPage { audio, remote_id })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::GameBananaPage { audio, remote_id },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::GameBananaCollection { id })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::GameBananaCollection { id },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::DeadlockerPage { slug })) => {
                self.open_clipboard_target(ResolvedClipboard {
                    target: ClipboardTarget::DeadlockerPage { slug },
                    local_suggested_name: None,
                });
            }
            Ok(Some(LinkTarget::Download { url })) => {
                self.installed.open_local_modal(&url, "");
                self.set_screen(Screen::Installed);
            }
            Ok(None) | Err(_) => {}
        }
    }

    fn open_profiles_share_import(&mut self, input: &str) {
        self.set_screen(Screen::Profiles);
        self.profiles.open_import_modal();
        if let Some(m) = self.profiles.import_modal_mut() {
            m.tab = profiles::ImportTab::ShareCode;
            m.share_code_input = TextEdit::new(input);
        }
        profiles::worker::fetch_share_code(self, profiles_hooks());
    }

    pub(crate) fn open_clipboard_target(&mut self, resolved: ResolvedClipboard) {
        let ResolvedClipboard {
            target,
            local_suggested_name,
        } = resolved;
        match target {
            ClipboardTarget::GameBananaPage { audio, remote_id } => {
                if let Some(id) = self
                    .browse
                    .bundle
                    .mods
                    .iter()
                    .find(|m| m.remote_id == remote_id && m.is_audio == audio)
                    .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                } else if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
                    self.pending_clipboard = Some(ResolvedClipboard {
                        target: ClipboardTarget::GameBananaPage { audio, remote_id },
                        local_suggested_name,
                    });
                } else {
                    let seg = if audio { "sounds" } else { "mods" };
                    let url = format!("https://gamebanana.com/{seg}/{remote_id}");
                    self.installed
                        .open_local_modal(&url, i18n::installed_clipboard_linked_mod());
                    self.set_screen(Screen::Installed);
                }
            }
            ClipboardTarget::DeadlockerPage { slug } => {
                let url = format!("https://deadlocker.net/mods/{slug}");
                self.installed
                    .open_local_modal(&url, i18n::installed_clipboard_deadlocker_mod());
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::RegistryDescriptor { url } => {
                self.browse.close_detail();
                self.browse.open_registries();
                self.settings_ui.add_source_input = TextEdit::new(&url);
                self.set_screen(Screen::Browse);
                self.review_custom_source();
            }
            ClipboardTarget::DirectDownload { url } => {
                self.installed.open_local_modal(&url, "");
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::LocalModFile { path } => {
                self.installed
                    .open_local_modal(&path, local_suggested_name.as_deref().unwrap_or(""));
                self.set_screen(Screen::Installed);
            }
            ClipboardTarget::GameBananaCollection { id } => {
                let url = format!("https://gamebanana.com/collections/{id}");
                self.open_profiles_share_import(&url);
            }
            ClipboardTarget::GrimoireShareCode { code } => {
                self.open_profiles_share_import(&code);
            }
            ClipboardTarget::WebUrl { url } => {
                let needle = url.trim().trim_end_matches('/');
                if let Some(id) = self
                    .browse
                    .bundle
                    .mods
                    .iter()
                    .find(|m| {
                        m.remote_url
                            .as_deref()
                            .is_some_and(|r| r.trim().trim_end_matches('/') == needle)
                    })
                    .map(|m| m.id.clone())
                {
                    self.open_browse_mod(&id);
                    return;
                }
                let url_origin = shiv_api::origin_of(&url);
                if let Some(src) = self.settings_ui.saved_sources.iter().find(|src| {
                    src.descriptor_url.trim().trim_end_matches('/') == needle
                        || url_origin.as_deref() == Some(src.origin.trim().trim_end_matches('/'))
                }) {
                    let key = SourceKey::Added {
                        origin: src.origin.clone(),
                        source_id: src.source_id.clone(),
                    };
                    self.set_browse_source(key);
                    self.browse.close_detail();
                    self.set_screen(Screen::Browse);
                    return;
                }
                if !self.boot.is_sample() && self.browse.status == LoadStatus::Loading {
                    self.pending_clipboard = Some(ResolvedClipboard {
                        target: ClipboardTarget::WebUrl { url },
                        local_suggested_name,
                    });
                }
            }
        }
    }
}

fn setup_state(s: &mut State, waker: Waker) {
    s.browse.thumbs.set_waker(waker.clone());
    s.browse.hero_icons.set_waker(waker.clone());
    s.browse.gallery_thumbs.set_waker(waker.clone());
    s.complock.preview_pool.set_waker(waker);
}

fn poll_state(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    changed |= s.browse.drain_completed(s.screen == Screen::Installed);
    if !s.browse.is_scroll_settled()
        && (s.browse.thumbs.has_completed()
            || s.browse.deferred_thumb_fetch.load(Ordering::Relaxed))
    {
        tx.wake_after(Duration::from_millis(140));
    } else if s.browse.deferred_thumb_fetch.swap(false, Ordering::Relaxed) {
        changed = true;
    }
    if s.screen == Screen::Browse
        && s.browse.selected_id.is_none()
        && let Some((target_y, attempts)) = s.browse.pending_restore_scroll_y
    {
        tx.scroll_to_y("browse-scroll", target_y);
        if attempts > 1 {
            s.browse.pending_restore_scroll_y = Some((target_y, attempts - 1));
            tx.wake_after(Duration::from_millis(16));
        } else {
            s.browse.pending_restore_scroll_y = None;
        }
    }
    changed |= s.complock.drain_completed();
    if s.boot.is_live() && matches!(s.probe, ActiveProbe::None) {
        changed |= s.launch.poll_blink(std::time::Instant::now(), tx);
    }
    if s.settings_ui.theme_picker.has_pending_timer() {
        changed |= s.dispatch_theme_picker(
            ThemePickerEvent::Tick {
                now: std::time::Instant::now(),
            },
            tx,
        );
    }
    if !s.boot.is_sample()
        && s.boot.is_live()
        && s.app_settings.auto_check_updates
        && !s.launch.running
        && s.updater.periodic_check_due(Duration::from_hours(1))
        && let Some(handle) = s.handle.clone()
    {
        updater::check_for_updates(
            s,
            true,
            Arc::clone(&s.pack_store),
            |st| &mut st.updater,
            None,
            Some(handle),
        );
    }

    if s.browse.status == LoadStatus::Ready {
        let finished = match &s.probe {
            ActiveProbe::None => false,
            ActiveProbe::Scroll(_) => {
                let max_y = f32::from_bits(s.browse.max_scroll_bits.load(Ordering::Relaxed));
                s.probe.start_scroll(max_y, tx)
            }
            ActiveProbe::Search(_) => {
                let mut hit = false;
                let done = {
                    let browse = &mut s.browse;
                    s.probe.step_search(tx, |prefix| {
                        prefix.clone_into(&mut browse.search.text);
                        browse.apply_filter();
                        hit = true;
                    })
                };
                changed |= hit;
                done
            }
        };
        if finished && let Some(handle) = &s.handle {
            handle.quit();
        }
    }
    changed
}

fn main() {
    tune_allocator();

    let api_url = std::env::var("SHIV_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.to_owned());
    let cli_runner::StartupLaunch {
        uri: startup_uri,
        _instance_guard,
    } = cli_runner::dispatch_before_gui(&api_url);
    let probe_mode = probe::frame_probe_mode(std::env::var_os("SHIV_FRAME_PROBE").as_deref());
    let wait_for_scroll = std::env::var("SHIV_SCROLL_SECS").is_ok_and(|v| v.parse::<u64>().is_ok());
    let recorder = (probe_mode != FrameProbeMode::Off)
        .then(|| FrameRecorder::new(probe_mode, wait_for_scroll));
    let perf_recorder =
        probe::start_perf_recorder_from_env().map(|rec| Rc::new(RefCell::new(Some(rec))));

    let active_probe = if let Some(scroll) = ScrollProbe::from_env(recorder.clone()) {
        ActiveProbe::Scroll(scroll)
    } else if let Some(search) = SearchProbe::from_env(recorder.clone()) {
        ActiveProbe::Search(search)
    } else {
        ActiveProbe::None
    };

    let spec = AppSpec {
        scenes: scenes::scene_table(),
        families: (DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY),
        min_size: Some((MIN_WINDOW_W, MIN_WINDOW_H)),
        setup: Some(setup_state),
        poll: Some(poll_state),
        ..AppSpec::new(
            "Shiv (Rune)",
            (1320.0, 840.0),
            || unreachable!(),
            shell::view,
        )
    };

    let init_probe = RefCell::new(Some(active_probe));
    let mut app = App::new(spec)
        .gpu_memory_policy(GpuMemoryPolicy::Manual {
            block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024),
        })
        .frame_latency(1)
        .task_pool_keep_threads(0)
        .trim_c_heap_at_rest(true)
        .on_focus(on_window_focus)
        .on_visibility(|st: &mut State, visible, _| {
            if !st.boot.is_sample() {
                st.complock.set_window_visible(visible);
            }
        })
        .on_key_capture(on_key_capture_event)
        .on_file_drag(|st: &mut State, over, _| {
            st.installed.drag_hovering = over;
        })
        .init(move || {
            let probe = init_probe.borrow_mut().take().unwrap_or(ActiveProbe::None);
            State::minimal(api_url.clone(), startup_uri.clone(), probe)
        });

    if recorder.is_some() || perf_recorder.is_some() {
        let rec_frame = recorder.clone();
        let perf_frame = perf_recorder.clone();
        app = app.on_frame_encoded(move |frame| {
            if let Some(rec) = &rec_frame {
                rec.borrow_mut().record(frame);
            }
            if let Some(prec) = &perf_frame
                && let Some(r) = prec.borrow().as_ref()
            {
                let _ = r.record(probe::to_perf_frame(frame));
            }
        });
    }

    let handle = app.handle();
    app = app.on_ready(move |_| {
        let ready_handle = handle.clone();
        handle.update(move |s, _| {
            s.boot_from_ready(ready_handle);
        });
    });

    app.run();

    if let Some(rec) = recorder {
        rec.borrow_mut().report();
    }
    if let Some(prec) = perf_recorder
        && let Some(r) = prec.borrow_mut().take()
    {
        let _ = r.shutdown();
    }
}
