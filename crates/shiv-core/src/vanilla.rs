//! Launch Deadlock without mods by taking the mod mounts out of `gameinfo.gi`
//! for one session.
//!
//! Mods load because `gameinfo.gi` mounts `citadel/addons` (and Shiv's own
//! `citadel/shiv_repair` overlay) as search paths. [`enable`] saves the
//! original next to it and writes a copy without those two lines;
//! [`restore`] puts the original back. Restoring is idempotent and safe to
//! call at any time, so Shiv also calls it at startup in case a session ended
//! without it (a crash, a power cut).

use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::game::GamePaths;

/// Whether one `gameinfo.gi` line mounts mods: the `Game` keyword, blanks,
/// then `citadel/addons`, `citadel/addons1`..=`citadel/addons10`,
/// `citadel/grimoire`, or `citadel/shiv_repair`, optionally quoted, with
/// forward/backslashes, trailing slash, or `//` comment.
fn is_mod_mount(line: &str) -> bool {
    let Some(rest) = mount_path_of(line) else {
        return false;
    };
    if rest.eq_ignore_ascii_case("addons")
        || rest.eq_ignore_ascii_case("shiv_repair")
        || rest.eq_ignore_ascii_case("grimoire")
    {
        return true;
    }
    rest.strip_prefix("addons")
        .or_else(|| rest.strip_prefix("ADDONS"))
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (1..=crate::addons::MAX_SHARDS).contains(&n))
}

/// The search path a `gameinfo.gi` line mounts: the segment after the
/// `Game` keyword, without quotes, trailing slash, or `//` comment. `None`
/// for lines with no path to mount.
fn mount_path_of(line: &str) -> Option<Cow<'_, str>> {
    let trimmed = line.trim_start();
    let rest = if let Some(quoted) = trimmed.strip_prefix('"') {
        let head = quoted.get(..4)?;
        if !head.eq_ignore_ascii_case("Game") || !quoted.get(4..)?.starts_with('"') {
            return None;
        }
        quoted[5..].trim_start()
    } else {
        after_keyword(trimmed, "Game")?.trim_start()
    };
    let path = before_comment(rest).trim_end();
    let path = if let Some(inner) = path.strip_prefix('"') {
        let end = inner.find('"')?;
        &inner[..end]
    } else {
        path.split_whitespace().next()?
    };
    let norm = crate::health::normalize_search_path(path);
    let (root, _) = norm.split_once('/')?;
    if !root.eq_ignore_ascii_case("citadel") {
        return None;
    }
    let tail_start = root.len() + 1;
    match norm {
        Cow::Borrowed(s) => Some(Cow::Borrowed(&s[tail_start..])),
        Cow::Owned(s) => Some(Cow::Owned(s[tail_start..].to_owned())),
    }
}

/// The part of `text` before its `//` comment, or all of it.
fn before_comment(text: &str) -> &str {
    match text.find("//") {
        Some(at) => &text[..at],
        None => text,
    }
}

/// `Some(rest)` when `line` starts with `keyword` (case-insensitive)
/// followed by at least one blank, else `None`.
fn after_keyword<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let head = line.get(..keyword.len())?;
    head.eq_ignore_ascii_case(keyword)
        .then_some(&line[keyword.len()..])
        .filter(|rest| rest.starts_with(char::is_whitespace))
}

/// Where the original `gameinfo.gi` is kept while mods are off.
#[must_use]
pub fn backup_path(paths: &GamePaths) -> PathBuf {
    let mut name = paths.gameinfo.as_os_str().to_owned();
    name.push(".shiv-vanilla");
    PathBuf::from(name)
}

/// Whether a vanilla session is in progress (its backup exists).
#[must_use]
pub fn is_active(paths: &GamePaths) -> bool {
    backup_path(paths).is_file()
}

/// `text` without the mod mounts, line endings kept. `None` when it had none
/// (mods were not mounted, so there is nothing to turn off).
fn without_mounts(text: &str) -> Option<String> {
    let mut found = false;
    let out: String = text
        .split_inclusive('\n')
        .filter(|line| {
            let hit = is_mod_mount(line);
            found |= hit;
            !hit
        })
        .collect();
    found.then_some(out)
}

/// Write the vanilla `gameinfo.gi`, keeping the original in [`backup_path`].
/// Does nothing when a session is already active.
///
/// # Errors
///
/// The io error from reading or writing `gameinfo` or its backup; a failed
/// replacement removes the backup again.
pub fn enable(paths: &GamePaths) -> io::Result<()> {
    let _guard = crate::perf::lock_gameinfo();
    if is_active(paths) {
        return Ok(());
    }
    let original = fs::read_to_string(&paths.gameinfo)?;
    let Some(vanilla) = without_mounts(&original) else {
        return Ok(());
    };
    let backup = backup_path(paths);
    fs::write(&backup, &original)?;
    if let Err(e) = write_replace(&paths.gameinfo, &vanilla) {
        let _ = fs::remove_file(&backup);
        return Err(e);
    }
    Ok(())
}

