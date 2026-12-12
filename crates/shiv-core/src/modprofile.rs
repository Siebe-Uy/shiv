//! Spec-conformant `mp1` v1.1 profile codec, validation, and extension adapters.
//!
//! Reads and writes `.modprofile.json` documents and serverless `mp1:` share
//! codes (`mp1:<base64url(gzip(json))>`) while enforcing size, schema, game
//! identity, path-stem, and thumbnail-URL trust boundaries.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::crosshair::{
    CrosshairConfig, DOT_SIZE_RANGE, GAP_RANGE, OPACITY_RANGE, OUTLINE_BORDER_RANGE,
    OUTLINE_GAP_RANGE, Rgb, SIZE_RANGE,
};
use crate::fs_util::{open_regular_untrusted, write_atomic};
use crate::profiles::ProfileGameinfo;
use crate::timestamp::rfc3339_utc_now;

/// Required `format` value for `mp1` v1.1 documents.
pub const FORMAT: &str = "mod-profile";
/// Current `schemaVersion` emitted by Shiv.
pub const SCHEMA_VERSION: &str = "1.1";
/// Share-code URI-like prefix (`mp1:<base64url>`).
pub const SHARE_PREFIX: &str = "mp1:";
/// Steam App ID for Deadlock.
pub const DEADLOCK_STEAM_APP_ID: u64 = 1_422_450;
/// `GameBanana` game ID for Deadlock.
pub const DEADLOCK_GAMEBANANA_GAME_ID: u64 = 20_948;
/// Maximum inflated JSON bytes accepted from an `mp1:` share code (256 KiB).
pub const MAX_SHARE_CODE_INFLATED_BYTES: usize = 256 * 1024;
/// Maximum `.modprofile.json` file size accepted on disk (4 MiB).
pub const MAX_PROFILE_FILE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum number of `extensions.grimoire.autoexecCommands` entries accepted.
pub const MAX_AUTOEXEC_COMMANDS: usize = 256;
/// Maximum UTF-8 byte length of a single `autoexecCommands` entry.
pub const MAX_AUTOEXEC_CMD_LEN: usize = 512;

const MAX_SHARE_CODE_COMPRESSED_BYTES: usize = 256 * 1024;
const DISCORD_SAFE_SHARE_CODE_LEN: usize = 1950;
const ALLOWED_THUMBNAIL_PREFIX: &str = "https://images.gamebanana.com/";
const MAX_THUMBNAIL_URL_LEN: usize = 2048;

/// Errors returned while parsing, validating, encoding, or reading/writing `mp1` profiles.
#[derive(Debug, thiserror::Error)]
pub enum ModProfileError {
    #[error("invalid share code: expected `{SHARE_PREFIX}<payload>`")]
    InvalidPrefix,
    #[error("mod profile exceeds maximum allowed size")]
    TooLarge,
    #[error("invalid base64 payload in share code")]
    BadBase64,
    #[error("could not compress share code payload: {0}")]
    Compress(String),
    #[error("could not decompress share code payload: {0}")]
    Decompress(String),
    #[error("invalid mod profile JSON: {0}")]
    BadJson(String),
    #[error("unsupported profile format {0:?}: expected {FORMAT:?}")]
    UnsupportedFormat(String),
    #[error("unsupported mod profile schema version {0:?}: expected major version 1")]
    UnsupportedVersion(String),
    #[error("profile targets a different game ({0}), expected Deadlock")]
    WrongGame(String),
    #[error("invalid mod reference: {0}")]
    InvalidModRef(String),
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<ModProfileError>() <= 40);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<ModProfileError>() <= 48);

/// Root `mp1` v1.1 `.modprofile.json` document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModProfileDoc {
    pub format: String,
    pub schema_version: String,
    pub game: GameIdentity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported_by: Option<ToolInfo>,
    pub profile: ProfileMeta,
    #[serde(default)]
    pub mods: Vec<PortableMod>,
    #[serde(default = "empty_object", skip_serializing_if = "is_empty_extensions")]
    pub extensions: Value,
}

