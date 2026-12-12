//! Shiv desktop client (Rune) powered by `rune-kit` and `rune-i18n`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, unused_imports, clippy::pedantic)
)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

#[cfg(all(feature = "perf-diag", not(target_arch = "wasm32")))]
#[global_allocator]
static ALLOC: procwatch::alloc::Counting = procwatch::alloc::Counting::system();

mod activity;
#[cfg(not(target_arch = "wasm32"))]
mod boot;
mod browse;
#[cfg(not(target_arch = "wasm32"))]
mod cli_runner;
mod clipboard;
mod complock;
mod config;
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
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rune::{App, AppHandle, AppSpec, GpuMemoryPolicy, Tx, Waker, WindowHandle};
use shiv_app::builder_bridge::{BuilderBridge, BuilderKind, PendingBuilderUpload};
use shiv_app::ipc::InstanceServer;
use shiv_app::pack_store::PackStore;
use shiv_app::rpc::RpcController;
use shiv_app::runtime::{SerialWriter, tune_allocator};
use shiv_core::settings::{AppSettings, StartupScreen};

use crate::activity::{ActivityState, RetryTarget};
use crate::browse::{BrowseState, LoadStatus};
use crate::clipboard::{ClipboardState, ResolvedClipboard};
use crate::complock::CompLockState;
use crate::config::{ConfigState, ConfigTab};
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
    activity_hooks, browse_hooks, complock_hooks, config_hooks, conflict_hooks, crosshair_hooks,
    installed_hooks, launch_hooks, perf_hooks, profiles_hooks, repair_hooks,
};
use crate::state_hooks::{on_key_capture_event, on_window_focus};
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
    pub(crate) config: ConfigState,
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
    pub(crate) window_visible: bool,
    pub(crate) window_focused: bool,
    pub(crate) boot: BootPhase,
    pub(crate) builder_bridge: Arc<Mutex<Option<Arc<BuilderBridge>>>>,
    pub(crate) pending_builder_upload: Option<PendingBuilderModal>,
    pub(crate) handle: Option<AppHandle<State>>,
    pub(crate) window_handle: Option<WindowHandle>,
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
            config: ConfigState::new(),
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
            window_visible: true,
            window_focused: true,
            boot: BootPhase::Minimal,
            builder_bridge: Arc::new(Mutex::new(None)),
            pending_builder_upload: None,
            handle: None,
            window_handle: None,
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
            || self.launch.is_dialog_open()
            || self.config.has_modal()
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
        if !self.boot.is_sample() && self.screen == Screen::Crosshair {
            self.crosshair.drop_backdrop_cache();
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
            Screen::CompLock => {
                self.refresh_complock_pack(false);
                performance::refresh_disk_state(self, false, perf_hooks());
            }
            Screen::Performance => match self.config.tab {
                ConfigTab::Gameinfo => {
                    self.refresh_complock_pack(false);
                    performance::refresh_disk_state(self, true, perf_hooks());
                }
                ConfigTab::Autoexec => config::reload_autoexec(self, false, config_hooks()),
                ConfigTab::LaunchOptions => {
                    config::reload_launch_options(self, false, config_hooks());
                }
            },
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
    changed |= s.crosshair.poll_flash(rune::time::Instant::now(), tx);
    changed |= s.config.poll_flash(rune::time::Instant::now(), tx);
    if s.boot.is_live() && matches!(s.probe, ActiveProbe::None) {
        let now = rune::time::Instant::now();
        changed |= if s.window_visible && s.window_focused {
            s.launch.poll_blink(now, tx)
        } else {
            s.launch.pause_blink(now)
        };
    }
    if s.settings_ui.theme_picker.has_pending_timer() {
        changed |= s.dispatch_theme_picker(
            ThemePickerEvent::Tick {
                now: rune::time::Instant::now(),
            },
            tx,
        );
    }
    if !s.boot.is_sample()
        && s.boot.is_live()
        && s.app_settings.auto_check_updates
        && !s.launch.is_running()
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

fn shrink_index_scratch(buf: &mut Vec<usize>) {
    let floor = buf.len().max(256);
    if buf.capacity() > floor.saturating_mul(2) {
        buf.shrink_to(floor);
    }
}

fn on_app_rest(s: &mut State, _tx: &mut Tx) -> bool {
    if s.browse.selected_id.is_none() {
        s.browse.gallery_pixels.clear_and_trim();
    }
    if s.screen != Screen::CompLock {
        s.complock.preview_pixels.clear_and_trim();
    }
    if s.screen != Screen::Performance {
        s.perf.drop_heavy_caches();
    }
    if s.screen != Screen::Crosshair {
        s.crosshair.drop_backdrop_cache();
    }
    s.theme_cache.borrow_mut().take();
    shrink_index_scratch(&mut s.browse.filtered);
    shrink_index_scratch(&mut s.installed.filtered);
    false
}

#[cfg(target_arch = "wasm32")]
impl State {
    pub(crate) fn open_builder(&mut self, _kind: BuilderKind) {}
    pub(crate) fn confirm_builder_upload(&mut self) {
        self.pending_builder_upload = None;
    }
    pub(crate) fn cancel_builder_upload(&mut self) {
        self.pending_builder_upload = None;
    }
    pub(crate) fn open_builder_restore_modal(&mut self, _mod_id: String, _fallback_name: String) {}
    pub(crate) fn update_installed_mod(&mut self, _id: String) {}
    pub(crate) fn retry_load(_s: &mut Self) {}
    pub(crate) fn on_mods_changed(&mut self) {}
}

#[cfg(target_arch = "wasm32")]
fn seed_web_preview_state(initial_screen: Screen) -> State {
    let mut s = State::minimal(DEFAULT_API_URL.to_owned(), None, ActiveProbe::None);
    scenes::seed_all_showcase_base(
        &mut s,
        UiPrefs {
            theme: crate::theme::ThemeId::BrassNoir,
            mode: crate::theme::ColorMode::Dark,
            font: crate::theme::FontChoice::System,
            lang: crate::i18n::LangPref::Fixed("en"),
            sidebar_collapsed: false,
            browse_list_view: false,
        },
        initial_screen,
    );
    scenes::seed_browse_samples(&mut s.browse);
    s.installed.seed_showcase();
    s.crosshair.seed_showcase();
    s.complock.seed_showcase(
        crate::complock::CompLockSection::All,
        "2.15",
        Some("particles"),
        false,
        0.50,
    );
    s.perf.seed_showcase();
    s.repair.seed_showcase();
    s.profiles.seed_showcase();
    s.activity.seed_showcase();
    s.omarchy_theme = scenes::showcase_omarchy();
    s
}

#[cfg(target_arch = "wasm32")]
fn parse_preview_screen(name: &str) -> Screen {
    match name {
        "installed" => Screen::Installed,
        "crosshair" => Screen::Crosshair,
        "complock" => Screen::CompLock,
        "config" | "performance" | "gameinfo" => Screen::Performance,
        "repair" => Screen::Repair,
        "profiles" => Screen::Profiles,
        "activity" => Screen::Activity,
        "settings" => Screen::Settings,
        _ => Screen::Browse,
    }
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn mount_shiv_preview(canvas_id: &str, screen_name: &str) {
    let initial_screen = parse_preview_screen(screen_name);
    let spec = AppSpec {
        families: (DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY),
        min_size: Some((MIN_WINDOW_W, MIN_WINDOW_H)),
        setup: Some(setup_state),
        poll: Some(poll_state),
        ..AppSpec::new(
            "Shiv Live Preview",
            (1280.0, 800.0),
            || unreachable!(),
            shell::view,
        )
    };
    let app = App::new(spec)
        .canvas_id(canvas_id)
        .on_focus(on_window_focus)
        .on_key_capture(on_key_capture_event)
        .init(move || seed_web_preview_state(initial_screen));
    let _ = app.try_run();
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    tune_allocator();
    #[cfg(target_os = "macos")]
    rune::prewarm_gpu();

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
        .gpu_memory_policy(GpuMemoryPolicy::MemoryUsage)
        .task_pool_keep_threads(0)
        .trim_c_heap_at_rest(true)
        .on_rest(on_app_rest)
        .on_focus(on_window_focus)
        .on_visibility(|st: &mut State, visible, tx| {
            st.window_visible = visible;
            if !st.boot.is_sample() {
                st.complock.set_window_visible(visible);
            }
            if visible {
                tx.request_poll();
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
    #[cfg(not(target_os = "macos"))]
    {
        app = app.frame_latency(1);
    }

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
    app = app.on_ready(move |win| {
        let ready_handle = handle.clone();
        let win_handle = win.clone();
        handle.update(move |s, _| {
            s.window_handle = Some(win_handle);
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
