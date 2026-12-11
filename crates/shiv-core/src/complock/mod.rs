//! CompLock's engine settings, originally authored at
//! [deadlockconfig.com](https://deadlockconfig.com/) and mirrored by
//! `baxter-society/complock`: the ConVars of `gameinfo.gi`, staged into the
//! Performance screen and written through [`crate::perf::apply`], and the pack
//! options — paks and per-option convar deltas.
//!
//! Live updates are fetched from [`MIRROR_SITE`] (`meta.json`, `pack-data.json`,
//! `enhanced.json` on GitHub Pages) with automatic fallback to [`MIRROR_REPO`]'s
//! GitHub Releases, gated on `schema`, `model` ([`MODEL_LEVEL`]), `source_sha256`,
//! pak completeness, and `app_min` ([`PACK_APP_VERSION`]). The assets embedded
//! at build time act as the first-paint and offline seed; mod paks are ordinary
//! mods Shiv manages like any other, downloaded from [`MIRROR_REPO`] GitHub
//! Releases through [`part_url`] / [`part_url_for_tag`] and installed through
//! [`crate::install::install_files`].

use std::time::Duration;

use kv_parser::{SourceDocument, SourceKind};

use crate::perf::{ConfigEntry, parse_options};

use pack::pack_data;
use types::build_meta;

mod inspect;
mod pack;
mod types;
mod unpack;
mod watch;

pub(crate) use inspect::inspect_vpk_paths_and_builder;
pub use inspect::{
    BuilderPak, Identity, VpkInspection, any_enabled, detect_builder_pak, hud_installed, identify,
    inspect_vpk, is_enabled_mod, last_slot, published, published_for_title, release_for, revision,
    slot_of, updated_date,
};
pub use pack::{
    PackLoad, PackOrigin, app_requires_newer_shiv, baked_pack, baked_pack_arc,
    gameinfo_matches_pack, load_enhanced_hud, load_pack, pack_cache_dir, pack_refresh_due,
};
pub use types::{
    Choice, EnhancedHud, EstScale, Fov, GameinfoCard, Group, Hud, HudEnhancement, PackOption, Pak,
    Part, PreviewPic, PreviewShot,
};
pub use unpack::{
    ReusedChunk, ReusedPart, adopt_reused, assemble, claim_reusable, crc32, crc32_file, inflate,
    locate_reusable, part_url, part_url_for_tag, unpack_pak, verify_decompressed,
};
pub use watch::{PackProblem, check_gameinfo_unmapped_changes, check_pack, check_parts};

const GAMEINFO: &str = include_str!("../../assets/complock-gameinfo.gi");
const META: &str = include_str!("../../assets/complock.json");
const OPTIONS: &str = include_str!("../../assets/complock-options.json");

/// CompLock's upstream site origin (used for `/docs/...` attribution links).
pub const SITE: &str = "https://deadlockconfig.com";

/// GitHub mirror repository publishing verified CompLock packs and releases.
pub const MIRROR_REPO: &str = "baxter-society/complock";

/// Browser `Origin` (scheme + host) of the GitHub Pages mirror builders.
pub const MIRROR_ORIGIN: &str = "https://baxter-society.github.io";

/// Primary GitHub Pages mirror serving `meta.json`, `pack-data.json`,
/// `enhanced.json`, and the web builders.
pub const MIRROR_SITE: &str = "https://baxter-society.github.io/complock";

/// Primary CompLock metadata (`meta.json`) on GitHub Pages.
pub const MIRROR_META_URL: &str = "https://baxter-society.github.io/complock/meta.json";

/// Primary CompLock pack data (`pack-data.json`) on GitHub Pages.
pub const MIRROR_PACK_URL: &str = "https://baxter-society.github.io/complock/pack-data.json";

/// Mirror web HP Bar Builder page (`Send to Shiv` bridge supported).
pub const MIRROR_HPBAR_BUILDER_URL: &str = "https://baxter-society.github.io/complock/hpbars/";

