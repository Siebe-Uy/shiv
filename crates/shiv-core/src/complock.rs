//! CompLock's engine settings, from [deadlockconfig.com](https://deadlockconfig.com/):
//! the ConVars of their published `gameinfo.gi`, staged into the Performance
//! screen and written through [`crate::perf::apply`], and their pack options
//! — the paks and per-option convar deltas the site's Pack Builder assembles
//! into one zip.
//!
//! Live updates are published by the `complock-watch` workflow to the rolling
//! `complock-data` GitHub prerelease (`pack-data.json` and `meta.json`),
//! gated on `schema`, `model` ([`MODEL_LEVEL`]), `source_sha256`, and
//! `app_min` ([`PACK_APP_VERSION`]). The assets embedded at build time act as
//! the first-paint and offline seed; their mod paks are ordinary mods Shiv
//! manages like any other, downloaded through [`part_url`] and installed
//! through [`crate::install::install_files`].

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use kv_parser::{ParseOptions, SourceDocument, SourceKind};
use serde::{Deserialize, Serialize};

use crate::perf::ConfigEntry;

const GAMEINFO: &str = include_str!("../assets/complock-gameinfo.gi");
const META: &str = include_str!("../assets/complock.json");
const OPTIONS: &str = include_str!("../assets/complock-options.json");

/// Where the pack data's part urls download from: they are site-relative.
pub const SITE: &str = "https://deadlockconfig.com";

/// Where the enhanced HUD++ mirror serves `enhanced.json` and enhanced `.z` parts.
pub const MIRROR_SITE: &str = "https://complock-mirror.luxus-1e2.workers.dev";

/// Mirror web HP Bar Builder page (`Send to Shiv` bridge supported).
pub const MIRROR_HPBAR_BUILDER_URL: &str = "https://complock-mirror.luxus-1e2.workers.dev/hpbars/";

/// Mirror web Hitsound Builder page (`Send to Shiv` bridge supported).
pub const MIRROR_HITSOUND_BUILDER_URL: &str =
    "https://complock-mirror.luxus-1e2.workers.dev/hitsound/";

/// Published Enhanced HUD++ catalog URL on the mirror worker.
pub const ENHANCED_HUD_URL: &str = "https://complock-mirror.luxus-1e2.workers.dev/enhanced.json";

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

/// Tag of the rolling prerelease that publishes CompLock pack data.
pub const ARTIFACT_RELEASE_TAG: &str = "complock-data";

/// Published artifact metadata (`meta.json`) on GitHub Releases.
pub const ARTIFACT_META_URL: &str =
    "https://github.com/baxter-society/shiv/releases/download/complock-data/meta.json";

/// Published pack data (`pack-data.json`) on GitHub Releases.
pub const ARTIFACT_PACK_URL: &str =
    "https://github.com/baxter-society/shiv/releases/download/complock-data/pack-data.json";

/// Hard byte cap on `meta.json` before parsing.
pub const MAX_META_BYTES: usize = 16 * 1024;

/// Hard byte cap on `pack-data.json` before parsing.
pub const MAX_PACK_BYTES: usize = 2 * 1024 * 1024;

/// Hard byte cap on the live `deadlockconfig.com` HTML page before scanning.
pub const MAX_SITE_HTML_BYTES: usize = 2 * 1024 * 1024;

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

fn is_mapped_entry(path: &[String]) -> bool {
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
fn entries_of(gameinfo: &str) -> Vec<ConfigEntry> {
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

#[derive(Deserialize)]
struct BakedMeta {
    #[serde(default = "default_schema")]
    schema: u64,
    #[serde(default = "default_model")]
    model: u64,
    game: String,
    fetched: String,
}

fn default_schema() -> u64 {
    ARTIFACT_SCHEMA
}

fn default_model() -> u64 {
    1
}

/// The parsed meta, or `None` when the workflow wrote something malformed —
/// which the core test on the asset catches before it reaches a build.
fn build_meta() -> Option<&'static BakedMeta> {
    static META_ONCE: OnceLock<Option<BakedMeta>> = OnceLock::new();
    META_ONCE.get_or_init(parse_meta).as_ref()
}

fn parse_meta() -> Option<BakedMeta> {
    let meta: BakedMeta = serde_json::from_str(META).ok()?;
    (meta.schema == ARTIFACT_SCHEMA && meta.model >= 1 && meta.model <= MODEL_LEVEL).then_some(meta)
}

fn baked_model() -> u64 {
    build_meta().map_or(MODEL_LEVEL, |meta| meta.model)
}

/// Source 2 reads backslashes literally in gameinfo.gi (as in perf).
fn parse_options() -> ParseOptions {
    ParseOptions {
        allow_escape_sequences: false,
        ..ParseOptions::default()
    }
}

/// The site's `gameinfo` maps (`{"cvar": "value"}`) as staged entries, in
/// the order the JSON lists them.
fn convar_map<'de, D>(d: D) -> Result<Vec<ConfigEntry>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Convars;
    impl<'de> serde::de::Visitor<'de> for Convars {
        type Value = Vec<ConfigEntry>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a map of convar names to values")
        }
        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: serde::de::MapAccess<'de>,
        {
            let mut out = Vec::new();
            while let Some((name, value)) = map.next_entry::<String, String>()? {
                out.push(ConfigEntry {
                    path: vec!["ConVars".into(), name],
                    value: Some(value),
                });
            }
            Ok(out)
        }
    }
    d.deserialize_map(Convars)
}

/// The site writes a part's `url` as one string or as the list of a big
/// pak's numbered pieces; both mean the same list.
fn url_list<'de, D>(d: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Urls {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Urls::deserialize(d)? {
        Urls::One(url) => vec![url],
        Urls::Many(urls) => urls,
    })
}

/// A date the site stamps on a card, as `YYYY-MM-DD`.
fn deserialize_updated_date<'de, D>(d: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    struct RawUpdated {
        #[serde(default)]
        date: Option<String>,
    }
    Ok(RawUpdated::deserialize(d)?.date)
}

#[derive(Deserialize)]
struct RawClip {
    #[serde(default)]
    poster: Option<String>,
    #[serde(default)]
    webm: Option<String>,
    #[serde(default)]
    mp4: Option<String>,
}

#[derive(Deserialize)]
struct RawPreviewShot {
    #[serde(default)]
    area: String,
    #[serde(default)]
    src: Option<String>,
    #[serde(default)]
    clip: Option<RawClip>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    caption: String,
    #[serde(default)]
    alt: String,
}

#[derive(Deserialize)]
struct RawPreviewPic {
    #[serde(default)]
    src: String,
    #[serde(default)]
    caption: String,
    #[serde(default)]
    alt: String,
}

#[derive(Deserialize)]
struct RawEstScale {
    #[serde(default)]
    n: f64,
    #[serde(default)]
    avg: f64,
    #[serde(default)]
    low: f64,
}

#[derive(Deserialize)]
struct RawArtifact {
    #[serde(default)]
    app_min: Option<serde_json::Value>,
    #[serde(default)]
    game: String,
    gameinfo: String,
    #[serde(default)]
    est_scale: Option<RawEstScale>,
    base: Vec<RawBase>,
    #[serde(default)]
    group: Vec<RawGroup>,
    option: Vec<RawOption>,
    files: BTreeMap<String, RawPak>,
}

#[derive(Deserialize)]
struct RawDoc {
    #[serde(default)]
    est_scale: Option<RawEstScale>,
    #[serde(default)]
    base: Vec<RawBase>,
    #[serde(default)]
    group: Vec<RawGroup>,
    #[serde(default)]
    option: Vec<RawOption>,
    #[serde(default)]
    files: BTreeMap<String, RawPak>,
}

#[derive(Deserialize)]
struct RawGroup {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct RawOption {
    id: String,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    link_text: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    how: Option<String>,
    #[serde(default)]
    warn: Option<String>,
    #[serde(default)]
    avg: Option<String>,
    #[serde(default)]
    low: Option<String>,
    #[serde(default)]
    est_avg: Option<String>,
    #[serde(default)]
    est_low: Option<String>,
    #[serde(default)]
    on: bool,
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    before_label: Option<String>,
    #[serde(default)]
    after_label: Option<String>,
    #[serde(default)]
    split: Option<u8>,
    #[serde(default, rename = "pic")]
    pics: Vec<RawPreviewPic>,
    #[serde(default, deserialize_with = "deserialize_updated_date")]
    updated: Option<String>,
    #[serde(default)]
    pak: Option<String>,
    #[serde(default)]
    paks: Vec<String>,
    #[serde(default)]
    flag: Option<String>,
    #[serde(default)]
    included: Option<String>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo_else: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo_off: Vec<ConfigEntry>,
    #[serde(default)]
    choice: Vec<RawChoice>,
}

#[derive(Deserialize)]
struct RawChoice {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    warn: Option<String>,
    #[serde(default)]
    avg: Option<String>,
    #[serde(default)]
    low: Option<String>,
    #[serde(default)]
    est_avg: Option<String>,
    #[serde(default)]
    est_low: Option<String>,
    #[serde(default)]
    clip: Option<RawClip>,
    #[serde(default)]
    flag: Option<String>,
    #[serde(default)]
    default: bool,
    #[serde(default)]
    pak: Option<String>,
    #[serde(default)]
    paks: Vec<String>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo_off: Vec<ConfigEntry>,
}

#[derive(Deserialize)]
struct RawBase {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    link_text: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    avg: Option<String>,
    #[serde(default)]
    low: Option<String>,
    #[serde(default, deserialize_with = "deserialize_updated_date")]
    updated: Option<String>,
    #[serde(default)]
    pak: Option<String>,
    #[serde(default)]
    paks: Vec<String>,
    #[serde(default)]
    variants: BTreeMap<String, String>,
    #[serde(default)]
    choice_label: Option<String>,
    #[serde(default)]
    choice: Vec<RawChoice>,
    #[serde(default, rename = "shot")]
    shots: Vec<RawPreviewShot>,
    #[serde(default, deserialize_with = "convar_map")]
    gameinfo: Vec<ConfigEntry>,
    #[serde(default)]
    fov: Option<RawFov>,
}

#[derive(Deserialize)]
struct RawFov {
    cvar: String,
    #[serde(default)]
    default: Option<String>,
    #[serde(default)]
    from: f64,
    #[serde(default)]
    to: f64,
    #[serde(default)]
    by: f64,
    #[serde(default)]
    src: Option<String>,
    #[serde(default)]
    src_at: Option<f64>,
    #[serde(default)]
    alt: Option<String>,
}

#[derive(Deserialize)]
struct RawPak {
    #[serde(default)]
    title: String,
    #[serde(default)]
    parts: Vec<RawPart>,
}

#[derive(Deserialize)]
struct RawPart {
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    crc: u32,
    #[serde(default)]
    csize: u64,
    #[serde(default, deserialize_with = "url_list")]
    url: Vec<String>,
}

/// One VPK file of a pak: the raw-DEFLATE stream its `urls` download — a
/// big pak arrives in numbered pieces that concatenate, in order, into the
/// one stream — and the size and CRC the decompressed VPK must have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub size: u64,
    pub crc: u32,
    pub csize: u64,
    pub urls: Vec<String>,
}

/// One downloadable pak of the site's pack, as the files list describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pak {
    pub title: String,
    pub parts: Vec<Part>,
}

impl Pak {
    /// The pak's total download size: every part's compressed size added.
    #[must_use]
    pub fn download_size(&self) -> u64 {
        self.parts.iter().map(|p| p.csize).sum()
    }
}

/// Feature preview shot attached to HUD++.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewShot {
    pub area: String,
    pub src: String,
    pub title: String,
    pub caption: String,
    pub alt: String,
}

/// Option preview image without a before/after pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewPic {
    pub src: String,
    pub caption: String,
    pub alt: String,
}

/// Overlap exponent scaling curve used by the Pack Builder FPS estimator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EstScale {
    pub n: f64,
    pub avg: f64,
    pub low: f64,
}

/// A version of an option or the HUD base: its own pak and convar lines,
/// and the lines it comments out (`off_convars`) when it is the one picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub title: String,
    pub text: Option<String>,
    pub warn: Option<String>,
    pub avg: Option<String>,
    pub low: Option<String>,
    pub est_avg: Option<String>,
    pub est_low: Option<String>,
    pub poster: Option<String>,
    pub clip_webm: Option<String>,
    pub clip_mp4: Option<String>,
    /// The HUD variant this choice swaps the base pak for.
    pub flag: Option<String>,
    pub default: bool,
    pub pak: Option<Pak>,
    pub convars: Vec<ConfigEntry>,
    pub off_convars: Vec<ConfigEntry>,
}

/// One of the site's options: a pak to install, convars to stage, or both.
/// `convars` are the lines an on option writes; `off_convars` the lines an
/// option with an explicit off state writes instead (the site's
/// `gameinfo_else`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackOption {
    pub id: String,
    pub group: Option<String>,
    pub title: String,
    pub by: Option<String>,
    pub link: Option<String>,
    pub link_text: Option<String>,
    pub avg: Option<String>,
    pub low: Option<String>,
    pub est_avg: Option<String>,
    pub est_low: Option<String>,
    pub default_on: bool,
    pub text: Option<String>,
    pub how: Option<String>,
    pub warn: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    pub before_label: Option<String>,
    pub after_label: Option<String>,
    pub split: Option<u8>,
    pub pics: Vec<PreviewPic>,
    pub updated: Option<String>,
    pub flag: Option<String>,
    pub included: Option<String>,
    pub pak: Option<Pak>,
    pub convars: Vec<ConfigEntry>,
    pub off_convars: Vec<ConfigEntry>,
    pub off_comment_convars: Vec<ConfigEntry>,
    pub choices: Vec<Choice>,
}

/// The HUD++ base of the pack: the pak every pack starts from, with the
/// damage-number choices that swap it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hud {
    pub id: String,
    pub title: String,
    pub by: Option<String>,
    pub link: Option<String>,
    pub link_text: Option<String>,
    pub text: Option<String>,
    pub avg: Option<String>,
    pub low: Option<String>,
    pub updated: Option<String>,
    pub choice_label: Option<String>,
    pub default_pak: Option<Pak>,
    pub variants: BTreeMap<String, Pak>,
    pub choices: Vec<Choice>,
    pub shots: Vec<PreviewShot>,
}

/// A single enhancement included in [`EnhancedHud`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudEnhancement {
    pub id: String,
    pub title: String,
    pub desc: String,
}

