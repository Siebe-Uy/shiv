//! Deadlock launching, pre-launch health inspection, vanilla launch, and running-game watcher.

use rune::time::Instant;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use rune::tok::{radius, type_};
use rune::{AppHandle, Cursor, El, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::{spawn_worker, wait_pid_exit};
use shiv_core::game::{can_detect, running_at, running_pid_at};
use shiv_core::health::{self, Finding, FindingKind};
use shiv_core::launch::launch_cancellable_with_condebug;
use shiv_core::mount::sync_shard_mounts;
use shiv_core::vanilla;
use shiv_repair::{OverlayState, RepairStatus, apply_with, game_build, overlay_state, scan};

use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::ui_kit::{self, KICKER, MICRO_MONO};

const HEALTH_COOLDOWN: Duration = Duration::from_secs(5);
const WATCH_POLL: Duration = Duration::from_secs(1);
const RUNNING_POLL: Duration = Duration::from_secs(2);
const WATCH_TIMEOUT_SECS: u64 = 180;
const BLINK_INITIAL_DELAY: Duration = Duration::from_secs(3);
const BLINK_INTERVAL: Duration = Duration::from_secs(5);
const BLINK_STEP: Duration = Duration::from_millis(65);
const BLINK_HOLD: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
enum EyeBlink {
    Open { next_at: Instant },
    Closing { step_at: Instant },
    Closed { step_at: Instant },
    Opening { step_at: Instant },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GameActivity {
    #[default]
    Idle,
    AutoFixing,
    Launching,
    WaitingForWindow,
    Running,
}

impl GameActivity {
    pub(crate) const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }

    pub(crate) const fn is_busy(self) -> bool {
        matches!(self, Self::Launching)
    }

    pub(crate) const fn is_waiting(self) -> bool {
        matches!(self, Self::Launching | Self::WaitingForWindow)
    }

    pub(crate) const fn is_auto_fixing(self) -> bool {
        matches!(self, Self::AutoFixing)
    }

    pub(crate) const fn blocks_launch(self) -> bool {
        !matches!(self, Self::Idle)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LaunchOverlay {
    #[default]
    None,
    Menu,
    Dialog {
        pending_launch: bool,
        fixing_mount: bool,
    },
}

impl LaunchOverlay {
    pub(crate) const fn is_menu(self) -> bool {
        matches!(self, Self::Menu)
    }

    pub(crate) const fn is_dialog(self) -> bool {
        matches!(self, Self::Dialog { .. })
    }

    pub(crate) const fn is_fixing_mount(self) -> bool {
        matches!(
            self,
            Self::Dialog {
                fixing_mount: true,
                ..
            }
        )
    }

    pub(crate) const fn set_fixing_mount(&mut self, next: bool) {
        if let Self::Dialog { fixing_mount, .. } = self {
            *fixing_mount = next;
        }
    }

    pub(crate) const fn close_menu(&mut self) {
        if matches!(self, Self::Menu) {
            *self = Self::None;
        }
    }

    pub(crate) const fn close_dialog(&mut self) {
        if matches!(self, Self::Dialog { .. }) {
            *self = Self::None;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum LaunchNotice {
    #[default]
    None,
    Info(String),
    Error(String),
}

impl LaunchNotice {
    pub(crate) fn as_str(&self) -> Option<(&str, bool)> {
        match self {
            Self::None => None,
            Self::Info(s) => Some((s.as_str(), false)),
            Self::Error(s) => Some((s.as_str(), true)),
        }
    }
}

/// UI state backing Launch buttons, health status badge, and `LaunchDialog`.
pub(crate) struct LaunchState {
    pub(crate) activity: GameActivity,
    pub(crate) overlay: LaunchOverlay,
    pub(crate) notice: LaunchNotice,
    pub(crate) can_launch_vanilla: bool,
    pub(crate) findings: Vec<Finding>,
    pub(crate) repair_stale: bool,
    pub(crate) fixable_mods: usize,
    pub(crate) console_log: Option<PathBuf>,
    last_clean: Option<Instant>,
    cancel_flag: Arc<AtomicBool>,
    cancel_signal: Arc<(Mutex<bool>, Condvar)>,
    watching: bool,
    blink: EyeBlink,
}

impl LaunchState {
    pub(crate) fn new() -> Self {
        Self {
            activity: GameActivity::Idle,
            overlay: LaunchOverlay::None,
            notice: LaunchNotice::None,
            can_launch_vanilla: can_detect(),
            findings: Vec::new(),
            repair_stale: false,
            fixable_mods: 0,
            console_log: None,
            last_clean: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            cancel_signal: Arc::new((Mutex::new(false), Condvar::new())),
            watching: false,
            blink: EyeBlink::Open {
                next_at: Instant::now() + BLINK_INITIAL_DELAY,
            },
        }
    }

    pub(crate) const fn is_running(&self) -> bool {
        self.activity.is_running()
    }

    pub(crate) const fn is_waiting(&self) -> bool {
        self.activity.is_waiting()
    }

    pub(crate) const fn is_dialog_open(&self) -> bool {
        self.overlay.is_dialog()
    }

    pub(crate) fn eye_scale_y(&self) -> f32 {
        if self.activity.is_running() || self.activity.is_busy() {
            return 1.0;
        }
        match self.blink {
            EyeBlink::Open { .. } => 1.0,
            EyeBlink::Closing { .. } | EyeBlink::Opening { .. } => 0.42,
            EyeBlink::Closed { .. } => 0.03,
        }
    }

    pub(crate) fn pause_blink(&mut self, now: Instant) -> bool {
        let changed = !matches!(self.blink, EyeBlink::Open { .. });
        self.blink = EyeBlink::Open {
            next_at: now + BLINK_INTERVAL,
        };
        changed
    }

    pub(crate) fn poll_blink(&mut self, now: Instant, tx: &mut rune::Tx) -> bool {
        if self.activity.is_running() || self.activity.is_busy() {
            if !matches!(self.blink, EyeBlink::Open { .. }) {
                self.blink = EyeBlink::Open {
                    next_at: now + BLINK_INTERVAL,
                };
            }
            return false;
        }
        match self.blink {
            EyeBlink::Open { next_at } if now >= next_at => {
                self.blink = EyeBlink::Closing {
                    step_at: now + BLINK_STEP,
                };
                tx.wake_after(BLINK_STEP);
                true
            }
            EyeBlink::Open { next_at } => {
                tx.wake_after(next_at.saturating_duration_since(now));
                false
            }
            EyeBlink::Closing { step_at } if now >= step_at => {
                self.blink = EyeBlink::Closed {
                    step_at: now + BLINK_HOLD,
                };
                tx.wake_after(BLINK_HOLD);
                true
            }
            EyeBlink::Closed { step_at } if now >= step_at => {
                self.blink = EyeBlink::Opening {
                    step_at: now + BLINK_STEP,
                };
                tx.wake_after(BLINK_STEP);
                true
            }
            EyeBlink::Opening { step_at } if now >= step_at => {
                self.blink = EyeBlink::Open {
                    next_at: now + BLINK_INTERVAL,
                };
                tx.wake_after(BLINK_INTERVAL);
                true
            }
            EyeBlink::Closing { step_at }
            | EyeBlink::Closed { step_at }
            | EyeBlink::Opening { step_at } => {
                tx.wake_after(step_at.saturating_duration_since(now));
                false
            }
        }
    }

    pub(crate) fn problem_count(&self) -> usize {
        self.findings.len() + usize::from(self.repair_stale) + usize::from(self.fixable_mods > 0)
    }

    pub(crate) fn has_missing_mount(&self) -> bool {
        self.findings.iter().any(|f| {
            matches!(
                f.kind,
                FindingKind::MissingSearchPath | FindingKind::GameinfoReset
            )
        })
    }
}

impl Drop for LaunchState {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        *self
            .cancel_signal
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = true;
        self.cancel_signal.1.notify_all();
    }
}

/// Host hooks supplied by `main::State`.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) write: fn(&mut S) -> &mut LaunchState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) auto_fix_enabled: fn(&S) -> bool,
    pub(crate) close_on_launch: fn(&S) -> bool,
    pub(crate) open_repair: fn(&mut S),
    pub(crate) on_repair_finished: fn(&mut S),
    pub(crate) on_game_toggled: fn(&mut S),
    pub(crate) use_condebug: fn(&S) -> bool,
    pub(crate) steam_launch_options: fn(&S) -> (String, bool, Option<u32>),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

pub(crate) fn check_health<S: 'static>(s: &mut S, force: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    if !force
        && st.problem_count() == 0
        && st.last_clean.is_some_and(|t| t.elapsed() < HEALTH_COOLDOWN)
    {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let on_game_toggled = hooks.on_game_toggled;
    spawn_worker(
        "shiv-rune-health",
        || {
            let paths = locate_game().ok();
            let running = paths.as_ref().is_some_and(|p| running_at(&p.root));
            if !running
                && let Some(ref p) = paths
                && vanilla::is_active(p)
            {
                let _ = vanilla::restore(p);
            }
            let findings = paths.as_ref().map_or_else(Vec::new, health::check);
            let stale = paths
                .as_ref()
                .is_some_and(|p| overlay_state(p) == OverlayState::Stale);
            let console_log = paths.as_ref().map(shiv_core::game::GamePaths::console_log);
            (running, findings, stale, console_log)
        },
        move |res| {
            let Ok((running, findings, stale, console_log)) = res else {
                return;
            };
            let start_watch = running;
            handle.update(move |app, _| {
                let prev = {
                    let l = write(app);
                    let p = l.activity.is_running();
                    match (l.activity, running) {
                        (GameActivity::Idle | GameActivity::WaitingForWindow, true) => {
                            l.activity = GameActivity::Running;
                        }
                        (GameActivity::Running, false) => {
                            l.activity = GameActivity::Idle;
                        }
                        _ => {}
                    }
                    l.findings = findings;
                    l.repair_stale = stale;
                    l.console_log = console_log;
                    l.last_clean = (l.problem_count() == 0).then(Instant::now);
                    p
                };
                let watching_now = write(app).watching;
                if prev != running {
                    on_game_toggled(app);
                }
                if start_watch && !watching_now {
                    start_watcher(app, hooks);
                }
            });
        },
    );
}

pub(crate) fn request_launch<S: 'static>(s: &mut S, vanilla_mode: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let auto_fix = (hooks.auto_fix_enabled)(s);
    let st = write(s);
    st.overlay.close_menu();
    if st.activity.blocks_launch() {
        return;
    }
    if !vanilla_mode
        && st.findings.is_empty()
        && (st.repair_stale || st.fixable_mods > 0)
        && auto_fix
    {
        repair_and_launch(s, hooks);
        return;
    }
    if !vanilla_mode && st.problem_count() > 0 {
        st.overlay = LaunchOverlay::Dialog {
            pending_launch: true,
            fixing_mount: false,
        };
        return;
    }
    start_launch_now(s, vanilla_mode, hooks);
}

pub(crate) fn repair_and_launch<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).activity.blocks_launch() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let on_repair_finished = hooks.on_repair_finished;
    let st = write(s);
    st.overlay = LaunchOverlay::None;
    st.activity = GameActivity::AutoFixing;
    st.notice = LaunchNotice::Info(i18n::launch_status_auto_repairing().into());

    spawn_worker(
        "shiv-rune-repair-launch",
        || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            crate::repair::worker::ensure_vdata_history_ready();
            let build = game_build(&paths).unwrap_or(0);
            let rep = scan(&paths, build).map_err(|e| e.to_string())?;
            let ids: Vec<String> = rep
                .mods
                .into_iter()
                .filter(|m| {
                    m.enabled
                        && ((m.is_repairable() && !m.has_crash_risk())
                            || m.status == RepairStatus::Fixed)
                })
                .map(|m| m.mod_id)
                .collect();
            if !ids.is_empty() || rep.overlay_state == OverlayState::Stale {
                let root = paths.root.clone();
                apply_with(&paths, &ids, move || running_at(&root)).map_err(|e| e.to_string())?;
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| {
                let l = write(app);
                l.activity = GameActivity::Idle;
                on_repair_finished(app);
                match res {
                    Ok(Ok(())) => {
                        let l = write(app);
                        l.repair_stale = false;
                        l.fixable_mods = 0;
                        start_launch_now(app, false, hooks);
                    }
                    Ok(Err(err)) | Err(err) => {
                        let l = write(app);
                        l.notice = LaunchNotice::Error(err);
                        l.overlay = LaunchOverlay::Dialog {
                            pending_launch: false,
                            fixing_mount: false,
                        };
                    }
                }
            });
        },
    );
}

pub(crate) fn open_review<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    st.overlay = LaunchOverlay::Dialog {
        pending_launch: false,
        fixing_mount: false,
    };
    check_health(s, true, hooks);
}