impl Default for ModProfileDoc {
    fn default() -> Self {
        Self::new("Default")
    }
}

impl ModProfileDoc {
    /// Construct a new Deadlock `mp1` v1.1 document stamped with Shiv metadata
    /// and the current UTC timestamp.
    #[must_use]
    pub fn new(profile_name: impl Into<String>) -> Self {
        Self {
            format: FORMAT.to_owned(),
            schema_version: SCHEMA_VERSION.to_owned(),
            game: GameIdentity::deadlock(),
            exported_at: Some(rfc3339_utc_now()),
            exported_by: Some(ToolInfo::shiv()),
            profile: ProfileMeta {
                name: profile_name.into(),
                description: None,
                author: None,
            },
            mods: Vec::new(),
            extensions: empty_object(),
        }
    }

    /// Decode `extensions.shiv` if present and valid.
    #[must_use]
    pub fn shiv_extension(&self) -> Option<ShivExtension> {
        let val = self.extensions.as_object()?.get("shiv")?;
        serde_json::from_value(val.clone()).ok()
    }

    /// Set or clear `extensions.shiv` (omitting the key when `ext` is empty).
    ///
    /// # Errors
    ///
    /// Returns [`ModProfileError::BadJson`] if `extensions` is not a JSON object
    /// or serialization fails.
    pub fn set_shiv_extension(&mut self, ext: &ShivExtension) -> Result<(), ModProfileError> {
        let obj = self.ensure_extensions_object()?;
        if ext.is_empty() {
            obj.remove("shiv");
        } else {
            let val =
                serde_json::to_value(ext).map_err(|e| ModProfileError::BadJson(e.to_string()))?;
            obj.insert("shiv".to_owned(), val);
        }
        Ok(())
    }

    /// Decode `extensions.grimoire` if present and valid.
    #[must_use]
    pub fn grimoire_extension(&self) -> Option<GrimoireExtension> {
        let val = self.extensions.as_object()?.get("grimoire")?;
        serde_json::from_value(val.clone()).ok()
    }

    /// Set or clear `extensions.grimoire` (omitting the key when `ext` is empty).
    ///
    /// # Errors
    ///
    /// Returns [`ModProfileError::BadJson`] if `extensions` is not a JSON object
    /// or serialization fails.
    pub fn set_grimoire_extension(
        &mut self,
        ext: &GrimoireExtension,
    ) -> Result<(), ModProfileError> {
        let obj = self.ensure_extensions_object()?;
        if ext.is_empty() {
            obj.remove("grimoire");
        } else {
            let val =
                serde_json::to_value(ext).map_err(|e| ModProfileError::BadJson(e.to_string()))?;
            obj.insert("grimoire".to_owned(), val);
        }
        Ok(())
    }

    fn ensure_extensions_object(&mut self) -> Result<&mut Map<String, Value>, ModProfileError> {
        if self.extensions.is_null() {
            self.extensions = empty_object();
        }
        self.extensions.as_object_mut().ok_or_else(|| {
            ModProfileError::BadJson("extensions field must be a JSON object".to_owned())
        })
    }
}

/// Target game identity in an `mp1` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameIdentity {
    pub steam_app_id: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_banana_game_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl GameIdentity {
    /// Deadlock's canonical `mp1` game identity.
    #[must_use]
    pub fn deadlock() -> Self {
        Self {
            steam_app_id: DEADLOCK_STEAM_APP_ID,
            game_banana_game_id: Some(DEADLOCK_GAMEBANANA_GAME_ID),
            name: Some("Deadlock".to_owned()),
        }
    }
}

/// Tool provenance recorded in `exportedBy`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl ToolInfo {
    /// Shiv's tool identity for exported documents.
    #[must_use]
    pub fn shiv() -> Self {
        Self {
            tool: "shiv".to_owned(),
            version: Some(env!("CARGO_PKG_VERSION").to_owned()),
        }
    }
}

