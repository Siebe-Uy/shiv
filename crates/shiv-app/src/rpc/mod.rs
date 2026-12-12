//! Ground-up Discord Rich Presence engine for Deadlock gameplay.
//!
//! Runs with zero background threads and zero idle CPU ticks while disabled or
//! while Deadlock is closed. When active, a single `Condvar`-parked worker tails
//! `game/citadel/console.log`, resolves hero metadata on demand from
//! `api.deadlock-api.com`, and publishes Rich Presence updates over native
//! Discord IPC.

#[cfg(not(target_arch = "wasm32"))]
pub mod game_state;
#[cfg(not(target_arch = "wasm32"))]
pub mod ipc;
#[cfg(not(target_arch = "wasm32"))]
pub mod log_parser;

#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::fs;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Child, Command};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Mutex, PoisonError};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(not(target_arch = "wasm32"))]
use shiv_api::{HeroAsset, fetch_hero_asset};
#[cfg(not(target_arch = "wasm32"))]
use shiv_core::game::running_at;
#[cfg(not(target_arch = "wasm32"))]
use shiv_core::settings as core_settings;
use shiv_core::settings::DiscordRpcSettings;
#[cfg(not(target_arch = "wasm32"))]
use shiv_core::steam_user::discover_accounts;

#[cfg(not(target_arch = "wasm32"))]
use crate::game_locator::{locate_game, set_game_root_override};
#[cfg(not(target_arch = "wasm32"))]
use crate::runtime::spawn_worker;

#[cfg(not(target_arch = "wasm32"))]
use self::game_state::{GamePhase, GameState, build_activity, summary_line};
#[cfg(not(target_arch = "wasm32"))]
use self::ipc::{ActivityPayload, DEFAULT_DISCORD_APP_ID, DiscordIpc, PlatformStream};
#[cfg(not(target_arch = "wasm32"))]
use self::log_parser::{RESYNC_BYTES, process_line, read_lines_from};

#[cfg(not(target_arch = "wasm32"))]
const LOG_POLL_INTERVAL: Duration = Duration::from_millis(500);
#[cfg(not(target_arch = "wasm32"))]
const DISCORD_RETRY_INTERVAL: Duration = Duration::from_secs(10);
#[cfg(not(target_arch = "wasm32"))]
const TIMER_REFRESH_SECS: u64 = 5;
#[cfg(not(target_arch = "wasm32"))]
const MATCH_STALE_SECS: u64 = 300;
#[cfg(not(target_arch = "wasm32"))]
const HEADLESS_WAIT_INTERVAL: Duration = Duration::from_secs(2);

/// Current status of the Discord Rich Presence engine for UI display.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RpcStatus {
    #[default]
    Disabled,
    Idle,
    WaitingForLog,
    ConnectingDiscord {
        summary: String,
    },
    Connected {
        summary: String,
    },
}

/// Snapshot of user settings and resolved Steam identity consumed by the RPC worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcConfig {
    pub settings: DiscordRpcSettings,
    /// Valid manual Steam account ID override from Settings, if any.
    pub account_id_override: Option<u32>,
    /// Auto-detected Steam account ID from local Steam config, if any.
    pub detected_account_id: Option<u32>,
}