pub(crate) fn cancel_launch<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    let st = write(s);
    st.overlay.close_menu();
    st.cancel_flag.store(true, Ordering::Relaxed);
    *st.cancel_signal
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = true;
    st.cancel_signal.1.notify_all();
    st.activity = GameActivity::Idle;
    st.notice = LaunchNotice::Info(i18n::launch_status_cancelled().into());
}

pub(crate) fn fix_mount<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).overlay.is_fixing_mount() {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    write(s).overlay.set_fixing_mount(true);
    spawn_worker(
        "shiv-rune-fix-mount",
        || -> Result<bool, String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            sync_shard_mounts(&paths).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                let l = write(app);
                l.overlay.set_fixing_mount(false);
                if let Err(err) = res {
                    l.notice = LaunchNotice::Error(err);
                }
                check_health(app, true, hooks);
            });
        },
    );
}

pub(crate) fn start_launch_now<S: 'static>(s: &mut S, vanilla_mode: bool, hooks: Hooks<S>) {
    let write = hooks.write;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let condebug = (hooks.use_condebug)(s);
    let (launch_opts, launch_opts_managed, preferred_account) = (hooks.steam_launch_options)(s);
    let st = write(s);
    st.overlay = LaunchOverlay::None;
    st.activity = GameActivity::Launching;
    st.notice = LaunchNotice::Info(if vanilla_mode {
        i18n::launch_status_preparing_vanilla().into()
    } else {
        i18n::launch_status_launching().into()
    });
    st.cancel_flag = Arc::new(AtomicBool::new(false));
    st.cancel_signal = Arc::new((Mutex::new(false), Condvar::new()));
    let cancel = Arc::clone(&st.cancel_flag);
    let detect_supported = st.can_launch_vanilla;
    let should_close = !vanilla_mode && (hooks.close_on_launch)(s);
    let ui_handle = handle.clone();

    spawn_worker(
        "shiv-rune-launch",
        move || -> Result<(), String> {
            let paths = locate_game().map_err(|e| e.to_string())?;
            if running_at(&paths.root) {
                return Ok(());
            }
            if vanilla_mode {
                vanilla::enable(&paths).map_err(|e| e.to_string())?;
            }
            if let Err(err) = shiv_core::launch_options::sync_before_launch(
                &launch_opts,
                launch_opts_managed,
                preferred_account,
            ) {
                shiv_app::log::line(format!("Could not sync Steam LaunchOptions: {err}"));
            }
            if let Err(err) = launch_cancellable_with_condebug(&paths, condebug, &cancel) {
                if vanilla_mode {
                    let _ = vanilla::restore(&paths);
                }
                return Err(err.to_string());
            }
            Ok(())
        },
        move |res| {
            handle.update(move |app, _| {
                let l = write(app);
                match res {
                    Ok(Ok(())) => {
                        if should_close {
                            ui_handle.quit();
                            return;
                        }
                        if detect_supported {
                            l.activity = GameActivity::WaitingForWindow;
                            l.notice =
                                LaunchNotice::Info(i18n::launch_status_waiting_window().into());
                            start_watcher(app, hooks);
                        } else {
                            l.activity = GameActivity::Idle;
                            l.notice = LaunchNotice::Info(i18n::launch_status_sent_steam().into());
                        }
                    }
                    Ok(Err(err)) | Err(err) => {
                        l.activity = GameActivity::Idle;
                        l.notice = LaunchNotice::Error(err);
                    }
                }
            });
        },
    );
}