/// Side-by-side Enhanced HUD++ variants built on top of CompLock's HUD++.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnhancedHud {
    pub game: String,
    pub fetched: String,
    pub patches_sha256: String,
    pub enhancements: Vec<HudEnhancement>,
    pub default_pak: Option<Pak>,
    pub default_upstream_crc: Option<u32>,
    pub variants: BTreeMap<String, Pak>,
    pub variant_upstream_crcs: BTreeMap<String, u32>,
}

fn hud_flag_combinations<'a>(
    hud: &'a Hud,
    index: usize,
    extra_flags: &[&'a str],
) -> (Option<&'a str>, Option<String>) {
    let choice_flag = hud.choices.get(index).and_then(|c| c.flag.as_deref());
    let mut flags: Vec<&str> = Vec::with_capacity(extra_flags.len() + 1);
    if let Some(f) = choice_flag.filter(|f| !f.is_empty()) {
        flags.push(f);
    }
    for &f in extra_flags {
        if !f.is_empty() && !flags.contains(&f) {
            flags.push(f);
        }
    }
    let combined = if flags.is_empty() {
        None
    } else {
        flags.sort_unstable();
        Some(flags.join("+"))
    };
    (choice_flag, combined)
}

#[derive(Deserialize)]
struct RawEnhancement {
    id: String,
    title: String,
    #[serde(default)]
    desc: String,
}

#[derive(Deserialize)]
struct RawEnhancedPart {
    name: String,
    size: u64,
    crc: u32,
    csize: u64,
    #[serde(deserialize_with = "url_list")]
    url: Vec<String>,
}

#[derive(Deserialize)]
struct RawEnhancedEntry {
    title: String,
    upstream_crc: u32,
    parts: Vec<RawEnhancedPart>,
}

#[derive(Deserialize)]
struct RawEnhancedHudTable {
    #[serde(default)]
    default: Option<RawEnhancedEntry>,
    #[serde(default)]
    variants: BTreeMap<String, RawEnhancedEntry>,
}

#[derive(Deserialize)]
struct RawEnhancedDoc {
    schema: u64,
    game: String,
    #[serde(default)]
    fetched: String,
    #[serde(default)]
    patches_sha256: String,
    #[serde(default)]
    enhancements: Vec<RawEnhancement>,
    hud: RawEnhancedHudTable,
}

fn convert_enhanced_entry(entry: RawEnhancedEntry) -> Option<(Pak, u32)> {
    if entry.parts.is_empty() {
        return None;
    }
    let mut parts = Vec::with_capacity(entry.parts.len());
    for part in entry.parts {
        if part.name.is_empty() || part.size == 0 || part.csize == 0 || part.url.is_empty() {
            return None;
        }
        let mut urls = Vec::with_capacity(part.url.len());
        for raw_url in part.url {
            urls.push(resolve_enhanced_url(&raw_url)?);
        }
        parts.push(Part {
            name: part.name,
            size: part.size,
            crc: part.crc,
            csize: part.csize,
            urls,
        });
    }
    Some((
        Pak {
            title: entry.title,
            parts,
        },
        entry.upstream_crc,
    ))
}

impl EnhancedHud {
    /// Parse and validate an `enhanced.json` payload, resolving relative `/dl/pack/*.z`
    /// URLs against [`MIRROR_SITE`].
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        if text.len() > MAX_ENHANCED_BYTES {
            return None;
        }
        let doc: RawEnhancedDoc = serde_json::from_str(text).ok()?;
        if doc.schema != ARTIFACT_SCHEMA
            || doc.game.is_empty()
            || !doc.game.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }

        let (default_pak, default_upstream_crc) = match doc.hud.default {
            Some(entry) => {
                let (pak, crc) = convert_enhanced_entry(entry)?;
                (Some(pak), Some(crc))
            }
            None => (None, None),
        };
        let mut variants = BTreeMap::new();
        let mut variant_upstream_crcs = BTreeMap::new();
        for (flag, entry) in doc.hud.variants {
            let (pak, crc) = convert_enhanced_entry(entry)?;
            variants.insert(flag.clone(), pak);
            variant_upstream_crcs.insert(flag, crc);
        }
        if default_pak.is_none() && variants.is_empty() {
            return None;
        }

        Some(Self {
            game: doc.game,
            fetched: doc.fetched,
            patches_sha256: doc.patches_sha256,
            enhancements: doc
                .enhancements
                .into_iter()
                .map(|e| HudEnhancement {
                    id: e.id,
                    title: e.title,
                    desc: e.desc,
                })
                .collect(),
            default_pak,
            default_upstream_crc,
            variants,
            variant_upstream_crcs,
        })
    }

    /// Resolve the enhanced HUD++ pak matching `hud`'s choice `index` and `extra_flags`.
    #[must_use]
    pub fn pak_for_flags(&self, hud: &Hud, index: usize, extra_flags: &[&str]) -> Option<&Pak> {
        let (choice_flag, combined) = hud_flag_combinations(hud, index, extra_flags);
        if let Some(key) = combined.as_deref()
            && let Some(pak) = self.variants.get(key)
        {
            return Some(pak);
        }
        choice_flag
            .and_then(|f| self.variants.get(f))
            .or(self.default_pak.as_ref())
    }

    /// The upstream pak CRC this enhanced build was patched from for `index` and `extra_flags`.
    #[must_use]
    pub fn upstream_crc_for_flags(
        &self,
        hud: &Hud,
        index: usize,
        extra_flags: &[&str],
    ) -> Option<u32> {
        let (choice_flag, combined) = hud_flag_combinations(hud, index, extra_flags);
        if let Some(key) = combined.as_deref()
            && let Some(&crc) = self.variant_upstream_crcs.get(key)
        {
            return Some(crc);
        }
        choice_flag
            .and_then(|f| self.variant_upstream_crcs.get(f).copied())
            .or(self.default_upstream_crc)
    }

    /// True when this enhanced build matches the upstream HUD++ pak CRC for `index` and `extra_flags`.
    #[must_use]
    pub fn matches_upstream(&self, hud: &Hud, index: usize, extra_flags: &[&str]) -> bool {
        let Some(expected) = hud
            .pak_for_flags(index, extra_flags)
            .and_then(|p| p.parts.first())
            .map(|pt| pt.crc)
        else {
            return false;
        };
        self.upstream_crc_for_flags(hud, index, extra_flags) == Some(expected)
    }

    /// Every enhanced HUD++ pak (default plus all variants).
    pub fn all_paks(&self) -> impl Iterator<Item = &Pak> {
        self.default_pak.iter().chain(self.variants.values())
    }

    /// True when any enhanced HUD++ pak carries `revision(pak) == rev`.
    #[must_use]
    pub fn contains_revision(&self, rev: &str) -> bool {
        self.all_paks().any(|pak| revision(pak) == rev)
    }
}

fn resolve_enhanced_url(raw_url: &str) -> Option<String> {
    if raw_url.is_empty()
        || raw_url
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || raw_url.contains('\\')
    {
        return None;
    }
    if raw_url.starts_with("https://") || is_loopback_http(raw_url) {
        return Some(raw_url.to_owned());
    }
    let name = raw_url.strip_prefix("/dl/pack/")?;
    if name.is_empty()
        || name.contains('/')
        || name == "."
        || name == ".."
        || !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("z"))
    {
        return None;
    }
    Some(format!("{MIRROR_SITE}{raw_url}"))
}

impl Hud {
    /// The pak the choice at `index` installs: its flag's variant when one
    /// exists, else the base pak.
    #[must_use]
    pub fn pak_of_choice(&self, index: usize) -> Option<&Pak> {
        self.pak_for_flags(index, &[])
    }

    /// The pak for choice `index` combined with any active option `extra_flags`
    /// (sorted and joined with `+` against `variants`), falling back to the
    /// choice flag alone, then `default_pak`.
    #[must_use]
    pub fn pak_for_flags(&self, index: usize, extra_flags: &[&str]) -> Option<&Pak> {
        let (choice_flag, combined) = hud_flag_combinations(self, index, extra_flags);
        if let Some(key) = combined.as_deref()
            && let Some(pak) = self.variants.get(key)
        {
            return Some(pak);
        }
        choice_flag
            .and_then(|f| self.variants.get(f))
            .or(self.default_pak.as_ref())
    }
}

/// The field of view the site's gameinfo card carries: the convar its
/// slider writes, with the range and step the site states.
#[derive(Debug, Clone, PartialEq)]
pub struct Fov {
    pub cvar: String,
    pub default: String,
    pub from: f64,
    pub to: f64,
    pub by: f64,
    pub src: Option<String>,
    pub src_at: Option<f64>,
    pub alt: Option<String>,
}

/// The gameinfo card of the pack: the convar lines every pack the site
/// builds adds on top of their published gameinfo.gi, and the FOV slider.
#[derive(Debug, Clone, PartialEq)]
pub struct GameinfoCard {
    pub id: String,
    pub title: String,
    pub by: Option<String>,
    pub link: Option<String>,
    pub link_text: Option<String>,
    pub text: Option<String>,
    pub avg: Option<String>,
    pub low: Option<String>,
    pub updated: Option<String>,
    pub convars: Vec<ConfigEntry>,
    pub fov: Option<Fov>,
}

/// A heading the site groups its options under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub text: String,
}

/// The pack data resolved: the paks an option, choice or base names are
/// looked up in the site's files list.
#[derive(Debug, Clone, Default, PartialEq)]
struct PackData {
    est_scale: Option<EstScale>,
    hud: Option<Hud>,
    gameinfo: Option<GameinfoCard>,
    groups: Vec<Group>,
    options: Vec<PackOption>,
}

fn pack_data() -> &'static PackData {
    &baked_pack_cell().data
}

fn parse_pack(text: &str) -> Option<PackData> {
    let raw: RawDoc = serde_json::from_str(text).ok()?;
    Some(pack_from_raw(&raw))
}

fn pack_from_raw(raw: &RawDoc) -> PackData {
    build_pack_data(
        raw.est_scale.as_ref(),
        &raw.base,
        &raw.group,
        &raw.option,
        &raw.files,
    )
}

#[allow(
    clippy::too_many_lines,
    reason = "maps raw CompLock artifact tables to typed runtime structs in one pass"
)]
fn build_pack_data(
    raw_est_scale: Option<&RawEstScale>,
    raw_base: &[RawBase],
    raw_group: &[RawGroup],
    raw_option: &[RawOption],
    raw_files: &BTreeMap<String, RawPak>,
) -> PackData {
    let pak = |name: &Option<String>, extra: &[String]| {
        let mut names: Vec<&str> = Vec::new();
        if let Some(n) = name.as_deref() {
            names.push(n);
        }
        for e in extra {
            if !names.contains(&e.as_str()) {
                names.push(e.as_str());
            }
        }
        let mut title: Option<String> = None;
        let mut parts: Vec<Part> = Vec::new();
        let mut seen_parts = BTreeSet::new();
        for n in names {
            let Some(p) = raw_files.get(n) else {
                continue;
            };
            if title.is_none() {
                title = Some(p.title.clone());
            }
            for part in &p.parts {
                if seen_parts.insert(part.name.clone()) {
                    parts.push(Part {
                        name: part.name.clone(),
                        size: part.size,
                        crc: part.crc,
                        csize: part.csize,
                        urls: part.url.clone(),
                    });
                }
            }
        }
        title.map(|t| Pak { title: t, parts })
    };
    let choice = |c: &RawChoice| Choice {
        id: c.id.clone(),
        title: c.title.clone(),
        text: c.text.clone(),
        warn: c.warn.clone(),
        avg: c.avg.clone(),
        low: c.low.clone(),
        est_avg: c.est_avg.clone(),
        est_low: c.est_low.clone(),
        poster: c.clip.as_ref().and_then(|clip| clip.poster.clone()),
        clip_webm: c.clip.as_ref().and_then(|clip| clip.webm.clone()),
        clip_mp4: c.clip.as_ref().and_then(|clip| clip.mp4.clone()),
        flag: c.flag.clone(),
        default: c.default,
        pak: pak(&c.pak, &c.paks),
        convars: c.gameinfo.clone(),
        off_convars: c.gameinfo_off.clone(),
    };
    let hud = raw_base.iter().find(|b| !b.choice.is_empty());
    let gameinfo = raw_base.iter().find(|b| b.fov.is_some());
    PackData {
        est_scale: raw_est_scale.map(|s| EstScale {
            n: s.n,
            avg: s.avg,
            low: s.low,
        }),
        hud: hud.map(|h| parse_hud(h, &pak, &choice)),
        gameinfo: gameinfo.map(parse_gameinfo),
        groups: raw_group
            .iter()
            .map(|g| Group {
                id: g.id.clone(),
                title: g.title.clone(),
                text: g.text.clone(),
            })
            .collect(),
        options: raw_option
            .iter()
            .map(|o| PackOption {
                id: o.id.clone(),
                group: o.group.clone(),
                title: o.title.clone(),
                by: o.by.clone(),
                link: o.link.clone(),
                link_text: o.link_text.clone(),
                avg: o.avg.clone(),
                low: o.low.clone(),
                est_avg: o.est_avg.clone(),
                est_low: o.est_low.clone(),
                default_on: o.on,
                text: o.text.clone(),
                how: o.how.clone(),
                warn: o.warn.clone(),
                before: o.before.clone(),
                after: o.after.clone(),
                before_label: o.before_label.clone(),
                after_label: o.after_label.clone(),
                split: o.split,
                pics: o
                    .pics
                    .iter()
                    .map(|p| PreviewPic {
                        src: p.src.clone(),
                        caption: p.caption.clone(),
                        alt: p.alt.clone(),
                    })
                    .collect(),
                updated: o.updated.clone(),
                flag: o.flag.clone(),
                included: o.included.clone(),
                pak: pak(&o.pak, &o.paks),
                convars: o.gameinfo.clone(),
                off_convars: o.gameinfo_else.clone(),
                off_comment_convars: o.gameinfo_off.clone(),
                choices: o.choice.iter().map(&choice).collect(),
            })
            .collect(),
    }
}

type PakLookup<'a> = dyn Fn(&Option<String>, &[String]) -> Option<Pak> + 'a;

