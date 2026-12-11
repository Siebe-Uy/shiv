//! Locating the Deadlock install and detecting a running game.

use std::path::{Path, PathBuf};

use steamlocate::SteamDir;

use crate::platform;

/// Steam app id of Deadlock.
const DEADLOCK_APP_ID: u32 = 1_422_450;

#[derive(Debug, thiserror::Error)]
pub enum GameError {
    #[error("Deadlock was not found in any Steam library")]
    NotFound,
    #[error("failed to read Steam libraries: {0}")]
    Steam(#[from] steamlocate::Error),
}

/// Key locations inside a Deadlock install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GamePaths {
    pub root: PathBuf,
    pub addons: PathBuf,
    pub gameinfo: PathBuf,
    pub autoexec: PathBuf,
}

impl GamePaths {
    /// Derive all paths from the install root (the `Deadlock` folder).
    #[must_use]
    pub fn from_root(root: PathBuf) -> Self {
        let citadel = root.join("game").join("citadel");
        Self {
            addons: citadel.join("addons"),
            gameinfo: citadel.join("gameinfo.gi"),
            autoexec: citadel.join("cfg").join("autoexec.cfg"),
            root,
        }
    }

    /// Path to Deadlock's console output file written when launched with `-condebug`.
    #[must_use]
    pub fn console_log(&self) -> PathBuf {
        self.root.join("game").join("citadel").join("console.log")
    }
}

/// Validate a user-selected Deadlock install folder (accepting `Deadlock`,
/// `Deadlock/game`, `Deadlock/game/citadel`, one subfolder inside `citadel`
/// such as `addons` or `cfg`, or the parent folder containing `Deadlock` such
/// as `steamapps/common`).
///
/// # Errors
///
/// Returns an actionable explanation when no `game/citadel/gameinfo.gi` exists
/// under the selected folder.
pub fn validate_root(path: &Path) -> Result<GamePaths, String> {
    let trimmed = path.to_string_lossy();
    let trimmed = trimmed.trim();
    if trimmed.is_empty() {
        return Err("Enter the Deadlock install folder path.".into());
    }
    let given = PathBuf::from(trimmed);
    let mut candidates = vec![given.clone()];
    if given
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("citadel"))
        && let Some(game_dir) = given.parent()
        && game_dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("game"))
        && let Some(root) = game_dir.parent()
    {
        candidates.push(root.to_path_buf());
    } else if given
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("game"))
        && let Some(root) = given.parent()
    {
        candidates.push(root.to_path_buf());
    } else if let Some(citadel_dir) = given.parent()
        && citadel_dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("citadel"))
        && let Some(game_dir) = citadel_dir.parent()
        && game_dir
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("game"))
        && let Some(root) = game_dir.parent()
    {
        candidates.push(root.to_path_buf());
    }
    candidates.push(given.join("Deadlock"));
    candidates.push(given.join("deadlock"));
    for root in candidates {
        let paths = GamePaths::from_root(root);
        if paths.gameinfo.is_file() {
            return Ok(paths);
        }
    }
    Err("Folder must contain game/citadel/gameinfo.gi.".into())
}

fn find_in(steam: &SteamDir) -> Result<Option<PathBuf>, GameError> {
    let Some((app, library)) = steam.find_app(DEADLOCK_APP_ID)? else {
        return Ok(None);
    };
    Ok(Some(library.resolve_app_dir(&app)))
}

/// Find Deadlock via steamlocate, falling back to well-known Steam directories.
///
/// # Errors
///
/// [`GameError::NotFound`] when no Steam library holds the game;
/// [`GameError::Steam`] when the Steam libraries themselves cannot be read.
pub fn locate() -> Result<GamePaths, GameError> {
    locate_with(
        || find_in(&SteamDir::locate()?),
        &platform::default_steam_dirs(),
    )
}