fn start_watcher<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let write = hooks.write;
    if write(s).watching || !write(s).can_launch_vanilla {
        return;
    }
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let st = write(s);
    st.watching = true;
    let cancel = Arc::clone(&st.cancel_flag);
    let cancel_signal = Arc::clone(&st.cancel_signal);
    let on_game_toggled = hooks.on_game_toggled;
    let ui_handle = handle.clone();

    spawn_worker(
        "shiv-rune-watch",
        move || {
            let Ok(paths) = locate_game() else {
                return;
            };
            let start = Instant::now();
            let mut running = running_at(&paths.root);
            while !running {
                if cancel.load(Ordering::Relaxed)
                    || start.elapsed() >= Duration::from_secs(WATCH_TIMEOUT_SECS)
                {
                    if vanilla::is_active(&paths) {
                        let _ = vanilla::restore(&paths);
                    }
                    return;
                }
                let guard = cancel_signal
                    .0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if !*guard && !cancel.load(Ordering::Relaxed) {
                    let _ = cancel_signal
                        .1
                        .wait_timeout(guard, WATCH_POLL)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                running = running_at(&paths.root);
            }

            let console_log = paths.console_log();
            handle.update(move |app, _| {
                let l = write(app);
                l.activity = GameActivity::Running;
                l.console_log = Some(console_log);
                l.notice = LaunchNotice::Info(i18n::launch_status_running().into());
                on_game_toggled(app);
            });

            while running_at(&paths.root) {
                let exited = running_pid_at(&paths.root).is_some_and(wait_pid_exit);
                if !exited {
                    let guard = cancel_signal
                        .0
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if *guard {
                        break;
                    }
                    let _ = cancel_signal
                        .1
                        .wait_timeout(guard, RUNNING_POLL)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            if vanilla::is_active(&paths) {
                let _ = vanilla::restore(&paths);
            }
            handle.update(move |app, _| {
                let l = write(app);
                l.activity = GameActivity::Idle;
                l.watching = false;
                l.notice = LaunchNotice::Info(i18n::launch_status_closed().into());
                on_game_toggled(app);
                check_health(app, true, hooks);
            });
        },
        move |_| {
            ui_handle.update(move |app, _| {
                let l = write(app);
                l.watching = false;
                if l.activity.is_waiting() {
                    l.activity = GameActivity::Idle;
                }
            });
        },
    );
}

fn launch_split_button<S: 'static>(
    key: &'static str,
    menu_key: &'static str,
    state: &LaunchState,
    p: &Palette,
    hooks: Hooks<S>,
    full_width: bool,
) -> El {
    let launch_label = if state.is_running() {
        i18n::launch_running()
    } else {
        i18n::launch_button()
    };
    let h = if full_width { 34.0 } else { 32.0 };
    let enabled = !(state.is_running() || state.activity.is_busy());
    let split = enabled && state.can_launch_vanilla && !state.is_waiting();
    let fg = if enabled { p.accent_fg } else { p.text_subtle };
    let fill = if enabled { p.accent } else { p.pill };
    let border = if enabled { p.accent } else { p.border };

    let mut primary = el()
        .h_full()
        .px(if full_width { 12.0 } else { 11.0 })
        .center()
        .child(
            row()
                .gap(7.0)
                .center_y()
                .child(icons::deadlock_mark(fg, 16.0, state.eye_scale_y()))
                .child(text(launch_label).font(type_::LABEL).color(fg)),
        );
    if full_width {
        primary = primary.grow(1.0);
    }
    if enabled {
        primary = primary
            .cursor(Cursor::Pointer)
            .hover_fill(p.accent.alpha(0.88))
            .on_press(move |s: &mut S| request_launch(s, false, hooks));
    }

    if !split {
        let mut single = el()
            .key(key)
            .h(h)
            .radius(radius::SM)
            .clip_rounded(radius::SM)
            .fill(fill)
            .border(1.0, border)
            .child(primary);
        if full_width {
            single = single.w_full();
        }
        return single;
    }

    let write = hooks.write;
    let menu_trigger = el()
        .key(menu_key)
        .w(28.0)
        .h_full()
        .center()
        .cursor(Cursor::Pointer)
        .fill(if state.overlay.is_menu() {
            p.accent.alpha(0.82)
        } else {
            rune::Color::TRANSPARENT
        })
        .hover_fill(p.accent.alpha(0.88))
        .help(i18n::launch_options())
        .label(i18n::launch_options())
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(fg))
        .on_press(move |s: &mut S| {
            let l = write(s);
            l.overlay = if l.overlay.is_menu() {
                LaunchOverlay::None
            } else {
                LaunchOverlay::Menu
            };
        });

    let mut outer = row()
        .key(key)
        .h(h)
        .radius(radius::SM)
        .clip_rounded(radius::SM)
        .fill(fill)
        .border(1.0, border)
        .center_y()
        .child(primary)
        .child(
            el().w(1.0)
                .h_full()
                .py(5.0)
                .child(el().w_full().h_full().fill(fg.alpha(0.24))),
        )
        .child(menu_trigger);
    if full_width {
        outer = outer.w_full();
    }
    outer
}

