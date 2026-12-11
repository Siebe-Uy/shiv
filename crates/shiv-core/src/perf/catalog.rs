//! Performance catalog parsing, validation, and disk cache.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::Deserialize;

use crate::platform;

use super::edit::write_atomic;
use super::{
    Admission, CACHE_FILE, Category, ConfigEntry, ConvarMeta, ConvarStatus, DENY_DFA_SIZE_LIMIT,
    DENY_REGEX_SIZE_LIMIT, ETAG_FILE, PerfError, Preset, Rules, SCHEMA_VERSION, Tier, io_err,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogFile {
    schema_version: u32,
    version: String,
    #[serde(default)]
    generated_at: String,
    categories: Vec<Category>,
    convars: Vec<ConvarMeta>,
    /// Presets of a tier Shiv does not offer (e.g. a retired "lean") are skipped.
    #[serde(default, deserialize_with = "known_tier_presets")]
    presets: Vec<Preset>,
    rules: Rules,
}

/// Presets whose `tier` is one of [`Tier::ALL`]. A preset naming another tier
/// is dropped rather than failing the whole catalog; any other malformed
/// preset still fails it.
fn known_tier_presets<'de, D>(d: D) -> Result<Vec<Preset>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;
    let raw: Vec<serde_json::Value> = Deserialize::deserialize(d)?;
    raw.into_iter()
        .filter(|v| {
            v.get("tier")
                .filter(|t| t.is_string())
                .is_none_or(|t| serde_json::from_value::<Tier>(t.clone()).is_ok())
        })
        .map(|v| serde_json::from_value(v).map_err(D::Error::custom))
        .collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SchemaProbe {
    schema_version: u32,
}

/// A parsed catalog with lookup indexes.
#[derive(Debug)]
pub struct Catalog {
    version: String,
    generated_at: String,
    categories: Vec<Category>,
    convars: Vec<ConvarMeta>,
    presets: Vec<Preset>,
    rules: Rules,
    index: HashMap<String, usize>,
    denied_patterns: Vec<(regex::Regex, String)>,
}

impl Catalog {
    /// Parse the API's catalog JSON. The schema version is checked before the
    /// rest, so a newer catalog is reported as such rather than as malformed.
    ///
    /// # Errors
    ///
    /// [`PerfError::SchemaVersion`] when the catalog needs a newer Shiv;
    /// [`PerfError::InvalidCatalog`] when the JSON is not the catalog shape.
    pub fn parse(bytes: &[u8]) -> Result<Catalog, PerfError> {
        let invalid = |e: serde_json::Error| PerfError::InvalidCatalog(e.to_string());
        let file = match serde_json::from_slice::<CatalogFile>(bytes) {
            Ok(file) => file,
            Err(orig) => {
                if let Ok(probe) = serde_json::from_slice::<SchemaProbe>(bytes)
                    && probe.schema_version != SCHEMA_VERSION
                {
                    return Err(PerfError::SchemaVersion {
                        found: probe.schema_version,
                        expected: SCHEMA_VERSION,
                    });
                }
                return Err(invalid(orig));
            }
        };
        if file.schema_version != SCHEMA_VERSION {
            return Err(PerfError::SchemaVersion {
                found: file.schema_version,
                expected: SCHEMA_VERSION,
            });
        }
        let index = file
            .convars
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.to_ascii_lowercase(), i))
            .collect();
        // An invalid pattern denies nothing rather than failing the catalog.
        let denied_patterns = file
            .rules
            .denied
            .iter()
            .filter_map(|rule| {
                let regex = regex::RegexBuilder::new(rule.pattern.as_deref()?)
                    .case_insensitive(true)
                    .size_limit(DENY_REGEX_SIZE_LIMIT)
                    .dfa_size_limit(DENY_DFA_SIZE_LIMIT)
                    .build()
                    .ok()?;
                Some((regex, rule.reason.clone()))
            })
            .collect();
        Ok(Catalog {
            version: file.version,
            generated_at: file.generated_at,
            categories: file.categories,
            convars: file.convars,
            presets: file.presets,
            rules: file.rules,
            index,
            denied_patterns,
        })
    }

    /// Sortable revision, e.g. `2026.11.07-1`.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    #[must_use]
    pub fn generated_at(&self) -> &str {
        &self.generated_at
    }

    #[must_use]
    pub fn categories(&self) -> &[Category] {
        &self.categories
    }

    #[must_use]
    pub fn category_label<'a>(&'a self, id: &'a str) -> &'a str {
        self.categories
            .iter()
            .find(|c| c.id == id)
            .map_or(id, |c| c.label.as_str())
    }

    #[must_use]
    pub fn convars(&self) -> &[ConvarMeta] {
        &self.convars
    }

    /// Case-insensitive lookup by convar name.
    #[must_use]
    pub fn convar(&self, name: &str) -> Option<&ConvarMeta> {
        self.index
            .get(&name.to_ascii_lowercase())
            .map(|&i| &self.convars[i])
    }

    #[must_use]
    pub fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The preset shown for `tier`: the recommended one, else the first.
    #[must_use]
    pub fn preset_info(&self, tier: Tier) -> Option<&Preset> {
        let mut of_tier = self.presets.iter().filter(|p| p.tier == tier);
        let first = of_tier.next()?;
        Some(
            std::iter::once(first)
                .chain(of_tier)
                .find(|p| p.recommended)
                .unwrap_or(first),
        )
    }

    /// The entries Shiv writes for `tier`'s preset: its edits as
    /// [`Catalog::admitted`] filters them. Empty when the catalog has no
    /// preset for the tier.
    #[must_use]
    pub fn preset(&self, tier: Tier) -> Vec<ConfigEntry> {
        let Some(preset) = self.preset_info(tier) else {
            return Vec::new();
        };
        self.admitted(&preset.entries).entries
    }

    /// `entries` as Shiv writes them: `ConVars` edits only — engine
    /// sections such as `SceneSystem` are the ones Valve's matchmaking
    /// warning lists, so they are left out as the old app left them out —
    /// minus convars the game blocks and paths the rules refuse, with the
    /// last entry for a path winning as in a file. Every entry left out is
    /// counted in [`Admission::skipped`].
    #[must_use]
    pub fn admitted(&self, entries: &[ConfigEntry]) -> Admission {
        let mut admission = Admission {
            entries: Vec::new(),
            skipped: 0,
        };
        for entry in entries {
            let is_convar = entry.path.len() == 2 && entry.path[0].eq_ignore_ascii_case("ConVars");
            let blocked = is_convar
                && self
                    .convar(&entry.path[1])
                    .is_some_and(|m| m.status == ConvarStatus::Blocked);
            if !is_convar || blocked || self.writable(&entry.path).is_err() {
                admission.skipped += 1;
                continue;
            }
            match admission
                .entries
                .iter_mut()
                .find(|e| path_eq(&e.path, &entry.path))
            {
                Some(existing) => existing.value.clone_from(&entry.value),
                None => admission.entries.push(entry.clone()),
            }
        }
        admission
    }

    /// Why the catalog rules refuse to write `path`, if they do.
    #[must_use]
    pub fn denied_reason(&self, path: &[String]) -> Option<&str> {
        for rule in &self.rules.denied {
            if rule.path.as_deref().is_some_and(|p| path_eq(p, path)) {
                return Some(&rule.reason);
            }
        }
        if path.len() == 2 && path[0].eq_ignore_ascii_case("ConVars") {
            for (regex, reason) in &self.denied_patterns {
                if regex.is_match(&path[1]) {
                    return Some(reason);
                }
            }
        }
        None
    }

    /// `Err(reason)` when the rules forbid writing `path`.
    ///
    /// # Errors
    ///
    /// The denial reason, as the catalog states it.
    pub fn writable(&self, path: &[String]) -> Result<(), String> {
        if let Some(section) = self
            .rules
            .excluded_sections
            .iter()
            .find(|s| has_prefix(path, s))
        {
            return Err(format!("{section} is never edited"));
        }
        match self.denied_reason(path) {
            Some(reason) => Err(reason.to_string()),
            None => Ok(()),
        }
    }
}