/// `primary` errors or finding nothing both fall through to `fallback_dirs`.
fn locate_with(
    primary: impl FnOnce() -> Result<Option<PathBuf>, GameError>,
    fallback_dirs: &[PathBuf],
) -> Result<GamePaths, GameError> {
    if let Ok(Some(root)) = primary() {
        return Ok(GamePaths::from_root(root));
    }
    for dir in fallback_dirs {
        if let Some(root) = locate_in_steam_dir(dir)? {
            return Ok(GamePaths::from_root(root));
        }
    }
    Err(GameError::NotFound)
}

fn locate_in_steam_dir(dir: &Path) -> Result<Option<PathBuf>, GameError> {
    if !dir.join("steamapps").is_dir() {
        return Ok(None);
    }
    match SteamDir::from_dir(dir) {
        Ok(steam) => find_in(&steam),
        Err(_) => Ok(None),
    }
}

/// True when any name is the Deadlock executable (native or Proton, case-insensitive).
pub fn any_deadlock_process<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    names
        .into_iter()
        .any(|n| n.eq_ignore_ascii_case("deadlock.exe") || n.eq_ignore_ascii_case("deadlock"))
}

/// Whether [`is_running`] can tell: false where process scanning is not
/// implemented, so `is_running` always says "not running" there.
#[must_use]
pub fn can_detect() -> bool {
    platform::CAN_SCAN_PROCESSES
}

/// True while a Deadlock process is running, on any install.
pub fn is_running() -> bool {
    let names = platform::process_names();
    any_deadlock_process(names.iter().map(String::as_str))
}

/// Return the PID of a matching game process (`deadlock`, `project8`, `citadel`)
/// belonging to `root`, short-circuiting the process scan on first match.
#[must_use]
pub fn running_pid_at(root: &Path) -> Option<u32> {
    let canon_root = std::fs::canonicalize(root).ok();
    platform::first_matching_process_pid(
        |view| process_is_this_install(view, root, canon_root.as_deref()),
        |names, argv0| {
            names.iter().any(|n| is_game_process_name(n)) || argv0.is_some_and(is_game_process_name)
        },
    )
}

/// True while a game process (`deadlock`, `project8`, `citadel`) is this
/// install. `root` is the Deadlock folder (`GamePaths::root`): the executable
/// path, `argv[0]` under Proton, or working directory has to start with it (or
/// its canonicalized target, e.g. when `~/.steam/steam` symlinks to
/// `~/.local/share/Steam`). A matching name whose executable path cannot be
/// read counts as this install.
#[must_use]
pub fn running_at(root: &Path) -> bool {
    running_pid_at(root).is_some()
}

/// [`locate`] then [`running_at`]. A machine with no install falls back to
/// [`is_running`], which has no path to compare.
#[must_use]
pub fn running_here() -> bool {
    match locate() {
        Ok(paths) => running_at(&paths.root),
        Err(_) => is_running(),
    }
}

#[cfg(test)]
pub(crate) fn running_among(views: &[platform::ProcessView], root: &Path) -> bool {
    running_among_with_canonical(views, root, None)
}

#[cfg(test)]
fn running_among_with_canonical(
    views: &[platform::ProcessView],
    root: &Path,
    canon_root: Option<&Path>,
) -> bool {
    views
        .iter()
        .any(|view| process_is_this_install(view, root, canon_root))
}

fn process_is_this_install(
    view: &platform::ProcessView,
    root: &Path,
    canon_root: Option<&Path>,
) -> bool {
    let named = view.names.iter().any(|n| is_game_process_name(n))
        || view.argv0.as_deref().is_some_and(is_game_process_name);
    if !named {
        return false;
    }
    if view.exe_unreadable {
        return true;
    }
    let matches_any_root =
        |raw: &str| under_text(raw, root) || canon_root.is_some_and(|canon| under_text(raw, canon));
    if view
        .exe
        .as_ref()
        .is_some_and(|exe| matches_any_root(&exe.to_string_lossy()))
    {
        return true;
    }
    if view.argv0.as_deref().is_some_and(matches_any_root) {
        return true;
    }
    if view
        .cwd
        .as_ref()
        .is_some_and(|cwd| matches_any_root(&cwd.to_string_lossy()))
    {
        return true;
    }
    let exe_is_game_binary = view
        .exe
        .as_ref()
        .and_then(|exe| exe.file_name())
        .and_then(|name| name.to_str())
        .is_some_and(is_game_process_name);
    // Proton/Wine wrappers may report only a bare argv0 (`deadlock.exe`); count
    // those unless an anchored path proves they belong to another install.
    !exe_is_game_binary
        && view.cwd.is_none()
        && !view.argv0.as_deref().is_some_and(is_absolute_host_path)
}