impl RpcConfig {
    #[must_use]
    pub fn resolve_account_id(&self, log_account_id: Option<u32>) -> Option<u32> {
        self.account_id_override
            .or(log_account_id)
            .or(self.detected_account_id)
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct WorkerControl {
    stop: bool,
    config: RpcConfig,
    console_log: PathBuf,
    generation: u64,
}

type StatusSink = Arc<dyn Fn(RpcStatus) + Send + Sync>;

/// Event-loop-safe controller for the in-app Discord Rich Presence worker.
///
/// Spawns no thread while disabled or while Deadlock is not running.
pub struct RpcController {
    #[cfg(not(target_arch = "wasm32"))]
    active: Option<Arc<(Mutex<WorkerControl>, Condvar)>>,
}

impl Default for RpcController {
    fn default() -> Self {
        Self::new()
    }
}

impl RpcController {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(not(target_arch = "wasm32"))]
            active: None,
        }
    }

    /// Reconcile desired RPC state with the running worker, starting or stopping
    /// the single worker thread as needed without blocking the caller.
    #[cfg(target_arch = "wasm32")]
    pub fn sync(
        &mut self,
        _game_running: bool,
        _console_log: Option<PathBuf>,
        config: RpcConfig,
        on_status: StatusSink,
    ) {
        on_status(if config.settings.enabled {
            RpcStatus::Idle
        } else {
            RpcStatus::Disabled
        });
    }

    /// Reconcile desired RPC state with the running worker, starting or stopping
    /// the single worker thread as needed without blocking the caller.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sync(
        &mut self,
        game_running: bool,
        console_log: Option<PathBuf>,
        config: RpcConfig,
        on_status: StatusSink,
    ) {
        if !config.settings.enabled {
            self.stop_active();
            on_status(RpcStatus::Disabled);
            return;
        }
        let Some(log_path) = console_log.filter(|_| game_running) else {
            self.stop_active();
            on_status(RpcStatus::Idle);
            return;
        };

        if let Some(shared) = &self.active {
            let (lock, cvar) = shared.as_ref();
            let mut ctrl = lock.lock().unwrap_or_else(PoisonError::into_inner);
            if !ctrl.stop {
                ctrl.config = config;
                ctrl.console_log = log_path;
                ctrl.generation = ctrl.generation.wrapping_add(1);
                cvar.notify_all();
                return;
            }
        }

        let shared = Arc::new((
            Mutex::new(WorkerControl {
                stop: false,
                config,
                console_log: log_path,
                generation: 1,
            }),
            Condvar::new(),
        ));
        self.active = Some(Arc::clone(&shared));
        let worker_shared = Arc::clone(&shared);
        let started = spawn_worker(
            "shiv-discord-rpc",
            move || run_in_app_worker(&worker_shared, &on_status),
            |_| {},
        );
        if !started {
            self.active = None;
        }
    }

    /// Signal any running worker to clear Discord presence and exit.
    pub fn shutdown(&mut self) {
        self.stop_active();
    }

    fn stop_active(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(shared) = self.active.take() {
            let (lock, cvar) = shared.as_ref();
            let mut ctrl = lock.lock().unwrap_or_else(PoisonError::into_inner);
            ctrl.stop = true;
            cvar.notify_all();
        }
    }
}

impl Drop for RpcController {
    fn drop(&mut self) {
        self.stop_active();
    }
}

#[cfg(not(target_arch = "wasm32"))]
use native_impl::run_in_app_worker;
#[cfg(not(target_arch = "wasm32"))]
pub use native_impl::{run_headless, run_launch_with_command};

#[cfg(not(target_arch = "wasm32"))]
mod native_impl {
    use super::{
        ActivityPayload, Arc, Child, Command, Condvar, DEFAULT_DISCORD_APP_ID,
        DISCORD_RETRY_INTERVAL, DiscordIpc, DiscordRpcSettings, Duration, GamePhase, GameState,
        HEADLESS_WAIT_INTERVAL, HashMap, HeroAsset, Instant, LOG_POLL_INTERVAL, MATCH_STALE_SECS,
        Mutex, Path, PathBuf, PlatformStream, PoisonError, RESYNC_BYTES, RpcConfig, RpcStatus,
        StatusSink, SystemTime, TIMER_REFRESH_SECS, UNIX_EPOCH, WorkerControl, build_activity,
        core_settings, discover_accounts, fetch_hero_asset, fs, locate_game, process_line,
        read_lines_from, running_at, set_game_root_override, summary_line,
    };

    struct SessionState {
        game: GameState,
        hero_cache: HashMap<String, HeroAsset>,
        client: Option<DiscordIpc<PlatformStream>>,
        next_discord_attempt: Instant,
        log_initialized: bool,
        log_offset: u64,
        last_log_activity: Instant,
        session_start_epoch: i64,
        last_sent_activity: Option<ActivityPayload>,
        last_timer_bucket: Option<u64>,
        last_status: Option<RpcStatus>,
    }

