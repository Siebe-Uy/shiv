//! Shiv desktop client (Rune) powered by `rune-kit` and `rune-i18n`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

mod activity;
mod browse;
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
mod settings;
mod theme;
mod thumbs_pool;
mod ui_kit;
mod updater;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rune::tok::{TextStyle, radius, type_};
use rune::{
    App, AppHandle, AppSpec, Color, Cursor, Cx, El, GpuMemoryPolicy, Key, Spring, TextEdit, Tx,
    Waker, col, el, icon, row, spacer, text,
};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Kit, shell};
use shiv_api::{Client, ModDto, NativeListing, NativeSourceClient, is_https_or_loopback};
use shiv_app::game_locator::{locate_game, set_game_root_override};
use shiv_app::link_target::ClipboardTarget;
use shiv_app::pack_store::PackStore;
use shiv_app::runtime::{
    SerialWriter, open_system_link, release_freed_memory, spawn_open_link, spawn_worker,
    tune_allocator,
};
use shiv_app::source_filter::{self, SourceKey};
use shiv_core::activity::{self as core_activity, ActivityKind};
use shiv_core::registry::{AddedSource, Registry};
use shiv_core::settings::{self as core_settings, AppSettings, NavLayout, StartupScreen};
use shiv_core::steam_user::{TrackerSite, discover_accounts, parse_account_id};

use crate::activity::{ActivityState, RetryTarget};
use crate::browse::{
    BrowseState, CatalogBundle, LoadStatus, build_catalog_bundle, native_listing_to_mod_dto,
};
use crate::clipboard::{ClipboardState, ResolvedClipboard};
use crate::complock::{CompLockSection, CompLockState};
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
use crate::theme::{ColorMode, Palette, SystemThemeCtx, ThemeId, kit_for, resolve_palette};
use crate::updater::{UpdateStatus, UpdaterState};

const DEFAULT_API_URL: &str = "https://api.deadlockmods.app/api";
const BRAND_TITLE: TextStyle = TextStyle::new(19.0, 800.0).tracking(1.6);
const KICKER: TextStyle = TextStyle::new(9.5, 700.0).mono().tracking(0.8);
const BADGE_FONT: TextStyle = TextStyle::new(10.0, 700.0).mono();

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Screen {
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
    bundle: CatalogBundle,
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
}

#[allow(clippy::struct_excessive_bools)]
struct State {
    api_url: String,
    screen: Screen,
    pack_store: Arc<PackStore>,
    prefs: UiPrefs,
    prefs_saver: PrefsSaver,
    app_settings: AppSettings,
    app_saver: AppSettingsSaver,
    source_writer: SerialWriter,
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
    omarchy_theme: Option<OmarchyTheme>,
    omarchy_refreshing: bool,
    is_sample: bool,
    boot_started: bool,
    load_started: bool,
    handle: Option<AppHandle<State>>,
    probe: ActiveProbe,
}

