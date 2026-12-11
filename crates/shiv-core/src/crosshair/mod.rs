//! Crosshair settings, stored where the game's own crosshair menu keeps
//! them: Steam's per-user `citadel_hero_settings.lst`, with import support
//! from `machine_convars.vcfg`, exact Deadlock Panorama geometry & software
//! rasterization, share codes, and saved preset persistence.

mod geometry;
mod presets;

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::game::GamePaths;
use crate::hero_settings::HeroSettings;

pub use crate::hero_settings::EMPTY_SETTINGS;
pub use geometry::{CrosshairLayout, CrosshairRect, compute_layout, crosshair_reach, render_rgba};
pub use presets::{
    CrosshairPreset, CrosshairPresetStore, load_presets_from, new_preset_id, presets_path,
    save_presets_to,
};

/// Maximum settings or `autoexec.cfg` size Shiv reads into memory (1 MiB).
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

/// Steam app id of Deadlock: its folder under `userdata/<account>`.
const DEADLOCK_APP_ID: &str = "1422450";
/// The settings file, in Steam userdata and in the game's `cfg` folder.
pub const SETTINGS_FILE: &str = "citadel_hero_settings.lst";
const BACKUP_SUFFIX: &str = ".bak";

/// Crosshair blocks earlier versions wrote to `autoexec.cfg`. `apply` removes
/// them so they no longer override the hero settings at every launch.
const AUTOEXEC_BLOCKS: [(&str, &str); 2] = [
    (
        "// === Shiv - Crosshair Settings (DO NOT EDIT) ===",
        "// === End Shiv Crosshair Settings ===",
    ),
    (
        "// === Deadlock Mod Manager - Crosshair Settings (DO NOT EDIT) ===",
        "// === End Crosshair Settings ===",
    ),
];

/// Valid convar ranges for the crosshair editor.
pub const GAP_RANGE: (f32, f32) = (-20.0, 50.0);
pub const SIZE_RANGE: (f32, f32) = (0.0, 100.0);
pub const OPACITY_RANGE: (f32, f32) = (0.0, 1.0);
pub const OUTLINE_BORDER_RANGE: (f32, f32) = (0.0, 10.0);
pub const OUTLINE_GAP_RANGE: (f32, f32) = (0.0, 20.0);
pub const DOT_SIZE_RANGE: (f32, f32) = (0.0, 50.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// One crosshair, matching the full 20-convar `citadel_crosshair_*` surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CrosshairConfig {
    pub color: Rgb,
    pub outline_color: Rgb,
    pub gap: f32,
    pub pip_gap_static: bool,
    pub width: f32,
    pub height: f32,
    pub pip_opacity: f32,
    pub pip_outline_border: f32,
    pub pip_outline_gap: f32,
    pub pip_outline_opacity: f32,
    pub dot_size: f32,
    pub dot_opacity: f32,
    pub dot_outline_border: f32,
    pub dot_outline_gap: f32,
    pub dot_outline_opacity: f32,
    pub disable_hero_specific_crosshairs: bool,
}

impl Default for CrosshairConfig {
    /// Grimoire's editor starting preset (`CROSSHAIR_DEFAULTS`).
    fn default() -> Self {
        Self {
            color: Rgb { r: 0, g: 255, b: 0 },
            outline_color: Rgb { r: 0, g: 0, b: 0 },
            gap: 5.0,
            pip_gap_static: true,
            width: 2.0,
            height: 10.0,
            pip_opacity: 1.0,
            pip_outline_border: 1.0,
            pip_outline_gap: 0.0,
            pip_outline_opacity: 1.0,
            dot_size: 8.0,
            dot_opacity: 0.0,
            dot_outline_border: 2.0,
            dot_outline_gap: 0.0,
            dot_outline_opacity: 0.0,
            disable_hero_specific_crosshairs: false,
        }
    }
}

/// Defaults `client.dll` registers in Deadlock (`CROSSHAIR_GAME_DEFAULTS`).
pub const GAME_DEFAULTS: CrosshairConfig = CrosshairConfig {
    color: Rgb {
        r: 255,
        g: 255,
        b: 255,
    },
    outline_color: Rgb { r: 0, g: 0, b: 0 },
    gap: 4.0,
    pip_gap_static: false,
    width: 2.0,
    height: 16.0,
    pip_opacity: 0.5,
    pip_outline_border: 1.0,
    pip_outline_gap: 1.0,
    pip_outline_opacity: 0.7,
    dot_size: 4.0,
    dot_opacity: 0.7,
    dot_outline_border: 2.0,
    dot_outline_gap: 2.0,
    dot_outline_opacity: 0.7,
    disable_hero_specific_crosshairs: false,
};

impl CrosshairConfig {
    /// Derived legacy flag: whether the pip outline has non-zero width and opacity.
    #[must_use]
    pub fn pip_border_enabled(&self) -> bool {
        self.pip_outline_border > 0.0 && self.pip_outline_opacity > 0.0
    }

