//! Color modes, curated themes, and semantic palettes for Shiv (Rune).

use rune::{Color, ColorScheme, tok};
use rune_kit::{Kit, StateColors, SwitchLook};

use crate::os_theme::OmarchyTheme;

/// User-selected window color mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ColorMode {
    System,
    #[default]
    Dark,
    Light,
}

impl ColorMode {
    pub(crate) const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub(crate) fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" => Self::System,
            "light" => Self::Light,
            _ => Self::Dark,
        }
    }

    pub(crate) const fn to_rune(self) -> ColorScheme {
        match self {
            Self::System => ColorScheme::System,
            Self::Dark => ColorScheme::Dark,
            Self::Light => ColorScheme::Light,
        }
    }

    pub(crate) const fn is_dark(self, system_dark: bool) -> bool {
        match self {
            Self::System => system_dark,
            Self::Dark => true,
            Self::Light => false,
        }
    }
}

/// Curated visual themes supported in both Dark and Light modes, plus `System` (OS / Omarchy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeId {
    System,
    #[default]
    BrassNoir,
    CompLock,
    Deadchaps,
    Statlocker,
    CursedJade,
}

impl ThemeId {
    pub(crate) const ALL: [Self; 6] = [
        Self::System,
        Self::BrassNoir,
        Self::CompLock,
        Self::Deadchaps,
        Self::Statlocker,
        Self::CursedJade,
    ];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::BrassNoir => "brass-noir",
            Self::CompLock => "complock",
            Self::Deadchaps => "deadchaps",
            Self::Statlocker => "statlocker",
            Self::CursedJade => "cursed-jade",
        }
    }

    pub(crate) fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" | "os" | "omarchy" => Self::System,
            "complock" | "manual" => Self::CompLock,
            "deadchaps" => Self::Deadchaps,
            "statlocker" => Self::Statlocker,
            "cursed-jade" | "jade" => Self::CursedJade,
            _ => Self::BrassNoir,
        }
    }
}

/// Live OS-level visual inputs queried by the active window & background Omarchy watcher.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SystemThemeCtx<'a> {
    pub(crate) system_dark: bool,
    pub(crate) os_accent: Color,
    pub(crate) omarchy: Option<&'a OmarchyTheme>,
}

/// Resolved linear-sRGB semantic color palette for one theme + dark/light mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Palette {
    pub(crate) is_dark: bool,
    pub(crate) bg: Color,
    pub(crate) sidebar: Color,
    pub(crate) surface: Color,
    pub(crate) surface_raised: Color,
    pub(crate) sunken: Color,
    pub(crate) pill: Color,
    pub(crate) pill_hover: Color,
    pub(crate) border: Color,
    pub(crate) border_strong: Color,
    pub(crate) text: Color,
    pub(crate) text_muted: Color,
    pub(crate) text_subtle: Color,
    pub(crate) accent: Color,
    pub(crate) accent_soft: Color,
    pub(crate) accent_fg: Color,
    pub(crate) ok: Color,
    pub(crate) ok_soft: Color,
    pub(crate) warn: Color,
    pub(crate) warn_soft: Color,
    pub(crate) danger: Color,
    pub(crate) danger_soft: Color,
    pub(crate) logo_blade: Color,
    pub(crate) logo_bevel: Color,
    pub(crate) logo_handle: Color,
}

fn srgb_channel(c: u8) -> f32 {
    let x = f32::from(c) / 255.0;
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// Converts sRGB byte components `(r, g, b)` to Rune linear-sRGB `Color`.
pub(crate) fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: srgb_channel(r),
        g: srgb_channel(g),
        b: srgb_channel(b),
        a: 1.0,
    }
}

/// Linearly blends two linear-sRGB colors by factor `t` clamped to `[0, 1]`.
pub(crate) fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let k = t.clamp(0.0, 1.0);
    let inv = 1.0 - k;
    Color {
        r: a.r * inv + b.r * k,
        g: a.g * inv + b.g * k,
        b: a.b * inv + b.b * k,
        a: a.a * inv + b.a * k,
    }
}