impl State {
    fn minimal(api_url: String, probe: ActiveProbe) -> Self {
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
            omarchy_theme: None,
            omarchy_refreshing: false,
            is_sample: false,
            boot_started: false,
            load_started: false,
            handle: None,
            probe,
        }
    }

    #[cfg(test)]
    fn new_for_test() -> Self {
        let mut s = Self::minimal(DEFAULT_API_URL.to_owned(), ActiveProbe::None);
        load_browse_dark(&mut s);
        s
    }

    fn apply_scene_prefs(&mut self, prefs: UiPrefs) {
        self.prefs = prefs;
        i18n::apply_locale(prefs.lang);
    }

    fn save_app_settings(&self) {
        if !self.is_sample {
            self.app_saver.schedule_save(self.app_settings.clone());
        }
    }

    fn has_active_modal(&self) -> bool {
        self.launch.dialog_open
            || self.conflict.has_modal()
            || self.browse.download_picker.is_some()
            || self.browse.registries_modal_open
            || self.repair.confirm.is_some()
            || self.installed.has_modal()
    }

    fn set_screen(&mut self, next: Screen) {
        if self.screen == next {
            return;
        }
        if !self.is_sample && self.screen == Screen::CompLock {
            self.complock.trim_previews();
        }
        if !self.is_sample && self.screen == Screen::Performance {
            self.perf.drop_heavy_caches();
        }
        if !self.is_sample && self.screen == Screen::Installed {
            self.installed.thumbs.clear();
            self.installed.thumb_pixels.clear_and_trim();
        }
        self.screen = next;
        self.refresh_screen_data(next);
    }

    fn refresh_screen_data(&mut self, screen: Screen) {
        match screen {
            Screen::Installed => installed::reload(self, false, installed_hooks()),
            Screen::Crosshair => crosshair::reload(self, false, crosshair_hooks()),
            Screen::CompLock | Screen::Performance => {
                performance::refresh_disk_state(self, screen == Screen::Performance, perf_hooks());
            }
            Screen::Repair => repair::scan_if_needed(self, false, repair_hooks()),
            Screen::Profiles => profiles::refresh(self, true, profiles_hooks()),
            Screen::Browse | Screen::Activity | Screen::Settings => {}
        }
    }

    fn toggle_startup_dropdown(&mut self) {
        self.settings_ui.lang_dropdown_open = false;
        self.settings_ui.startup_dropdown_open = !self.settings_ui.startup_dropdown_open;
    }

    fn close_startup_dropdown(&mut self) {
        self.settings_ui.startup_dropdown_open = false;
    }

    fn toggle_lang_dropdown(&mut self) {
        self.settings_ui.startup_dropdown_open = false;
        self.settings_ui.lang_dropdown_open = !self.settings_ui.lang_dropdown_open;
    }

    fn close_lang_dropdown(&mut self) {
        self.settings_ui.lang_dropdown_open = false;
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
            self.handle.clone(),
        );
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
                });
            }
        });
    }

    fn apply_steam_id(&mut self) {
        let trimmed = self.settings_ui.steam_id_input.text.trim();
        if trimmed.is_empty() {
            self.app_settings.tracker.player_id_override = None;
            self.save_app_settings();
        } else if parse_account_id(trimmed).is_some() {
            self.app_settings.tracker.player_id_override = Some(trimmed.to_owned());
            self.save_app_settings();
        }
    }

    fn clear_steam_id(&mut self) {
        self.settings_ui.steam_id_input = TextEdit::new("");
        self.app_settings.tracker.player_id_override = None;
        self.save_app_settings();
    }

    fn pick_steam_account(&mut self, account_id: u32) {
        let id_str = account_id.to_string();
        self.settings_ui.steam_id_input = TextEdit::new(&id_str);
        self.app_settings.tracker.player_id_override = Some(id_str);
        self.save_app_settings();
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
        let base = self.browse.mods_arc();
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-sources",
            move || -> Result<AppliedSourceData, String> {
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(&base, catalog_len, src.loaded);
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
            self.settings_ui.add_source_status =
                Some("Source URL must use https:// (or loopback http).".into());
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
            self.settings_ui.add_source_status = Some("Could not spawn source worker.".into());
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
        let base = self.browse.mods_arc();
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
                let bundle = CatalogBundle::with_replaced_sources(&base, catalog_len, src.loaded);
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
        let base = self.browse.mods_arc();
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-toggle-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.set_enabled(&origin, &source_id, enabled)
                    .map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(&base, catalog_len, src.loaded);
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
        let base = self.browse.mods_arc();
        let catalog_len = self.browse.bundle.catalog_len;
        spawn_worker(
            "shiv-rune-remove-source",
            move || -> Result<AppliedSourceData, String> {
                let paths = locate_game().map_err(|e| e.to_string())?;
                let mut reg = Registry::load(&paths).map_err(|e| e.to_string())?;
                reg.remove(&origin, &source_id).map_err(|e| e.to_string())?;
                let src = fetch_sources_blocking()?;
                let bundle = CatalogBundle::with_replaced_sources(&base, catalog_len, src.loaded);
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
        spawn_worker(
            "shiv-rune-boot",
            || {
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
                    .map(core_activity::load_from)
                    .unwrap_or_default();
                let steam_accounts = discover_accounts();
                let omarchy_theme = os_theme::load_omarchy_theme();
                BootPayload {
                    prefs,
                    app_settings,
                    gb_enabled,
                    src_filter,
                    activity_path,
                    activity_entries,
                    steam_accounts,
                    omarchy_theme,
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
        if matches!(self.probe, ActiveProbe::None) {
            self.screen = Screen::from_startup(boot.app_settings.effective_startup_screen());
        }
        let nsfw = boot.app_settings.show_nsfw_by_default;
        self.app_settings = boot.app_settings;
        self.omarchy_theme = boot.omarchy_theme;
        self.browse.gamebanana_enabled = boot.gb_enabled;
        self.browse.set_source(boot.src_filter);
        self.browse.set_show_nsfw(nsfw);
        self.installed.show_nsfw = nsfw;
        self.activity
            .load_history_data(boot.activity_path, boot.activity_entries);
        self.start_live_load();
    }

    fn refresh_omarchy_theme(&mut self) {
        if self.is_sample || self.omarchy_refreshing {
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
        let started = spawn_worker(
            "shiv-rune-catalog",
            move || -> Result<CatalogLoadData, String> {
                let client = Client::new(&api_url);
                let mods = client.list_mods().map_err(|e| e.to_string())?;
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
                let bundle = build_catalog_bundle(mods, loaded);
                release_freed_memory();
                Ok(CatalogLoadData {
                    bundle,
                    source_meta,
                })
            },
            move |result| {
                catalog_handle.update(move |s, tx| match result {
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
                        s.browse.apply_loaded_bundle(data.bundle, listings);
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
                    }
                });
            },
        );
        if !started {
            self.load_started = false;
            self.browse.status = LoadStatus::Error("Could not spawn catalog worker thread.".into());
        }

        if matches!(self.probe, ActiveProbe::None) {
            let store = Arc::clone(&self.pack_store);
            let h2 = handle.clone();
            PackStore::refresh_if_due(&store, move || {
                h2.update(|s, _| {
                    s.complock.sync_from_store();
                });
            });
            browse::refresh_installed_ids(self, browse_hooks());
            launch::check_health(self, false, launch_hooks());
            self.refresh_screen_data(self.screen);
            if self.app_settings.auto_check_updates {
                updater::check_for_updates(
                    self,
                    true,
                    Arc::clone(&self.pack_store),
                    |s| &mut s.updater,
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
    }

    fn on_profiles_switched(&mut self) {
        self.on_mods_changed();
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
                self.installed.open_local_modal("", "Retry link install");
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
                    .find(|m| m.remote_id == remote_id)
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
                    self.installed.open_local_modal(&url, "Linked mod");
                    self.set_screen(Screen::Installed);
                }
            }
            ClipboardTarget::DeadlockerPage { slug } => {
                let url = format!("https://deadlocker.net/mods/{slug}");
                self.installed.open_local_modal(&url, "Deadlocker mod");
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
            ClipboardTarget::RegistryUrl { url } => {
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
                if let Some(src) = self.settings_ui.saved_sources.iter().find(|src| {
                    src.descriptor_url.trim().trim_end_matches('/') == needle
                        || src.origin.trim().trim_end_matches('/') == needle
                        || needle.starts_with(src.origin.trim().trim_end_matches('/'))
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
                        target: ClipboardTarget::RegistryUrl { url },
                        local_suggested_name,
                    });
                    return;
                }
                self.browse.close_detail();
                self.browse.registries_modal_open = true;
                self.settings_ui.add_source_input = TextEdit::new(&url);
                self.set_screen(Screen::Browse);
                self.review_custom_source();
            }
        }
    }
}

fn browse_hooks() -> browse::Hooks<State> {
    browse::Hooks {
        read: |s| &s.browse,
        write: |s| &mut s.browse,
        read_tabs: |s| &s.browse.detail_tabs,
        write_tabs: |s| &mut s.browse.detail_tabs,
        edit: |s| &mut s.browse.search,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        api_url: |s| s.api_url.clone(),
        retry: State::retry_load,
        select_source: State::set_browse_source,
        toggle_nsfw: State::set_browse_nsfw,
        on_installed_changed: State::on_mods_changed,
    }
}

fn installed_hooks() -> installed::Hooks<State> {
    installed::Hooks {
        write: |s| &mut s.installed,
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
        update_browse_mod: |s, id| browse::start_install(s, id, browse_hooks()),
        on_mods_changed: State::on_mods_changed,
    }
}

fn perf_hooks() -> performance::Hooks<State> {
    performance::Hooks {
        write: |s| &mut s.perf,
        write_activity: |s| &mut s.activity,
        write_conflict: |s| &mut s.conflict,
        handle_of: |s| s.handle.clone(),
        on_installed_changed: State::on_mods_changed,
    }
}

fn crosshair_hooks() -> crosshair::Hooks<State> {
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

fn repair_hooks() -> repair::Hooks<State> {
    repair::Hooks {
        write: |s| &mut s.repair,
        handle_of: |s| s.handle.clone(),
        on_repair_changed: |s, summary, pkgs| {
            let detail = if pkgs.is_empty() {
                summary
            } else {
                format!("{summary} ({})", pkgs.join(", "))
            };
            s.activity.record_entry(
                ActivityKind::Repaired,
                "Mod Repair Overlay",
                detail,
                None,
                None,
                Some("Repair".into()),
                Some("repair".into()),
                None,
            );
            s.on_mods_changed();
        },
    }
}

fn profiles_hooks() -> profiles::Hooks<State> {
    profiles::Hooks {
        write: |s| &mut s.profiles,
        handle_of: |s| s.handle.clone(),
        on_switched: State::on_profiles_switched,
    }
}

fn launch_hooks() -> launch::Hooks<State> {
    launch::Hooks {
        write: |s| &mut s.launch,
        handle_of: |s| s.handle.clone(),
        open_repair: |s| s.set_screen(Screen::Repair),
        on_game_toggled: |s| {
            launch::check_health(s, true, launch_hooks());
        },
    }
}

fn activity_hooks() -> activity::Hooks<State> {
    activity::Hooks {
        write: |s| &mut s.activity,
        cancel_transfer: State::cancel_transfer,
        retry_transfer: State::retry_transfer,
    }
}

fn conflict_hooks() -> conflict::Hooks<State> {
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

fn seed_all_showcase_base(s: &mut State, prefs: UiPrefs, screen: Screen) {
    s.is_sample = true;
    s.screen = screen;
    s.apply_scene_prefs(prefs);
    s.app_settings = AppSettings::default();
    s.settings_ui.seed_showcase();
    s.profiles.seed_showcase();
}

fn load_browse_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Browse,
    );
    s.browse.seed_sample_mods();
}

fn load_browse_light(s: &mut State) {
    load_browse_dark(s);
    s.prefs.mode = ColorMode::Light;
}

fn load_browse_deadchaps(s: &mut State) {
    load_browse_dark(s);
    s.prefs.theme = ThemeId::Deadchaps;
}

fn load_browse_statlocker(s: &mut State) {
    load_browse_dark(s);
    s.prefs.theme = ThemeId::Statlocker;
}

fn load_browse_detail(s: &mut State) {
    load_browse_dark(s);
    s.browse.open_catalog_detail("mod-0");
}

fn load_browse_detail_light(s: &mut State) {
    load_browse_light(s);
    s.browse.open_catalog_detail("mod-0");
}

fn load_installed_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Installed,
    );
    s.installed.seed_showcase();
}

fn load_crosshair_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Crosshair,
    );
    s.crosshair.seed_showcase();
}

fn load_complock_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", Some("particles"), false, 0.50);
}