    /// Distance in 1080p layout px from screen centre to the middle of each pip (`4 + pip_gap`).
    #[must_use]
    pub fn gap_px(&self) -> f32 {
        4.0 + self.gap.trunc()
    }
}

#[derive(Debug)]
pub struct CrosshairIoError {
    pub action: &'static str,
    pub path: PathBuf,
    pub source: io::Error,
}

#[derive(Debug)]
pub struct CrosshairRestoreError {
    pub error: CrosshairError,
    pub path: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum CrosshairError {
    #[error("Steam was not found. Install Steam and sign in once, then try again")]
    SteamNotFound,
    #[error("no Steam account has signed in on this computer. Sign in to Steam, then try again")]
    NoSteamAccount,
    #[error("{} is not plain text, so Shiv left it unchanged", .0.display())]
    NotText(PathBuf),
    #[error("{} is not a crosshair settings file Shiv can read, so Shiv left it unchanged", .0.display())]
    InvalidSettings(PathBuf),
    #[error("could not {} {}: {}", .0.action, .0.path.display(), .0.source)]
    Io(Box<CrosshairIoError>),
    #[error("{}; {} could not be put back as it was", .0.error, .0.path.display())]
    NotRestored(Box<CrosshairRestoreError>),
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<CrosshairError>() <= 32);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<CrosshairError>() <= 40);

impl CrosshairError {
    #[cold]
    #[inline(never)]
    fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io(Box::new(CrosshairIoError {
            action,
            path: path.to_path_buf(),
            source,
        }))
    }

    #[cold]
    #[inline(never)]
    fn not_restored(error: Self, path: &Path) -> Self {
        Self::NotRestored(Box::new(CrosshairRestoreError {
            error,
            path: path.to_path_buf(),
        }))
    }
}

#[cold]
#[inline(never)]
fn io_err(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> CrosshairError {
    let path = path.to_path_buf();
    move |source| CrosshairError::io(action, &path, source)
}

/// Format a float cleanly without `-0` or trailing `.0`.
fn js_number(v: f32) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    v.to_string()
}

fn rounded_2dp(v: f32) -> String {
    js_number((v * 100.0).round() / 100.0)
}

fn convar_entries(c: &CrosshairConfig) -> [(&'static str, String); 20] {
    [
        ("citadel_crosshair_pip_gap", js_number(c.gap)),
        (
            "citadel_crosshair_pip_gap_static",
            c.pip_gap_static.to_string(),
        ),
        ("citadel_crosshair_pip_height", js_number(c.height)),
        ("citadel_crosshair_pip_width", js_number(c.width)),
        ("citadel_crosshair_pip_opacity", rounded_2dp(c.pip_opacity)),
        (
            "citadel_crosshair_pip_outline_border",
            js_number(c.pip_outline_border),
        ),
        (
            "citadel_crosshair_pip_outline_gap",
            js_number(c.pip_outline_gap),
        ),
        (
            "citadel_crosshair_pip_outline_opacity",
            rounded_2dp(c.pip_outline_opacity),
        ),
        ("citadel_crosshair_dot_size", js_number(c.dot_size)),
        ("citadel_crosshair_dot_opacity", rounded_2dp(c.dot_opacity)),
        (
            "citadel_crosshair_dot_outline_border",
            js_number(c.dot_outline_border),
        ),
        (
            "citadel_crosshair_dot_outline_gap",
            js_number(c.dot_outline_gap),
        ),
        (
            "citadel_crosshair_dot_outline_opacity",
            rounded_2dp(c.dot_outline_opacity),
        ),
        ("citadel_crosshair_color_r", c.color.r.to_string()),
        ("citadel_crosshair_color_g", c.color.g.to_string()),
        ("citadel_crosshair_color_b", c.color.b.to_string()),
        (
            "citadel_crosshair_outline_color_r",
            c.outline_color.r.to_string(),
        ),
        (
            "citadel_crosshair_outline_color_g",
            c.outline_color.g.to_string(),
        ),
        (
            "citadel_crosshair_outline_color_b",
            c.outline_color.b.to_string(),
        ),
        (
            "citadel_crosshair_disable_hero_specific_crosshairs",
            c.disable_hero_specific_crosshairs.to_string(),
        ),
    ]
}

/// Full 20-convar console string on one line (`; `-separated) for Deadlock's F7 console.
#[must_use]
pub fn to_commands(c: &CrosshairConfig) -> String {
    let entries = convar_entries(c);
    let mut out = String::new();
    for (i, (k, v)) in entries.iter().enumerate() {
        if i > 0 {
            out.push_str("; ");
        }
        out.push_str(k);
        out.push(' ');
        out.push_str(v);
    }
    out
}

/// Export `c` as a `citadel_crosshair_*` convar map for Interchange bundles.
#[must_use]
pub fn to_convar_map(c: &CrosshairConfig) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = convar_entries(c)
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    map.insert(
        "citadel_crosshair_pip_border".to_owned(),
        c.pip_border_enabled().to_string(),
    );
    map
}

