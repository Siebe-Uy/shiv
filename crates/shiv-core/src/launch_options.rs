//! Steam `localconfig.vdf` launch options lookup and surgical writer.
//!
//! Steam stores per-app launch options at
//! `UserLocalConfigStore -> Software -> Valve -> Steam -> apps -> <appId> -> LaunchOptions`.
//! This module slices and patches only that token in place, preserving all other
//! bytes in `localconfig.vdf` and failing closed when Steam is running or the VDF
//! structure is unexpected.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::fs_util;
use crate::steam_user;

/// Steam App ID for Deadlock.
pub const DEADLOCK_APP_ID: &str = "1422450";

const MAX_LOCALCONFIG_BYTES: usize = 32 * 1024 * 1024;

/// Discovered Steam `localconfig.vdf` entry for Deadlock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptionsLookup {
    pub config_path: PathBuf,
    pub account_id: u32,
    pub current_value: Option<String>,
}

/// Snapshot of Steam launch options state plus whether Steam is currently running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchOptionsStatus {
    pub lookup: Option<LaunchOptionsLookup>,
    pub steam_running: bool,
}

/// Errors returned while inspecting or editing Steam `localconfig.vdf`.
#[derive(Debug, thiserror::Error)]
pub enum LaunchOptionsError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("Steam is currently running; close Steam so LaunchOptions edits are not overwritten")]
    SteamRunning,
    #[error("could not locate a Steam userdata folder with localconfig.vdf")]
    ConfigNotFound,
    #[error("{0}")]
    Malformed(String),
}

/// Decide what value (if any) should be written into Steam's `localconfig.vdf`.
///
/// An empty desired string only clears Steam's value when the user explicitly
/// saved it (`managed == true`); otherwise it leaves Steam's existing value alone.
#[must_use]
pub fn resolve_write(desired: &str, managed: bool, on_disk: Option<&str>) -> Option<String> {
    if desired.is_empty() && !managed {
        return None;
    }
    if on_disk.unwrap_or("") == desired {
        return None;
    }
    Some(desired.to_owned())
}

#[derive(Debug, Clone)]
struct QuotedToken {
    start: usize,
    end: usize,
    value: String,
}

#[derive(Debug, Clone, Copy)]
struct BlockHandle {
    brace_open: usize,
    brace_close: usize,
}

fn skip_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        match bytes[i] {
            b' ' | b'\t' | b'\n' | b'\r' => i += 1,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
            }
            _ => break,
        }
    }
    i
}

fn read_quoted(bytes: &[u8], i: usize) -> Option<QuotedToken> {
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let start = i;
    let mut j = i + 1;
    let mut raw = Vec::new();
    while j < bytes.len() {
        let c = bytes[j];
        if c == b'\\' && j + 1 < bytes.len() {
            let next = bytes[j + 1];
            if next == b'"' || next == b'\\' {
                raw.push(next);
                j += 2;
                continue;
            }
            raw.push(c);
            j += 1;
            continue;
        }
        if c == b'"' {
            let value = String::from_utf8_lossy(&raw).into_owned();
            return Some(QuotedToken {
                start,
                end: j,
                value,
            });
        }
        raw.push(c);
        j += 1;
    }
    None
}

fn quote_vdf_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn scan_matching_brace(bytes: &[u8], brace_open: usize, limit: usize) -> Option<usize> {
    let mut depth = 1usize;
    let mut j = brace_open + 1;
    while j < limit && depth > 0 {
        match bytes[j] {
            b'"' => {
                let tok = read_quoted(bytes, j)?;
                j = tok.end + 1;
            }
            b'/' if bytes.get(j + 1) == Some(&b'/') => {
                while j < limit && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < limit {
                    j += 1;
                }
            }
            b'{' => {
                depth += 1;
                j += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
                j += 1;
            }
            _ => j += 1,
        }
    }
    None
}

fn find_child_block(
    bytes: &[u8],
    body_start: usize,
    body_end: usize,
    target_key: &str,
) -> Option<BlockHandle> {
    let mut i = body_start;
    while i < body_end {
        i = skip_ws_and_comments(bytes, i);
        if i >= body_end || bytes[i] == b'}' {
            break;
        }
        let key_tok = read_quoted(bytes, i)?;
        i = skip_ws_and_comments(bytes, key_tok.end + 1);
        if i >= body_end {
            return None;
        }
        if bytes[i] == b'"' {
            let val_tok = read_quoted(bytes, i)?;
            i = val_tok.end + 1;
            continue;
        }
        if bytes[i] != b'{' {
            return None;
        }
        let brace_open = i;
        let brace_close = scan_matching_brace(bytes, brace_open, body_end)?;
        if key_tok.value.eq_ignore_ascii_case(target_key) {
            return Some(BlockHandle {
                brace_open,
                brace_close,
            });
        }
        i = brace_close + 1;
    }
    None
}

