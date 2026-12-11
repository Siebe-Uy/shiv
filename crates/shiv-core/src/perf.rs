//! Performance configs: the API's perf catalog (presets and convar metadata)
//! and source-preserving edits to the game's `gameinfo.gi`.
//!
//! The catalog shape follows the old app's `packages/perf-catalog/src/schema.ts`
//! and `perf_config/catalog.rs`; only the parts Shiv uses are read (stock
//! files and community configs are skipped). A catalog with a different
//! `schemaVersion` is refused.
//!
//! Edits work on the text, the way the old app's `perf_config/patch.rs`
//! does: `kv_parser::SourceDocument` locates every key and value token, and
//! only the value tokens of the listed paths change. Every other byte
//! (comments, spacing, quoting, line endings, a BOM) stays as it was. A key
//! the file already has is edited at every occurrence (the engine reads the
//! last one). A new key goes on its own line before its block's closing
//! brace. `value: None` comments a key out as `// shiv off: <line>`, and
//! setting the key again later restores that line instead of adding another.
//! The edited text is parsed again and checked before anything is written.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kv_parser::{ParseOptions, SourceDocument, SourceKind, SourceSite};
use serde::{Deserialize, Serialize};

use crate::game::GamePaths;
use crate::platform;

/// The catalog schema this build understands (`SCHEMA_VERSION` in schema.ts).
pub const SCHEMA_VERSION: u32 = 1;

pub(crate) const BACKUP_SUFFIX: &str = ".bak";
/// The file as it was before Shiv changed it. Written the first time, and
/// replaced when a game update reset `gameinfo.gi` (Core.cs copies the file
/// again on `Gi.Reset`). The rolling `.bak` holds the file before the last apply.
pub(crate) const ORIGINAL_SUFFIX: &str = ".shiv-orig";
/// `<addons>/.shiv/gameinfo.json`: size and CRC of the `gameinfo.gi` Shiv last
/// wrote, and the text it was aiming at. CompLock keeps the same pair as
/// `GiSize` / `GiCrc` on its state file.
const GAMEINFO_RECORD: &str = "gameinfo.json";
const DENY_REGEX_SIZE_LIMIT: usize = 64 * 1024;
const DENY_DFA_SIZE_LIMIT: usize = 256 * 1024;
/// Prefix of a line Shiv commented out (`value: None`).
pub(crate) const OFF_TAG: &str = "// shiv off: ";
const CACHE_FILE: &str = "perf-catalog.json";
const ETAG_FILE: &str = "perf-catalog.etag";

pub use crate::perf_snapshot::{apply_from_original, diff_from_original};

#[derive(Debug, thiserror::Error)]
pub enum PerfError {
    #[error("the performance catalog is not valid: {0}")]
    InvalidCatalog(String),
    #[error(
        "the performance catalog uses schema version {found}, but this version of Shiv reads version {expected}. Update Shiv to use it"
    )]
    SchemaVersion { found: u32, expected: u32 },
    #[error("vanilla mode is on; turn it off before changing gameinfo.gi")]
    VanillaActive,
    #[error("{} is read-only, so Shiv left it unchanged", .0.display())]
    ReadOnly(PathBuf),
    #[error("{} is not plain text, so Shiv left it unchanged", .0.display())]
    NotText(PathBuf),
    #[error("{} could not be read as a game config ({reason}), so Shiv left it unchanged", path.display())]
    Unparsable { path: PathBuf, reason: String },
    #[error("{setting} can't be changed: {reason}")]
    Entry { setting: String, reason: String },
    #[error("could not {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

pub(crate) fn io_err(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> PerfError {
    let path = path.to_path_buf();
    move |source| PerfError::Io {
        action,
        path,
        source,
    }
}

/// One setting: a path below the `GameInfo` root (`["ConVars", "r_ssao"]`)
/// and its raw value without quotes. `None` comments the key out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigEntry {
    pub path: Vec<String>,
    pub value: Option<String>,
}

/// What [`Catalog::admitted`] lets through, and how much it left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// The entries Shiv may write, the last one per path.
    pub entries: Vec<ConfigEntry>,
    /// How many of the given entries were left out.
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    Pretty,
    Balanced,
    Sweaty,
    Potato,
}

