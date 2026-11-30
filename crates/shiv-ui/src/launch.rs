//! Launch controller: runs the health check on app start and on every Launch
//! click, launches at once when clean, and otherwise shows the findings with
//! Launch anyway / Cancel.
//!
//! Threading matches `installed`: locating the game, the check and the launch
//! run on worker threads that post back with `upgrade_in_event_loop`. A
//! generation counter drops results that a newer request has superseded.
//!
//! After Steam accepts the launch link, a watcher polls for the game process:
//! the status says "Launching" until it appears, then "Running" until it
//! exits, or that the launch could not be confirmed after [`Deps::timeout`].
//! Cancel launch stops waiting and terminates the URI opener if it still
//! runs; Steam owns the game process, so a launch it accepted cannot be
//! taken back, and the status says so.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use shiv_core::game::GamePaths;
use shiv_core::health::{self, Finding, FindingKind};
use shiv_core::launch::{self, LaunchError};
use shiv_repair::OverlayState;
use slint::{ComponentHandle, Model as _, ModelRc, VecModel, Weak};

use crate::browse::game_error_text;
use crate::installed::Locate;
use crate::{App, FindingRow, LaunchState};

pub(crate) type Check = Arc<dyn Fn(&GamePaths) -> Vec<Finding> + Send + Sync>;
/// Opens the launch link; returns early with `Cancelled` once the flag is set.
pub(crate) type Launcher =
    Arc<dyn Fn(&GamePaths, &AtomicBool) -> Result<(), LaunchError> + Send + Sync>;
pub(crate) type Running = Arc<dyn Fn() -> bool + Send + Sync>;
/// Turns the mod mounts off (`true`) or restores them (`false`).
pub(crate) type Vanilla = Arc<dyn Fn(&GamePaths, bool) -> std::io::Result<()> + Send + Sync>;
/// Mounts `citadel/addons` in `gameinfo.gi`; `false` when it already was.
pub(crate) type FixMount = Arc<dyn Fn(&GamePaths) -> std::io::Result<bool> + Send + Sync>;

/// Injectable so tests never touch the real install or start Steam.
#[derive(Clone)]
pub(crate) struct Deps {
    pub locate: Locate,
    pub check: Check,
    pub launch: Launcher,
    /// Whether a Deadlock process exists.
    pub running: Running,
    pub vanilla: Vanilla,
    pub fix_mount: FixMount,
    /// Whether `running` can know (process scanning exists on this
    /// platform). Without it, Launch only sends the request.
    pub can_detect: bool,
    /// How often the watcher looks for the game process.
    pub poll: Duration,
    /// How long after Launch the game process must appear.
    pub timeout: Duration,
}

impl Deps {
    fn system() -> Self {
        Deps {
            locate: Arc::new(crate::locate_game),
            check: Arc::new(health::check),
            launch: Arc::new(launch::launch_cancellable),
            running: Arc::new(crate::game_running_here),
            vanilla: Arc::new(|paths, on| {
                if on {
                    shiv_core::vanilla::enable(paths)
                } else {
                    shiv_core::vanilla::restore(paths)
                }
            }),
            fix_mount: Arc::new(shiv_core::mount::fix_addons_mount),
            can_detect: shiv_core::game::can_detect(),
            poll: Duration::from_secs(1),
            // Steam may update the game or process shaders before it starts.
            timeout: Duration::from_secs(180),
        }
    }
}

pub(crate) const LAUNCHING_TEXT: &str = "Launching Deadlock\u{2026}";
pub(crate) const RUNNING_TEXT: &str = "Deadlock is running.";
pub(crate) const ALREADY_RUNNING_TEXT: &str = "Deadlock is already running.";
pub(crate) const EXITED_TEXT: &str = "Deadlock closed.";
pub(crate) const CANCELLED_TEXT: &str = "Stopped waiting for Deadlock. If Steam already received the launch request it can still start the game; Shiv cannot take that back, so close the game if it opens. If Steam was still starting up, it may need a restart.";
/// Where the game process cannot be detected: the request went to Steam and
/// that is all Shiv can know.
pub(crate) const SENT_TEXT: &str = "Launch request sent to Steam.";
/// How long [`SENT_TEXT`] stays. One dismiss, not a poll.
const SENT_DISMISS_AFTER: Duration = Duration::from_secs(4);