/// Mirror web Hitsound Builder page (`Send to Shiv` bridge supported).
pub const MIRROR_HITSOUND_BUILDER_URL: &str = "https://baxter-society.github.io/complock/hitsound/";

/// Primary Enhanced HUD++ catalog URL on GitHub Pages.
pub const ENHANCED_HUD_URL: &str = "https://baxter-society.github.io/complock/enhanced.json";

/// Fallback Enhanced HUD++ catalog URL on [`MIRROR_REPO`] GitHub Releases.
pub const ARTIFACT_ENHANCED_HUD_URL: &str =
    "https://github.com/baxter-society/complock/releases/latest/download/enhanced.json";

/// Hard byte cap on `enhanced.json` before parsing.
pub const MAX_ENHANCED_BYTES: usize = 64 * 1024;

/// Cached Enhanced HUD++ catalog filename inside the shiv cache directory.
pub const ENHANCED_CACHE_FILE: &str = "enhanced.json";

/// CompLock's home page.
pub const SITE_URL: &str = "https://deadlockconfig.com/";

/// CompLock's web HP Bar Builder page.
pub const HPBAR_BUILDER_URL: &str = "https://deadlockconfig.com/docs/hpbars/";

/// CompLock's web Hitsound Builder page.
pub const HITSOUND_BUILDER_URL: &str = "https://deadlockconfig.com/docs/hitsound/";

/// `HoppCX`'s GitHub profile.
pub const HOPPCX_URL: &str = "https://github.com/HoppCX";

/// `jcStani`'s X profile.
pub const JCSTANI_URL: &str = "https://x.com/jcStani";

/// CompLock Ko-fi sponsoring link.
pub const KOFI_URL: &str = "https://ko-fi.com/deadlockconfig";

/// CompLock Discord invite link.
pub const DISCORD_URL: &str = "https://discord.gg/3XtAKEGwvm";

/// Legacy sidecar mod id from removed in-app hitsound builder.
pub const LEGACY_HITSOUND_ID: &str = "complock-gen-hitsound";

/// Legacy sidecar mod id from removed in-app HP bar builder.
pub const LEGACY_HPBAR_ID: &str = "complock-gen-hpbar";

/// Whether `mod_id` is a legacy sidecar id from the removed in-app builders.
#[must_use]
pub fn is_legacy_generated_id(mod_id: &str) -> bool {
    matches!(mod_id, LEGACY_HITSOUND_ID | LEGACY_HPBAR_ID)
}

/// Resolve a CompLock link (site-relative path or `https://` URL) into a
/// vetted `https://` URL for [`crate::link::open_web_link`].
#[must_use]
pub fn site_url(path_or_url: &str) -> Option<String> {
    let raw = path_or_url.trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = if raw.starts_with('/') {
        format!("{SITE}{raw}")
    } else {
        raw.to_owned()
    };
    crate::link::is_web_link(&candidate).then_some(candidate)
}

/// Shown when the pack's `app_min` is newer than [`PACK_APP_VERSION`] or a
/// newer `model` is supported by an already-published Shiv release.
pub const UPDATE_NEEDED: &str = "shiv update needed";

/// The pack-data app version CompLock compares `app_min` with (`Web.AppVersion`).
pub const PACK_APP_VERSION: u64 = 3;

/// Current CompLock data-model level supported by this build of Shiv.
pub const MODEL_LEVEL: u64 = 1;

/// Current artifact wrapper schema supported by this build of Shiv.
pub const ARTIFACT_SCHEMA: u64 = 1;

/// Fallback artifact metadata (`meta.json`) on [`MIRROR_REPO`] GitHub Releases.
pub const ARTIFACT_META_URL: &str =
    "https://github.com/baxter-society/complock/releases/latest/download/meta.json";

/// Fallback pack data (`pack-data.json`) on [`MIRROR_REPO`] GitHub Releases.
pub const ARTIFACT_PACK_URL: &str =
    "https://github.com/baxter-society/complock/releases/latest/download/pack-data.json";

/// Hard byte cap on `meta.json` before parsing.
pub const MAX_META_BYTES: usize = 16 * 1024;