fn parse_hud(hud: &RawBase, pak: &PakLookup<'_>, choice: &dyn Fn(&RawChoice) -> Choice) -> Hud {
    Hud {
        id: hud.id.clone(),
        title: hud.title.clone(),
        by: hud.by.clone(),
        link: hud.link.clone(),
        link_text: hud.link_text.clone(),
        text: hud.text.clone(),
        avg: hud.avg.clone(),
        low: hud.low.clone(),
        updated: hud.updated.clone(),
        choice_label: hud.choice_label.clone(),
        default_pak: pak(&hud.pak, &hud.paks),
        variants: hud
            .variants
            .iter()
            .filter_map(|(flag, name)| pak(&Some(name.clone()), &[]).map(|p| (flag.clone(), p)))
            .collect(),
        choices: hud.choice.iter().map(choice).collect(),
        shots: hud
            .shots
            .iter()
            .filter_map(|s| {
                let src = s
                    .src
                    .clone()
                    .or_else(|| s.clip.as_ref().and_then(|c| c.poster.clone()))?;
                Some(PreviewShot {
                    area: s.area.clone(),
                    src,
                    title: s.title.clone(),
                    caption: s.caption.clone(),
                    alt: s.alt.clone(),
                })
            })
            .collect(),
    }
}

fn parse_gameinfo(b: &RawBase) -> GameinfoCard {
    GameinfoCard {
        id: b.id.clone(),
        title: b.title.clone(),
        by: b.by.clone(),
        link: b.link.clone(),
        link_text: b.link_text.clone(),
        text: b.text.clone(),
        avg: b.avg.clone(),
        low: b.low.clone(),
        updated: b.updated.clone(),
        convars: b.gameinfo.clone(),
        fov: b.fov.as_ref().map(|f| Fov {
            cvar: f.cvar.clone(),
            default: f.default.clone().unwrap_or_default(),
            from: f.from,
            to: f.to,
            by: f.by,
            src: f.src.clone(),
            src_at: f.src_at,
            alt: f.alt.clone(),
        }),
    }
}

/// Where a [`PackLoad`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackOrigin {
    /// The published artifact, just now.
    Live,
    /// The last adopted artifact, kept in the shiv cache.
    Cache,
    /// The `include_str!` copies shipped with this build.
    Baked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Compatibility {
    Adopted,
    Waiting { requires_shiv: Option<String> },
    AppMinExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ArtifactMeta {
    schema: u64,
    model: u64,
    #[serde(default)]
    requires_shiv: Option<String>,
    game: String,
    fetched: String,
    #[serde(default)]
    source: String,
    source_sha256: String,
}

/// One resolved pack: the options, the `gameinfo` text, and compatibility
/// state (`app_min`, `schema`, and `model`).
#[derive(Debug, Clone, PartialEq)]
pub struct PackLoad {
    origin: PackOrigin,
    compat: Compatibility,
    game: String,
    fetched: String,
    source_sha256: String,
    gameinfo_text: String,
    data: PackData,
    entries: Arc<[ConfigEntry]>,
    enhanced_hud: Option<EnhancedHud>,
}

impl PackLoad {
    /// Where this pack was read from.
    #[must_use]
    pub fn origin(&self) -> PackOrigin {
        self.origin
    }

    /// The pack's `app_min` is a number greater than [`PACK_APP_VERSION`].
    #[must_use]
    pub fn too_old(&self) -> bool {
        matches!(self.compat, Compatibility::AppMinExceeded)
    }

    /// The published artifact has a newer `schema` or `model` than this build supports,
    /// so Shiv stayed on its last compatible data.
    #[must_use]
    pub fn waiting(&self) -> bool {
        matches!(self.compat, Compatibility::Waiting { .. })
    }

    /// The first Shiv release version known to support the waiting artifact's
    /// `model`, or `None` while no release has tagged support yet.
    #[must_use]
    pub fn requires_shiv(&self) -> Option<&str> {
        match &self.compat {
            Compatibility::Waiting { requires_shiv } => requires_shiv.as_deref(),
            Compatibility::Adopted | Compatibility::AppMinExceeded => None,
        }
    }

    /// Whether the UI should show [`UPDATE_NEEDED`]: always when `app_min`
    /// exceeds [`PACK_APP_VERSION`], and when waiting on a newer `model` only
    /// once `requires_shiv` is set and `release_ready(requires_shiv)` holds.
    #[must_use]
    pub fn needs_update(&self, release_ready: impl FnOnce(&str) -> bool) -> bool {
        match &self.compat {
            Compatibility::Adopted => false,
            Compatibility::AppMinExceeded => true,
            Compatibility::Waiting { requires_shiv } => {
                requires_shiv.as_deref().is_some_and(release_ready)
            }
        }
    }

    /// The game build the settings were crafted for.
    #[must_use]
    pub fn game(&self) -> &str {
        &self.game
    }

    /// When this copy was fetched, as `YYYY-MM-DD`.
    #[must_use]
    pub fn fetched(&self) -> &str {
        &self.fetched
    }

    /// SHA-256 hex digest of the pack-data payload this copy came from.
    #[must_use]
    pub fn source_sha256(&self) -> &str {
        &self.source_sha256
    }

    /// The site's options, in the order the pack data lists them.
    #[must_use]
    pub fn options(&self) -> &[PackOption] {
        &self.data.options
    }

    /// The pack's group headings, in the site's order.
    #[must_use]
    pub fn groups(&self) -> &[Group] {
        &self.data.groups
    }

    /// The HUD++ base, when the pack data has one.
    #[must_use]
    pub fn hud(&self) -> Option<&Hud> {
        self.data.hud.as_ref()
    }

    /// Side-by-side Enhanced HUD++ catalog fetched from the mirror, when available.
    #[must_use]
    pub fn enhanced_hud(&self) -> Option<&EnhancedHud> {
        self.enhanced_hud.as_ref()
    }

    /// Attach or replace the side-by-side Enhanced HUD++ catalog on this pack load.
    #[must_use]
    pub fn with_enhanced_hud(mut self, enhanced: Option<EnhancedHud>) -> Self {
        self.enhanced_hud = enhanced;
        self
    }

    /// The gameinfo card, when the pack data has one.
    #[must_use]
    pub fn gameinfo_card(&self) -> Option<&GameinfoCard> {
        self.data.gameinfo.as_ref()
    }

    /// The field of view the gameinfo card's slider writes.
    #[must_use]
    pub fn fov(&self) -> Option<&Fov> {
        self.data.gameinfo.as_ref().and_then(|c| c.fov.as_ref())
    }

    /// Overlap exponent scaling curve used by the Pack Builder FPS estimator.
    #[must_use]
    pub fn est_scale(&self) -> Option<&EstScale> {
        self.data.est_scale.as_ref()
    }

    /// CompLock's `ConVars` and `SceneSystem` fog settings as staged entries,
    /// from this pack's `gameinfo.gi` text.
    #[must_use]
    pub fn entries(&self) -> Vec<ConfigEntry> {
        self.entries.to_vec()
    }

    /// Borrow precomputed CompLock `ConVars` and `SceneSystem` fog entries
    /// without cloning into a `Vec`.
    #[must_use]
    pub fn entries_slice(&self) -> &[ConfigEntry] {
        &self.entries
    }

    /// Number of staged CompLock `ConVar` and `SceneSystem` fog entries.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// When the site stamped `mod_id` (`complock-*`) as updated, falling back
    /// to a dated pack fetch date.
    #[must_use]
    pub fn updated_date(&self, mod_id: &str) -> Option<&str> {
        updated_date_in(
            self.data.hud.as_ref(),
            &self.data.options,
            &self.fetched,
            mod_id,
        )
    }

    /// What this pack publishes for a Shiv-installed CompLock pak.
    #[must_use]
    pub fn published(&self, mod_id: &str) -> crate::drift::Published {
        published_in(
            self.data.hud.as_ref(),
            self.enhanced_hud.as_ref(),
            &self.data.options,
            mod_id,
        )
    }

    /// What this pack publishes for an unmanaged CompLock pak, matched by title.
    #[must_use]
    pub fn published_for_title(&self, title: &str) -> crate::drift::Published {
        published_for_title_in(
            self.data.hud.as_ref(),
            self.enhanced_hud.as_ref(),
            &self.data.options,
            title,
        )
    }

    /// The pak this pack installs for `mod_id`, matching `version` when
    /// still published, else the default pak.
    #[must_use]
    pub fn release_for(&self, mod_id: &str, version: Option<&str>) -> Option<&Pak> {
        release_for_in(
            self.data.hud.as_ref(),
            self.enhanced_hud.as_ref(),
            &self.data.options,
            mod_id,
            version,
        )
    }

    /// The last pak slot this pack names (`1..=last_slot()`).
    #[must_use]
    pub fn last_slot(&self) -> u32 {
        last_slot_in(self.data.hud.as_ref(), &self.data.options)
    }

    /// Every `(mod_id, pak)` pair this pack can place in `addons` (HUD base,
    /// variants, choices, and every option's pak or choice paks).
    #[must_use]
    pub fn all_mod_paks(&self) -> Vec<(String, &Pak)> {
        let mut out = Vec::new();
        let hud_id = format!("{MOD_PREFIX}{HUD_ID}");
        if let Some(hud) = self.hud() {
            if let Some(pak) = &hud.default_pak {
                out.push((hud_id.clone(), pak));
            }
            for pak in hud.variants.values() {
                out.push((hud_id.clone(), pak));
            }
            for choice in &hud.choices {
                if let Some(pak) = &choice.pak {
                    out.push((hud_id.clone(), pak));
                }
            }
        }
        if let Some(enhanced) = self.enhanced_hud() {
            for pak in enhanced.all_paks() {
                out.push((hud_id.clone(), pak));
            }
        }
        for opt in self.options() {
            let mod_id = format!("{MOD_PREFIX}{}", opt.id);
            if let Some(pak) = &opt.pak {
                out.push((mod_id.clone(), pak));
            }
            for choice in &opt.choices {
                if let Some(pak) = &choice.pak {
                    out.push((mod_id.clone(), pak));
                }
            }
        }
        out
    }
}

fn baked_pack_cell() -> &'static Arc<PackLoad> {
    static BAKED: OnceLock<Arc<PackLoad>> = OnceLock::new();
    BAKED.get_or_init(|| {
        let gameinfo_text = GAMEINFO.to_owned();
        let entries: Arc<[ConfigEntry]> = entries_of(&gameinfo_text).into();
        let source_sha256 = sha256_hex_of(format!("{OPTIONS}\n{GAMEINFO}").as_bytes());
        Arc::new(PackLoad {
            origin: PackOrigin::Baked,
            compat: Compatibility::Adopted,
            game: game().to_owned(),
            fetched: fetched().to_owned(),
            source_sha256,
            gameinfo_text,
            data: parse_pack(OPTIONS).unwrap_or_default(),
            entries,
            enhanced_hud: None,
        })
    })
}

/// Shared handle to the pack shipped in this build.
#[must_use]
pub fn baked_pack_arc() -> Arc<PackLoad> {
    Arc::clone(baked_pack_cell())
}

/// The pack shipped in this build. The screen shows it until a live artifact
/// or a cache loads, and again when both fail or wait on a newer model.
#[must_use]
pub fn baked_pack() -> PackLoad {
    (**baked_pack_cell()).clone()
}

/// `<user cache>/shiv`, the directory [`load_pack`] writes `pack-data.json`
/// and `pack-meta.json` into.
#[must_use]
pub fn pack_cache_dir() -> Option<PathBuf> {
    crate::platform::cache_dir().map(|dir| dir.join("shiv"))
}

/// Whether another look at the published artifact is due. `None` has never looked.
/// A look younger than [`PACK_REFRESH`] is not due.
#[must_use]
pub fn pack_refresh_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|then| now.saturating_duration_since(then) >= PACK_REFRESH)
}

/// Extract the JSON payload from CompLock's `<script id="pack-data" ...>`
/// element in `html`, returning `None` when absent, empty, or above
/// [`MAX_PACK_BYTES`].
#[must_use]
pub fn extract_pack_data_json(html: &str) -> Option<&str> {
    let bytes = html.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let rel = find_ascii_ci(&bytes[pos..], b"<script")?;
        let tag_start = pos + rel;
        let after_kw = tag_start + b"<script".len();
        let &next = bytes.get(after_kw)?;
        if !next.is_ascii_whitespace() && next != b'>' {
            pos = after_kw;
            continue;
        }
        let open_end = find_tag_close(bytes, after_kw)?;
        let attrs = &html[after_kw..open_end];
        let body_start = open_end + 1;
        let close_rel = find_ascii_ci(&bytes[body_start..], b"</script")?;
        let close_start = body_start + close_rel;
        if script_has_pack_data_id(attrs) {
            let trimmed = html[body_start..close_start].trim();
            if !trimmed.is_empty() && trimmed.len() <= MAX_PACK_BYTES {
                return Some(trimmed);
            }
            return None;
        }
        pos = close_start + b"</script".len();
    }
    None
}

fn find_ascii_ci(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
}

fn find_tag_close(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            Some(_) | None => {}
        }
        i += 1;
    }
    None
}

fn script_has_pack_data_id(attrs: &str) -> bool {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let val = if let Some(&q @ (b'"' | b'\'')) = bytes.get(i) {
            i += 1;
            let v_start = i;
            while i < bytes.len() && bytes[i] != q {
                i += 1;
            }
            let slice = &attrs[v_start..i];
            if i < bytes.len() {
                i += 1;
            }
            slice
        } else {
            let v_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &attrs[v_start..i]
        };
        if name.eq_ignore_ascii_case("id") && val == "pack-data" {
            return true;
        }
    }
    false
}

