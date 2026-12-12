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

mod catalog;
mod edit;
mod gameinfo;

pub(crate) use catalog::path_key;
pub use catalog::{Catalog, CatalogCache, values_equal};
pub use edit::is_writable_value;
pub(crate) use edit::{edit, parse_entry_line, split_lines, write_atomic};
pub use gameinfo::{
    GameinfoRecord, GameinfoStamp, GameinfoState, apply, classify_gameinfo, gameinfo_stamp,
    load_gameinfo_record, original_backup_path, paths_same, read_current, restore_original,
    store_gameinfo_record,
};
pub(crate) use gameinfo::{
    backup_gameinfo, edit_error, lock_gameinfo, parse_doc, parse_options,
    preserve_live_search_paths, read_text, rel, resolve, sibling,
};

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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

pub use crate::perf_snapshot::{
    apply_from_original, check_apply_from_original, diff_from_original,
};

#[derive(Debug)]
pub struct PerfUnparsable {
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug)]
pub struct PerfEntryError {
    pub setting: String,
    pub reason: String,
}

#[derive(Debug)]
pub struct PerfIoError {
    pub action: &'static str,
    pub path: PathBuf,
    pub source: io::Error,
}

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
    #[error("{} could not be read as a game config ({}), so Shiv left it unchanged", .0.path.display(), .0.reason)]
    Unparsable(Box<PerfUnparsable>),
    #[error("{} can't be changed: {}", .0.setting, .0.reason)]
    Entry(Box<PerfEntryError>),
    #[error("could not {} {}: {}", .0.action, .0.path.display(), .0.source)]
    Io(Box<PerfIoError>),
}

impl PerfError {
    #[cold]
    #[inline(never)]
    pub(crate) fn unparsable(path: &Path, reason: String) -> Self {
        Self::Unparsable(Box::new(PerfUnparsable {
            path: path.to_path_buf(),
            reason,
        }))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn entry(setting: String, reason: impl Into<String>) -> Self {
        Self::Entry(Box::new(PerfEntryError {
            setting,
            reason: reason.into(),
        }))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io(Box::new(PerfIoError {
            action,
            path: path.to_path_buf(),
            source,
        }))
    }
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<PerfError>() <= 32);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<PerfError>() <= 40);

pub(crate) fn io_err(action: &'static str, path: &Path) -> impl FnOnce(io::Error) -> PerfError {
    let path = path.to_path_buf();
    move |source| PerfError::io(action, &path, source)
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