fn is_absolute_host_path(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    raw.starts_with('/')
        || matches!(
            bytes,
            [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic()
        )
}

fn is_game_process_name(name: &str) -> bool {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let lower = base.to_ascii_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    matches!(stem, "deadlock" | "project8" | "citadel")
}

fn under_text(path: &str, root: &Path) -> bool {
    let path = canon_path(path);
    let root = canon_path(&root.to_string_lossy());
    if root.is_empty() {
        return false;
    }
    path == root || path.starts_with(&(root + "/"))
}

fn canon_path(raw: &str) -> String {
    let slashed = raw.replace('\\', "/");
    let without_drive = match slashed.as_bytes() {
        [_, b':', b'/', ..] => &slashed[2..],
        _ => slashed.as_str(),
    };
    let host_stripped = if let Some(rest) = without_drive.strip_prefix("/run/host")
        && (rest.is_empty() || rest.starts_with('/'))
    {
        rest
    } else {
        without_drive
    };
    host_stripped.trim_end_matches('/').to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_deadlock_names() {
        assert!(any_deadlock_process(["bash", "deadlock.exe"].into_iter()));
        assert!(any_deadlock_process(["Deadlock.EXE"].into_iter()));
        assert!(!any_deadlock_process(
            ["python3", "deadlock-mod-manager"].into_iter()
        ));
        assert!(!any_deadlock_process(std::iter::empty()));
    }

    #[test]
    fn locate_falls_through_when_primary_errors() {
        let err = locate_with(|| Err(GameError::NotFound), &[]);
        assert!(matches!(err, Err(GameError::NotFound)));
        let ok = locate_with(|| Ok(Some(PathBuf::from("/g/Deadlock"))), &[]).unwrap();
        assert_eq!(ok.root, PathBuf::from("/g/Deadlock"));
        // A missing fallback dir is skipped, not fatal.
        let none = locate_with(
            || Err(GameError::NotFound),
            &[PathBuf::from("/nonexistent")],
        );
        assert!(matches!(none, Err(GameError::NotFound)));
    }

    #[test]
    fn detection_is_available_only_where_processes_are_scanned() {
        assert_eq!(can_detect(), cfg!(target_os = "linux"));
    }

    #[test]
    fn a_game_under_another_install_does_not_block_this_one() {
        let here = PathBuf::from("/g/Deadlock");
        let other = PathBuf::from("/other/Deadlock");
        let view = |name: &str, exe: Option<&str>, argv0: Option<&str>| platform::ProcessView {
            names: vec![name.into()],
            exe: exe.map(PathBuf::from),
            exe_unreadable: exe.is_none(),
            argv0: argv0.map(str::to_owned),
            cwd: None,
        };
        assert!(running_among(
            &[view(
                "deadlock",
                Some("/g/Deadlock/game/bin/linuxsteamrt64/deadlock"),
                None
            )],
            &here
        ));
        assert!(!running_among(
            &[view(
                "deadlock.exe",
                Some("/other/Deadlock/game/bin/win64/deadlock.exe"),
                None
            )],
            &here
        ));
        assert!(running_among(&[view("project8", None, None)], &here));
        assert!(running_among(
            &[view(
                "wine",
                Some("/usr/lib/pressure-vessel/bin/wine-preloader"),
                Some("Z:\\g\\Deadlock\\game\\bin\\win64\\citadel.exe")
            )],
            &here
        ));
        assert!(!running_among(
            &[view(
                "citadel",
                Some("/usr/bin/wine"),
                Some("Z:\\other\\Deadlock\\game\\bin\\win64\\citadel.exe")
            )],
            &here
        ));
        assert!(!running_among(&[view("python3", None, None)], &other));
    }

    #[test]
    fn proton_cwd_flatpak_host_prefix_and_bare_argv0_are_matched() {
        let here = PathBuf::from("/home/u/.local/share/Steam/steamapps/common/Deadlock");
        let mut with_cwd = platform::ProcessView {
            names: vec!["deadlock.exe".into()],
            exe: Some(PathBuf::from("/usr/bin/wine64-preloader")),
            exe_unreadable: false,
            argv0: Some("C:\\Program Files\\Deadlock\\deadlock.exe".into()),
            cwd: Some(here.join("game/bin/win64")),
        };
        assert!(running_among(&[with_cwd.clone()], &here));

        with_cwd.cwd = Some(PathBuf::from("/other/Deadlock/game/bin/win64"));
        assert!(!running_among(&[with_cwd], &here));

        let flatpak_view = platform::ProcessView {
            names: vec!["deadlock.exe".into()],
            exe: Some(PathBuf::from("/usr/bin/wine64-preloader")),
            exe_unreadable: false,
            argv0: Some(
                "Z:\\run\\host\\home\\u\\.local\\share\\Steam\\steamapps\\common\\Deadlock\\game\\bin\\win64\\deadlock.exe".into(),
            ),
            cwd: None,
        };
        assert!(running_among(&[flatpak_view], &here));

        let bare_proton_view = platform::ProcessView {
            names: vec!["deadlock.exe".into()],
            exe: Some(PathBuf::from("/usr/bin/wine64-preloader")),
            exe_unreadable: false,
            argv0: Some("deadlock.exe".into()),
            cwd: None,
        };
        assert!(running_among(&[bare_proton_view], &here));
    }

    #[cfg(unix)]
    #[test]
    fn running_at_matches_symlinked_steam_root() {
        let dir = tempfile::tempdir().unwrap();
        let real_root = dir
            .path()
            .join("local/share/Steam/steamapps/common/Deadlock");
        std::fs::create_dir_all(&real_root).unwrap();
        let symlink_steam = dir.path().join("dot-steam");
        std::os::unix::fs::symlink(dir.path().join("local/share/Steam"), &symlink_steam).unwrap();
        let link_root = symlink_steam.join("steamapps/common/Deadlock");
        let canon = std::fs::canonicalize(&link_root).unwrap();

        let argv0 = format!("Z:{}\\game\\bin\\win64\\deadlock.exe", real_root.display());
        let proton_view = platform::ProcessView {
            names: vec!["deadlock.exe".into()],
            exe: Some(PathBuf::from("/usr/bin/wine64-preloader")),
            exe_unreadable: false,
            argv0: Some(argv0),
            cwd: None,
        };
        assert!(running_among_with_canonical(
            &[proton_view],
            &link_root,
            Some(&canon)
        ));
    }

    #[test]
    fn paths_derive_from_root() {
        let p = GamePaths::from_root(PathBuf::from("/g/Deadlock"));
        assert_eq!(p.addons, PathBuf::from("/g/Deadlock/game/citadel/addons"));
        assert_eq!(
            p.gameinfo,
            PathBuf::from("/g/Deadlock/game/citadel/gameinfo.gi")
        );
    }

    #[test]
    fn validate_root_normalizes_root_game_or_citadel_and_rejects_invalid() {
        let dir = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        let root = dir.path().join("Deadlock");
        let citadel = root.join("game").join("citadel");
        let addons = citadel.join("addons");
        let cfg = citadel.join("cfg");
        std::fs::create_dir_all(&addons).unwrap();
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::write(citadel.join("gameinfo.gi"), "\"GameInfo\" {}\n").unwrap();

        assert_eq!(validate_root(&root).unwrap().root, root);
        assert_eq!(validate_root(&root.join("game")).unwrap().root, root);
        assert_eq!(validate_root(&citadel).unwrap().root, root);
        assert_eq!(validate_root(&addons).unwrap().root, root);
        assert_eq!(validate_root(&cfg).unwrap().root, root);
        assert_eq!(validate_root(dir.path()).unwrap().root, root);
        assert!(validate_root(Path::new("")).is_err());
        assert!(validate_root(empty.path()).is_err());
    }
}