fn timed_out_text(timeout: Duration) -> String {
    let secs = timeout.as_secs();
    let span = if secs >= 120 && secs.is_multiple_of(60) {
        format!("{} minutes", secs / 60)
    } else {
        format!("{secs} seconds")
    };
    format!(
        "Could not confirm that Deadlock started: no game process after {span}. Check Steam for an update or error."
    )
}

/// How a launch watch ended.
enum WatchEnd {
    /// The link was handed over; the process cannot be watched here.
    Sent,
    Failed(String),
    TimedOut,
    Exited,
    Cancelled,
}

/// Worker body: open the link (when `launch` is given), wait up to `timeout`
/// for the game process, report it with `on_running`, then wait for it to exit.
fn watch_game(
    deps: &Deps,
    launch: Option<&GamePaths>,
    cancel: &AtomicBool,
    on_running: impl FnOnce(),
) -> WatchEnd {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if let Some(paths) = launch {
        let start = Instant::now();
        match (deps.launch)(paths, cancel) {
            Err(LaunchError::Cancelled) => return WatchEnd::Cancelled,
            Err(e) => return WatchEnd::Failed(format!("Could not launch Deadlock: {e}.")),
            Ok(()) if !deps.can_detect => return WatchEnd::Sent,
            Ok(()) => {}
        }
        loop {
            if cancelled() {
                return WatchEnd::Cancelled;
            }
            if (deps.running)() {
                break;
            }
            if start.elapsed() >= deps.timeout {
                return WatchEnd::TimedOut;
            }
            std::thread::sleep(deps.poll);
        }
        on_running();
    }
    loop {
        if cancelled() {
            return WatchEnd::Cancelled;
        }
        if !(deps.running)() {
            return WatchEnd::Exited;
        }
        // While the game runs there is no hurry; poll less often.
        std::thread::sleep(deps.poll * 2);
    }
}

const NAV_REFRESH_COOLDOWN: Duration = Duration::from_secs(5);

thread_local! {
    static LAUNCH: RefCell<Option<Rc<Launch>>> = const { RefCell::new(None) };
}

fn with_launch(f: impl FnOnce(&Rc<Launch>)) {
    if let Some(l) = LAUNCH.with(|c| c.borrow().clone()) {
        f(&l);
    }
}

pub(crate) fn title(kind: FindingKind) -> &'static str {
    match kind {
        FindingKind::UnreadableVpk => "Unreadable VPK",
        FindingKind::TruncatedVpk => "Incomplete VPK",
        FindingKind::ZeroByte => "Empty VPK",
        FindingKind::PartialDownload => "Leftover partial download",
        FindingKind::DuplicatePak => "Duplicate pak number",
        FindingKind::MissingSearchPath => "Addons search path missing",
        FindingKind::GameinfoUnwritable => "gameinfo.gi not writable",
        FindingKind::GameinfoOutdated => "gameinfo.gi outdated",
        FindingKind::GameinfoReset => "gameinfo.gi reset",
        FindingKind::GameinfoEdited => "gameinfo.gi edited",
    }
}

/// The file relative to `game/citadel`, where every checked file lives.
/// The file shown relative to the game's root, forward slashes whatever
/// the platform: the game's own config spells its paths that way, and
/// the rows read the same everywhere.
fn display_file(file: Option<&Path>, paths: &GamePaths) -> String {
    let Some(file) = file else {
        return String::new();
    };
    let base = paths.gameinfo.parent().unwrap_or(&paths.root);
    let shown = file.strip_prefix(base).unwrap_or(file).to_string_lossy();
    shown.replace(std::path::MAIN_SEPARATOR, "/")
}

pub(crate) fn rows(findings: &[Finding], paths: &GamePaths) -> Vec<FindingRow> {
    findings
        .iter()
        .map(|f| FindingRow {
            title: title(f.kind).into(),
            file: display_file(f.file.as_deref(), paths).into(),
            detail: f.detail.as_str().into(),
        })
        .collect()
}

pub(crate) fn problems_text(n: usize) -> String {
    match n {
        1 => "1 problem found".into(),
        n => format!("{n} problems found"),
    }
}

