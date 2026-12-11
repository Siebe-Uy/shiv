//! Community theme definitions and semantic palette builders.

use rune::{Color, tok};

use super::{Palette, contrast_fg, hex_rgb, mix_color, rgb};

/// Bundled 5-band community theme definition (adapted from `opencode-rune`).
pub(crate) struct CommunityTheme {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) dark: [u32; 5],
    pub(crate) light: [u32; 5],
}

const fn band(sidebar: u32, stage: u32, surface: u32, primary: u32, accent: u32) -> [u32; 5] {
    [sidebar, stage, surface, primary, accent]
}

const fn ct(
    id: &'static str,
    name: &'static str,
    dark: [u32; 5],
    light: [u32; 5],
) -> CommunityTheme {
    CommunityTheme {
        id,
        name,
        dark,
        light,
    }
}

pub(crate) const COMMUNITY_THEMES: &[CommunityTheme] = &[
    ct(
        "oc-2",
        "OpenCode",
        band(0x16_1616, 0x24_2424, 0x2e_2e2e, 0xe4_e5e9, 0x3b_5cf6),
        band(0xf2_f2f2, 0xff_ffff, 0xee_eeee, 0x03_4cff, 0x17_1717),
    ),
    ct(
        "alabaster",
        "Alabaster",
        band(0x0e_1415, 0x1b_2122, 0x26_2d2e, 0x71_ade7, 0xcc_8bc9),
        band(0xe7_e7e7, 0xf7_f7f7, 0xdf_dfdf, 0x32_5cc0, 0x7a_3e9d),
    ),
    ct(
        "amoled",
        "AMOLED",
        band(0x00_0000, 0x0e_0e0e, 0x19_1919, 0xb3_88ff, 0xff_4081),
        band(0xe0_e0e0, 0xf0_f0f0, 0xd8_d8d8, 0x62_00ff, 0xff_0080),
    ),
    ct(
        "aura",
        "Aura",
        band(0x15_141b, 0x22_2129, 0x2e_2d35, 0xa2_77ff, 0xff_6767),
        band(0xe6_dff2, 0xf5_f0ff, 0xde_d8ea, 0x99_6df5, 0xd9_4f4f),
    ),
    ct(
        "ayu",
        "Ayu",
        band(0x0f_1419, 0x1c_2127, 0x27_2d32, 0x3f_b7e3, 0xf2_856f),
        band(0xee_eae3, 0xfd_faf4, 0xe6_e2da, 0x37_97b7, 0xdb_6b60),
    ),
    ct(
        "carbonfox",
        "Carbonfox",
        band(0x39_393a, 0x40_4041, 0x46_4647, 0x33_b1ff, 0xff_8389),
        band(0xe4_e4e4, 0xf4_f4f4, 0xdc_dcdc, 0x00_72c3, 0xda_1e28),
    ),
    ct(
        "catppuccin",
        "Catppuccin",
        band(0x1e_1e2e, 0x2a_2a3b, 0x33_3445, 0xb4_befe, 0xf3_8ba8),
        band(0xdf_e1e6, 0xef_f1f5, 0xd7_d9de, 0x69_7cf1, 0xd2_0f39),
    ),
    ct(
        "catppuccin-frappe",
        "Catppuccin Frappé",
        band(0x30_3446, 0x38_3c4e, 0x3e_4255, 0x8c_aaee, 0xf4_b8e4),
        band(0xdf_e1e6, 0xef_f1f5, 0xd7_d9de, 0x69_7cf1, 0xd2_0f39),
    ),
    ct(
        "catppuccin-macchiato",
        "Catppuccin Macchiato",
        band(0x24_273a, 0x2e_3145, 0x36_3a4e, 0x8a_adf4, 0xf5_bde6),
        band(0xdf_e1e6, 0xef_f1f5, 0xd7_d9de, 0x69_7cf1, 0xd2_0f39),
    ),
    ct(
        "cobalt2",
        "Cobalt2",
        band(0x19_3549, 0x22_3e52, 0x29_455a, 0x26_8af4, 0x2a_ffdf),
        band(0xea_f0f5, 0xff_ffff, 0xe1_e8ee, 0x00_66cc, 0x1a_9eb0),
    ),
    ct(
        "cursor",
        "Cursor",
        band(0x18_1818, 0x25_2525, 0x30_3030, 0x88_c0d0, 0x81_a1c1),
        band(0xec_ecec, 0xfc_fcfc, 0xe4_e4e4, 0x69_949f, 0x3c_7cab),
    ),
    ct(
        "cyberdream",
        "Cyberdream",
        band(0x16_181a, 0x23_2527, 0x2e_3033, 0x5e_a1ff, 0xbd_5eff),
        band(0xee_eff0, 0xff_ffff, 0xe6_e7e8, 0x00_57d1, 0xa0_18ff),
    ),
    ct(
        "dracula",
        "Dracula",
        band(0x1d_1e28, 0x29_2a34, 0x33_343f, 0xbd_93f9, 0xff_79c6),
        band(0xe8_e8e1, 0xf8_f8f2, 0xe0_e0d9, 0x7c_6bf5, 0xd1_6090),
    ),
    ct(
        "dune",
        "Dune",
        band(0x1b_1811, 0x28_251e, 0x33_3029, 0xe6_b450, 0xe8_835c),
        band(0xe8_dbbc, 0xf6_ebd2, 0xe1_d3b3, 0x82_5600, 0x96_3919),
    ),
    ct(
        "eink",
        "E-Ink",
        band(0x17_1716, 0x24_2423, 0x30_302f, 0xa8_a8ad, 0xc2_c2c7),
        band(0xdc_d9d1, 0xeb_e9e2, 0xd4_d1c9, 0x3b_3b3e, 0x4d_4d52),
    ),
    ct(
        "espresso",
        "Espresso",
        band(0x1e_1612, 0x2c_231f, 0x37_2e2a, 0xe0_9052, 0xd9_8ca3),
        band(0xe4_d4bf, 0xf1_e4d3, 0xdc_ccb7, 0x96_4b18, 0x7a_354e),
    ),
    ct(
        "everforest",
        "Everforest",
        band(0x2d_353b, 0x35_3d43, 0x3c_444a, 0xa7_c080, 0xd6_99b6),
        band(0xef_e6cf, 0xfd_f6e3, 0xe7_dec6, 0x81_9214, 0xd4_5fb0),
    ),
    ct(
        "flexoki",
        "Flexoki",
        band(0x10_0f0e, 0x1d_1c1b, 0x28_2726, 0xda_702c, 0x8b_7ec8),
        band(0xf0_ecdd, 0xff_fcf0, 0xe8_e4d5, 0x20_5ea6, 0xbc_5215),
    ),
    ct(
        "github",
        "GitHub",
        band(0x0d_1117, 0x1a_1e25, 0x25_2930, 0x58_a6ff, 0x39_c5cf),
        band(0xed_eff2, 0xff_ffff, 0xe5_e7ea, 0x09_69da, 0x1b_7c83),
    ),
    ct(
        "gruvbox",
        "Gruvbox",
        band(0x2a_2824, 0x34_322e, 0x3d_3b36, 0xfa_bd2f, 0xfb_4934),
        band(0xee_e1ad, 0xfb_f1c7, 0xe6_d9a4, 0xb5_7614, 0x9d_0006),
    ),
    ct(
        "kanagawa",
        "Kanagawa",
        band(0x1f_1f28, 0x2b_2b34, 0x35_353e, 0x7e_9cd8, 0xd2_7e99),
        band(0xe4_d9cb, 0xf2_e9de, 0xdc_d1c3, 0x2d_4f67, 0xba_6984),
    ),
    ct(
        "lucent-orng",
        "Lucent Orng",
        band(0x2a_1a15, 0x37_2621, 0x41_302b, 0xec_5b2b, 0xff_f7f1),
        band(0xf1_e5de, 0xff_f5f0, 0xe9_ddd6, 0xec_5b2b, 0xc9_4d24),
    ),
    ct(
        "material",
        "Material",
        band(0x26_3238, 0x2f_3b41, 0x36_4249, 0x82_aaff, 0x89_ddff),
        band(0xe6_ebed, 0xf7_fbfd, 0xde_e3e6, 0x61_82b8, 0x1f_9ba4),
    ),
    ct(
        "matrix",
        "Matrix",
        band(0x0a_0e0a, 0x17_1b17, 0x21_2621, 0x2e_ff6a, 0xc7_70ff),
        band(0xdd_e4d9, 0xee_f3ea, 0xd6_dcd0, 0x22_9a3f, 0xb6_5eec),
    ),
    ct(
        "mercury",
        "Mercury",
        band(0x17_1721, 0x24_242f, 0x2f_2f3a, 0x8d_a4f5, 0x77_becf),
        band(0xee_eef4, 0xff_ffff, 0xe6_e6ec, 0x52_66eb, 0x77_8cdb),
    ),
    ct(
        "modus",
        "Modus",
        band(0x00_0000, 0x0e_0e0e, 0x19_1919, 0x2f_afff, 0xb6_a0ff),
        band(0xef_efef, 0xff_ffff, 0xe7_e7e7, 0x00_31a9, 0x53_1ab6),
    ),
    ct(
        "monokai",
        "Monokai",
        band(0x27_2822, 0x31_332c, 0x3a_3b35, 0xa6_e22e, 0xf9_2672),
        band(0xee_e8d9, 0xfd_f8ec, 0xe6_e0d1, 0x5e_8b00, 0xd9_1c5c),
    ),
    ct(
        "nightowl",
        "Night Owl",
        band(0x01_1627, 0x0c_2436, 0x18_3042, 0x82_aaff, 0xf7_8c6c),
        band(0xe0_dfe7, 0xef_eff5, 0xd8_d8df, 0x48_76d6, 0xaa_0982),
    ),
    ct(
        "nord",
        "Nord",
        band(0x2e_3440, 0x36_3c48, 0x3d_434f, 0x88_c0d0, 0xd5_7780),
        band(0xdc_dfe5, 0xec_eff4, 0xd4_d7de, 0x5e_81ac, 0xbf_616a),
    ),
    ct(
        "one-dark",
        "One Dark",
        band(0x28_2c34, 0x32_363e, 0x39_3e46, 0x61_afef, 0x56_b6c2),
        band(0xe9_eaed, 0xf9_fafd, 0xe1_e2e5, 0x40_78f2, 0x01_84bc),
    ),
    ct(
        "onedarkpro",
        "One Dark Pro",
        band(0x1e_222a, 0x29_2d36, 0x33_3740, 0x61_afef, 0xe0_6c75),
        band(0xe4_e6eb, 0xf4_f6fa, 0xdc_dee3, 0x4d_85f9, 0xd8_5462),
    ),
    ct(
        "orng",
        "Orng",
        band(0x0a_0a0a, 0x17_1717, 0x21_2121, 0xec_5b2b, 0xff_f7f1),
        band(0xef_efef, 0xff_ffff, 0xe7_e7e7, 0xec_5b2b, 0xc9_4d24),
    ),
    ct(
        "osaka-jade",
        "Osaka Jade",
        band(0x11_1c18, 0x1e_2925, 0x28_3430, 0x2d_d5b7, 0x54_9e6a),
        band(0xe7_e5c8, 0xf6_f5dd, 0xdf_debf, 0x23_9881, 0x3d_7a52),
    ),
    ct(
        "oxocarbon",
        "Oxocarbon",
        band(0x16_1617, 0x23_2324, 0x2f_2f30, 0x33_b1ff, 0xbe_95ff),
        band(0xef_efef, 0xff_ffff, 0xe7_e7e7, 0x0f_62fe, 0x67_3ab7),
    ),
    ct(
        "palenight",
        "Palenight",
        band(0x29_2d3e, 0x32_3648, 0x3a_3e50, 0x82_aaff, 0x89_ddff),
        band(0xe8_eaf1, 0xf8_faff, 0xe0_e2e9, 0x49_76eb, 0x13_9aad),
    ),
    ct(
        "poimandres",
        "Poimandres",
        band(0x1b_1e28, 0x27_2a35, 0x31_343f, 0x5d_e4c7, 0xad_d7ff),
        band(0xd7_e0ed, 0xe8_f0fa, 0xcf_d9e5, 0x1a_6fb5, 0xa8_3b72),
    ),
    ct(
        "rosepine",
        "Rosé Pine",
        band(0x19_1724, 0x26_2432, 0x31_2f3d, 0xeb_bcba, 0x9c_cfd8),
        band(0xeb_e4db, 0xfa_f4ed, 0xe3_dcd3, 0xb4_637a, 0x28_6983),
    ),
    ct(
        "sakura",
        "Sakura",
        band(0x24_141f, 0x32_212c, 0x3d_2b37, 0xf2_6cb2, 0xd5_8cff),
        band(0xf0_d7e1, 0xfd_e8f0, 0xe9_cfd9, 0xc2_2575, 0x8f_2d8c),
    ),
    ct(
        "shadesofpurple",
        "Shades of Purple",
        band(0x1a_102b, 0x27_1e3a, 0x33_2946, 0xc7_92ff, 0xff_7ac6),
        band(0xe9_daf2, 0xf7_ebff, 0xe1_d2eb, 0x7a_5af8, 0xdc_4ab5),
    ),
    ct(
        "solarized",
        "Solarized",
        band(0x00_2b36, 0x0d_3641, 0x17_3f4b, 0x71_77ca, 0xdd_418a),
        band(0xef_e6cf, 0xfd_f6e3, 0xe7_dec6, 0x26_8bd2, 0xd3_3682),
    ),
    ct(
        "synthwave84",
        "Synthwave '84",
        band(0x26_2335, 0x31_2e40, 0x3a_374a, 0x36_f9f6, 0xb0_84eb),
        band(0xea_e9f0, 0xfa_f9ff, 0xe2_e1e9, 0x20_99ac, 0x9c_27b0),
    ),
    ct(
        "tokyonight",
        "Tokyo Night",
        band(0x1a_1b26, 0x26_2733, 0x31_323e, 0x7a_a2f7, 0xff_9e64),
        band(0xd1_d2d8, 0xe1_e2e7, 0xc9_cbd1, 0x2b_7ae6, 0xb1_5c00),
    ),
    ct(
        "vercel",
        "Vercel",
        band(0x00_0000, 0x0e_0e0e, 0x19_1919, 0x00_70f3, 0x8e_4ec6),
        band(0xef_efef, 0xff_ffff, 0xe7_e7e7, 0x00_70f3, 0x8e_4ec6),
    ),
    ct(
        "vesper",
        "Vesper",
        band(0x10_1010, 0x1d_1d1d, 0x28_2828, 0xff_c799, 0xff_8080),
        band(0xe4_e4e4, 0xf4_f4f4, 0xdc_dcdc, 0x9c_5319, 0xb3_2424),
    ),
    ct(
        "vscode",
        "VS Code",
        band(0x1f_1f1f, 0x2b_2b2b, 0x35_3535, 0x04_7ad6, 0xc5_86c0),
        band(0xef_efef, 0xff_ffff, 0xe7_e7e7, 0x00_5fb8, 0xaf_00db),
    ),
    ct(
        "witchhazel",
        "Witch Hazel",
        band(0x28_2236, 0x33_2d41, 0x3c_364b, 0xce_b1ff, 0xff_b8d1),
        band(0xe3_d5ef, 0xf1_e6fb, 0xdb_cde7, 0x73_2bc4, 0xad_1f73),
    ),
    ct(
        "zenburn",
        "Zenburn",
        band(0x3d_3d3a, 0x44_4441, 0x4a_4a47, 0xcc_9393, 0x7f_9f7f),
        band(0xef_efdc, 0xff_ffef, 0xe7_e7d3, 0x9c_4f4f, 0x47_6b47),
    ),
];