/// Human-facing metadata for a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileMeta {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// One portable mod entry inside `mods`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableMod {
    pub source: String,
    pub mod_ref: ModRef,
    pub enabled: bool,
    pub priority: u32,
    pub hint: Option<ModHint>,
}

impl Serialize for PortableMod {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire<'a> {
            source: &'a str,
            #[serde(rename = "ref")]
            mod_ref: WireRef<'a>,
            enabled: bool,
            priority: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            hint: &'a Option<ModHint>,
        }

        #[derive(Serialize)]
        #[serde(untagged)]
        enum WireRef<'a> {
            GameBanana {
                #[serde(rename = "submissionId")]
                submission_id: u64,
                #[serde(rename = "fileId")]
                file_id: u64,
                #[serde(skip_serializing_if = "Option::is_none")]
                section: &'a Option<String>,
                #[serde(rename = "vpkIndex", skip_serializing_if = "Option::is_none")]
                vpk_index: &'a Option<u32>,
                #[serde(rename = "vpkStem", skip_serializing_if = "Option::is_none")]
                vpk_stem: &'a Option<String>,
            },
            Raw(&'a Value),
        }

        let wire_ref = match &self.mod_ref {
            ModRef::GameBanana {
                submission_id,
                file_id,
                section,
                vpk_index,
                vpk_stem,
            } => WireRef::GameBanana {
                submission_id: *submission_id,
                file_id: *file_id,
                section,
                vpk_index,
                vpk_stem,
            },
            ModRef::Raw(value) => WireRef::Raw(value),
        };

        Wire {
            source: &self.source,
            mod_ref: wire_ref,
            enabled: self.enabled,
            priority: self.priority,
            hint: &self.hint,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PortableMod {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            source: String,
            #[serde(rename = "ref")]
            raw_ref: Value,
            #[serde(default = "default_true")]
            enabled: bool,
            #[serde(default)]
            priority: u32,
            #[serde(default)]
            hint: Option<ModHint>,
        }

        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct GbRef {
            submission_id: u64,
            file_id: u64,
            #[serde(default)]
            section: Option<String>,
            #[serde(default)]
            vpk_index: Option<u32>,
            #[serde(default)]
            vpk_stem: Option<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        let mod_ref = if wire.source.eq_ignore_ascii_case("gamebanana") {
            let gb: GbRef =
                serde_json::from_value(wire.raw_ref).map_err(serde::de::Error::custom)?;
            ModRef::GameBanana {
                submission_id: gb.submission_id,
                file_id: gb.file_id,
                section: gb.section,
                vpk_index: gb.vpk_index,
                vpk_stem: gb.vpk_stem,
            }
        } else {
            ModRef::Raw(wire.raw_ref)
        };

        Ok(Self {
            source: wire.source,
            mod_ref,
            enabled: wire.enabled,
            priority: wire.priority,
            hint: wire.hint,
        })
    }
}

/// Source-specific mod reference inside [`PortableMod`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModRef {
    GameBanana {
        submission_id: u64,
        file_id: u64,
        section: Option<String>,
        vpk_index: Option<u32>,
        vpk_stem: Option<String>,
    },
    Raw(Value),
}

/// Optional display hints attached to a [`PortableMod`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModHint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_label: Option<String>,
}

/// Encoding strategy for [`encode_share_code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodeMode {
    /// Minified JSON preserving all fields and non-local metadata.
    Full,
    /// Strips optional metadata and trims `hint` down to `hint.name` for Discord's 2,000-char limit.
    Compact,
    /// Tries [`EncodeMode::Full`] first and falls back to [`EncodeMode::Compact`] when over 1,950 chars.
    PortableShare,
}

/// Shiv's typed `extensions.shiv` payload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShivExtension {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gameinfo: Option<ProfileGameinfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complock: Option<Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub integrity: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_sources: Vec<CustomSourceRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<LocalProfileState>,
}

impl ShivExtension {
    /// True when no Shiv extension fields are populated.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.gameinfo.is_none()
            && self.complock.is_none()
            && self.integrity.is_empty()
            && self.custom_sources.is_empty()
            && self.local.is_none()
    }
}

