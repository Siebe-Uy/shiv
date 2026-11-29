//! Settings screen controller: startup screen, sidebar visibility, Steam
//! account discovery, and external tracker profile links.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use shiv_core::settings::{self, AppSettings, StartupScreen};
use shiv_core::steam_user::{self, SteamAccount, TrackerSite};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

use crate::{App, Screen, SettingsState};

pub(crate) type DiscoverAccounts = Arc<dyn Fn() -> Vec<SteamAccount> + Send + Sync>;
pub(crate) type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct Deps {
    pub settings_path: Option<PathBuf>,
    pub discover_accounts: DiscoverAccounts,
    pub opener: Opener,
}

impl Deps {
    fn system() -> Self {
        Self {
            settings_path: settings::default_path(),
            discover_accounts: Arc::new(steam_user::discover_accounts),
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

    let ui = app.global::<SettingsState>();
    ui.on_shown(|| with_settings(|s| s.shown()));
    ui.on_select_startup(|idx| with_settings(|s| s.select_startup(idx)));
    ui.on_toggle_section(|name, visible| {
        with_settings(|s| s.toggle_section(name.as_str(), visible));
    });
    ui.on_select_detected_account(|idx| with_settings(|s| s.select_detected_account(idx)));
    ui.on_save_player_id(|raw| with_settings(|s| s.save_player_id(raw.as_str())));
    ui.on_clear_player_id(|| with_settings(|s| s.clear_player_id()));
    ui.on_toggle_tracker(|site, visible| {
        with_settings(|s| s.toggle_tracker(site.as_str(), visible));
    });
    ui.on_open_tracker(|site| with_settings(|s| s.open_tracker(site.as_str())));
    ui.on_dismiss_banner(|| {
        with_settings(|s| {
            s.with_ui(|ui| ui.set_banner_text("".into()));
        });
    });

    ctrl.refresh_accounts();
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
                    "Enter a Steam Account ID (e.g. 64826869) or SteamID64.".into(),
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

        let summary = match (override_id, detected_first) {
            (Some(id), Some(first)) => {
                format!("Using ID {id} (Steam detected: {})", first.display_label())
            }
            (Some(id), None) => format!("Using manual ID: {id}"),
            (None, Some(first)) => format!("Detected from Steam: {}", first.display_label()),
            (None, None) => {
                "No Steam account detected. Enter your Steam Account ID or SteamID64 below."
                    .to_owned()
            }
        };

        let mut account_options = Vec::<SharedString>::new();
        let mut account_index = 0i32;
        if detected.len() > 1 {
            if let Some(first) = detected.first() {
                account_options.push(format!("Auto-detect ({})", first.display_label()).into());
            }
            for (i, acc) in detected.iter().enumerate() {
                account_options.push(acc.display_label().into());
                if override_id == Some(acc.account_id) {
                    account_index = i32::try_from(i + 1).unwrap_or(0);
                }
            }
        }

        self.startup_options.set_vec(startup_labels);
        self.detected_accounts.set_vec(account_options);
        self.with_ui(|ui| {
            ui.set_startup_index(startup_index);
            ui.set_show_crosshair(!st.hidden.crosshair);
            ui.set_show_complock(!st.hidden.complock);
            ui.set_show_performance(!st.hidden.performance);
            ui.set_show_repair(!st.hidden.repair);
            ui.set_show_profiles(!st.hidden.profiles);
            ui.set_show_activity(!st.hidden.activity);
            ui.set_show_tracker_links(!st.hidden.tracker_links);

            ui.set_tracker_ready(tracker_ready);
            ui.set_tracker_account_summary(summary.into());
            ui.set_detected_account_index(account_index);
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