pub(super) fn has_prefix(path: &[String], prefix: &str) -> bool {
    let parts: Vec<&str> = prefix.split('/').filter(|p| !p.is_empty()).collect();
    !parts.is_empty()
        && parts.len() <= path.len()
        && parts
            .iter()
            .zip(path)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

pub(super) fn path_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.eq_ignore_ascii_case(b))
}

pub(crate) fn path_key(path: &[String]) -> String {
    path.iter()
        .map(|p| p.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// Whether two values read the same to the engine: booleans as `1`/`0`,
/// numbers by value, anything else exactly.
#[must_use]
pub fn values_equal(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b)
}

fn normalize(value: &str) -> String {
    let v = value.trim();
    if v.eq_ignore_ascii_case("true") {
        return "1".into();
    }
    if v.eq_ignore_ascii_case("false") {
        return "0".into();
    }
    match v.parse::<f64>() {
        Ok(n) if n.is_finite() => {
            let n = if n == 0.0 { 0.0 } else { n };
            n.to_string()
        }
        _ => v.to_string(),
    }
}

/// The last good catalog from the API and its `ETag`, on disk.
#[derive(Debug, Clone)]
pub struct CatalogCache {
    dir: PathBuf,
}

impl CatalogCache {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `<user cache dir>/shiv`, if the platform has one.
    #[must_use]
    pub fn default_dir() -> Option<PathBuf> {
        platform::cache_dir().map(|d| d.join("shiv"))
    }

    /// The cached catalog and its `ETag`; `None` when missing or no longer
    /// valid (a cache written by another version is ignored).
    #[must_use]
    pub fn load(&self) -> Option<(Option<String>, Catalog)> {
        const MAX_PERF_CATALOG_BYTES: usize = 8 * 1024 * 1024;
        const MAX_ETAG_BYTES: usize = 256;

        let bytes = crate::fs_util::read_regular_bytes_limited(
            &self.dir.join(CACHE_FILE),
            MAX_PERF_CATALOG_BYTES,
        )
        .ok()?;
        let catalog = Catalog::parse(&bytes).ok()?;
        let etag =
            crate::fs_util::read_regular_string_limited(&self.dir.join(ETAG_FILE), MAX_ETAG_BYTES)
                .ok()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
        Some((etag, catalog))
    }

    /// Parse `bytes` and, only when valid, keep them with `etag`.
    ///
    /// # Errors
    ///
    /// [`PerfError::InvalidCatalog`] or [`PerfError::SchemaVersion`] from
    /// [`Catalog::parse`] — nothing is kept then; [`PerfError::Io`] when the
    /// cache files cannot be written.
    pub fn store(&self, etag: &str, bytes: &[u8]) -> Result<Catalog, PerfError> {
        let catalog = Catalog::parse(bytes)?;
        self.save(etag, bytes)?;
        Ok(catalog)
    }

    /// Keep `bytes` with `etag`; the caller has already parsed them.
    ///
    /// # Errors
    ///
    /// [`PerfError::Io`] when the cache files cannot be written.
    pub fn save(&self, etag: &str, bytes: &[u8]) -> Result<(), PerfError> {
        fs::create_dir_all(&self.dir).map_err(io_err("create", &self.dir))?;
        // Drop the old ETag first: a stale one beside a new body would be
        // worse than none.
        let etag_path = self.dir.join(ETAG_FILE);
        match fs::remove_file(&etag_path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                return Err(io_err("remove", &etag_path)(e));
            }
            _ => {}
        }
        write_atomic(&self.dir.join(CACHE_FILE), bytes, None)?;
        if !etag.is_empty() {
            write_atomic(&etag_path, etag.as_bytes(), None)?;
        }
        Ok(())
    }
}