fn find_child_leaf(
    bytes: &[u8],
    body_start: usize,
    body_end: usize,
    target_key: &str,
) -> Option<QuotedToken> {
    let mut i = body_start;
    while i < body_end {
        i = skip_ws_and_comments(bytes, i);
        if i >= body_end || bytes[i] == b'}' {
            break;
        }
        let key_tok = read_quoted(bytes, i)?;
        i = skip_ws_and_comments(bytes, key_tok.end + 1);
        if i >= body_end {
            return None;
        }
        if bytes[i] == b'{' {
            let brace_close = scan_matching_brace(bytes, i, body_end)?;
            i = brace_close + 1;
            continue;
        }
        if bytes[i] != b'"' {
            return None;
        }
        let val_tok = read_quoted(bytes, i)?;
        if key_tok.value.eq_ignore_ascii_case(target_key) {
            return Some(val_tok);
        }
        i = val_tok.end + 1;
    }
    None
}

struct AppBlockLocation {
    app_block: Option<BlockHandle>,
    apps_block: BlockHandle,
}

fn locate_app_block(text: &str, app_id: &str) -> Result<AppBlockLocation, LaunchOptionsError> {
    let bytes = text.as_bytes();
    let root_start = skip_ws_and_comments(bytes, 0);
    let root_key = read_quoted(bytes, root_start).ok_or_else(|| {
        LaunchOptionsError::Malformed(
            "localconfig.vdf does not start with UserLocalConfigStore".into(),
        )
    })?;
    if root_key.value != "UserLocalConfigStore" {
        return Err(LaunchOptionsError::Malformed(
            "localconfig.vdf does not start with UserLocalConfigStore".into(),
        ));
    }
    let brace_open = skip_ws_and_comments(bytes, root_key.end + 1);
    if bytes.get(brace_open) != Some(&b'{') {
        return Err(LaunchOptionsError::Malformed(
            "malformed localconfig.vdf: missing opening brace".into(),
        ));
    }
    let brace_close = scan_matching_brace(bytes, brace_open, bytes.len()).ok_or_else(|| {
        LaunchOptionsError::Malformed("malformed localconfig.vdf: unmatched braces".into())
    })?;

    let software =
        find_child_block(bytes, brace_open + 1, brace_close, "Software").ok_or_else(|| {
            LaunchOptionsError::Malformed("localconfig.vdf missing Software block".into())
        })?;
    let valve = find_child_block(
        bytes,
        software.brace_open + 1,
        software.brace_close,
        "Valve",
    )
    .ok_or_else(|| {
        LaunchOptionsError::Malformed("localconfig.vdf missing Software/Valve block".into())
    })?;
    let steam = find_child_block(bytes, valve.brace_open + 1, valve.brace_close, "Steam")
        .ok_or_else(|| {
            LaunchOptionsError::Malformed(
                "localconfig.vdf missing Software/Valve/Steam block".into(),
            )
        })?;
    let apps = find_child_block(bytes, steam.brace_open + 1, steam.brace_close, "apps")
        .ok_or_else(|| {
            LaunchOptionsError::Malformed("localconfig.vdf missing apps block".into())
        })?;
    let app_block = find_child_block(bytes, apps.brace_open + 1, apps.brace_close, app_id);
    Ok(AppBlockLocation {
        app_block,
        apps_block: apps,
    })
}

fn sniff_indent(text: &str) -> &str {
    let Some(root_brace) = text.find('{') else {
        return "\t";
    };
    let Some(nl) = text[root_brace..].find('\n').map(|off| root_brace + off) else {
        return "\t";
    };
    let after = &text[nl + 1..];
    let len = after
        .bytes()
        .take_while(|b| matches!(b, b'\t' | b' '))
        .count();
    if len == 0 { "\t" } else { &after[..len] }
}

fn line_leading_ws(text: &str, offset: usize) -> &str {
    let line_start = text[..offset].rfind('\n').map_or(0, |pos| pos + 1);
    let segment = &text[line_start..offset];
    let len = segment
        .bytes()
        .take_while(|b| matches!(b, b'\t' | b' '))
        .count();
    &segment[..len]
}