impl Tier {
    /// Prettiest to fastest.
    pub const ALL: [Tier; 4] = [Tier::Pretty, Tier::Balanced, Tier::Sweaty, Tier::Potato];

    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Tier::Pretty => "Pretty",
            Tier::Balanced => "Balanced",
            Tier::Sweaty => "Sweaty",
            Tier::Potato => "Potato",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConvarKind {
    Bool,
    Int,
    Float,
    String,
    Enum,
    Color,
    Vector,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConvarStatus {
    #[default]
    Active,
    /// The game ignores it from gameinfo.gi.
    Blocked,
    /// No longer in the game's convar list.
    Removed,
    /// A console command, not a convar.
    NotConvar,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EnumValue {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConvarMeta {
    pub name: String,
    pub kind: ConvarKind,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    #[serde(default)]
    pub enum_values: Vec<EnumValue>,
    #[serde(default)]
    pub help: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub category: String,
    #[serde(default)]
    pub side_effects: Option<String>,
    #[serde(default)]
    pub status: ConvarStatus,
}

impl ConvarMeta {
    /// Help text: the catalog's `help`, else its `description`.
    #[must_use]
    pub fn help_text(&self) -> Option<&str> {
        self.help
            .as_deref()
            .or(self.description.as_deref())
            .filter(|t| !t.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Category {
    pub id: String,
    pub label: String,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub author: String,
    pub tier: Tier,
    pub blurb: String,
    #[serde(default)]
    pub highlights: Vec<String>,
    #[serde(default)]
    pub recommended: bool,
    /// The author's changes relative to their base build, not a whole file.
    pub entries: Vec<ConfigEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeniedRule {
    #[serde(default)]
    pub path: Option<Vec<String>>,
    /// Regex matched against a `ConVars` key.
    #[serde(default)]
    pub pattern: Option<String>,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rules {
    /// `/`-joined sections never written (`FileSystem`).
    pub excluded_sections: Vec<String>,
    pub guarded_sections: Vec<String>,
    #[serde(default)]
    pub denied: Vec<DeniedRule>,
}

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

fn has_prefix(path: &[String], prefix: &str) -> bool {
    let parts: Vec<&str> = prefix.split('/').filter(|p| !p.is_empty()).collect();
    !parts.is_empty()
        && parts.len() <= path.len()
        && parts
            .iter()
            .zip(path)
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
}

fn path_eq(a: &[String], b: &[String]) -> bool {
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
        let bytes = fs::read(self.dir.join(CACHE_FILE)).ok()?;
        let catalog = Catalog::parse(&bytes).ok()?;
        let etag = fs::read_to_string(self.dir.join(ETAG_FILE))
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

static GAMEINFO_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Serialize read-modify-replace operations on `gameinfo.gi` across the
/// installer, performance editor, mount repair, and vanilla launcher.
/// Never acquire `install::INSTALL_LOCK` while holding this guard.
pub(crate) fn lock_gameinfo() -> std::sync::MutexGuard<'static, ()> {
    GAMEINFO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn parse_options() -> ParseOptions {
    // Source 2 reads backslashes literally in gameinfo.gi.
    ParseOptions {
        allow_escape_sequences: false,
        ..ParseOptions::default()
    }
}

/// A symlinked file is read and written through to its target.
pub(crate) fn resolve(path: &Path) -> Result<PathBuf, PerfError> {
    crate::fs_util::resolve_file(path).map_err(io_err("resolve", path))
}

pub(crate) fn read_text(path: &Path) -> Result<String, PerfError> {
    let bytes = fs::read(path).map_err(io_err("read", path))?;
    String::from_utf8(bytes).map_err(|_| PerfError::NotText(path.to_path_buf()))
}

pub(crate) fn parse_doc(path: &Path, text: &str) -> Result<SourceDocument, PerfError> {
    SourceDocument::parse(text, parse_options()).map_err(|e| PerfError::Unparsable {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })
}

/// The site's path below the root key, or `None` for the root itself.
pub(crate) fn rel(site: &SourceSite) -> Option<&[String]> {
    site.path.split_first().map(|(_, rest)| rest)
}

/// Every value set in `gameinfo.gi`, as the file is now (a game update
/// rewrites it). Paths are below the `GameInfo` root; a key set more than
/// once reads as its last value, at its first position. `FileSystem` is not
/// a setting and is left out.
///
/// # Errors
///
/// [`PerfError::NotText`] when the file is not UTF-8; [`PerfError::Unparsable`]
/// when it is not a `KeyValues` document; [`PerfError::Io`] when it cannot be
/// read.
pub fn read_current(paths: &GamePaths) -> Result<Vec<ConfigEntry>, PerfError> {
    let path = resolve(&paths.gameinfo)?;
    let text = read_text(&path)?;
    let doc = parse_doc(&path, &text)?;
    let mut out: Vec<ConfigEntry> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for site in &doc.sites {
        let SourceKind::Scalar { value, .. } = &site.kind else {
            continue;
        };
        let Some(rel) = rel(site).filter(|r| !r.is_empty()) else {
            continue;
        };
        if rel.len() < 2 || rel[0].eq_ignore_ascii_case("FileSystem") {
            continue;
        }
        let key = path_key(rel);
        if let Some(&i) = seen.get(&key) {
            out[i].value = Some(value.clone());
        } else {
            seen.insert(key, out.len());
            out.push(ConfigEntry {
                path: rel.to_vec(),
                value: Some(value.clone()),
            });
        }
    }
    Ok(out)
}

/// Write `entries` into `gameinfo.gi`, changing only those paths. The file
/// as it was is copied to `gameinfo.gi.bak` first, and to `gameinfo.gi.shiv-orig`
/// the first time and again when the file on disk is a [`GameinfoState::Reset`].
/// The new text replaces the file through a temp file, keeping its permissions.
/// A read-only file, a file Shiv can't parse, or an entry it can't write safely
/// fails without touching anything. Applying values the file already has writes
/// nothing to `gameinfo.gi`.
///
/// # Errors
///
/// [`PerfError::ReadOnly`], [`PerfError::NotText`] or [`PerfError::Unparsable`]
/// for a file Shiv cannot safely edit — with nothing touched;
/// [`PerfError::Entry`] when a requested path cannot be written as asked;
/// [`PerfError::Io`] when the backup or replacement fails.
pub fn apply(paths: &GamePaths, entries: &[ConfigEntry]) -> Result<(), PerfError> {
    let _guard = lock_gameinfo();
    if crate::vanilla::is_active(paths) {
        return Err(PerfError::VanillaActive);
    }
    let path = resolve(&paths.gameinfo)?;
    let text = read_text(&path)?;
    let edited = edit(&path, &text, entries)?;
    if edited == text {
        return Ok(());
    }
    if let Some(error) = edit_error(&path) {
        return Err(if error.kind() == io::ErrorKind::PermissionDenied {
            PerfError::ReadOnly(path)
        } else {
            io_err("open", &path)(error)
        });
    }
    let meta = fs::metadata(&path).map_err(io_err("read", &path))?;
    let permissions = meta.permissions();
    backup_gameinfo(paths, &path, &text, &edited, &permissions)
        .map_err(io_err("replace", &path))?;
    write_atomic(&path, edited.as_bytes(), Some(permissions.clone()))?;
    if let Err(err) = store_gameinfo_record(&paths.addons, &edited, &edited) {
        let _ = write_atomic(&path, text.as_bytes(), Some(permissions));
        return Err(err);
    }
    Ok(())
}

/// Restore `gameinfo.gi` from `.shiv-orig` (or `.bak` if `.shiv-orig` is absent),
/// keeping the `Game citadel/addons` mount when `gameinfo.gi` currently mounts addons.
/// Returns `Ok(false)` when neither backup file exists.
///
/// # Errors
///
/// Same error contract as [`apply`].
pub fn restore_original(paths: &GamePaths) -> Result<bool, PerfError> {
    let _guard = lock_gameinfo();
    if crate::vanilla::is_active(paths) {
        return Err(PerfError::VanillaActive);
    }
    let path = resolve(&paths.gameinfo)?;
    let orig = sibling(&path, ORIGINAL_SUFFIX);
    let bak = sibling(&path, BACKUP_SUFFIX);
    let backup = if orig.exists() {
        &orig
    } else if bak.exists() {
        &bak
    } else {
        return Ok(false);
    };
    let text = read_text(&path)?;
    let mut restored = read_text(backup)?;
    let _ = parse_doc(backup, &restored)?;
    let current_mounted =
        crate::health::mounts_addons(&text).map_err(|err| PerfError::Unparsable {
            path: path.clone(),
            reason: err.to_string(),
        })?;
    if current_mounted {
        if let Some(mounted) =
            crate::mount::with_addons_mount(&restored).map_err(|err| PerfError::Unparsable {
                path: backup.clone(),
                reason: err.to_string(),
            })?
        {
            restored = mounted;
        }
        let _ = parse_doc(backup, &restored)?;
    }
    if let Some(error) = edit_error(&path) {
        return Err(if error.kind() == io::ErrorKind::PermissionDenied {
            PerfError::ReadOnly(path)
        } else {
            io_err("open", &path)(error)
        });
    }
    let permissions = fs::metadata(&path)
        .map_err(io_err("read", &path))?
        .permissions();
    crate::fs_util::write_atomic_with_permissions(&bak, text.as_bytes(), Some(permissions.clone()))
        .map_err(io_err("replace", &path))?;
    write_atomic(&path, restored.as_bytes(), Some(permissions.clone()))?;
    if let Err(err) = store_gameinfo_record(&paths.addons, &restored, &restored) {
        let _ = write_atomic(&path, text.as_bytes(), Some(permissions));
        return Err(err);
    }
    Ok(true)
}

/// Write `.shiv-orig` (when absent or when the file on disk is a
/// [`GameinfoState::Reset`]) and rolling `.bak` beside `resolved_path`.
pub(crate) fn backup_gameinfo(
    paths: &GamePaths,
    resolved_path: &Path,
    text: &str,
    edited: &str,
    permissions: &fs::Permissions,
) -> io::Result<()> {
    let original = sibling(resolved_path, ORIGINAL_SUFFIX);
    let written = load_gameinfo_record(&paths.addons).map(|r| r.stamp);
    let state = classify_gameinfo(text, edited, written);
    if !original.exists() || state == GameinfoState::Reset {
        crate::fs_util::write_atomic_with_permissions(
            &original,
            text.as_bytes(),
            Some(permissions.clone()),
        )?;
    }
    crate::fs_util::write_atomic_with_permissions(
        &sibling(resolved_path, BACKUP_SUFFIX),
        text.as_bytes(),
        Some(permissions.clone()),
    )
}

/// Why `path` cannot be replaced the way [`apply`] writes it, or `None` when
/// the replace can proceed. This does not write.
///
/// `FILE_ATTRIBUTE_READONLY` (and a Unix mode with no write bits) makes that
/// replace return access denied, so it is reported and left set.
///
/// On Windows, a `GENERIC_WRITE` open can still fail with
/// `ERROR_SHARING_VIOLATION` when the attribute is clear because another handle
/// (such as Steam or the game) opened the file with
/// `FILE_SHARE_READ | FILE_SHARE_DELETE` and without `FILE_SHARE_WRITE`.
/// In that case, an atomic sibling rename can still succeed if `DELETE` access
/// is allowed and the parent directory accepts new temp files, without touching
/// `path`.
pub(crate) fn edit_error(path: &Path) -> Option<io::Error> {
    let resolved = match crate::fs_util::resolve_file(path) {
        Ok(p) => p,
        Err(error) => return Some(error),
    };
    let meta = match fs::metadata(&resolved) {
        Ok(meta) => meta,
        Err(error) => return Some(error),
    };
    if meta.permissions().readonly() {
        return Some(io::Error::new(io::ErrorKind::PermissionDenied, "read-only"));
    }
    match fs::OpenOptions::new().append(true).open(&resolved) {
        Ok(_) => None,
        Err(error) => sharing_replace_error(&resolved, error),
    }
}

#[cfg(not(windows))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches the Windows sharing-violation probe which returns None when rename can proceed"
)]
fn sharing_replace_error(_path: &Path, error: io::Error) -> Option<io::Error> {
    Some(error)
}

#[cfg(windows)]
fn sharing_replace_error(path: &Path, error: io::Error) -> Option<io::Error> {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;

    if error.raw_os_error() != Some(ERROR_SHARING_VIOLATION) {
        return Some(error);
    }
    if let Err(del_err) = fs::OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(path)
    {
        return Some(del_err);
    }
    crate::fs_util::probe_writable_dir(path).err()
}

pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// Where `apply` keeps `gameinfo.gi` as it was before Shiv changed it.
#[must_use]
pub fn original_backup_path(paths: &GamePaths) -> PathBuf {
    sibling(&paths.gameinfo, ORIGINAL_SUFFIX)
}

/// What [`classify_gameinfo`] says about the file on disk. The names and the
/// order are CompLock's `Gi` (Core.cs): same text, then the recorded write,
/// then whether the addons mount is still there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameinfoState {
    /// [`paths_same`] holds: the file is the expected text, or the same
    /// outside `SearchPaths` and it mounts `citadel/addons`.
    Ok,
    /// The file is still the bytes Shiv recorded, and the expected text has moved.
    Outdated,
    /// Not our bytes, and the addons mount is gone (a game update rewrote the file).
    Reset,
    /// Not our bytes, and the addons mount is still there.
    Edited,
}

/// Size and CRC-32 of a `gameinfo.gi` Shiv wrote. Compared the way CompLock
/// compares `GiSize` and `GiCrc`: UTF-8 length, then the IEEE CRC of those bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameinfoStamp {
    pub size: u64,
    pub crc: u32,
}

/// The recorded write plus the text it was checked against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameinfoRecord {
    pub stamp: GameinfoStamp,
    pub expected: Option<String>,
}

/// [`GameinfoStamp`] of `text` (its UTF-8 bytes).
#[must_use]
pub fn gameinfo_stamp(text: &str) -> GameinfoStamp {
    GameinfoStamp {
        size: text.len() as u64,
        crc: crate::complock::crc32(text.as_bytes()),
    }
}

/// CompLock's `Gi` choice (Core.cs): [`paths_same`] is `Ok`; otherwise a
/// recorded write whose size and CRC match `current` is `Outdated`; otherwise
/// an addons mount is `Edited` and its absence is `Reset`.
#[must_use]
pub fn classify_gameinfo(
    current: &str,
    expected: &str,
    written: Option<GameinfoStamp>,
) -> GameinfoState {
    if paths_same(current, expected) {
        return GameinfoState::Ok;
    }
    let stamp = gameinfo_stamp(current);
    if written.is_some_and(|w| w == stamp) {
        return GameinfoState::Outdated;
    }
    if has_addons_path(current) {
        GameinfoState::Edited
    } else {
        GameinfoState::Reset
    }
}

/// CompLock's `GameinfoPaths.Same`: identical text, or the same bytes outside
/// the `SearchPaths` block while `current` mounts `citadel/addons`.
#[must_use]
pub fn paths_same(current: &str, expected: &str) -> bool {
    if current == expected {
        return true;
    }
    let Some((cs, ce)) = search_block(current) else {
        return false;
    };
    let Some((es, ee)) = search_block(expected) else {
        return false;
    };
    if current[..cs] != expected[..es] || current[ce..] != expected[ee..] {
        return false;
    }
    search_entries(&current[cs..ce])
        .iter()
        .any(|e| e.key == "game" && e.path == "citadel/addons")
}

/// The record from the last [`store_gameinfo_record`], if it is readable.
#[must_use]
pub fn load_gameinfo_record(addons: &Path) -> Option<GameinfoRecord> {
    let bytes = fs::read(record_path(addons)).ok()?;
    let raw: GameinfoRecordFile = serde_json::from_slice(&bytes).ok()?;
    Some(GameinfoRecord {
        stamp: GameinfoStamp {
            size: raw.size,
            crc: raw.crc,
        },
        expected: raw.expected,
    })
}

/// Remember `written` (size and CRC) and the `expected` text it was judged
/// against.
///
/// # Errors
///
/// [`PerfError::Io`] when the record cannot be written.
pub fn store_gameinfo_record(
    addons: &Path,
    written: &str,
    expected: &str,
) -> Result<(), PerfError> {
    let stamp = gameinfo_stamp(written);
    let file = GameinfoRecordFile {
        size: stamp.size,
        crc: stamp.crc,
        expected: Some(expected.to_owned()),
    };
    let path = record_path(addons);
    let bytes = serde_json::to_vec(&file).map_err(|e| PerfError::Io {
        action: "encode",
        path: path.clone(),
        source: io::Error::other(e),
    })?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(io_err("create", dir))?;
    }
    write_atomic(&path, &bytes, None)
}

fn record_path(addons: &Path) -> PathBuf {
    addons.join(".shiv").join(GAMEINFO_RECORD)
}

#[derive(Debug, Serialize, Deserialize)]
struct GameinfoRecordFile {
    size: u64,
    crc: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected: Option<String>,
}

fn has_addons_path(text: &str) -> bool {
    text.split('\n').any(|raw_line| {
        let line = raw_line.trim_start();
        let Some(after_game) = line.strip_prefix("Game") else {
            return false;
        };
        if !after_game.chars().next().is_some_and(char::is_whitespace) {
            return false;
        }
        let rest = after_game.trim_start();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        rest.starts_with("citadel/addons")
    })
}

/// `(body_start, body_end)` of the `SearchPaths` block, the span CompLock's
/// `Find` returns: after the `{` line, up to the line that closes the block.
fn search_block(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut line = 0;
    while line < bytes.len() {
        if let Some(body) = search_open(bytes, line) {
            let end = closing_brace(bytes, body)?;
            return Some((body, end));
        }
        line = next_line(bytes, line)?;
    }
    None
}

fn search_open(bytes: &[u8], line: usize) -> Option<usize> {
    let mut j = line;
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'"') {
        j += 1;
    }
    let key = b"SearchPaths";
    if bytes.get(j..j + key.len()) != Some(key) {
        return None;
    }
    j += key.len();
    if bytes.get(j) == Some(&b'"') {
        j += 1;
    }
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\r') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\n') {
        j += 1;
        while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
            j += 1;
        }
    }
    if bytes.get(j) != Some(&b'{') {
        return None;
    }
    j += 1;
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\r') {
        j += 1;
    }
    if bytes.get(j) != Some(&b'\n') {
        return None;
    }
    Some(j + 1)
}