fn load_complock_light(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Light,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.45", Some("particles"), false, 0.62);
}

fn load_complock_compare(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CompLock,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::CompLock,
    );
    s.complock.seed_showcase(
        CompLockSection::Effects,
        "2.15",
        Some("particles"),
        false,
        0.54,
    );
}

fn load_gameinfo_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Performance,
    );
    s.perf.seed_showcase();
}

fn load_repair_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Repair,
    );
    s.repair.seed_showcase();
}

fn load_profiles_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Profiles,
    );
    s.profiles.seed_showcase();
}

fn load_activity_scene(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Activity,
    );
    s.activity.seed_showcase();
}

fn load_sidebar_collapsed(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: true,
        },
        Screen::CompLock,
    );
    s.launch.can_launch_vanilla = true;
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", Some("particles"), false, 0.50);
}

fn load_topbar(s: &mut State) {
    load_browse_dark(s);
    s.app_settings.nav_layout = NavLayout::TopBar;
}

fn load_complock_de(s: &mut State) {
    load_complock_locale(s, "de", ThemeId::BrassNoir, ColorMode::Dark, true);
}

fn load_complock_ru(s: &mut State) {
    load_complock_locale(s, "ru", ThemeId::CompLock, ColorMode::Dark, false);
}

fn load_complock_zh(s: &mut State) {
    load_complock_locale(s, "zh-hans", ThemeId::CursedJade, ColorMode::Dark, false);
}

fn load_complock_ja(s: &mut State) {
    load_complock_locale(s, "ja", ThemeId::CompLock, ColorMode::Light, false);
}

fn load_complock_locale(
    s: &mut State,
    locale_id: &'static str,
    theme: ThemeId,
    mode: ColorMode,
    hud_gallery: bool,
) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme,
            mode,
            lang: LangPref::Fixed(locale_id),
            sidebar_collapsed: false,
        },
        Screen::CompLock,
    );
    s.complock
        .seed_showcase(CompLockSection::All, "2.15", None, hud_gallery, 0.50);
}

fn load_settings_dark(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::CursedJade,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Settings,
    );
}

fn showcase_omarchy() -> Option<OmarchyTheme> {
    os_theme::parse_omarchy_colors(
        "mode = \"dark\"\naccent = \"#7aa2f7\"\nselection = \"#292e42\"\nmuted = \"#414868\"\nbackground = \"#1a1b26\"\ndark_background = \"#13141c\"\ndarker_background = \"#0e0e14\"\nlighter_background = \"#24283b\"\nforeground = \"#a9b1d6\"\ndark_foreground = \"#565f89\"\nbright_foreground = \"#c0caf5\"\nred = \"#f7768e\"\nyellow = \"#e0af68\"\ngreen = \"#9ece6a\"\n",
        Some("tokyo-night".into()),
        Some("showcase".into()),
    )
}

fn load_settings_brass(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::BrassNoir,
            mode: ColorMode::Dark,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Settings,
    );
    s.omarchy_theme = showcase_omarchy();
}