/// Portable reference to a mod from a custom `dmm-source` registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomSourceRef {
    pub source_id: String,
    pub listing_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub descriptor_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub priority: u32,
}

/// Local-only Vault and sidecar state stored under `extensions.shiv.local`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalProfileState {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<String>,
    #[serde(default)]
    pub mods: Vec<LocalModRecord>,
}

/// Local record of one installed mod and its Vault blobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalModRecord {
    pub mod_id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nsfw: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unverified: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_locked: Option<bool>,
    #[serde(default)]
    pub blobs: Vec<LocalBlobRef>,
}

/// Content-addressed Vault reference for one VPK directory file and its chunks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalBlobRef {
    pub dir_blob: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunk_blobs: Vec<String>,
    pub pak_number: u32,
    #[serde(default = "default_shard")]
    pub shard: u32,
    #[serde(default)]
    pub size_bytes: u64,
}

/// Grimoire's `extensions.grimoire` payload.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrimoireExtension {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crosshair: Option<GrimoireCrosshair>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub autoexec_commands: Vec<String>,
}

impl GrimoireExtension {
    /// True when neither a crosshair nor any autoexec command is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.crosshair.is_none() && self.autoexec_commands.is_empty()
    }
}

/// Grimoire crosshair definition embedded in `extensions.grimoire.crosshair`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GrimoireCrosshair {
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

impl Default for GrimoireCrosshair {
    fn default() -> Self {
        Self::from(&CrosshairConfig::default())
    }
}

impl GrimoireCrosshair {
    /// Convert from Shiv's [`CrosshairConfig`].
    #[must_use]
    pub fn from_crosshair_config(cfg: &CrosshairConfig) -> Self {
        Self::from(cfg)
    }

    /// Convert to Shiv's [`CrosshairConfig`], clamping all floats into valid
    /// Deadlock convar ranges and replacing non-finite numbers with defaults.
    #[must_use]
    pub fn to_crosshair_config(&self) -> CrosshairConfig {
        CrosshairConfig::from(self)
    }
}

impl From<&CrosshairConfig> for GrimoireCrosshair {
    fn from(c: &CrosshairConfig) -> Self {
        Self {
            color: c.color,
            outline_color: c.outline_color,
            gap: c.gap,
            pip_gap_static: c.pip_gap_static,
            width: c.width,
            height: c.height,
            pip_opacity: c.pip_opacity,
            pip_outline_border: c.pip_outline_border,
            pip_outline_gap: c.pip_outline_gap,
            pip_outline_opacity: c.pip_outline_opacity,
            dot_size: c.dot_size,
            dot_opacity: c.dot_opacity,
            dot_outline_border: c.dot_outline_border,
            dot_outline_gap: c.dot_outline_gap,
            dot_outline_opacity: c.dot_outline_opacity,
            disable_hero_specific_crosshairs: c.disable_hero_specific_crosshairs,
        }
    }
}

impl From<CrosshairConfig> for GrimoireCrosshair {
    fn from(c: CrosshairConfig) -> Self {
        Self::from(&c)
    }
}