/// Read the stored `LaunchOptions` string for `app_id` from raw `localconfig.vdf` text.
///
/// # Errors
///
/// Returns [`LaunchOptionsError::Malformed`] when the root `UserLocalConfigStore`
/// hierarchy is missing or syntactically invalid.
pub fn read_from_vdf(text: &str, app_id: &str) -> Result<Option<String>, LaunchOptionsError> {
    let loc = locate_app_block(text, app_id)?;
    let Some(app_block) = loc.app_block else {
        return Ok(None);
    };
    Ok(find_child_leaf(
        text.as_bytes(),
        app_block.brace_open + 1,
        app_block.brace_close,
        "LaunchOptions",
    )
    .map(|tok| tok.value))
}

/// Surgically update or insert `LaunchOptions` for `app_id` inside `localconfig.vdf`.
///
/// # Errors
///
/// Returns [`LaunchOptionsError::Malformed`] if the expected VDF path cannot be
/// located cleanly.
pub fn patch_vdf(text: &str, app_id: &str, options: &str) -> Result<String, LaunchOptionsError> {
    let loc = locate_app_block(text, app_id)?;
    let indent = sniff_indent(text);
    let quoted_val = quote_vdf_string(options);

    if let Some(app_block) = loc.app_block {
        if let Some(existing) = find_child_leaf(
            text.as_bytes(),
            app_block.brace_open + 1,
            app_block.brace_close,
            "LaunchOptions",
        ) {
            let mut out = String::with_capacity(text.len() + quoted_val.len());
            out.push_str(&text[..existing.start]);
            out.push_str(&quoted_val);
            out.push_str(&text[existing.end + 1..]);
            return Ok(out);
        }
        let leading = line_leading_ws(text, app_block.brace_open);
        let insertion = format!("\n{leading}{indent}\"LaunchOptions\"{indent}{quoted_val}");
        let mut out = String::with_capacity(text.len() + insertion.len());
        out.push_str(&text[..=app_block.brace_open]);
        out.push_str(&insertion);
        out.push_str(&text[app_block.brace_open + 1..]);
        return Ok(out);
    }

    let apps_leading = line_leading_ws(text, loc.apps_block.brace_open);
    let child_indent = format!("{apps_leading}{indent}");
    let grand_indent = format!("{child_indent}{indent}");
    let quoted_app = quote_vdf_string(app_id);
    let insertion = format!(
        "\n{child_indent}{quoted_app}\n{child_indent}{{\n{grand_indent}\"LaunchOptions\"{indent}{quoted_val}\n{child_indent}}}\n{apps_leading}"
    );
    let mut out = String::with_capacity(text.len() + insertion.len());
    out.push_str(&text[..loc.apps_block.brace_close]);
    out.push_str(&insertion);
    out.push_str(&text[loc.apps_block.brace_close..]);
    Ok(out)
}

fn find_localconfig_path(preferred_account_id: Option<u32>) -> Option<(PathBuf, u32)> {
    for steam_dir in steam_user::discover_steam_dirs() {
        let userdata = steam_dir.join("userdata");
        let Ok(entries) = fs::read_dir(&userdata) else {
            continue;
        };
        let mut candidates = Vec::<(u32, PathBuf, SystemTime)>::new();
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(account_id) = name.parse::<u32>() else {
                continue;
            };
            if account_id == 0 {
                continue;
            }
            let config_path = entry.path().join("config").join("localconfig.vdf");
            let Ok(meta) = fs::metadata(&config_path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            candidates.push((account_id, config_path, mtime));
        }
        if candidates.is_empty() {
            continue;
        }
        if let Some(preferred) = preferred_account_id
            && let Some((_, path, _)) = candidates.iter().find(|(id, _, _)| *id == preferred)
        {
            return Some((path.clone(), preferred));
        }
        candidates.sort_by_key(|(_, _, mtime)| std::cmp::Reverse(*mtime));
        let (account_id, config_path, _) = candidates.into_iter().next()?;
        return Some((config_path, account_id));
    }
    None
}

/// Best-effort check for whether the Steam client is running.
#[must_use]
pub fn is_steam_running() -> bool {
    #[cfg(target_os = "linux")]
    {
        crate::platform::process_names()
            .iter()
            .any(|name| name == "steam")
    }
    #[cfg(target_os = "macos")]
    {
        fn pgrep_matches(args: &[&str]) -> bool {
            std::process::Command::new("pgrep")
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        }
        pgrep_matches(&["-x", "steam"]) || pgrep_matches(&["-f", r"steam\.exe"])
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(out) = std::process::Command::new("tasklist.exe")
            .args(["/FI", "IMAGENAME eq steam.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        else {
            return false;
        };
        String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains("steam.exe")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        false
    }
}

/// Read the active Steam user's `localconfig.vdf` Deadlock `LaunchOptions` and Steam run state.
#[must_use]
pub fn status(preferred_account_id: Option<u32>) -> LaunchOptionsStatus {
    let steam_running = is_steam_running();
    let Some((config_path, account_id)) = find_localconfig_path(preferred_account_id) else {
        return LaunchOptionsStatus {
            lookup: None,
            steam_running,
        };
    };
    let current_value = fs_util::read_regular_bytes_limited(&config_path, MAX_LOCALCONFIG_BYTES)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| read_from_vdf(&text, DEADLOCK_APP_ID).ok().flatten());
    LaunchOptionsStatus {
        lookup: Some(LaunchOptionsLookup {
            config_path,
            account_id,
            current_value,
        }),
        steam_running,
    }
}