/// Relative luminance (Rec. 709 linear-sRGB) in `[0, 1]`.
pub(crate) fn luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// Returns crisp dark or light foreground ink for text painted atop `bg`.
pub(crate) fn contrast_fg(bg: Color) -> Color {
    if luminance(bg) > 0.34 {
        rgb(0x0D, 0x0E, 0x12)
    } else {
        rgb(0xFC, 0xFC, 0xFE)
    }
}

/// Resolves the active [`Palette`] for `theme`, `mode`, and live OS / Omarchy theme state.
pub(crate) fn resolve_palette(
    theme: ThemeId,
    mode: ColorMode,
    sys: &SystemThemeCtx<'_>,
) -> Palette {
    if theme == ThemeId::System {
        if let Some(om) = sys.omarchy {
            let want_dark = match mode {
                ColorMode::System => om.is_dark,
                ColorMode::Dark => true,
                ColorMode::Light => false,
            };
            if want_dark == om.is_dark {
                return om.palette;
            }
            return os_native_palette(want_dark, om.palette.accent);
        }
        return os_native_palette(mode.is_dark(sys.system_dark), sys.os_accent);
    }
    palette(theme, mode.is_dark(sys.system_dark))
}

/// Resolves the static [`Palette`] for `theme` and `dark`.
pub(crate) fn palette(theme: ThemeId, dark: bool) -> Palette {
    match theme {
        ThemeId::System => os_native_palette(dark, Color::TRANSPARENT),
        ThemeId::BrassNoir => brass_noir_palette(dark),
        ThemeId::CompLock => complock_palette(dark),
        ThemeId::Deadchaps => deadchaps_palette(dark),
        ThemeId::Statlocker => statlocker_palette(dark),
        ThemeId::CursedJade => cursed_jade_palette(dark),
    }
}

fn os_native_palette(dark: bool, os_accent: Color) -> Palette {
    let t = tok::theme(dark);
    let accent = if os_accent.a > 0.05 {
        os_accent
    } else {
        tok::accent(0, dark)
    };
    let ok = if dark {
        rgb(0x4A, 0xDE, 0x80)
    } else {
        rgb(0x16, 0x80, 0x3C)
    };
    let warn = if dark {
        rgb(0xF5, 0x9E, 0x0B)
    } else {
        rgb(0xB4, 0x53, 0x09)
    };
    let danger = if dark {
        rgb(0xF8, 0x71, 0x71)
    } else {
        rgb(0xC8, 0x28, 0x28)
    };
    let sidebar = if dark {
        mix_color(t.bg, Color::BLACK, 0.28)
    } else {
        mix_color(t.bg, t.separator, 0.22)
    };
    let sunken = if dark {
        mix_color(t.bg, Color::BLACK, 0.36)
    } else {
        mix_color(t.bg, t.separator, 0.30)
    };
    let surface_raised = if dark {
        mix_color(t.card, t.text, 0.06)
    } else {
        Color::WHITE
    };
    Palette {
        is_dark: dark,
        bg: t.bg,
        sidebar,
        surface: t.card,
        surface_raised,
        sunken,
        pill: t.control_track,
        pill_hover: t.hover,
        border: t.card_border,
        border_strong: t.separator,
        text: t.text,
        text_muted: t.text_secondary,
        text_subtle: mix_color(t.text_secondary, t.bg, 0.32),
        accent,
        accent_soft: accent.alpha(if dark { 0.16 } else { 0.13 }),
        accent_fg: contrast_fg(accent),
        ok,
        ok_soft: ok.alpha(if dark { 0.15 } else { 0.11 }),
        warn,
        warn_soft: warn.alpha(if dark { 0.15 } else { 0.12 }),
        danger,
        danger_soft: danger.alpha(if dark { 0.16 } else { 0.12 }),
        logo_blade: t.text,
        logo_bevel: t.text_secondary,
        logo_handle: accent,
    }
}

