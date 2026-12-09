//! Restoring the `Game citadel/addons` mount in `gameinfo.gi`.
//!
//! Valve's stock `gameinfo.gi` does not mount `citadel/addons`, so a game
//! update that rewrites the file turns every mod off. [`fix_addons_mount`]
//! inserts the `Game citadel/addons` line directly before the stock
//! `Game citadel` entry (so mods win over base files), plus `Mod citadel` and
//! `Write citadel`. Without those two, the engine takes the first `Game` path
//! (the addons folder) as its `MOD` and write path, can no longer find
//! `cfg/user_keys_default.vcfg`, and aborts at launch. Nothing else changes.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io;

use kv_parser::{ParseOptions, SourceDocument, SourceKind, line_start};

use crate::addons;
use crate::game::GamePaths;
use crate::health::{client_symbol, mounted_shards_in};
use crate::vanilla;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `text` with `Game citadel/addons` mounted, or `None` when it already is.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`] when the file cannot be parsed or has no
/// active `Game citadel` entry to anchor the line on.
pub fn with_addons_mount(text: &str) -> io::Result<Option<String>> {
    with_shard_mounts(text, &[1])
}

/// `text` with every requested addons shard (`1` -> `citadel/addons`,
/// `2..=10` -> `citadel/addons2..=10`) mounted in ascending order before
/// `Game citadel`, or `None` when all requested shards are already mounted.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`] when the file cannot be parsed or has no
/// active `Game citadel` entry to anchor missing mounts on.
pub fn with_shard_mounts(text: &str, shards: &[u32]) -> io::Result<Option<String>> {
    let parse_error =
        |e: kv_parser::KvError| invalid(format!("gameinfo.gi could not be parsed: {e}"));
    // Source 2 reads backslashes literally in gameinfo.gi.
    let doc = SourceDocument::parse(
        text,
        ParseOptions {
            allow_escape_sequences: false,
            ..ParseOptions::default()
        },
    )
    .map_err(parse_error)?;
    let mounted = mounted_shards_in(&doc).map_err(parse_error)?;
    let missing: BTreeSet<u32> = shards
        .iter()
        .copied()
        .filter(|s| (1..=addons::MAX_SHARDS).contains(s) && !mounted.contains(s))
        .collect();
    if missing.is_empty() {
        return Ok(None);
    }

    let mut anchor = None;
    for site in &doc.sites {
        let [root, fs_key, sp, role] = site.path.as_slice() else {
            continue;
        };
        let SourceKind::Scalar { value, .. } = &site.kind else {
            continue;
        };
        if root.eq_ignore_ascii_case("GameInfo")
            && fs_key.eq_ignore_ascii_case("FileSystem")
            && sp.eq_ignore_ascii_case("SearchPaths")
            && role.split('+').any(|r| r.eq_ignore_ascii_case("Game"))
            && value.trim_end_matches('/').eq_ignore_ascii_case("citadel")
            && site
                .applies(client_symbol)
                .map_err(|e| invalid(format!("gameinfo.gi condition: {e}")))?
        {
            anchor = Some(site.key_start);
            break;
        }
    }
    let Some(key_start) = anchor else {
        return Err(invalid(
            "gameinfo.gi has no active `Game citadel` search path to place the addons mount before",
        ));
    };

    let mut entries: Vec<(&'static str, String)> = Vec::new();
    for shard in missing {
        if let Some(search_path) = addons::shard_search_path(shard) {
            entries.push(("Game", search_path));
            if shard == 1 {
                entries.push(("Mod", "citadel".to_owned()));
                entries.push(("Write", "citadel".to_owned()));
            }
        }
    }

    let start = line_start(text, key_start);
    let indent = &text[start..key_start];
    let mut out = String::with_capacity(text.len() + 48 * entries.len());
    if indent.chars().all(char::is_whitespace) {
        let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
        out.push_str(&text[..start]);
        for (key, path) in &entries {
            out.push_str(indent);
            let _ = write!(out, "{key:<20}{path}");
            out.push_str(newline);
        }
        out.push_str(&text[start..]);
    } else {
        out.push_str(&text[..key_start]);
        for (key, path) in &entries {
            out.push_str(key);
            out.push(' ');
            out.push_str(path);
            out.push(' ');
        }
        out.push_str(&text[key_start..]);
    }
    Ok(Some(out))
}

/// Mount `citadel/addons` in the game's `gameinfo.gi`. `Ok(false)` when it
/// was already mounted.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`] when a vanilla launch session is active
/// (which leaves the mount out on purpose) or the file cannot be parsed;
/// [`io::Error`] when reading or rewriting `gameinfo.gi` fails.
pub fn fix_addons_mount(paths: &GamePaths) -> io::Result<bool> {
    sync_mounts_for(paths, &[1], false)
}

/// Mount `citadel/addons` plus every existing overflow shard (`addons2..=10`)
/// in `gameinfo.gi`, and prune mounts for overflow shards that no longer exist.
/// `Ok(false)` when no update was needed.
///
/// # Errors
///
/// As [`fix_addons_mount`].
pub fn sync_shard_mounts(paths: &GamePaths) -> io::Result<bool> {
    let shards: Vec<u32> = addons::existing_shards(&paths.addons)
        .into_iter()
        .map(|(s, _)| s)
        .collect();
    sync_mounts_for(paths, &shards, true)
}

fn stale_overflow_shard_in_line(line: &str, active_shards: &[u32]) -> bool {
    let code = line.find("//").map_or(line, |at| &line[..at]).trim();
    let Some(rest) = code
        .get(..4)
        .filter(|k| k.eq_ignore_ascii_case("game"))
        .map(|_| code[4..].trim_start())
        .filter(|r| !r.is_empty())
    else {
        return false;
    };
    let val = rest
        .trim_matches('"')
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_ascii_lowercase();
    for shard in 2..=addons::MAX_SHARDS {
        if !active_shards.contains(&shard)
            && addons::shard_search_path(shard).is_some_and(|sp| val == sp.to_ascii_lowercase())
        {
            return true;
        }
    }
    false
}

fn sync_mounts_for(paths: &GamePaths, shards: &[u32], prune_overflow: bool) -> io::Result<bool> {
    let _guard = crate::perf::lock_gameinfo();
    if vanilla::is_active(paths) {
        return Err(invalid(
            "mods are turned off for a vanilla session; close the game first",
        ));
    }
    // `is_active` looks beside the path the game uses. The write follows a
    // symlink so the link itself is not replaced by a regular file.
    let path = crate::fs_util::resolve_file(&paths.gameinfo)?;
    let text = fs::read_to_string(&path)?;
    let pruned = if prune_overflow {
        let mut removed = false;
        let filtered: String = text
            .split_inclusive('\n')
            .filter(|line| {
                let drop_line = stale_overflow_shard_in_line(line, shards);
                removed |= drop_line;
                !drop_line
            })
            .collect();
        removed.then_some(filtered)
    } else {
        None
    };
    let base = pruned.as_deref().unwrap_or(&text);
    let fixed = match (pruned.as_ref(), with_shard_mounts(base, shards)?) {
        (_, Some(out)) => out,
        (Some(p), None) => p.clone(),
        (None, None) => return Ok(false),
    };
    if let Some(error) = crate::perf::edit_error(&path) {
        return Err(error);
    }
    let permissions = fs::metadata(&path)?.permissions();
    crate::perf::backup_gameinfo(paths, &path, &text, &fixed, &permissions)?;
    crate::fs_util::write_atomic_with_permissions(&path, fixed.as_bytes(), Some(permissions))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        path.with_file_name(name)
    }

    const STOCK: &str = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame_LowViolence\tcitadel_lv\r\n\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t\tGame\t\t\t\tcore\r\n\t\t}\r\n\t}\r\n}\r\n";

    #[test]
    fn inserts_one_line_before_citadel_keeping_crlf() {
        let out = with_addons_mount(STOCK).unwrap().unwrap();
        assert_eq!(
            out,
            STOCK.replace(
                "\t\t\tGame\t\t\t\tcitadel\r\n",
                "\t\t\tGame                citadel/addons\r\n\t\t\tMod                 citadel\r\n\t\t\tWrite               citadel\r\n\t\t\tGame\t\t\t\tcitadel\r\n"
            )
        );
        assert_eq!(with_addons_mount(&out).unwrap(), None);
    }

    #[test]
    fn handles_a_shared_line_and_skips_conditional_anchors() {
        let one = "GameInfo { FileSystem { SearchPaths { Game citadel Game core } } }";
        assert_eq!(
            with_addons_mount(one).unwrap().unwrap(),
            "GameInfo { FileSystem { SearchPaths { Game citadel/addons Mod citadel Write citadel Game citadel Game core } } }"
        );
        let conditional =
            "GameInfo { FileSystem { SearchPaths { Game citadel [!$WIN64]\n Game core } } }";
        assert!(with_addons_mount(conditional).is_err());
    }

    #[test]
    fn a_disabled_mount_does_not_count() {
        let text =
            "GameInfo { FileSystem { SearchPaths { // Game citadel/addons\n Game citadel } } }";
        assert!(with_addons_mount(text).unwrap().is_some());
    }

    #[test]
    fn fix_writes_once_and_refuses_during_a_vanilla_session() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        let bak_path = paths.gameinfo.with_file_name("gameinfo.gi.bak");
        let orig_path = paths.gameinfo.with_file_name("gameinfo.gi.shiv-orig");
        assert!(fix_addons_mount(&paths).unwrap());
        assert!(!fix_addons_mount(&paths).unwrap());
        let written = fs::read_to_string(&paths.gameinfo).unwrap();
        assert!(written.contains("citadel/addons"));
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), STOCK);
        assert_eq!(fs::read_to_string(&orig_path).unwrap(), STOCK);
        // A second fix does not refresh the backup of the already-mounted file.
        let bak = fs::metadata(&bak_path).unwrap();
        assert!(!fix_addons_mount(&paths).unwrap());
        assert_eq!(
            fs::metadata(&bak_path).unwrap().modified().unwrap(),
            bak.modified().unwrap()
        );

        fs::write(&paths.gameinfo, STOCK).unwrap();
        fs::write(vanilla::backup_path(&paths), "x").unwrap();
        assert!(fix_addons_mount(&paths).is_err());
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), STOCK);
    }

    #[test]
    fn a_steam_reset_refreshes_the_original_backup() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        fs::write(with_suffix(&paths.gameinfo, ".shiv-orig"), "OLD").unwrap();
        assert!(fix_addons_mount(&paths).unwrap());
        assert_eq!(
            fs::read_to_string(with_suffix(&paths.gameinfo, ".shiv-orig")).unwrap(),
            STOCK
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_edited_at_its_target_and_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        let real = dir.path().join("real-gameinfo.gi");
        fs::write(&real, STOCK).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&real, &paths.gameinfo).unwrap();
        assert!(fix_addons_mount(&paths).unwrap());
        assert!(
            fs::symlink_metadata(&paths.gameinfo)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains("citadel/addons")
        );
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(
            fs::read_to_string(with_suffix(&real, ".shiv-orig")).unwrap(),
            STOCK
        );
        assert!(!with_suffix(&paths.gameinfo, ".bak").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_mode_without_write_bits_is_refused_and_left_unchanged() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        fs::set_permissions(&paths.gameinfo, fs::Permissions::from_mode(0o444)).unwrap();
        let err = fix_addons_mount(&paths).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), STOCK);
        assert_eq!(
            fs::metadata(&paths.gameinfo).unwrap().permissions().mode() & 0o777,
            0o444
        );
        assert!(!with_suffix(&paths.gameinfo, ".bak").exists());
        assert!(!with_suffix(&paths.gameinfo, ".shiv-orig").exists());
    }

    #[cfg(windows)]
    #[test]
    fn the_readonly_attribute_is_refused_and_left_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        let mut perms = fs::metadata(&paths.gameinfo).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&paths.gameinfo, perms).unwrap();
        let err = fix_addons_mount(&paths).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), STOCK);
        assert!(
            fs::metadata(&paths.gameinfo)
                .unwrap()
                .permissions()
                .readonly()
        );
        assert!(!with_suffix(&paths.gameinfo, ".bak").exists());
        assert!(!with_suffix(&paths.gameinfo, ".shiv-orig").exists());
    }

    #[test]
    fn fix_refreshes_original_after_steam_reset_and_perf_apply_keeps_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::create_dir_all(&paths.addons).unwrap();
        let build1 = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t}\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tfps_max 400\r\n\t}\r\n}\r\n";
        let build2 = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t}\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tfps_max 500\r\n\t}\r\n}\r\n";
        fs::write(&paths.gameinfo, build1).unwrap();
        assert!(fix_addons_mount(&paths).unwrap());
        crate::perf::apply(
            &paths,
            &[crate::perf::ConfigEntry {
                path: vec!["ConVars".into(), "fps_max".into()],
                value: Some("240".into()),
            }],
        )
        .unwrap();
        let orig = paths.gameinfo.with_file_name("gameinfo.gi.shiv-orig");
        let bak = paths.gameinfo.with_file_name("gameinfo.gi.bak");
        assert_eq!(fs::read_to_string(&orig).unwrap(), build1);

        // Simulated Steam update resets gameinfo.gi to build 2 without addons mount.
        fs::write(&paths.gameinfo, build2).unwrap();
        assert!(fix_addons_mount(&paths).unwrap());
        assert_eq!(fs::read_to_string(&orig).unwrap(), build2);
        assert_eq!(fs::read_to_string(&bak).unwrap(), build2);

        crate::perf::apply(
            &paths,
            &[crate::perf::ConfigEntry {
                path: vec!["ConVars".into(), "fps_max".into()],
                value: Some("300".into()),
            }],
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&orig).unwrap(), build2);
    }
}
