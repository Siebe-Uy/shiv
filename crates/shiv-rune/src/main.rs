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
use shiv_core::registry::{AddedSource, Registry, SourceDescriptorUpdate};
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
use crate::theme::{
    CachedTheme, ColorMode, DEFAULT_MONO_FAMILY, DEFAULT_SANS_FAMILY, FontChoice, ThemeId,
    resolve_font_families,
};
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
    pending_updates: Vec<SourceDescriptorUpdate>,
}

struct AppliedSourceData {
    detected: Option<PathBuf>,
    saved: Vec<AddedSource>,
    bundle: CatalogBundle,
    raw_listings: Vec<(AddedSource, NativeListing)>,
    counts: BTreeMap<(String, String), usize>,
    pending_updates: Vec<SourceDescriptorUpdate>,
}

struct SourceMeta {
    detected: Option<PathBuf>,
    saved: Vec<AddedSource>,
    raw_listings: Vec<(AddedSource, NativeListing)>,
    counts: BTreeMap<(String, String), usize>,
    pending_updates: Vec<SourceDescriptorUpdate>,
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
            || self.settings_ui.active_source_update.is_some()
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

    fn apply_fonts(&self, tx: &mut Tx) {
        let omarchy_font = self.omarchy_theme.as_ref().and_then(|o| o.font.as_deref());
        let (sans, mono) = resolve_font_families(self.prefs.font, omarchy_font);
        tx.set_font_families(sans, mono);
    }

    fn set_font(&mut self, font: FontChoice, tx: &mut Tx) {
        if self.prefs.font != font {
            self.prefs.font = font;
            self.apply_fonts(tx);
            if !self.is_sample {
                self.prefs_saver.schedule_save(self.prefs);
            }
        }
    }

    fn toggle_font_dropdown(&mut self) {
        let next = !self.settings_ui.font_dropdown_open;
        self.settings_ui.font_dropdown_open = next;
        if next {
            self.settings_ui.lang_dropdown_open = false;
            self.settings_ui.startup_dropdown_open = false;
        }
    }

    fn close_font_dropdown(&mut self) {
        self.settings_ui.font_dropdown_open = false;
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

    fn sync_browse_pending_source_banner(&mut self) {
        self.browse.pending_source_update =
            self.settings_ui.pending_source_updates.first().map(|u| {
                (
                    u.origin.clone(),
                    u.source_id.clone(),
                    u.previous_name.clone(),
                )
            });
    }

    fn set_pending_source_updates(&mut self, updates: Vec<SourceDescriptorUpdate>) {
        self.settings_ui.pending_source_updates = updates
            .into_iter()
            .filter(|u| {
                !self
                    .settings_ui
                    .dismissed_source_updates
                    .contains(&(u.origin.clone(), u.source_id.clone()))
            })
            .collect();
        self.sync_browse_pending_source_banner();
    }

    fn open_source_update_review(&mut self, origin: &str, source_id: &str) {
        if let Some(found) = self
            .settings_ui
            .pending_source_updates
            .iter()
            .find(|u| u.origin == origin && u.source_id == source_id)
            .cloned()
        {
            self.settings_ui.active_source_update = Some(found);
        }
    }

    fn dismiss_source_update_banner(&mut self, origin: &str, source_id: &str) {
        self.settings_ui
            .dismissed_source_updates
            .insert((origin.to_owned(), source_id.to_owned()));
        self.settings_ui
            .pending_source_updates
            .retain(|u| !(u.origin == origin && u.source_id == source_id));
        self.sync_browse_pending_source_banner();
    }

    fn keep_current_source_origins(&mut self) {
        if let Some(update) = self.settings_ui.active_source_update.take() {
            self.dismiss_source_update_banner(&update.origin, &update.source_id);
        }
    }

    fn approve_active_source_update(&mut self) {
        let Some(update) = self.settings_ui.active_source_update.clone() else {
            return;
        };
        if self.settings_ui.add_source_busy {
            return;
        }
        let Some(handle) = self.handle.clone() else {
            return;
        };
        self.settings_ui.add_source_busy = true;
        let base_mods = self.browse.mods_arc();
        let base_meta = Arc::clone(&self.browse.bundle.row_meta);
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-approve-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.approve_descriptor_update(&update)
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
                    pending_updates: src.pending_updates,
                })
            },
            move |res| {
                handle.update(move |s, _| {
                    s.settings_ui.add_source_busy = false;
                    match res {
                        Ok(Ok(data)) => {
                            s.settings_ui.active_source_update = None;
                            s.apply_source_bundle(data);
                        }
                        Ok(Err(err)) | Err(err) => {
                            s.settings_ui.active_source_update = None;
                            s.browse.banner = Some((ui_kit::Tone::Danger, err));
                        }
                    }
                });
            },
        );
    }

    fn apply_source_bundle(&mut self, data: AppliedSourceData) {
        self.settings_ui.detected_game_path = data.detected;
        self.settings_ui.game_path_error = None;
        self.settings_ui.saved_sources = data.saved;
        self.settings_ui.source_counts = data.counts;
        self.set_pending_source_updates(data.pending_updates);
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
                    pending_updates: src.pending_updates,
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
                    pending_updates: src.pending_updates,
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
                    pending_updates: src.pending_updates,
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
                    pending_updates: src.pending_updates,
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
    fn refresh_omarchy_theme(&mut self) {
        if self.is_sample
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
        review_source_update: State::open_source_update_review,
        dismiss_source_update_banner: State::dismiss_source_update_banner,
    }
}

pub(crate) fn installed_hooks() -> installed::Hooks<State> {
    installed::Hooks {
        read: |s| &s.installed,
        write: |s| &mut s.installed,
        read_browse: |s| &s.browse,
        set_view_mode: State::set_browse_view_mode,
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
        open_installed: |s| s.set_screen(Screen::Installed),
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
        open_installed_screen: |s| s.set_screen(Screen::Installed),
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
    let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
    let mut saved = reg.sources().to_vec();
    let client = NativeSourceClient::new();
    let mut loaded = Vec::new();
    let mut raw_listings = Vec::new();
    let mut counts = BTreeMap::new();
    let mut pending_updates = Vec::new();
    for src in &mut saved {
        if !src.enabled {
            continue;
        }
        let Ok(desc) = client.fetch_descriptor(&src.descriptor_url) else {
            continue;
        };
        if desc.source_id == src.source_id {
            match reg.sync_safe_descriptor(
                &src.origin,
                &src.source_id,
                &desc.name,
                &desc.api_origins,
                &desc.download_origins,
            ) {
                Ok(Some(pending)) => pending_updates.push(pending),
                Ok(None) => {
                    if let Some(updated) = reg.find(&src.origin, &src.source_id) {
                        *src = updated.clone();
                    }
                }
                Err(_) => {}
            }
        }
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
        saved: reg.sources().to_vec(),
        loaded,
        raw_listings,
        counts,
        pending_updates,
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
        if st.settings_ui.active_source_update.is_some() {
            if !st.settings_ui.add_source_busy {
                st.settings_ui.active_source_update = None;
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
        if st.installed.close_active_modal() {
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
        families: (DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY),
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