fn complock_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            bg: rgb(0x0F, 0x11, 0x14),
            sidebar: rgb(0x0B, 0x0D, 0x10),
            surface: rgb(0x16, 0x1A, 0x20),
            surface_raised: rgb(0x1D, 0x23, 0x2B),
            sunken: rgb(0x09, 0x0B, 0x0D),
            pill: rgb(0x1E, 0x24, 0x2D),
            pill_hover: rgb(0x28, 0x30, 0x3C),
            border: rgb(0x27, 0x2D, 0x36),
            border_strong: rgb(0x3B, 0x44, 0x52),
            text: rgb(0xF2, 0xF4, 0xF7),
            text_muted: rgb(0xA6, 0xB0, 0xBC),
            text_subtle: rgb(0x74, 0x80, 0x90),
            accent: rgb(0x38, 0xBD, 0xF8),
            accent_soft: rgb(0x38, 0xBD, 0xF8).alpha(0.15),
            accent_fg: rgb(0x09, 0x11, 0x16),
            ok: rgb(0x34, 0xD3, 0x99),
            ok_soft: rgb(0x34, 0xD3, 0x99).alpha(0.14),
            warn: rgb(0xE5, 0xB9, 0x69),
            warn_soft: rgb(0xE5, 0xB9, 0x69).alpha(0.14),
            danger: rgb(0xF8, 0x71, 0x71),
            danger_soft: rgb(0xF8, 0x71, 0x71).alpha(0.16),
            logo_blade: rgb(0xF2, 0xF4, 0xF7),
            logo_bevel: rgb(0xA6, 0xB0, 0xBC),
            logo_handle: rgb(0x38, 0xBD, 0xF8),
        }
    } else {
        Palette {
            is_dark: false,
            bg: rgb(0xF1, 0xF1, 0xEE),
            sidebar: rgb(0xE7, 0xE7, 0xE2),
            surface: rgb(0xFA, 0xFA, 0xF8),
            surface_raised: rgb(0xFF, 0xFF, 0xFF),
            sunken: rgb(0xE1, 0xE1, 0xDC),
            pill: rgb(0xEA, 0xEA, 0xE5),
            pill_hover: rgb(0xDF, 0xDF, 0xD8),
            border: rgb(0xC9, 0xC9, 0xC2),
            border_strong: rgb(0x8D, 0x8E, 0x88),
            text: rgb(0x11, 0x12, 0x10),
            text_muted: rgb(0x4A, 0x4C, 0x47),
            text_subtle: rgb(0x6E, 0x70, 0x6A),
            accent: rgb(0xFF, 0x4D, 0x00),
            accent_soft: rgb(0xFF, 0x4D, 0x00).alpha(0.12),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x0A, 0x70, 0x38),
            ok_soft: rgb(0x0A, 0x70, 0x38).alpha(0.11),
            warn: rgb(0xA8, 0x52, 0x00),
            warn_soft: rgb(0xA8, 0x52, 0x00).alpha(0.12),
            danger: rgb(0xB8, 0x24, 0x24),
            danger_soft: rgb(0xB8, 0x24, 0x24).alpha(0.12),
            logo_blade: rgb(0x2D, 0x31, 0x36),
            logo_bevel: rgb(0x11, 0x12, 0x10),
            logo_handle: rgb(0xFF, 0x4D, 0x00),
        }
    }
}