/// Fetch live CompLock pack data directly from [`SITE_URL`] (as `CompLock-Updater`
/// does), falling back to the `complock-data` GitHub prerelease (`meta.json` then
/// `pack-data.json`), then the cache in `cache_dir`, then [`baked_pack`].
///
/// Direct site payloads are validated for required shape (`files`, `base`,
/// `option`, `gameinfo`), `app_min <= PACK_APP_VERSION`, and pak completeness
/// before caching. Fallback release artifacts are additionally gated on
/// `schema`, `model <= MODEL_LEVEL`, `source_sha256`, and a no-downgrade check
/// against any newer cached site copy. Refused or waiting payloads never
/// clobber the disk cache.
#[must_use]
pub fn load_pack(
    mut fetch: impl FnMut(&str) -> Result<String, String>,
    cache_dir: Option<&Path>,
) -> PackLoad {
    match try_load_from_site(&mut fetch, cache_dir) {
        SiteOutcome::Loaded(load) => return *load,
        SiteOutcome::AppMinExceeded => {
            let mut fallback = load_fallback(cache_dir);
            fallback.compat = Compatibility::AppMinExceeded;
            return fallback;
        }
        SiteOutcome::Unavailable => {}
    }

    let Ok(meta_text) = fetch(ARTIFACT_META_URL) else {
        return load_fallback(cache_dir);
    };
    let Some(meta) = parse_artifact_meta(&meta_text) else {
        return load_fallback(cache_dir);
    };
    if meta.schema != ARTIFACT_SCHEMA || meta.model > MODEL_LEVEL {
        let mut fallback = load_fallback(cache_dir);
        fallback.compat = Compatibility::Waiting {
            requires_shiv: meta.requires_shiv,
        };
        return fallback;
    }
    if meta.model < baked_model() {
        return load_fallback(cache_dir);
    }
    let cached = cache_dir.and_then(load_cached);
    if let Some((ref cached_meta, ref cached_load)) = cached {
        if cached_meta.source_sha256 == meta.source_sha256 {
            if let Some(dir) = cache_dir {
                let _ = write_cache_file(dir, PACK_META_CACHE_FILE, &meta_text);
            }
            let mut live_from_cache = cached_load.clone();
            live_from_cache.origin = PackOrigin::Live;
            live_from_cache.game = meta.game;
            live_from_cache.fetched = meta.fetched;
            return live_from_cache;
        }
        if cached_is_newer(cached_meta, &meta) {
            return cached_load.clone();
        }
    }
    let Ok(pack_text) = fetch(ARTIFACT_PACK_URL) else {
        return cached.map_or_else(baked_pack, |(_, load)| load);
    };
    if pack_text.len() > MAX_PACK_BYTES || sha256_hex_of(pack_text.as_bytes()) != meta.source_sha256
    {
        return cached.map_or_else(baked_pack, |(_, load)| load);
    }
    let Some(artifact) = parse_artifact(&pack_text) else {
        return cached.map_or_else(baked_pack, |(_, load)| load);
    };
    if artifact.app_min.as_ref().is_some_and(app_min_is_newer) {
        let mut fallback = cached.map_or_else(baked_pack, |(_, load)| load);
        fallback.compat = Compatibility::AppMinExceeded;
        return fallback;
    }
    let load = pack_from_artifact(artifact, meta, PackOrigin::Live, Compatibility::Adopted);
    if let Some(dir) = cache_dir
        && write_cache_file(dir, PACK_CACHE_FILE, &pack_text).is_ok()
    {
        let _ = write_cache_file(dir, PACK_META_CACHE_FILE, &meta_text);
    }
    load
}

/// Fetch the side-by-side Enhanced HUD++ catalog from [`ENHANCED_HUD_URL`],
/// caching to `cache_dir/enhanced.json` on success and falling back to that
/// cache when offline or unparseable.
#[must_use]
pub fn load_enhanced_hud(
    fetch: impl FnOnce(&str) -> Result<String, String>,
    cache_dir: Option<&Path>,
) -> Option<EnhancedHud> {
    if let Ok(text) = fetch(ENHANCED_HUD_URL)
        && let Some(parsed) = EnhancedHud::parse(&text)
    {
        if let Some(dir) = cache_dir {
            let _ = write_cache_file(dir, ENHANCED_CACHE_FILE, &text);
        }
        return Some(parsed);
    }
    let dir = cache_dir?;
    let path = dir.join(ENHANCED_CACHE_FILE);
    let max_bytes = u64::try_from(MAX_ENHANCED_BYTES).unwrap_or(u64::MAX);
    if std::fs::metadata(&path).ok()?.len() > max_bytes {
        return None;
    }
    let cached_text = std::fs::read_to_string(&path).ok()?;
    EnhancedHud::parse(&cached_text)
}

enum SiteOutcome {
    Loaded(Box<PackLoad>),
    AppMinExceeded,
    Unavailable,
}

fn try_load_from_site(
    fetch: &mut impl FnMut(&str) -> Result<String, String>,
    cache_dir: Option<&Path>,
) -> SiteOutcome {
    let Ok(html) = fetch(SITE_URL) else {
        return SiteOutcome::Unavailable;
    };
    if html.len() > MAX_SITE_HTML_BYTES {
        return SiteOutcome::Unavailable;
    }
    let Some(pack_json) = extract_pack_data_json(&html) else {
        return SiteOutcome::Unavailable;
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(pack_json) else {
        return SiteOutcome::Unavailable;
    };
    if !site_pack_shape(&val) {
        return SiteOutcome::Unavailable;
    }
    if val.get("app_min").is_some_and(app_min_is_newer) {
        return SiteOutcome::AppMinExceeded;
    }
    let Ok(artifact) = RawArtifact::deserialize(&val) else {
        return SiteOutcome::Unavailable;
    };
    if artifact.option.is_empty()
        || !all_named_paks_present(&artifact.files, &artifact.base, &artifact.option)
    {
        return SiteOutcome::Unavailable;
    }

    let source_sha256 = sha256_hex_of(pack_json.as_bytes());
    let cached = cache_dir.and_then(load_cached);
    let game = if !artifact.game.is_empty() && artifact.game.bytes().all(|b| b.is_ascii_digit()) {
        artifact.game.clone()
    } else {
        String::new()
    };
    let fetched = latest_card_date(&artifact.base, &artifact.option)
        .or_else(|| {
            cached
                .as_ref()
                .filter(|(m, _)| m.source_sha256 == source_sha256 && is_iso_date(&m.fetched))
                .map(|(m, _)| m.fetched.clone())
        })
        .unwrap_or_else(utc_today_iso_date);

    let meta = ArtifactMeta {
        schema: ARTIFACT_SCHEMA,
        model: MODEL_LEVEL,
        requires_shiv: None,
        game,
        fetched,
        source: SITE_URL.to_owned(),
        source_sha256: source_sha256.clone(),
    };

    if let Some(dir) = cache_dir
        && !meta.game.is_empty()
    {
        let already_cached = cached
            .as_ref()
            .is_some_and(|(m, _)| m.source_sha256 == source_sha256 && m.game == meta.game);
        if !already_cached
            && write_cache_file(dir, PACK_CACHE_FILE, pack_json).is_ok()
            && let Ok(meta_json) = serde_json::to_string_pretty(&meta)
        {
            let _ = write_cache_file(dir, PACK_META_CACHE_FILE, &format!("{meta_json}\n"));
        }
    }

    SiteOutcome::Loaded(Box::new(pack_from_artifact(
        artifact,
        meta,
        PackOrigin::Live,
        Compatibility::Adopted,
    )))
}

fn site_pack_shape(val: &serde_json::Value) -> bool {
    val.is_object()
        && val.get("files").is_some_and(serde_json::Value::is_object)
        && val.get("base").is_some_and(serde_json::Value::is_array)
        && val.get("option").is_some_and(serde_json::Value::is_array)
        && val
            .get("gameinfo")
            .is_some_and(serde_json::Value::is_string)
}

fn all_named_paks_present(
    files: &BTreeMap<String, RawPak>,
    base: &[RawBase],
    option: &[RawOption],
) -> bool {
    named_paks_from(base, option)
        .into_iter()
        .all(|(_, pak)| files.contains_key(&pak))
}

fn latest_card_date(base: &[RawBase], option: &[RawOption]) -> Option<String> {
    base.iter()
        .filter_map(|b| b.updated.as_deref())
        .chain(option.iter().filter_map(|o| o.updated.as_deref()))
        .filter(|d| is_iso_date(d))
        .max()
        .map(str::to_owned)
}

fn cached_is_newer(cached: &ArtifactMeta, remote: &ArtifactMeta) -> bool {
    let cached_game = cached.game.parse::<u64>().unwrap_or(0);
    let remote_game = remote.game.parse::<u64>().unwrap_or(0);
    (cached_game, cached.fetched.as_str()) > (remote_game, remote.fetched.as_str())
}

fn utc_today_iso_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0) + 719_468;
    let era = if days >= 0 { days } else { days - 146_096 } / 146_097;
    let doe = u64::try_from(days - era * 146_097).unwrap_or(0);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = i64::try_from(yoe).unwrap_or(0) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}")
}

/// Whether `current` (`gameinfo.gi` settings on disk) already matches every
/// baseline `ConVar` and `SceneSystem` fog setting published by `pack`,
/// ignoring the user's FOV cvar (`r_aspectratio`).
#[must_use]
pub fn gameinfo_matches_pack(current: &[ConfigEntry], pack: &PackLoad) -> bool {
    let baseline = pack.entries_slice();
    if baseline.is_empty() {
        return true;
    }
    let fov_cvar = pack.fov().map(|f| f.cvar.as_str());
    baseline.iter().all(|want| {
        if want.path.len() == 2
            && want.path[0].eq_ignore_ascii_case("ConVars")
            && fov_cvar.is_some_and(|fov| want.path[1].eq_ignore_ascii_case(fov))
        {
            return true;
        }
        let Some(want_val) = want.value.as_deref() else {
            return true;
        };
        current.iter().any(|cur| {
            cur.path.len() == want.path.len()
                && cur
                    .path
                    .iter()
                    .zip(&want.path)
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
                && cur
                    .value
                    .as_deref()
                    .is_some_and(|v| crate::perf::values_equal(v, want_val))
        })
    })
}

/// `app_min` in `pack_json` is a number greater than [`PACK_APP_VERSION`].
/// Missing, zero, a non-number, and a pack that is not the site's shape are not.
#[must_use]
pub fn app_requires_newer_shiv(pack_json: &str) -> bool {
    let Some(artifact) = parse_artifact(pack_json) else {
        return false;
    };
    artifact.app_min.as_ref().is_some_and(app_min_is_newer)
}

fn load_fallback(cache_dir: Option<&Path>) -> PackLoad {
    cache_dir
        .and_then(load_cached)
        .map_or_else(baked_pack, |(_, load)| load)
}

fn load_cached(cache_dir: &Path) -> Option<(ArtifactMeta, PackLoad)> {
    let meta_path = cache_dir.join(PACK_META_CACHE_FILE);
    let max_meta = u64::try_from(MAX_META_BYTES).unwrap_or(u64::MAX);
    if std::fs::metadata(&meta_path).ok()?.len() > max_meta {
        return None;
    }
    let meta_text = std::fs::read_to_string(&meta_path).ok()?;
    let meta = parse_artifact_meta(&meta_text)?;
    if meta.schema != ARTIFACT_SCHEMA || meta.model > MODEL_LEVEL || meta.model < baked_model() {
        return None;
    }
    let pack_path = cache_dir.join(PACK_CACHE_FILE);
    let max_pack = u64::try_from(MAX_PACK_BYTES).unwrap_or(u64::MAX);
    if std::fs::metadata(&pack_path).ok()?.len() > max_pack {
        return None;
    }
    let pack_text = std::fs::read_to_string(&pack_path).ok()?;
    if pack_text.len() > MAX_PACK_BYTES || sha256_hex_of(pack_text.as_bytes()) != meta.source_sha256
    {
        return None;
    }
    let artifact = parse_artifact(&pack_text)?;
    if artifact.app_min.as_ref().is_some_and(app_min_is_newer) {
        return None;
    }
    let load = pack_from_artifact(
        artifact,
        meta.clone(),
        PackOrigin::Cache,
        Compatibility::Adopted,
    );
    Some((meta, load))
}

fn parse_artifact_meta(text: &str) -> Option<ArtifactMeta> {
    if text.len() > MAX_META_BYTES {
        return None;
    }
    let mut meta: ArtifactMeta = serde_json::from_str(text).ok()?;
    if meta.schema == 0
        || meta.model == 0
        || meta.game.is_empty()
        || !meta.game.bytes().all(|b| b.is_ascii_digit())
        || !is_iso_date(&meta.fetched)
        || !is_sha256_hex(&meta.source_sha256)
    {
        return None;
    }
    if !meta.source.is_empty() && !crate::link::is_web_link(&meta.source) {
        return None;
    }
    if let Some(req) = &meta.requires_shiv
        && (req.is_empty() || req.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        return None;
    }
    meta.source_sha256.make_ascii_lowercase();
    Some(meta)
}

fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

fn is_sha256_hex(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex_of(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    sha_hex(&Sha256::digest(bytes))
}

fn parse_artifact(json: &str) -> Option<RawArtifact> {
    serde_json::from_str(json).ok()
}

fn pack_from_artifact(
    raw: RawArtifact,
    meta: ArtifactMeta,
    origin: PackOrigin,
    compat: Compatibility,
) -> PackLoad {
    let data = build_pack_data(
        raw.est_scale.as_ref(),
        &raw.base,
        &raw.group,
        &raw.option,
        &raw.files,
    );
    let entries: Arc<[ConfigEntry]> = entries_of(&raw.gameinfo).into();
    PackLoad {
        origin,
        compat,
        game: meta.game,
        fetched: meta.fetched,
        source_sha256: meta.source_sha256,
        gameinfo_text: raw.gameinfo,
        data,
        entries,
        enhanced_hud: None,
    }
}

fn app_min_is_newer(min: &serde_json::Value) -> bool {
    #[allow(
        clippy::cast_precision_loss,
        reason = "PACK_APP_VERSION is a small integer well within f64 exact range"
    )]
    min.as_f64()
        .is_some_and(|version| version > PACK_APP_VERSION as f64)
}

fn write_cache_file(dir: &Path, filename: &str, content: &str) -> Result<(), std::io::Error> {
    std::fs::create_dir_all(dir)?;
    crate::fs_util::write_atomic(&dir.join(filename), content.as_bytes())
}

/// The site's options, in the order the pack data lists them.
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

/// A part's url as a full download url. The pack data carries site-relative
/// paths; an `https://` (or loopback `http://`) url passes through, and
/// anything else is refused.
#[must_use]
pub fn part_url(url: &str) -> Option<String> {
    if url.is_empty()
        || url
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    if url.starts_with("https://") || is_loopback_http(url) {
        return Some(url.to_owned());
    }
    let path = url.strip_prefix('/')?;
    if path.starts_with('/') {
        return None;
    }
    Some(format!("{SITE}/{path}"))
}

fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split_once(']').map_or("", |(h, _)| h)
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// The raw-DEFLATE stream of a pak split into numbered pieces: the pieces
/// concatenate, in order, into the one stream — the site splits mid-stream,
/// so a piece's back-references reach into the pieces before it.
#[must_use]
pub fn assemble(pieces: &[&[u8]]) -> Vec<u8> {
    let total: usize = pieces.iter().map(|p| p.len()).sum();
    let mut stream = Vec::with_capacity(total);
    for piece in pieces {
        stream.extend_from_slice(piece);
    }
    stream
}