fn closing_brace(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    if from > 0 && bytes.get(from - 1) != Some(&b'\n') {
        i = next_line(bytes, from)?;
    }
    while i < bytes.len() {
        let mut j = i;
        while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
            j += 1;
        }
        if bytes.get(j) == Some(&b'}') {
            return Some(i);
        }
        i = next_line(bytes, i)?;
    }
    None
}

fn next_line(bytes: &[u8], from: usize) -> Option<usize> {
    let n = bytes[from..].iter().position(|&b| b == b'\n')?;
    let next = from + n + 1;
    (next <= bytes.len()).then_some(next)
}

struct SearchEntry {
    key: String,
    path: String,
}

fn search_entries(body: &str) -> Vec<SearchEntry> {
    let mut pos = 0;
    let mut list = Vec::new();
    while pos < body.len() {
        let stop = body[pos..].find('\n').map_or(body.len(), |n| pos + n + 1);
        let line = &body[pos..stop];
        let code = line.split_once("//").map_or(line, |(code, _)| code);
        let mut toks = code
            .split([' ', '\t', '\r', '\n'])
            .filter(|t| !t.is_empty());
        if let (Some(key), Some(path)) = (toks.next(), toks.next()) {
            list.push(SearchEntry {
                key: key.trim_matches('"').to_lowercase(),
                path: path.trim_matches('"').replace('\\', "/").to_lowercase(),
            });
        }
        if stop == pos {
            break;
        }
        pos = stop;
    }
    list
}