fn brass_noir_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            bg: rgb(0x12, 0x11, 0x10),
            sidebar: rgb(0x0B, 0x0A, 0x09),
            surface: rgb(0x1E, 0x1B, 0x17),
            surface_raised: rgb(0x2A, 0x26, 0x20),
            sunken: rgb(0x0B, 0x0A, 0x09),
            pill: rgb(0x26, 0x22, 0x1D),
            pill_hover: rgb(0x2A, 0x26, 0x20),
            border: rgb(0x3A, 0x35, 0x2D),
            border_strong: rgb(0x4E, 0x48, 0x3D),
            text: rgb(0xED, 0xE6, 0xD6),
            text_muted: rgb(0xA6, 0x9F, 0x90),
            text_subtle: rgb(0x85, 0x7D, 0x6F),
            accent: rgb(0xC9, 0xA4, 0x4C),
            accent_soft: rgb(0xC9, 0xA4, 0x4C).alpha(0.16),
            accent_fg: rgb(0x12, 0x11, 0x10),
            ok: rgb(0x6F, 0xBF, 0x9F),
            ok_soft: rgb(0x6F, 0xBF, 0x9F).alpha(0.15),
            warn: rgb(0xC9, 0xA4, 0x4C),
            warn_soft: rgb(0xC9, 0xA4, 0x4C).alpha(0.15),
            danger: rgb(0xE5, 0x63, 0x6B),
            danger_soft: rgb(0xE5, 0x63, 0x6B).alpha(0.16),
            logo_blade: rgb(0xED, 0xE6, 0xD6),
            logo_bevel: rgb(0xBF, 0xB7, 0xA4),
            logo_handle: rgb(0xC9, 0xA4, 0x4C),
        }
    } else {
        Palette {
            is_dark: false,
            bg: rgb(0xF6, 0xF2, 0xE8),
            sidebar: rgb(0xEC, 0xE6, 0xD8),
            surface: rgb(0xFF, 0xFF, 0xFF),
            surface_raised: rgb(0xFF, 0xFF, 0xFF),
            sunken: rgb(0xE6, 0xDF, 0xCE),
            pill: rgb(0xEC, 0xE6, 0xD8),
            pill_hover: rgb(0xE1, 0xD9, 0xC6),
            border: rgb(0xD9, 0xD1, 0xBF),
            border_strong: rgb(0xBD, 0xB3, 0xA0),
            text: rgb(0x12, 0x11, 0x10),
            text_muted: rgb(0x5E, 0x58, 0x4C),
            text_subtle: rgb(0x78, 0x71, 0x63),
            accent: rgb(0x9C, 0x7B, 0x2E),
            accent_soft: rgb(0xC9, 0xA4, 0x4C).alpha(0.18),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x2F, 0x7A, 0x5E),
            ok_soft: rgb(0x2F, 0x7A, 0x5E).alpha(0.12),
            warn: rgb(0x7A, 0x61, 0x28),
            warn_soft: rgb(0xC9, 0xA4, 0x4C).alpha(0.14),
            danger: rgb(0xB3, 0x30, 0x3A),
            danger_soft: rgb(0xB3, 0x30, 0x3A).alpha(0.12),
            logo_blade: rgb(0x2A, 0x26, 0x20),
            logo_bevel: rgb(0x12, 0x11, 0x10),
            logo_handle: rgb(0xC9, 0xA4, 0x4C),
        }
    }
}