pub(super) fn community_palette(c: &CommunityTheme, dark: bool) -> Palette {
    let b = if dark { c.dark } else { c.light };
    let sidebar = hex_rgb(b[0]);
    let bg = hex_rgb(b[1]);
    let surface = hex_rgb(b[2]);
    let accent = hex_rgb(b[3]);
    let highlight = hex_rgb(b[4]);

    let base_ink = if dark {
        rgb(0xF3, 0xF5, 0xF8)
    } else {
        rgb(0x14, 0x16, 0x1A)
    };
    let text = mix_color(base_ink, accent, 0.04);
    let text_muted = mix_color(text, bg, 0.36);
    let text_subtle = mix_color(text, bg, 0.56);
    let surface_raised = mix_color(surface, text, if dark { 0.07 } else { 0.04 });
    let sunken = mix_color(bg, sidebar, 0.55);
    let pill = mix_color(surface, accent, 0.09);
    let pill_hover = mix_color(surface, accent, 0.16);
    let border = mix_color(surface, text, if dark { 0.16 } else { 0.15 });
    let border_strong = mix_color(surface, text, if dark { 0.28 } else { 0.26 });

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
        rgb(0xEF, 0x44, 0x44)
    } else {
        rgb(0xC8, 0x28, 0x29)
    };

    Palette {
        is_dark: dark,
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
        accent_soft: accent.alpha(if dark { 0.15 } else { 0.12 }),
        accent_fg: contrast_fg(accent),
        ok,
        ok_soft: ok.alpha(if dark { 0.14 } else { 0.11 }),
        warn,
        warn_soft: warn.alpha(if dark { 0.14 } else { 0.11 }),
        danger,
        danger_soft: danger.alpha(if dark { 0.16 } else { 0.12 }),
        logo_blade: text,
        logo_bevel: mix_color(text_muted, highlight, 0.2),
        logo_handle: accent,
    }
}

pub(super) fn os_native_palette(dark: bool, os_accent: Color) -> Palette {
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

pub(super) fn complock_palette(dark: bool) -> Palette {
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

pub(super) fn brass_noir_palette(dark: bool) -> Palette {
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

pub(super) fn cursed_jade_palette(dark: bool) -> Palette {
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

pub(super) fn deadchaps_palette(dark: bool) -> Palette {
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

pub(super) fn statlocker_palette(dark: bool) -> Palette {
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