/// The bytes a raw-DEFLATE stream (zlib `wbits=-15`, the site's part
/// format) holds. The parts concatenate into one stream first; the result
/// is the decompressed VPK, gated separately by
/// [`verify_decompressed`].
///
/// # Errors
///
/// The stream is not valid DEFLATE, or it ends before its last block.
pub fn inflate(stream: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(stream)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The VPK a pak's downloaded piece files hold, written to `dest`: the
/// pieces read as one stream (see [`assemble`]), inflated as it copies, and
/// gated on the part's declared size, compressed size, CRC, the SHA-256
/// prefix in `url`, and the VPK signature. A mismatch removes the partial
/// `dest`. Output past `size` stops before that chunk is written. Memory
/// stays at the copy buffer: the pieces are never held whole.
///
/// # Errors
///
/// A piece file cannot be read; the concatenated stream is not valid
/// DEFLATE ([`inflate`]'s refusal); the bytes are not the declared part
/// (too large, wrong size, compressed size, CRC, SHA-256 prefix, or
/// signature); `dest` cannot be written.
pub fn unpack_pak(
    pieces: &[std::path::PathBuf],
    dest: &std::path::Path,
    crc_wanted: u32,
    size: u64,
    csize: u64,
    url: &str,
) -> Result<(), String> {
    const COPY: usize = 256 * 1024;
    const VPK_SIGNATURE: [u8; 4] = [0x34, 0x12, 0xaa, 0x55];
    use sha2::{Digest, Sha256};
    use std::io::Read as _;
    let unpacked = (|| -> Result<(), String> {
        let compressed = compressed_len(pieces)?;
        if compressed != csize {
            return Err(format!(
                "the compressed part is {compressed} bytes, the pack data declares {csize}"
            ));
        }
        let mut chain = Pieces::new(pieces)?;
        let buffered = std::io::BufReader::with_capacity(COPY, &mut chain);
        let mut decoder = flate2::read::DeflateDecoder::new(buffered);
        let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; COPY];
        let mut written = 0u64;
        let mut crc_hasher = crc32fast::Hasher::new();
        let want_prefix = url_sha_prefix(url);
        let mut sha = want_prefix.map(|_| Sha256::new());
        let mut head = [0u8; 4];
        let mut head_len = 0usize;
        loop {
            let n = decoder.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let chunk = &buf[..n];
            let next = written.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
            if next > size {
                return Err("the part is larger than the site says; nothing replaced".into());
            }
            if head_len < head.len() {
                let take = (head.len() - head_len).min(chunk.len());
                head[head_len..head_len + take].copy_from_slice(&chunk[..take]);
                head_len += take;
                if head_len == head.len() && head != VPK_SIGNATURE {
                    return Err("the decompressed part is not a VPK".into());
                }
            }
            std::io::Write::write_all(&mut file, chunk).map_err(|e| e.to_string())?;
            crc_hasher.update(chunk);
            if let Some(h) = &mut sha {
                h.update(chunk);
            }
            written = next;
        }
        drop(file);
        if head_len < head.len() || head != VPK_SIGNATURE {
            return Err("the decompressed part is not a VPK".into());
        }
        let crc = crc_hasher.finalize();
        if written != size {
            return Err(format!(
                "the part decompressed to {written} bytes, the pack data declares {size}"
            ));
        }
        if crc != crc_wanted {
            return Err(format!(
                "the part's CRC is {crc:#x}, the pack data declares {crc_wanted:#x}"
            ));
        }
        if let (Some(prefix), Some(h)) = (want_prefix, sha) {
            let hex = sha_hex(&h.finalize());
            if !hex.starts_with(prefix) {
                return Err(format!(
                    "the part's SHA-256 does not start with {prefix}; nothing replaced"
                ));
            }
        }
        Ok(())
    })();
    if unpacked.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    unpacked
}

fn compressed_len(pieces: &[std::path::PathBuf]) -> Result<u64, String> {
    let mut total = 0u64;
    for piece in pieces {
        let len = std::fs::metadata(piece).map_err(|e| e.to_string())?.len();
        total = total
            .checked_add(len)
            .ok_or_else(|| "the compressed part is larger than the counter holds".to_owned())?;
    }
    Ok(total)
}

/// The 10 hex digits CompLock reads from the first piece url
/// (`name.<10 hex>[.<digits>].z`). Absent when the url has no such suffix.
fn url_sha_prefix(url: &str) -> Option<&str> {
    let stem = url.strip_suffix(".z")?;
    let (body, tail) = stem.rsplit_once('.')?;
    if is_sha_prefix(tail) {
        return Some(tail);
    }
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hex = body.rsplit_once('.').map(|(_, hex)| hex)?;
    is_sha_prefix(hex).then_some(hex)
}

fn is_sha_prefix(hex: &str) -> bool {
    hex.len() == 10 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn sha_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0xf)]));
    }
    out
}

/// Several piece files read as one stream, in order.
struct Pieces {
    files: Vec<std::fs::File>,
    at: usize,
}

impl Pieces {
    fn new(paths: &[std::path::PathBuf]) -> Result<Self, String> {
        Ok(Pieces {
            files: paths
                .iter()
                .map(|p| std::fs::File::open(p).map_err(|e| e.to_string()))
                .collect::<Result<_, _>>()?,
            at: 0,
        })
    }
}

impl std::io::Read for Pieces {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at < self.files.len() {
            let n = std::io::Read::read(&mut self.files[self.at], buf)?;
            if n > 0 {
                return Ok(n);
            }
            self.at += 1;
        }
        Ok(0)
    }
}

/// CRC-32 (the IEEE polynomial the site's own pack builder uses) of
/// `bytes`, as the pack data states it for each decompressed VPK.
#[must_use]
pub fn crc32(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

/// [`crc32`] of the file at `path`.
///
/// # Errors
///
/// The error from opening or reading the file.
pub fn crc32_file(path: &Path) -> std::io::Result<u32> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

/// A pak already on disk whose bytes are a pack [`Part`] (length, then CRC-32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReusedPart {
    pub path: PathBuf,
    /// Set when this call renamed the file onto the part's name.
    pub moved_from: Option<String>,
    /// Chunk files that still sit beside [`Self::path`] because the part's
    /// name was already a different file. [`ReusedChunk::name`] is the name
    /// each one takes beside the part. Empty after a rename: those chunks
    /// moved with the dir VPK.
    pub chunks: Vec<ReusedChunk>,
}

/// One `pakNN_###.vpk` that belongs with a reused dir VPK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReusedChunk {
    pub path: PathBuf,
    /// The name beside the part: `pak01_000.vpk` when the part is `pak01_dir.vpk`.
    pub name: String,
}

/// Write a sidecar for pack files already on disk (a browser or zip install,
/// or a pak [`claim_reusable`] just moved into place). The files stay where
/// they are. `stamps` stays empty: Shiv did not download these bytes.
///
/// # Errors
///
/// The sidecar id or the write, as [`crate::sidecar::write`].
pub fn adopt_reused(
    addons: &Path,
    meta: &crate::install::ModMeta,
    names: &[String],
) -> Result<(), crate::sidecar::SidecarError> {
    crate::sidecar::write(
        addons,
        &crate::sidecar::Sidecar {
            mod_id: meta.mod_id.clone(),
            name: meta.name.clone(),
            version: meta.version.clone(),
            version_label: meta.version_label.clone(),
            thumbnail_url: meta.thumbnail_url.clone(),
            vpks: names.to_vec(),
            nsfw: Some(meta.nsfw),
            hero: meta.hero.clone(),
            category: meta.category.clone(),
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
}

/// Find `part`'s bytes under any `pakNN` name. Nothing is renamed.
///
/// `None` when nothing in `addons` has the part's length and CRC. When the
/// part's name is free (no file, `.disabled` sibling, or sidecar claim on
/// its slot) and the matched file is unmanaged, [`ReusedPart::moved_from`] is
/// the name a later [`claim_reusable`] would move, and [`ReusedPart::chunks`]
/// are the chunk files that would follow. Otherwise the match stays described
/// where it is and `moved_from` is `None`.
///
/// # Errors
///
/// Invalid part name or reading a candidate.
pub fn locate_reusable(addons: &Path, part: &Part) -> std::io::Result<Option<ReusedPart>> {
    if !crate::fs_util::is_plain_filename(&part.name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid part file name {:?}", part.name),
        ));
    }
    let Some(found) = find_reusable(addons, part)? else {
        return Ok(None);
    };
    let dest = addons.join(&part.name);
    if found == dest {
        return Ok(Some(ReusedPart {
            path: dest,
            moved_from: None,
            chunks: Vec::new(),
        }));
    }
    let moves = chunk_moves(&found, &dest)?;
    let occupied =
        crate::pak_slot::occupied(addons).map_err(|e| std::io::Error::other(e.to_string()))?;
    let slot_taken =
        crate::addons::parse_pak(&part.name).is_some_and(|(n, _)| occupied.contains(&n));
    let owned_by_sidecar = crate::sidecar::group(addons)
        .into_iter()
        .any(|m| m.sidecar.is_some() && m.vpks.iter().any(|v| v.file == found));
    let blocked = owned_by_sidecar
        || slot_taken
        || dest.exists()
        || disabled_sibling(&dest).exists()
        || moves
            .iter()
            .any(|(_, target)| target.exists() || disabled_sibling(target).exists());
    let from = found
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    Ok(Some(ReusedPart {
        path: found,
        moved_from: (!blocked).then_some(from),
        chunks: moves
            .into_iter()
            .map(|(path, target)| ReusedChunk {
                name: target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned(),
                path,
            })
            .collect(),
    }))
}

fn disabled_sibling(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".disabled");
    PathBuf::from(name)
}

/// Find `part`'s bytes under any `pakNN` name and, when the part's name is
/// free, rename them there (chunks of that number follow the dir VPK).
///
/// `None` when nothing in `addons` has the part's length and CRC. When the
/// part's name is already taken or the match is owned by a sidecar, the match
/// stays put: `path` is that other file and `moved_from` is `None`.
///
/// # Errors
///
/// Invalid part name, reading a candidate, or renaming the match onto a free name.
pub fn claim_reusable(
    addons: &Path,
    part: &Part,
    _permit: crate::install::InstallPermit<'_>,
) -> std::io::Result<Option<ReusedPart>> {
    let Some(found) = locate_reusable(addons, part)? else {
        return Ok(None);
    };
    let Some(from) = found.moved_from.clone() else {
        return Ok(Some(found));
    };
    let dest = addons.join(&part.name);
    let moves = found
        .chunks
        .iter()
        .map(|chunk| (chunk.path.clone(), dest.with_file_name(&chunk.name)))
        .collect::<Vec<_>>();
    rename_pak(&found.path, &dest, &moves)?;
    Ok(Some(ReusedPart {
        path: dest,
        moved_from: Some(from),
        chunks: Vec::new(),
    }))
}

fn find_reusable(addons: &Path, part: &Part) -> std::io::Result<Option<PathBuf>> {
    let direct = addons.join(&part.name);
    if let Ok(meta) = std::fs::metadata(&direct)
        && meta.is_file()
        && meta.len() == part.size
        && crc32_file(&direct)? == part.crc
    {
        return Ok(Some(direct));
    }
    let entries = match std::fs::read_dir(addons) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut other = None;
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if name == part.name || crate::addons::parse_pak(&name).is_none() {
            continue;
        }
        let path = entry.path();
        let meta = entry.metadata()?;
        if !meta.is_file() || meta.len() != part.size {
            continue;
        }
        if crc32_file(&path)? != part.crc {
            continue;
        }
        if name.eq_ignore_ascii_case(&part.name) {
            return Ok(Some(path));
        }
        other = Some(path);
    }
    Ok(other)
}

fn rename_pak(from: &Path, dest: &Path, chunks: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    std::fs::rename(from, dest)?;
    let mut done: Vec<(&Path, &Path)> = vec![(from, dest)];
    for (chunk, target) in chunks {
        if let Err(err) = std::fs::rename(chunk, target) {
            for &(orig, moved) in done.iter().rev() {
                let _ = std::fs::rename(moved, orig);
            }
            return Err(err);
        }
        done.push((chunk.as_path(), target.as_path()));
    }
    Ok(())
}

fn chunk_moves(from: &Path, dest: &Path) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let Some(from_name) = from.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };
    let Some(dest_name) = dest.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };
    let Some((from_n, crate::addons::PakKind::Dir)) = crate::addons::parse_pak(from_name) else {
        return Ok(Vec::new());
    };
    let Some((dest_n, _)) = crate::addons::parse_pak(dest_name) else {
        return Ok(Vec::new());
    };
    if from_n == dest_n {
        return Ok(Vec::new());
    }
    let Some(dir) = from.parent() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some((n, crate::addons::PakKind::Chunk(digits))) = crate::addons::parse_pak(&name)
        else {
            continue;
        };
        if n != from_n {
            continue;
        }
        out.push((
            entry.path(),
            dir.join(format!("pak{dest_n:02}_{digits}.vpk")),
        ));
    }
    Ok(out)
}

/// Whether `bytes` are the part the pack data describes: exactly `size`
/// bytes carrying the declared `crc` of the decompressed VPK.
#[must_use]
pub fn verify_decompressed(bytes: &[u8], crc: u32, size: u64) -> bool {
    u64::try_from(bytes.len()).is_ok_and(|len| len == size) && crc32(bytes) == crc
}

/// Prefix of the mod ids Shiv gives the CompLock paks it installs.
pub const MOD_PREFIX: &str = "complock-";

/// The id of the HUD++ base among the CompLock mod ids (`complock-hud`).
pub const HUD_ID: &str = "hud";

/// The revision a pak's install records as its sidecar `version`: the CRCs
/// the site declares for its parts, `crc32:<hex>` joined by `+` — the site
/// changes them exactly when it changes the bytes.
#[must_use]
pub fn revision(pak: &Pak) -> String {
    pak.parts
        .iter()
        .map(|p| format!("crc32:{:08x}", p.crc))
        .collect::<Vec<_>>()
        .join("+")
}

/// What the site publishes for a Shiv-installed CompLock pak
/// (`complock-<option id>` or `complock-hud`): the revisions of every pak
/// the option or the HUD base can install (each choice is a variant), or
/// [`crate::drift::Published::Gone`] when the site no longer lists it. Any
/// other id is not CompLock's: [`crate::drift::Published::Unknown`].
#[must_use]
pub fn published(mod_id: &str) -> crate::drift::Published {
    published_in(hud(), None, options(), mod_id)
}

