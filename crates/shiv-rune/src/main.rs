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
mod theme;
mod thumbs_pool;
mod ui_kit;
mod updater;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{App, AppHandle, AppSpec, GpuMemoryPolicy, Key, TextEdit, Tx, Waker};
use shiv_api::{
    Client, GameBananaClient, ModDto, NativeListing, NativeSourceClient, fetch_hero_icons,
    is_https_or_loopback,
};
use shiv_app::builder_bridge::{
    BuilderBridge, BuilderInstallAction, BuilderInstallEvent, BuilderKind, PendingBuilderUpload,
};
use shiv_app::catalog_cache;
use shiv_app::game_locator::{locate_game, set_game_root_override};
use shiv_app::ipc::InstanceServer;
use shiv_app::link_target::{ClipboardTarget, LinkTarget, classify};
use shiv_app::pack_store::PackStore;
use shiv_app::rpc::{RpcConfig, RpcController, RpcStatus};
use shiv_app::runtime::{
    SerialWriter, open_system_link, release_freed_memory, spawn_open_link, spawn_worker,
    tune_allocator,
};
use shiv_app::source_filter::{self, SourceKey};
use shiv_core::activity::{self as core_activity, ActivityKind};
use shiv_core::registry::{AddedSource, Registry};
use shiv_core::settings::{
    self as core_settings, AppSettings, HeroPortraitStyle, NavLayout, StartupScreen,
};
use shiv_core::steam_user::{TrackerSite, discover_accounts, parse_account_id};

use crate::activity::{ActivityState, RetryTarget};
use crate::browse::{
    BrowseState, BrowseViewMode, CatalogBundle, LoadStatus, build_catalog_bundle,
    native_listing_to_mod_dto,
};
use crate::clipboard::{ClipboardState, ResolvedClipboard};
use crate::complock::CompLockState;
use crate::conflict::ConflictState;
use crate::crosshair::CrosshairState;
use crate::i18n::LangPref;
use crate::installed::InstalledState;
use crate::launch::LaunchState;
use crate::os_theme::OmarchyTheme;
use crate::performance::PerfState;
use crate::prefs::{AppSettingsSaver, PrefsSaver, UiPrefs};
use crate::probe::{ActiveProbe, FrameProbeMode, FrameRecorder, ScrollProbe, SearchProbe};
use crate::profiles::ProfilesState;
use crate::repair::RepairState;
use crate::settings::{HiddenSection, SettingsUiState};
use crate::theme::{CachedTheme, ColorMode, ThemeId};
use crate::updater::UpdaterState;

const DEFAULT_API_URL: &str = "https://api.deadlockmods.app/api";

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

struct SourceLoadResult {
    detected: Option<PathBuf>,
    saved: Vec<AddedSource>,
    loaded: Vec<(AddedSource, Vec<ModDto>)>,
    raw_listings: Vec<(AddedSource, NativeListing)>,
    counts: BTreeMap<(String, String), usize>,
}

struct AppliedSourceData {
    detected: Option<PathBuf>,
    saved: Vec<AddedSource>,
    bundle: CatalogBundle,
    raw_listings: Vec<(AddedSource, NativeListing)>,
    counts: BTreeMap<(String, String), usize>,
}