/// Put the original `gameinfo.gi` back. If the file changed since [`enable`]
/// (a Steam update rewrote it), the newer file wins and the backup is dropped.
///
/// # Errors
///
/// The io error from reading the backup or writing the file back; a missing
/// backup succeeds.
pub fn restore(paths: &GamePaths) -> io::Result<()> {
    let _guard = crate::perf::lock_gameinfo();
    let backup = backup_path(paths);
    let original = match fs::read_to_string(&backup) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let current = fs::read_to_string(&paths.gameinfo).ok();
    if current.as_deref() == without_mounts(&original).as_deref() {
        write_replace(&paths.gameinfo, &original)?;
    }
    fs::remove_file(&backup)
}

/// Replace `path` through a temp file so a crash never leaves it half-written.
fn write_replace(path: &Path, text: &str) -> io::Result<()> {
    let permissions = fs::metadata(path).ok().map(|meta| meta.permissions());
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".shiv-tmp");
    let tmp = PathBuf::from(tmp);
    let written = (|| -> io::Result<()> {
        fs::write(&tmp, text)?;
        if let Some(permissions) = permissions {
            fs::set_permissions(&tmp, permissions)?;
        }
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GI: &str = "GameInfo\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame                citadel/dmm_localization_default\r\n\t\t\tGame                citadel/shiv_repair\r\n\t\t\tGame                citadel/addons\r\n\t\t\tMod                 citadel\r\n\t\t\tGame                citadel\r\n\t\t}\r\n\t}\r\n}\r\n";

    #[test]
    fn strips_only_the_mod_mounts_and_keeps_line_endings() {
        let out = without_mounts(GI).unwrap();
        assert!(!out.contains("addons") && !out.contains("shiv_repair"));
        assert!(out.contains("dmm_localization_default"));
        assert!(out.contains("Game                citadel\r\n"));
        assert_eq!(without_mounts("Game citadel\n"), None);
    }

    #[test]
    fn enable_then_restore_round_trips() {
        let (_dir, paths) = setup(GI);
        enable(&paths).unwrap();
        assert!(is_active(&paths));
        assert!(
            !fs::read_to_string(&paths.gameinfo)
                .unwrap()
                .contains("citadel/addons")
        );
        enable(&paths).unwrap(); // idempotent: the backup keeps the original
        restore(&paths).unwrap();
        assert!(!is_active(&paths));
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), GI);
        restore(&paths).unwrap(); // nothing to do
    }

    #[test]
    fn a_gameinfo_rewritten_meanwhile_is_not_overwritten() {
        let (_dir, paths) = setup(GI);
        enable(&paths).unwrap();
        fs::write(&paths.gameinfo, "NEW FROM STEAM").unwrap();
        restore(&paths).unwrap();
        assert_eq!(
            fs::read_to_string(&paths.gameinfo).unwrap(),
            "NEW FROM STEAM"
        );
        assert!(!is_active(&paths));
    }

    #[cfg(unix)]
    #[test]
    fn enable_keeps_the_file_mode() {
        use std::os::unix::fs::PermissionsExt;
        let (_dir, paths) = setup(GI);
        fs::set_permissions(&paths.gameinfo, fs::Permissions::from_mode(0o640)).unwrap();
        enable(&paths).unwrap();
        let mode = fs::metadata(&paths.gameinfo).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[test]
    fn without_mounts_nothing_changes() {
        let (_dir, paths) = setup("Game citadel\n");
        enable(&paths).unwrap();
        assert!(!is_active(&paths));
    }

    #[test]
    fn strips_quoted_grimoire_and_addons1_mounts_and_restores_verbatim() {
        let text = "GameInfo\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame\t\t\t\tcitadel/grimoire\r\n\t\t\t\"GAME\"\t\t\t\t\"citadel\\addons\"\r\n\t\t\tGame\t\t\t\tcitadel/addons1\r\n\t\t\tGame\t\t\t\tcitadel/dmm_localization_default\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t}\r\n\t}\r\n}\r\n";
        let (_dir, paths) = setup(text);
        enable(&paths).unwrap();
        let vanilla_text = fs::read_to_string(&paths.gameinfo).unwrap();
        assert!(!vanilla_text.contains("citadel/grimoire"));
        assert!(!vanilla_text.contains("citadel\\addons"));
        assert!(!vanilla_text.contains("citadel/addons1"));
        assert!(vanilla_text.contains("citadel/dmm_localization_default"));
        assert!(vanilla_text.contains("Game\t\t\t\tcitadel\r\n"));
        restore(&paths).unwrap();
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), text);
    }

    fn setup(text: &str) -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(&paths.gameinfo, text).unwrap();
        (dir, paths)
    }
}