/// The pak a reset of `mod_id` reinstalls: the published pak whose
/// [`revision`] is `version` (the choice the user picked), else the default
/// (HUD++'s base pak, an option's own pak, else its first choice). `None`
/// when the pack no longer publishes the mod.
#[must_use]
pub fn release_for(mod_id: &str, version: Option<&str>) -> Option<&'static Pak> {
    release_for_in(hud(), None, options(), mod_id, version)
}

/// When the site stamped `mod_id` (`complock-*`) as updated, falling back
/// to the embedded pack's fetch date.
#[must_use]
pub fn updated_date(mod_id: &str) -> Option<&'static str> {
    updated_date_in(hud(), options(), fetched(), mod_id)
}

fn published_in(
    hud: Option<&Hud>,
    enhanced: Option<&EnhancedHud>,
    options: &[PackOption],
    mod_id: &str,
) -> crate::drift::Published {
    use crate::drift::Published;
    if is_legacy_generated_id(mod_id) || !mod_id.starts_with(MOD_PREFIX) {
        return Published::Unknown;
    }
    let paks = releases_in(hud, enhanced, options, mod_id);
    if paks.is_empty() {
        return Published::Gone;
    }
    Published::Current(paks.into_iter().map(revision).collect())
}

fn release_for_in<'a>(
    hud: Option<&'a Hud>,
    enhanced: Option<&'a EnhancedHud>,
    options: &'a [PackOption],
    mod_id: &str,
    version: Option<&str>,
) -> Option<&'a Pak> {
    let paks = releases_in(hud, enhanced, options, mod_id);
    paks.iter()
        .find(|p| version.is_some_and(|v| revision(p) == v))
        .or_else(|| paks.first())
        .copied()
}

fn updated_date_in<'a>(
    hud: Option<&'a Hud>,
    options: &'a [PackOption],
    fetched: &'a str,
    mod_id: &str,
) -> Option<&'a str> {
    let id = mod_id.strip_prefix(MOD_PREFIX)?;
    let card_date = if id == HUD_ID {
        hud.and_then(|h| h.updated.as_deref())
    } else {
        options
            .iter()
            .find(|o| o.id == id)
            .and_then(|o| o.updated.as_deref())
    };
    card_date.filter(|d| !d.is_empty()).or_else(|| {
        (!fetched.is_empty() && !matches!(fetched, "live" | "cached")).then_some(fetched)
    })
}

/// The last pak slot the site's pack names: its paks carry their load
/// order in their part names (HUD++ `pak01_dir.vpk`, Particle Pruning
/// `pak02_dir.vpk`, ...), so slots `1..=last_slot()` belong to the pack and
/// Shiv installs each part on the slot it names.
#[must_use]
pub fn last_slot() -> u32 {
    last_slot_in(hud(), options())
}

fn last_slot_in(hud: Option<&Hud>, options: &[PackOption]) -> u32 {
    let hud_paks = hud.into_iter().flat_map(|h| {
        h.default_pak
            .iter()
            .chain(h.variants.values())
            .chain(h.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    let option_paks = options.iter().flat_map(|o| {
        o.pak
            .iter()
            .chain(o.choices.iter().filter_map(|c| c.pak.as_ref()))
    });
    hud_paks
        .chain(option_paks)
        .flat_map(|p| &p.parts)
        .filter_map(|part| slot_of(&part.name))
        .max()
        .unwrap_or(0)
}

/// The slot a part's file name names: `pakNN_dir.vpk` → NN.
#[must_use]
pub fn slot_of(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("pak")?.strip_suffix("_dir.vpk")?;
    (digits.len() == 2).then(|| digits.parse().ok()).flatten()
}

fn releases_in<'a>(
    hud: Option<&'a Hud>,
    enhanced: Option<&'a EnhancedHud>,
    options: &'a [PackOption],
    mod_id: &str,
) -> Vec<&'a Pak> {
    let Some(id) = mod_id.strip_prefix(MOD_PREFIX) else {
        return Vec::new();
    };
    if id == HUD_ID {
        let mut out: Vec<&'a Pak> = hud.map_or_else(Vec::new, |h| {
            h.default_pak
                .iter()
                .chain(h.variants.values())
                .chain(h.choices.iter().filter_map(|c| c.pak.as_ref()))
                .collect()
        });
        if let Some(enh) = enhanced {
            out.extend(enh.all_paks());
        }
        out
    } else {
        options
            .iter()
            .find(|o| o.id == id)
            .map_or_else(Vec::new, |o| {
                o.pak
                    .iter()
                    .chain(o.choices.iter().filter_map(|c| c.pak.as_ref()))
                    .collect()
            })
    }
}

/// A pak the site built, recognised from the `addoninfo.txt` inside its VPK:
/// the title before the authors (`"HUD++ - HoppCX, jcStani"` → `HUD++`),
/// when the authors are CompLock's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub title: String,
    pub authors: String,
    pub build_date: Option<String>,
}

const AUTHORS: [&str; 2] = ["HoppCX", "jcStani"];

/// The CompLock identity of a dir VPK, from the `addoninfo.txt` the site's
/// pack builder writes into every pak; `None` for anything else, or a VPK
/// that cannot be read.
#[must_use]
pub fn identify(vpk: &std::path::Path) -> Option<Identity> {
    let text = addoninfo_text(vpk)?;
    parse_identity(&text)
}

fn parse_identity(text: &str) -> Option<Identity> {
    let doc = SourceDocument::parse(text, parse_options()).ok()?;
    let value = |key: &str| {
        doc.sites.iter().find_map(|site| {
            let SourceKind::Scalar { value, .. } = &site.kind else {
                return None;
            };
            site.path
                .last()
                .is_some_and(|k| k.eq_ignore_ascii_case(key))
                .then(|| value.clone())
        })
    };
    let authors = value("addonauthor")?;
    if !AUTHORS.iter().any(|a| authors.contains(a)) {
        return None;
    }
    let full = value("addontitle")?;
    let title = full
        .rsplit_once(" - ")
        .map_or(full.as_str(), |(title, _)| title)
        .trim()
        .to_owned();
    Some(Identity {
        title,
        authors,
        build_date: value("buildDate"),
    })
}

/// What CompLock web-builder pak an installed VPK represents, if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuilderPak {
    /// Custom (`hp_hpbars.js` output) or preset `hpbars.vpk`.
    HpBars { custom: bool },
    /// Hitsound Builder VPK (`hit_builder.js` or compatible compiled hitsound pack).
    Hitsound,
}

impl BuilderPak {
    /// Whether `self` and `other` replace the same game feature (HP bars or hitsounds).
    #[must_use]
    pub const fn same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::HpBars { .. }, Self::HpBars { .. }) | (Self::Hitsound, Self::Hitsound)
        )
    }

    /// Default display name when installing a detected builder pak from a local file.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::HpBars { custom: true } => "CompLock Custom HP Bars",
            Self::HpBars { custom: false } => "CompLock HP Bars",
            Self::Hitsound => "CompLock Hitsound",
        }
    }
}

/// Combined metadata extracted from a single VPK directory parse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VpkInspection {
    pub identity: Option<Identity>,
    pub builder_pak: Option<BuilderPak>,
}

/// True when `installed` is an enabled mod whose id starts with [`MOD_PREFIX`].
/// A disabled pak does not count: CompLock is not driving the game.
#[must_use]
pub fn is_enabled_mod(installed: &crate::sidecar::InstalledMod) -> bool {
    installed
        .sidecar
        .as_ref()
        .is_some_and(|sidecar| sidecar.mod_id.starts_with(MOD_PREFIX))
        && installed.vpks.iter().any(|vpk| vpk.enabled)
}

/// True when an enabled mod whose id starts with [`MOD_PREFIX`] is in `addons`.
/// A disabled pak does not count: CompLock is not driving the game.
#[must_use]
pub fn any_enabled(addons: &std::path::Path) -> bool {
    crate::sidecar::group(addons).iter().any(is_enabled_mod)
}

/// True when an enabled CompLock HUD++ pak is present in `addons`
/// (either managed by Shiv as `complock-hud` or detected via VPK `addoninfo`).
#[must_use]
pub fn hud_installed(addons: &std::path::Path) -> bool {
    let hud_mod_id = format!("{MOD_PREFIX}{HUD_ID}");
    let mods = crate::sidecar::group(addons);
    if mods.iter().any(|m| {
        m.vpks.iter().any(|v| v.enabled)
            && m.sidecar.as_ref().is_some_and(|s| s.mod_id == hud_mod_id)
    }) {
        return true;
    }
    mods.iter().any(|m| {
        m.sidecar.as_ref().is_none_or(|s| s.mod_id != hud_mod_id)
            && m.vpks.iter().filter(|v| v.enabled).any(|v| {
                inspect_vpk(&v.file, m.sidecar.as_ref())
                    .identity
                    .is_some_and(|id| id.title.to_ascii_lowercase().contains("hud++"))
            })
    })
}

type OpenVpk = (
    std::fs::File,
    vpk_parser::VpkHeader,
    Vec<(vpk_parser::VpkEntry, u64)>,
);

fn open_and_parse_vpk(vpk: &std::path::Path) -> Option<OpenVpk> {
    let mut file = std::fs::File::open(vpk).ok()?;
    let (header, entries) =
        vpk_parser::VpkParser::parse_header_and_preload_offsets_from_open_file(&mut file).ok()?;
    Some((file, header, entries))
}

/// Inspect a dir VPK once for both CompLock identity (`addoninfo.txt`) and
/// HP Bars / Hitsound builder signatures.
#[must_use]
pub fn inspect_vpk(
    vpk: &std::path::Path,
    sidecar: Option<&crate::sidecar::Sidecar>,
) -> VpkInspection {
    let legacy_builder = legacy_builder_from_sidecar(sidecar);
    let Some((mut file, header, entries)) = open_and_parse_vpk(vpk) else {
        return VpkInspection {
            identity: None,
            builder_pak: legacy_builder,
        };
    };
    let identity = addoninfo_from_open_vpk(&mut file, &header, &entries)
        .as_deref()
        .and_then(parse_identity);
    let builder_pak = legacy_builder.or_else(|| {
        detect_builder_from_open_vpk(&mut file, &header, &entries, sidecar, |_| identity.clone())
    });
    VpkInspection {
        identity,
        builder_pak,
    }
}

fn legacy_builder_from_sidecar(sidecar: Option<&crate::sidecar::Sidecar>) -> Option<BuilderPak> {
    let sc = sidecar?;
    if sc.mod_id == LEGACY_HITSOUND_ID {
        return Some(BuilderPak::Hitsound);
    }
    if sc.mod_id == LEGACY_HPBAR_ID {
        return Some(BuilderPak::HpBars { custom: true });
    }
    None
}

fn detect_builder_from_open_vpk(
    file: &mut std::fs::File,
    header: &vpk_parser::VpkHeader,
    entries: &[(vpk_parser::VpkEntry, u64)],
    sidecar: Option<&crate::sidecar::Sidecar>,
    mut lazy_identity: impl FnMut(&mut std::fs::File) -> Option<Identity>,
) -> Option<BuilderPak> {
    if let Some((sheet_entry, sheet_preload_off)) = entries.iter().find(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("panorama/styles/unit_status_v2.vcss_c")
    }) {
        const HPBAR_STYLE_MARK: &[u8] = b"/* ---- HP Bar Builder style ---- */";
        const MAX_CSS_BYTES: u32 = 4 * 1024 * 1024;
        let has_custom = vpk_parser::VpkParser::read_entry_from_open_file(
            file,
            header,
            sheet_entry,
            *sheet_preload_off,
            Some(MAX_CSS_BYTES),
        )
        .ok()
        .flatten()
        .is_some_and(|bytes| {
            bytes
                .windows(HPBAR_STYLE_MARK.len())
                .any(|w| w == HPBAR_STYLE_MARK)
        });
        if has_custom {
            return Some(BuilderPak::HpBars { custom: true });
        }
        let is_complock_hpbars = sidecar.is_some_and(|s| s.mod_id == "complock-hpbars")
            || lazy_identity(file)
                .is_some_and(|id| id.title.to_ascii_lowercase().contains("hp bars"));
        if is_complock_hpbars {
            return Some(BuilderPak::HpBars { custom: false });
        }
    }
    let has_events = entries.iter().any(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("soundevents/damage.vsndevts_c")
    });
    let has_default_hit = entries.iter().any(|(e, _)| {
        e.full_path
            .eq_ignore_ascii_case("sounds/hit_indicators/damage_send_default_01.vsnd_c")
    });
    (has_events && has_default_hit).then_some(BuilderPak::Hitsound)
}

/// Detect whether `vpk` (and optional Shiv `sidecar`) is an HP Bars or
/// Hitsound pak created by CompLock or its web builders.
#[must_use]
pub fn detect_builder_pak(
    vpk: &std::path::Path,
    sidecar: Option<&crate::sidecar::Sidecar>,
) -> Option<BuilderPak> {
    if let Some(legacy) = legacy_builder_from_sidecar(sidecar) {
        return Some(legacy);
    }
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    detect_builder_from_open_vpk(&mut file, &header, &entries, sidecar, |f| {
        addoninfo_from_open_vpk(f, &header, &entries)
            .as_deref()
            .and_then(parse_identity)
    })
}

/// Inspect a dir VPK in a single open for both its lowercase inner paths and
/// CompLock builder-pak signature (`HP Bars` / `Hitsound`).
pub(crate) fn inspect_vpk_paths_and_builder(
    vpk: &std::path::Path,
) -> Option<(std::collections::BTreeSet<String>, Option<BuilderPak>)> {
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    let paths = entries
        .iter()
        .map(|(e, _)| e.full_path.to_ascii_lowercase())
        .collect();
    let builder = detect_builder_from_open_vpk(&mut file, &header, &entries, None, |f| {
        addoninfo_from_open_vpk(f, &header, &entries)
            .as_deref()
            .and_then(parse_identity)
    });
    Some((paths, builder))
}

/// What the site publishes for a CompLock pak Shiv did not install, known
/// only by its title: [`crate::drift::Published::Gone`] when no pak, option
/// or base the site lists today carries that title (its parenthesised
/// variant set aside, so an older "Particle Pruning (stock tracers and
/// hits)" still matches today's), else
/// [`crate::drift::Published::Unknown`] — the site still has it, but which
/// revision is on disk cannot be told from the title.
#[must_use]
pub fn published_for_title(title: &str) -> crate::drift::Published {
    published_for_title_in(hud(), None, options(), title)
}

