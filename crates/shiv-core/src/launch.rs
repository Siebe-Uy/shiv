//! Start Deadlock through Steam by opening its `steam://run` URI.
//!
//! The URI matches the old manager's `steam_manager.rs`. The opener comes from
//! the platform module and receives the URI as a single argument (no shell).
//!
//! Steam, not Shiv, starts the game: the only process Shiv owns is the opener
//! (`xdg-open` and friends). Cancelling stops the opener if it is still
//! running, which cannot take back a request Steam already received.

use std::io;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::game::GamePaths;
use crate::platform;

/// `steam://run/<appid>//`: start Deadlock (app 1422450) with no extra arguments.
pub const STEAM_URI: &str = "steam://run/1422450//";
/// `steam://run/<appid>//-condebug`: start Deadlock with `-condebug` so `console.log` is written.
pub const STEAM_URI_CONDEBUG: &str = "steam://run/1422450//-condebug";

/// How long to wait for the opener to report. Openers that hand the URI over
/// exit at once; one that runs the handler in the foreground (Steam itself,
/// when it was not running) can stay up for the whole session, so after this
/// long it is taken to have succeeded and is reaped in the background.
const OPENER_WAIT: Duration = Duration::from_secs(10);
const OPENER_POLL: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub struct LaunchSpawnError {
    pub program: String,
    pub source: io::Error,
}

#[derive(Debug)]
pub struct LaunchOpenerError {
    pub program: String,
    pub status: String,
}

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("Deadlock was not found at {0}")]
    GameMissing(PathBuf),
    #[error("could not run {}: {}", .0.program, .0.source)]
    Spawn(Box<LaunchSpawnError>),
    #[error("{} could not open the Steam link ({}); is Steam installed?", .0.program, .0.status)]
    OpenerFailed(Box<LaunchOpenerError>),
    #[error("the launch was cancelled")]
    Cancelled,
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<LaunchError>() <= 32);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<LaunchError>() <= 40);

impl LaunchError {
    #[cold]
    #[inline(never)]
    fn spawn(program: String, source: io::Error) -> Self {
        Self::Spawn(Box::new(LaunchSpawnError { program, source }))
    }

    #[cold]
    #[inline(never)]
    fn opener_failed(program: String, status: String) -> Self {
        Self::OpenerFailed(Box::new(LaunchOpenerError { program, status }))
    }
}

/// What the opener did within [`OPENER_WAIT`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenerOutcome {
    Exited(ExitStatus),
    /// Still running when the wait ended (handed off, reaped in the background).
    StillRunning,
    /// Cancelled while the opener ran: it was terminated and reaped.
    Cancelled,
}

/// The opener command for [`STEAM_URI`], not yet spawned.
#[must_use]
pub fn command() -> Command {
    command_with_condebug(false)
}

