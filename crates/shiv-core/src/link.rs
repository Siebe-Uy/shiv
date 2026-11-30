//! Open a web page (a mod's `GameBanana` page) in the user's browser.
//!
//! Only `https://` links are opened: the URL comes from the mod catalog, and a
//! `file:`, `steam:` or custom-scheme link handed to the system opener could
//! start other programs. The opener receives the URL as a single argument
//! (no shell), as for the Steam launch.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::launch::{self, OpenerOutcome};
use crate::platform;

/// How long to wait for the opener before treating the link as handed over.
const OPENER_WAIT: Duration = Duration::from_secs(10);
/// Longest link accepted.
const MAX_LEN: usize = 2048;

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error("only https links are opened")]
    NotHttps,
    #[error("not an existing folder: {0}")]
    NotDirectory(PathBuf),
    #[error("could not run {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: io::Error,
    },
    #[error("{program} could not open the link ({status})")]
    OpenerFailed { program: String, status: String },
}

/// True for an `https://` URL with a host and no whitespace or control
/// characters (nothing an opener could read as a second argument or option).
#[must_use]
pub fn is_web_link(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    url.len() <= MAX_LEN
        && !host.is_empty()
        && !host.starts_with('-')
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The opener command for `url`, not yet spawned.
#[must_use]
pub fn command(url: &str) -> Command {
    let (program, args) = platform::uri_opener();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}

/// Open `url` in the browser. Blocks for up to 10 s; call it from a worker.
///
/// # Errors
///
/// As [`open_web_link_with`].
pub fn open_web_link(url: &str) -> Result<(), LinkError> {
    open_web_link_with(url, |cmd| launch::run_opener(cmd, OPENER_WAIT))
}

/// [`open_web_link`] with an injectable runner, so tests open nothing.
///
/// # Errors
///
/// [`LinkError::NotHttps`] for a non-https URL; [`LinkError::Spawn`] when
/// the opener cannot be started; [`LinkError::OpenerFailed`] when it exits
/// reporting failure.
pub fn open_web_link_with(
    url: &str,
    run: impl FnOnce(Command) -> io::Result<OpenerOutcome>,
) -> Result<(), LinkError> {
    if !is_web_link(url) {
        return Err(LinkError::NotHttps);
    }
    let cmd = command(url);
    run_opener_cmd(cmd, run)
}

/// Open an existing absolute folder `path` in the OS file manager. Blocks for
/// up to 10 s; call it from a worker.
///
/// # Errors
///
/// As [`open_folder_with`].
pub fn open_folder(path: &Path) -> Result<(), LinkError> {
    open_folder_with(path, |cmd| launch::run_opener(cmd, OPENER_WAIT))
}

/// [`open_folder`] with an injectable runner, so tests open nothing.
///
/// # Errors
///
/// [`LinkError::NotDirectory`] when `path` is relative, missing, or not a
/// directory; [`LinkError::Spawn`] when the opener cannot be started;
/// [`LinkError::OpenerFailed`] when it exits reporting failure.
pub fn open_folder_with(
    path: &Path,
    run: impl FnOnce(Command) -> io::Result<OpenerOutcome>,
) -> Result<(), LinkError> {
    if !path.is_absolute() {
        return Err(LinkError::NotDirectory(path.to_path_buf()));
    }
    let Ok(meta) = std::fs::metadata(path) else {
        return Err(LinkError::NotDirectory(path.to_path_buf()));
    };
    if !meta.is_dir() {
        return Err(LinkError::NotDirectory(path.to_path_buf()));
    }
    let canonical =
        std::fs::canonicalize(path).map_err(|_| LinkError::NotDirectory(path.to_path_buf()))?;
    let (program, args) = platform::uri_opener();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .arg(&canonical)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    run_opener_cmd(cmd, run)
}

fn run_opener_cmd(
    cmd: Command,
    run: impl FnOnce(Command) -> io::Result<OpenerOutcome>,
) -> Result<(), LinkError> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    match run(cmd) {
        Err(source) => Err(LinkError::Spawn { program, source }),
        Ok(OpenerOutcome::Exited(status))
            if !status.success() && platform::opener_exit_status_is_meaningful() =>
        {
            Err(LinkError::OpenerFailed {
                program,
                status: status.to_string(),
            })
        }
        Ok(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_links_are_web_links() {
        assert!(is_web_link("https://gamebanana.com/mods/738243"));
        assert!(is_web_link("https://gamebanana.com/sounds/95493?x=1#top"));
        for bad in [
            "http://gamebanana.com/mods/1",
            "file:///etc/passwd",
            "steam://run/1422450//",
            "javascript:alert(1)",
            "https://",
            "https:///path",
            "https://-oProxyCommand=x/",
            "https://x.test/a b",
            "https://x.test/a\nb",
            " https://x.test/",
            "HTTPS//x",
            "",
        ] {
            assert!(!is_web_link(bad), "{bad:?}");
        }
        assert!(!is_web_link(&format!(
            "https://x.test/{}",
            "a".repeat(MAX_LEN)
        )));
    }

    #[test]
    fn opens_with_the_url_as_one_argument_and_refuses_others() {
        let mut seen = None;
        open_web_link_with("https://gamebanana.com/mods/1", |cmd| {
            seen = Some(
                cmd.get_args()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            );
            Ok(OpenerOutcome::StillRunning)
        })
        .expect("opened");
        let args = seen.expect("runner called");
        assert_eq!(
            args.last().map(String::as_str),
            Some("https://gamebanana.com/mods/1")
        );

        let mut called = false;
        let refused = open_web_link_with("file:///etc/passwd", |_| {
            called = true;
            Ok(OpenerOutcome::StillRunning)
        });
        assert!(matches!(refused, Err(LinkError::NotHttps)));
        assert!(!called);

        let spawn = open_web_link_with("https://x.test/", |_| {
            Err(io::Error::new(io::ErrorKind::NotFound, "missing"))
        });
        assert!(matches!(spawn, Err(LinkError::Spawn { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn opener_failure_is_reported() {
        use std::os::unix::process::ExitStatusExt;
        let failed = open_web_link_with("https://x.test/", |_| {
            Ok(OpenerOutcome::Exited(std::process::ExitStatus::from_raw(
                3 << 8,
            )))
        });
        assert!(matches!(failed, Err(LinkError::OpenerFailed { .. })));
    }

    #[test]
    fn open_folder_validates_existing_absolute_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("mod.vpk");
        std::fs::write(&file, b"x").expect("write");

        assert!(matches!(
            open_folder_with(Path::new("relative/dir"), |_| panic!("must not run")),
            Err(LinkError::NotDirectory(_))
        ));
        assert!(matches!(
            open_folder_with(&dir.path().join("missing"), |_| panic!("must not run")),
            Err(LinkError::NotDirectory(_))
        ));
        assert!(matches!(
            open_folder_with(&file, |_| panic!("must not run")),
            Err(LinkError::NotDirectory(_))
        ));

        let mut seen = None;
        open_folder_with(dir.path(), |cmd| {
            seen = Some(
                cmd.get_args()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            );
            Ok(OpenerOutcome::StillRunning)
        })
        .expect("opened dir");
        let args = seen.expect("runner called");
        let canon = std::fs::canonicalize(dir.path()).expect("canon");
        assert_eq!(
            args.last().map(String::as_str),
            Some(canon.to_string_lossy().as_ref())
        );
    }
}