impl From<&GrimoireCrosshair> for CrosshairConfig {
    fn from(g: &GrimoireCrosshair) -> Self {
        let d = Self::default();
        Self {
            color: g.color,
            outline_color: g.outline_color,
            gap: clamp_finite(g.gap, GAP_RANGE, d.gap),
            pip_gap_static: g.pip_gap_static,
            width: clamp_finite(g.width, SIZE_RANGE, d.width),
            height: clamp_finite(g.height, SIZE_RANGE, d.height),
            pip_opacity: clamp_finite(g.pip_opacity, OPACITY_RANGE, d.pip_opacity),
            pip_outline_border: clamp_finite(
                g.pip_outline_border,
                OUTLINE_BORDER_RANGE,
                d.pip_outline_border,
            ),
            pip_outline_gap: clamp_finite(g.pip_outline_gap, OUTLINE_GAP_RANGE, d.pip_outline_gap),
            pip_outline_opacity: clamp_finite(
                g.pip_outline_opacity,
                OPACITY_RANGE,
                d.pip_outline_opacity,
            ),
            dot_size: clamp_finite(g.dot_size, DOT_SIZE_RANGE, d.dot_size),
            dot_opacity: clamp_finite(g.dot_opacity, OPACITY_RANGE, d.dot_opacity),
            dot_outline_border: clamp_finite(
                g.dot_outline_border,
                OUTLINE_BORDER_RANGE,
                d.dot_outline_border,
            ),
            dot_outline_gap: clamp_finite(g.dot_outline_gap, OUTLINE_GAP_RANGE, d.dot_outline_gap),
            dot_outline_opacity: clamp_finite(
                g.dot_outline_opacity,
                OPACITY_RANGE,
                d.dot_outline_opacity,
            ),
            disable_hero_specific_crosshairs: g.disable_hero_specific_crosshairs,
        }
    }
}

impl From<GrimoireCrosshair> for CrosshairConfig {
    fn from(g: GrimoireCrosshair) -> Self {
        Self::from(&g)
    }
}

/// Parse and validate a raw `mp1` v1.1 JSON document.
///
/// Enforces [`MAX_PROFILE_FILE_BYTES`], `format == "mod-profile"`, major version
/// `1`, Deadlock `steamAppId` / `gameBananaGameId`, safe `vpkStem` values, and
/// strips any `hint.thumbnailUrl` not rooted at `https://images.gamebanana.com/`.
///
/// # Errors
///
/// Returns [`ModProfileError`] when the input exceeds size caps, is malformed
/// JSON, targets another format/version/game, or contains an invalid mod ref.
pub fn parse_json(bytes: &[u8]) -> Result<ModProfileDoc, ModProfileError> {
    if bytes.len() > MAX_PROFILE_FILE_BYTES {
        return Err(ModProfileError::TooLarge);
    }
    let mut doc: ModProfileDoc =
        serde_json::from_slice(bytes).map_err(|e| ModProfileError::BadJson(e.to_string()))?;
    validate_and_sanitize(&mut doc)?;
    Ok(doc)
}

/// Decode and validate a serverless `mp1:<base64url(gzip(json))>` share code.
///
/// Caps decoded base64 at 256 KiB and inflated JSON at
/// [`MAX_SHARE_CODE_INFLATED_BYTES`] before JSON parsing to block gzip bombs.
///
/// # Errors
///
/// Returns [`ModProfileError`] if the prefix, base64 payload, gzip stream,
/// byte caps, or resulting `mp1` v1.1 document are invalid.
pub fn decode_share_code(code: &str) -> Result<ModProfileDoc, ModProfileError> {
    let trimmed = code.trim();
    let payload = trimmed
        .get(..SHARE_PREFIX.len())
        .filter(|p| p.eq_ignore_ascii_case(SHARE_PREFIX))
        .map(|_| trimmed[SHARE_PREFIX.len()..].trim())
        .ok_or(ModProfileError::InvalidPrefix)?;
    if payload.is_empty() {
        return Err(ModProfileError::InvalidPrefix);
    }
    if payload.len() > MAX_SHARE_CODE_COMPRESSED_BYTES * 2 {
        return Err(ModProfileError::TooLarge);
    }

    let compressed = decode_base64(payload)?;
    if compressed.len() > MAX_SHARE_CODE_COMPRESSED_BYTES {
        return Err(ModProfileError::TooLarge);
    }

    let mut inflated = Vec::new();
    let limit = u64::try_from(MAX_SHARE_CODE_INFLATED_BYTES).unwrap_or(u64::MAX);
    GzDecoder::new(compressed.as_slice())
        .take(limit + 1)
        .read_to_end(&mut inflated)
        .map_err(|e| ModProfileError::Decompress(e.to_string()))?;
    if inflated.len() > MAX_SHARE_CODE_INFLATED_BYTES {
        return Err(ModProfileError::TooLarge);
    }

    parse_json(&inflated)
}