/// Parse an Interchange `crosshairs[].convars` map into a [`CrosshairConfig`].
/// Accepts both `citadel_crosshair_*` and `crosshair_*` keys and clamps values
/// to the valid crosshair ranges. Returns `None` if no recognized key is found.
#[must_use]
pub fn from_convar_map(map: &BTreeMap<String, String>) -> Option<CrosshairConfig> {
    let mut cfg = CrosshairConfig::default();
    let mut found = false;
    let mut has_explicit_outline_border = false;
    let mut legacy_pip_border: Option<bool> = None;

    for (k, v) in map {
        let value = v.trim().trim_matches('"');
        let canonical = k.strip_prefix("citadel_").unwrap_or(k);
        if canonical == "crosshair_pip_outline_border" {
            has_explicit_outline_border = true;
        }
        if canonical == "crosshair_pip_border" {
            legacy_pip_border = Some(truthy(value));
            found = true;
            continue;
        }
        if apply_convar_kv(&mut cfg, k, value) {
            found = true;
        }
    }
    if !has_explicit_outline_border && let Some(border_on) = legacy_pip_border {
        cfg.pip_outline_border = if border_on { 1.0 } else { 0.0 };
    }
    found.then_some(cfg)
}

fn apply_convar_kv(c: &mut CrosshairConfig, key: &str, value: &str) -> bool {
    let canonical = key.strip_prefix("citadel_").unwrap_or(key);
    match canonical {
        "crosshair_color_r" => set(&mut c.color.r, channel(value)),
        "crosshair_color_g" => set(&mut c.color.g, channel(value)),
        "crosshair_color_b" => set(&mut c.color.b, channel(value)),
        "crosshair_outline_color_r" => set(&mut c.outline_color.r, channel(value)),
        "crosshair_outline_color_g" => set(&mut c.outline_color.g, channel(value)),
        "crosshair_outline_color_b" => set(&mut c.outline_color.b, channel(value)),
        "crosshair_pip_gap" => set_clamped(&mut c.gap, number(value), GAP_RANGE),
        "crosshair_pip_gap_static" => c.pip_gap_static = truthy(value),
        "crosshair_pip_width" => set_clamped(&mut c.width, number(value), SIZE_RANGE),
        "crosshair_pip_height" => set_clamped(&mut c.height, number(value), SIZE_RANGE),
        "crosshair_pip_opacity" => set_clamped(&mut c.pip_opacity, number(value), OPACITY_RANGE),
        "crosshair_pip_outline_border" => {
            set_clamped(
                &mut c.pip_outline_border,
                number(value),
                OUTLINE_BORDER_RANGE,
            );
        }
        "crosshair_pip_border" => {
            c.pip_outline_border = if truthy(value) { 1.0 } else { 0.0 };
        }
        "crosshair_pip_outline_gap" => {
            set_clamped(&mut c.pip_outline_gap, number(value), OUTLINE_GAP_RANGE);
        }
        "crosshair_pip_outline_opacity" => {
            set_clamped(&mut c.pip_outline_opacity, number(value), OPACITY_RANGE);
        }
        "crosshair_dot_size" => set_clamped(&mut c.dot_size, number(value), DOT_SIZE_RANGE),
        "crosshair_dot_opacity" => set_clamped(&mut c.dot_opacity, number(value), OPACITY_RANGE),
        "crosshair_dot_outline_border" => {
            set_clamped(
                &mut c.dot_outline_border,
                number(value),
                OUTLINE_BORDER_RANGE,
            );
        }
        "crosshair_dot_outline_gap" => {
            set_clamped(&mut c.dot_outline_gap, number(value), OUTLINE_GAP_RANGE);
        }
        "crosshair_dot_outline_opacity" => {
            set_clamped(&mut c.dot_outline_opacity, number(value), OPACITY_RANGE);
        }
        "crosshair_disable_hero_specific_crosshairs" => {
            c.disable_hero_specific_crosshairs = truthy(value);
        }
        _ => return false,
    }
    true
}

/// The hero-settings keys for `c` with their quoted values (`crosshair_themed = "false"`
/// makes the game use these values instead of each hero's themed crosshair).
fn settings(c: &CrosshairConfig) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    out.insert("crosshair_themed".to_owned(), "\"false\"".to_owned());
    for (convar, val) in convar_entries(c) {
        let key = convar.strip_prefix("citadel_").unwrap_or(convar);
        out.insert(key.to_owned(), format!("\"{val}\""));
    }
    out
}