/// Hard byte cap on `pack-data.json` before parsing.
pub const MAX_PACK_BYTES: usize = 2 * 1024 * 1024;

/// How long a successful look at the published artifact stays current while the screen is open.
pub const PACK_REFRESH: Duration = Duration::from_mins(5);

/// The cached pack-data file inside the shiv cache directory.
pub const PACK_CACHE_FILE: &str = "pack-data.json";

/// The cached metadata file inside the shiv cache directory.
pub const PACK_META_CACHE_FILE: &str = "pack-meta.json";

/// The game build the settings were crafted for, from the site's meta.
#[must_use]
pub fn game() -> &'static str {
    build_meta().map_or("", |meta| meta.game.as_str())
}

/// When the embedded files were fetched, as `YYYY-MM-DD`.
#[must_use]
pub fn fetched() -> &'static str {
    build_meta().map_or("", |meta| meta.fetched.as_str())
}

const COMPLOCK_SCENE_SYSTEM_KEYS: [&str; 3] =
    ["NonTexturedGradientFog", "CubemapFog", "VolumetricFog"];

const MONITORED_GAMEINFO_SECTIONS: [&str; 5] = [
    "SceneSystem",
    "WorldRenderer",
    "Particles",
    "RenderSystem",
    "Engine2",
];

pub(super) fn is_mapped_entry(path: &[String]) -> bool {
    path.len() == 2
        && (path[0].eq_ignore_ascii_case("ConVars")
            || (path[0].eq_ignore_ascii_case("SceneSystem")
                && COMPLOCK_SCENE_SYSTEM_KEYS
                    .iter()
                    .any(|k| path[1].eq_ignore_ascii_case(k))))
}

/// CompLock's `gameinfo.gi` settings as staged entries: every scalar pair in
/// their `ConVars` block plus their `SceneSystem` fog overrides, in file order.
/// The file is the only source of truth; a malformed asset yields no entries,
/// which the core test on the asset catches before it reaches a build.
#[must_use]
pub fn entries() -> Vec<ConfigEntry> {
    entries_of(GAMEINFO)
}

/// The `ConVars` and `SceneSystem` fog overrides of a `gameinfo.gi` text as
/// staged entries, as [`entries`] reads the embedded one.
pub(super) fn entries_of(gameinfo: &str) -> Vec<ConfigEntry> {
    let Ok(doc) = SourceDocument::parse(gameinfo, parse_options()) else {
        return Vec::new();
    };
    doc.sites
        .iter()
        .filter_map(|site| {
            let SourceKind::Scalar { value, .. } = &site.kind else {
                return None;
            };
            let path: &[String] = site.path.split_first().map_or(&site.path, |(_, rest)| rest);
            is_mapped_entry(path).then(|| ConfigEntry {
                path: path.to_vec(),
                value: Some(value.clone()),
            })
        })
        .collect()
}

pub const MOD_PREFIX: &str = "complock-";

/// The id of the HUD++ base among the CompLock mod ids (`complock-hud`).
pub const HUD_ID: &str = "hud";

/// The baked options list in [`OPTIONS`].
#[must_use]
pub fn options() -> &'static [PackOption] {
    &pack_data().options
}

/// The pack's group headings, in the site's order.
#[must_use]
pub fn groups() -> &'static [Group] {
    &pack_data().groups
}

/// The HUD++ base with its damage-number choices, when the pack data has one.
#[must_use]
pub fn hud() -> Option<&'static Hud> {
    pack_data().hud.as_ref()
}

/// The gameinfo card: the lines every pack adds, and the FOV slider's range.
#[must_use]
pub fn gameinfo_card() -> Option<&'static GameinfoCard> {
    pack_data().gameinfo.as_ref()
}

/// The field of view the gameinfo card's slider writes.
#[must_use]
pub fn fov() -> Option<&'static Fov> {
    pack_data().gameinfo.as_ref().and_then(|c| c.fov.as_ref())
}

#[cfg(test)]
mod tests;