/// Encode a validated [`ModProfileDoc`] as an `mp1:` share code.
///
/// Uses best-level gzip and unpadded URL-safe base64 (RFC 4648 §5).
///
/// # Errors
///
/// Returns [`ModProfileError`] if `doc` fails validation or exceeds the share
/// code byte caps even after compaction.
pub fn encode_share_code(doc: &ModProfileDoc, mode: EncodeMode) -> Result<String, ModProfileError> {
    let mut clean = doc.clone();
    validate_and_sanitize(&mut clean)?;

    match mode {
        EncodeMode::Full => encode_prepared(&clean),
        EncodeMode::Compact => encode_prepared(&compact_doc(&clean)),
        EncodeMode::PortableShare => match encode_prepared(&clean) {
            Ok(code) if code.len() <= DISCORD_SAFE_SHARE_CODE_LEN => Ok(code),
            Ok(_) | Err(ModProfileError::TooLarge) => encode_prepared(&compact_doc(&clean)),
            Err(err) => Err(err),
        },
    }
}

/// Read and validate an untrusted `.modprofile.json` file from disk.
///
/// Opens `path` via [`open_regular_untrusted`] (refusing symlinks and special
/// files) and enforces [`MAX_PROFILE_FILE_BYTES`].
///
/// # Errors
///
/// Returns [`ModProfileError::Io`] on open/read failure or the validation errors
/// of [`parse_json`].
pub fn read_file(path: &Path) -> Result<ModProfileDoc, ModProfileError> {
    let file = open_regular_untrusted(path).map_err(|source| ModProfileError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut bytes = Vec::new();
    let limit = u64::try_from(MAX_PROFILE_FILE_BYTES).unwrap_or(u64::MAX);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| ModProfileError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    parse_json(&bytes)
}

/// Validate and atomically write `doc` as pretty-printed JSON to `path`.
///
/// # Errors
///
/// Returns [`ModProfileError`] if `doc` fails validation, exceeds
/// [`MAX_PROFILE_FILE_BYTES`], or cannot be written atomically.
pub fn write_file(path: &Path, doc: &ModProfileDoc) -> Result<(), ModProfileError> {
    let mut clean = doc.clone();
    validate_and_sanitize(&mut clean)?;

    let bytes =
        serde_json::to_vec_pretty(&clean).map_err(|e| ModProfileError::BadJson(e.to_string()))?;
    if bytes.len() > MAX_PROFILE_FILE_BYTES {
        return Err(ModProfileError::TooLarge);
    }

    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        fs::create_dir_all(dir).map_err(|source| ModProfileError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
    }
    write_atomic(path, &bytes).map_err(|source| ModProfileError::Io {
        path: path.to_path_buf(),
        source,
    })
}

/// Return a portable clone of `doc` with `extensions.shiv.local` stripped and
/// optional `gameinfo` / `crosshair` sections included only when requested.
#[must_use]
pub fn strip_local_for_export(
    doc: &ModProfileDoc,
    include_gameinfo: bool,
    include_crosshair: bool,
) -> ModProfileDoc {
    let mut out = doc.clone();
    if let Some(obj) = out.extensions.as_object_mut() {
        strip_key_from_object(obj, "shiv", "local");
        if !include_gameinfo {
            strip_key_from_object(obj, "shiv", "gameinfo");
        }
        if !include_crosshair {
            strip_key_from_object(obj, "grimoire", "crosshair");
        }
    }
    for m in &mut out.mods {
        sanitize_mod_hint(m);
    }
    out
}

fn encode_prepared(doc: &ModProfileDoc) -> Result<String, ModProfileError> {
    let json = serde_json::to_vec(doc).map_err(|e| ModProfileError::BadJson(e.to_string()))?;
    if json.len() > MAX_SHARE_CODE_INFLATED_BYTES {
        return Err(ModProfileError::TooLarge);
    }

    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(&json)
        .map_err(|e| ModProfileError::Compress(e.to_string()))?;
    let compressed = encoder
        .finish()
        .map_err(|e| ModProfileError::Compress(e.to_string()))?;
    if compressed.len() > MAX_SHARE_CODE_COMPRESSED_BYTES {
        return Err(ModProfileError::TooLarge);
    }

    let mut out = String::with_capacity(SHARE_PREFIX.len() + (compressed.len() * 4).div_ceil(3));
    out.push_str(SHARE_PREFIX);
    encode_base64url_nopad_into(&compressed, &mut out);
    Ok(out)
}

fn compact_doc(doc: &ModProfileDoc) -> ModProfileDoc {
    let mut compact = ModProfileDoc {
        format: doc.format.clone(),
        schema_version: doc.schema_version.clone(),
        game: GameIdentity {
            steam_app_id: doc.game.steam_app_id,
            game_banana_game_id: doc.game.game_banana_game_id,
            name: None,
        },
        exported_at: None,
        exported_by: None,
        profile: ProfileMeta {
            name: doc.profile.name.clone(),
            description: None,
            author: None,
        },
        mods: doc
            .mods
            .iter()
            .map(|m| {
                let hint = m.hint.as_ref().and_then(|h| {
                    h.name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|name| ModHint {
                            name: Some(name.to_owned()),
                            ..ModHint::default()
                        })
                });
                PortableMod {
                    source: m.source.clone(),
                    mod_ref: m.mod_ref.clone(),
                    enabled: m.enabled,
                    priority: m.priority,
                    hint,
                }
            })
            .collect(),
        extensions: doc.extensions.clone(),
    };

    if let Some(obj) = compact.extensions.as_object_mut() {
        strip_key_from_object(obj, "shiv", "local");
    }
    compact
}