fn number(value: &str) -> Option<f32> {
    value.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// `parseInt` semantics for colours: leading integer part, clamped to 0..=255.
fn channel(value: &str) -> Option<u8> {
    let end = value
        .char_indices()
        .find(|&(i, ch)| !(ch.is_ascii_digit() || (i == 0 && (ch == '-' || ch == '+'))))
        .map_or(value.len(), |(i, _)| i);
    let n: i64 = value[..end].parse().ok()?;
    Some(u8::try_from(n.clamp(0, 255)).unwrap_or(u8::MAX))
}

fn truthy(value: &str) -> bool {
    value.eq_ignore_ascii_case("true") || number(value).is_some_and(|v| v > 0.0)
}

fn set<T>(slot: &mut T, value: Option<T>) {
    if let Some(v) = value {
        *slot = v;
    }
}

fn set_clamped(slot: &mut f32, value: Option<f32>, (min, max): (f32, f32)) {
    if let Some(v) = value {
        *slot = v.clamp(min, max);
    }
}

/// Parse `citadel_crosshair_*` convars from `machine_convars.vcfg` text.
/// Returns `None` if no recognized crosshair convar appears in `content`.
#[must_use]
pub fn parse_machine_convars(content: &str) -> Option<CrosshairConfig> {
    static RE: OnceLock<Option<Regex>> = OnceLock::new();
    let re = RE
        .get_or_init(|| Regex::new(r#""(citadel_crosshair_[a-z_]+)"\s*"([^"]*)""#).ok())
        .as_ref()?;
    let mut cfg = CrosshairConfig::default();
    let mut found = false;
    for cap in re.captures_iter(content) {
        let key = &cap[1];
        let raw = cap[2].trim();
        let before = cfg;
        if apply_convar_kv(&mut cfg, key, raw) {
            found = true;
            if let Some(num) = number(raw) {
                let rounded = (num * 100.0).round() / 100.0;
                match key {
                    "citadel_crosshair_pip_gap" => {
                        cfg.gap = rounded.clamp(GAP_RANGE.0, GAP_RANGE.1);
                    }
                    "citadel_crosshair_pip_width" => {
                        cfg.width = rounded.clamp(SIZE_RANGE.0, SIZE_RANGE.1);
                    }
                    "citadel_crosshair_pip_height" => {
                        cfg.height = rounded.clamp(SIZE_RANGE.0, SIZE_RANGE.1);
                    }
                    "citadel_crosshair_pip_opacity" => {
                        cfg.pip_opacity = rounded.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
                    }
                    "citadel_crosshair_pip_outline_border" => {
                        cfg.pip_outline_border =
                            rounded.clamp(OUTLINE_BORDER_RANGE.0, OUTLINE_BORDER_RANGE.1);
                    }
                    "citadel_crosshair_pip_outline_gap" => {
                        cfg.pip_outline_gap =
                            rounded.clamp(OUTLINE_GAP_RANGE.0, OUTLINE_GAP_RANGE.1);
                    }
                    "citadel_crosshair_pip_outline_opacity" => {
                        cfg.pip_outline_opacity = rounded.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
                    }
                    "citadel_crosshair_dot_size" => {
                        cfg.dot_size = rounded.clamp(DOT_SIZE_RANGE.0, DOT_SIZE_RANGE.1);
                    }
                    "citadel_crosshair_dot_opacity" => {
                        cfg.dot_opacity = rounded.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
                    }
                    "citadel_crosshair_dot_outline_border" => {
                        cfg.dot_outline_border =
                            rounded.clamp(OUTLINE_BORDER_RANGE.0, OUTLINE_BORDER_RANGE.1);
                    }
                    "citadel_crosshair_dot_outline_gap" => {
                        cfg.dot_outline_gap =
                            rounded.clamp(OUTLINE_GAP_RANGE.0, OUTLINE_GAP_RANGE.1);
                    }
                    "citadel_crosshair_dot_outline_opacity" => {
                        cfg.dot_outline_opacity = rounded.clamp(OPACITY_RANGE.0, OPACITY_RANGE.1);
                    }
                    _ => {}
                }
            } else if cfg == before
                && !matches!(
                    key,
                    "citadel_crosshair_pip_gap_static"
                        | "citadel_crosshair_disable_hero_specific_crosshairs"
                )
            {
                // Non-numeric invalid string still counted as recognized key in file
            }
        }
    }
    found.then_some(cfg)
}

/// Path to Deadlock's live `machine_convars.vcfg`.
#[must_use]
pub fn machine_convars_path(paths: &GamePaths) -> PathBuf {
    paths
        .root
        .join("game")
        .join("citadel")
        .join("cfg")
        .join("machine_convars.vcfg")
}

/// Import the player's live in-game crosshair from `game/citadel/cfg/machine_convars.vcfg`.
///
/// # Errors
///
/// Returns [`CrosshairError`] if `machine_convars.vcfg` cannot be read or is not valid UTF-8.
pub fn import_from_machine_convars(
    paths: &GamePaths,
) -> Result<Option<CrosshairConfig>, CrosshairError> {
    let path = resolve(&machine_convars_path(paths))?;
    let Some(text) = read_text(&path)? else {
        return Ok(None);
    };
    Ok(parse_machine_convars(&text))
}

/// Validate whether `text` matches a Deadlock `DL.` crosshair share code.
#[must_use]
pub fn is_share_code(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("DL.") else {
        return false;
    };
    (8..=4096).contains(&rest.len())
        && rest.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'_' | b'.' | b'-')
        })
}