/// Patch `config_path` in place, creating `<config_path>.shiv.bak` on first write.
///
/// # Errors
///
/// Propagates file read/write failures and VDF structural validation errors.
pub fn write_to_path(
    config_path: &Path,
    app_id: &str,
    options: &str,
) -> Result<(), LaunchOptionsError> {
    let bytes = fs_util::read_regular_bytes_limited(config_path, MAX_LOCALCONFIG_BYTES)?;
    let text = String::from_utf8(bytes)
        .map_err(|e| LaunchOptionsError::Malformed(format!("non-UTF-8 localconfig.vdf: {e}")))?;
    let updated = patch_vdf(&text, app_id, options)?;
    if let Some(name) = config_path.file_name().and_then(|n| n.to_str()) {
        let backup = config_path.with_file_name(format!("{name}.shiv.bak"));
        if !backup.exists() {
            let _ = fs::copy(config_path, &backup);
        }
    }
    fs_util::write_atomic(config_path, updated.as_bytes())?;
    Ok(())
}

/// Write Deadlock `LaunchOptions` to Steam's `localconfig.vdf` when Steam is not running.
///
/// # Errors
///
/// Returns [`LaunchOptionsError::SteamRunning`] when Steam is running,
/// [`LaunchOptionsError::ConfigNotFound`] when no `localconfig.vdf` exists, or
/// any I/O / VDF parse error.
pub fn write(
    options: &str,
    preferred_account_id: Option<u32>,
) -> Result<LaunchOptionsLookup, LaunchOptionsError> {
    if is_steam_running() {
        return Err(LaunchOptionsError::SteamRunning);
    }
    let (config_path, account_id) =
        find_localconfig_path(preferred_account_id).ok_or(LaunchOptionsError::ConfigNotFound)?;
    write_to_path(&config_path, DEADLOCK_APP_ID, options)?;
    Ok(LaunchOptionsLookup {
        config_path,
        account_id,
        current_value: Some(options.to_owned()),
    })
}