fn published_for_title_in(
    hud: Option<&Hud>,
    enhanced: Option<&EnhancedHud>,
    options: &[PackOption],
    title: &str,
) -> crate::drift::Published {
    use crate::drift::Published;
    let key = |t: &str| t.split('(').next().unwrap_or(t).trim().to_ascii_lowercase();
    let wanted = key(title);
    let paks = options
        .iter()
        .flat_map(|o| {
            std::iter::once(o.title.as_str())
                .chain(o.pak.iter().map(|p| p.title.as_str()))
                .chain(
                    o.choices
                        .iter()
                        .filter_map(|c| c.pak.as_ref())
                        .map(|p| p.title.as_str()),
                )
        })
        .chain(hud.into_iter().flat_map(|h| {
            std::iter::once(h.title.as_str())
                .chain(h.default_pak.iter().map(|p| p.title.as_str()))
                .chain(h.variants.values().map(|p| p.title.as_str()))
        }))
        .chain(
            enhanced
                .into_iter()
                .flat_map(|e| e.all_paks().map(|p| p.title.as_str())),
        )
        .any(|t| key(t) == wanted);
    if paks {
        Published::Unknown
    } else {
        Published::Gone
    }
}

/// The text of `addoninfo.txt` in a dir VPK: its preload bytes and, when
/// the entry lives in the dir file itself (archive index 0x7fff), the
/// bytes after the tree.
fn addoninfo_text(vpk: &std::path::Path) -> Option<String> {
    let (mut file, header, entries) = open_and_parse_vpk(vpk)?;
    addoninfo_from_open_vpk(&mut file, &header, &entries)
}

fn addoninfo_from_open_vpk(
    file: &mut std::fs::File,
    header: &vpk_parser::VpkHeader,
    entries: &[(vpk_parser::VpkEntry, u64)],
) -> Option<String> {
    const MAX_ADDONINFO: u32 = 64 * 1024;
    let (entry, preload_off) = entries
        .iter()
        .find(|(e, _)| e.filename.eq_ignore_ascii_case("addoninfo") && e.ext == "txt")?;
    let bytes = vpk_parser::VpkParser::read_entry_from_open_file(
        file,
        header,
        entry,
        *preload_off,
        Some(MAX_ADDONINFO),
    )
    .ok()??;
    String::from_utf8(bytes).ok()
}

/// What the daily watch found wrong with a fresh pack-data: each reason it
/// refuses to embed the update and opens an issue instead (#20).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackProblem {
    /// The fresh pack-data does not parse into the typed model.
    Unparsed(String),
    /// The fresh gameinfo text carries no ConVars the staging can map.
    GameinfoUnmapped,
    /// A card names a pak the files list lacks.
    MissingPak { card: String, pak: String },
    /// A pak's part cannot be downloaded as declared: no url, no size.
    IncompletePart { pak: String, part: String },
    /// A key the last good data did not have, in the named section.
    NewKey { section: &'static str, key: String },
    /// A key the last good data had and the fresh one dropped.
    GoneKey { section: &'static str, key: String },
    /// An option the last good data did not have.
    NewOption(String),
    /// An option the last good data had and the site retired.
    GoneOption(String),
    /// An unmapped key inside a monitored rendering/engine section of
    /// `gameinfo.gi` changed compared to the last good baseline.
    UnmappedGameinfoChange {
        path: String,
        before: Option<String>,
        after: Option<String>,
    },
    /// A part that did not download, unpack or match its declared CRC/size.
    PartFailed {
        pak: String,
        part: String,
        reason: String,
    },
}

impl PackProblem {
    /// True when this problem signals a data-model change (new/removed key or
    /// option) rather than corrupted or unusable pack data.
    #[must_use]
    pub fn is_model_change(&self) -> bool {
        matches!(
            self,
            Self::NewKey { .. } | Self::GoneKey { .. } | Self::NewOption(_) | Self::GoneOption(_)
        )
    }
}

impl std::fmt::Display for PackProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PackProblem::Unparsed(e) => write!(f, "pack-data does not parse: {e}"),
            PackProblem::GameinfoUnmapped => write!(f, "the gameinfo carries no ConVars to stage"),
            PackProblem::MissingPak { card, pak } => {
                write!(f, "{card} names pak `{pak}`, which files lacks")
            }
            PackProblem::IncompletePart { pak, part } => {
                write!(f, "{pak} / {part}: no url, crc or size")
            }
            PackProblem::NewKey { section, key } => write!(f, "new key `{section}.{key}`"),
            PackProblem::GoneKey { section, key } => write!(f, "key `{section}.{key}` is gone"),
            PackProblem::NewOption(id) => write!(f, "new option `{id}`"),
            PackProblem::GoneOption(id) => write!(f, "option `{id}` is gone upstream"),
            PackProblem::UnmappedGameinfoChange {
                path,
                before,
                after,
            } => write!(
                f,
                "unmapped gameinfo.gi change at `{path}` ({} -> {})",
                before.as_deref().unwrap_or("<absent>"),
                after.as_deref().unwrap_or("<absent>"),
            ),
            PackProblem::PartFailed { pak, part, reason } => {
                write!(f, "{pak} / {part}: {reason}")
            }
        }
    }
}

/// The fresh pack-data (without its gameinfo text) and gameinfo against the
/// last good pack-data: the typed parse Shiv itself uses, every pak a card
/// names present with downloadable parts, and the key and option sets
/// unchanged. Empty means the update is safe to embed as far as the data
/// goes; [`check_parts`] proves the bytes.
#[must_use]
pub fn check_pack(fresh: &str, gameinfo: &str, last_good: &str) -> Vec<PackProblem> {
    let mut problems = Vec::new();
    if !entries_of(gameinfo).iter().any(|e| {
        e.path
            .first()
            .is_some_and(|s| s.eq_ignore_ascii_case("ConVars"))
    }) {
        problems.push(PackProblem::GameinfoUnmapped);
    }
    let fresh_value: serde_json::Value = match serde_json::from_str(fresh) {
        Ok(v) => v,
        Err(e) => {
            problems.push(PackProblem::Unparsed(e.to_string()));
            return problems;
        }
    };
    let raw = match RawDoc::deserialize(&fresh_value) {
        Ok(raw) => raw,
        Err(e) => {
            problems.push(PackProblem::Unparsed(e.to_string()));
            return problems;
        }
    };
    if raw.option.is_empty() {
        problems.push(PackProblem::Unparsed("no options".into()));
    }
    for (card, pak) in named_paks(&raw) {
        match raw.files.get(&pak) {
            None => problems.push(PackProblem::MissingPak { card, pak }),
            Some(found) => {
                for part in &found.parts {
                    if part.url.is_empty() || part.size == 0 || part.crc == 0 {
                        problems.push(PackProblem::IncompletePart {
                            pak: pak.clone(),
                            part: part.name.clone(),
                        });
                    }
                }
            }
        }
    }
    if let Ok(last_value) = serde_json::from_str::<serde_json::Value>(last_good) {
        let (mut fresh_keys, mut last_keys) = (key_sets(&fresh_value), key_sets(&last_value));
        for (section, key) in OPTIONAL_KEYS {
            for keys in [&mut fresh_keys, &mut last_keys] {
                if let Some(set) = keys.get_mut(section) {
                    set.remove(key);
                }
            }
        }
        for (section, keys) in &fresh_keys {
            let before = last_keys.get(section);
            for key in keys
                .iter()
                .filter(|k| before.is_none_or(|b| !b.contains(*k)))
            {
                problems.push(PackProblem::NewKey {
                    section,
                    key: key.clone(),
                });
            }
        }
        for (section, keys) in &last_keys {
            let now = fresh_keys.get(section);
            for key in keys.iter().filter(|k| now.is_none_or(|n| !n.contains(*k))) {
                problems.push(PackProblem::GoneKey {
                    section,
                    key: key.clone(),
                });
            }
        }
        let ids = |v: &serde_json::Value| -> std::collections::BTreeSet<String> {
            v.get("option")
                .and_then(serde_json::Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|o| o.get("id").and_then(serde_json::Value::as_str))
                .map(str::to_owned)
                .collect()
        };
        let (fresh_ids, last_ids) = (ids(&fresh_value), ids(&last_value));
        problems.extend(
            fresh_ids
                .difference(&last_ids)
                .map(|id| PackProblem::NewOption(id.clone())),
        );
        problems.extend(
            last_ids
                .difference(&fresh_ids)
                .map(|id| PackProblem::GoneOption(id.clone())),
        );
    }
    problems
}

fn monitored_unmapped_scalars(text: &str) -> Result<BTreeMap<String, (String, String)>, String> {
    let doc = SourceDocument::parse(text, parse_options()).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    for site in &doc.sites {
        let SourceKind::Scalar { value, .. } = &site.kind else {
            continue;
        };
        let path: &[String] = site.path.split_first().map_or(&site.path, |(_, rest)| rest);
        if path.len() < 2
            || !MONITORED_GAMEINFO_SECTIONS
                .iter()
                .any(|s| path[0].eq_ignore_ascii_case(s))
            || is_mapped_entry(path)
        {
            continue;
        }
        let display_path = path.join("/");
        let key = display_path.to_ascii_lowercase();
        out.insert(key, (display_path, value.clone()));
    }
    Ok(out)
}

/// Detect unmapped scalar additions, removals, or value changes inside
/// monitored rendering/engine sections (`SceneSystem`, `WorldRenderer`,
/// `Particles`, `RenderSystem`, `Engine2`) between `last_good` and `fresh`.
///
/// Fails closed with [`PackProblem::Unparsed`] if either `gameinfo.gi` cannot
/// be parsed.
#[must_use]
pub fn check_gameinfo_unmapped_changes(fresh: &str, last_good: &str) -> Vec<PackProblem> {
    let fresh_map = match monitored_unmapped_scalars(fresh) {
        Ok(map) => map,
        Err(err) => return vec![PackProblem::Unparsed(err)],
    };
    let last_map = match monitored_unmapped_scalars(last_good) {
        Ok(map) => map,
        Err(err) => return vec![PackProblem::Unparsed(err)],
    };

    let mut keys: BTreeSet<&str> = BTreeSet::new();
    keys.extend(last_map.keys().map(String::as_str));
    keys.extend(fresh_map.keys().map(String::as_str));

    let mut problems = Vec::new();
    for key in keys {
        match (last_map.get(key), fresh_map.get(key)) {
            (Some((_, b_val)), Some((_, a_val))) if crate::perf::values_equal(b_val, a_val) => {}
            (before, after) => {
                let path = after
                    .map(|(p, _)| p.clone())
                    .or_else(|| before.map(|(p, _)| p.clone()))
                    .unwrap_or_else(|| key.to_owned());
                problems.push(PackProblem::UnmappedGameinfoChange {
                    path,
                    before: before.map(|(_, v)| v.clone()),
                    after: after.map(|(_, v)| v.clone()),
                });
            }
        }
    }
    problems
}

/// Every part the fresh pack-data declares, unpacked from the piece files
/// already downloaded into `dir` under their url's file name, against the
/// declared size and CRC ([`unpack_pak`]). A part shared by several cards is
/// checked once; a missing piece file is a failed download.
#[must_use]
pub fn check_parts(fresh: &str, dir: &std::path::Path) -> Vec<PackProblem> {
    let Ok(raw) = serde_json::from_str::<RawDoc>(fresh) else {
        return vec![PackProblem::Unparsed("pack-data does not parse".into())];
    };
    let mut problems = Vec::new();
    let mut checked = std::collections::BTreeSet::new();
    let scratch = dir.join(".unpacked");
    for (_, name) in named_paks(&raw) {
        let Some(pak) = raw.files.get(&name) else {
            continue;
        };
        for part in &pak.parts {
            if !checked.insert(part.url.clone()) {
                continue;
            }
            let fail = |reason: String| PackProblem::PartFailed {
                pak: name.clone(),
                part: part.name.clone(),
                reason,
            };
            if !crate::fs_util::is_plain_filename(&part.name) {
                problems.push(fail(format!("unsafe part name {:?}", part.name)));
                continue;
            }
            let mut pieces: Vec<std::path::PathBuf> = Vec::with_capacity(part.url.len());
            let mut bad_url = None;
            for url in &part.url {
                let file = url.rsplit('/').next().unwrap_or(url);
                if !crate::fs_util::is_plain_filename(file) {
                    bad_url = Some(format!("unsafe piece name in url {url:?}"));
                    break;
                }
                pieces.push(dir.join(file));
            }
            if let Some(reason) = bad_url {
                problems.push(fail(reason));
                continue;
            }
            if let Some(missing) = pieces.iter().find(|p| !p.is_file()) {
                problems.push(fail(format!("{} did not download", missing.display())));
                continue;
            }
            if let Err(e) = std::fs::create_dir_all(&scratch) {
                problems.push(fail(e.to_string()));
                continue;
            }
            let dest = scratch.join(&part.name);
            match unpack_pak(
                &pieces,
                &dest,
                part.crc,
                part.size,
                part.csize,
                part.url.first().map_or("", String::as_str),
            ) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&dest);
                }
                Err(e) => problems.push(fail(e)),
            }
        }
    }
    let _ = std::fs::remove_dir(&scratch);
    problems
}

/// Every (card, pak name) pair the raw pack-data names: options, their
/// choices, the bases, their choices and the HUD variants.
fn named_paks(raw: &RawDoc) -> Vec<(String, String)> {
    named_paks_from(&raw.base, &raw.option)
}

fn named_paks_from(base: &[RawBase], option: &[RawOption]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut add = |card: &str, pak: &Option<String>, extra: &[String]| {
        if let Some(pak) = pak {
            out.push((card.to_owned(), pak.clone()));
        }
        for p in extra {
            out.push((card.to_owned(), p.clone()));
        }
    };
    for o in option {
        add(&o.id, &o.pak, &o.paks);
        for c in &o.choice {
            add(&format!("{}/{}", o.id, c.id), &c.pak, &c.paks);
        }
    }
    for b in base {
        add(&b.id, &b.pak, &b.paks);
        for c in &b.choice {
            add(&format!("{}/{}", b.id, c.id), &c.pak, &c.paks);
        }
        for (flag, pak) in &b.variants {
            add(&format!("{}/{flag}", b.id), &Some(pak.clone()), &[]);
        }
    }
    out
}

/// Keys the typed model reads where absence is a legal state, as CompLock's
/// own client tests them with `Has`: no `gameinfo_else` is an option that
/// turns off by leaving its line out, no `gameinfo_off` a choice that
/// comments nothing out. The site adds and drops them per card (build 6860
/// dropped ragdolls' last `gameinfo_else`, #37), so their coming and going
/// is not a schema change the watch should stop on.
const OPTIONAL_KEYS: [(&str, &str); 2] = [("option", "gameinfo_else"), ("choice", "gameinfo_off")];

