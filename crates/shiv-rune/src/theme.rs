//! Color modes, curated themes, and semantic palettes for Shiv (Rune).

use rune::{Color, ColorScheme, tok};
use rune_kit::{Kit, StateColors, SwitchLook};

use crate::os_theme::OmarchyTheme;

/// Default UI sans and monospace font stacks (with CJK fallbacks).
pub(crate) const DEFAULT_SANS_FAMILY: &str =
    "Inter, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, Liberation Sans, sans-serif";
pub(crate) const DEFAULT_MONO_FAMILY: &str = "JetBrains Mono, IBM Plex Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans Mono CJK JP, monospace";

/// User-selected UI font family (`System` follows Omarchy's active font when available).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FontChoice {
    #[default]
    System,
    Inter,
    SystemSans,
    IbmPlexSans,
    Geist,
    JetBrainsMono,
    CommitMono,
}

impl FontChoice {
    pub(crate) const ALL: [Self; 7] = [
        Self::System,
        Self::Inter,
        Self::SystemSans,
        Self::IbmPlexSans,
        Self::Geist,
        Self::JetBrainsMono,
        Self::CommitMono,
    ];

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Inter => "inter",
            Self::SystemSans => "system-sans",
            Self::IbmPlexSans => "ibm-plex-sans",
            Self::Geist => "geist",
            Self::JetBrainsMono => "jetbrains-mono",
            Self::CommitMono => "commit-mono",
        }
    }

    pub(crate) fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "inter" => Self::Inter,
            "system-sans" | "os" => Self::SystemSans,
            "ibm-plex-sans" | "plex" => Self::IbmPlexSans,
            "geist" => Self::Geist,
            "jetbrains-mono" | "jetbrains" => Self::JetBrainsMono,
            "commit-mono" | "commit" => Self::CommitMono,
            _ => Self::System,
        }
    }

    pub(crate) const fn fixed_label(self) -> Option<&'static str> {
        match self {
            Self::System => None,
            Self::Inter => Some("Inter"),
            Self::SystemSans => Some("System UI"),
            Self::IbmPlexSans => Some("IBM Plex Sans"),
            Self::Geist => Some("Geist"),
            Self::JetBrainsMono => Some("JetBrains Mono"),
            Self::CommitMono => Some("Commit Mono"),
        }
    }
}

fn intern_font_stack(prefix: &str, fallback: &'static str) -> &'static str {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<BTreeMap<String, &'static str>>> = OnceLock::new();
    let key = format!("{prefix}, {fallback}");
    let map = CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(&existing) = guard.get(&key) {
        return existing;
    }
    let leaked: &'static str = Box::leak(key.clone().into_boxed_str());
    guard.insert(key, leaked);
    leaked
}

/// Resolves `(sans, mono)` font family stacks for `choice` and an optional Omarchy font name.
pub(crate) fn resolve_font_families(
    choice: FontChoice,
    omarchy_font: Option<&str>,
) -> (&'static str, &'static str) {
    match choice {
        FontChoice::System => {
            if let Some(name) = omarchy_font.map(str::trim).filter(|s| !s.is_empty()) {
                (
                    intern_font_stack(name, DEFAULT_SANS_FAMILY),
                    intern_font_stack(name, DEFAULT_MONO_FAMILY),
                )
            } else {
                (DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY)
            }
        }
        FontChoice::Inter => (DEFAULT_SANS_FAMILY, DEFAULT_MONO_FAMILY),
        FontChoice::SystemSans => (
            "system-ui, -apple-system, Segoe UI, Noto Sans, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, sans-serif",
            DEFAULT_MONO_FAMILY,
        ),
        FontChoice::IbmPlexSans => (
            "IBM Plex Sans, Inter, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, sans-serif",
            DEFAULT_MONO_FAMILY,
        ),
        FontChoice::Geist => (
            "Geist, Inter, DejaVu Sans, Noto Sans CJK SC, Noto Sans CJK JP, sans-serif",
            DEFAULT_MONO_FAMILY,
        ),
        FontChoice::JetBrainsMono => (DEFAULT_MONO_FAMILY, DEFAULT_MONO_FAMILY),
        FontChoice::CommitMono => (
            "CommitMono, JetBrains Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans Mono CJK JP, monospace",
            "CommitMono, JetBrains Mono, DejaVu Sans Mono, Noto Sans Mono CJK SC, Noto Sans Mono CJK JP, monospace",
        ),
    }
}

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

/// Curated visual themes supported in both Dark and Light modes, plus `System` (OS / Omarchy)
/// and bundled `OpenCode` community palettes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ThemeId {
    System,
    #[default]
    BrassNoir,
    CompLock,
    Deadchaps,
    Statlocker,
    CursedJade,
    Community(u8),
}