fn strip_key_from_object(root: &mut Map<String, Value>, namespace: &str, key: &str) {
    let empty = match root.get_mut(namespace).and_then(Value::as_object_mut) {
        Some(ns) => {
            ns.remove(key);
            ns.is_empty()
        }
        None => false,
    };
    if empty {
        root.remove(namespace);
    }
}

fn validate_and_sanitize(doc: &mut ModProfileDoc) -> Result<(), ModProfileError> {
    if doc.format != FORMAT {
        return Err(ModProfileError::UnsupportedFormat(doc.format.clone()));
    }
    if !is_supported_schema_version(&doc.schema_version) {
        return Err(ModProfileError::UnsupportedVersion(
            doc.schema_version.clone(),
        ));
    }
    if doc.game.steam_app_id != DEADLOCK_STEAM_APP_ID {
        return Err(ModProfileError::WrongGame(format!(
            "steamAppId {}",
            doc.game.steam_app_id
        )));
    }
    if let Some(gb_id) = doc.game.game_banana_game_id
        && gb_id != DEADLOCK_GAMEBANANA_GAME_ID
    {
        return Err(ModProfileError::WrongGame(format!(
            "gameBananaGameId {gb_id}"
        )));
    }
    if doc.extensions.is_null() {
        doc.extensions = empty_object();
    } else if !doc.extensions.is_object() {
        return Err(ModProfileError::BadJson(
            "extensions field must be a JSON object".to_owned(),
        ));
    }
    validate_grimoire_autoexec(&doc.extensions)?;

    for m in &mut doc.mods {
        validate_mod_entry(m)?;
        sanitize_mod_hint(m);
    }
    Ok(())
}

fn validate_grimoire_autoexec(extensions: &Value) -> Result<(), ModProfileError> {
    let Some(cmds_val) = extensions
        .as_object()
        .and_then(|obj| obj.get("grimoire"))
        .and_then(|grim| grim.get("autoexecCommands"))
    else {
        return Ok(());
    };
    let Some(cmds) = cmds_val.as_array() else {
        return Err(ModProfileError::BadJson(
            "extensions.grimoire.autoexecCommands must be an array".to_owned(),
        ));
    };
    if cmds.len() > MAX_AUTOEXEC_COMMANDS {
        return Err(ModProfileError::TooLarge);
    }
    for entry in cmds {
        let Some(cmd) = entry.as_str() else {
            return Err(ModProfileError::BadJson(
                "autoexecCommands entries must be strings".to_owned(),
            ));
        };
        if cmd.len() > MAX_AUTOEXEC_CMD_LEN {
            return Err(ModProfileError::TooLarge);
        }
        if cmd.chars().any(char::is_control) {
            return Err(ModProfileError::BadJson(
                "autoexecCommands entries must not contain control characters".to_owned(),
            ));
        }
    }
    Ok(())
}

