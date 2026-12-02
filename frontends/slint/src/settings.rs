//! Settings screen controller: startup screen, sidebar visibility, Steam
//! account discovery, and external tracker profile links.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use shiv_core::game::{self, GameError, GamePaths};
use shiv_core::settings::{self, AppSettings, NavLayout, StartupScreen};
use shiv_core::steam_user::{self, SteamAccount, TrackerSite};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::{App, Screen, SettingsState};

pub(crate) type DiscoverAccounts = Arc<dyn Fn() -> Vec<SteamAccount> + Send + Sync>;
pub(crate) type DetectGame = Arc<dyn Fn() -> Result<GamePaths, GameError> + Send + Sync>;
pub(crate) type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Deps {
    pub settings_path: Option<PathBuf>,
    pub discover_accounts: DiscoverAccounts,
    pub detect_game: DetectGame,
    pub opener: Opener,
}

impl Deps {
    fn system() -> Self {
        Self {
            settings_path: settings::default_path(),
            discover_accounts: Arc::new(steam_user::discover_accounts),
            detect_game: Arc::new(game::locate),
            opener: Arc::new(crate::open_system_link),
        }
    }
}

thread_local! {
    static SETTINGS: RefCell<Option<Rc<Settings>>> = const { RefCell::new(None) };
}

fn with_settings(f: impl FnOnce(&Rc<Settings>)) {
    if let Some(ctrl) = SETTINGS.with(|c| c.borrow().clone()) {
        f(&ctrl);
    }
}

struct Settings {
    weak: Weak<App>,
    deps: Deps,
    state: RefCell<AppSettings>,
    detected: RefCell<Vec<SteamAccount>>,
    discovering: Cell<bool>,
    attempted_discovery: Cell<bool>,
    detected_game_path: RefCell<Option<PathBuf>>,
    detecting_game: Cell<bool>,
    attempted_game_detect: Cell<bool>,
    picking_game_path: Cell<bool>,
    startup_options: Rc<VecModel<SharedString>>,
    detected_accounts: Rc<VecModel<SharedString>>,
    writer: crate::SerialWriter,
}

/// Attach the Settings controller to `app` using pre-loaded `initial` settings.
pub(crate) fn attach(app: &App, initial: AppSettings) {
    attach_with(app, initial, Deps::system());
}

pub(crate) fn attach_with(app: &App, initial: AppSettings, deps: Deps) {
    let startup_options = Rc::new(VecModel::default());
    let detected_accounts = Rc::new(VecModel::default());
    let ctrl = Rc::new(Settings {
        weak: app.as_weak(),
        deps,
        state: RefCell::new(initial),
        detected: RefCell::new(Vec::new()),
        discovering: Cell::new(false),
        attempted_discovery: Cell::new(false),
        detected_game_path: RefCell::new(None),
        detecting_game: Cell::new(false),
        attempted_game_detect: Cell::new(false),
        picking_game_path: Cell::new(false),
        startup_options: startup_options.clone(),
        detected_accounts: detected_accounts.clone(),
        writer: crate::SerialWriter::new(),
    });
    SETTINGS.with(|c| *c.borrow_mut() = Some(ctrl.clone()));
    let ui = app.global::<SettingsState>();
    ui.set_startup_options(ModelRc::from(startup_options));
    ui.set_detected_accounts(ModelRc::from(detected_accounts));
    ctrl.sync_ui();
    if let Some(override_id) = ctrl
        .state
        .borrow()
        .tracker
        .player_id_override
        .as_deref()
        .and_then(steam_user::parse_account_id)
    {
        app.global::<SettingsState>()
            .set_player_id_input(override_id.to_string().into());
    }
    if let Some(game_path) = ctrl.state.borrow().game_path_override.as_deref() {
        app.global::<SettingsState>()
            .set_game_path_input(game_path.into());
    }

    let ui = app.global::<SettingsState>();
    ui.on_shown(|| with_settings(|s| s.shown()));
    ui.on_select_startup(|idx| with_settings(|s| s.select_startup(idx)));
    ui.on_select_nav_layout(|idx| with_settings(|s| s.select_nav_layout(idx)));
    ui.on_toggle_auto_check_updates(|enabled| {
        with_settings(|s| s.toggle_auto_check_updates(enabled));
    });
    ui.on_toggle_section(|name, visible| {
        with_settings(|s| s.toggle_section(name.as_str(), visible));
    });
    ui.on_toggle_nsfw_default(|show| with_settings(|s| s.toggle_nsfw_default(show)));
    ui.on_save_game_path(|raw| with_settings(|s| s.save_game_path(raw.as_str())));
    ui.on_clear_game_path(|| with_settings(|s| s.clear_game_path()));
    ui.on_pick_game_path(|| with_settings(|s| s.pick_game_path()));
    ui.on_select_detected_account(|idx| with_settings(|s| s.select_detected_account(idx)));
    ui.on_refresh_accounts(|| with_settings(|s| s.refresh_accounts()));
    ui.on_save_player_id(|raw| with_settings(|s| s.save_player_id(raw.as_str())));
    ui.on_clear_player_id(|| with_settings(|s| s.clear_player_id()));
    ui.on_player_id_edited(|| {
        with_settings(|s| s.with_ui(|ui| ui.set_player_id_error("".into())));
    });
    ui.on_toggle_tracker(|site, visible| {
        with_settings(|s| s.toggle_tracker(site.as_str(), visible));
    });
    ui.on_open_tracker(|site| with_settings(|s| s.open_tracker(site.as_str())));
    ui.on_dismiss_banner(|| {
        with_settings(|s| {
            s.with_ui(|ui| ui.set_banner_text("".into()));
        });
    });

    let eager_accounts = {
        let st = ctrl.state.borrow();
        !st.hidden.tracker_links && st.tracker.player_id_override.is_none()
    };
    if eager_accounts {
        ctrl.refresh_accounts();
    }
}

