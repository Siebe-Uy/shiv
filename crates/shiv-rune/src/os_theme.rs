//! OS theme detection for Omarchy (`colors.toml` + `theme.name`/`theme.generation`).
//!
//! File reads are strictly confined to [`load_omarchy_theme`], which runs only inside background
//! workers (never on the UI event loop).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use rune::Color;

use crate::theme::{Palette, contrast_fg, luminance, mix_color, rgb};

const MAX_COLORS_BYTES: u64 = 64 * 1024;
const MAX_META_BYTES: u64 = 1024;

/// Active Omarchy color theme parsed from the user's state/config directory.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OmarchyTheme {
    pub(crate) name: Option<String>,
    pub(crate) generation: Option<String>,
    pub(crate) is_dark: bool,
    pub(crate) palette: Palette,
}

fn candidate_theme_dirs() -> Vec<PathBuf> {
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
fn read_bounded_utf8(path: &std::path::Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > max_bytes {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// Worker body: reads the active Omarchy theme from disk when running under an Omarchy setup.
#[must_use]
pub(crate) fn load_omarchy_theme() -> Option<OmarchyTheme> {
    for dir in candidate_theme_dirs() {
        let colors_path = dir.join("colors.toml");
        let Some(contents) = read_bounded_utf8(&colors_path, MAX_COLORS_BYTES) else {
            continue;
        };
        let parent = dir.parent();
        let name = parent
            .and_then(|p| read_bounded_utf8(&p.join("theme.name"), MAX_META_BYTES))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let generation = parent
            .and_then(|p| read_bounded_utf8(&p.join("theme.generation"), MAX_META_BYTES))
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        if let Some(parsed) = parse_omarchy_colors(&contents, name, generation) {
            return Some(parsed);
        }
    }
    None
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

fn parse_flat_kv(src: &str) -> BTreeMap<String, String> {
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

fn parse_hex_color(raw: &str) -> Option<Color> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    let red = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let green = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let blue = u8::from_str_radix(&hex[4..6], 16).ok()?;
    let color = rgb(red, green, blue);
    if hex.len() == 8 {
        let alpha = u8::from_str_radix(&hex[6..8], 16).ok()?;
        return Some(color.alpha(f32::from(alpha) / 255.0));
    }
    Some(color)
}

/// Parses Omarchy `colors.toml` content into a complete UI [`Palette`].
#[must_use]
pub(crate) fn parse_omarchy_colors(
    src: &str,
    name: Option<String>,
    generation: Option<String>,
) -> Option<OmarchyTheme> {
    let kv = parse_flat_kv(src);
    let col = |key: &str| kv.get(key).and_then(|v| parse_hex_color(v));

    let bg = col("background")?;
    let foreground = col("foreground").or_else(|| col("bright_foreground"))?;
    let is_dark = match kv
        .get("mode")
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("light") => false,
        Some("dark") => true,
        _ => luminance(bg) < 0.25,
    };

    let text = col("bright_foreground")
        .or_else(|| col("light_foreground"))
        .unwrap_or(foreground);
    let text_muted = foreground;
    let text_subtle = col("dark_foreground").unwrap_or_else(|| mix_color(foreground, bg, 0.35));

    let dark_bg = col("dark_background");
    let darker_bg = col("darker_background");
    let lighter_bg = col("lighter_background");
    let selection = col("selection")
        .or(lighter_bg)
        .unwrap_or_else(|| mix_color(bg, text, 0.10));
    let muted = col("muted").unwrap_or_else(|| mix_color(bg, text, 0.22));

    let (sidebar, surface, surface_raised, sunken, pill, pill_hover, border, border_strong) =
        if is_dark {
            let side = dark_bg
                .or(darker_bg)
                .unwrap_or_else(|| mix_color(bg, Color::BLACK, 0.25));
            let sunk = darker_bg
                .or(dark_bg)
                .unwrap_or_else(|| mix_color(bg, Color::BLACK, 0.35));
            let surf =
                lighter_bg.map_or_else(|| mix_color(bg, text, 0.05), |lb| mix_color(bg, lb, 0.58));
            let raised = lighter_bg.unwrap_or(selection);
            let pl = selection;
            let pl_hover = mix_color(selection, muted, 0.45);
            let brd = mix_color(muted, bg, 0.35);
            (side, surf, raised, sunk, pl, pl_hover, brd, muted)
        } else {
            let side = dark_bg.unwrap_or_else(|| mix_color(bg, Color::BLACK, 0.05));
            let sunk = darker_bg
                .or(dark_bg)
                .unwrap_or_else(|| mix_color(bg, Color::BLACK, 0.08));
            let surf = lighter_bg.unwrap_or_else(|| mix_color(bg, Color::WHITE, 0.72));
            let raised = lighter_bg.unwrap_or(Color::WHITE);
            let pl = selection;
            let pl_hover = mix_color(selection, muted, 0.35);
            let brd = mix_color(muted, bg, 0.45);
            (side, surf, raised, sunk, pl, pl_hover, brd, muted)
        };

    let accent = col("accent")
        .or_else(|| col("blue"))
        .or_else(|| col("cyan"))
        .unwrap_or_else(|| rgb(0x7A, 0xA2, 0xF7));
    let ok = col("green").unwrap_or_else(|| rgb(0x4A, 0xDE, 0x80));
    let warn = col("yellow")
        .or_else(|| col("orange"))
        .unwrap_or_else(|| rgb(0xE0, 0xAF, 0x68));
    let danger = col("red").unwrap_or_else(|| rgb(0xF7, 0x76, 0x8E));

    let palette = Palette {
        is_dark,
        bg,
        sidebar,
        surface,
        surface_raised,
        sunken,
        pill,
        pill_hover,
        border,
        border_strong,
        text,
        text_muted,
        text_subtle,
        accent,
        accent_soft: accent.alpha(if is_dark { 0.16 } else { 0.13 }),
        accent_fg: contrast_fg(accent),
        ok,
        ok_soft: ok.alpha(if is_dark { 0.15 } else { 0.12 }),
        warn,
        warn_soft: warn.alpha(if is_dark { 0.15 } else { 0.12 }),
        danger,
        danger_soft: danger.alpha(if is_dark { 0.16 } else { 0.12 }),
        logo_blade: text,
        logo_bevel: text_muted,
        logo_handle: accent,
    };

    Some(OmarchyTheme {
        name,
        generation,
        is_dark,
        palette,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_omarchy_dark_colors_toml() {
        let tokyo = r##"
mode = "dark"
accent = "#7aa2f7"
selection = "#292e42"
muted = "#414868"
background = "#1a1b26"
dark_background = "#13141c"
darker_background = "#0e0e14"
lighter_background = "#24283b"
foreground = "#a9b1d6"
dark_foreground = "#565f89"
bright_foreground = "#c0caf5"
red = "#f7768e"
yellow = "#e0af68"
green = "#9ece6a"
"##;
        let parsed =
            parse_omarchy_colors(tokyo, Some("tokyo-night".into()), Some("123-456".into()))
                .expect("tokyo-night parses");
        assert!(parsed.is_dark);
        assert_eq!(parsed.name.as_deref(), Some("tokyo-night"));
        assert_eq!(parsed.palette.bg, rgb(0x1A, 0x1B, 0x26));
        assert_eq!(parsed.palette.sidebar, rgb(0x13, 0x14, 0x1C));
        assert_eq!(parsed.palette.accent, rgb(0x7A, 0xA2, 0xF7));
        assert_eq!(parsed.palette.text, rgb(0xC0, 0xCA, 0xF5));
        assert_eq!(parsed.palette.danger, rgb(0xF7, 0x76, 0x8E));
        // Dark contrast foreground should be dark against bright pastel blue #7aa2f7.
        assert!(luminance(parsed.palette.accent_fg) < 0.1);
    }

    #[test]
    fn parses_light_theme_with_minimal_keys_and_ignores_comments() {
        let light = r##"
# Comment line
mode = "light"
background = "#f5f6fa"
foreground = "#1f2335" # trailing comment
accent = "#2e7de9"
"##;
        let parsed = parse_omarchy_colors(light, Some("tokyo-day".into()), None)
            .expect("light theme parses");
        assert!(!parsed.is_dark);
        assert_eq!(parsed.palette.accent, rgb(0x2E, 0x7D, 0xE9));
        // Bright text on saturated blue accent.
        assert!(luminance(parsed.palette.accent_fg) > 0.8);
    }

    #[test]
    fn rejects_incomplete_or_malformed_hex() {
        assert!(
            parse_omarchy_colors("accent = \"#zzz\"\nbackground = \"#111111\"", None, None)
                .is_none()
        );
        assert!(parse_omarchy_colors("mode = \"dark\"", None, None).is_none());
    }
}