/// Write `contents` to `path` through a unique temp file in the same folder.
pub(crate) fn write_atomic(
    path: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), PerfError> {
    let permissions = permissions.or_else(|| fs::metadata(path).ok().map(|m| m.permissions()));
    crate::fs_util::write_atomic_with_permissions(path, contents, permissions)
        .map_err(io_err("replace", path))
}

/// One line of the text with its own ending.
pub(crate) struct Line<'a> {
    pub(crate) start: usize,
    pub(crate) content: &'a str,
    pub(crate) eol: &'a str,
}

pub(crate) fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for segment in text.split_inclusive('\n') {
        let content = segment
            .strip_suffix('\n')
            .map_or(segment, |s| s.strip_suffix('\r').unwrap_or(s));
        lines.push(Line {
            start,
            content,
            eol: &segment[content.len()..],
        });
        start += segment.len();
    }
    lines
}

fn line_index(lines: &[Line], offset: usize) -> usize {
    lines
        .partition_point(|l| l.start <= offset)
        .saturating_sub(1)
}

fn indent_of(content: &str) -> &str {
    &content[..content.len() - content.trim_start_matches([' ', '\t']).len()]
}

/// The token starting at byte `start`: its end and text without quotes.
/// Same rules as kv-parser with escape sequences off.
fn read_token(content: &str, start: usize) -> Option<(usize, &str)> {
    let rest = content.get(start..)?;
    if let Some(quoted) = rest.strip_prefix('"') {
        let close = quoted.find('"')?;
        return Some((start + close + 2, &quoted[..close]));
    }
    if rest.starts_with(['[', '#', '{', '}']) {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut end = 0;
    while end < bytes.len() {
        match bytes[end] {
            b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'{' | b'}' => break,
            b'/' if matches!(bytes.get(end + 1), Some(b'/' | b'*')) => break,
            _ => end += 1,
        }
    }
    (end > 0).then(|| (start + end, &rest[..end]))
}

/// A `key value` line: the key, and the value token's range within the line.
pub(crate) fn parse_entry_line(content: &str) -> Option<(&str, Range<usize>)> {
    let key_start = indent_of(content).len();
    let (key_end, key) = read_token(content, key_start)?;
    let value_start = key_end + indent_of(&content[key_end..]).len();
    let (value_end, _) = read_token(content, value_start)?;
    let rest = content[value_end..].trim_start_matches([' ', '\t']);
    let alone = rest.is_empty() || rest.starts_with("//") || rest.starts_with('[');
    alone.then_some((key, value_start..value_end))
}

/// Whether `value` reads back as one token without quotes.
fn is_bare_token(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('#')
        && !value.contains("//")
        && !value.contains("/*")
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '{' | '}' | '[' | ']'))
}