/// The opener command for Deadlock, optionally passing `-condebug` through Steam.
#[must_use]
pub fn command_with_condebug(condebug: bool) -> Command {
    let (program, args) = platform::uri_opener();
    let uri = if condebug {
        STEAM_URI_CONDEBUG
    } else {
        STEAM_URI
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .arg(uri)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// Open the Steam URI for Deadlock and report whether the opener accepted it.
/// Blocks for up to [`OPENER_WAIT`]; call it from a worker thread.
///
/// # Errors
///
/// As [`launch_with`]; this variant never returns [`LaunchError::Cancelled`].
pub fn launch(paths: &GamePaths) -> Result<(), LaunchError> {
    launch_cancellable(paths, &AtomicBool::new(false))
}

/// [`launch`] that stops early when `cancel` is set, terminating the opener
/// if it still runs ([`LaunchError::Cancelled`]).
///
/// # Errors
///
/// As [`launch_with`], plus [`LaunchError::Cancelled`] once the flag is seen.
pub fn launch_cancellable(paths: &GamePaths, cancel: &AtomicBool) -> Result<(), LaunchError> {
    launch_cancellable_with_condebug(paths, false, cancel)
}

/// [`launch_cancellable`] that passes `-condebug` when `condebug` is set.
///
/// # Errors
///
/// As [`launch_with`], plus [`LaunchError::Cancelled`] once the flag is seen.
pub fn launch_cancellable_with_condebug(
    paths: &GamePaths,
    condebug: bool,
    cancel: &AtomicBool,
) -> Result<(), LaunchError> {
    launch_with_command(paths, command_with_condebug(condebug), |cmd| {
        run_opener_cancellable(cmd, OPENER_WAIT, cancel)
    })
}

/// [`launch`] with an injectable runner, so tests never start Steam.
///
/// # Errors
///
/// [`LaunchError::GameMissing`] when the install folder is gone;
/// [`LaunchError::Spawn`] when the opener cannot be started;
/// [`LaunchError::OpenerFailed`] when it exits reporting failure;
/// [`LaunchError::Cancelled`] as the runner reports it.
pub fn launch_with(
    paths: &GamePaths,
    run: impl FnOnce(Command) -> io::Result<OpenerOutcome>,
) -> Result<(), LaunchError> {
    launch_with_command(paths, command(), run)
}

fn launch_with_command(
    paths: &GamePaths,
    cmd: Command,
    run: impl FnOnce(Command) -> io::Result<OpenerOutcome>,
) -> Result<(), LaunchError> {
    if !paths.root.is_dir() {
        return Err(LaunchError::GameMissing(paths.root.clone()));
    }
    let program = cmd.get_program().to_string_lossy().into_owned();
    match run(cmd) {
        Err(source) => Err(LaunchError::spawn(program, source)),
        Ok(OpenerOutcome::Cancelled) => Err(LaunchError::Cancelled),
        Ok(OpenerOutcome::Exited(status))
            if !status.success() && platform::opener_exit_status_is_meaningful() =>
        {
            Err(LaunchError::opener_failed(program, status.to_string()))
        }
        Ok(_) => Ok(()),
    }
}

/// Spawn `cmd` and wait up to `wait` for it to exit. A child still running
/// after that is reaped on a helper thread so it never lingers as a zombie.
///
/// # Errors
///
/// The io error from spawning `cmd`.
pub fn run_opener(cmd: Command, wait: Duration) -> io::Result<OpenerOutcome> {
    run_opener_cancellable(cmd, wait, &AtomicBool::new(false))
}

/// [`run_opener`] that terminates and reaps the opener when `cancel` is set.
/// Only the opener itself is stopped: a Steam client it started keeps running.
///
/// # Errors
///
/// The io error from spawning `cmd`; the outcome says whether it was
/// cancelled or how it exited.
pub fn run_opener_cancellable(
    mut cmd: Command,
    wait: Duration,
    cancel: &AtomicBool,
) -> io::Result<OpenerOutcome> {
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(OpenerOutcome::Exited(status));
        }
        if cancel.load(Ordering::Relaxed) {
            // Fails only if it exited meanwhile; wait() reaps it either way.
            let _ = child.kill();
            let _ = child.wait();
            return Ok(OpenerOutcome::Cancelled);
        }
        if start.elapsed() >= wait {
            let _ = std::thread::Builder::new()
                .name("shiv-launch-reaper".into())
                .spawn(move || {
                    let _ = child.wait();
                });
            return Ok(OpenerOutcome::StillRunning);
        }
        std::thread::sleep(OPENER_POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::cell::RefCell;

    fn game() -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        (dir, paths)
    }

    #[cfg(unix)]
    fn exit(code: i32) -> ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        ExitStatus::from_raw(code << 8)
    }

    #[test]
    fn command_passes_the_uri_as_one_argument() {
        let cmd = command();
        let (program, lead) = platform::uri_opener();
        assert_eq!(cmd.get_program(), program);
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.last().map(String::as_str), Some(STEAM_URI));
        assert_eq!(args.len(), lead.len() + 1);
        #[cfg(target_os = "linux")]
        assert_eq!(program, "xdg-open");

        let condebug_cmd = command_with_condebug(true);
        let condebug_args: Vec<_> = condebug_cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            condebug_args.last().map(String::as_str),
            Some(STEAM_URI_CONDEBUG)
        );
    }

    #[cfg(unix)]
    #[test]
    fn launch_hands_the_command_to_the_runner() {
        let (_dir, paths) = game();
        let seen = RefCell::new(None);
        launch_with(&paths, |cmd| {
            *seen.borrow_mut() = Some(cmd.get_program().to_owned());
            Ok(OpenerOutcome::Exited(exit(0)))
        })
        .unwrap();
        assert_eq!(seen.into_inner().unwrap(), platform::uri_opener().0);
    }

    #[cfg(unix)]
    #[test]
    fn opener_failure_is_reported() {
        let (_dir, paths) = game();
        let err = launch_with(&paths, |_| Ok(OpenerOutcome::Exited(exit(4)))).unwrap_err();
        assert!(matches!(err, LaunchError::OpenerFailed(_)), "{err}");
        assert!(err.to_string().contains("could not open the Steam link"));
        assert!(err.to_string().contains('4'), "{err}");
    }

    #[test]
    fn opener_still_running_counts_as_handed_off() {
        let (_dir, paths) = game();
        launch_with(&paths, |_| Ok(OpenerOutcome::StillRunning)).unwrap();
    }

    #[test]
    fn cancelled_opener_is_reported() {
        let (_dir, paths) = game();
        let err = launch_with(&paths, |_| Ok(OpenerOutcome::Cancelled)).unwrap_err();
        assert!(matches!(err, LaunchError::Cancelled), "{err}");
    }

    /// Cancel terminates an opener that is still running, promptly.
    #[cfg(unix)]
    #[test]
    fn run_opener_terminates_the_opener_on_cancel() {
        use std::sync::Arc;
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let setter = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            flag.store(true, Ordering::Relaxed);
        });
        let mut slow = Command::new("sleep");
        slow.arg("30");
        let start = Instant::now();
        let out = run_opener_cancellable(slow, Duration::from_secs(20), &cancel).unwrap();
        setter.join().unwrap();
        assert_eq!(out, OpenerOutcome::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn spawn_failure_is_reported() {
        let (_dir, paths) = game();
        let err =
            launch_with(&paths, |_| Err(io::Error::from(io::ErrorKind::NotFound))).unwrap_err();
        assert!(matches!(err, LaunchError::Spawn(_)), "{err}");
        assert!(err.to_string().starts_with("could not run "));
    }

    #[test]
    fn missing_game_is_refused_before_spawning() {
        let paths = GamePaths::from_root(PathBuf::from("/nonexistent/shiv/Deadlock"));
        let err = launch_with(&paths, |_| panic!("must not spawn")).unwrap_err();
        assert!(matches!(err, LaunchError::GameMissing(_)));
    }

    /// The real runner against harmless stand-ins for the opener.
    #[cfg(unix)]
    #[test]
    fn run_opener_reports_exit_status_and_hand_off() {
        let failed = run_opener(Command::new("false"), Duration::from_secs(10)).unwrap();
        assert!(matches!(failed, OpenerOutcome::Exited(s) if !s.success()));
        let ok = run_opener(Command::new("true"), Duration::from_secs(10)).unwrap();
        assert!(matches!(ok, OpenerOutcome::Exited(s) if s.success()));
        let mut slow = Command::new("sleep");
        slow.arg("2");
        let start = Instant::now();
        let running = run_opener(slow, Duration::from_millis(100)).unwrap();
        assert_eq!(running, OpenerOutcome::StillRunning);
        assert!(start.elapsed() < Duration::from_secs(2));
        let missing = run_opener(
            Command::new("/nonexistent/shiv-opener"),
            Duration::from_secs(1),
        );
        assert!(missing.is_err());
    }
}