/// Query parameters sent to `deadlock-api` `/v1/crosshair/settings/code` (`themed=false` + 19 shape/color fields).
#[must_use]
pub fn to_share_code_params(c: &CrosshairConfig) -> Vec<(&'static str, String)> {
    let mut out = Vec::with_capacity(20);
    out.push(("themed", "false".to_owned()));
    for (convar, val) in convar_entries(c) {
        let short = convar.strip_prefix("citadel_crosshair_").unwrap_or(convar);
        if short == "disable_hero_specific_crosshairs" {
            continue;
        }
        out.push((short, val));
    }
    out
}

/// Merge decoded share code parameters onto `current`, preserving `disable_hero_specific_crosshairs`.
#[must_use]
pub fn from_share_code_values(
    decoded: &BTreeMap<String, serde_json::Value>,
    current: &CrosshairConfig,
) -> CrosshairConfig {
    let mut next = *current;
    for (k, val) in decoded {
        if k == "themed" || k == "disable_hero_specific_crosshairs" {
            continue;
        }
        let full_key = format!("crosshair_{k}");
        let str_val = match val {
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            serde_json::Value::String(s) => s.trim().to_owned(),
            _ => continue,
        };
        let _ = apply_convar_kv(&mut next, &full_key, &str_val);
    }
    next
}

/// The crosshair and `crosshair_themed` flag in a parsed settings file,
/// starting from the defaults for keys it lacks.
fn read_crosshair_state(s: &HeroSettings<'_>) -> Result<LoadedCrosshair, ()> {
    let mut c = CrosshairConfig::default();
    let mut found = false;
    for key in settings(&c).keys() {
        let Some(raw) = s.get(key).map_err(|_| ())? else {
            continue;
        };
        let value = raw.trim_matches('"');
        if key == "crosshair_themed" {
            continue;
        }
        if apply_convar_kv(&mut c, key, value) {
            found = true;
        }
    }
    let themed_enabled = s
        .get("crosshair_themed")
        .map_err(|_| ())?
        .is_some_and(|raw| truthy(raw.trim_matches('"')));
    Ok(LoadedCrosshair {
        config: found.then_some(c),
        themed_enabled,
    })
}

#[cfg(test)]
fn read_crosshair(s: &HeroSettings<'_>) -> Result<Option<CrosshairConfig>, ()> {
    read_crosshair_state(s).map(|state| state.config)
}

/// Crosshair state loaded from Steam/game `citadel_hero_settings.lst`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LoadedCrosshair {
    pub config: Option<CrosshairConfig>,
    pub themed_enabled: bool,
}

/// The Steam installation: steamlocate first, then the usual folders.
///
/// # Errors
///
/// [`CrosshairError::SteamNotFound`] when no Steam install with a
/// `userdata` folder is found.
pub fn locate_steam() -> Result<PathBuf, CrosshairError> {
    crate::steam_user::discover_steam_dirs()
        .into_iter()
        .find(|dir| dir.join("userdata").is_dir())
        .ok_or(CrosshairError::SteamNotFound)
}

fn mtime_secs(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

/// `userdata/<account>/1422450` for the active or overridden account.
///
/// # Errors
///
/// [`CrosshairError::NoSteamAccount`] when no account can be resolved.
pub fn user_dir_for(
    steam: &Path,
    account_id_override: Option<u32>,
) -> Result<PathBuf, CrosshairError> {
    let userdata = steam.join("userdata");
    let app_dir = |id: u32| userdata.join(id.to_string()).join(DEADLOCK_APP_ID);
    if let Some(id) = account_id_override.filter(|&id| id > 0) {
        return Ok(app_dir(id));
    }
    let ranked = crate::steam_user::read_loginusers_in(steam)
        .into_iter()
        .map(|a| {
            let session = mtime_secs(
                &userdata
                    .join(a.account_id.to_string())
                    .join("config")
                    .join("localconfig.vdf"),
            );
            let last_seen = session
                .into_iter()
                .chain((a.timestamp > 0).then_some(a.timestamp))
                .max();
            let key = (
                last_seen,
                a.most_recent,
                a.auto_login,
                app_dir(a.account_id).is_dir(),
                std::cmp::Reverse(a.account_id),
            );
            (key, a.account_id)
        })
        .max_by_key(|(key, _)| *key)
        .map(|(_, id)| id);
    if let Some(id) = ranked {
        return Ok(app_dir(id));
    }
    let entries = fs::read_dir(&userdata).map_err(|_| CrosshairError::NoSteamAccount)?;
    entries
        .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
        .filter(|&id| app_dir(id).is_dir())
        .max_by_key(|&id| {
            (
                mtime_secs(&user_settings_path(&app_dir(id))),
                std::cmp::Reverse(id),
            )
        })
        .map(app_dir)
        .ok_or(CrosshairError::NoSteamAccount)
}

/// `userdata/<account>/1422450` for the account signed in to Steam.
///
/// # Errors
///
/// [`CrosshairError::NoSteamAccount`] when `userdata` holds no account with
/// a Deadlock settings file.
pub fn user_dir(steam: &Path) -> Result<PathBuf, CrosshairError> {
    user_dir_for(steam, None)
}

/// The settings file in a `userdata/<account>/1422450` folder.
#[must_use]
pub fn user_settings_path(user_dir: &Path) -> PathBuf {
    user_dir.join("remote").join("cfg").join(SETTINGS_FILE)
}

/// The settings file in the game's `cfg` folder.
#[must_use]
pub fn game_settings_path(paths: &GamePaths) -> PathBuf {
    paths
        .root
        .join("game")
        .join("citadel")
        .join("cfg")
        .join(SETTINGS_FILE)
}

fn user_backup_path(user_dir: &Path) -> PathBuf {
    user_dir
        .join("local")
        .join(format!("{SETTINGS_FILE}{BACKUP_SUFFIX}"))
}

fn sibling_backup(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(BACKUP_SUFFIX);
    path.with_file_name(name)
}

fn resolve(path: &Path) -> Result<PathBuf, CrosshairError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            fs::canonicalize(path).map_err(io_err("resolve", path))
        }
        _ => Ok(path.to_path_buf()),
    }
}