/// Map a `StartupScreen` enum variant to its Slint [`Screen`].
#[must_use]
pub(crate) const fn screen_for(screen: StartupScreen) -> Screen {
    match screen {
        StartupScreen::Browse => Screen::Browse,
        StartupScreen::Installed => Screen::Installed,
        StartupScreen::Crosshair => Screen::Crosshair,
        StartupScreen::Complock => Screen::Complock,
        StartupScreen::Performance => Screen::Performance,
        StartupScreen::Repair => Screen::Repair,
        StartupScreen::Profiles => Screen::Profiles,
        StartupScreen::Activity => Screen::Activity,
    }
}

impl Settings {
    fn with_ui(&self, f: impl FnOnce(&SettingsState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<SettingsState>());
        }
    }

    fn shown(&self) {
        if !self.attempted_discovery.get() && self.detected.borrow().is_empty() {
            self.refresh_accounts();
        }
        if !self.attempted_game_detect.get() && self.detected_game_path.borrow().is_none() {
            self.detect_game_path();
        }
        self.sync_ui();
    }

    fn detect_game_path(&self) {
        if self.detecting_game.replace(true) {
            return;
        }
        let detect = self.deps.detect_game.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-detect-game",
            move || detect().ok().map(|p| p.root),
            move |result| {
                let path = result.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| s.game_path_detected(path));
                });
            },
        );
        if !started {
            self.detecting_game.set(false);
        }
    }

    fn game_path_detected(&self, path: Option<PathBuf>) {
        self.detecting_game.set(false);
        self.attempted_game_detect.set(true);
        *self.detected_game_path.borrow_mut() = path;
        self.sync_ui();
    }

    fn refresh_accounts(&self) {
        if self.discovering.replace(true) {
            return;
        }
        let discover = self.deps.discover_accounts.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-steam-accounts",
            move || discover(),
            move |result| {
                let accounts = result.unwrap_or_default();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| s.accounts_loaded(accounts));
                });
            },
        );
        if !started {
            self.discovering.set(false);
        }
    }

    fn accounts_loaded(&self, accounts: Vec<SteamAccount>) {
        self.discovering.set(false);
        self.attempted_discovery.set(true);
        *self.detected.borrow_mut() = accounts;
        self.sync_ui();
    }

    fn persist(&self, snapshot: AppSettings) {
        let Some(path) = self.deps.settings_path.clone() else {
            return;
        };
        let weak = self.weak.clone();
        let started = self.writer.spawn_save(
            "shiv-save-settings",
            move || settings::save_to(&path, &snapshot).map_err(|e| e.to_string()),
            move |text| {
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| {
                        s.with_ui(|ui| {
                            ui.set_banner_text(format!("Could not save settings: {text}").into());
                        });
                    });
                });
            },
        );
        if !started {
            self.with_ui(|ui| {
                ui.set_banner_text("Could not start a background thread to save settings.".into());
            });
        }
    }

    fn select_startup(&self, index: i32) {
        let Ok(idx) = usize::try_from(index) else {
            return;
        };
        let snapshot = {
            let mut st = self.state.borrow_mut();
            let options = st.visible_startup_screens();
            let Some(&chosen) = options.get(idx) else {
                return;
            };
            if st.startup_screen == chosen {
                return;
            }
            st.startup_screen = chosen;
            st.clone()
        };
        self.sync_ui();
        self.persist(snapshot);
    }

    fn select_nav_layout(&self, index: i32) {
        let Ok(idx) = usize::try_from(index) else {
            return;
        };
        let Some(&chosen) = NavLayout::ALL.get(idx) else {
            return;
        };
        let snapshot = {
            let mut st = self.state.borrow_mut();
            if st.nav_layout == chosen {
                return;
            }
            st.nav_layout = chosen;
            st.clone()
        };
        self.sync_ui();
        self.persist(snapshot);
    }

    fn toggle_nsfw_default(&self, show: bool) {
        let snapshot = {
            let mut st = self.state.borrow_mut();
            if st.show_nsfw_by_default == show {
                return;
            }
            st.show_nsfw_by_default = show;
            st.clone()
        };
        crate::browse::set_show_nsfw(show);
        self.sync_ui();
        self.persist(snapshot);
    }

    fn toggle_auto_check_updates(&self, enabled: bool) {
        let snapshot = {
            let mut st = self.state.borrow_mut();
            if st.auto_check_updates == enabled {
                return;
            }
            st.auto_check_updates = enabled;
            st.clone()
        };
        self.sync_ui();
        self.persist(snapshot);
    }

    fn pick_game_path(&self) {
        if self.picking_game_path.replace(true) {
            return;
        }
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-pick-game",
            || {
                rfd::FileDialog::new()
                    .set_title("Select your Deadlock install folder")
                    .pick_folder()
            },
            move |result| {
                let folder = result.ok().flatten();
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| {
                        s.picking_game_path.set(false);
                        if let Some(folder) = folder {
                            s.save_game_path(&folder.to_string_lossy());
                        }
                    });
                });
            },
        );
        if !started {
            self.picking_game_path.set(false);
        }
    }

    fn save_game_path(&self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.clear_game_path();
            return;
        }
        let candidate = trimmed.to_owned();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-validate-game",
            move || game::validate_root(Path::new(&candidate)).map(|p| p.root),
            move |result| {
                let outcome = match result {
                    Ok(res) => res,
                    Err(e) => Err(e),
                };
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| s.finish_save_game_path(outcome));
                });
            },
        );
        if !started {
            self.with_ui(|ui| {
                ui.set_game_path_error("Could not start a background thread.".into());
            });
        }
    }

    fn finish_save_game_path(&self, outcome: Result<PathBuf, String>) {
        match outcome {
            Ok(root) => {
                let normalized = root.to_string_lossy().into_owned();
                let snapshot = {
                    let mut st = self.state.borrow_mut();
                    st.game_path_override = Some(normalized.clone());
                    st.clone()
                };
                crate::set_game_root_override(Some(root));
                crate::launch::refresh();
                crate::installed::reload();
                crate::repair::reload();
                crate::crosshair::reload();
                crate::profiles::reload();
                self.with_ui(|ui| {
                    ui.set_game_path_error("".into());
                    ui.set_game_path_input(normalized.into());
                });
                self.sync_ui();
                self.persist(snapshot);
            }
            Err(err) => {
                self.with_ui(|ui| ui.set_game_path_error(err.into()));
            }
        }
    }

    fn clear_game_path(&self) {
        let snapshot = {
            let mut st = self.state.borrow_mut();
            st.game_path_override = None;
            st.clone()
        };
        crate::set_game_root_override(None);
        crate::launch::refresh();
        crate::installed::reload();
        crate::repair::reload();
        crate::crosshair::reload();
        crate::profiles::reload();
        self.with_ui(|ui| {
            ui.set_game_path_error("".into());
            ui.set_game_path_input("".into());
        });
        self.sync_ui();
        self.persist(snapshot);
    }

    fn toggle_section(&self, section: &str, visible: bool) {
        let hidden_flag = !visible;
        let snapshot = {
            let mut st = self.state.borrow_mut();
            match section {
                "crosshair" => st.hidden.crosshair = hidden_flag,
                "complock" => st.hidden.complock = hidden_flag,
                "performance" => st.hidden.performance = hidden_flag,
                "repair" => st.hidden.repair = hidden_flag,
                "profiles" => st.hidden.profiles = hidden_flag,
                "activity" => st.hidden.activity = hidden_flag,
                "tracker_links" => st.hidden.tracker_links = hidden_flag,
                _ => return,
            }
            if !st.is_screen_visible(st.startup_screen) {
                st.startup_screen = StartupScreen::Browse;
            }
            st.clone()
        };
        self.sync_ui();
        self.persist(snapshot);
    }

    fn select_detected_account(&self, index: i32) {
        let Ok(idx) = usize::try_from(index) else {
            return;
        };
        let selected_override = {
            let detected = self.detected.borrow();
            if idx == 0 {
                None
            } else {
                let Some(acc) = detected.get(idx - 1) else {
                    return;
                };
                Some(acc.account_id.to_string())
            }
        };
        let snapshot = {
            let mut st = self.state.borrow_mut();
            st.tracker.player_id_override.clone_from(&selected_override);
            st.clone()
        };
        self.with_ui(|ui| {
            ui.set_player_id_error("".into());
            ui.set_player_id_input(selected_override.as_deref().unwrap_or("").into());
        });
        self.sync_ui();
        self.persist(snapshot);
        crate::crosshair::reload();
    }

    fn save_player_id(&self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            self.clear_player_id();
            return;
        }
        let Some(account_id) = steam_user::parse_account_id(trimmed) else {
            self.with_ui(|ui| {
                ui.set_player_id_error(
                    "Enter a Steam Account ID (e.g. 64826869), SteamID64, or SteamID3.".into(),
                );
            });
            return;
        };
        let normalized = account_id.to_string();
        let snapshot = {
            let mut st = self.state.borrow_mut();
            st.tracker.player_id_override = Some(normalized.clone());
            st.clone()
        };
        self.with_ui(|ui| {
            ui.set_player_id_error("".into());
            ui.set_player_id_input(normalized.into());
        });
        self.sync_ui();
        self.persist(snapshot);
        crate::crosshair::reload();
    }

    fn clear_player_id(&self) {
        let snapshot = {
            let mut st = self.state.borrow_mut();
            st.tracker.player_id_override = None;
            st.clone()
        };
        self.with_ui(|ui| {
            ui.set_player_id_error("".into());
            ui.set_player_id_input("".into());
        });
        self.sync_ui();
        self.persist(snapshot);
        crate::crosshair::reload();
    }

    fn toggle_tracker(&self, site_id: &str, visible: bool) {
        let Some(site) = TrackerSite::from_id(site_id) else {
            return;
        };
        let snapshot = {
            let mut st = self.state.borrow_mut();
            st.tracker.set_site_visible(site, visible);
            st.clone()
        };
        self.sync_ui();
        self.persist(snapshot);
    }

    fn open_tracker(&self, site_id: &str) {
        let Some(site) = TrackerSite::from_id(site_id) else {
            return;
        };
        let detected_id = self.detected.borrow().first().map(|a| a.account_id);
        let Some(account_id) = self.state.borrow().resolved_account_id(detected_id) else {
            return;
        };
        let Some(url) = site.profile_url(account_id) else {
            return;
        };
        let weak = self.weak.clone();
        let started = crate::spawn_open_link(
            "shiv-tracker-link",
            url,
            self.deps.opener.clone(),
            move |text| {
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_settings(|s| {
                        s.with_ui(|ui| {
                            ui.set_banner_text(
                                format!("Could not open tracker link: {text}").into(),
                            );
                        });
                    });
                });
            },
        );
        if !started {
            self.with_ui(|ui| {
                ui.set_banner_text("Could not start a background thread.".into());
            });
        }
    }

    fn sync_ui(&self) {
        let st = self.state.borrow().clone();
        let detected = self.detected.borrow().clone();

        let visible_screens = st.visible_startup_screens();
        let startup_labels: Vec<SharedString> = visible_screens
            .iter()
            .map(|s| SharedString::from(s.label()))
            .collect();
        let effective = st.effective_startup_screen();
        let startup_index = visible_screens
            .iter()
            .position(|&s| s == effective)
            .and_then(|pos| i32::try_from(pos).ok())
            .unwrap_or(0);

        let detected_first = detected.first();
        let detected_id = detected_first.map(|a| a.account_id);
        let override_id = st
            .tracker
            .player_id_override
            .as_deref()
            .and_then(steam_user::parse_account_id);
        let resolved_id = st.resolved_account_id(detected_id);
        let tracker_ready =
            !st.hidden.tracker_links && resolved_id.is_some() && !st.visible_trackers().is_empty();

        let summary = tracker_summary(self.discovering.get(), override_id, &detected);
        let (account_options, account_index) = detected_account_options(&detected, override_id);

        let detected_game_path = self
            .detected_game_path
            .borrow()
            .as_ref()
            .map_or_else(String::new, |p| p.to_string_lossy().into_owned());
        let has_game_path_override = st
            .game_path_override
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());

        self.startup_options.set_vec(startup_labels);
        self.detected_accounts.set_vec(account_options);
        self.with_ui(|ui| {
            let nav_layout_index = NavLayout::ALL
                .iter()
                .position(|&l| l == st.nav_layout)
                .and_then(|pos| i32::try_from(pos).ok())
                .unwrap_or(0);
            ui.set_startup_index(startup_index);
            ui.set_top_bar_layout(st.nav_layout == NavLayout::TopBar);
            ui.set_nav_layout_index(nav_layout_index);
            ui.set_auto_check_updates(st.auto_check_updates);
            ui.set_show_crosshair(!st.hidden.crosshair);
            ui.set_show_complock(!st.hidden.complock);
            ui.set_show_performance(!st.hidden.performance);
            ui.set_show_repair(!st.hidden.repair);
            ui.set_profiles_available(shiv_core::profiles::supported());
            ui.set_show_profiles(st.is_screen_visible(StartupScreen::Profiles));
            ui.set_show_activity(!st.hidden.activity);
            ui.set_show_tracker_links(!st.hidden.tracker_links);
            ui.set_show_nsfw_by_default(st.show_nsfw_by_default);
            ui.set_detected_game_path(detected_game_path.into());
            ui.set_has_game_path_override(has_game_path_override);

            ui.set_tracker_ready(tracker_ready);
            ui.set_tracker_account_summary(summary.into());
            ui.set_detected_account_index(account_index);
            ui.set_has_detected_accounts(!detected.is_empty());
            ui.set_has_player_id_override(override_id.is_some());
            ui.set_active_account_id(
                resolved_id
                    .map_or_else(String::new, |id| id.to_string())
                    .into(),
            );

            ui.set_show_deadlocklabs(st.tracker.is_site_visible(TrackerSite::DeadlockLabs));
            ui.set_show_deadchaps(st.tracker.is_site_visible(TrackerSite::Deadchaps));
            ui.set_show_statlocker(st.tracker.is_site_visible(TrackerSite::Statlocker));
            ui.set_show_deadlock_api(st.tracker.is_site_visible(TrackerSite::DeadlockApi));
        });
    }
}

