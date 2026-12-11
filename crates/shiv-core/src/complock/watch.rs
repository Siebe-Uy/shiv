//! Fail-closed validation for `complock_watch` updates against gameinfo and part hashes.

use std::collections::{BTreeMap, BTreeSet};

use kv_parser::{SourceDocument, SourceKind};
use serde::Deserialize;

use crate::perf::parse_options;

use super::types::{RawBase, RawDoc, RawOption};
use super::unpack::unpack_pak;
use super::{MONITORED_GAMEINFO_SECTIONS, entries_of, is_mapped_entry};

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
pub(super) fn named_paks(raw: &RawDoc) -> Vec<(String, String)> {
    named_paks_from(&raw.base, &raw.option)
}

pub(super) fn named_paks_from(base: &[RawBase], option: &[RawOption]) -> Vec<(String, String)> {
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
pub(super) fn key_sets(
    doc: &serde_json::Value,
) -> BTreeMap<&'static str, std::collections::BTreeSet<String>> {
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