fn read_text(path: &Path) -> Result<Option<String>, CrosshairError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err("read", path)(e)),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(io_err("read", path))?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(CrosshairError::InvalidSettings(path.to_path_buf()));
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| CrosshairError::NotText(path.to_path_buf()))
}

fn write_atomic(path: &Path, contents: &str) -> Result<(), CrosshairError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(io_err("create", dir))?;
    let permissions = fs::metadata(path).ok().map(|m| m.permissions());
    crate::fs_util::write_atomic_with_permissions(path, contents.as_bytes(), permissions)
        .map_err(io_err("write", path))
}

fn read_settings(path: &Path) -> Result<(Option<String>, String), CrosshairError> {
    let original = read_text(path)?;
    let text = match original.as_deref() {
        Some(t) if !t.trim().is_empty() => t.to_string(),
        _ => EMPTY_SETTINGS.to_string(),
    };
    Ok((original, text))
}

/// Load crosshair configuration and `crosshair_themed` flag from the
/// signed-in account's settings (`user_dir`), or the game's copy as fallback.
///
/// # Errors
///
/// As [`load`].
pub fn load_state(paths: &GamePaths, user_dir: &Path) -> Result<LoadedCrosshair, CrosshairError> {
    let mut path = resolve(&user_settings_path(user_dir))?;
    if !path.exists() {
        path = resolve(&game_settings_path(paths))?;
    }
    let (_, text) = read_settings(&path)?;
    HeroSettings::parse(&text)
        .ok()
        .and_then(|s| read_crosshair_state(&s).ok())
        .ok_or(CrosshairError::InvalidSettings(path))
}

/// The crosshair in the signed-in account's settings (`user_dir` is its
/// `userdata/<account>/1422450`), or in the game's copy when Steam has none.
///
/// # Errors
///
/// [`CrosshairError::NotText`] or [`CrosshairError::InvalidSettings`] when
/// the file exists but cannot be read as a crosshair settings file,
/// [`CrosshairError::Io`] when it cannot be read at all.
pub fn load(paths: &GamePaths, user_dir: &Path) -> Result<Option<CrosshairConfig>, CrosshairError> {
    load_state(paths, user_dir).map(|state| state.config)
}

struct Change {
    path: PathBuf,
    backup: PathBuf,
    original: Option<String>,
    updated: String,
}

fn settings_change(
    path: &Path,
    backup: PathBuf,
    c: &CrosshairConfig,
) -> Result<Option<Change>, CrosshairError> {
    let path = resolve(path)?;
    let (original, text) = read_settings(&path)?;
    let Ok(updated) = HeroSettings::parse(&text).and_then(|s| s.update(&settings(c))) else {
        return Err(CrosshairError::InvalidSettings(path));
    };
    Ok(
        (original.as_deref() != Some(updated.as_str())).then_some(Change {
            path,
            backup,
            original,
            updated,
        }),
    )
}

