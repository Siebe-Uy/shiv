//! Raw schema deserialization and parsed CompLock pack option/HUD structures.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use crate::perf::ConfigEntry;

use super::inspect::revision;
use super::pack::is_safe_release_tag;
use super::unpack::part_url_for_tag;
use super::{ARTIFACT_SCHEMA, MAX_ENHANCED_BYTES, META, MODEL_LEVEL};

#[derive(Deserialize)]
pub(super) struct BakedMeta {
    #[serde(default = "default_schema")]
    pub(super) schema: u64,
    #[serde(default = "default_model")]
    pub(super) model: u64,
    pub(super) game: String,
    pub(super) fetched: String,
}

fn default_schema() -> u64 {
    ARTIFACT_SCHEMA
}

fn default_model() -> u64 {
    1
}

/// The parsed meta, or `None` when the workflow wrote something malformed —
/// which the core test on the asset catches before it reaches a build.
pub(super) fn build_meta() -> Option<&'static BakedMeta> {
    static META_ONCE: OnceLock<Option<BakedMeta>> = OnceLock::new();
    META_ONCE.get_or_init(parse_meta).as_ref()
}

fn parse_meta() -> Option<BakedMeta> {
    let meta: BakedMeta = serde_json::from_str(META).ok()?;
    (meta.schema == ARTIFACT_SCHEMA && meta.model >= 1 && meta.model <= MODEL_LEVEL).then_some(meta)
}

pub(super) fn baked_model() -> u64 {
    build_meta().map_or(MODEL_LEVEL, |meta| meta.model)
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
pub(super) struct RawClip {
    #[serde(default)]
    pub(super) poster: Option<String>,
    #[serde(default)]
    pub(super) webm: Option<String>,
    #[serde(default)]
    pub(super) mp4: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RawPreviewShot {
    #[serde(default)]
    pub(super) area: String,
    #[serde(default)]
    pub(super) src: Option<String>,
    #[serde(default)]
    pub(super) clip: Option<RawClip>,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) caption: String,
    #[serde(default)]
    pub(super) alt: String,
}

#[derive(Deserialize)]
pub(super) struct RawPreviewPic {
    #[serde(default)]
    pub(super) src: String,
    #[serde(default)]
    pub(super) caption: String,
    #[serde(default)]
    pub(super) alt: String,
}

#[derive(Deserialize)]
pub(super) struct RawEstScale {
    #[serde(default)]
    pub(super) n: f64,
    #[serde(default)]
    pub(super) avg: f64,
    #[serde(default)]
    pub(super) low: f64,
}

#[derive(Deserialize)]
pub(super) struct RawArtifact {
    #[serde(default)]
    pub(super) app_min: Option<serde_json::Value>,
    pub(super) gameinfo: String,
    #[serde(default)]
    pub(super) est_scale: Option<RawEstScale>,
    pub(super) base: Vec<RawBase>,
    #[serde(default)]
    pub(super) group: Vec<RawGroup>,
    pub(super) option: Vec<RawOption>,
    pub(super) files: BTreeMap<String, RawPak>,
}

#[derive(Deserialize)]
pub(super) struct RawDoc {
    #[serde(default)]
    pub(super) est_scale: Option<RawEstScale>,
    #[serde(default)]
    pub(super) base: Vec<RawBase>,
    #[serde(default)]
    pub(super) group: Vec<RawGroup>,
    #[serde(default)]
    pub(super) option: Vec<RawOption>,
    #[serde(default)]
    pub(super) files: BTreeMap<String, RawPak>,
}

#[derive(Deserialize)]
pub(super) struct RawGroup {
    pub(super) id: String,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) text: String,
}

#[derive(Deserialize)]
pub(super) struct RawOption {
    pub(super) id: String,
    #[serde(default)]
    pub(super) group: Option<String>,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) by: Option<String>,
    #[serde(default)]
    pub(super) link: Option<String>,
    #[serde(default)]
    pub(super) link_text: Option<String>,
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) how: Option<String>,
    #[serde(default)]
    pub(super) warn: Option<String>,
    #[serde(default)]
    pub(super) avg: Option<String>,
    #[serde(default)]
    pub(super) low: Option<String>,
    #[serde(default)]
    pub(super) est_avg: Option<String>,
    #[serde(default)]
    pub(super) est_low: Option<String>,
    #[serde(default)]
    pub(super) on: bool,
    #[serde(default)]
    pub(super) before: Option<String>,
    #[serde(default)]
    pub(super) after: Option<String>,
    #[serde(default)]
    pub(super) before_label: Option<String>,
    #[serde(default)]
    pub(super) after_label: Option<String>,
    #[serde(default)]
    pub(super) split: Option<u8>,
    #[serde(default, rename = "pic")]
    pub(super) pics: Vec<RawPreviewPic>,
    #[serde(default, deserialize_with = "deserialize_updated_date")]
    pub(super) updated: Option<String>,
    #[serde(default)]
    pub(super) pak: Option<String>,
    #[serde(default)]
    pub(super) paks: Vec<String>,
    #[serde(default)]
    pub(super) flag: Option<String>,
    #[serde(default)]
    pub(super) included: Option<String>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo_else: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo_off: Vec<ConfigEntry>,
    #[serde(default)]
    pub(super) choice: Vec<RawChoice>,
}