fn is_writable_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Strings other code finds anywhere in gameinfo.gi (the addons mount).
fn is_reserved(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("citadel/addons") || lower.contains("searchpaths")
}

/// Whether `value` can be written between quotes without changing how
/// gameinfo.gi parses.
#[must_use]
pub fn is_writable_value(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\' | '{' | '}'))
        && !value.contains("//")
        && !value.contains("/*")
        && !is_reserved(value)
}

/// `line` with the value token at `range` set to `value`, keeping its quoting.
fn with_value(line: &str, range: Range<usize>, value: &str) -> String {
    let original = &line[range.clone()];
    let token = if original.starts_with('"') || !is_bare_token(value) {
        format!("\"{value}\"")
    } else {
        value.to_string()
    };
    format!("{}{token}{}", &line[..range.start], &line[range.end..])
}

fn entry_err(entry: &ConfigEntry, reason: impl Into<String>) -> PerfError {
    PerfError::Entry {
        setting: entry.path.join("/"),
        reason: reason.into(),
    }
}

fn check_entry(entry: &ConfigEntry) -> Result<(), PerfError> {
    if entry.path.len() < 2 {
        return Err(entry_err(entry, "it is not inside a block"));
    }
    if entry.path[0].eq_ignore_ascii_case("FileSystem") {
        return Err(entry_err(entry, "FileSystem is never edited"));
    }
    if !entry.path.iter().all(|k| is_writable_key(k)) || entry.path.iter().any(|k| is_reserved(k)) {
        return Err(entry_err(entry, "it is not a key gameinfo.gi can hold"));
    }
    if entry
        .value
        .as_deref()
        .is_some_and(|v| !is_writable_value(v))
    {
        return Err(entry_err(
            entry,
            "the value has characters gameinfo.gi can't hold",
        ));
    }
    Ok(())
}