/// Best-effort sync of Shiv's saved launch options into Steam right before launch.
/// Skips silently (`Ok(false)`) when Steam is already running or disk already matches.
///
/// # Errors
///
/// Returns [`LaunchOptionsError`] when reading/writing `localconfig.vdf` fails;
/// callers generally log and continue launching.
pub fn sync_before_launch(
    desired: &str,
    managed: bool,
    preferred_account_id: Option<u32>,
) -> Result<bool, LaunchOptionsError> {
    if is_steam_running() {
        return Ok(false);
    }
    let Some((config_path, _)) = find_localconfig_path(preferred_account_id) else {
        return Ok(false);
    };
    let bytes = fs_util::read_regular_bytes_limited(&config_path, MAX_LOCALCONFIG_BYTES)?;
    let text = String::from_utf8(bytes)
        .map_err(|e| LaunchOptionsError::Malformed(format!("non-UTF-8 localconfig.vdf: {e}")))?;
    let on_disk = read_from_vdf(&text, DEADLOCK_APP_ID)?;
    let Some(to_write) = resolve_write(desired, managed, on_disk.as_deref()) else {
        return Ok(false);
    };
    write_to_path(&config_path, DEADLOCK_APP_ID, &to_write)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_VDF: &str = "\
\"UserLocalConfigStore\"
{
\t\"friends\"
\t{
\t\t\"PersonaName\"\t\"PlayerOne\"
\t}
\t\"Software\"
\t{
\t\t\"Valve\"
\t\t{
\t\t\t\"Steam\"
\t\t\t{
\t\t\t\t\"apps\"
\t\t\t\t{
\t\t\t\t\t\"730\"
\t\t\t\t\t{
\t\t\t\t\t\t\"LaunchOptions\"\t\"-novid\"
\t\t\t\t\t}
\t\t\t\t}
\t\t\t}
\t\t}
\t}
}
";

    #[test]
    fn resolve_write_matches_grimoire_semantics() {
        assert_eq!(resolve_write("", false, Some("-high -nojoy")), None);
        assert_eq!(
            resolve_write("", true, Some("-high -nojoy")),
            Some(String::new())
        );
        assert_eq!(resolve_write("", true, None), None);
        assert_eq!(resolve_write("", false, None), None);
        assert_eq!(resolve_write("-high", false, None), Some("-high".into()));
        assert_eq!(
            resolve_write("-high", true, Some("-nojoy")),
            Some("-high".into())
        );
        assert_eq!(resolve_write("-high", true, Some("-high")), None);
    }

    #[test]
    fn patch_vdf_inserts_app_block_leaf_and_replaces_existing_preserving_siblings() {
        // 1. Insert missing app block under apps
        assert_eq!(read_from_vdf(BASE_VDF, DEADLOCK_APP_ID).unwrap(), None);
        let with_block = patch_vdf(BASE_VDF, DEADLOCK_APP_ID, "-high +exec autoexec").unwrap();
        assert_eq!(
            read_from_vdf(&with_block, DEADLOCK_APP_ID)
                .unwrap()
                .as_deref(),
            Some("-high +exec autoexec")
        );
        assert_eq!(
            read_from_vdf(&with_block, "730").unwrap().as_deref(),
            Some("-novid")
        );
        assert!(with_block.contains("\"PersonaName\"\t\"PlayerOne\""));

        // 2. Replace existing LaunchOptions with quotes & backslashes escaped
        let updated = patch_vdf(&with_block, DEADLOCK_APP_ID, r#"-nojoy +say "hi\there""#).unwrap();
        assert_eq!(
            read_from_vdf(&updated, DEADLOCK_APP_ID).unwrap().as_deref(),
            Some(r#"-nojoy +say "hi\there""#)
        );
        assert_eq!(
            read_from_vdf(&updated, "730").unwrap().as_deref(),
            Some("-novid")
        );

        // 3. Insert LaunchOptions leaf when app block exists without it (2-space indent + // comment)
        let two_space = "\
\"UserLocalConfigStore\"
{
  \"Software\"
  {
    \"Valve\"
    {
      \"Steam\"
      {
        \"apps\"
        {
          // existing block
          \"1422450\"
          {
            \"LastPlayed\"  \"1700000000\"
          }
        }
      }
    }
  }
}
";
        let leaf_inserted = patch_vdf(two_space, DEADLOCK_APP_ID, "-novid").unwrap();
        assert_eq!(
            read_from_vdf(&leaf_inserted, DEADLOCK_APP_ID)
                .unwrap()
                .as_deref(),
            Some("-novid")
        );
        assert!(leaf_inserted.contains("            \"LaunchOptions\"  \"-novid\""));
        assert!(leaf_inserted.contains("\"LastPlayed\"  \"1700000000\""));
    }

    #[test]
    fn read_and_patch_fail_closed_on_malformed_vdf() {
        assert!(matches!(
            patch_vdf("\"OtherRoot\" {}", DEADLOCK_APP_ID, "-high"),
            Err(LaunchOptionsError::Malformed(_))
        ));
        assert!(matches!(
            patch_vdf(
                "\"UserLocalConfigStore\" { \"Software\" {",
                DEADLOCK_APP_ID,
                "-high"
            ),
            Err(LaunchOptionsError::Malformed(_))
        ));
        assert!(matches!(
            read_from_vdf("\"UserLocalConfigStore\" {}", DEADLOCK_APP_ID),
            Err(LaunchOptionsError::Malformed(_))
        ));
    }

    #[test]
    fn write_to_path_creates_backup_once_and_updates_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let vdf_path = dir.path().join("localconfig.vdf");
        fs::write(&vdf_path, BASE_VDF).unwrap();

        write_to_path(&vdf_path, DEADLOCK_APP_ID, "-high").unwrap();
        let bak_path = dir.path().join("localconfig.vdf.shiv.bak");
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), BASE_VDF);
        let text1 = fs::read_to_string(&vdf_path).unwrap();
        assert_eq!(
            read_from_vdf(&text1, DEADLOCK_APP_ID).unwrap().as_deref(),
            Some("-high")
        );

        // Second write preserves original `.shiv.bak`.
        write_to_path(&vdf_path, DEADLOCK_APP_ID, "-nojoy").unwrap();
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), BASE_VDF);
        let text2 = fs::read_to_string(&vdf_path).unwrap();
        assert_eq!(
            read_from_vdf(&text2, DEADLOCK_APP_ID).unwrap().as_deref(),
            Some("-nojoy")
        );
    }
}
