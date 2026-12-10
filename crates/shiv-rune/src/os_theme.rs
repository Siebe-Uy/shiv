//! OS theme detection for Omarchy (`colors.toml` + `theme.name`/`theme.generation`).
//!
//! File reads are strictly confined to [`load_omarchy_theme`], which runs only inside background
//! workers (never on the UI event loop).

use std::collections::BTreeMap;

use rune::Color;
use shiv_app::omarchy::{parse_flat_kv, parse_hex_rgba, read_raw_omarchy_theme};

use crate::theme::{Palette, contrast_fg, luminance, mix_color, rgb};

/// Active Omarchy color theme parsed from the user's state/config directory.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct OmarchyTheme {
    pub(crate) name: Option<String>,
    pub(crate) generation: Option<String>,
    pub(crate) font: Option<String>,
    pub(crate) is_dark: bool,
    pub(crate) palette: Palette,
}

/// Worker body: reads the active Omarchy theme from disk when running under an Omarchy setup.
#[must_use]
pub(crate) fn load_omarchy_theme() -> Option<OmarchyTheme> {
    let raw = read_raw_omarchy_theme()?;
    build_omarchy_theme(&raw.kv, raw.name, raw.generation, raw.font)
}

fn parse_hex_color(raw: &str) -> Option<Color> {
    let c = parse_hex_rgba(raw)?;
    let base = rgb(c.r, c.g, c.b);
    if c.a < u8::MAX {
        Some(base.alpha(f32::from(c.a) / 255.0))
    } else {
        Some(base)
    }
}

/// Parses Omarchy `colors.toml` content into a complete UI [`Palette`].
#[must_use]
pub(crate) fn parse_omarchy_colors(
    src: &str,
    name: Option<String>,
    generation: Option<String>,
) -> Option<OmarchyTheme> {
    let kv = parse_flat_kv(src);
    let font = kv.get("font").cloned();
    build_omarchy_theme(&kv, name, generation, font)
}

fn build_omarchy_theme(
    kv: &BTreeMap<String, String>,
    name: Option<String>,
    generation: Option<String>,
    font: Option<String>,
) -> Option<OmarchyTheme> {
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
        font,
        is_dark,
        palette,
    })
}