/// The keys each section of a pack-data carries, unioned over its entries:
/// the shape the watch compares against the last good data.
fn key_sets(doc: &serde_json::Value) -> BTreeMap<&'static str, std::collections::BTreeSet<String>> {
    use serde_json::Value;
    let mut sets: BTreeMap<&'static str, std::collections::BTreeSet<String>> = BTreeMap::new();
    let mut note = |section: &'static str, v: &Value| {
        if let Some(map) = v.as_object() {
            sets.entry(section).or_default().extend(map.keys().cloned());
        }
    };
    let list = |v: &Value, key: &str| -> Vec<Value> {
        v.get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    note("top", doc);
    for (section, cards) in [("option", list(doc, "option")), ("base", list(doc, "base"))] {
        for card in &cards {
            note(section, card);
            for choice in list(card, "choice") {
                note("choice", &choice);
            }
            if let Some(fov) = card.get("fov") {
                note("fov", fov);
            }
        }
    }
    for group in list(doc, "group") {
        note("group", &group);
    }
    if let Some(files) = doc.get("files").and_then(Value::as_object) {
        for pak in files.values() {
            note("files", pak);
            for part in list(pak, "parts") {
                note("part", &part);
            }
        }
    }
    sets
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meta_names_a_build_and_a_fetch_date() {
        let meta = build_meta().expect("the workflow's meta parses");
        assert_eq!(meta.schema, ARTIFACT_SCHEMA);
        assert!(meta.model >= 1 && meta.model <= MODEL_LEVEL);
        assert!(game().bytes().all(|b| b.is_ascii_digit()) && !game().is_empty());
        assert_eq!(fetched().len(), 10, "a YYYY-MM-DD date");
    }

    #[test]
    fn the_entries_are_the_convars_block_verbatim() {
        let first = entries();
        assert!(!first.is_empty(), "a CompLock gameinfo carries settings");
        for entry in &first {
            assert_eq!(entry.path.len(), 2);
            let section = entry.path[0].to_ascii_lowercase();
            assert!(
                section == "convars"
                    || (section == "scenesystem"
                        && COMPLOCK_SCENE_SYSTEM_KEYS
                            .iter()
                            .any(|k| entry.path[1].eq_ignore_ascii_case(k))),
                "unexpected entry path {:?}",
                entry.path
            );
            assert!(
                entry.value.as_deref().is_some_and(|v| !v.is_empty()),
                "{} carries a value",
                entry.path[1]
            );
        }
        for key in COMPLOCK_SCENE_SYSTEM_KEYS {
            let found = first
                .iter()
                .find(|e| {
                    e.path.len() == 2
                        && e.path[0].eq_ignore_ascii_case("SceneSystem")
                        && e.path[1].eq_ignore_ascii_case(key)
                })
                .unwrap_or_else(|| panic!("missing SceneSystem/{key}"));
            assert_eq!(found.value.as_deref(), Some("0"));
        }
        for stock_key in ["CSMCascadeResolution", "DefaultShadowTextureWidth"] {
            assert!(
                !first.iter().any(|e| e
                    .path
                    .get(1)
                    .is_some_and(|k| k.eq_ignore_ascii_case(stock_key))),
                "unrelated SceneSystem/{stock_key} should not be extracted"
            );
        }
        // Re-parsing reproduces the same entries: the file is the truth.
        assert_eq!(entries(), first);
    }

    #[test]
    fn the_asset_is_a_gameinfo_with_convars_and_search_paths() {
        assert!(GAMEINFO.contains("ConVars"));
        assert!(GAMEINFO.contains("SearchPaths"));
        assert!(
            GAMEINFO.contains("citadel/addons"),
            "their mounts are intact"
        );
    }

    #[test]
    fn the_options_asset_parses_into_the_pack_data() {
        assert!(
            parse_pack(OPTIONS).is_some(),
            "the workflow's options asset parses"
        );
        assert!(
            !options().is_empty() && !groups().is_empty(),
            "the site's options and groups are there"
        );
        let hud = hud().expect("the HUD++ base is there");
        assert!(hud.by.is_some());
        let card = gameinfo_card().expect("the gameinfo card is there");
        assert!(card.by.is_some());
        assert!(fov().is_some(), "the gameinfo card carries the FOV field");
        let hpbars = options()
            .iter()
            .find(|o| o.id == "hpbars")
            .expect("hpbars option");
        assert!(hpbars.by.is_some());
        assert_eq!(hpbars.link.as_deref(), Some("/docs/hpbars/"));
        assert_eq!(
            site_url(hpbars.link.as_deref().unwrap_or("")).as_deref(),
            Some(HPBAR_BUILDER_URL)
        );
        assert!(hpbars.link_text.is_some());
    }

    #[test]
    fn site_url_vets_and_resolves_links() {
        assert_eq!(
            site_url("/docs/hpbars/").as_deref(),
            Some(HPBAR_BUILDER_URL)
        );
        assert_eq!(
            site_url("/docs/hitsound/").as_deref(),
            Some(HITSOUND_BUILDER_URL)
        );
        assert_eq!(site_url(SITE).as_deref(), Some(SITE));
        for url in [
            SITE_URL,
            HPBAR_BUILDER_URL,
            HITSOUND_BUILDER_URL,
            MIRROR_HPBAR_BUILDER_URL,
            MIRROR_HITSOUND_BUILDER_URL,
            HOPPCX_URL,
            JCSTANI_URL,
            KOFI_URL,
            DISCORD_URL,
        ] {
            assert_eq!(site_url(url).as_deref(), Some(url));
        }
        assert_eq!(site_url("http://deadlockconfig.com/"), None);
        assert_eq!(site_url("javascript:alert(1)"), None);
        assert_eq!(site_url(""), None);
        assert!(
            BuilderPak::HpBars { custom: true }.same_kind(BuilderPak::HpBars { custom: false })
        );
        assert!(!BuilderPak::HpBars { custom: true }.same_kind(BuilderPak::Hitsound));
    }

    fn test_vpk_v1(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
        let mut tree = Vec::new();
        let mut blobs = Vec::new();
        for (ext, dir, name, data) in entries {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            tree.extend_from_slice(dir.as_bytes());
            tree.push(0);
            tree.extend_from_slice(name.as_bytes());
            tree.push(0);
            tree.extend_from_slice(&crc32(data).to_le_bytes());
            tree.extend_from_slice(&0u16.to_le_bytes());
            tree.extend_from_slice(&0x7fffu16.to_le_bytes());
            let off = u32::try_from(blobs.len()).expect("test blob offset");
            let len = u32::try_from(data.len()).expect("test blob length");
            tree.extend_from_slice(&off.to_le_bytes());
            tree.extend_from_slice(&len.to_le_bytes());
            tree.extend_from_slice(&0xffffu16.to_le_bytes());
            blobs.extend_from_slice(data);
            tree.push(0);
            tree.push(0);
        }
        tree.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let tree_len = u32::try_from(tree.len()).expect("test tree len");
        out.extend_from_slice(&tree_len.to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(&blobs);
        out
    }

    #[test]
    fn detect_builder_pak_recognises_hp_bars_hitsounds_and_ignores_unrelated() {
        let dir = tempfile::tempdir().expect("tempdir");

        let custom_hp = dir.path().join("custom_hp.vpk");
        std::fs::write(
            &custom_hp,
            test_vpk_v1(&[(
                "vcss_c",
                "panorama/styles",
                "unit_status_v2",
                b"DATA/* ---- HP Bar Builder style ---- */rule{}",
            )]),
        )
        .expect("write custom hp");
        assert_eq!(
            detect_builder_pak(&custom_hp, None),
            Some(BuilderPak::HpBars { custom: true })
        );

        let preset_hp = dir.path().join("preset_hp.vpk");
        std::fs::write(
            &preset_hp,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"jcStani's HP Bars - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n}\n",
                ),
            ]),
        )
        .expect("write preset hp");
        assert_eq!(
            detect_builder_pak(&preset_hp, None),
            Some(BuilderPak::HpBars { custom: false })
        );

        let hitsound = dir.path().join("my_hitsound.vpk");
        std::fs::write(
            &hitsound,
            test_vpk_v1(&[
                ("vsndevts_c", "soundevents", "damage", b"ev"),
                (
                    "vsnd_c",
                    "sounds/hit_indicators",
                    "damage_send_default_01",
                    b"snd",
                ),
            ]),
        )
        .expect("write hitsound");
        assert_eq!(
            detect_builder_pak(&hitsound, None),
            Some(BuilderPak::Hitsound)
        );

        let unrelated_hud = dir.path().join("other_hud.vpk");
        std::fs::write(
            &unrelated_hud,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"HUD++ - HoppCX, jcStani\"\n\t\"addonauthor\"\t\"HoppCX, jcStani\"\n}\n",
                ),
            ]),
        )
        .expect("write unrelated hud");
        assert_eq!(detect_builder_pak(&unrelated_hud, None), None);
    }

    #[test]
    fn inspect_vpk_matches_identify_and_detect_builder_pak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let preset_hp = dir.path().join("preset_hp.vpk");
        std::fs::write(
            &preset_hp,
            test_vpk_v1(&[
                ("vcss_c", "panorama/styles", "unit_status_v2", b"DATA{}"),
                (
                    "txt",
                    " ",
                    "addoninfo",
                    b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"jcStani's HP Bars - jcStani\"\n\t\"addonauthor\"\t\"jcStani\"\n\t\"buildDate\"\t\"2026-11-28\"\n}\n",
                ),
            ]),
        )
        .expect("write preset hp");
        let inspected = inspect_vpk(&preset_hp, None);
        assert_eq!(inspected.identity, identify(&preset_hp));
        assert_eq!(inspected.builder_pak, detect_builder_pak(&preset_hp, None));
        assert_eq!(
            inspected.builder_pak,
            Some(BuilderPak::HpBars { custom: false })
        );
    }

    #[test]
    fn hud_installed_detects_enabled_managed_or_unmanaged_hudpp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let addons = dir.path().join("addons");
        assert!(!hud_installed(&addons));
        std::fs::create_dir_all(&addons).expect("addons");
        assert!(!hud_installed(&addons));

        let unrelated = addons.join("pak02_dir.vpk");
        std::fs::write(
            &unrelated,
            test_vpk_v1(&[(
                "txt",
                " ",
                "addoninfo",
                b"\"AddonInfo\" { \"addontitle\" \"Other Mod\" }",
            )]),
        )
        .expect("write unrelated");
        assert!(!hud_installed(&addons));

        // Managed complock-hud sidecar with enabled VPK -> detected.
        let managed_vpk = addons.join("pak01_dir.vpk");
        std::fs::write(&managed_vpk, b"vpk").expect("write managed vpk");
        crate::sidecar::write(
            &addons,
            &crate::sidecar::Sidecar {
                mod_id: "complock-hud".into(),
                name: "CompLock HUD++".into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
                files: None,
                position_locked: None,
            },
        )
        .expect("write sidecar");
        assert!(hud_installed(&addons));

        // Disabling the managed VPK clears detection.
        let disabled_managed = addons.join("pak01_dir.vpk.disabled");
        std::fs::rename(&managed_vpk, &disabled_managed).expect("disable managed");
        assert!(!hud_installed(&addons));
        std::fs::remove_file(&disabled_managed).expect("remove disabled");
        std::fs::remove_file(addons.join(".shiv/complock-hud.json")).expect("remove sidecar");

        // Unmanaged VPK with HUD++ addoninfo -> detected while enabled.
        let unmanaged_hud = addons.join("pak03_dir.vpk");
        std::fs::write(
            &unmanaged_hud,
            test_vpk_v1(&[(
                "txt",
                " ",
                "addoninfo",
                b"\"AddonInfo\"\n{\n\t\"addontitle\"\t\"HUD++ - HoppCX, jcStani\"\n\t\"addonauthor\"\t\"HoppCX, jcStani\"\n}\n",
            )]),
        )
        .expect("write hud");
        assert!(hud_installed(&addons));
        std::fs::rename(&unmanaged_hud, addons.join("pak03_dir.vpk.disabled")).expect("disable");
        assert!(!hud_installed(&addons));
    }

    #[test]
    fn an_enabled_complock_mod_counts_and_a_disabled_one_does_not() {
        let dir = tempfile::tempdir().expect("tempdir");
        let addons = dir.path().join("addons");
        std::fs::create_dir_all(&addons).expect("addons");
        assert!(!any_enabled(&addons));
        std::fs::write(addons.join("pak08_dir.vpk"), b"vpk").expect("vpk");
        crate::sidecar::write(
            &addons,
            &crate::sidecar::Sidecar {
                mod_id: "complock-soundcap".into(),
                name: "Sound cap".into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak08_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
                files: None,
                position_locked: None,
            },
        )
        .expect("sidecar");
        assert!(any_enabled(&addons));
        std::fs::rename(
            addons.join("pak08_dir.vpk"),
            addons.join("pak08_dir.vpk.disabled"),
        )
        .expect("disable");
        assert!(!any_enabled(&addons));
    }

    #[test]
    fn baked_pack_exposes_preview_metadata_and_est_scale() {
        let pack = baked_pack();
        let fov = pack.fov().expect("baked fov");
        assert!(
            fov.src
                .as_deref()
                .is_some_and(|s| s.starts_with("/docs/img/pack/fov-fight.webp")),
            "unexpected fov.src: {:?}",
            fov.src
        );
        assert_eq!(fov.src_at, Some(2.6));

        let hud = pack.hud().expect("baked hud");
        assert!(!hud.shots.is_empty(), "expected HUD++ shots");
        assert!(
            hud.shots
                .iter()
                .all(|s| site_url(&s.src).is_some_and(|u| u.starts_with(SITE)))
        );

        for id in ["particles", "lowdetailmap", "brighterlighting", "cloth"] {
            let opt = pack
                .options()
                .iter()
                .find(|o| o.id == id)
                .unwrap_or_else(|| panic!("missing option {id}"));
            let before = opt.before.as_deref().expect("before preview");
            let after = opt.after.as_deref().expect("after preview");
            assert!(site_url(before).is_some_and(|u| u.starts_with(SITE)));
            assert!(site_url(after).is_some_and(|u| u.starts_with(SITE)));
        }

        let scale = pack.est_scale().expect("baked est_scale");
        assert!(scale.n > 1.0);
    }
}