fn is_supported_schema_version(version: &str) -> bool {
    let mut parts = version.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    if major != "1" {
        return false;
    }
    match (parts.next(), parts.next()) {
        (None, _) => true,
        (Some(minor), None) => !minor.is_empty() && minor.bytes().all(|b| b.is_ascii_digit()),
        (Some(_), Some(_)) => false,
    }
}

fn validate_mod_entry(m: &PortableMod) -> Result<(), ModProfileError> {
    if m.source.trim().is_empty() || m.source.chars().any(char::is_control) {
        return Err(ModProfileError::InvalidModRef(
            "mod source must be non-empty without control characters".to_owned(),
        ));
    }
    if let ModRef::GameBanana {
        section, vpk_stem, ..
    } = &m.mod_ref
    {
        if let Some(sec) = section
            && sec.chars().any(char::is_control)
        {
            return Err(ModProfileError::InvalidModRef(
                "section contains control characters".to_owned(),
            ));
        }
        if let Some(stem) = vpk_stem
            && !is_safe_vpk_stem(stem)
        {
            return Err(ModProfileError::InvalidModRef(format!(
                "unsafe vpkStem {stem:?}"
            )));
        }
    }
    Ok(())
}

fn is_safe_vpk_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem != "."
        && !stem.contains("..")
        && !stem.contains(['/', '\\', '\0'])
        && !stem.chars().any(char::is_control)
}

fn sanitize_mod_hint(m: &mut PortableMod) {
    if let Some(hint) = &mut m.hint
        && let Some(url) = &hint.thumbnail_url
        && !is_allowed_thumbnail_url(url)
    {
        hint.thumbnail_url = None;
    }
}

fn is_allowed_thumbnail_url(url: &str) -> bool {
    url.len() <= MAX_THUMBNAIL_URL_LEN
        && url.len() > ALLOWED_THUMBNAIL_PREFIX.len()
        && url.starts_with(ALLOWED_THUMBNAIL_PREFIX)
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn clamp_finite(value: f32, (min, max): (f32, f32), fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

const fn default_true() -> bool {
    true
}

const fn default_shard() -> u32 {
    1
}

fn empty_object() -> Value {
    Value::Object(Map::new())
}

fn is_empty_extensions(val: &Value) -> bool {
    val.is_null() || val.as_object().is_some_and(Map::is_empty)
}

fn encode_base64url_nopad_into(bytes: &[u8], out: &mut String) {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(*chunk.get(1).unwrap_or(&0));
        let b2 = u32::from(*chunk.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((n >> 18) & 63) as usize] as char);
        out.push(TBL[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TBL[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TBL[(n & 63) as usize] as char);
        }
    }
}

fn decode_base64(input: &str) -> Result<Vec<u8>, ModProfileError> {
    let mut clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut pad_count = 0usize;
    while clean.last() == Some(&b'=') {
        clean.pop();
        pad_count += 1;
    }
    if pad_count > 2 || clean.len() % 4 == 1 || clean.contains(&b'=') {
        return Err(ModProfileError::BadBase64);
    }

    let mut out = Vec::with_capacity((clean.len() * 3) / 4);
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for b in clean {
        let val = match b {
            b'A'..=b'Z' => u32::from(b - b'A'),
            b'a'..=b'z' => u32::from(b - b'a' + 26),
            b'0'..=b'9' => u32::from(b - b'0' + 52),
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err(ModProfileError::BadBase64),
        };
        acc = (acc << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).unwrap_or(0));
        }
    }
    Ok(out)
}