fn cursed_jade_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            bg: rgb(0x0C, 0x12, 0x14),
            sidebar: rgb(0x08, 0x0D, 0x0E),
            surface: rgb(0x13, 0x1D, 0x20),
            surface_raised: rgb(0x1B, 0x29, 0x2D),
            sunken: rgb(0x07, 0x0B, 0x0C),
            pill: rgb(0x18, 0x25, 0x29),
            pill_hover: rgb(0x22, 0x33, 0x38),
            border: rgb(0x26, 0x39, 0x3F),
            border_strong: rgb(0x3D, 0x58, 0x61),
            text: rgb(0xEB, 0xF4, 0xF3),
            text_muted: rgb(0x94, 0xAE, 0xA9),
            text_subtle: rgb(0x64, 0x7E, 0x7C),
            accent: rgb(0x2D, 0xD4, 0xBF),
            accent_soft: rgb(0x2D, 0xD4, 0xBF).alpha(0.16),
            accent_fg: rgb(0x06, 0x15, 0x13),
            ok: rgb(0x4A, 0xDE, 0x80),
            ok_soft: rgb(0x4A, 0xDE, 0x80).alpha(0.15),
            warn: rgb(0xF5, 0x9E, 0x0B),
            warn_soft: rgb(0xF5, 0x9E, 0x0B).alpha(0.15),
            danger: rgb(0xFB, 0x71, 0x85),
            danger_soft: rgb(0xFB, 0x71, 0x85).alpha(0.16),
            logo_blade: rgb(0xEB, 0xF4, 0xF3),
            logo_bevel: rgb(0x94, 0xAE, 0xA9),
            logo_handle: rgb(0x2D, 0xD4, 0xBF),
        }
    } else {
        Palette {
            is_dark: false,
            bg: rgb(0xEE, 0xF4, 0xF2),
            sidebar: rgb(0xE2, 0xEC, 0xE9),
            surface: rgb(0xF9, 0xFC, 0xFB),
            surface_raised: rgb(0xFF, 0xFF, 0xFF),
            sunken: rgb(0xDA, 0xE7, 0xE3),
            pill: rgb(0xE4, 0xEF, 0xEB),
            pill_hover: rgb(0xD5, 0xE4, 0xDF),
            border: rgb(0xB9, 0xCF, 0xC8),
            border_strong: rgb(0x7F, 0xA0, 0x96),
            text: rgb(0x10, 0x20, 0x1E),
            text_muted: rgb(0x47, 0x63, 0x5E),
            text_subtle: rgb(0x68, 0x83, 0x7E),
            accent: rgb(0x0F, 0x76, 0x6E),
            accent_soft: rgb(0x0F, 0x76, 0x6E).alpha(0.12),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x15, 0x80, 0x3D),
            ok_soft: rgb(0x15, 0x80, 0x3D).alpha(0.11),
            warn: rgb(0xB4, 0x53, 0x09),
            warn_soft: rgb(0xB4, 0x53, 0x09).alpha(0.12),
            danger: rgb(0xBE, 0x12, 0x3C),
            danger_soft: rgb(0xBE, 0x12, 0x3C).alpha(0.12),
            logo_blade: rgb(0x1F, 0x35, 0x32),
            logo_bevel: rgb(0x10, 0x20, 0x1E),
            logo_handle: rgb(0x0F, 0x76, 0x6E),
        }
    }
}

fn deadchaps_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            bg: rgb(0x0A, 0x0A, 0x0A),
            sidebar: rgb(0x05, 0x05, 0x06),
            surface: rgb(0x14, 0x14, 0x15),
            surface_raised: rgb(0x1E, 0x1E, 0x20),
            sunken: rgb(0x0E, 0x0E, 0x10),
            pill: rgb(0x1E, 0x1E, 0x22),
            pill_hover: rgb(0x28, 0x26, 0x30),
            border: rgb(0x30, 0x2F, 0x36),
            border_strong: rgb(0x46, 0x42, 0x52),
            text: rgb(0xFF, 0xFF, 0xFF),
            text_muted: rgb(0xC6, 0xC6, 0xCF),
            text_subtle: rgb(0x8E, 0x8E, 0x98),
            accent: rgb(0x8B, 0x5C, 0xF6),
            accent_soft: rgb(0x8B, 0x5C, 0xF6).alpha(0.18),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x4A, 0xDE, 0x80),
            ok_soft: rgb(0x4A, 0xDE, 0x80).alpha(0.14),
            warn: rgb(0xFB, 0xBF, 0x24),
            warn_soft: rgb(0xFB, 0xBF, 0x24).alpha(0.14),
            danger: rgb(0xEF, 0x44, 0x44),
            danger_soft: rgb(0xEF, 0x44, 0x44).alpha(0.16),
            logo_blade: rgb(0xFF, 0xFF, 0xFF),
            logo_bevel: rgb(0xC7, 0x7D, 0xFF),
            logo_handle: rgb(0x9D, 0x4E, 0xDD),
        }
    } else {
        Palette {
            is_dark: false,
            bg: rgb(0xF6, 0xF5, 0xFB),
            sidebar: rgb(0xEC, 0xE9, 0xF6),
            surface: rgb(0xFF, 0xFF, 0xFF),
            surface_raised: rgb(0xF3, 0xF0, 0xFC),
            sunken: rgb(0xE6, 0xE2, 0xF2),
            pill: rgb(0xEA, 0xE5, 0xF7),
            pill_hover: rgb(0xDF, 0xD7, 0xF2),
            border: rgb(0xD3, 0xCB, 0xE8),
            border_strong: rgb(0xA6, 0x96, 0xCC),
            text: rgb(0x16, 0x13, 0x21),
            text_muted: rgb(0x4D, 0x47, 0x62),
            text_subtle: rgb(0x70, 0x69, 0x86),
            accent: rgb(0x7C, 0x3A, 0xED),
            accent_soft: rgb(0x7C, 0x3A, 0xED).alpha(0.12),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x15, 0x80, 0x3D),
            ok_soft: rgb(0x15, 0x80, 0x3D).alpha(0.11),
            warn: rgb(0xB4, 0x53, 0x09),
            warn_soft: rgb(0xB4, 0x53, 0x09).alpha(0.12),
            danger: rgb(0xDC, 0x26, 0x26),
            danger_soft: rgb(0xDC, 0x26, 0x26).alpha(0.12),
            logo_blade: rgb(0x27, 0x21, 0x3A),
            logo_bevel: rgb(0x9D, 0x4E, 0xDD),
            logo_handle: rgb(0x7C, 0x3A, 0xED),
        }
    }
}