    impl SessionState {
        fn new() -> Self {
            let session_start_epoch = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|d| i64::try_from(d.as_secs()).ok())
                .unwrap_or(0);
            Self {
                game: GameState::new(),
                hero_cache: HashMap::new(),
                client: None,
                next_discord_attempt: Instant::now(),
                log_initialized: false,
                log_offset: 0,
                last_log_activity: Instant::now(),
                session_start_epoch,
                last_sent_activity: None,
                last_timer_bucket: None,
                last_status: None,
            }
        }

        fn emit_status(&mut self, status: RpcStatus, on_status: &dyn Fn(RpcStatus)) {
            if self.last_status.as_ref() != Some(&status) {
                self.last_status = Some(status.clone());
                on_status(status);
            }
        }

        /// Worker body: poll `console.log` for newly appended lines and advance `GameState`.
        fn poll_log(&mut self, log_path: &Path) -> bool {
            let Ok(meta) = fs::metadata(log_path) else {
                if self.log_initialized {
                    self.game.reset();
                    self.log_initialized = false;
                    self.log_offset = 0;
                }
                return false;
            };
            if !meta.is_file() {
                return false;
            }
            let file_size = meta.len();

            if !self.log_initialized {
                let start = file_size.saturating_sub(RESYNC_BYTES);
                let (lines, next_offset) = read_lines_from(log_path, start, start > 0);
                self.game.enter_main_menu();
                for line in &lines {
                    process_line(line, &mut self.game);
                }
                self.log_offset = next_offset.max(file_size);
                self.last_log_activity = Instant::now();
                self.log_initialized = true;
                return true;
            }

            if file_size < self.log_offset {
                self.game.reset();
                self.log_initialized = false;
                self.log_offset = 0;
                return true;
            }

            if file_size > self.log_offset {
                let (lines, next_offset) = read_lines_from(log_path, self.log_offset, false);
                for line in &lines {
                    process_line(line, &mut self.game);
                }
                self.log_offset = next_offset;
                self.last_log_activity = Instant::now();
                return true;
            }

            let in_active_match =
                matches!(self.game.phase, GamePhase::InMatch | GamePhase::MatchIntro);
            if in_active_match
                && self.last_log_activity.elapsed() > Duration::from_secs(MATCH_STALE_SECS)
            {
                self.game.reset();
                self.log_initialized = false;
                self.log_offset = 0;
                self.last_log_activity = Instant::now();
            }
            true
        }

        /// Worker body: fetch or return cached hero metadata for the active hero key.
        fn resolve_hero_asset(&mut self, config: &DiscordRpcSettings) -> Option<&HeroAsset> {
            if !config.show_hero_image || !self.game.phase.shows_hero() {
                return None;
            }
            let key = self.game.hero_key.as_deref()?;
            if !self.hero_cache.contains_key(key) {
                let fetched = fetch_hero_asset(key).unwrap_or_else(|_| HeroAsset::fallback(key));
                self.hero_cache.insert(key.to_owned(), fetched);
            }
            self.hero_cache.get(key)
        }