/// Anchored launch options menu ("Launch" vs "Launch without mods") opened from the split chevron.
pub(crate) fn menu_overlay<S: 'static>(
    state: &LaunchState,
    anchor_key: &str,
    win_size: (f32, f32),
    p: &Palette,
    hooks: Hooks<S>,
) -> Option<El> {
    if !state.overlay.is_menu()
        || state.is_running()
        || state.activity.is_busy()
        || state.is_waiting()
        || !state.can_launch_vanilla
    {
        return None;
    }
    let write = hooks.write;
    let modded = row()
        .key("launch-opt-modded")
        .role("menuitem")
        .label(i18n::launch_dialog_title())
        .w_full()
        .h(32.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .continuous_corners()
        .cursor(Cursor::Pointer)
        .hover(ui_kit::tint(p, 0.06))
        .press(ui_kit::tint(p, 0.10))
        .child(icons::deadlock_mark(p.accent, 14.0, 1.0))
        .child(
            text(i18n::launch_dialog_title())
                .font(type_::LABEL)
                .color(p.text),
        )
        .on_press(move |s: &mut S| request_launch(s, false, hooks));
    let vanilla = row()
        .key("launch-opt-vanilla")
        .role("menuitem")
        .label(i18n::launch_vanilla())
        .w_full()
        .h(32.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .continuous_corners()
        .cursor(Cursor::Pointer)
        .hover(ui_kit::tint(p, 0.06))
        .press(ui_kit::tint(p, 0.10))
        .child(icon(&icons::PLAY_VANILLA, 14.0).color(p.text_muted))
        .child(
            text(i18n::launch_vanilla())
                .font(type_::LABEL)
                .color(p.text),
        )
        .on_press(move |s: &mut S| request_launch(s, true, hooks));
    let body = col().w_full().gap(2.0).child(modded).child(vanilla);
    Some(ui_kit::anchored_popover(
        "launch-options-popover",
        anchor_key,
        214.0,
        82.0,
        win_size,
        p,
        body,
        move |s: &mut S| write(s).overlay.close_menu(),
    ))
}

/// Renders Sidebar bottom Launch panel.
pub(crate) fn sidebar_panel<S: 'static>(state: &LaunchState, p: &Palette, hooks: Hooks<S>) -> El {
    let mut panel = col().key("launch-panel").w_full().gap(6.0);

    if let Some((note, is_err)) = state.notice.as_str() {
        panel = panel.child(
            text(note.to_owned())
                .font(type_::LABEL)
                .color(if is_err { p.danger } else { p.text_muted })
                .w_full()
                .wrap(),
        );
    }

    if state.problem_count() > 0 {
        let count = state.problem_count();
        panel = panel.child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(el().size(6.0, 6.0).radius(3.0).fill(p.danger))
                .child(
                    text(i18n::launch_problems(count))
                        .font(MICRO_MONO)
                        .color(p.danger),
                )
                .child(
                    el().key("launch-review")
                        .cursor(Cursor::Pointer)
                        .px(4.0)
                        .py(2.0)
                        .child(
                            text(i18n::launch_review())
                                .font(type_::LABEL)
                                .color(p.accent),
                        )
                        .on_press(move |s: &mut S| open_review(s, hooks)),
                ),
        );
    }

    panel = panel.child(launch_split_button(
        "launch-btn",
        "launch-menu-btn",
        state,
        p,
        hooks,
        true,
    ));

    if state.is_waiting() {
        panel = panel.child(
            el().key("launch-cancel")
                .w_full()
                .py(2.0)
                .center()
                .cursor(Cursor::Pointer)
                .child(
                    text(i18n::launch_cancel())
                        .font(type_::LABEL)
                        .color(p.text_muted),
                )
                .on_press(move |s: &mut S| cancel_launch(s, hooks)),
        );
    }

    panel
}

