//! UI-agnostic Omarchy theme discovery and `colors.toml` flat KV / hex parser.
//!
//! File reads are strictly confined to [`read_raw_omarchy_theme`] (`/// Worker body`),
//! which must only be invoked from background workers.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_COLORS_BYTES: u64 = 64 * 1024;
const MAX_META_BYTES: u64 = 1024;

/// Parsed 8-bit RGBA color from an Omarchy `colors.toml` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Raw metadata and parsed key-value entries read from an active Omarchy theme.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawOmarchyTheme {
    pub name: Option<String>,
    pub generation: Option<String>,
    pub font: Option<String>,
    pub kv: BTreeMap<String, String>,
}

/// Standard candidate theme directories checked on Linux desktops running Omarchy.
#[must_use]
pub fn candidate_theme_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(state) = std::env::var("XDG_STATE_HOME")
        && !state.trim().is_empty()
    {
        dirs.push(PathBuf::from(state.trim()).join("omarchy/current/theme"));
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let home_path = PathBuf::from(home.trim());
        dirs.push(home_path.join(".local/state/omarchy/current/theme"));
        if let Ok(cfg) = std::env::var("XDG_CONFIG_HOME")
            && !cfg.trim().is_empty()
        {
            dirs.push(PathBuf::from(cfg.trim()).join("omarchy/current/theme"));
        }
        dirs.push(home_path.join(".config/omarchy/current/theme"));
    }
    dirs
}

/// Worker body: reads up to `max_bytes` from a theme metadata file.
fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn has_required_colors(kv: &BTreeMap<String, String>) -> bool {
    let background_valid = kv
        .get("background")
        .is_some_and(|v| parse_hex_rgba(v).is_some());
    let foreground_valid = kv
        .get("foreground")
        .and_then(|v| parse_hex_rgba(v))
        .or_else(|| kv.get("bright_foreground").and_then(|v| parse_hex_rgba(v)))
        .is_some();
    background_valid && foreground_valid
}

/// Worker body: scans candidate theme directories in priority order for the first valid theme.
#[must_use]
pub fn read_raw_omarchy_from_dirs(dirs: &[PathBuf]) -> Option<RawOmarchyTheme> {
    for dir in dirs {
        let colors_path = dir.join("colors.toml");
        let Some(contents) = read_bounded_utf8(&colors_path, MAX_COLORS_BYTES) else {
            continue;
        };
        let kv = parse_flat_kv(&contents);
        if !has_required_colors(&kv) {
            continue;
        }
        let parent = dir.parent();
        let name = parent
            .and_then(|p| read_bounded_utf8(&p.join("theme.name"), MAX_META_BYTES))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let generation = parent
            .and_then(|p| read_bounded_utf8(&p.join("theme.generation"), MAX_META_BYTES))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let font = parent
            .and_then(|p| read_bounded_utf8(&p.join("font.name"), MAX_META_BYTES))
            .or_else(|| read_bounded_utf8(&dir.join("font.name"), MAX_META_BYTES))
            .or_else(|| kv.get("font").cloned())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && !s.contains('\n') && !s.contains('\r'));
        return Some(RawOmarchyTheme {
            name,
            generation,
            font,
            kv,
        });
    }
    None
}

/// Worker body: reads the active Omarchy `colors.toml` and metadata from disk.
#[must_use]
pub fn read_raw_omarchy_theme() -> Option<RawOmarchyTheme> {
    read_raw_omarchy_from_dirs(&candidate_theme_dirs())
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

/// Parses flat `key = "value"` entries from Omarchy `colors.toml`, ignoring sections and comments.
#[must_use]
pub fn parse_flat_kv(src: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for raw_line in src.lines() {
        let clean = strip_toml_comment(raw_line).trim();
        if clean.is_empty() || clean.starts_with('[') {
            continue;
        }
        let Some((k, v)) = clean.split_once('=') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let mut val = v.trim();
        if let Some(inner) = val
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .or_else(|| val.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        {
            val = inner;
        }
        if !key.is_empty() && !val.is_empty() {
            map.insert(key, val.to_owned());
        }
    }
    map
}

/// Parses a `#RRGGBB` or `#RRGGBBAA` color string into [`Rgba8`].
#[must_use]
pub fn parse_hex_rgba(raw: &str) -> Option<Rgba8> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if !hex.is_ascii() || (hex.len() != 6 && hex.len() != 8) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    let a = if hex.len() == 8 {
        u8::from_str_radix(&hex[6..8], 16).ok()?
    } else {
        u8::MAX
    };
    Some(Rgba8 { r, g, b, a })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flat_kv_and_strips_comments() {
        let raw = r##"
# comment
[ignored]
mode = "light"
accent = "#2e7de9" # trailing
empty = ""
"##;
        let kv = parse_flat_kv(raw);
        assert_eq!(kv.get("mode").map(String::as_str), Some("light"));
        assert_eq!(kv.get("accent").map(String::as_str), Some("#2e7de9"));
        assert!(!kv.contains_key("empty"));
    }

    #[test]
    fn parses_rgb_and_rgba_hex_and_rejects_malformed() {
        assert_eq!(
            parse_hex_rgba("#7aa2f7"),
            Some(Rgba8 {
                r: 0x7A,
                g: 0xA2,
                b: 0xF7,
                a: 0xFF
            })
        );
        assert_eq!(
            parse_hex_rgba("1a1b2680"),
            Some(Rgba8 {
                r: 0x1A,
                g: 0x1B,
                b: 0x26,
                a: 0x80
            })
        );
        assert_eq!(parse_hex_rgba("#zzz"), None);
        assert_eq!(parse_hex_rgba("#12345"), None);
        assert_eq!(parse_hex_rgba("#1éabc"), None);
        assert_eq!(parse_hex_rgba("é12345"), None);
        assert_eq!(parse_hex_rgba("#123456é"), None);
    }

    #[test]
    fn read_raw_omarchy_skips_incomplete_candidate_dirs() {
        let root = tempfile::tempdir().expect("tempdir");
        let bad_dir = root.path().join("first/current/theme");
        let good_parent = root.path().join("second/current");
        let good_dir = good_parent.join("theme");
        fs::create_dir_all(&bad_dir).expect("create bad dir");
        fs::create_dir_all(&good_dir).expect("create good dir");

        fs::write(
            bad_dir.join("colors.toml"),
            "background = \"#1a1b26\"\nforeground = \"#1éabc\"\n",
        )
        .expect("write bad colors");
        fs::write(good_parent.join("theme.name"), "fallback\n").expect("write theme.name");
        fs::write(
            good_dir.join("colors.toml"),
            "background = \"#1a1b26\"\nbright_foreground = \"#c0caf5\"\n",
        )
        .expect("write good colors");

        let theme = read_raw_omarchy_from_dirs(&[bad_dir, good_dir])
            .expect("falls back past incomplete candidate dir");
        assert_eq!(theme.name.as_deref(), Some("fallback"));
        assert_eq!(
            theme.kv.get("bright_foreground").map(String::as_str),
            Some("#c0caf5")
        );
    }
}