        /// Worker body: build and push the latest Discord activity when state or settings changed.
        fn sync_discord(
            &mut self,
            config: &RpcConfig,
            log_present: bool,
            force: bool,
            on_status: &dyn Fn(RpcStatus),
        ) {
            if !log_present || self.game.phase == GamePhase::NotRunning {
                self.emit_status(RpcStatus::WaitingForLog, on_status);
                return;
            }

            let timer_bucket = if config.settings.show_match_timer {
                self.game
                    .match_elapsed()
                    .map(|d| d.as_secs() / TIMER_REFRESH_SECS)
            } else {
                None
            };

            let hero_asset = self.resolve_hero_asset(&config.settings).cloned();
            let account_id = config.resolve_account_id(self.game.local_account_id);
            let activity = build_activity(
                &self.game,
                hero_asset.as_ref(),
                &config.settings,
                self.session_start_epoch,
                account_id,
            );
            let summary = summary_line(&activity);

            let needs_push = force
                || self.last_sent_activity.as_ref() != Some(&activity)
                || self.last_timer_bucket != timer_bucket;

            if self.client.is_none() {
                if Instant::now() < self.next_discord_attempt {
                    self.emit_status(RpcStatus::ConnectingDiscord { summary }, on_status);
                    return;
                }
                if let Ok(ipc) = DiscordIpc::connect(DEFAULT_DISCORD_APP_ID) {
                    self.client = Some(ipc);
                    self.last_sent_activity = None;
                } else {
                    self.next_discord_attempt = Instant::now() + DISCORD_RETRY_INTERVAL;
                    self.emit_status(RpcStatus::ConnectingDiscord { summary }, on_status);
                    return;
                }
            }

            if !needs_push && self.last_sent_activity.is_some() {
                self.emit_status(RpcStatus::Connected { summary }, on_status);
                return;
            }

            if let Some(client) = self.client.as_mut() {
                if client.set_activity(&activity).is_ok() {
                    self.last_sent_activity = Some(activity);
                    self.last_timer_bucket = timer_bucket;
                    self.emit_status(RpcStatus::Connected { summary }, on_status);
                } else {
                    self.client = None;
                    self.last_sent_activity = None;
                    self.next_discord_attempt = Instant::now() + DISCORD_RETRY_INTERVAL;
                    self.emit_status(RpcStatus::ConnectingDiscord { summary }, on_status);
                }
            }
        }