/// Renders collapsed icon-only launch controls at the bottom of the narrow rail.
pub(crate) fn sidebar_panel_collapsed<S: 'static>(
    state: &LaunchState,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let mut stack = col()
        .key("launch-panel-collapsed")
        .w_full()
        .gap(6.0)
        .center_y();

    let count = state.problem_count();
    if count > 0 {
        let tip = i18n::launch_problems(count);
        stack = stack.child(
            el().key("launch-review")
                .size(32.0, 32.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(p.danger_soft)
                .border(1.0, p.danger.alpha(0.45))
                .hover_fill(p.danger.alpha(0.24))
                .help(tip.clone())
                .label(tip)
                .child(icon(&icons::ALERT, 15.0).color(p.danger))
                .on_press(move |s: &mut S| open_review(s, hooks)),
        );
    }

    let enabled = !(state.is_running() || state.activity.is_busy());
    let launch_tip = if state.is_running() {
        i18n::launch_running()
    } else {
        i18n::launch_button()
    };
    let mut play_btn = el()
        .key("launch-btn")
        .size(32.0, 32.0)
        .center()
        .radius(radius::SM)
        .fill(if enabled { p.accent } else { p.pill })
        .border(1.0, if enabled { p.accent } else { p.border })
        .help(launch_tip)
        .label(launch_tip)
        .child(icons::deadlock_mark(
            if enabled { p.accent_fg } else { p.text_subtle },
            16.0,
            state.eye_scale_y(),
        ));
    if enabled {
        play_btn = play_btn
            .cursor(Cursor::Pointer)
            .hover_fill(p.accent.alpha(0.88))
            .on_press(move |s: &mut S| request_launch(s, false, hooks));
    }
    stack = stack.child(play_btn);

    if state.is_waiting() {
        stack = stack.child(
            el().key("launch-cancel")
                .size(32.0, 32.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(p.pill)
                .border(1.0, p.border)
                .hover_fill(p.pill_hover)
                .help(i18n::launch_cancel())
                .label(i18n::launch_cancel())
                .child(icon(&icons::CLOSE, 14.0).color(p.text_muted))
                .on_press(move |s: &mut S| cancel_launch(s, hooks)),
        );
    } else if state.can_launch_vanilla && !state.is_running() {
        stack = stack.child(
            el().key("launch-vanilla")
                .size(32.0, 32.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(p.pill)
                .border(1.0, p.border)
                .hover_fill(p.pill_hover)
                .help(i18n::launch_vanilla())
                .label(i18n::launch_vanilla())
                .child(icon(&icons::PLAY_VANILLA, 15.0).color(p.text_muted))
                .on_press(move |s: &mut S| request_launch(s, true, hooks)),
        );
    }

    stack
}

/// Renders compact Top Bar Launch split button + pre-launch health indicator.
pub(crate) fn topbar_controls<S: 'static>(
    state: &LaunchState,
    compact: bool,
    p: &Palette,
    hooks: Hooks<S>,
) -> El {
    let mut r = row().gap(8.0).center_y();
    let count = state.problem_count();
    if count > 0 {
        if compact {
            let tip = i18n::launch_problems(count);
            r = r.child(
                el().key("top-launch-review")
                    .size(32.0, 32.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(radius::SM)
                    .fill(p.danger_soft)
                    .border(1.0, p.danger.alpha(0.45))
                    .hover_fill(p.danger.alpha(0.24))
                    .label(tip.clone())
                    .help(tip)
                    .child(icon(&icons::ALERT, 15.0).color(p.danger))
                    .on_press(move |s: &mut S| open_review(s, hooks)),
            );
        } else {
            r = r.child(
                el().key("top-launch-review")
                    .cursor(Cursor::Pointer)
                    .px(8.0)
                    .py(5.0)
                    .radius(radius::SM)
                    .fill(p.danger_soft)
                    .border(1.0, p.danger.alpha(0.45))
                    .child(
                        row()
                            .gap(5.0)
                            .center_y()
                            .child(el().size(6.0, 6.0).radius(3.0).fill(p.danger))
                            .child(
                                text(i18n::launch_problems(count))
                                    .font(MICRO_MONO)
                                    .color(p.danger),
                            ),
                    )
                    .on_press(move |s: &mut S| open_review(s, hooks)),
            );
        }
    }
    if state.is_waiting() {
        if compact {
            r = r.child(
                el().key("top-launch-cancel")
                    .size(32.0, 32.0)
                    .center()
                    .cursor(Cursor::Pointer)
                    .radius(radius::SM)
                    .fill(p.pill)
                    .border(1.0, p.border)
                    .hover_fill(p.pill_hover)
                    .label(i18n::launch_cancel())
                    .help(i18n::launch_cancel())
                    .child(icon(&icons::CLOSE, 14.0).color(p.text_muted))
                    .on_press(move |s: &mut S| cancel_launch(s, hooks)),
            );
        } else {
            r = r.child(
                el().key("top-launch-cancel")
                    .cursor(Cursor::Pointer)
                    .px(6.0)
                    .py(4.0)
                    .child(
                        text(i18n::launch_cancel())
                            .font(type_::LABEL)
                            .color(p.text_muted),
                    )
                    .on_press(move |s: &mut S| cancel_launch(s, hooks)),
            );
        }
    }
    r.child(launch_split_button(
        "top-launch-btn",
        "top-launch-menu-btn",
        state,
        p,
        hooks,
        false,
    ))
}

fn dialog_problems_list<S: 'static>(
    state: &LaunchState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let open_repair = hooks.open_repair;
    let mut list = col().w_full().gap(8.0);
    if state.repair_stale {
        list = list.child(ui_kit::banner(
            "launch-stale-repair",
            ui_kit::Tone::Warn,
            i18n::launch_repair_stale_title(),
            Some(i18n::launch_repair_stale_body().into()),
            Some((
                i18n::open_repair_label(),
                Box::new(move |s: &mut S| {
                    write(s).overlay.close_dialog();
                    open_repair(s);
                }),
            )),
            None,
            p,
            kit,
        ));
    }
    if state.fixable_mods > 0 && !state.repair_stale {
        list = list.child(ui_kit::banner(
            "launch-fixable-mods",
            ui_kit::Tone::Info,
            i18n::launch_fixable_title(state.fixable_mods),
            None,
            Some((
                i18n::open_repair_label(),
                Box::new(move |s: &mut S| {
                    write(s).overlay.close_dialog();
                    open_repair(s);
                }),
            )),
            None,
            p,
            kit,
        ));
    }
    for (i, finding) in state.findings.iter().enumerate() {
        list = list.child(
            col()
                .key(format!("finding-{i}"))
                .w_full()
                .padding(10.0)
                .gap(3.0)
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(i18n::launch_finding_title(finding.kind))
                        .font(type_::LABEL)
                        .color(p.danger),
                )
                .child(
                    text(finding.detail.clone())
                        .font(type_::LABEL)
                        .color(p.text_muted)
                        .w_full()
                        .wrap(),
                ),
        );
    }
    if state.problem_count() == 0 {
        list = list.child(
            text(i18n::launch_all_passed())
                .font(type_::LABEL)
                .color(p.ok),
        );
    }
    list
}