#[derive(Deserialize)]
pub(super) struct RawChoice {
    pub(super) id: String,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) warn: Option<String>,
    #[serde(default)]
    pub(super) avg: Option<String>,
    #[serde(default)]
    pub(super) low: Option<String>,
    #[serde(default)]
    pub(super) est_avg: Option<String>,
    #[serde(default)]
    pub(super) est_low: Option<String>,
    #[serde(default)]
    pub(super) clip: Option<RawClip>,
    #[serde(default)]
    pub(super) flag: Option<String>,
    #[serde(default)]
    pub(super) default: bool,
    #[serde(default)]
    pub(super) pak: Option<String>,
    #[serde(default)]
    pub(super) paks: Vec<String>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo: Vec<ConfigEntry>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo_off: Vec<ConfigEntry>,
}

#[derive(Deserialize)]
pub(super) struct RawBase {
    pub(super) id: String,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) by: Option<String>,
    #[serde(default)]
    pub(super) link: Option<String>,
    #[serde(default)]
    pub(super) link_text: Option<String>,
    #[serde(default)]
    pub(super) text: Option<String>,
    #[serde(default)]
    pub(super) avg: Option<String>,
    #[serde(default)]
    pub(super) low: Option<String>,
    #[serde(default, deserialize_with = "deserialize_updated_date")]
    pub(super) updated: Option<String>,
    #[serde(default)]
    pub(super) pak: Option<String>,
    #[serde(default)]
    pub(super) paks: Vec<String>,
    #[serde(default)]
    pub(super) variants: BTreeMap<String, String>,
    #[serde(default)]
    pub(super) choice_label: Option<String>,
    #[serde(default)]
    pub(super) choice: Vec<RawChoice>,
    #[serde(default, rename = "shot")]
    pub(super) shots: Vec<RawPreviewShot>,
    #[serde(default, deserialize_with = "convar_map")]
    pub(super) gameinfo: Vec<ConfigEntry>,
    #[serde(default)]
    pub(super) fov: Option<RawFov>,
}

#[derive(Deserialize)]
pub(super) struct RawFov {
    pub(super) cvar: String,
    #[serde(default)]
    pub(super) default: Option<String>,
    #[serde(default)]
    pub(super) from: f64,
    #[serde(default)]
    pub(super) to: f64,
    #[serde(default)]
    pub(super) by: f64,
    #[serde(default)]
    pub(super) src: Option<String>,
    #[serde(default)]
    pub(super) src_at: Option<f64>,
    #[serde(default)]
    pub(super) alt: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct RawPak {
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) parts: Vec<RawPart>,
}

#[derive(Deserialize)]
pub(super) struct RawPart {
    #[serde(default)]
    pub(super) name: String,
    #[serde(default)]
    pub(super) size: u64,
    #[serde(default)]
    pub(super) crc: u32,
    #[serde(default)]
    pub(super) csize: u64,
    #[serde(default, deserialize_with = "url_list")]
    pub(super) url: Vec<String>,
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
    pub release_tag: Option<String>,
    pub patches_sha256: String,
    pub enhancements: Vec<HudEnhancement>,
    pub default_pak: Option<Pak>,
    pub default_upstream_crc: Option<u32>,
    pub variants: BTreeMap<String, Pak>,
    pub variant_upstream_crcs: BTreeMap<String, u32>,
}

pub(super) fn hud_flag_combinations<'a>(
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
    release_tag: Option<String>,
    #[serde(default)]
    patches_sha256: String,
    #[serde(default)]
    enhancements: Vec<RawEnhancement>,
    hud: RawEnhancedHudTable,
}

fn convert_enhanced_entry(
    entry: RawEnhancedEntry,
    release_tag: Option<&str>,
) -> Option<(Pak, u32)> {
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
            urls.push(part_url_for_tag(&raw_url, release_tag)?);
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
    /// URLs against [`MIRROR_REPO`] GitHub Releases.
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

        let release_tag = doc.release_tag.filter(|tag| is_safe_release_tag(tag));

        let (default_pak, default_upstream_crc) = match doc.hud.default {
            Some(entry) => {
                let (pak, crc) = convert_enhanced_entry(entry, release_tag.as_deref())?;
                (Some(pak), Some(crc))
            }
            None => (None, None),
        };
        let mut variants = BTreeMap::new();
        let mut variant_upstream_crcs = BTreeMap::new();
        for (flag, entry) in doc.hud.variants {
            let (pak, crc) = convert_enhanced_entry(entry, release_tag.as_deref())?;
            variants.insert(flag.clone(), pak);
            variant_upstream_crcs.insert(flag, crc);
        }
        if default_pak.is_none() && variants.is_empty() {
            return None;
        }

        Some(Self {
            game: doc.game,
            fetched: doc.fetched,
            release_tag,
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