        /// Worker body: clear Discord presence and close the IPC socket cleanly.
        fn clear_and_close(&mut self) {
            if let Some(mut client) = self.client.take() {
                let _ = client.clear_activity();
                client.close();
            }
            self.last_sent_activity = None;
            self.hero_cache.clear();
        }
    }

    /// Worker body: single Condvar-parked in-app RPC loop active only while Deadlock runs.
    pub(super) fn run_in_app_worker(
        shared: &Arc<(Mutex<WorkerControl>, Condvar)>,
        on_status: &StatusSink,
    ) {
        let mut session = SessionState::new();
        let mut seen_generation = 0u64;

        loop {
            let (stop, config, log_path, generation) = {
                let (lock, _) = shared.as_ref();
                let ctrl = lock.lock().unwrap_or_else(PoisonError::into_inner);
                (
                    ctrl.stop,
                    ctrl.config.clone(),
                    ctrl.console_log.clone(),
                    ctrl.generation,
                )
            };
            if stop || !config.settings.enabled {
                break;
            }

            let force = generation != seen_generation;
            seen_generation = generation;

            let log_present = session.poll_log(&log_path);
            session.sync_discord(&config, log_present, force, on_status.as_ref());

            let (lock, cvar) = shared.as_ref();
            let ctrl = lock.lock().unwrap_or_else(PoisonError::into_inner);
            if ctrl.stop || ctrl.generation != seen_generation {
                continue;
            }
            let _ = cvar.wait_timeout(ctrl, LOG_POLL_INTERVAL);
        }

        session.clear_and_close();
    }

    /// Worker body: load persisted Shiv settings and Steam identity for headless CLI modes.
    fn load_headless_context() -> Result<(PathBuf, PathBuf, RpcConfig), String> {
        let app = core_settings::load();
        set_game_root_override(app.game_path_override.as_deref().map(PathBuf::from));
        let paths = locate_game().map_err(|e| e.to_string())?;
        let detected = discover_accounts().first().map(|a| a.account_id);
        let override_id = app
            .tracker
            .player_id_override
            .as_deref()
            .and_then(shiv_core::steam_user::parse_account_id);
        let mut rpc_settings = app.discord_rpc;
        rpc_settings.enabled = true;
        Ok((
            paths.root.clone(),
            paths.console_log(),
            RpcConfig {
                settings: rpc_settings,
                account_id_override: override_id,
                detected_account_id: detected,
            },
        ))
    }

    /// Worker body: run Discord Rich Presence headlessly without initializing the GUI window.
    /// Waits for Deadlock if not running yet, then exits cleanly after the game closes.
    #[must_use]
    pub fn run_headless() -> i32 {
        let (game_root, log_path, config) = match load_headless_context() {
            Ok(ctx) => ctx,
            Err(err) => {
                eprintln!("shiv --rpc: {err}");
                return 1;
            }
        };

        let gate = (Mutex::new(false), Condvar::new());
        let mut session = SessionState::new();
        let mut saw_game_running = false;
        let noop = |_: RpcStatus| {};

        loop {
            let running = running_at(&game_root);
            if running {
                saw_game_running = true;
                let log_present = session.poll_log(&log_path);
                session.sync_discord(&config, log_present, false, &noop);
            } else if saw_game_running {
                break;
            }

            let wait = if running {
                LOG_POLL_INTERVAL
            } else {
                HEADLESS_WAIT_INTERVAL
            };
            let guard = gate.0.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = gate.1.wait_timeout(guard, wait);
        }

        session.clear_and_close();
        0
    }

    /// Worker body: launch Steam's `%command%` with `-condebug` appended and run Discord Rich
    /// Presence headlessly until the launched game process exits.
    #[must_use]
    pub fn run_launch_with_command(cmd: &[String]) -> i32 {
        let Some((program, args)) = cmd.split_first() else {
            eprintln!(
                "shiv: --launch-with-command requires a command after `--` (e.g. -- %command%)"
            );
            return 2;
        };

        let mut command = Command::new(program);
        command.args(args);
        if !args.iter().any(|a| a.eq_ignore_ascii_case("-condebug")) {
            command.arg("-condebug");
        }

        let mut child: Child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                eprintln!("shiv: failed to launch `{program}`: {err}");
                return 1;
            }
        };

        let context = load_headless_context().ok();
        let gate = (Mutex::new(false), Condvar::new());
        let mut session = SessionState::new();
        let noop = |_: RpcStatus| {};

        let exit_code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code().unwrap_or(0),
                Ok(None) => {}
                Err(_) => break 1,
            }

            if let Some((_, ref log_path, ref config)) = context {
                let log_present = session.poll_log(log_path);
                session.sync_discord(config, log_present, false, &noop);
            }

            let guard = gate.0.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = gate.1.wait_timeout(guard, LOG_POLL_INTERVAL);
        };

        session.clear_and_close();
        exit_code
    }
} // mod native_impl

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn disabled_or_idle_controller_spawns_no_worker_and_reports_status() {
        let mut ctrl = RpcController::new();
        let statuses = Arc::new(StdMutex::new(Vec::new()));
        let sink_ref = Arc::clone(&statuses);
        let sink: StatusSink = Arc::new(move |st| {
            sink_ref.lock().unwrap().push(st);
        });

        let cfg = RpcConfig {
            settings: DiscordRpcSettings::default(),
            account_id_override: None,
            detected_account_id: None,
        };
        ctrl.sync(
            true,
            Some(PathBuf::from("/tmp/none")),
            cfg,
            Arc::clone(&sink),
        );
        assert!(ctrl.active.is_none());

        let enabled_cfg = RpcConfig {
            settings: DiscordRpcSettings {
                enabled: true,
                ..DiscordRpcSettings::default()
            },
            account_id_override: None,
            detected_account_id: None,
        };
        ctrl.sync(false, Some(PathBuf::from("/tmp/none")), enabled_cfg, sink);
        assert!(ctrl.active.is_none());

        let recorded = statuses.lock().unwrap();
        assert_eq!(*recorded, vec![RpcStatus::Disabled, RpcStatus::Idle]);
    }

    #[test]
    fn account_id_resolution_prefers_override_then_log_then_detected() {
        let cfg = RpcConfig {
            settings: DiscordRpcSettings::default(),
            account_id_override: Some(10),
            detected_account_id: Some(30),
        };
        assert_eq!(cfg.resolve_account_id(Some(20)), Some(10));

        let no_override = RpcConfig {
            settings: DiscordRpcSettings::default(),
            account_id_override: None,
            detected_account_id: Some(30),
        };
        assert_eq!(no_override.resolve_account_id(Some(20)), Some(20));
        assert_eq!(no_override.resolve_account_id(None), Some(30));
    }
}