fn load_settings_system(s: &mut State) {
    seed_all_showcase_base(
        s,
        UiPrefs {
            theme: ThemeId::System,
            mode: ColorMode::System,
            lang: LangPref::Fixed("en"),
            sidebar_collapsed: false,
        },
        Screen::Settings,
    );
    s.omarchy_theme = showcase_omarchy();
}

fn load_browse_registries(s: &mut State) {
    load_browse_dark(s);
    s.browse.registries_modal_open = true;
}

fn setup_state(s: &mut State, waker: Waker) {
    s.browse.thumbs.set_waker(waker.clone());
    s.installed.thumbs.set_waker(waker.clone());
    s.complock.preview_pool.set_waker(waker);
}

fn poll_state(s: &mut State, _now: f64, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.browse.is_scroll_settled() {
        changed |= s.browse.drain_completed();
        if s.browse.deferred_thumb_fetch.swap(false, Ordering::Relaxed) {
            changed = true;
        }
    } else if s.browse.thumbs.has_completed()
        || s.browse.deferred_thumb_fetch.load(Ordering::Relaxed)
    {
        tx.wake_after(Duration::from_millis(140));
    }
    changed |= s.installed.drain_completed() | s.complock.drain_completed();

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

fn resolved_tracker_links(s: &State) -> Vec<(TrackerSite, String)> {
    let detected = s.settings_ui.steam_accounts.first().map(|a| a.account_id);
    let Some(account_id) = s.app_settings.resolved_account_id(detected) else {
        return Vec::new();
    };
    s.app_settings
        .visible_trackers()
        .into_iter()
        .filter_map(|site| site.profile_url(account_id).map(|url| (site, url)))
        .collect()
}

fn active_screen_content(
    s: &State,
    p: &Palette,
    kit: &Kit,
    sys_theme: SystemThemeCtx<'_>,
    stage_width: f32,
    overlay_layer: &mut Vec<El>,
) -> El {
    match s.screen {
        Screen::Browse => browse::view(&s.browse, s.launch.running, p, kit, browse_hooks()),
        Screen::Installed => {
            installed::view(&s.installed, s.launch.running, p, kit, installed_hooks())
        }
        Screen::Crosshair => {
            crosshair::view(&s.crosshair, s.launch.running, p, kit, crosshair_hooks())
        }
        Screen::CompLock => complock::view(
            &s.complock,
            &s.perf,
            s.launch.running,
            p,
            kit,
            |st| &mut st.complock,
            perf_hooks(),
        ),
        Screen::Performance => performance::view(&s.perf, s.launch.running, p, kit, perf_hooks()),
        Screen::Repair => repair::view(&s.repair, s.launch.running, p, kit, repair_hooks()),
        Screen::Profiles => profiles::view(&s.profiles, s.launch.running, p, kit, profiles_hooks()),
        Screen::Activity => activity::view(&s.activity, p, kit, activity_hooks()),
        Screen::Settings => settings::view(
            &settings::ViewCtx {
                p,
                kit,
                prefs: s.prefs,
                app: &s.app_settings,
                ui: &s.settings_ui,
                updater: &s.updater,
                sys_theme,
                stage_width,
                registries_count: s.settings_ui.saved_sources.len(),
                cache_counts: (
                    s.browse.thumb_pixels.len() + s.installed.thumb_pixels.len(),
                    s.complock.preview_pixels.len(),
                ),
            },
            settings_hooks(),
            overlay_layer,
        ),
    }
}

const fn settings_hooks() -> settings::Hooks<State> {
    settings::Hooks {
        mode: State::set_mode,
        theme: State::set_theme,
        lang: State::set_lang,
        toggle_lang_dropdown: State::toggle_lang_dropdown,
        close_lang_dropdown: State::close_lang_dropdown,
        startup_screen: State::set_startup_screen,
        toggle_startup_dropdown: State::toggle_startup_dropdown,
        close_startup_dropdown: State::close_startup_dropdown,
        show_nsfw_default: State::set_show_nsfw_default,
        nav_layout: State::set_nav_layout,
        toggle_compact: State::toggle_sidebar_collapsed,
        toggle_section: State::toggle_section,
        auto_updates: State::set_auto_updates,
        check_updates: State::check_updates_manual,
        apply_update: State::apply_update,
        restart_update: State::restart_update,
        game_path_edit: |st| &mut st.settings_ui.game_path_input,
        browse_game_path: State::browse_game_path,
        apply_game_path: State::apply_game_path,
        reset_game_path: State::reset_game_path,
        rescan_steam: State::rescan_steam,
        steam_id_edit: |st| &mut st.settings_ui.steam_id_input,
        apply_steam_id: State::apply_steam_id,
        clear_steam_id: State::clear_steam_id,
        pick_steam_account: State::pick_steam_account,
        toggle_tracker_site: State::toggle_tracker_site,
        open_registries_in_browse: State::open_registries_in_browse,
    }
}

const fn sources_hooks() -> settings::SourcesHooks<State> {
    settings::SourcesHooks {
        gamebanana_enabled: State::set_gamebanana_enabled,
        add_source_edit: |st| &mut st.settings_ui.add_source_input,
        add_source: State::review_custom_source,
        confirm_add_source: State::confirm_custom_source,
        cancel_add_source: State::cancel_custom_source,
        toggle_source: State::toggle_custom_source,
        remove_source: State::remove_custom_source,
    }
}

fn active_overlay(s: &State, p: &Palette, kit: &Kit) -> Option<El> {
    if let Some(ov) = installed::overlay_view(&s.installed, p, kit, installed_hooks()) {
        return Some(ov);
    }
    if let Some(modal) = conflict::modal_view(&s.conflict, p, kit, conflict_hooks()) {
        return Some(modal);
    }
    if let Some(dlg) = launch::dialog_view(&s.launch, p, kit, launch_hooks()) {
        return Some(dlg);
    }
    if let Some(dlg) = repair::dialog_view(&s.repair, p, kit, repair_hooks()) {
        return Some(dlg);
    }
    if let Some(dlg) = browse::registries_modal(
        &s.browse,
        &s.settings_ui,
        p,
        kit,
        |st| &mut st.browse,
        sources_hooks(),
    ) {
        return Some(dlg);
    }
    browse::download_picker_modal(&s.browse, p, kit, browse_hooks())
}

fn view(s: &State, cx: &mut Cx<State>) -> El {
    let sys_theme = SystemThemeCtx {
        system_dark: cx.system_dark(),
        os_accent: cx.accent(),
        omarchy: s.omarchy_theme.as_ref(),
    };
    let p = resolve_palette(s.prefs.theme, s.prefs.mode, &sys_theme);
    let kit = kit_for(&p);

    let (win_w, _) = cx.window_size();
    let sidebar_w = if s.app_settings.nav_layout == NavLayout::TopBar {
        0.0
    } else if s.prefs.sidebar_collapsed {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_EXPANDED_W
    };
    let stage_width = (win_w - sidebar_w).max(320.0);

    let mut overlay_layer = Vec::new();
    let content = active_screen_content(s, &p, &kit, sys_theme, stage_width, &mut overlay_layer);
    let shell_el = if s.app_settings.nav_layout == NavLayout::TopBar {
        col()
            .key("app-shell")
            .w_full()
            .h_full()
            .fill(p.bg)
            .child(top_bar(s, &p))
            .child(
                el().key("main-stage")
                    .grow(1.0)
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .child(content),
            )
    } else {
        row()
            .key("app-shell")
            .w_full()
            .h_full()
            .fill(p.bg)
            .child(sidebar(s, &p, &kit))
            .child(
                el().key("main-stage")
                    .grow(1.0)
                    .h_full()
                    .shrink()
                    .min_h(0.0)
                    .child(content),
            )
    };

    let mut root = el()
        .key("window-root")
        .w_full()
        .h_full()
        .accepts_files(|_| true)
        .on_drop_files(|st: &mut State, files, _| {
            st.set_screen(Screen::Installed);
            installed::enqueue_dropped_files(st, files, installed_hooks());
        })
        .child(shell_el);

    for layer_el in overlay_layer {
        root = root.child(layer_el);
    }

    if let Some(overlay) = active_overlay(s, &p, &kit) {
        root = root.child(overlay);
    }
    root
}

const SIDEBAR_EXPANDED_W: f32 = 224.0;
const SIDEBAR_COLLAPSED_W: f32 = 64.0;
const NAV_ROW_H: f32 = 34.0;
const NAV_PITCH: f32 = 37.0;

#[derive(Clone, Copy)]
struct NavSpec {
    target: Screen,
    key: &'static str,
    label: &'static str,
    glyph: &'static rune::Icon,
    badge: usize,
}

fn visible_nav_items(
    app: &AppSettings,
    repair_count: usize,
    activity_count: usize,
) -> Vec<NavSpec> {
    let mut items = vec![
        NavSpec {
            target: Screen::Browse,
            key: "nav-browse",
            label: i18n::nav_browse(),
            glyph: &icons::BROWSE,
            badge: 0,
        },
        NavSpec {
            target: Screen::Installed,
            key: "nav-installed",
            label: i18n::nav_installed(),
            glyph: &icons::INSTALLED,
            badge: 0,
        },
    ];
    if !app.hidden.crosshair {
        items.push(NavSpec {
            target: Screen::Crosshair,
            key: "nav-crosshair",
            label: i18n::nav_crosshair(),
            glyph: &icons::CROSSHAIR,
            badge: 0,
        });
    }
    if !app.hidden.complock {
        items.push(NavSpec {
            target: Screen::CompLock,
            key: "nav-complock",
            label: i18n::nav_complock(),
            glyph: &icons::COMPLOCK,
            badge: 0,
        });
    }
    if !app.hidden.performance {
        items.push(NavSpec {
            target: Screen::Performance,
            key: "nav-performance",
            label: i18n::nav_performance(),
            glyph: &icons::GAMEINFO,
            badge: 0,
        });
    }
    if !app.hidden.repair {
        items.push(NavSpec {
            target: Screen::Repair,
            key: "nav-repair",
            label: i18n::nav_repair(),
            glyph: &icons::REPAIR,
            badge: repair_count,
        });
    }
    if shiv_core::profiles::supported() && !app.hidden.profiles {
        items.push(NavSpec {
            target: Screen::Profiles,
            key: "nav-profiles",
            label: i18n::nav_profiles(),
            glyph: &icons::PROFILES,
            badge: 0,
        });
    }
    if !app.hidden.activity {
        items.push(NavSpec {
            target: Screen::Activity,
            key: "nav-activity",
            label: i18n::nav_activity(),
            glyph: &icons::ACTIVITY,
            badge: activity_count,
        });
    }
    items
}

#[allow(clippy::cast_precision_loss)]
fn sidebar(s: &State, p: &Palette, kit: &Kit) -> El {
    let collapsed = s.prefs.sidebar_collapsed;
    let bar_w = if collapsed {
        SIDEBAR_COLLAPSED_W
    } else {
        SIDEBAR_EXPANDED_W
    };
    let inner_w = bar_w - if collapsed { 20.0 } else { 28.0 };

    let toggle_label = if collapsed {
        i18n::sidebar_expand()
    } else {
        i18n::sidebar_collapse()
    };
    let collapse_btn = IconButton::new(&shell::SIDEBAR)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .expanded(!collapsed)
        .label(toggle_label)
        .help(toggle_label)
        .on_press(|st: &mut State| st.toggle_sidebar_collapsed())
        .build(kit)
        .key("sidebar-toggle");

    let brand_logo = el()
        .key("brand-logo")
        .size(36.0, 36.0)
        .child(icons::shiv_logo(p, 36.0));
    let brand = if collapsed {
        col()
            .w_full()
            .gap(8.0)
            .pb(10.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
            .child(brand_logo)
            .child(collapse_btn)
    } else {
        row()
            .w_full()
            .gap(10.0)
            .pb(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
            .child(brand_logo)
            .child(text("SHIV").font(BRAND_TITLE).color(p.text))
            .child(spacer())
            .child(collapse_btn)
    };

    let items = visible_nav_items(
        &s.app_settings,
        s.repair.fixable_count(),
        s.activity.active_count(),
    );
    let active_idx = items.iter().position(|item| item.target == s.screen);
    let nav_h = (items.len() as f32) * NAV_PITCH - (NAV_PITCH - NAV_ROW_H);

    let mut nav = el().key("sidebar-nav").w(inner_w).h(nav_h);
    if let Some(idx) = active_idx {
        // Distinct key per collapsed state prevents horizontal stretch artifacts while keeping
        // smooth vertical tab gliding.
        let sel_key = if collapsed {
            "nav-sel-mini"
        } else {
            "nav-sel-full"
        };
        nav = nav.child(
            el().key(sel_key)
                .absolute(0.0, (idx as f32) * NAV_PITCH)
                .size(inner_w, NAV_ROW_H)
                .radius(radius::SM)
                .fill(p.surface_raised)
                .border(1.0, p.accent.alpha(0.75))
                .lead(Spring::new(0.08, 0.0), Spring::new(0.11, 0.0)),
        );
    }
    for (idx, item) in items.into_iter().enumerate() {
        let active = item.target == s.screen;
        nav = nav.child(
            nav_item(item, active, collapsed, inner_w, p).absolute(0.0, (idx as f32) * NAV_PITCH),
        );
    }

    let mut bar = col()
        .key("sidebar")
        .w(bar_w)
        .h_full()
        .clip_rounded(0.0)
        .px(if collapsed { 10.0 } else { 14.0 })
        .py(14.0)
        .gap(12.0)
        .fill(p.sidebar)
        .border_sides([0.0, 1.0, 0.0, 0.0], p.border)
        .child(brand);

    if !collapsed && shiv_core::profiles::supported() && !s.app_settings.hidden.profiles {
        let qs = profiles::quick_switcher(&s.profiles, s.launch.running, p, profiles_hooks());
        if s.profiles.active_name().is_some() {
            bar = bar.child(qs);
        }
    }

    bar.child(nav)
        .child(spacer())
        .child(sidebar_footer(s, p, collapsed))
}

fn tracker_icon_button(site: TrackerSite, url: String, icon_px: f32, p: &Palette) -> El {
    el().key(format!("tracker-{}", site.id()))
        .size(32.0, 32.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(p.pill)
        .border(1.0, p.border)
        .hover_fill(p.pill_hover)
        .label(site.label())
        .help(site.label())
        .child(icons::tracker_favicon_el(site, icon_px))
        .on_press(move |_: &mut State| {
            spawn_open_link(
                "shiv-rune-tracker",
                url.clone(),
                Arc::new(open_system_link),
                |_| {},
            );
        })
}

fn update_notice_pill(updater: &UpdaterState, p: &Palette) -> Option<El> {
    let (label, bg_fill, fg_col, ready) = match &updater.status {
        UpdateStatus::Available { tag, .. } => {
            (format!("Update {tag}"), p.accent_soft, p.accent, false)
        }
        UpdateStatus::ReadyToRestart { tag, .. } => {
            (i18n::updates_restart(tag), p.ok.alpha(0.18), p.ok, true)
        }
        _ => return None,
    };
    Some(
        el().key("sidebar-update-pill")
            .w_full()
            .h(28.0)
            .px(10.0)
            .cursor(Cursor::Pointer)
            .radius(radius::SM)
            .fill(bg_fill)
            .border(1.0, fg_col.alpha(0.5))
            .hover_fill(bg_fill)
            .child(
                row()
                    .w_full()
                    .h_full()
                    .gap(6.0)
                    .center_y()
                    .child(icon(&icons::ALERT, 12.0).color(fg_col))
                    .child(
                        text(label)
                            .font(type_::LABEL)
                            .color(fg_col)
                            .grow(1.0)
                            .min_w(0.0)
                            .truncate(),
                    ),
            )
            .on_press(move |s: &mut State| {
                if ready {
                    s.restart_update();
                } else {
                    s.set_screen(Screen::Settings);
                }
            }),
    )
}

fn sidebar_footer(s: &State, p: &Palette, collapsed: bool) -> El {
    let trackers = resolved_tracker_links(s);
    if collapsed {
        return sidebar_footer_collapsed(s, p, trackers);
    }

    let mut footer = col()
        .w_full()
        .gap(8.0)
        .pt(10.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);

    if !trackers.is_empty() {
        let mut icon_row = row().w_full().gap(6.0).center_y();
        for (site, url) in trackers {
            icon_row = icon_row.child(tracker_icon_button(site, url, 20.0, p));
        }
        footer = footer.child(
            col()
                .key("sidebar-trackers")
                .w_full()
                .gap(5.0)
                .child(
                    text(i18n::sidebar_trackers())
                        .font(KICKER)
                        .color(p.text_subtle),
                )
                .child(icon_row),
        );
    }

    if let Some(pill) = update_notice_pill(&s.updater, p) {
        footer = footer.child(pill);
    }

    footer.child(launch::sidebar_panel(&s.launch, p, launch_hooks(), |st| {
        st.set_screen(Screen::Settings);
    }))
}

fn sidebar_footer_collapsed(s: &State, p: &Palette, trackers: Vec<(TrackerSite, String)>) -> El {
    let mut footer = col()
        .w_full()
        .gap(6.0)
        .pt(10.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], p.border);
    for (site, url) in trackers {
        footer = footer.child(tracker_icon_button(site, url, 18.0, p));
    }
    footer.child(launch::sidebar_panel_collapsed(
        &s.launch,
        p,
        launch_hooks(),
        |st| st.set_screen(Screen::Settings),
    ))
}

fn nav_item(spec: NavSpec, active: bool, collapsed: bool, width: f32, p: &Palette) -> El {
    let icon_key = if collapsed {
        format!("{}-ico-m", spec.key)
    } else {
        format!("{}-ico", spec.key)
    };
    let icon_el =
        icon(spec.glyph, 15.0)
            .key(icon_key)
            .color(if active { p.accent } else { p.text_muted });
    let inner = if collapsed {
        row().w_full().h_full().center().child(icon_el)
    } else {
        let mut r = row()
            .w_full()
            .h_full()
            .gap(9.0)
            .center_y()
            .child(el().w(3.0).h(16.0).radius(1.5).fill(if active {
                p.accent
            } else {
                Color::TRANSPARENT
            }))
            .child(icon_el)
            .child(
                text(spec.label)
                    .font(if active { type_::LABEL } else { type_::BODY })
                    .color(if active { p.text } else { p.text_muted })
                    .grow(1.0)
                    .min_w(0.0)
                    .shrink()
                    .truncate(),
            );
        if spec.badge > 0 {
            r = r.child(
                el().px(5.0).py(1.0).radius(4.0).fill(p.accent_soft).child(
                    text(spec.badge.to_string())
                        .font(BADGE_FONT)
                        .color(p.accent),
                ),
            );
        }
        r
    };

    let target = spec.target;
    el().key(spec.key)
        .label(spec.label)
        .size(width, NAV_ROW_H)
        .px(if collapsed { 0.0 } else { 8.0 })
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(Color::TRANSPARENT)
        .hover_fill(if active {
            Color::TRANSPARENT
        } else {
            p.pill.alpha(0.65)
        })
        .press_scale(0.985)
        .child(inner)
        .on_press(move |s: &mut State| s.set_screen(target))
}

fn top_bar(s: &State, p: &Palette) -> El {
    let items = visible_nav_items(
        &s.app_settings,
        s.repair.fixable_count(),
        s.activity.active_count(),
    );
    let mut tabs = row().key("top-nav-tabs").gap(3.0).center_y();
    for spec in items {
        let active = spec.target == s.screen;
        tabs = tabs.child(
            el().key(spec.key)
                .h(32.0)
                .px(9.0)
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if active {
                    p.surface_raised
                } else {
                    Color::TRANSPARENT
                })
                .border_sides(
                    [0.0, 0.0, if active { 2.0 } else { 0.0 }, 0.0],
                    if active { p.accent } else { Color::TRANSPARENT },
                )
                .hover_fill(if active { p.surface_raised } else { p.pill })
                .child(
                    row()
                        .h_full()
                        .gap(5.0)
                        .center_y()
                        .child(icon(spec.glyph, 14.0).color(if active {
                            p.accent
                        } else {
                            p.text_muted
                        }))
                        .child(text(spec.label).font(type_::LABEL).color(if active {
                            p.text
                        } else {
                            p.text_muted
                        })),
                )
                .on_press(move |st: &mut State| st.set_screen(spec.target)),
        );
    }

    row()
        .key("topbar")
        .w_full()
        .h(52.0)
        .px(12.0)
        .gap(10.0)
        .center_y()
        .fill(p.sidebar)
        .border_sides([0.0, 0.0, 1.0, 0.0], p.border)
        .child(
            row()
                .gap(8.0)
                .center_y()
                .child(
                    el().key("brand-logo")
                        .size(28.0, 28.0)
                        .child(icons::shiv_logo(p, 28.0)),
                )
                .child(text("SHIV").font(BRAND_TITLE).color(p.text)),
        )
        .child(el().w(1.0).h(20.0).fill(p.border))
        .child(tabs)
        .child(spacer())
        .child(top_bar_controls(s, p))
}

fn top_bar_controls(s: &State, p: &Palette) -> El {
    let mut strip = row().gap(5.0).center_y();
    for (site, url) in resolved_tracker_links(s) {
        strip = strip.child(tracker_icon_button(site, url, 18.0, p));
    }
    strip
        .child(launch::topbar_controls(&s.launch, p, launch_hooks()))
        .child(
            el().key("nav-settings")
                .size(32.0, 32.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if s.screen == Screen::Settings {
                    p.surface_raised
                } else {
                    p.pill
                })
                .border(
                    1.0,
                    if s.screen == Screen::Settings {
                        p.accent
                    } else {
                        p.border
                    },
                )
                .hover_fill(p.pill_hover)
                .help(i18n::nav_settings())
                .label(i18n::nav_settings())
                .child(icon(&icons::SETTINGS, 15.0).color(p.text_muted))
                .on_press(|st: &mut State| st.set_screen(Screen::Settings)),
        )
}

fn on_key_capture_event(st: &mut State, ev: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if ev.key == Key::Escape {
        if st.browse.registries_modal_open {
            st.browse.registries_modal_open = false;
            return true;
        }
        if st.settings_ui.startup_dropdown_open {
            st.settings_ui.startup_dropdown_open = false;
            return true;
        }
        if st.settings_ui.lang_dropdown_open {
            st.settings_ui.lang_dropdown_open = false;
            return true;
        }
        if st.browse.category_menu_open {
            st.browse.category_menu_open = false;
            return true;
        }
        if st.browse.hero_menu_open {
            st.browse.hero_menu_open = false;
            return true;
        }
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
            false,
            |s| &mut s.clipboard,
            handle,
            State::open_clipboard_target,
        );
        return true;
    }
    false
}

fn main() {
    tune_allocator();

    let api_url = std::env::var("SHIV_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.to_owned());
    let probe_mode = probe::frame_probe_mode(std::env::var_os("SHIV_FRAME_PROBE").as_deref());
    let wait_for_scroll = std::env::var("SHIV_SCROLL_SECS").is_ok_and(|v| v.parse::<u64>().is_ok());
    let recorder = (probe_mode != FrameProbeMode::Off)
        .then(|| FrameRecorder::new(probe_mode, wait_for_scroll));

    let active_probe = if let Some(scroll) = ScrollProbe::from_env(recorder.clone()) {
        ActiveProbe::Scroll(scroll)
    } else if let Some(search) = SearchProbe::from_env(recorder.clone()) {
        ActiveProbe::Search(search)
    } else {
        ActiveProbe::None
    };

    let spec = AppSpec {
        scenes: &[
            ("sample", load_browse_dark),
            ("browse-brass", load_browse_dark),
            ("browse-light", load_browse_light),
            ("browse-deadchaps", load_browse_deadchaps),
            ("browse-statlocker", load_browse_statlocker),
            ("browse-detail", load_browse_detail),
            ("browse-detail-light", load_browse_detail_light),
            ("installed", load_installed_scene),
            ("crosshair", load_crosshair_scene),
            ("complock-dark", load_complock_dark),
            ("complock-light", load_complock_light),
            ("complock-compare", load_complock_compare),
            ("complock-de", load_complock_de),
            ("complock-ru", load_complock_ru),
            ("complock-zh", load_complock_zh),
            ("complock-ja", load_complock_ja),
            ("gameinfo", load_gameinfo_scene),
            ("repair", load_repair_scene),
            ("profiles", load_profiles_scene),
            ("activity", load_activity_scene),
            ("settings-dark", load_settings_dark),
            ("settings-brass", load_settings_brass),
            ("settings-system", load_settings_system),
            ("browse-registries", load_browse_registries),
            ("sidebar-collapsed", load_sidebar_collapsed),
            ("topbar", load_topbar),
        ],
        families: (
            "Inter, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, Liberation Sans, sans-serif",
            "JetBrains Mono, IBM Plex Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans Mono CJK JP, monospace",
        ),
        setup: Some(setup_state),
        poll: Some(poll_state),
        ..AppSpec::new("Shiv (Rune)", (1320.0, 840.0), || unreachable!(), view)
    };

    let init_probe = RefCell::new(Some(active_probe));
    let mut app = App::new(spec)
        .gpu_memory_policy(GpuMemoryPolicy::Manual {
            block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024),
        })
        .frame_latency(1)
        .on_focus(|st: &mut State, focused, _| {
            if !st.is_sample {
                if focused {
                    st.refresh_omarchy_theme();
                }
                let handle = st.handle.clone();
                let modal_open = st.has_active_modal();
                clipboard::on_window_focus(
                    st,
                    focused,
                    modal_open,
                    |s| &mut s.clipboard,
                    handle,
                    State::open_clipboard_target,
                );
            }
        })
        .on_key_capture(on_key_capture_event)
        .on_file_drag(|st: &mut State, over, _| {
            st.installed.drag_hovering = over;
        })
        .init(move || {
            let probe = init_probe.borrow_mut().take().unwrap_or(ActiveProbe::None);
            State::minimal(api_url.clone(), probe)
        });

    if let Some(rec) = &recorder {
        let rec_frame = Rc::clone(rec);
        app = app.on_frame_encoded(move |frame| {
            rec_frame.borrow_mut().record(frame);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::{CategoryFilter, is_audio_mod};
    use crate::complock::{
        estimate_fps_gain, format_signed_pct, fov_degrees, fov_stock_box_ratio, fov_stops,
        fov_zoom_scale, resolve_manifest,
    };
    use crate::theme::palette;
    use crate::thumbs_pool::ThumbPixels;
    use rune::{Env, Runtime};
    use shiv_api::SortKey;

    static I18N_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_i18n() -> std::sync::MutexGuard<'static, ()> {
        I18N_TEST_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn test_runtime() -> Runtime<State> {
        let state = State::new_for_test();
        Runtime::new(
            state,
            view,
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
        assert!(rt.find("source-row").is_some());
        assert!(rt.find("mod-0").is_some());
        assert!(rt.find("mod-39").is_none());
        assert!(rt.find("tracker-deadlocklabs").is_some());
        assert!(rt.find("quick-theme").is_none());
        assert!(rt.find("quick-lang").is_none());

        rt.update(|s, _| {
            s.browse.search.text = "bebop".into();
            s.browse.apply_filter();
        });
        rt.frame(0.1);
        assert_eq!(rt.state.browse.filtered.len(), 1);
        assert!(rt.find("mod-1").is_some());
        assert!(rt.find("mod-0").is_none());

        rt.update(|s, _| {
            s.browse.clear_filters();
            s.browse.set_category(CategoryFilter::Sounds);
        });
        rt.frame(0.2);
        assert!(!rt.state.browse.filtered.is_empty());
        assert!(
            rt.state
                .browse
                .filtered
                .iter()
                .all(|&idx| is_audio_mod(&rt.state.browse.bundle.mods[idx]))
        );

        let (mx, my) = rt.find("cat-Model Replacement").expect("models quick pill");
        rt.pointer_down(mx, my);
        rt.pointer_up(mx, my);
        rt.frame(0.22);
        assert_eq!(
            rt.state.browse.category,
            CategoryFilter::Category("Model Replacement".into())
        );
        assert!(!rt.state.browse.filtered.is_empty());
        assert!(
            rt.state
                .browse
                .filtered
                .iter()
                .all(|&idx| rt.state.browse.bundle.mods[idx].category.as_deref()
                    == Some("Model Replacement"))
        );

        let (mobx, moby) = rt.find("cat-more-btn").expect("more categories button");
        rt.pointer_down(mobx, moby);
        rt.pointer_up(mobx, moby);
        rt.frame(0.24);
        assert!(rt.state.browse.category_menu_open);
        assert!(rt.find("cat-opt-VOs").is_some());

        rt.update(|s, _| {
            s.browse.category_menu_open = false;
            s.browse.set_category(CategoryFilter::All);
            s.browse.set_sort(SortKey::Name);
        });
        rt.frame(0.3);
        assert_eq!(rt.state.browse.filtered.len(), 43);
        let first_idx = rt.state.browse.filtered[0];
        assert_eq!(
            rt.state.browse.bundle.mods[first_idx].name,
            "Bebop Brass Overhaul"
        );

        let (cx, cy) = rt
            .find("src-2-community-pack")
            .expect("community source pill");
        rt.pointer_down(cx, cy);
        rt.pointer_up(cx, cy);
        rt.frame(0.35);
        assert_eq!(rt.state.browse.filtered.len(), 3);

        let (ax, ay) = rt.find("src-all").expect("all sources pill");
        rt.pointer_down(ax, ay);
        rt.pointer_up(ax, ay);
        rt.frame(0.38);
        assert_eq!(rt.state.browse.filtered.len(), 43);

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

        rt.update(|s, _| s.open_registries_in_browse());
        rt.frame(0.6);
        assert_eq!(rt.state.screen, Screen::Browse);
        assert!(rt.state.browse.registries_modal_open);
        assert!(rt.find("settings-gb-switch").is_some());
        assert!(rt.find("src-card-community-pack").is_some());
        assert!(rt.find("settings-add-source-btn").is_some());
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
            view,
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
        let om = showcase_omarchy().expect("sample omarchy theme");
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
            view,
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
            view,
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
            view,
            (1320.0, 900.0),
            Env {
                system_dark: true,
                scale: 1.0,
            },
        );
        rt.frame(0.0);
        let (_, y_before) = rt
            .find("inst-row-complock-hud")
            .expect("first installed row");
        rt.update(|_, tx| tx.scroll_to_y("installed-scroll", 500.0));
        rt.frame(0.1);
        let (_, y_after) = rt
            .find("inst-row-complock-hud")
            .expect("scrolled row position");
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
}