struct SourceMeta {
    detected: Option<PathBuf>,
    saved: Vec<AddedSource>,
    raw_listings: Vec<(AddedSource, NativeListing)>,
    counts: BTreeMap<(String, String), usize>,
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

#[allow(clippy::struct_excessive_bools)]
pub(crate) struct State {
    api_url: String,
    screen: Screen,
    pack_store: Arc<PackStore>,
    prefs: UiPrefs,
    prefs_saver: PrefsSaver,
    app_settings: AppSettings,
    app_saver: AppSettingsSaver,
    source_writer: SerialWriter,
    rpc_controller: RpcController,
    settings_ui: SettingsUiState,
    browse: BrowseState,
    installed: InstalledState,
    crosshair: CrosshairState,
    complock: CompLockState,
    perf: PerfState,
    repair: RepairState,
    profiles: ProfilesState,
    activity: ActivityState,
    conflict: ConflictState,
    launch: LaunchState,
    updater: UpdaterState,
    clipboard: ClipboardState,
    pending_clipboard: Option<ResolvedClipboard>,
    pending_uri: Option<String>,
    instance_server: Option<Arc<InstanceServer>>,
    omarchy_theme: Option<OmarchyTheme>,
    #[cfg(target_os = "linux")]
    omarchy_refreshing: bool,
    theme_cache: RefCell<Option<CachedTheme>>,
    is_sample: bool,
    boot_started: bool,
    load_started: bool,
    builder_bridge: Arc<Mutex<Option<Arc<BuilderBridge>>>>,
    pub(crate) pending_builder_upload: Option<PendingBuilderModal>,
    handle: Option<AppHandle<State>>,
    probe: ActiveProbe,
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
            is_sample: false,
            boot_started: false,
            load_started: false,
            builder_bridge: Arc::new(Mutex::new(None)),
            pending_builder_upload: None,
            handle: None,
            probe,
        }
    }

    #[cfg(test)]
    fn new_for_test() -> Self {
        let mut s = Self::minimal(DEFAULT_API_URL.to_owned(), None, ActiveProbe::None);
        scenes::load_browse_dark(&mut s);
        s
    }

    pub(crate) fn apply_scene_prefs(&mut self, prefs: UiPrefs) {
        self.prefs = prefs;
        i18n::apply_locale(prefs.lang);
    }

    fn save_app_settings(&self) {
        if !self.is_sample {
            self.app_saver.schedule_save(self.app_settings.clone());
        }
    }

    fn has_active_modal(&self) -> bool {
        self.pending_builder_upload.is_some()
            || self.launch.dialog_open
            || self.conflict.has_modal()
            || self.browse.download_picker.is_some()
            || self.browse.registries_modal_open
            || self.repair.has_modal()
            || self.profiles.has_modal()
            || self.installed.has_modal()
    }

    fn set_screen(&mut self, next: Screen) {
        if self.screen == next {
            return;
        }
        if self.screen == Screen::Browse && next != Screen::Browse {
            self.browse.close_menus();
        }
        if !self.is_sample && self.screen == Screen::CompLock {
            self.complock.trim_previews();
        }
        if !self.is_sample && self.screen == Screen::Performance {
            self.perf.drop_heavy_caches();
        }
        self.screen = next;
        if !self.is_sample && next == Screen::CompLock {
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

    fn refresh_complock_pack(&mut self, force: bool) {
        if self.is_sample || !matches!(self.probe, ActiveProbe::None) {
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

    fn open_builder(&mut self, kind: BuilderKind) {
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

    fn open_builder_restore_modal(&mut self, mod_id: String, fallback_name: String) {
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

    fn update_installed_mod(&mut self, id: String) {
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

    fn close_settings_dropdowns(&mut self) {
        self.settings_ui.startup_dropdown_open = false;
        self.settings_ui.lang_dropdown_open = false;
        self.settings_ui.rpc_portrait_dropdown_open = false;
        self.settings_ui.rpc_profile_dropdown_open = false;
    }

    fn toggle_startup_dropdown(&mut self) {
        let next = !self.settings_ui.startup_dropdown_open;
        self.close_settings_dropdowns();
        self.settings_ui.startup_dropdown_open = next;
    }

    fn close_startup_dropdown(&mut self) {
        self.settings_ui.startup_dropdown_open = false;
    }

    fn toggle_lang_dropdown(&mut self) {
        let next = !self.settings_ui.lang_dropdown_open;
        self.close_settings_dropdowns();
        self.settings_ui.lang_dropdown_open = next;
    }

    fn close_lang_dropdown(&mut self) {
        self.settings_ui.lang_dropdown_open = false;
    }

    fn toggle_rpc_portrait_dropdown(&mut self) {
        let next = !self.settings_ui.rpc_portrait_dropdown_open;
        self.close_settings_dropdowns();
        self.settings_ui.rpc_portrait_dropdown_open = next;
    }

    fn close_rpc_portrait_dropdown(&mut self) {
        self.settings_ui.rpc_portrait_dropdown_open = false;
    }

    fn toggle_rpc_profile_dropdown(&mut self) {
        let next = !self.settings_ui.rpc_profile_dropdown_open;
        self.close_settings_dropdowns();
        self.settings_ui.rpc_profile_dropdown_open = next;
    }

    fn close_rpc_profile_dropdown(&mut self) {
        self.settings_ui.rpc_profile_dropdown_open = false;
    }

    fn sync_discord_rpc(&mut self) {
        if self.is_sample {
            self.settings_ui.rpc_status = if self.app_settings.discord_rpc.enabled {
                RpcStatus::Idle
            } else {
                RpcStatus::Disabled
            };
            return;
        }
        let console_log = self.launch.console_log.clone().or_else(|| {
            self.settings_ui
                .detected_game_path
                .as_ref()
                .map(|root| shiv_core::game::GamePaths::from_root(root.clone()).console_log())
        });
        let account_id_override = self
            .app_settings
            .tracker
            .player_id_override
            .as_deref()
            .and_then(parse_account_id);
        let detected_account_id = self
            .settings_ui
            .steam_accounts
            .first()
            .map(|a| a.account_id);
        let config = RpcConfig {
            settings: self.app_settings.discord_rpc.clone(),
            account_id_override,
            detected_account_id,
        };
        let handle = self.handle.clone();
        let on_status: Arc<dyn Fn(RpcStatus) + Send + Sync> = Arc::new(move |status| {
            if let Some(ref h) = handle {
                h.update(move |s, _| {
                    s.settings_ui.rpc_status = status;
                });
            }
        });
        if !config.settings.enabled {
            self.settings_ui.rpc_status = RpcStatus::Disabled;
        } else if !self.launch.running || console_log.is_none() {
            self.settings_ui.rpc_status = RpcStatus::Idle;
        }
        self.rpc_controller
            .sync(self.launch.running, console_log, config, on_status);
    }

    fn set_rpc_enabled(&mut self, on: bool) {
        if self.app_settings.discord_rpc.enabled != on {
            self.app_settings.discord_rpc.enabled = on;
            self.save_app_settings();
            self.sync_discord_rpc();
            if on && !self.is_sample && !self.launch.running {
                launch::check_health(self, true, launch_hooks());
            }
        }
    }

    fn set_rpc_show_hero_image(&mut self, on: bool) {
        if self.app_settings.discord_rpc.show_hero_image != on {
            self.app_settings.discord_rpc.show_hero_image = on;
            self.save_app_settings();
            self.sync_discord_rpc();
        }
    }

    fn set_rpc_show_match_timer(&mut self, on: bool) {
        if self.app_settings.discord_rpc.show_match_timer != on {
            self.app_settings.discord_rpc.show_match_timer = on;
            self.save_app_settings();
            self.sync_discord_rpc();
        }
    }

    fn set_rpc_portrait_style(&mut self, style: HeroPortraitStyle) {
        if self.app_settings.discord_rpc.hero_portrait_style != style {
            self.app_settings.discord_rpc.hero_portrait_style = style;
            self.save_app_settings();
            self.sync_discord_rpc();
        }
    }

    fn set_rpc_profile_site(&mut self, site: Option<TrackerSite>) {
        if self.app_settings.discord_rpc.profile_button_site != site {
            self.app_settings.discord_rpc.profile_button_site = site;
            self.save_app_settings();
            self.sync_discord_rpc();
        }
    }

    fn copy_rpc_steam_cmd(&mut self) {
        if self.is_sample {
            self.settings_ui.rpc_cmd_copied = true;
            return;
        }
        let cmd = self.settings_ui.rpc_steam_launch_cmd.clone();
        clipboard::copy_text(cmd, self.handle.clone(), |s, res| {
            s.settings_ui.rpc_cmd_copied = res.is_ok();
        });
    }

    fn open_registries_in_browse(&mut self) {
        self.browse.close_detail();
        self.browse.registries_modal_open = true;
        self.set_screen(Screen::Browse);
    }

    fn set_mode(&mut self, mode: ColorMode, tx: &mut Tx) {
        if self.prefs.mode != mode {
            self.prefs.mode = mode;
            tx.set_color_scheme(mode.to_rune());
            if !self.is_sample {
                self.prefs_saver.schedule_save(self.prefs);
            }
        }
    }

    fn set_theme(&mut self, theme: ThemeId) {
        if self.prefs.theme != theme {
            self.prefs.theme = theme;
            if !self.is_sample {
                self.prefs_saver.schedule_save(self.prefs);
            }
        }
    }

    fn set_lang(&mut self, lang: LangPref) {
        self.prefs.lang = lang;
        i18n::apply_locale(lang);
        if !self.is_sample {
            self.prefs_saver.schedule_save(self.prefs);
        }
    }

    fn set_startup_screen(&mut self, startup: StartupScreen) {
        if self.app_settings.startup_screen != startup {
            self.app_settings.startup_screen = startup;
            self.save_app_settings();
        }
    }

    fn set_show_nsfw_default(&mut self, show: bool) {
        if self.app_settings.show_nsfw_by_default != show {
            self.app_settings.show_nsfw_by_default = show;
            self.browse.set_show_nsfw(show);
            self.installed.show_nsfw = show;
            self.save_app_settings();
        }
    }

    fn set_browse_nsfw(&mut self, show: bool) {
        self.browse.set_show_nsfw(show);
    }

    fn toggle_browse_favorite(&mut self, mod_id: String) {
        if !self.app_settings.favorite_mods.remove(&mod_id) {
            self.app_settings.favorite_mods.insert(mod_id);
        }
        self.browse.favorites = self.app_settings.favorite_mods.clone();
        self.browse.apply_filter();
        self.save_app_settings();
    }

    fn set_browse_view_mode(&mut self, mode: BrowseViewMode) {
        self.browse.set_view_mode(mode);
        let list_view = mode == BrowseViewMode::List;
        if self.prefs.browse_list_view != list_view {
            self.prefs.browse_list_view = list_view;
            if !self.is_sample {
                self.prefs_saver.schedule_save(self.prefs);
            }
        }
    }

    fn toggle_sidebar_collapsed(&mut self) {
        self.prefs.sidebar_collapsed = !self.prefs.sidebar_collapsed;
        if !self.is_sample {
            self.prefs_saver.schedule_save(self.prefs);
        }
    }

    fn set_nav_layout(&mut self, layout: NavLayout) {
        if self.app_settings.nav_layout != layout {
            self.app_settings.nav_layout = layout;
            self.save_app_settings();
        }
    }

    fn toggle_section(&mut self, section: HiddenSection, show: bool) {
        let hide = !show;
        let hidden = &mut self.app_settings.hidden;
        let fallback_screen = match section {
            HiddenSection::Crosshair => {
                hidden.crosshair = hide;
                Some(Screen::Crosshair)
            }
            HiddenSection::CompLock => {
                hidden.complock = hide;
                Some(Screen::CompLock)
            }
            HiddenSection::Performance => {
                hidden.performance = hide;
                Some(Screen::Performance)
            }
            HiddenSection::Repair => {
                hidden.repair = hide;
                Some(Screen::Repair)
            }
            HiddenSection::Profiles => {
                hidden.profiles = hide;
                Some(Screen::Profiles)
            }
            HiddenSection::Activity => {
                hidden.activity = hide;
                Some(Screen::Activity)
            }
            HiddenSection::TrackerLinks => {
                hidden.tracker_links = hide;
                None
            }
        };
        if hide && fallback_screen == Some(self.screen) {
            if self.screen == Screen::CompLock {
                self.complock.trim_previews();
            }
            self.screen = Screen::Browse;
        }
        self.save_app_settings();
    }

    fn set_auto_updates(&mut self, on: bool) {
        if self.app_settings.auto_check_updates != on {
            self.app_settings.auto_check_updates = on;
            self.save_app_settings();
        }
    }

    fn set_auto_fix_mods(&mut self, on: bool) {
        if self.app_settings.auto_fix_mods != on {
            self.app_settings.auto_fix_mods = on;
            self.save_app_settings();
        }
    }

    fn set_close_on_launch(&mut self, on: bool) {
        if self.app_settings.close_on_launch != on {
            self.app_settings.close_on_launch = on;
            self.save_app_settings();
        }
    }

    fn toggle_uri_handler(&mut self) {
        if self.is_sample || self.settings_ui.uri_busy {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let unregister = self.settings_ui.uri_registered;
        self.settings_ui.uri_busy = true;
        self.settings_ui.uri_error = None;
        spawn_worker(
            "shiv-rune-uri-reg",
            move || -> Result<bool, String> {
                if unregister {
                    shiv_core::uri_handler::unregister().map_err(|e| e.to_string())?;
                    Ok(false)
                } else {
                    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                    shiv_core::uri_handler::register(&exe).map_err(|e| e.to_string())?;
                    Ok(true)
                }
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.uri_busy = false;
                    match res {
                        Ok(Ok(registered)) => {
                            s.settings_ui.uri_registered = registered;
                            s.settings_ui.uri_error = None;
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.uri_error = Some(err);
                        }
                    }
                });
            },
        );
    }

    fn set_browse_source(&mut self, key: SourceKey) {
        self.browse.set_source(key.clone());
        if !self.is_sample {
            self.source_writer.spawn_save(
                "shiv-rune-src-filter",
                move || {
                    source_filter::save(&key);
                    Ok(())
                },
                |_| {},
            );
        }
    }

    fn set_gamebanana_enabled(&mut self, enabled: bool) {
        if self.browse.gamebanana_enabled != enabled {
            self.browse.gamebanana_enabled = enabled;
            self.browse.refresh_active_sources();
            if !self.is_sample {
                self.source_writer.spawn_save(
                    "shiv-rune-gb-filter",
                    move || {
                        source_filter::save_gamebanana_enabled(enabled);
                        Ok(())
                    },
                    |_| {},
                );
            }
        }
    }

    fn check_updates_manual(&mut self) {
        if self.is_sample {
            return;
        }
        updater::check_for_updates(
            self,
            false,
            Arc::clone(&self.pack_store),
            |s| &mut s.updater,
            Some(Self::clear_update_dismissal),
            self.handle.clone(),
        );
    }

    fn dismiss_update_toast(&mut self, tag: String) {
        if self.app_settings.dismissed_update_tag.as_deref() != Some(tag.as_str()) {
            self.app_settings.dismissed_update_tag = Some(tag);
            self.save_app_settings();
        }
    }

    fn clear_update_dismissal(&mut self, tag: &str) {
        if self.app_settings.dismissed_update_tag.as_deref() == Some(tag) {
            self.app_settings.dismissed_update_tag = None;
            self.save_app_settings();
        }
    }

    fn open_updates_settings(&mut self) {
        self.set_screen(Screen::Settings);
    }

    fn apply_update(&mut self) {
        if !self.is_sample {
            updater::start_apply(self, |s| &mut s.updater, self.handle.clone());
        }
    }

    fn restart_update(&mut self) {
        if !self.is_sample {
            updater::restart_if_ready(self, |s| &mut s.updater);
        }
    }

    fn browse_game_path(&mut self) {
        if self.is_sample {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        spawn_worker(
            "shiv-rune-game-picker",
            || rfd::FileDialog::new().pick_folder(),
            move |res| {
                if let Ok(Some(folder)) = res {
                    handle.update(move |s, _| {
                        s.settings_ui.game_path_input = TextEdit::new(folder.to_string_lossy());
                        s.apply_game_path();
                    });
                }
            },
        );
    }

    fn apply_game_path(&mut self) {
        let trimmed = self.settings_ui.game_path_input.text.trim().to_owned();
        let next = (!trimmed.is_empty()).then_some(trimmed);
        self.app_settings.game_path_override.clone_from(&next);
        set_game_root_override(next.as_deref().map(PathBuf::from));
        self.save_app_settings();
        self.reload_game_and_sources();
        self.on_mods_changed();
    }

    fn reset_game_path(&mut self) {
        self.settings_ui.game_path_input = TextEdit::new("");
        self.app_settings.game_path_override = None;
        set_game_root_override(None);
        self.save_app_settings();
        self.reload_game_and_sources();
        self.on_mods_changed();
    }

    fn rescan_steam(&mut self) {
        if self.is_sample {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        spawn_worker("shiv-rune-steam-rescan", discover_accounts, move |res| {
            if let Ok(accounts) = res {
                handle.update(move |s, _| {
                    s.settings_ui.steam_accounts = accounts;
                    s.sync_discord_rpc();
                });
            }
        });
    }

    fn apply_steam_id(&mut self) {
        let trimmed = self.settings_ui.steam_id_input.text.trim();
        if trimmed.is_empty() {
            self.app_settings.tracker.player_id_override = None;
            self.save_app_settings();
            self.sync_discord_rpc();
        } else if parse_account_id(trimmed).is_some() {
            self.app_settings.tracker.player_id_override = Some(trimmed.to_owned());
            self.save_app_settings();
            self.sync_discord_rpc();
        }
    }

    fn clear_steam_id(&mut self) {
        self.settings_ui.steam_id_input = TextEdit::new("");
        self.app_settings.tracker.player_id_override = None;
        self.save_app_settings();
        self.sync_discord_rpc();
    }

    fn pick_steam_account(&mut self, account_id: u32) {
        let id_str = account_id.to_string();
        self.settings_ui.steam_id_input = TextEdit::new(&id_str);
        self.app_settings.tracker.player_id_override = Some(id_str);
        self.save_app_settings();
        self.sync_discord_rpc();
    }

    fn toggle_tracker_site(&mut self, site: TrackerSite, visible: bool) {
        self.app_settings.tracker.set_site_visible(site, visible);
        self.save_app_settings();
    }

    fn apply_source_bundle(&mut self, data: AppliedSourceData) {
        self.settings_ui.detected_game_path = data.detected;
        self.settings_ui.game_path_error = None;
        self.settings_ui.saved_sources = data.saved;
        self.settings_ui.source_counts = data.counts;
        self.browse
            .apply_source_bundle(data.bundle, data.raw_listings);
        if self.screen == Screen::Installed || !self.installed.rows.is_empty() {
            installed::reload(self, false, installed_hooks());
        }
        self.flush_pending_clipboard();
    }

    fn reload_game_and_sources(&mut self) {
        if self.is_sample {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-sources",
            move || -> Result<AppliedSourceData, String> {
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                })
            },
            move |res| {
                handle.update(move |s, _| match res {
                    Ok(Ok(data)) => s.apply_source_bundle(data),
                    Ok(Err(err)) | Err(err) => {
                        s.settings_ui.detected_game_path = None;
                        s.settings_ui.game_path_error = Some(err);
                    }
                });
            },
        );
    }

    fn review_custom_source(&mut self) {
        let url = self.settings_ui.add_source_input.text.trim().to_owned();
        if url.is_empty() || self.settings_ui.add_source_busy {
            return;
        }
        if !is_https_or_loopback(&url) {
            self.settings_ui.add_source_status = Some(i18n::settings_sources_err_https().into());
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        self.settings_ui.pending_source_review = None;
        self.settings_ui.add_source_status = Some(i18n::sources_adding().to_owned());
        let started = spawn_worker(
            "shiv-rune-review-source",
            move || {
                let client = NativeSourceClient::new();
                client.fetch_descriptor(&url).map_err(|e| e.to_string())
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(desc)) => {
                            s.settings_ui.add_source_status = None;
                            s.settings_ui.pending_source_review = Some(desc);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.add_source_status = Some(err);
                        }
                    }
                });
            },
        );
        if !started {
            self.settings_ui.add_source_busy = false;
            self.settings_ui.add_source_status = Some(i18n::settings_sources_err_spawn().into());
        }
    }

    fn confirm_custom_source(&mut self) {
        let Some(desc) = self.settings_ui.pending_source_review.take() else {
            return;
        };
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-confirm-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let origin = shiv_api::origin_of(&desc.descriptor_url).unwrap_or_default();
                let added = AddedSource {
                    descriptor_url: desc.descriptor_url,
                    origin,
                    source_id: desc.source_id,
                    name: desc.name,
                    api_origins: desc.api_origins,
                    download_origins: desc.download_origins,
                    enabled: true,
                };
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.add(added).map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(data)) => {
                            s.settings_ui.add_source_input = TextEdit::new("");
                            s.settings_ui.add_source_status = None;
                            s.apply_source_bundle(data);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.add_source_status = Some(err);
                        }
                    }
                });
            },
        );
    }

    fn cancel_custom_source(&mut self) {
        self.settings_ui.pending_source_review = None;
        self.settings_ui.add_source_status = None;
    }

    fn toggle_custom_source(&mut self, origin: String, source_id: String, enabled: bool) {
        if let Some(src) = self
            .settings_ui
            .saved_sources
            .iter_mut()
            .find(|s| s.origin == origin && s.source_id == source_id)
        {
            src.enabled = enabled;
        }
        if self.is_sample {
            for span in &mut self.browse.bundle.source_spans {
                if span.source.origin == origin && span.source.source_id == source_id {
                    span.source.enabled = enabled;
                }
            }
            self.browse.refresh_active_sources();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-toggle-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.set_enabled(&origin, &source_id, enabled)
                    .map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    if let Ok(Ok(data)) = res {
                        s.apply_source_bundle(data);
                    }
                });
            },
        );
    }

    fn remove_custom_source(&mut self, origin: String, source_id: String) {
        if self.is_sample {
            self.settings_ui
                .saved_sources
                .retain(|s| !(s.origin == origin && s.source_id == source_id));
            self.browse.bundle.source_spans.retain(|span| {
                !(span.source.origin == origin && span.source.source_id == source_id)
            });
            self.browse.refresh_active_sources();
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-remove-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.remove(&origin, &source_id).map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(
                    &base_mods,
                    &base_meta,
                    catalog_len,
                    src.loaded,
                );
                Ok(AppliedSourceData {
                    detected: src.detected,
                    saved: src.saved,
                    bundle,
                    raw_listings: src.raw_listings,
                    counts: src.counts,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    if let Ok(Ok(data)) = res {
                        s.apply_source_bundle(data);
                    }
                });
            },
        );
    }

    fn boot_from_ready(&mut self, handle: AppHandle<State>) {
        self.handle = Some(handle.clone());
        if self.is_sample || self.boot_started {
            return;
        }
        self.boot_started = true;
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
                let instance_server = ipc_enabled
                    .then(|| {
                        InstanceServer::start(Arc::new(move |uri| {
                            ipc_handle.update(move |s, _| s.handle_incoming_uri(uri));
                        }))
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
            if !self.is_sample && self.screen == Screen::CompLock && next != Screen::CompLock {
                self.complock.trim_previews();
            }
            self.screen = next;
            if !self.is_sample && self.screen == Screen::CompLock {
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
        self.app_settings = boot.app_settings;
        self.omarchy_theme = boot.omarchy_theme;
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
    fn refresh_omarchy_theme(&mut self) {
        if self.is_sample
            || self.omarchy_refreshing
            || (self.prefs.theme != ThemeId::System && self.screen != Screen::Settings)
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
                handle.update(move |s, _| {
                    s.omarchy_refreshing = false;
                    if let Ok(next) = res
                        && s.omarchy_theme != next
                    {
                        s.omarchy_theme = next;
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
        if self.is_sample || self.load_started {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.load_started = true;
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
            self.load_started = false;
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

    fn retry_load(s: &mut Self) {
        s.browse.thumbs.clear();
        s.browse.thumb_pixels.clear_and_trim();
        s.load_started = false;
        s.start_live_load();
    }

    fn on_mods_changed(&mut self) {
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
    }

    fn on_profiles_switched(&mut self) {
        self.repair.invalidate_signature();
        self.repair.clear_review();
        self.on_mods_changed();
        if self.screen != Screen::Repair {
            repair::scan_if_needed(self, true, repair_hooks());
        }
        crosshair::reload(self, true, crosshair_hooks());
        self.reload_game_and_sources();
    }

    fn open_browse_mod(&mut self, mod_id: &str) {
        self.browse.open_catalog_detail(mod_id);
        self.set_screen(Screen::Browse);
    }

    fn open_local_detail(&mut self, name: String, vpks: Vec<(PathBuf, bool)>, ver: Option<String>) {
        self.browse.open_local_detail(name, vpks, ver);
        self.set_screen(Screen::Browse);
    }

    fn cancel_transfer(&mut self, key: &str) {
        if self.browse.active_installs.contains_key(key) {
            self.browse.cancel_install(key);
        }
        self.perf.cancel_pack(key);
        self.activity.mark_cancelling(key);
    }

    fn retry_transfer(&mut self, key: String, target: RetryTarget) {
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

    fn flush_pending_clipboard(&mut self) {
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
        if !self.is_sample && self.browse.status == LoadStatus::Loading {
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
        if let Some(m) = self.profiles.import_modal.as_mut() {
            m.tab = profiles::ImportTab::ShareCode;
        }
        self.profiles.import_share_code_input = TextEdit::new(input);
        profiles::worker::fetch_share_code(self, profiles_hooks());
    }

    fn open_clipboard_target(&mut self, resolved: ResolvedClipboard) {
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
                } else if !self.is_sample && self.browse.status == LoadStatus::Loading {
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
                self.browse.registries_modal_open = true;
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
                if !self.is_sample && self.browse.status == LoadStatus::Loading {
                    self.pending_clipboard = Some(ResolvedClipboard {
                        target: ClipboardTarget::WebUrl { url },
                        local_suggested_name,
                    });
                }
            }
        }
    }
}

pub(crate) fn browse_hooks() -> browse::Hooks<State> {
    browse::Hooks {
        read: |s| &s.browse,
        write: |s| &mut s.browse,
        read_tabs: |s| &s.browse.detail_tabs,
        write_tabs: |s| &mut s.browse.detail_tabs,
        edit: |s| &mut s.browse.search,
        edit_hero_search: |s| &mut s.browse.hero_search,
        edit_category_search: |s| &mut s.browse.category_search,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        api_url: |s| s.api_url.clone(),
        retry: State::retry_load,
        select_source: State::set_browse_source,
        toggle_nsfw: State::set_browse_nsfw,
        toggle_favorite: State::toggle_browse_favorite,
        set_view_mode: State::set_browse_view_mode,
        on_installed_changed: State::on_mods_changed,
    }
}

pub(crate) fn installed_hooks() -> installed::Hooks<State> {
    installed::Hooks {
        read: |s| &s.installed,
        write: |s| &mut s.installed,
        read_thumbs: |s| (&s.browse.thumbs, &s.browse.thumb_pixels),
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        pack_store: |s| Arc::clone(&s.pack_store),
        catalog_snapshot: |s| s.browse.mods_arc(),
        open_browse_mod: State::open_browse_mod,
        open_local_detail: State::open_local_detail,
        open_gb_link: |_, audio, id| {
            let segment = if audio { "sounds" } else { "mods" };
            let url = format!("https://gamebanana.com/{segment}/{id}");
            spawn_open_link("shiv-gb-link", url, Arc::new(open_system_link), |_| {});
        },
        open_repair: |s| s.set_screen(Screen::Repair),
        refresh_pack: State::refresh_complock_pack,
        update_browse_mod: State::update_installed_mod,
        open_builder: State::open_builder,
        on_mods_changed: State::on_mods_changed,
    }
}

pub(crate) fn complock_hooks() -> complock::Hooks<State> {
    complock::Hooks {
        write: |s| &mut s.complock,
        refresh_pack: |s| s.refresh_complock_pack(true),
        open_settings: |s| s.set_screen(Screen::Settings),
        open_builder: State::open_builder,
        restore_builder: State::open_builder_restore_modal,
    }
}

pub(crate) fn perf_hooks() -> performance::Hooks<State> {
    performance::Hooks {
        read: |s| &s.perf,
        write: |s| &mut s.perf,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        pack_store: |s| Arc::clone(&s.pack_store),
        on_installed_changed: State::on_mods_changed,
    }
}

pub(crate) fn crosshair_hooks() -> crosshair::Hooks<State> {
    crosshair::Hooks {
        write: |s| &mut s.crosshair,
        handle_of: |s| s.handle.clone(),
        account_override: |s| {
            let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
            s.app_settings.resolved_account_id(detected)
        },
        on_applied: State::on_mods_changed,
    }
}

pub(crate) fn repair_hooks() -> repair::Hooks<State> {
    repair::Hooks {
        write: |s| &mut s.repair,
        handle_of: |s| s.handle.clone(),
        set_auto_fix: State::set_auto_fix_mods,
        on_repair_changed: |s, summary, pkgs| {
            let detail = if pkgs.is_empty() {
                summary
            } else {
                format!("{summary} ({})", pkgs.join(", "))
            };
            s.activity.record_entry(
                ActivityKind::Repaired,
                i18n::repair_overlay_title(),
                detail,
                None,
                None,
                Some(i18n::repair_overlay_source().into()),
                Some("repair".into()),
                None,
            );
            s.on_mods_changed();
        },
        on_scan_updated: |s| {
            s.installed.set_health_map(s.repair.health_map());
            s.launch.fixable_mods = s.repair.safe_fixable_count();
        },
    }
}

pub(crate) fn profiles_hooks() -> profiles::Hooks<State> {
    profiles::Hooks {
        write: |s| &mut s.profiles,
        handle_of: |s| s.handle.clone(),
        api_url: |s| s.api_url.clone(),
        catalog_snapshot: |s| s.browse.mods_arc(),
        on_switched: State::on_profiles_switched,
        open_profiles_screen: |s| s.set_screen(Screen::Profiles),
    }
}

pub(crate) fn launch_hooks() -> launch::Hooks<State> {
    launch::Hooks {
        write: |s| &mut s.launch,
        handle_of: |s| s.handle.clone(),
        auto_fix_enabled: |s| s.app_settings.auto_fix_mods,
        close_on_launch: |s| s.app_settings.close_on_launch,
        open_repair: |s| s.set_screen(Screen::Repair),
        on_repair_finished: |s| {
            s.repair.invalidate_signature();
            repair::scan_if_needed(s, true, repair_hooks());
        },
        on_game_toggled: |s| {
            s.complock.set_game_running(s.launch.running);
            s.sync_discord_rpc();
            launch::check_health(s, true, launch_hooks());
        },
        use_condebug: |s| s.app_settings.discord_rpc.enabled,
    }
}

/// Worker body: format the Steam Launch Options command pointing at this executable.
fn format_steam_launch_cmd() -> String {
    let exe = std::env::current_exe()
        .ok()
        .map_or_else(|| "shiv".to_owned(), |p| p.display().to_string());
    if exe.contains(' ') {
        format!("\"{exe}\" --launch-with-command -- %command%")
    } else {
        format!("{exe} --launch-with-command -- %command%")
    }
}

pub(crate) fn activity_hooks() -> activity::Hooks<State> {
    activity::Hooks {
        write: |s| &mut s.activity,
        cancel_transfer: State::cancel_transfer,
        retry_transfer: State::retry_transfer,
    }
}

pub(crate) fn conflict_hooks() -> conflict::Hooks<State> {
    conflict::Hooks {
        write: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        on_resolved: State::on_mods_changed,
    }
}

/// Worker body: fetches enabled native-registry descriptors and catalogs.
fn fetch_sources_blocking() -> Result<SourceLoadResult, String> {
    let paths = locate_game().map_err(|e| e.to_string())?;
    let detected = Some(paths.root.clone());
    let reg = Registry::load(&paths).map_err(|e| e.to_string())?;
    let saved = reg.sources().to_vec();
    let client = NativeSourceClient::new();
    let mut loaded = Vec::new();
    let mut raw_listings = Vec::new();
    let mut counts = BTreeMap::new();
    for src in &saved {
        if !src.enabled {
            continue;
        }
        let Ok(desc) = client.fetch_descriptor(&src.descriptor_url) else {
            continue;
        };
        let Ok(listings) = client.fetch_catalog(&desc) else {
            continue;
        };
        let installables: Vec<NativeListing> = listings
            .into_iter()
            .filter(|l| !l.removed && l.installable())
            .collect();
        let dtos: Vec<ModDto> = installables
            .iter()
            .map(|l| native_listing_to_mod_dto(src, l))
            .collect();
        for l in installables {
            raw_listings.push((src.clone(), l));
        }
        counts.insert((src.origin.clone(), src.source_id.clone()), dtos.len());
        loaded.push((src.clone(), dtos));
    }
    Ok(SourceLoadResult {
        detected,
        saved,
        loaded,
        raw_listings,
        counts,
    })
}

fn setup_state(s: &mut State, waker: Waker) {
    s.browse.thumbs.set_waker(waker.clone());
    s.browse.hero_icons.set_waker(waker.clone());
    s.browse.gallery_thumbs.set_waker(waker.clone());
    s.complock.preview_pool.set_waker(waker);
}

fn poll_state(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.screen == Screen::Installed || s.browse.is_scroll_settled() {
        changed |= s.browse.drain_completed();
        if s.browse.deferred_thumb_fetch.swap(false, Ordering::Relaxed) {
            changed = true;
        }
    } else if s.browse.thumbs.has_completed()
        || s.browse.hero_icons.has_completed()
        || s.browse.gallery_thumbs.has_completed()
        || s.browse.deferred_thumb_fetch.load(Ordering::Relaxed)
    {
        tx.wake_after(Duration::from_millis(140));
    }
    changed |= s.complock.drain_completed();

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

fn handle_download_picker_key(
    picker: &browse::DownloadPickerModal,
    ev: &rune::KeyEvent,
    tx: &mut Tx,
) -> bool {
    const PICKER_KEY_STEP: f32 = 48.0;
    if tx.text_focused() || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    let cur = f32::from_bits(picker.scroll_y_bits.load(Ordering::Relaxed));
    let max = f32::from_bits(picker.max_scroll_bits.load(Ordering::Relaxed));
    match ev.key {
        Key::Down => {
            let raw = cur + PICKER_KEY_STEP;
            let next = if max > 0.0 { raw.min(max) } else { raw };
            picker
                .scroll_y_bits
                .store(next.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", next);
            true
        }
        Key::Up => {
            let next = (cur - PICKER_KEY_STEP).max(0.0);
            picker
                .scroll_y_bits
                .store(next.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", next);
            true
        }
        Key::PageDown => {
            tx.scroll_page("download-picker-scroll", 1);
            true
        }
        Key::PageUp => {
            tx.scroll_page("download-picker-scroll", -1);
            true
        }
        Key::Home => {
            picker
                .scroll_y_bits
                .store(0.0_f32.to_bits(), Ordering::Relaxed);
            tx.scroll_to_y("download-picker-scroll", 0.0);
            true
        }
        Key::End => {
            if max > 0.0 {
                picker.scroll_y_bits.store(max.to_bits(), Ordering::Relaxed);
            }
            tx.scroll_to_bottom_instant("download-picker-scroll");
            true
        }
        _ => false,
    }
}

fn on_key_capture_event(st: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        if let Some(modal) = st.pending_builder_upload.as_ref() {
            if !modal.busy {
                st.cancel_builder_upload();
            }
            return true;
        }
        if st.browse.download_picker.is_some() {
            st.browse.download_picker = None;
            return true;
        }
        if st.browse.registries_modal_open {
            st.browse.registries_modal_open = false;
            return true;
        }
        if st.settings_ui.startup_dropdown_open
            || st.settings_ui.lang_dropdown_open
            || st.settings_ui.rpc_portrait_dropdown_open
            || st.settings_ui.rpc_profile_dropdown_open
        {
            st.close_settings_dropdowns();
            return true;
        }
        if st.browse.open_menu.is_some() {
            st.browse.close_menus();
            return true;
        }
        if st.profiles.picker_open || st.profiles.has_modal() {
            st.profiles.close_modals();
            return true;
        }
        if st.repair.confirm.is_some() {
            st.repair.confirm = None;
            return true;
        }
        if st.installed.conflicts_modal_open {
            st.installed.conflicts_modal_open = false;
            return true;
        }
    }
    if let Some(picker) = &st.browse.download_picker
        && handle_download_picker_key(picker, ev, tx)
    {
        return true;
    }
    if !tx.text_focused()
        && !st.is_sample
        && !st.has_active_modal()
        && ev.is_command('v')
        && !ev.mods.shift
        && !ev.mods.alt
    {
        let handle = st.handle.clone();
        clipboard::trigger_paste(
            st,
            |s| &mut s.clipboard,
            handle,
            State::open_clipboard_target,
        );
        return true;
    }
    false
}

fn on_window_focus(st: &mut State, focused: bool, _tx: &mut Tx) {
    if st.is_sample {
        return;
    }
    st.complock.set_window_focused(focused);
    if !focused {
        return;
    }
    #[cfg(target_os = "linux")]
    st.refresh_omarchy_theme();
    if st.load_started && matches!(st.probe, ActiveProbe::None) {
        st.refresh_complock_pack(false);
        if matches!(st.screen, Screen::CompLock | Screen::Performance) {
            performance::refresh_disk_state(st, false, perf_hooks());
        } else if st.screen == Screen::Installed {
            installed::reload(st, false, installed_hooks());
        }
        if st.app_settings.discord_rpc.enabled && !st.launch.running {
            launch::check_health(st, false, launch_hooks());
        }
    }
}

fn main() {
    tune_allocator();

    let api_url = std::env::var("SHIV_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.to_owned());
    let startup_uri = cli_runner::dispatch_before_gui(&api_url);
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
        families: (
            "Inter, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, Liberation Sans, sans-serif",
            "JetBrains Mono, IBM Plex Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans Mono CJK JP, monospace",
        ),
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
        .on_focus(on_window_focus)
        .on_visibility(|st: &mut State, visible, _| {
            if !st.is_sample {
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::browse::{BrowseContentTab, CanonicalCategory, is_audio_mod, is_map_mod};
    use crate::complock::{
        CompLockSection, estimate_fps_gain, format_signed_pct, fov_degrees, fov_stock_box_ratio,
        fov_stops, fov_zoom_scale, resolve_manifest,
    };
    use crate::theme::{SystemThemeCtx, kit_for, palette, resolve_palette};
    use crate::thumbs_pool::ThumbPixels;
    use rune::{Color, Env, Runtime};
    use shiv_api::SortKey;

    static I18N_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(crate) fn lock_i18n() -> std::sync::MutexGuard<'static, ()> {
        I18N_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn test_runtime() -> Runtime<State> {
        let state = State::new_for_test();
        Runtime::new(
            state,
            shell::view,
            (1320.0, 840.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        )
    }

    #[test]
    fn sample_scene_virtual_rows_render_filter_category_and_detail() {
        let _i18n_guard = lock_i18n();
        let mut rt = test_runtime();
        rt.frame(0.0);

        assert!(rt.find("browse-scroll").is_some());
        assert!(rt.find("browse-tabs").is_some());
        assert!(rt.find("browse-hero-btn").is_some());
        assert!(rt.find("browse-cat-btn").is_some());
        assert!(rt.find("browse-filters-btn").is_some());
        assert!(rt.find("browse-favorites-btn").is_some());
        assert!(rt.find("mod-0").is_some());
        assert!(rt.find("mod-39").is_none());
        assert!(rt.find("tracker-deadlocklabs").is_some());
        assert!(rt.find("quick-theme").is_none());
        assert!(rt.find("quick-lang").is_none());

        // Toggle Grid <-> List view.
        let (lx, ly) = rt.find("browse-view-list").expect("list toggle");
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.05);
        assert_eq!(rt.state.browse.view_mode, BrowseViewMode::List);
        assert!(rt.find("mod-0").is_some());

        let (gx, gy) = rt.find("browse-view-grid").expect("grid toggle");
        rt.pointer_down(gx, gy);
        rt.pointer_up(gx, gy);
        rt.frame(0.08);
        assert_eq!(rt.state.browse.view_mode, BrowseViewMode::Grid);

        rt.update(|s, _| {
            s.browse.search.text = "bebop".into();
            s.browse.apply_filter();
        });
        rt.frame(0.1);
        assert_eq!(rt.state.browse.filtered.len(), 1);
        assert!(rt.find("mod-1").is_some());
        assert!(rt.find("mod-0").is_none());

        rt.update(|s, _| s.browse.clear_filters());
        let (sx, sy) = rt.find("tab-sounds").expect("sounds tab");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.15);
        assert_eq!(rt.state.browse.content_tab, BrowseContentTab::Sounds);
        assert!(!rt.state.browse.filtered.is_empty());
        assert!(
            rt.state
                .browse
                .filtered
                .iter()
                .all(|&idx| is_audio_mod(&rt.state.browse.bundle.mods[idx]))
        );

        let (mpx, mpy) = rt.find("tab-maps").expect("maps tab");
        rt.pointer_down(mpx, mpy);
        rt.pointer_up(mpx, mpy);
        rt.frame(0.18);
        assert_eq!(rt.state.browse.content_tab, BrowseContentTab::Maps);
        assert!(
            rt.state
                .browse
                .filtered
                .iter()
                .all(|&idx| is_map_mod(&rt.state.browse.bundle.mods[idx]))
        );

        let (tax, tay) = rt.find("tab-all").expect("all tab");
        rt.pointer_down(tax, tay);
        rt.pointer_up(tax, tay);
        rt.frame(0.2);
        assert_eq!(rt.state.browse.content_tab, BrowseContentTab::All);

        // Hero popover multi-select & active chip.
        let (hx, hy) = rt.find("browse-hero-btn").expect("hero trigger");
        rt.pointer_down(hx, hy);
        rt.pointer_up(hx, hy);
        rt.frame(0.22);
        let (hox, hoy) = rt.find("hero-opt-Haze").expect("Haze hero option");
        rt.pointer_down(hox, hoy);
        rt.pointer_up(hox, hoy);
        rt.frame(0.24);
        assert!(rt.state.browse.selected_heroes.contains("Haze"));
        assert!(rt.find("chip-hero-Haze").is_some());

        rt.update(|s, _| s.browse.clear_filters());
        rt.frame(0.26);

        // Category popover shows canonical categories only (never hero names).
        let (cx, cy) = rt.find("browse-cat-btn").expect("category trigger");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.28);
        assert!(rt.find("cat-opt-Haze").is_none());
        let (mx, my) = rt.find("cat-opt-models").expect("models category option");
        rt.pointer_down(mx, my);
        rt.pointer_up(mx, my);
        rt.frame(0.3);
        assert!(
            rt.state
                .browse
                .selected_categories
                .contains(&CanonicalCategory::Models)
        );
        assert!(rt.find("chip-cat-models").is_some());
        assert!(!rt.state.browse.filtered.is_empty());
        assert!(rt.state.browse.filtered.iter().all(|&idx| {
            rt.state.browse.bundle.row_meta[idx].canonical_category == CanonicalCategory::Models
        }));

        rt.update(|s, _| {
            s.browse.close_menus();
            s.browse.clear_filters();
            s.browse.set_sort(SortKey::Name);
        });
        rt.frame(0.32);
        assert_eq!(rt.state.browse.filtered.len(), 43);
        let first_idx = rt.state.browse.filtered[0];
        assert_eq!(
            rt.state.browse.bundle.mods[first_idx].name,
            "Bebop Brass Overhaul"
        );

        let (rx, ry) = rt.find("mod-1").expect("row visible");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(0.4);
        assert_eq!(rt.state.browse.selected_id.as_deref(), Some("mod-1"));
        assert!(rt.find("detail-root").is_some());
        assert!(rt.find("detail-desc-scroll").is_some());

        let (bx, by) = rt.find("back").expect("back button");
        rt.pointer_down(bx, by);
        rt.pointer_up(bx, by);
        rt.frame(0.5);
        assert_eq!(rt.state.browse.selected_id, None);
        assert!(rt.find("browse-scroll").is_some());
    }

    #[test]
    fn all_nine_screens_and_settings_tabs_render_and_switch_cleanly() {
        let _i18n_guard = lock_i18n();
        let mut rt = test_runtime();
        rt.frame(0.0);

        let screens = [
            ("nav-installed", Screen::Installed, "installed-root"),
            ("nav-crosshair", Screen::Crosshair, "crosshair-root"),
            ("nav-complock", Screen::CompLock, "complock-root"),
            ("nav-performance", Screen::Performance, "gameinfo-root"),
            ("nav-repair", Screen::Repair, "repair-root"),
            ("nav-activity", Screen::Activity, "activity-root"),
        ];
        for &(nav_key, expected_screen, root_key) in &screens {
            let (nx, ny) = rt.find(nav_key).expect(nav_key);
            rt.pointer_down(nx, ny);
            rt.pointer_up(nx, ny);
            rt.frame(0.1);
            assert_eq!(rt.state.screen, expected_screen);
            assert!(rt.find(root_key).is_some(), "missing {root_key}");
        }

        if shiv_core::profiles::supported() {
            let (px, py) = rt.find("nav-profiles").expect("nav-profiles");
            rt.pointer_down(px, py);
            rt.pointer_up(px, py);
            rt.frame(0.15);
            assert_eq!(rt.state.screen, Screen::Profiles);
            assert!(rt.find("profiles-root").is_some());
        }

        let (sx, sy) = rt.find("nav-settings").expect("settings nav");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.3);
        assert_eq!(rt.state.screen, Screen::Settings);

        assert!(rt.find("settings-lang-select").is_some());
        rt.update(|s, _| s.set_lang(LangPref::Fixed("ja")));
        rt.frame(0.4);
        assert_eq!(rt.state.prefs.lang, LangPref::Fixed("ja"));
        assert_eq!(i18n::active_id(), "ja");

        let (cx, cy) = rt
            .find("settings-show-crosshair")
            .expect("crosshair visibility chip");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.45);
        assert!(rt.state.app_settings.hidden.crosshair);

        let (dx, dy) = rt
            .find("tracker-toggle-deadchaps")
            .expect("deadchaps tracker chip");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(0.48);
        assert!(
            !rt.state
                .app_settings
                .tracker
                .is_site_visible(shiv_core::steam_user::TrackerSite::Deadchaps)
        );

        let (tx, ty) = rt.find("theme-complock").expect("complock card");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(0.5);
        assert_eq!(rt.state.prefs.theme, ThemeId::CompLock);
        assert!(rt.find("settings-game-apply").is_some());
        assert!(rt.find("settings-steam-apply").is_some());
        assert!(rt.find("settings-check-update").is_some());
        assert!(rt.find("settings-manage-registries").is_some());
        assert!(rt.find("settings-discord-rpc").is_some());
        assert!(rt.find("settings-rpc-enabled").is_some());
        assert!(rt.find("settings-rpc-portrait").is_some());
        assert!(rt.find("settings-rpc-profile").is_some());

        rt.update(|s, _| {
            s.set_rpc_enabled(true);
            s.set_rpc_show_match_timer(true);
            s.set_rpc_portrait_style(HeroPortraitStyle::Gloat);
            s.set_rpc_profile_site(Some(TrackerSite::Deadchaps));
        });
        rt.frame(0.55);
        assert!(rt.state.app_settings.discord_rpc.enabled);
        assert!(rt.state.app_settings.discord_rpc.show_match_timer);
        assert_eq!(
            rt.state.app_settings.discord_rpc.hero_portrait_style,
            HeroPortraitStyle::Gloat
        );
        assert_eq!(
            rt.state.app_settings.discord_rpc.profile_button_site,
            Some(TrackerSite::Deadchaps)
        );
        assert_eq!(rt.state.settings_ui.rpc_status, RpcStatus::Idle);

        rt.update(|s, _| s.open_registries_in_browse());
        rt.frame(0.6);
        assert_eq!(rt.state.screen, Screen::Browse);
        assert!(rt.state.browse.registries_modal_open);
        assert!(rt.find("settings-gb-switch").is_some());
        assert!(rt.find("src-card-community-pack").is_some());
        assert!(rt.find("settings-add-source-btn").is_some());
    }

    #[test]
    fn browse_hero_head_icons_render_on_cards_list_and_filter_popover() {
        let _i18n_guard = lock_i18n();
        let mut rt = test_runtime();
        let hero_url = "https://assets-bucket.deadlock-api.com/haze_sm.webp".to_owned();
        rt.update(|s, _| {
            s.browse.set_hero_icons(vec![shiv_api::HeroIconEntry {
                name: "Haze".into(),
                class_name: "hero_haze".into(),
                icon_url: hero_url.clone(),
            }]);
            s.browse
                .hero_icon_pixels
                .insert_with_blur(hero_url, 2, 2, vec![255; 16], None);
        });
        rt.frame(0.0);

        // Grid card renders the icon-only hero head badge.
        assert!(rt.find("row-hero-icon").is_some());

        // List row also renders the icon-only hero head badge.
        rt.update(|s, _| s.set_browse_view_mode(BrowseViewMode::List));
        rt.frame(0.1);
        assert!(rt.find("row-hero-icon").is_some());

        // Hero filter popover renders hero heads beside hero names, and trigger shows selected hero head.
        rt.update(|s, _| s.browse.toggle_menu(browse::BrowseMenu::Hero));
        rt.frame(0.2);
        assert!(rt.find("hero-opt-icon-Haze").is_some());

        rt.update(|s, _| s.browse.toggle_hero("Haze"));
        rt.frame(0.3);
        assert!(rt.find("browse-hero-trigger-icon-Haze").is_some());
    }

    #[test]
    fn sidebar_collapse_topbar_all_hidden_sections_and_damage_preview() {
        let _i18n_guard = lock_i18n();
        let mut rt = test_runtime();
        rt.frame(0.0);
        assert!(!rt.state.prefs.sidebar_collapsed);
        assert!(rt.find("nav-complock").is_some());

        let (sx, sy) = rt.find("sidebar-toggle").expect("sidebar toggle");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.1);
        assert!(rt.state.prefs.sidebar_collapsed);
        assert!(rt.find("nav-browse").is_some());
        assert!(rt.find("launch-btn").is_some());

        let (cx, cy) = rt.find("nav-complock").expect("complock nav");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.2);
        assert_eq!(rt.state.screen, Screen::CompLock);
        assert!(rt.find("complock-intro").is_some());
        assert!(rt.find("cl-hoppcx").is_none());
        assert!(rt.find("cl-jcstani").is_none());
        assert!(rt.find("cl-kofi").is_none());
        assert!(rt.find("complock-site-link").is_none());
        assert!(rt.find(shiv_core::complock::DISCORD_URL).is_some());
        assert!(rt.find("dmg-card-vanilla").is_some());
        assert!(rt.find("dmg-card-cumulative").is_some());
        assert!(rt.find("dmg-card-hidden").is_some());

        rt.update(|s, _| s.toggle_section(HiddenSection::CompLock, false));
        rt.frame(0.3);
        assert_eq!(rt.state.screen, Screen::Browse);
        assert!(rt.find("nav-complock").is_none());

        rt.update(|s, _| {
            s.toggle_section(HiddenSection::Crosshair, false);
            s.toggle_section(HiddenSection::Performance, false);
            s.toggle_section(HiddenSection::Repair, false);
            s.toggle_section(HiddenSection::Activity, false);
            s.toggle_section(HiddenSection::TrackerLinks, false);
        });
        rt.frame(0.32);
        assert!(rt.find("nav-crosshair").is_none());
        assert!(rt.find("nav-performance").is_none());
        assert!(rt.find("nav-repair").is_none());
        assert!(rt.find("nav-activity").is_none());
        assert!(rt.find("tracker-deadlocklabs").is_none());

        rt.update(|s, _| s.set_nav_layout(NavLayout::TopBar));
        rt.frame(0.35);
        assert!(rt.find("topbar").is_some());
        assert!(rt.find("sidebar").is_none());
    }

    #[test]
    fn complock_fov_math_and_fps_estimation_are_accurate() {
        let _i18n_guard = lock_i18n();
        i18n::apply_locale(LangPref::Fixed("de"));
        let mut state = CompLockState::new();
        let pack = state.pack.clone();
        let fov = pack.fov().expect("fov");
        let stops = fov_stops(fov);
        assert_eq!(stops.first().map(String::as_str), Some("0"));
        assert_eq!(stops.last().map(String::as_str), Some("2.60"));
        assert!(stops.contains(&"2.15".to_owned()));

        assert_eq!(fov_degrees("0"), 106);
        assert_eq!(fov_degrees("2.15"), 116);
        assert_eq!(fov_degrees("2.60"), 126);

        assert!((fov_zoom_scale("2.60", 2.6) - 1.0).abs() < 0.001);
        assert!(fov_zoom_scale("0", 2.6) > 1.4);
        assert!((fov_stock_box_ratio("0") - 1.0).abs() < 0.001);
        assert!(fov_stock_box_ratio("2.15") < 0.86);

        let (base_avg, base_low) = estimate_fps_gain(&pack, &state);
        assert!(base_avg > 0.30 && base_low > 0.25);
        let pct_str = format_signed_pct(base_avg);
        assert!(pct_str.starts_with('+'));

        state.toggle_option("lowdetailmap");
        let (more_avg, _) = estimate_fps_gain(&pack, &state);
        assert!(more_avg > base_avg);

        let (manifest, bytes) = resolve_manifest(&pack, &state);
        assert!(manifest.len() >= 3);
        assert!(bytes > 0);
    }

    #[test]
    fn perf_pending_changes_and_crosshair_commands_work() {
        let mut perf = PerfState::new();
        perf.seed_showcase();
        assert!(perf.catalog.is_some());
        perf.apply_tier_preset(shiv_core::perf::Tier::Sweaty);
        assert!(!perf.pending.is_empty());

        let mut ch = CrosshairState::new();
        ch.seed_showcase();
        assert!(ch.commands_text().contains("citadel_crosshair"));
    }

    #[test]
    fn complock_stage_gives_feedback_and_shows_builder_enabled_and_undo_controls() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.screen = Screen::CompLock;
        s.complock
            .seed_showcase(CompLockSection::All, "2.15", None, false, 0.5);
        s.perf.seed_showcase();
        s.perf.pending.clear();
        let pack = Arc::clone(&s.complock.pack);
        let fov = s.complock.fov_value.clone();
        s.perf.stage_complock_profile(&pack, &fov);
        assert!(s.perf.apply_banner.is_some());
        assert!(!s.perf.pending.is_empty());

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("cl-undo-gameinfo").is_some());
        assert!(rt.find("complock-undo-gameinfo").is_some());
        assert!(rt.find("complock-remove-all").is_some());
        assert!(rt.find("opt-hpbars").is_some());
        assert!(rt.find("card-web-hitsound").is_some());

        let (rmx, rmy) = rt
            .find("complock-remove-all")
            .expect("remove complock button");
        rt.pointer_down(rmx, rmy);
        rt.pointer_up(rmx, rmy);
        rt.frame(0.1);
        assert!(rt.state.perf.remove_complock_confirm);
        assert!(rt.find("complock-remove-confirm").is_some());
    }

    #[test]
    fn builder_confirm_dialog_and_complock_restore_buttons_render() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.screen = Screen::CompLock;
        s.complock
            .seed_showcase(CompLockSection::All, "2.15", None, false, 0.5);
        s.perf.seed_showcase();
        s.perf.builder_hpbars_restore_id = Some("local-hp-1".into());
        s.perf.builder_hitsound_restore_id = Some("local-hs-1".into());
        s.pending_builder_upload = Some(PendingBuilderModal {
            upload: PendingBuilderUpload {
                kind: BuilderKind::Hitsound,
                detected: shiv_core::complock::BuilderPak::Hitsound,
                staged_path: PathBuf::from("/tmp/nonexistent-test-hs.vpk"),
                byte_len: 82_334,
                existing_mod_id: Some("local-hs-1".into()),
                existing_name: Some("CompLock Hitsound".into()),
                existing_pak: Some("pak06_dir.vpk".into()),
            },
            busy: false,
            error: None,
        });

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("cl-hpbar-restore").is_some());
        assert!(rt.find("cl-hitsound-restore").is_some());
        assert!(rt.find("builder-confirm-dlg").is_some());
        assert!(rt.find("builder-confirm-apply").is_some());

        let (cx, cy) = rt
            .find("builder-confirm-cancel")
            .expect("cancel confirm button");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.1);
        assert!(rt.state.pending_builder_upload.is_none());
        assert!(rt.find("builder-confirm-dlg").is_none());
    }

    #[test]
    fn rune_i18n_covers_all_8_locales_and_russian_plurals() {
        let _i18n_guard = lock_i18n();
        let ids: Vec<&str> = i18n::locales().iter().map(|l| l.id()).collect();
        assert_eq!(
            ids,
            vec!["en", "de", "nl", "fr", "es", "ru", "zh-hans", "ja"]
        );

        for id in ids {
            i18n::apply_locale(LangPref::Fixed(id));
            assert_eq!(i18n::active_id(), id);
            assert!(!i18n::browse_title().is_empty());
            assert!(!i18n::complock_title().is_empty());
            assert!(!i18n::settings_title().is_empty());
            assert!(!i18n::mod_count(42).is_empty());
            assert!(!i18n::updates_toast_whats_new().is_empty());
            assert!(!i18n::updates_toast_open_updates().is_empty());
            assert!(!i18n::updates_toast_dismiss().is_empty());
            assert!(!i18n::updater_managed_nix().is_empty());
            assert!(!i18n::updater_managed_flatpak().is_empty());
            assert!(!i18n::updater_managed_distro().is_empty());

            for sample in [
                i18n::activity_active_transfers(3),
                i18n::installed_subtitle_count(7),
                i18n::installed_repair_available_title(2),
                i18n::launch_fixable_title(3),
                i18n::profiles_mod_count(5),
                i18n::profiles_show_mods(4),
                i18n::profiles_exported_banner(2, "/tmp/export"),
                i18n::repair_n_mods(2),
                i18n::repair_result_applied_summary(2, 4),
                i18n::repair_backup_meta(3, "12 MB"),
                i18n::repair_health_cleaned_partials(2),
                i18n::performance_staged_preset(shiv_core::perf::Tier::Sweaty, 1),
                i18n::settings_sources_configured_count(2),
                i18n::crosshair_steam_account("64826869"),
                i18n::browse_picker_available(3),
                i18n::browse_picker_selected(2),
                i18n::browse_picker_install_count(2),
                i18n::browse_picker_add_count(2),
                i18n::updates_toast_nix("0.19.0"),
                i18n::updates_toast_flatpak("0.19.0"),
                i18n::updates_toast_distro("0.19.0"),
                i18n::updates_toast_self_update("0.19.0"),
                i18n::updates_toast_standalone("0.19.0"),
                i18n::updates_toast_dev("0.19.0"),
            ] {
                assert!(!sample.is_empty(), "empty sample for {id}");
                assert!(
                    !sample.contains("{{") && !sample.contains("}}"),
                    "unexpanded placeholder in {id}: {sample}"
                );
            }
        }

        i18n::apply_locale(LangPref::Fixed("ru"));
        let one = i18n::mod_count(1);
        let few = i18n::mod_count(2);
        let many = i18n::mod_count(5);
        assert_ne!(one, few);
        assert_ne!(few, many);
    }

    #[test]
    fn prefs_round_trip_and_palettes_and_kit_valid() {
        let prefs = UiPrefs {
            theme: ThemeId::CursedJade,
            mode: ColorMode::Light,
            lang: LangPref::Fixed("zh-hans"),
            sidebar_collapsed: true,
            browse_list_view: true,
        };
        let decoded = UiPrefs::decode(&prefs.encode());
        assert_eq!(decoded, prefs);
        assert_eq!(
            UiPrefs::decode("theme=manual\nmode=dark\nlang=auto\n"),
            UiPrefs {
                theme: ThemeId::CompLock,
                mode: ColorMode::Dark,
                lang: LangPref::Auto,
                sidebar_collapsed: false,
                browse_list_view: false,
            }
        );
        assert_eq!(UiPrefs::decode("").theme, ThemeId::BrassNoir);

        for theme in ThemeId::ALL {
            for dark in [false, true] {
                let pal = palette(theme, dark);
                let kit = kit_for(&pal);
                assert_ne!(pal.bg, pal.text);
                assert_ne!(pal.surface, pal.accent);
                assert_eq!(kit.dark, dark);
            }
        }
    }

    #[test]
    fn responsive_settings_and_new_themes_and_centered_collapsed_sidebar() {
        let om = scenes::showcase_omarchy().expect("sample omarchy theme");
        let sys_om = SystemThemeCtx {
            system_dark: true,
            os_accent: rgb_test(0x11, 0x22, 0x33),
            omarchy: Some(&om),
        };
        assert_eq!(
            resolve_palette(ThemeId::System, ColorMode::System, &sys_om),
            om.palette
        );
        // Forcing opposite polarity under Omarchy still keeps the Omarchy accent cleanly.
        let forced_light = resolve_palette(ThemeId::System, ColorMode::Light, &sys_om);
        assert!(!forced_light.is_dark);
        assert_eq!(forced_light.accent, om.palette.accent);

        // Non-Omarchy fallback uses OS native palette + accent.
        let custom_accent = rgb_test(0xFF, 0x55, 0x22);
        let sys_native = SystemThemeCtx {
            system_dark: false,
            os_accent: custom_accent,
            omarchy: None,
        };
        let native_pal = resolve_palette(ThemeId::System, ColorMode::System, &sys_native);
        assert!(!native_pal.is_dark);
        assert_eq!(native_pal.accent, custom_accent);

        // Deadchaps & Statlocker round-trip + distinct accents.
        for (id_str, theme) in [
            ("deadchaps", ThemeId::Deadchaps),
            ("statlocker", ThemeId::Statlocker),
            ("system", ThemeId::System),
        ] {
            let p = UiPrefs {
                theme,
                mode: ColorMode::Dark,
                lang: LangPref::Fixed("en"),
                sidebar_collapsed: false,
                browse_list_view: false,
            };
            assert_eq!(UiPrefs::decode(&p.encode()).theme, theme);
            assert_eq!(ThemeId::from_id(id_str), theme);
        }
        assert_ne!(
            palette(ThemeId::Deadchaps, true).accent,
            palette(ThemeId::Statlocker, true).accent
        );

        // Fullscreen 1920x1080 uses 2-column Bento layout; narrow 800x840 stacks single-column.
        let _i18n_guard = lock_i18n();
        let mut s_full = State::new_for_test();
        s_full.screen = Screen::Settings;
        s_full.omarchy_theme = Some(om);
        let mut rt_full = Runtime::new(
            s_full,
            shell::view,
            (1920.0, 1080.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt_full.frame(0.0);
        assert!(rt_full.find("brand-logo").is_some());
        assert!(rt_full.find("settings-bento-top").is_some());
        assert!(rt_full.find("settings-bento-bottom").is_some());
        assert!(rt_full.find("settings-system-section").is_some());
        assert!(rt_full.find("settings-lang-select").is_some());
        assert!(rt_full.find("theme-deadchaps").is_some());
        assert!(rt_full.find("theme-statlocker").is_some());
        assert!(rt_full.find("theme-system").is_some());

        // Collapse sidebar & check logo remains mounted cleanly at 800x840 narrow width.
        rt_full.update(|st, _| st.toggle_sidebar_collapsed());
        rt_full.frame(0.1);
        assert!(rt_full.find("brand-logo").is_some());

        let mut s_narrow = State::new_for_test();
        s_narrow.screen = Screen::Settings;
        let mut rt_narrow = Runtime::new(
            s_narrow,
            shell::view,
            (800.0, 840.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt_narrow.frame(0.0);
        assert!(rt_narrow.find("settings-bento-top").is_none());
        assert!(rt_narrow.find("theme-deadchaps").is_some());
    }

    fn rgb_test(r: u8, g: u8, b: u8) -> Color {
        crate::theme::rgb(r, g, b)
    }

    #[test]
    fn installed_list_scrolls_when_populated() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.installed.seed_showcase();
        let template = s.installed.rows[1].clone();
        for i in 0..24 {
            let mut row = template.clone();
            row.id = format!("extra-{i}");
            row.name = format!("Extra Mod #{i}");
            s.installed.rows.push(row);
        }

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        let (_, y_before) = rt.find("inst-row-extra-4").expect("visible installed row");
        rt.update(|_, tx| tx.scroll_to_y("installed-scroll", 500.0));
        rt.frame(0.1);
        let (_, y_after) = rt.find("inst-row-extra-4").expect("scrolled row position");
        assert!(
            y_after < y_before - 100.0,
            "installed-scroll should move rows upward on scroll: before={y_before}, after={y_after}"
        );
    }

    #[test]
    fn thumb_pixels_lru_enforces_capacity() {
        let mut lru = ThumbPixels::new(2);
        lru.insert_rgba("a".into(), 2, 2, vec![0; 16]);
        lru.insert_rgba("b".into(), 2, 2, vec![0; 16]);
        assert_eq!(lru.len(), 2);
        lru.insert_rgba("a".into(), 2, 2, vec![1; 16]);
        lru.insert_rgba("c".into(), 2, 2, vec![0; 16]);
        assert_eq!(lru.len(), 2);
        assert!(lru.get("a").is_some());
        assert!(lru.get("b").is_none());
        assert!(lru.get("c").is_some());
    }

    #[test]
    fn open_clipboard_target_routes_json_registries_and_ignores_unknown_web_urls() {
        let _i18n_guard = lock_i18n();

        let resolved_web = |url: &str| ResolvedClipboard {
            target: ClipboardTarget::WebUrl {
                url: url.to_owned(),
            },
            local_suggested_name: None,
        };

        // Unknown WebUrl must be ignored without opening the registries modal.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.open_clipboard_target(resolved_web("https://youtube.com/watch?v=123"));
        assert!(!s.browse.registries_modal_open);
        assert!(s.settings_ui.add_source_input.text.is_empty());
        assert_eq!(s.screen, Screen::Installed);
        assert_eq!(s.browse.active_source, SourceKey::All);

        // Origin prefix spoof must not match saved source "https://mods.example.com".
        s.open_clipboard_target(resolved_web("https://mods.example.com.evil.test/foo"));
        assert!(!s.browse.registries_modal_open);
        assert_eq!(s.browse.active_source, SourceKey::All);
        assert_eq!(s.screen, Screen::Installed);

        // Matching loaded custom mod remote_url opens its detail in Browse.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        let mut mods = (*s.browse.bundle.mods).clone();
        let target_id = mods
            .iter()
            .find(|m| m.id.starts_with("src-community-pack-item-"))
            .map(|m| m.id.clone())
            .expect("sample community mod");
        for m in &mut mods {
            if m.id == target_id {
                m.remote_url = Some("https://mods.example.com/mods/clean-crosshair/".into());
            }
        }
        s.browse.bundle.mods = Arc::new(mods);
        s.open_clipboard_target(resolved_web(
            "https://mods.example.com/mods/clean-crosshair",
        ));
        assert!(!s.browse.registries_modal_open);
        assert_eq!(s.screen, Screen::Browse);
        assert_eq!(s.browse.selected_id.as_deref(), Some(target_id.as_str()));
        assert!(s.browse.detail.is_some());

        // Matching saved source origin switches Browse to that source without opening modal.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.open_clipboard_target(resolved_web("https://mods.example.com/catalog"));
        assert!(!s.browse.registries_modal_open);
        assert_eq!(s.screen, Screen::Browse);
        assert_eq!(
            s.browse.active_source,
            SourceKey::Added {
                origin: "https://mods.example.com".into(),
                source_id: "community-pack".into(),
            }
        );

        // .json descriptor opens the Add Registry modal with the URL prefilled.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.open_clipboard_target(ResolvedClipboard {
            target: ClipboardTarget::RegistryDescriptor {
                url: "https://example.org/custom-registry.json".into(),
            },
            local_suggested_name: None,
        });
        assert!(s.browse.registries_modal_open);
        assert_eq!(
            s.settings_ui.add_source_input.text,
            "https://example.org/custom-registry.json"
        );
        assert_eq!(s.screen, Screen::Browse);
    }

    #[test]
    fn scrollbars_are_always_visible_on_overflow_and_draggable_without_scroll_wheel() {
        let _i18n_guard = lock_i18n();

        // 1. Browse screen: overflowing virtual list shows an always-visible scrollbar at rest
        //    and scrolls when dragging the thumb with pointer input (no wheel events).
        let mut rt = test_runtime();
        rt.frame(0.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);

        let bar = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("scroll-bar"))
            .expect("browse scroll-bar track");
        let find_bar_thumb = |rt: &Runtime<State>, track: [f32; 4]| {
            rt.elements()
                .into_iter()
                .find(|e| {
                    e.key.as_deref() == Some("thumb")
                        && e.rect[0] >= track[0] - 1.0
                        && e.rect[0] + e.rect[2] <= track[0] + track[2] + 1.0
                        && e.rect[1] >= track[1] - 1.0
                        && e.rect[1] + e.rect[3] <= track[1] + track[3] + 1.0
                })
                .expect("browse scroll-bar thumb")
        };
        let thumb = find_bar_thumb(&rt, bar.rect);
        assert!(
            bar.opacity > 0.9,
            "browse scrollbar should be visible at rest without scrolling: opacity={}",
            bar.opacity
        );
        assert!(
            thumb.rect[2] > 0.0 && thumb.rect[3] >= 24.0,
            "browse scrollbar thumb should have visible dimensions: {:?}",
            thumb.rect
        );

        let (_, first_row_y_before) = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref().is_some_and(|k| k.starts_with("mod-")))
            .map(|e| (e.rect[0], e.rect[1]))
            .expect("initial browse row");

        // Drag the thumb downward by 160 pt.
        let tx_x = thumb.rect[0] + thumb.rect[2] / 2.0;
        let ty_start = thumb.rect[1] + thumb.rect[3] / 2.0;
        rt.pointer_move(tx_x, ty_start);
        rt.pointer_down(tx_x, ty_start);
        rt.pointer_move(tx_x, ty_start + 160.0);
        rt.pointer_up(tx_x, ty_start + 160.0);
        rt.frame(1.0 / 60.0);
        rt.frame(1.0 / 60.0);

        let thumb_after = find_bar_thumb(&rt, bar.rect);
        assert!(
            thumb_after.rect[1] > thumb.rect[1] + 20.0,
            "dragging thumb should move thumb down: before={:?}, after={:?}",
            thumb.rect,
            thumb_after.rect
        );
        // Verify the first row moved up or scrolled out of the virtual viewport.
        let first_row_y_after = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("mod-0"))
            .map(|e| e.rect[1]);
        assert!(
            first_row_y_after.is_none_or(|y| y < first_row_y_before - 50.0),
            "dragging browse scrollbar thumb should scroll rows: before={first_row_y_before}, after={first_row_y_after:?}"
        );

        // 2. Installed screen: populated list shows visible scrollbar and pages on track click.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.installed.seed_showcase();
        let template = s.installed.rows[1].clone();
        for i in 0..24 {
            let mut row = template.clone();
            row.id = format!("sb-extra-{i}");
            row.name = format!("Scrollbar Test Mod #{i}");
            s.installed.rows.push(row);
        }
        let mut rt_inst = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt_inst.frame(0.0);
        rt_inst.frame(1.0 / 60.0);
        rt_inst.frame(1.0 / 60.0);

        let inst_bar = rt_inst
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("scroll-bar"))
            .expect("installed scroll-bar track");
        assert!(
            inst_bar.opacity > 0.9,
            "installed scrollbar should be visible at rest: opacity={}",
            inst_bar.opacity
        );
        let (_, y_before) = rt_inst
            .find("inst-row-complock-hud")
            .expect("first installed row");

        // Click near the bottom of the scrollbar track to page down without a wheel.
        let click_x = inst_bar.rect[0] + inst_bar.rect[2] / 2.0;
        let click_y = inst_bar.rect[1] + inst_bar.rect[3] - 20.0;
        rt_inst.pointer_move(click_x, click_y);
        rt_inst.pointer_down(click_x, click_y);
        rt_inst.pointer_up(click_x, click_y);
        rt_inst.frame(1.0 / 60.0);
        rt_inst.frame(1.0 / 60.0);

        let y_after = rt_inst.find("inst-row-complock-hud").map(|(_, y)| y);
        assert!(
            y_after.is_none_or(|y| y < y_before - 100.0),
            "clicking scrollbar track should scroll installed list without wheel: before={y_before}, after={y_after:?}"
        );
        assert!(
            rt_inst
                .elements()
                .iter()
                .any(|e| e.key.as_deref().is_some_and(|k| k.starts_with("inst-row-"))),
            "virtualized installed rows should still render after track scroll"
        );
    }

    #[test]
    fn complock_selected_pak_for_resolves_multi_flag_hud_variants_and_update_routing() {
        let pack_json = r#"{
          "game": "6865",
          "gameinfo": "GameInfo { ConVars { \"r_a\" \"1\" } }",
          "files": {
            "hud_a.vpk": {"title": "HUD A", "parts": [{"name": "pak01_dir.vpk", "size": 100, "crc": 1, "csize": 50, "url": ["/dl/a.z"]}]},
            "hud_ao.vpk": {"title": "HUD A+Opt", "parts": [{"name": "pak01_dir.vpk", "size": 250, "crc": 2, "csize": 120, "url": ["/dl/ao.z"]}]},
            "opt_a.vpk": {"title": "Opt A", "parts": [{"name": "pak02_dir.vpk", "size": 80, "crc": 3, "csize": 40, "url": ["/dl/oa.z"]}]}
          },
          "base": [{
            "id": "hudpp",
            "title": "HUD++",
            "variants": {"a": "hud_a.vpk", "a+opt": "hud_ao.vpk"},
            "choice": [
              {"id": "a", "title": "A", "flag": "a", "default": true}
            ]
          }],
          "option": [
            {"id": "opta", "group": "g", "title": "Opt A", "flag": "opt", "pak": "opt_a.vpk"}
          ]
        }"#;
        let html = format!(
            "<html><body><script id=\"pack-data\" type=\"application/json\">{pack_json}</script></body></html>"
        );
        let store = Arc::new(PackStore::new(Arc::new(move |_| Ok(html.clone())), None));
        let (tx, rx) = std::sync::mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_else(|_| unreachable!());
        let mut cl = complock::CompLockState::with_store(store);
        cl.reset_defaults();

        let (_, hud_base) = cl
            .selected_pak_for("complock-hud")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(hud_base.title, "HUD A");

        cl.toggle_option("opta");
        let (_, hud_combo) = cl
            .selected_pak_for("complock-hud")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(hud_combo.title, "HUD A+Opt");

        let (opt_title, opt_pak) = cl
            .selected_pak_for("complock-opta")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(opt_title, "Opt A");
        assert_eq!(opt_pak.title, "Opt A");

        // Unresolvable complock-* update routes to CompLock screen or advances batch queue cleanly.
        let mut s = State::new_for_test();
        s.screen = Screen::Installed;
        s.installed.batch_running = true;
        s.update_installed_mod("complock-nonexistent".to_owned());
        assert!(!s.installed.batch_running);

        s.update_installed_mod("complock-nonexistent".to_owned());
        assert_eq!(s.screen, Screen::CompLock);
    }

    #[test]
    fn complock_hud_enhanced_toggle_switches_selected_pak_and_manifest() {
        let pack_json = r#"{
          "game": "6860",
          "gameinfo": "GameInfo { ConVars { \"r_a\" \"1\" } }",
          "files": {
            "hud.vpk": {"title": "HUD++", "parts": [{"name": "pak01_dir.vpk", "size": 100, "crc": 11, "csize": 50, "url": ["/dl/hud.z"]}]},
            "hud_nd.vpk": {"title": "HUD++ NoDmg", "parts": [{"name": "pak01_dir.vpk", "size": 110, "crc": 22, "csize": 55, "url": ["/dl/hud_nd.z"]}]},
            "opt_a.vpk": {"title": "Opt A", "parts": [{"name": "pak02_dir.vpk", "size": 80, "crc": 3, "csize": 40, "url": ["/dl/oa.z"]}]}
          },
          "base": [{
            "id": "hud",
            "title": "HUD++",
            "pak": "hud.vpk",
            "variants": {"nodamage": "hud_nd.vpk"},
            "choice": [
              {"id": "cumulative", "title": "Cumulative", "default": true},
              {"id": "hidden", "title": "Hidden", "flag": "nodamage"}
            ]
          }],
          "option": [
            {"id": "opta", "group": "g", "title": "Opt A", "pak": "opt_a.vpk"}
          ]
        }"#;
        let enhanced_json = r#"{
          "schema": 1,
          "game": "6860",
          "fetched": "2026-12-06",
          "patches_sha256": "deadbeef",
          "enhancements": [{"id": "noZiplineBuff", "title": "Hide Zipline Boost Buff", "desc": "Hides boost."}],
          "hud": {
            "default": {
              "title": "HUD++ (Enhanced)",
              "upstream_crc": 11,
              "parts": [{"name": "pak01_dir.vpk", "size": 200, "crc": 111, "csize": 75, "url": "/dl/pack/hud_enhanced.123456.z"}]
            },
            "variants": {
              "nodamage": {
                "title": "HUD++ NoDmg (Enhanced)",
                "upstream_crc": 22,
                "parts": [{"name": "pak01_dir.vpk", "size": 210, "crc": 222, "csize": 85, "url": "/dl/pack/hud_nd_enhanced.654321.z"}]
              }
            }
          }
        }"#;
        let html = format!(
            "<html><body><script id=\"pack-data\" type=\"application/json\">{pack_json}</script></body></html>"
        );
        let enh = enhanced_json.to_owned();
        let store = Arc::new(PackStore::new(
            Arc::new(move |url| {
                if url == shiv_core::complock::ENHANCED_HUD_URL {
                    Ok(enh.clone())
                } else {
                    Ok(html.clone())
                }
            }),
            None,
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(std::time::Duration::from_secs(2))
            .unwrap_or_else(|_| unreachable!());

        let mut cl = complock::CompLockState::with_store(store);
        cl.reset_defaults();
        assert!(!cl.hud_enhanced);
        assert_eq!(cl.selected_hud_pak().map(|p| p.parts[0].crc), Some(11));

        cl.toggle_hud_enhanced();
        assert!(cl.hud_enhanced);
        let (enh_title, enh_pak) = cl
            .selected_pak_for("complock-hud")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(enh_title, "HUD++ (Enhanced)");
        assert_eq!(enh_pak.parts[0].crc, 111);
        let (manifest, bytes) = complock::resolve_manifest(&cl.pack, &cl);
        assert_eq!(manifest[0].title, "HUD++ (Enhanced)");
        assert_eq!(bytes, 75);

        cl.select_hud_choice(1);
        let (nd_title, nd_pak) = cl
            .selected_pak_for("complock-hud")
            .unwrap_or_else(|| unreachable!());
        assert_eq!(nd_title, "HUD++ NoDmg (Enhanced)");
        assert_eq!(nd_pak.parts[0].crc, 222);
    }

    #[test]
    fn profiles_screen_modals_and_topbar_switcher_work_end_to_end() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.screen = Screen::Profiles;
        s.profiles.seed_showcase();
        s.installed.seed_showcase();

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("profile-default").is_some());
        assert!(rt.find("profile-comp").is_some());

        let (x, y) = rt.find("prof-expand-comp").expect("expand button on comp");
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.0);
        rt.update(|st, _| {
            assert!(
                st.profiles.expanded_ids.contains("comp"),
                "clicking expand should toggle comp profile drawer"
            );
        });

        rt.update(|st, _| st.profiles.open_create_modal());
        rt.frame(0.0);
        assert!(rt.find("profile-edit-modal").is_some());

        rt.update(|st, _| {
            st.profiles.edit_modal = None;
            st.profiles.open_import_modal();
        });
        rt.frame(0.0);
        assert!(rt.find("profile-import-modal").is_some());

        rt.update(|st, _| {
            let cat = st.browse.mods_arc();
            st.profiles.import_modal = None;
            st.profiles.open_share_modal("default", &cat);
        });
        rt.frame(0.0);
        assert!(rt.find("profile-share-modal").is_some());

        rt.update(|st, tx| {
            let esc = rune::KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &esc, tx));
            assert!(!st.profiles.has_modal());
            st.set_nav_layout(NavLayout::TopBar);
        });
        rt.frame(0.0);
        if shiv_core::profiles::supported() {
            let (sx, sy) = rt
                .find("topbar-profile-switcher")
                .expect("topbar switcher pill");
            rt.pointer_move(sx, sy);
            rt.pointer_down(sx, sy);
            rt.pointer_up(sx, sy);
            rt.frame(0.0);
            assert!(rt.find("topbar-profile-popover").is_some());

            rt.update(|st, tx| {
                let esc = rune::KeyEvent {
                    key: Key::Escape,
                    mods: rune::Mods::default(),
                };
                assert!(on_key_capture_event(st, &esc, tx));
                assert!(!st.profiles.picker_open);
            });
        } else {
            assert!(rt.find("topbar-profile-switcher").is_none());
        }
    }

    #[test]
    fn repair_screen_tabs_filters_modals_and_installed_banner_work() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.screen = Screen::Repair;
        s.repair.seed_showcase();
        s.installed.seed_showcase();

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        assert!(rt.find("repair-mod-haze-crimson").is_some());
        assert!(rt.find("repair-mod-complock-hud").is_some());

        let (fx, fy) = rt.find("filter-fixable").expect("fixable filter pill");
        rt.pointer_move(fx, fy);
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        rt.frame(0.0);
        assert!(rt.find("repair-mod-haze-crimson").is_some());
        assert!(rt.find("repair-mod-complock-hud").is_none());

        rt.update(|st, _| st.repair.tab = repair::RepairTab::Conflicts);
        rt.frame(0.0);
        assert!(rt.find("repair-conflicts-scroll").is_some());

        rt.update(|st, _| st.repair.tab = repair::RepairTab::HealthAndBackups);
        rt.frame(0.0);
        assert!(rt.find("repair-health-scroll").is_some());
        assert!(
            rt.find("backup-addons-backup-repair-20261203T175500Z")
                .is_some()
        );

        rt.update(|st, _| {
            st.repair.confirm = Some(repair::ConfirmAction::QuarantineBroken);
        });
        rt.frame(0.0);
        assert!(rt.find("repair-confirm-modal").is_some());

        rt.update(|st, tx| {
            let esc = rune::KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &esc, tx));
            assert!(st.repair.confirm.is_none());
            st.screen = Screen::Installed;
        });
        rt.frame(0.0);
        assert!(rt.find("inst-repair-avail").is_some());
    }

    #[test]
    fn download_picker_scrolls_with_wheel_and_keys_and_toggles_multi_select() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        let entries: Vec<browse::DownloadPickerEntry> = (0..20)
            .map(|i| browse::DownloadPickerEntry {
                file: shiv_api::DownloadFile {
                    url: format!("https://example.test/file-{i}.zip"),
                    name: format!("warden_part_{i:02}.zip"),
                    size: Some(1024 * (u64::try_from(i).unwrap_or(0) + 1)),
                    md5_checksum: None,
                },
                sha256: None,
                resolver: None,
            })
            .collect();
        let installed: std::collections::BTreeSet<String> =
            ["warden_part_00.zip".to_owned()].into_iter().collect();
        s.browse.installed_ids.insert("mod-0".into());
        s.browse
            .installed_files_by_id
            .insert("mod-0".into(), installed.clone());
        s.browse.download_picker = Some(browse::DownloadPickerModal::new(
            "mod-0".into(),
            "Warden Remodel".into(),
            entries,
            installed,
            true,
            browse::PickerInstallMode::Add,
            None,
        ));

        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        // Installed Browse row offers "Files" action so users can add more files.
        assert!(rt.find("br-files-mod-0").is_some());
        assert!(rt.find("download-picker-dlg").is_some());
        assert!(rt.find("download-picker-mode").is_some());

        let scroll_rect = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("download-picker-scroll"))
            .expect("download-picker-scroll element")
            .rect;
        let viewport_h = scroll_rect[3] - scroll_rect[1];
        assert!(
            viewport_h <= 361.0,
            "download picker viewport must stay bounded to max_h(360), got {viewport_h}"
        );

        let (_, y_before) = rt.find("dl-file-0").expect("first picker row");

        // Mouse wheel over the bounded list viewport must scroll rows upward.
        let wx = f32::midpoint(scroll_rect[0], scroll_rect[2]);
        let wy = f32::midpoint(scroll_rect[1], scroll_rect[3]);
        rt.wheel(wx, wy, -120.0);
        rt.frame(0.016);
        let (_, y_after_wheel) = rt.find("dl-file-0").expect("row after wheel");
        assert!(
            y_after_wheel < y_before - 40.0,
            "wheel must scroll download picker list: before={y_before}, after={y_after_wheel}"
        );

        // Keyboard Up/Down/PageDown/Home/End work via on_key_capture_event.
        rt.update(|st, tx| {
            let home = rune::KeyEvent {
                key: Key::Home,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &home, tx));
        });
        rt.frame(0.016);
        let (_, y_at_home) = rt.find("dl-file-0").expect("row at home");
        assert!(
            (y_at_home - y_before).abs() < 2.0,
            "Home must return to top: before={y_before}, at_home={y_at_home}"
        );

        for _ in 0..3 {
            rt.update(|st, tx| {
                let down = rune::KeyEvent {
                    key: Key::Down,
                    mods: rune::Mods::default(),
                };
                assert!(on_key_capture_event(st, &down, tx));
            });
            rt.frame(0.016);
        }
        let (_, y_after_down) = rt.find("dl-file-0").expect("row after down keys");
        assert!(
            y_after_down < y_before - 80.0,
            "Down keys must scroll download picker list: before={y_before}, after={y_after_down}"
        );

        rt.update(|st, tx| {
            let up = rune::KeyEvent {
                key: Key::Up,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &up, tx));
        });
        rt.frame(0.016);
        let (_, y_after_up) = rt.find("dl-file-0").expect("row after up key");
        assert!(
            y_after_up > y_after_down + 20.0,
            "Up key must scroll download picker back up: down={y_after_down}, up={y_after_up}"
        );

        rt.update(|st, tx| {
            let end = rune::KeyEvent {
                key: Key::End,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &end, tx));
        });
        rt.frame(0.016);
        let (_, y_at_end) = rt.find("dl-file-0").expect("row at end");
        assert!(
            y_at_end < y_after_down - 100.0,
            "End must scroll to bottom: down={y_after_down}, end={y_at_end}"
        );

        // Return to top and verify both checkbox clicks and row clicks toggle once (never double-toggle).
        rt.update(|st, tx| {
            let home = rune::KeyEvent {
                key: Key::Home,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &home, tx));
        });
        rt.frame(0.016);

        let (cx, cy) = rt.find("dl-check-1").expect("checkbox 1");
        rt.pointer_move(cx, cy);
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.016);
        assert_eq!(
            rt.state.browse.download_picker.as_ref().map(|p| p
                .selected
                .iter()
                .copied()
                .collect::<Vec<_>>()),
            Some(vec![1]),
            "clicking checkbox must toggle row 1 on once"
        );

        let (rx, ry) = rt.find("dl-file-2").expect("row 2");
        rt.pointer_move(rx, ry);
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(0.016);
        assert_eq!(
            rt.state.browse.download_picker.as_ref().map(|p| p
                .selected
                .iter()
                .copied()
                .collect::<Vec<_>>()),
            Some(vec![1, 2]),
            "clicking row must toggle row 2 on once"
        );

        let (ax, ay) = rt
            .find("download-picker-toggle-all")
            .expect("select all button");
        rt.pointer_move(ax, ay);
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .browse
                .download_picker
                .as_ref()
                .map(|p| p.selected.len()),
            Some(20)
        );

        let (ax2, ay2) = rt
            .find("download-picker-toggle-all")
            .expect("clear selection button");
        rt.pointer_move(ax2, ay2);
        rt.pointer_down(ax2, ay2);
        rt.pointer_up(ax2, ay2);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .browse
                .download_picker
                .as_ref()
                .map(|p| p.selected.len()),
            Some(0)
        );

        rt.update(|st, tx| {
            let esc = rune::KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            };
            assert!(on_key_capture_event(st, &esc, tx));
            assert!(st.browse.download_picker.is_none());
        });
    }

    #[test]
    fn update_toast_renders_navigates_and_persists_dismissal_per_version() {
        use shiv_app::update_target::{ManagedChannel, Target};

        let _i18n_guard = lock_i18n();
        let mut rt = test_runtime();
        rt.update(|s, _| {
            s.updater
                .seed_available_for_scene(Target::Managed(ManagedChannel::Nix), "v0.19.0");
        });
        rt.frame(0.0);

        assert!(rt.find("toast-update").is_some());
        assert!(rt.find("toast-update-whats-new").is_some());
        assert!(rt.find("toast-update-open").is_some());
        assert!(rt.find("toast-update-dismiss").is_some());

        rt.update(|s, _| s.app_settings.nav_layout = NavLayout::TopBar);
        rt.frame(0.05);
        assert!(rt.find("toast-update").is_some());

        let (ox, oy) = rt.find("toast-update-open").expect("Updates button");
        rt.pointer_down(ox, oy);
        rt.pointer_up(ox, oy);
        rt.frame(0.1);
        assert_eq!(rt.state.screen, Screen::Settings);

        let (dx, dy) = rt.find("toast-update-dismiss").expect("Dismiss button");
        rt.pointer_down(dx, dy);
        rt.pointer_up(dx, dy);
        rt.frame(0.15);
        assert_eq!(
            rt.state.app_settings.dismissed_update_tag.as_deref(),
            Some("v0.19.0")
        );
        assert!(rt.find("toast-update").is_none());

        rt.update(|s, _| {
            s.updater
                .seed_available_for_scene(Target::Managed(ManagedChannel::Nix), "v0.19.1");
        });
        rt.frame(0.2);
        assert!(rt.find("toast-update").is_some());

        let (dx2, dy2) = rt.find("toast-update-dismiss").expect("Dismiss v0.19.1");
        rt.pointer_down(dx2, dy2);
        rt.pointer_up(dx2, dy2);
        rt.frame(0.25);
        assert!(rt.find("toast-update").is_none());

        rt.update(|s, _| s.clear_update_dismissal("v0.19.1"));
        rt.frame(0.3);
        assert_eq!(rt.state.app_settings.dismissed_update_tag, None);
        assert!(rt.find("toast-update").is_some());
    }

    #[test]
    fn settings_close_on_launch_switch_toggles_app_settings() {
        let _i18n_guard = lock_i18n();
        let mut s = State::new_for_test();
        s.set_screen(Screen::Settings);
        let mut rt = Runtime::new(
            s,
            shell::view,
            (1320.0, 2000.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);

        assert!(!rt.state.app_settings.close_on_launch);
        let sw = rt
            .elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some("settings-close-on-launch"))
            .expect("close_on_launch switch");
        let (x, y) = (sw.rect[0] + 16.0, sw.rect[1] + sw.rect[3] * 0.5);
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.05);
        assert!(rt.state.app_settings.close_on_launch);
    }
}
