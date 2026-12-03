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

#[rustfmt::skip]
const SRGB_LUT: [f32; 256] = [
    f32::from_bits(0x0000_0000), f32::from_bits(0x399f_22b4), f32::from_bits(0x3a1f_22b4), f32::from_bits(0x3a6e_b40e),
    f32::from_bits(0x3a9f_22b4), f32::from_bits(0x3ac6_eb61), f32::from_bits(0x3aee_b40e), f32::from_bits(0x3b0b_3e5d),
    f32::from_bits(0x3b1f_22b4), f32::from_bits(0x3b33_070a), f32::from_bits(0x3b46_eb61), f32::from_bits(0x3b5b_518e),
    f32::from_bits(0x3b70_f18f), f32::from_bits(0x3b83_e1c6), f32::from_bits(0x3b8f_e616), f32::from_bits(0x3b9c_87fd),
    f32::from_bits(0x3ba9_c9b6), f32::from_bits(0x3bb7_ad6f), f32::from_bits(0x3bc6_354a), f32::from_bits(0x3bd5_6360),
    f32::from_bits(0x3be5_39c1), f32::from_bits(0x3bf5_ba71), f32::from_bits(0x3c03_73b6), f32::from_bits(0x3c0c_6153),
    f32::from_bits(0x3c15_a705), f32::from_bits(0x3c1f_45be), f32::from_bits(0x3c29_3e6b), f32::from_bits(0x3c33_91f7),
    f32::from_bits(0x3c3e_4149), f32::from_bits(0x3c49_4d44), f32::from_bits(0x3c54_b6c9), f32::from_bits(0x3c60_7eb4),
    f32::from_bits(0x3c6c_a5df), f32::from_bits(0x3c79_2d22), f32::from_bits(0x3c83_0aa9), f32::from_bits(0x3c89_af9f),
    f32::from_bits(0x3c90_85dc), f32::from_bits(0x3c97_8dc6), f32::from_bits(0x3c9e_c7c2), f32::from_bits(0x3ca6_3433),
    f32::from_bits(0x3cad_d37d), f32::from_bits(0x3cb5_a602), f32::from_bits(0x3cbd_ac21), f32::from_bits(0x3cc5_e63a),
    f32::from_bits(0x3cce_54ac), f32::from_bits(0x3cd6_f7d5), f32::from_bits(0x3cdf_d010), f32::from_bits(0x3ce8_ddba),
    f32::from_bits(0x3cf2_212d), f32::from_bits(0x3cfb_9ac3), f32::from_bits(0x3d02_a56a), f32::from_bits(0x3d07_98dd),
    f32::from_bits(0x3d0c_a7e6), f32::from_bits(0x3d11_d2af), f32::from_bits(0x3d17_1964), f32::from_bits(0x3d1c_7c30),
    f32::from_bits(0x3d21_fb3c), f32::from_bits(0x3d27_96b2), f32::from_bits(0x3d2d_4ebb), f32::from_bits(0x3d33_2381),
    f32::from_bits(0x3d39_152b), f32::from_bits(0x3d3f_23e4), f32::from_bits(0x3d45_4fd2), f32::from_bits(0x3d4b_991d),
    f32::from_bits(0x3d51_ffec), f32::from_bits(0x3d58_8468), f32::from_bits(0x3d5f_26b6), f32::from_bits(0x3d65_e6fd),
    f32::from_bits(0x3d6c_c563), f32::from_bits(0x3d73_c20e), f32::from_bits(0x3d7a_dd24), f32::from_bits(0x3d81_0b65),
    f32::from_bits(0x3d84_b793), f32::from_bits(0x3d88_732e), f32::from_bits(0x3d8c_3e48), f32::from_bits(0x3d90_18f4),
    f32::from_bits(0x3d94_0344), f32::from_bits(0x3d97_fd49), f32::from_bits(0x3d9c_0715), f32::from_bits(0x3da0_20ba),
    f32::from_bits(0x3da4_4a4a), f32::from_bits(0x3da8_83d6), f32::from_bits(0x3dac_cd6f), f32::from_bits(0x3db1_2727),
    f32::from_bits(0x3db5_910f), f32::from_bits(0x3dba_0b38), f32::from_bits(0x3dbe_95b3), f32::from_bits(0x3dc3_3090),
    f32::from_bits(0x3dc7_dbe0), f32::from_bits(0x3dcc_97b4), f32::from_bits(0x3dd1_641d), f32::from_bits(0x3dd6_412b),
    f32::from_bits(0x3ddb_2eee), f32::from_bits(0x3de0_2d76), f32::from_bits(0x3de5_3cd4), f32::from_bits(0x3dea_5d18),
    f32::from_bits(0x3def_8e51), f32::from_bits(0x3df4_d090), f32::from_bits(0x3dfa_23e5), f32::from_bits(0x3dff_885e),
    f32::from_bits(0x3e02_7f06), f32::from_bits(0x3e05_427f), f32::from_bits(0x3e08_0ea2), f32::from_bits(0x3e0a_e377),
    f32::from_bits(0x3e0d_c104), f32::from_bits(0x3e10_a753), f32::from_bits(0x3e13_966a), f32::from_bits(0x3e16_8e51),
    f32::from_bits(0x3e19_8f0f), f32::from_bits(0x3e1c_98ac), f32::from_bits(0x3e1f_ab30), f32::from_bits(0x3e22_c6a1),
    f32::from_bits(0x3e25_eb07), f32::from_bits(0x3e29_186a), f32::from_bits(0x3e2c_4ed0), f32::from_bits(0x3e2f_8e42),
    f32::from_bits(0x3e32_d6c5), f32::from_bits(0x3e36_2862), f32::from_bits(0x3e39_831f), f32::from_bits(0x3e3c_e703),
    f32::from_bits(0x3e40_5417), f32::from_bits(0x3e43_ca60), f32::from_bits(0x3e47_49e6), f32::from_bits(0x3e4a_d2af),
    f32::from_bits(0x3e4e_64c3), f32::from_bits(0x3e52_0029), f32::from_bits(0x3e55_a4e7), f32::from_bits(0x3e59_5305),
    f32::from_bits(0x3e5d_0a89), f32::from_bits(0x3e60_cb7a), f32::from_bits(0x3e64_95df), f32::from_bits(0x3e68_69be),
    f32::from_bits(0x3e6c_471f), f32::from_bits(0x3e70_2e07), f32::from_bits(0x3e74_1e7e), f32::from_bits(0x3e78_188b),
    f32::from_bits(0x3e7c_1c33), f32::from_bits(0x3e80_14bf), f32::from_bits(0x3e82_2039), f32::from_bits(0x3e84_308b),
    f32::from_bits(0x3e86_45b8), f32::from_bits(0x3e88_5fc3), f32::from_bits(0x3e8a_7eb0), f32::from_bits(0x3e8c_a281),
    f32::from_bits(0x3e8e_cb3b), f32::from_bits(0x3e90_f8df), f32::from_bits(0x3e93_2b72), f32::from_bits(0x3e95_62f6),
    f32::from_bits(0x3e97_9f6f), f32::from_bits(0x3e99_e0e0), f32::from_bits(0x3e9c_274c), f32::from_bits(0x3e9e_72b6),
    f32::from_bits(0x3ea0_c321), f32::from_bits(0x3ea3_1890), f32::from_bits(0x3ea5_7307), f32::from_bits(0x3ea7_d288),
    f32::from_bits(0x3eaa_3716), f32::from_bits(0x3eac_a0b6), f32::from_bits(0x3eaf_0f68), f32::from_bits(0x3eb1_8332),
    f32::from_bits(0x3eb3_fc15), f32::from_bits(0x3eb6_7a14), f32::from_bits(0x3eb8_fd34), f32::from_bits(0x3ebb_8576),
    f32::from_bits(0x3ebe_12de), f32::from_bits(0x3ec0_a56e), f32::from_bits(0x3ec3_3d2a), f32::from_bits(0x3ec5_da14),
    f32::from_bits(0x3ec8_7c30), f32::from_bits(0x3ecb_2380), f32::from_bits(0x3ecd_d008), f32::from_bits(0x3ed0_81ca),
    f32::from_bits(0x3ed3_38c9), f32::from_bits(0x3ed5_f508), f32::from_bits(0x3ed8_b68a), f32::from_bits(0x3edb_7d52),
    f32::from_bits(0x3ede_4963), f32::from_bits(0x3ee1_1abf), f32::from_bits(0x3ee3_f169), f32::from_bits(0x3ee6_cd65),
    f32::from_bits(0x3ee9_aeb5), f32::from_bits(0x3eec_955b), f32::from_bits(0x3eef_815c), f32::from_bits(0x3ef2_72b8),
    f32::from_bits(0x3ef5_6974), f32::from_bits(0x3ef8_6593), f32::from_bits(0x3efb_6716), f32::from_bits(0x3efe_6e00),
    f32::from_bits(0x3f00_bd2b), f32::from_bits(0x3f02_460c), f32::from_bits(0x3f03_d1a5), f32::from_bits(0x3f05_5ff7),
    f32::from_bits(0x3f06_f104), f32::from_bits(0x3f08_84cd), f32::from_bits(0x3f0a_1b54), f32::from_bits(0x3f0b_b499),
    f32::from_bits(0x3f0d_509f), f32::from_bits(0x3f0e_ef65), f32::from_bits(0x3f10_90ef), f32::from_bits(0x3f12_353d),
    f32::from_bits(0x3f13_dc50), f32::from_bits(0x3f15_862a), f32::from_bits(0x3f17_32cc), f32::from_bits(0x3f18_e237),
    f32::from_bits(0x3f1a_946e), f32::from_bits(0x3f1c_4970), f32::from_bits(0x3f1e_0140), f32::from_bits(0x3f1f_bbde),
    f32::from_bits(0x3f21_794d), f32::from_bits(0x3f23_398c), f32::from_bits(0x3f24_fc9f), f32::from_bits(0x3f26_c285),
    f32::from_bits(0x3f28_8b41), f32::from_bits(0x3f2a_56d2), f32::from_bits(0x3f2c_253c), f32::from_bits(0x3f2d_f67f),
    f32::from_bits(0x3f2f_ca9c), f32::from_bits(0x3f31_a194), f32::from_bits(0x3f33_7b6a), f32::from_bits(0x3f35_581d),
    f32::from_bits(0x3f37_37b0), f32::from_bits(0x3f39_1a24), f32::from_bits(0x3f3a_ff7a), f32::from_bits(0x3f3c_e7b2),
    f32::from_bits(0x3f3e_d2cf), f32::from_bits(0x3f40_c0d2), f32::from_bits(0x3f42_b1bc), f32::from_bits(0x3f44_a58e),
    f32::from_bits(0x3f46_9c49), f32::from_bits(0x3f48_95ef), f32::from_bits(0x3f4a_9280), f32::from_bits(0x3f4c_91ff),
    f32::from_bits(0x3f4e_946c), f32::from_bits(0x3f50_99c9), f32::from_bits(0x3f52_a216), f32::from_bits(0x3f54_ad56),
    f32::from_bits(0x3f56_bb88), f32::from_bits(0x3f58_ccaf), f32::from_bits(0x3f5a_e0cc), f32::from_bits(0x3f5c_f7df),
    f32::from_bits(0x3f5f_11ea), f32::from_bits(0x3f61_2eef), f32::from_bits(0x3f63_4eee), f32::from_bits(0x3f65_71e9),
    f32::from_bits(0x3f67_97e0), f32::from_bits(0x3f69_c0d5), f32::from_bits(0x3f6b_ecca), f32::from_bits(0x3f6e_1bbf),
    f32::from_bits(0x3f70_4db5), f32::from_bits(0x3f72_82ae), f32::from_bits(0x3f74_baab), f32::from_bits(0x3f76_f5ae),
    f32::from_bits(0x3f79_33b6), f32::from_bits(0x3f7b_74c6), f32::from_bits(0x3f7d_b8de), f32::from_bits(0x3f80_0000),
];