/// The edited text, or why it can't be edited safely.
pub(crate) fn edit(path: &Path, text: &str, entries: &[ConfigEntry]) -> Result<String, PerfError> {
    let doc = parse_doc(path, text)?;
    let lines = split_lines(text);
    let fallback_eol = if text.contains("\r\n") { "\r\n" } else { "\n" };

    let mut planned: Vec<&ConfigEntry> = Vec::new();
    for entry in entries {
        check_entry(entry)?;
        match planned.iter_mut().find(|e| path_eq(&e.path, &entry.path)) {
            Some(slot) => *slot = entry,
            None => planned.push(entry),
        }
    }

    let objects: Vec<(&[String], usize, usize)> = doc
        .sites
        .iter()
        .filter_map(|site| match site.kind {
            SourceKind::Object { open, close } => rel(site).map(|r| (r, open, close)),
            SourceKind::Scalar { .. } => None,
        })
        .collect();

    let mut replaced: HashMap<usize, String> = HashMap::new();
    let mut inserted: HashMap<usize, Vec<String>> = HashMap::new();
    for entry in &planned {
        apply_entry_edit(entry, &doc, &lines, &objects, &mut replaced, &mut inserted)?;
    }

    let mut out = String::with_capacity(text.len() + 64 * inserted.len());
    for (i, line) in lines.iter().enumerate() {
        let eol = if line.eol.is_empty() {
            fallback_eol
        } else {
            line.eol
        };
        for new in inserted.get(&i).into_iter().flatten() {
            out.push_str(new);
            out.push_str(eol);
        }
        out.push_str(replaced.get(&i).map_or(line.content, String::as_str));
        out.push_str(line.eol);
    }
    verify(path, &doc, &out, &planned)?;
    Ok(out)
}