/// Renders the `LaunchDialog` health inspection modal if open.
pub(crate) fn dialog_view<S: 'static>(
    state: &LaunchState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    if !state.is_dialog_open() {
        return None;
    }
    let write = hooks.write;
    let list = dialog_problems_list(state, p, kit, hooks);

    let mut actions = vec![
        el().key("launch-dlg-cancel").child(
            Button::new(i18n::cancel())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).overlay.close_dialog())
                .build(kit),
        ),
    ];
    if state.has_missing_mount() {
        let mut fix_btn = Button::new(i18n::launch_fix_mount())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| fix_mount(s, hooks));
        if state.overlay.is_fixing_mount() {
            fix_btn = fix_btn.state(rune_kit::State::Disabled);
        }
        actions.push(el().key("launch-dlg-fix").child(fix_btn.build(kit)));
    }
    if state.repair_stale || state.fixable_mods > 0 {
        let mut r_btn = Button::new(i18n::launch_repair_and_launch())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Regular)
            .on_press(move |s: &mut S| repair_and_launch(s, hooks));
        if state.activity.is_auto_fixing() {
            r_btn = r_btn.state(rune_kit::State::Disabled);
        }
        actions.push(el().key("launch-dlg-repair").child(r_btn.build(kit)));
    }
    let primary_label = if state.problem_count() > 0 {
        i18n::launch_anyway()
    } else {
        i18n::launch_button()
    };
    actions.push(
        el().key("launch-dlg-go").child(
            Button::new(primary_label)
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| start_launch_now(s, false, hooks))
                .build(kit),
        ),
    );

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text(i18n::launch_pre_check_kicker())
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(i18n::launch_dialog_title())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(list)
        .child(ui_kit::modal_footer(actions));

    Some(ui_kit::modal_backdrop(
        "launch-dialog",
        ui_kit::DialogSize::Normal,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).overlay.close_dialog();
        })),
    ))
}