/// Bundled 5-band community theme definition (adapted from `opencode-rune`).
pub(crate) struct CommunityTheme {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) dark: [u32; 5],
    pub(crate) light: [u32; 5],
}

/// Five proportional bands of a theme swatch (`sidebar | stage | surface | primary | accent`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ThemeSwatch {
    pub(crate) sidebar: Color,
    pub(crate) stage: Color,
    pub(crate) surface: Color,
    pub(crate) primary: Color,
    pub(crate) accent: Color,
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

impl ThemeId {
    pub(crate) const CURATED: [Self; 6] = [
        Self::System,
        Self::BrassNoir,
        Self::CompLock,
        Self::Deadchaps,
        Self::Statlocker,
        Self::CursedJade,
    ];

    pub(crate) fn all_themes() -> impl Iterator<Item = Self> {
        let community =
            (0..COMMUNITY_THEMES.len()).filter_map(|i| u8::try_from(i).ok().map(Self::Community));
        Self::CURATED.into_iter().chain(community)
    }

    pub(crate) fn community(self) -> Option<&'static CommunityTheme> {
        match self {
            Self::Community(idx) => COMMUNITY_THEMES.get(usize::from(idx)),
            _ => None,
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::BrassNoir => "brass-noir",
            Self::CompLock => "complock",
            Self::Deadchaps => "deadchaps",
            Self::Statlocker => "statlocker",
            Self::CursedJade => "cursed-jade",
            Self::Community(idx) => COMMUNITY_THEMES
                .get(usize::from(idx))
                .map_or("brass-noir", |t| t.id),
        }
    }

    pub(crate) fn from_id(s: &str) -> Self {
        let norm = s.trim().to_ascii_lowercase();
        match norm.as_str() {
            "system" | "os" | "omarchy" => Self::System,
            "complock" | "manual" => Self::CompLock,
            "deadchaps" => Self::Deadchaps,
            "statlocker" => Self::Statlocker,
            "cursed-jade" | "jade" => Self::CursedJade,
            "brass-noir" | "brass" => Self::BrassNoir,
            other => COMMUNITY_THEMES
                .iter()
                .position(|t| t.id == other)
                .and_then(|i| u8::try_from(i).ok())
                .map_or(Self::BrassNoir, Self::Community),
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

const fn hex_rgb(hex: u32) -> Color {
    rgb(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
    )
}

/// Resolves the 5-band proportional swatch for `theme` in the active color mode.
pub(crate) fn theme_swatch(
    theme: ThemeId,
    mode: ColorMode,
    sys: &SystemThemeCtx<'_>,
) -> ThemeSwatch {
    let dark = mode.is_dark(sys.system_dark);
    if let Some(c) = theme.community() {
        let b = if dark { c.dark } else { c.light };
        return ThemeSwatch {
            sidebar: hex_rgb(b[0]),
            stage: hex_rgb(b[1]),
            surface: hex_rgb(b[2]),
            primary: hex_rgb(b[3]),
            accent: hex_rgb(b[4]),
        };
    }
    let p = resolve_palette(theme, mode, sys);
    ThemeSwatch {
        sidebar: p.sidebar,
        stage: p.bg,
        surface: p.surface,
        primary: p.accent,
        accent: p.ok,
    }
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
        ThemeId::Community(idx) => COMMUNITY_THEMES
            .get(usize::from(idx))
            .map_or_else(|| brass_noir_palette(dark), |c| community_palette(c, dark)),
    }
}

fn community_palette(c: &CommunityTheme, dark: bool) -> Palette {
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