pub(crate) fn problems_short(n: usize) -> String {
    match n {
        1 => "1 problem".into(),
        n => format!("{n} problems"),
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Purpose {
    /// App start, screen changes and finished installs: updates the sidebar
    /// quietly (no busy state) and never opens the dialog or launches.
    Background,
    /// Launch click: launch if clean, otherwise show the findings.
    Launch,
    /// Launch without mods: no health check findings apply, the mod mounts
    /// are off for this session.
    Vanilla,
    /// Launch anyway on findings the user saw earlier (via Review): launch
    /// only if the disk still shows exactly those, otherwise show the new ones.
    Confirm(Vec<Finding>, bool),
}

struct Launch {
    weak: Weak<App>,
    deps: Deps,
    rows: Rc<VecModel<FindingRow>>,
    /// Result of the last check: where it ran, what it found, and whether
    /// the repair package is out of date.
    last: RefCell<Option<(GamePaths, Vec<Finding>, bool)>>,
    last_checked: Cell<Option<Instant>>,
    /// The open dialog shows the result of the check that the Launch click
    /// itself ran, so Launch anyway needs no re-check.
    fresh_dialog: Cell<bool>,
    /// The status line holds a check error (cleared by the next good check),
    /// not a launch result.
    status_from_check: Cell<bool>,
    generation: Cell<u64>,
    /// Stop flag of the running launch/game watch, if any.
    watch: RefCell<Option<Arc<AtomicBool>>>,
}

/// Wire Launch to `app` and run the startup check.
pub fn attach(app: &App) {
    attach_with(app, Deps::system());
}

pub(crate) fn attach_with(app: &App, deps: Deps) {
    let can_detect = deps.can_detect;
    let rows = Rc::new(VecModel::default());
    let controller = Rc::new(Launch {
        weak: app.as_weak(),
        deps,
        rows: rows.clone(),
        last: RefCell::new(None),
        last_checked: Cell::new(None),
        fresh_dialog: Cell::new(false),
        status_from_check: Cell::new(false),
        generation: Cell::new(0),
        watch: RefCell::new(None),
    });
    LAUNCH.with(|c| *c.borrow_mut() = Some(controller));
    let state = app.global::<LaunchState>();
    state.set_findings(ModelRc::from(rows));
    state.on_launch(|| with_launch(|l| l.launch_clicked()));
    state.on_launch_vanilla(|| with_launch(|l| l.launch_vanilla_clicked()));
    state.set_can_launch_vanilla(can_detect);
    state.on_launch_anyway(|| with_launch(|l| l.launch_anyway()));
    state.on_fix_mount(|| with_launch(|l| l.fix_mount()));
    state.on_cancel_launch(|| with_launch(|l| l.cancel_launch()));
    state.on_cancel(|| with_launch(|l| l.with_state(|s| s.set_dialog_open(false))));
    state.on_review(|| {
        with_launch(|l| {
            if l.rows.row_count() > 0
                || l.weak
                    .upgrade()
                    .is_some_and(|a| a.global::<LaunchState>().get_repair_stale())
            {
                l.fresh_dialog.set(false);
                l.with_state(|s| s.set_dialog_open(true));
            }
        });
    });
    state.on_refresh(|| with_launch(|l| l.refresh_on_nav()));
    state.on_open_repair(|| {
        with_launch(|l| {
            l.with_state(|s| s.set_dialog_open(false));
            if let Some(app) = l.weak.upgrade() {
                crate::open_repair(&app);
            }
        });
    });
    with_launch(|l| l.check(Purpose::Background));
}

/// Re-check quietly so the sidebar count follows the disk: called on screen
/// changes and when an install, toggle or uninstall finishes. Skipped while a
/// Launch is in progress or the dialog is open (its list stays put).
pub(crate) fn refresh() {
    with_launch(|l| {
        let dialog = l
            .weak
            .upgrade()
            .is_some_and(|a| a.global::<LaunchState>().get_dialog_open());
        if !l.busy() && !dialog {
            l.check(Purpose::Background);
        }
    });
}

impl Launch {
    fn with_state(&self, f: impl FnOnce(&LaunchState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<LaunchState>());
        }
    }

    fn refresh_on_nav(&self) {
        let dialog = self
            .weak
            .upgrade()
            .is_some_and(|a| a.global::<LaunchState>().get_dialog_open());
        if self.busy() || dialog {
            return;
        }
        let clean_and_recent = self
            .last_checked
            .get()
            .is_some_and(|at| at.elapsed() < NAV_REFRESH_COOLDOWN)
            && self
                .last
                .borrow()
                .as_ref()
                .is_some_and(|(_, findings, stale)| findings.is_empty() && !stale);
        if clean_and_recent {
            return;
        }
        self.check(Purpose::Background);
    }

    fn next_generation(&self) -> u64 {
        let g = self.generation.get() + 1;
        self.generation.set(g);
        g
    }

    /// A Launch (check or launch) is in progress, or the game runs.
    fn busy(&self) -> bool {
        self.weak.upgrade().is_none_or(|a| {
            let s = a.global::<LaunchState>();
            s.get_busy() || s.get_running()
        })
    }

    fn launch_vanilla_clicked(&self) {
        if !self.busy() {
            self.check(Purpose::Vanilla);
        }
    }

    fn launch_clicked(&self) {
        if !self.busy() {
            self.check(Purpose::Launch);
        }
    }

    /// Start watching: launch first when `launch` is given, otherwise the game
    /// already runs and only its exit is awaited.
    fn start_watch(&self, launch: Option<GamePaths>, vanilla: bool) {
        self.stop_watch();
        let generation = self.next_generation();
        let cancel = Arc::new(AtomicBool::new(false));
        *self.watch.borrow_mut() = Some(cancel.clone());
        let launching = launch.is_some();
        self.with_state(|s| {
            if launching {
                s.set_busy(true);
                s.set_waiting(true);
                s.set_busy_text(LAUNCHING_TEXT.into());
            } else {
                s.set_busy(false);
                s.set_running(true);
            }
            s.set_status_text("".into());
            s.set_status_error(false);
        });
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let post_running = weak.clone();
        let started = crate::spawn_worker(
            "shiv-launch",
            move || {
                let mods_off = vanilla.then_some(launch.as_ref()).flatten();
                if let Some(paths) = mods_off
                    && let Err(e) = (deps.vanilla)(paths, true)
                {
                    return WatchEnd::Failed(format!("Could not turn mods off: {e}."));
                }
                let end = watch_game(&deps, launch.as_ref(), &cancel, move || {
                    let _ = post_running.upgrade_in_event_loop(move |_| {
                        with_launch(|l| l.game_started(generation));
                    });
                });
                if let Some(paths) = mods_off {
                    let _ = (deps.vanilla)(paths, false);
                }
                end
            },
            move |result| {
                let end = result.unwrap_or_else(WatchEnd::Failed);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_launch(|l| l.watch_ended(generation, end));
                });
            },
        );
        if !started {
            self.watch.borrow_mut().take();
            self.with_state(|s| {
                s.set_waiting(false);
                s.set_running(false);
            });
            self.finish(Err("Could not start a background thread.".into()));
        }
    }

    fn stop_watch(&self) {
        if let Some(cancel) = self.watch.borrow_mut().take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    fn game_started(&self, generation: u64) {
        if generation != self.generation.get() {
            return;
        }
        self.with_state(|s| {
            s.set_busy(false);
            s.set_waiting(false);
            s.set_running(true);
            s.set_status_text(RUNNING_TEXT.into());
            s.set_status_error(false);
        });
        self.refresh_visible_screen();
    }

    fn watch_ended(&self, generation: u64, end: WatchEnd) {
        if generation != self.generation.get() {
            return;
        }
        self.watch.borrow_mut().take();
        let was_running = self
            .weak
            .upgrade()
            .is_some_and(|a| a.global::<LaunchState>().get_running());
        self.with_state(|s| {
            s.set_waiting(false);
            s.set_running(false);
        });
        match end {
            WatchEnd::Sent => self.finish(Ok(SENT_TEXT.into())),
            WatchEnd::Failed(text) => self.finish(Err(text)),
            WatchEnd::TimedOut => self.finish(Err(timed_out_text(self.deps.timeout))),
            WatchEnd::Exited => {
                self.finish(Ok(EXITED_TEXT.into()));
                // Mods may be changed again; the files may have changed too.
                self.check(Purpose::Background);
            }
            // Cancel resets the state itself and supersedes the generation.
            WatchEnd::Cancelled => self.finish(Ok(String::new())),
        }
        if was_running {
            self.refresh_visible_screen();
        }
    }

    /// Stop waiting for the game. The opener is terminated if it still runs;
    /// a launch Steam already accepted goes on, which the status says.
    fn cancel_launch(&self) {
        let waiting = self
            .weak
            .upgrade()
            .is_some_and(|a| a.global::<LaunchState>().get_waiting());
        if !waiting {
            return;
        }
        self.stop_watch();
        self.next_generation();
        self.with_state(|s| s.set_waiting(false));
        self.finish(Ok(CANCELLED_TEXT.into()));
    }

    /// The game started or stopped: let the visible screen re-read whether it
    /// runs, so its controls are enabled or refused to match. (Every action
    /// still re-checks the process itself before touching files.)
    fn refresh_visible_screen(&self) {
        if let Some(app) = self.weak.upgrade() {
            crate::refresh_screen(&app);
        }
    }

    /// Supersedes any check in flight (a Launch click overrides a background check).
    fn check(&self, purpose: Purpose) {
        let generation = self.next_generation();
        if purpose != Purpose::Background {
            self.with_state(|s| {
                s.set_busy(true);
                s.set_busy_text("Checking game files".into());
                s.set_status_text("".into());
                s.set_status_error(false);
            });
        }
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let worker_purpose = purpose.clone();
        let started = crate::spawn_worker(
            "shiv-health",
            move || {
                (deps.locate)()
                    .map(|paths| {
                        let running = deps.can_detect && (deps.running)();
                        // A session that ended without restoring (a crash)
                        // must not leave mods off. Checks never run mid-launch.
                        if !running && worker_purpose == Purpose::Background {
                            let _ = (deps.vanilla)(&paths, false);
                        }
                        // A repair package built for other mods or another
                        // game build keeps loading until it is rebuilt or removed.
                        let stale = shiv_repair::overlay_state(&paths) == OverlayState::Stale;
                        ((deps.check)(&paths), stale, paths, running)
                    })
                    .map_err(|e| game_error_text(&e))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_launch(|l| l.checked(generation, &purpose, result));
                });
            },
        );
        if !started {
            self.status_from_check.set(true);
            self.finish(Err("Could not start a background thread.".into()));
        }
    }

    fn checked(
        &self,
        generation: u64,
        purpose: &Purpose,
        result: Result<(Vec<Finding>, bool, GamePaths, bool), String>,
    ) {
        if generation != self.generation.get() {
            return;
        }
        let (findings, stale, paths, running) = match result {
            Ok(r) => r,
            Err(text) => {
                self.rows.set_vec(Vec::new());
                *self.last.borrow_mut() = None;
                self.last_checked.set(None);
                self.fresh_dialog.set(false);
                // An empty findings list is the "Ready to launch" copy. A
                // failed check is not that, so the dialog must not stay up.
                self.with_state(|s| {
                    s.set_dialog_open(false);
                    s.set_repair_stale(false);
                    s.set_can_fix_mount(false);
                    s.set_problems_text("".into());
                    s.set_problems_short("".into());
                });
                self.status_from_check.set(true);
                return self.finish(Err(text));
            }
        };
        self.rows.set_vec(rows(&findings, &paths));
        let problems = findings.len() + usize::from(stale);
        self.with_state(|s| {
            s.set_busy(false);
            s.set_repair_stale(stale);
            s.set_can_fix_mount(
                findings
                    .iter()
                    .any(|f| f.kind == FindingKind::MissingSearchPath),
            );
            s.set_problems_text(problems_text(problems).into());
            s.set_problems_short(problems_short(problems).into());
            if self.status_from_check.replace(false) {
                s.set_status_text("".into());
                s.set_status_error(false);
            }
        });
        *self.last.borrow_mut() = Some((paths.clone(), findings.clone(), stale));
        self.last_checked.set(Some(Instant::now()));
        if problems == 0 {
            // A fix that cleared the list used to leave the dialog on
            // "these can stop mods" and Launch anyway.
            self.fresh_dialog.set(false);
            self.with_state(|s| s.set_dialog_open(false));
        }
        if running {
            // Started outside Shiv (or before it): follow it until it exits
            // instead of launching a second time.
            if self.watch.borrow().is_none() {
                self.start_watch(None, false);
            }
            if *purpose == Purpose::Background {
                self.with_state(|s| s.set_status_text(RUNNING_TEXT.into()));
            } else {
                self.with_state(|s| s.set_status_text(ALREADY_RUNNING_TEXT.into()));
            }
            return;
        }
        let launch_now = match purpose {
            Purpose::Background => {
                // Debug builds only: open the review dialog for startup findings
                // (for screenshots); it never launches anything.
                #[cfg(debug_assertions)]
                if problems > 0 && std::env::var_os("SHIV_REVIEW").is_some_and(|v| !v.is_empty()) {
                    self.fresh_dialog.set(false);
                    self.with_state(|s| s.set_dialog_open(true));
                }
                return;
            }
            Purpose::Launch => problems == 0,
            Purpose::Vanilla => true,
            Purpose::Confirm(seen, seen_stale) => {
                problems == 0 || (*seen == findings && *seen_stale == stale)
            }
        };
        if launch_now {
            self.start_watch(Some(paths), *purpose == Purpose::Vanilla);
        } else {
            self.fresh_dialog.set(true);
            self.with_state(|s| s.set_dialog_open(true));
        }
    }

    /// Add the missing addons mount, then re-check so the dialog follows the file.
    fn fix_mount(&self) {
        if self.busy() {
            return;
        }
        let Some((paths, _, _)) = self.last.borrow().clone() else {
            return;
        };
        self.next_generation();
        self.with_state(|s| {
            s.set_busy(true);
            s.set_busy_text("Fixing gameinfo.gi".into());
        });
        let deps = self.deps.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-fix-mount",
            move || {
                if deps.can_detect && (deps.running)() {
                    return Err("Close Deadlock before changing gameinfo.gi.".to_owned());
                }
                (deps.fix_mount)(&paths).map_err(|e| format!("Could not fix gameinfo.gi: {e}."))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_launch(|l| {
                        l.with_state(|s| s.set_busy(false));
                        l.check(Purpose::Background);
                        if let Err(text) = result {
                            l.status_from_check.set(false);
                            l.finish(Err(text));
                        }
                    });
                });
            },
        );
        if !started {
            self.finish(Err("Could not start a background thread.".into()));
        }
    }

    fn launch_anyway(&self) {
        self.with_state(|s| s.set_dialog_open(false));
        if self.busy() {
            return;
        }
        let last = self.last.borrow().clone();
        let Some((paths, findings, stale)) = last else {
            return;
        };
        if self.fresh_dialog.get() {
            self.start_watch(Some(paths), false);
        } else {
            // Opened via Review: those findings may be stale.
            self.check(Purpose::Confirm(findings, stale));
        }
    }

    /// Clear `busy` and show the outcome below the Launch button.
    fn finish(&self, outcome: Result<String, String>) {
        let (text, error) = match outcome {
            Ok(t) => (t, false),
            Err(t) => (t, true),
        };
        let dismiss_sent = !error && text == SENT_TEXT;
        self.with_state(|s| {
            s.set_busy(false);
            s.set_status_text(text.into());
            s.set_status_error(error);
        });
        if dismiss_sent {
            self.arm_sent_dismiss();
        }
    }

    /// The Steam handoff is not a state we keep on screen. One shot, and only
    /// if no newer launch/check ran since and that note is still showing.
    fn arm_sent_dismiss(&self) {
        let generation = self.generation.get();
        slint::Timer::single_shot(SENT_DISMISS_AFTER, move || {
            with_launch(|l| {
                if l.generation.get() != generation {
                    return;
                }
                l.with_state(|state| {
                    if state.get_status_text() == SENT_TEXT {
                        state.set_status_text("".into());
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn gameinfo_states_have_titles() {
        assert_eq!(title(FindingKind::GameinfoOutdated), "gameinfo.gi outdated");
        assert_eq!(title(FindingKind::GameinfoReset), "gameinfo.gi reset");
        assert_eq!(title(FindingKind::GameinfoEdited), "gameinfo.gi edited");
    }

    #[test]
    fn rows_show_titles_and_files_relative_to_citadel() {
        let paths = GamePaths::from_root(PathBuf::from("/g/Deadlock"));
        let findings = vec![
            Finding {
                kind: FindingKind::ZeroByte,
                file: Some(paths.addons.join("pak01_dir.vpk")),
                detail: "The file is empty".into(),
            },
            Finding {
                kind: FindingKind::MissingSearchPath,
                file: Some(paths.gameinfo.clone()),
                detail: "d".into(),
            },
            Finding {
                kind: FindingKind::PartialDownload,
                file: None,
                detail: "d".into(),
            },
        ];
        let r = rows(&findings, &paths);
        assert_eq!(r[0].title.as_str(), "Empty VPK");
        assert_eq!(r[0].file.as_str(), "addons/pak01_dir.vpk");
        assert_eq!(r[0].detail.as_str(), "The file is empty");
        assert_eq!(r[1].file.as_str(), "gameinfo.gi");
        assert_eq!(r[2].file.as_str(), "");
        assert_eq!(problems_text(1), "1 problem found");
        assert_eq!(problems_text(3), "3 problems found");
        assert_eq!(problems_short(1), "1 problem");
        assert_eq!(problems_short(2), "2 problems");
    }
}