fn statlocker_palette(dark: bool) -> Palette {
    if dark {
        Palette {
            is_dark: true,
            bg: rgb(0x0A, 0x0A, 0x0A),
            sidebar: rgb(0x06, 0x07, 0x07),
            surface: rgb(0x12, 0x12, 0x12),
            surface_raised: rgb(0x1C, 0x1C, 0x1C),
            sunken: rgb(0x18, 0x18, 0x18),
            pill: rgb(0x1C, 0x20, 0x1D),
            pill_hover: rgb(0x25, 0x2B, 0x27),
            border: rgb(0x2B, 0x30, 0x2D),
            border_strong: rgb(0x3D, 0x4B, 0x42),
            text: rgb(0xF7, 0xFA, 0xFC),
            text_muted: rgb(0xB8, 0xBE, 0xBA),
            text_subtle: rgb(0x82, 0x8B, 0x85),
            accent: rgb(0x69, 0xE7, 0x99),
            accent_soft: rgb(0x69, 0xE7, 0x99).alpha(0.14),
            accent_fg: rgb(0x0A, 0x12, 0x0D),
            ok: rgb(0x5C, 0xC9, 0x7A),
            ok_soft: rgb(0x5C, 0xC9, 0x7A).alpha(0.14),
            warn: rgb(0xD4, 0xA8, 0x53),
            warn_soft: rgb(0xD4, 0xA8, 0x53).alpha(0.14),
            danger: rgb(0xE0, 0x57, 0x4F),
            danger_soft: rgb(0xE0, 0x57, 0x4F).alpha(0.16),
            logo_blade: rgb(0xF7, 0xFA, 0xFC),
            logo_bevel: rgb(0xA0, 0xA0, 0xA0),
            logo_handle: rgb(0x69, 0xE7, 0x99),
        }
    } else {
        Palette {
            is_dark: false,
            bg: rgb(0xF2, 0xF7, 0xF4),
            sidebar: rgb(0xE5, 0xEE, 0xE8),
            surface: rgb(0xFF, 0xFF, 0xFF),
            surface_raised: rgb(0xEC, 0xF4, 0xEF),
            sunken: rgb(0xDD, 0xE8, 0xE1),
            pill: rgb(0xE3, 0xEE, 0xE7),
            pill_hover: rgb(0xD4, 0xE3, 0xDA),
            border: rgb(0xC2, 0xD4, 0xC8),
            border_strong: rgb(0x88, 0xA6, 0x92),
            text: rgb(0x10, 0x1A, 0x14),
            text_muted: rgb(0x45, 0x58, 0x4C),
            text_subtle: rgb(0x66, 0x7A, 0x6E),
            accent: rgb(0x1D, 0x7A, 0x49),
            accent_soft: rgb(0x1D, 0x7A, 0x49).alpha(0.12),
            accent_fg: rgb(0xFF, 0xFF, 0xFF),
            ok: rgb(0x15, 0x80, 0x3D),
            ok_soft: rgb(0x15, 0x80, 0x3D).alpha(0.11),
            warn: rgb(0xA6, 0x6F, 0x14),
            warn_soft: rgb(0xA6, 0x6F, 0x14).alpha(0.12),
            danger: rgb(0xC2, 0x39, 0x33),
            danger_soft: rgb(0xC2, 0x39, 0x33).alpha(0.12),
            logo_blade: rgb(0x18, 0x2A, 0x1F),
            logo_bevel: rgb(0x37, 0x69, 0x47),
            logo_handle: rgb(0x1D, 0x7A, 0x49),
        }
    }
}