fn apply_entry_edit(
    entry: &ConfigEntry,
    doc: &SourceDocument,
    lines: &[Line<'_>],
    objects: &[(&[String], usize, usize)],
    replaced: &mut HashMap<usize, String>,
    inserted: &mut HashMap<usize, Vec<String>>,
) -> Result<(), PerfError> {
    let scalars: Vec<(usize, &Range<usize>)> = doc
        .sites
        .iter()
        .filter_map(|site| match &site.kind {
            SourceKind::Scalar { value_range, .. }
                if rel(site).is_some_and(|r| path_eq(r, &entry.path)) =>
            {
                Some((site.key_start, value_range))
            }
            _ => None,
        })
        .collect();

    if !scalars.is_empty() {
        for (key_start, range) in scalars {
            let i = line_index(lines, key_start);
            let line = &lines[i];
            let local = range.start - line.start..range.end - line.start;
            if parse_entry_line(line.content).map(|(_, r)| r) != Some(local.clone()) {
                return Err(entry_err(entry, "it shares its line with other settings"));
            }
            let new = if let Some(value) = entry.value.as_deref() {
                with_value(line.content, local, value)
            } else {
                let indent = indent_of(line.content);
                format!("{indent}{OFF_TAG}{}", &line.content[indent.len()..])
            };
            replaced.insert(i, new);
        }
        return Ok(());
    }

    let Some(value) = entry.value.as_deref() else {
        return Ok(());
    };
    if objects.iter().any(|(r, ..)| path_eq(r, &entry.path)) {
        return Err(entry_err(
            entry,
            "it is a block in gameinfo.gi, not a value",
        ));
    }
    insert_into_block(entry, value, doc, lines, objects, replaced, inserted)
}

fn insert_into_block(
    entry: &ConfigEntry,
    value: &str,
    doc: &SourceDocument,
    lines: &[Line<'_>],
    objects: &[(&[String], usize, usize)],
    replaced: &mut HashMap<usize, String>,
    inserted: &mut HashMap<usize, Vec<String>>,
) -> Result<(), PerfError> {
    let (parent, key) = entry.path.split_at(entry.path.len() - 1);
    let key = &key[0];
    let Some(&(_, open, close)) = objects.iter().rev().find(|(r, ..)| path_eq(r, parent)) else {
        return Err(entry_err(
            entry,
            format!("gameinfo.gi has no {} block", parent.join("/")),
        ));
    };
    let (open_line, close_line) = (line_index(lines, open), line_index(lines, close));

    let nested: Vec<(usize, usize)> = objects
        .iter()
        .filter(|(r, o, c)| r.len() == parent.len() + 1 && *o > open && *c < close)
        .map(|&(_, o, c)| (o, c))
        .collect();
    let restored = (open_line + 1..close_line).find_map(|i| {
        let line = &lines[i];
        if nested
            .iter()
            .any(|&(o, c)| line.start > o && line.start < c)
        {
            return None;
        }
        let indent = indent_of(line.content);
        let rest = line.content[indent.len()..].strip_prefix(OFF_TAG)?;
        let (k, range) = parse_entry_line(rest)?;
        k.eq_ignore_ascii_case(key)
            .then(|| (i, format!("{indent}{}", with_value(rest, range, value))))
    });
    if let Some((i, new)) = restored {
        replaced.insert(i, new);
        return Ok(());
    }

    let before_close = &lines[close_line].content[..close - lines[close_line].start];
    if open_line == close_line || !before_close.trim().is_empty() {
        return Err(entry_err(
            entry,
            format!("the {} block closes on a shared line", parent.join("/")),
        ));
    }
    let indent = doc
        .sites
        .iter()
        .filter(|s| s.key_start > open && s.key_start < close)
        .find(|s| rel(s).is_some_and(|r| r.len() == parent.len() + 1))
        .map_or_else(
            || format!("{}\t", indent_of(lines[close_line].content)),
            |s| {
                let line = &lines[line_index(lines, s.key_start)];
                indent_of(line.content).to_string()
            },
        );
    inserted
        .entry(close_line)
        .or_default()
        .push(format!("{indent}\"{key}\"\t\t\"{value}\""));
    Ok(())
}

/// The edited text parses, keeps its blocks and every value not planned, and
/// holds exactly the planned values.
fn verify(
    path: &Path,
    before: &SourceDocument,
    text: &str,
    planned: &[&ConfigEntry],
) -> Result<(), PerfError> {
    let failed = |reason: &str| PerfError::Unparsable {
        path: path.to_path_buf(),
        reason: format!("the edit {reason}"),
    };
    let after =
        SourceDocument::parse(text, parse_options()).map_err(|_| failed("would not parse back"))?;
    let planned_keys: HashSet<String> = planned.iter().map(|e| path_key(&e.path)).collect();
    let others = |doc: &SourceDocument| -> Vec<(String, Option<String>)> {
        doc.sites
            .iter()
            .filter(|s| !rel(s).is_some_and(|r| planned_keys.contains(&path_key(r))))
            .map(|s| {
                let value = match &s.kind {
                    SourceKind::Scalar { value, .. } => Some(value.clone()),
                    SourceKind::Object { .. } => None,
                };
                (path_key(&s.path), value)
            })
            .collect()
    };
    if others(before) != others(&after) {
        return Err(failed("would change other settings"));
    }
    for entry in planned {
        let values: Vec<&str> = after
            .sites
            .iter()
            .filter(|s| rel(s).is_some_and(|r| path_eq(r, &entry.path)))
            .filter_map(|s| match &s.kind {
                SourceKind::Scalar { value, .. } => Some(value.as_str()),
                SourceKind::Object { .. } => None,
            })
            .collect();
        let ok = match entry.value.as_deref() {
            Some(v) => !values.is_empty() && values.iter().all(|x| *x == v),
            None => values.is_empty(),
        };
        if !ok {
            return Err(failed(&format!("would not set {}", entry.path.join("/"))));
        }
    }
    Ok(())
}