fn marker_text(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

fn strip_autoexec_blocks(text: &str) -> Option<String> {
    let segments: Vec<&str> = text.split_inclusive('\n').collect();
    let start_of = |line: &str| {
        AUTOEXEC_BLOCKS
            .iter()
            .position(|(start, _)| marker_text(line) == *start)
    };
    let mut out = String::new();
    let mut removed = false;
    let mut i = 0;
    while i < segments.len() {
        let close = start_of(segments[i]).and_then(|block| {
            let end = AUTOEXEC_BLOCKS[block].1;
            segments[i + 1..]
                .iter()
                .position(|l| start_of(l).is_some() || marker_text(l) == end)
                .map(|k| i + 1 + k)
                .filter(|&j| marker_text(segments[j]) == end)
        });
        if let Some(j) = close {
            if i == 0 && text.starts_with('\u{feff}') {
                out.push('\u{feff}');
            }
            removed = true;
            i = j + 1;
        } else {
            out.push_str(segments[i]);
            i += 1;
        }
    }
    removed.then_some(out)
}

fn autoexec_change(paths: &GamePaths) -> Result<Option<Change>, CrosshairError> {
    let path = resolve(&paths.autoexec)?;
    let original = match read_text(&path) {
        Ok(Some(text)) => text,
        Ok(None) | Err(CrosshairError::NotText(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(strip_autoexec_blocks(&original).map(|updated| Change {
        backup: sibling_backup(&path),
        path,
        original: Some(original),
        updated,
    }))
}

fn restore(change: &Change) -> Result<(), CrosshairError> {
    match &change.original {
        Some(text) => write_atomic(&change.path, text),
        None => match fs::remove_file(&change.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_err("remove", &change.path)(e)),
            _ => Ok(()),
        },
    }
}

/// Write `c` to the signed-in account's settings (`user_dir`) and to the
/// game's copy, and drop old crosshair blocks from `autoexec.cfg`.
///
/// # Errors
///
/// [`CrosshairError::NotText`] or [`CrosshairError::InvalidSettings`] when
/// a file cannot be parsed — with nothing written; [`CrosshairError::Io`]
/// (or its rollback variant) when a write fails, after putting back the
/// files already written.
pub fn apply(
    paths: &GamePaths,
    user_dir: &Path,
    c: &CrosshairConfig,
) -> Result<(), CrosshairError> {
    let game_file = game_settings_path(paths);
    let changes: Vec<Change> = [
        settings_change(&game_file, sibling_backup(&game_file), c)?,
        settings_change(&user_settings_path(user_dir), user_backup_path(user_dir), c)?,
        autoexec_change(paths)?,
    ]
    .into_iter()
    .flatten()
    .collect();
    for (i, change) in changes.iter().enumerate() {
        let written = change
            .original
            .as_deref()
            .map_or(Ok(()), |text| write_atomic(&change.backup, text))
            .and_then(|()| write_atomic(&change.path, &change.updated));
        if let Err(error) = written {
            for done in changes[..i].iter().rev() {
                if restore(done).is_err() {
                    return Err(CrosshairError::not_restored(error, &done.path));
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_follows_base_plus_pip_gap() {
        let mut c = CrosshairConfig::default();
        assert_eq!(c.gap_px(), 9.0);
        c.gap = 3.7;
        assert_eq!(c.gap_px(), 7.0);
        c.gap = -2.9;
        assert_eq!(c.gap_px(), 2.0);
    }

    #[test]
    fn channels_parse_like_parse_int() {
        assert_eq!(channel("12.7"), Some(12));
        assert_eq!(channel("300"), Some(255));
        assert_eq!(channel("-4"), Some(0));
        assert_eq!(channel("x"), None);
    }

    #[test]
    fn settings_round_trip_through_the_file() {
        let c = CrosshairConfig {
            color: Rgb { r: 1, g: 2, b: 3 },
            outline_color: Rgb {
                r: 10,
                g: 20,
                b: 30,
            },
            gap: -7.0,
            pip_gap_static: false,
            width: 2.5,
            height: 0.0,
            pip_opacity: 0.3,
            pip_outline_border: 3.0,
            pip_outline_gap: 2.0,
            pip_outline_opacity: 0.85,
            dot_size: 6.0,
            dot_opacity: 0.4,
            dot_outline_border: 1.0,
            dot_outline_gap: 3.0,
            dot_outline_opacity: 0.9,
            disable_hero_specific_crosshairs: true,
        };
        let text = HeroSettings::parse(EMPTY_SETTINGS)
            .and_then(|s| s.update(&settings(&c)))
            .unwrap();
        let parsed = HeroSettings::parse(&text).unwrap();
        assert_eq!(read_crosshair(&parsed), Ok(Some(c)));
    }

    #[test]
    fn autoexec_blocks_are_removed_only_when_complete() {
        assert_eq!(strip_autoexec_blocks("bind x jump\n"), None);
        let (start, end) = AUTOEXEC_BLOCKS[0];
        let orphan = format!("{start}\nbind x jump\n");
        assert_eq!(strip_autoexec_blocks(&orphan), None);
        let text = format!("{start}\nmine\n{start}\nx\n{end}\nafter");
        assert_eq!(
            strip_autoexec_blocks(&text).as_deref(),
            Some(format!("{start}\nmine\nafter").as_str())
        );
        let bom = format!("\u{feff}{start}\nx\n{end}\nmine\n");
        assert_eq!(
            strip_autoexec_blocks(&bom).as_deref(),
            Some("\u{feff}mine\n")
        );
    }

    #[test]
    fn clamps_out_of_range_floats_detects_themed_and_caps_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().join("Deadlock"));
        let steam = dir.path().join("Steam");
        let user_dir = user_dir_for(&steam, Some(9876)).unwrap();
        assert_eq!(user_dir, steam.join("userdata/9876/1422450"));

        let lst = user_settings_path(&user_dir);
        fs::create_dir_all(lst.parent().unwrap()).unwrap();
        fs::write(
            &lst,
            EMPTY_SETTINGS.replace(
                "base = {}",
                "base = { crosshair_themed = \"true\" crosshair_pip_opacity = \"5.0\" crosshair_pip_gap = \"-99\" crosshair_pip_width = \"999\" }",
            ),
        )
        .unwrap();

        let state = load_state(&paths, &user_dir).unwrap();
        assert!(state.themed_enabled);
        let cfg = state.config.unwrap();
        assert_eq!(cfg.pip_opacity, 1.0);
        assert_eq!(cfg.gap, -20.0);
        assert_eq!(cfg.width, 100.0);

        fs::write(&lst, vec![b'a'; (MAX_SETTINGS_BYTES + 10) as usize]).unwrap();
        assert!(matches!(
            load(&paths, &user_dir),
            Err(CrosshairError::InvalidSettings(_))
        ));
    }

    #[test]
    fn convar_map_round_trips_and_migrates_legacy_pip_border() {
        let cfg = CrosshairConfig {
            color: Rgb {
                r: 12,
                g: 220,
                b: 90,
            },
            outline_color: Rgb {
                r: 255,
                g: 255,
                b: 255,
            },
            gap: -3.0,
            pip_gap_static: true,
            width: 6.0,
            height: 14.0,
            pip_opacity: 0.75,
            pip_outline_border: 2.0,
            pip_outline_gap: 1.0,
            pip_outline_opacity: 0.8,
            dot_size: 6.0,
            dot_opacity: 0.5,
            dot_outline_border: 1.0,
            dot_outline_gap: 2.0,
            dot_outline_opacity: 0.25,
            disable_hero_specific_crosshairs: true,
        };
        let map = to_convar_map(&cfg);
        assert_eq!(from_convar_map(&map), Some(cfg));

        let legacy = BTreeMap::from([
            (
                "citadel_crosshair_pip_border".to_owned(),
                "false".to_owned(),
            ),
            ("citadel_crosshair_pip_gap".to_owned(), "2".to_owned()),
        ]);
        let migrated = from_convar_map(&legacy).unwrap();
        assert_eq!(migrated.pip_outline_border, 0.0);
        assert_eq!(migrated.gap, 2.0);

        let empty = BTreeMap::new();
        assert_eq!(from_convar_map(&empty), None);
    }

    #[test]
    fn parses_machine_convars_and_rounds_raw_floats() {
        let vcfg = r#"
"config"
{
    "convars"
    {
        "citadel_crosshair_dot_size"        "8.301266"
        "citadel_crosshair_pip_gap"         "3"
        "citadel_crosshair_pip_gap_static"  "false"
        "citadel_crosshair_color_r"         "5"
        "citadel_crosshair_color_g"         "254"
        "citadel_crosshair_color_b"         "254"
        "citadel_crosshair_outline_color_r" "12"
        "citadel_crosshair_disable_hero_specific_crosshairs" "true"
    }
}
"#;
        let parsed = parse_machine_convars(vcfg).unwrap();
        assert_eq!(parsed.dot_size, 8.3);
        assert_eq!(parsed.gap, 3.0);
        assert!(!parsed.pip_gap_static);
        assert_eq!(
            parsed.color,
            Rgb {
                r: 5,
                g: 254,
                b: 254
            }
        );
        assert_eq!(parsed.outline_color.r, 12);
        assert!(parsed.disable_hero_specific_crosshairs);

        assert_eq!(parse_machine_convars("\"convars\" {}"), None);
    }

    #[test]
    fn share_code_validation_params_and_decode() {
        assert!(is_share_code("DL.AQC_x1mcAQK4NAKEAgIOAQWik5vGAgIF"));
        assert!(is_share_code("DL.AQDq5nABAQK4NAKAA.gEC_x1mcAQ=="));
        assert!(!is_share_code("DL.short"));
        assert!(!is_share_code("citadel_crosshair_pip_gap 5"));
        assert!(!is_share_code("DL.AQC_x1mc AQK4NAKEAgIOAQ"));

        let cfg = CrosshairConfig {
            width: 3.0,
            color: Rgb { r: 0, g: 120, b: 0 },
            ..CrosshairConfig::default()
        };
        let params = to_share_code_params(&cfg);
        assert_eq!(params.len(), 20);
        assert!(params.contains(&("themed", "false".to_owned())));
        assert!(params.contains(&("pip_width", "3".to_owned())));
        assert!(params.contains(&("color_g", "120".to_owned())));
        assert!(
            !params
                .iter()
                .any(|(k, _)| *k == "disable_hero_specific_crosshairs")
        );

        let current = CrosshairConfig {
            disable_hero_specific_crosshairs: true,
            ..CrosshairConfig::default()
        };
        let decoded = BTreeMap::from([
            ("themed".to_owned(), serde_json::json!(true)),
            ("pip_width".to_owned(), serde_json::json!(3)),
            ("pip_gap_static".to_owned(), serde_json::json!(false)),
            ("color_b".to_owned(), serde_json::json!(120)),
        ]);
        let merged = from_share_code_values(&decoded, &current);
        assert_eq!(merged.width, 3.0);
        assert!(!merged.pip_gap_static);
        assert_eq!(merged.color.b, 120);
        assert_eq!(merged.height, CrosshairConfig::default().height);
        assert!(merged.disable_hero_specific_crosshairs);
    }
}