const fn srgb_channel(c: u8) -> f32 {
    SRGB_LUT[c as usize]
}

/// Converts sRGB byte components `(r, g, b)` to Rune linear-sRGB `Color`.
pub(crate) const fn rgb(r: u8, g: u8, b: u8) -> Color {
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

#[derive(Clone, Copy, PartialEq, Eq)]
struct ThemeCacheKey {
    theme: ThemeId,
    mode: ColorMode,
    system_dark: bool,
    os_accent_bits: [u32; 4],
}

/// Cached resolved palette and `rune_kit::Kit` for the active window theme inputs.
pub(crate) struct CachedTheme {
    key: ThemeCacheKey,
    omarchy: Option<OmarchyTheme>,
    palette: Palette,
    kit: Kit,
}

/// Resolves and caches the active [`Palette`] and [`Kit`] when theme inputs are unchanged.
pub(crate) fn resolve_cached(
    cache: &std::cell::RefCell<Option<CachedTheme>>,
    theme: ThemeId,
    mode: ColorMode,
    sys: &SystemThemeCtx<'_>,
) -> (Palette, Kit) {
    let key = ThemeCacheKey {
        theme,
        mode,
        system_dark: sys.system_dark,
        os_accent_bits: [
            sys.os_accent.r.to_bits(),
            sys.os_accent.g.to_bits(),
            sys.os_accent.b.to_bits(),
            sys.os_accent.a.to_bits(),
        ],
    };
    let mut slot = cache.borrow_mut();
    if let Some(hit) = slot
        .as_ref()
        .filter(|c| c.key == key && c.omarchy.as_ref() == sys.omarchy)
    {
        return (hit.palette, hit.kit.clone());
    }
    let palette = resolve_palette(theme, mode, sys);
    let kit = kit_for(&palette);
    *slot = Some(CachedTheme {
        key,
        omarchy: sys.omarchy.cloned(),
        palette,
        kit: kit.clone(),
    });
    (palette, kit)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_lut_matches_formula() {
        for c in 0..=u8::MAX {
            let x = f32::from(c) / 255.0;
            let expected = if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            };
            assert!(
                (srgb_channel(c) - expected).abs() < 1e-6,
                "sRGB LUT mismatch at {c}"
            );
        }
    }
}