/// Miniswatch strip rendered inside Settings theme cards using live OS / Omarchy context.
pub(crate) fn preview_swatches(
    theme: ThemeId,
    mode: ColorMode,
    sys: &SystemThemeCtx<'_>,
) -> [Color; 4] {
    let p = resolve_palette(theme, mode, sys);
    [p.bg, p.surface, p.accent, p.ok]
}

/// Builds a skinned `rune_kit::Kit` matching `p` for built-in controls.
pub(crate) fn kit_for(p: &Palette) -> Kit {
    let mut kit = Kit::neutral(p.is_dark);
    kit.motion.control = rune::Spring::new(0.10, 0.0);
    kit.motion.overlay = rune::Spring::new(0.10, 0.0);
    kit.motion.disclosure = rune::Spring::new(0.12, 0.0);
    let c = &mut kit.c;
    c.page = p.bg;
    c.bg_base = p.surface;
    c.bg_deep = p.sunken;
    c.layer_01 = p.sidebar;
    c.layer_02 = p.pill;
    c.layer_03 = p.pill_hover;
    c.layer_04 = p.surface_raised;
    c.bg_button_neutral = p.pill;
    c.bg_accent = p.accent;
    c.submit_fg = p.accent_fg;
    c.submit_icon = p.accent_fg;
    c.text_base = p.text;
    c.text_strong = p.text;
    c.text_muted = p.text_muted;
    c.text_weak = p.text_muted;
    c.text_faint = p.text_subtle;
    c.text_accent = p.accent;
    c.icon_base = p.text;
    c.icon_muted = p.text_muted;
    c.icon_faint = p.text_subtle;
    c.icon_accent = p.accent;
    c.border_muted = p.border;
    c.border_base = p.border;
    c.border_weak = p.border;
    c.border_strong = p.border_strong;
    c.border_hover = p.border_strong;
    c.border_focus = p.accent;
    c.border_active = p.accent;
    c.hover = p.pill_hover;
    c.pressed = p.surface_raised;
    c.knob = p.text_muted;
    c.knob_on = p.accent_fg;
    c.surface_base = p.pill;
    c.surface_weak = p.sunken;
    c.surface_hover = p.pill_hover;
    c.surface_raised = p.surface_raised;
    c.surface_raised_base = p.surface_raised;
    c.surface_raised_hover = p.pill_hover;
    c.success = StateColors {
        bg: p.ok_soft,
        fg: p.ok,
        border: p.ok.alpha(0.45),
        icon: p.ok,
    };
    c.warning = StateColors {
        bg: p.warn_soft,
        fg: p.warn,
        border: p.warn.alpha(0.45),
        icon: p.warn,
    };
    c.danger = StateColors {
        bg: p.danger_soft,
        fg: p.danger,
        border: p.danger.alpha(0.45),
        icon: p.danger,
    };
    c.info = StateColors {
        bg: p.accent_soft,
        fg: p.accent,
        border: p.accent.alpha(0.45),
        icon: p.accent,
    };
    c.std_border = p.border_strong;
    c.std_icon = p.text_muted;
    c.std_icon_strong = p.text;
    c.std_text = p.text;
    let flat_switch = SwitchLook::flat(&kit);
    kit.metrics.switch_look = Some(SwitchLook {
        track_border: 1.0,
        track_border_off: p.border_strong,
        track_border_on: p.accent,
        ..flat_switch
    });
    kit
}