fn tracker_summary(
    discovering: bool,
    override_id: Option<u32>,
    detected: &[SteamAccount],
) -> String {
    if discovering && detected.is_empty() && override_id.is_none() {
        return "Detecting Steam accounts\u{2026}".to_owned();
    }
    match (override_id, detected.first()) {
        (Some(id), Some(first)) => {
            if let Some(acc) = detected.iter().find(|a| a.account_id == id) {
                format!("Using detected Steam account: {}", acc.display_label())
            } else {
                format!(
                    "Overriding detected Steam account ({}) with custom ID {id}",
                    first.display_label()
                )
            }
        }
        (Some(id), None) => format!("Using custom Steam ID: {id} (no Steam account detected)"),
        (None, Some(first)) => format!("Using detected Steam account: {}", first.display_label()),
        (None, None) => {
            "No Steam account detected. Enter a custom Steam ID below to enable tracker links."
                .to_owned()
        }
    }
}

fn detected_account_options(
    detected: &[SteamAccount],
    override_id: Option<u32>,
) -> (Vec<SharedString>, i32) {
    let mut account_options = Vec::<SharedString>::new();
    let mut account_index = 0i32;
    if detected.len() <= 1 {
        return (account_options, account_index);
    }
    if let Some(first) = detected.first() {
        account_options.push(format!("Auto-detect ({})", first.display_label()).into());
    }
    let mut matched = false;
    for (i, acc) in detected.iter().enumerate() {
        account_options.push(acc.display_label().into());
        if override_id == Some(acc.account_id) {
            account_index = i32::try_from(i + 1).unwrap_or(0);
            matched = true;
        }
    }
    if let Some(id) = override_id
        && !matched
    {
        account_index = i32::try_from(account_options.len()).unwrap_or(0);
        account_options.push(format!("Custom override ({id})").into());
    }
    (account_options, account_index)
}
