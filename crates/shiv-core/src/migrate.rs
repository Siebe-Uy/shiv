//! Cross-manager migration helpers: Grimoire `mp1:` share codes,
//! `.modprofile` files, and local DMM / Grimoire installation discovery.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use serde_json::Value;

use crate::modprofile::{
    self, ModProfileDoc, ModProfileError, ModRef, decode_share_code, parse_json, read_file,
};

/// Maximum compressed payload accepted from an `mp1:` share string (512 KiB).
const MAX_MP1_COMPRESSED_BYTES: usize = 512 * 1024;
/// Maximum decompressed JSON bytes accepted from `mp1:` / `.modprofile` (2 MiB).
const MAX_MP1_JSON_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("invalid share code: expected `mp1:<payload>`")]
    InvalidPrefix,
    #[error("share code exceeds maximum allowed size")]
    TooLarge,
    #[error("invalid base64 payload in share code")]
    BadBase64,
    #[error("could not decompress share code payload: {0}")]
    Decompress(String),
    #[error("invalid profile JSON: {0}")]
    BadJson(String),
    #[error("no mods found in shared profile")]
    EmptyProfile,
    #[error("io error reading {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<MigrateError>() <= 40);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<MigrateError>() <= 48);

/// One mod entry parsed from a Grimoire `mp1:` share code or `.modprofile` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp1Mod {
    pub remote_id: String,
    pub name: Option<String>,
    pub is_audio: bool,
    pub enabled: bool,
    pub file_id: Option<u64>,
    pub vpk_index: Option<u32>,
    pub vpk_stem: Option<String>,
    pub priority: Option<u32>,
}

/// Decoded shared profile from a Grimoire `mp1:` string or `.modprofile` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mp1Profile {
    pub name: Option<String>,
    pub mods: Vec<Mp1Mod>,
}

/// Supported external Deadlock mod managers discovered on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManagerKind {
    Dmm,
    Grimoire,
}

/// An external mod manager installation detected on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedManager {
    pub kind: ManagerKind,
    pub name: &'static str,
    pub root: PathBuf,
    pub bundle_paths: Vec<PathBuf>,
    pub modprofile_paths: Vec<PathBuf>,
    pub mod_count: usize,
}

/// Decode and validate a Grimoire `mp1:` share code as a full [`ModProfileDoc`].
///
/// # Errors
///
/// Returns [`MigrateError`] if the prefix, Base64 encoding, decompression cap,
/// or `mp1` v1.1 schema validation fails.
pub fn decode_mp1_document(code: &str) -> Result<ModProfileDoc, MigrateError> {
    decode_share_code(code).map_err(map_modprofile_err)
}

/// Read and validate a `.modprofile.json` or `mp1:`-encoded `.modprofile` file
/// as a full [`ModProfileDoc`].
///
/// # Errors
///
/// Returns [`MigrateError::Io`] on read failure or [`MigrateError`] if size
/// caps or `mp1` v1.1 schema validation fail.
pub fn read_modprofile_document(path: &Path) -> Result<ModProfileDoc, MigrateError> {
    match read_file(path) {
        Ok(doc) => Ok(doc),
        Err(ModProfileError::BadJson(json_err)) => {
            let bytes = read_untrusted_bounded(path, modprofile::MAX_PROFILE_FILE_BYTES)?;
            if let Some(trimmed) = trimmed_mp1_text(&bytes) {
                return decode_mp1_document(&trimmed);
            }
            Err(MigrateError::BadJson(json_err))
        }
        Err(err) => Err(map_modprofile_err(err)),
    }
}

/// Decode a Grimoire `mp1:<base64-deflate-json>` profile share code.
///
/// Prefers `mp1` v1.1 validation via [`crate::modprofile`], falling back to
/// legacy loose JSON formats only when `format` is absent. Supports standard
/// and URL-safe Base64 (with or without `=` padding), gzip, zlib, raw DEFLATE
/// streams, and an uncompressed JSON fallback, capped strictly to block
/// decompression bombs.
///
/// # Errors
///
/// Returns [`MigrateError`] if the prefix, Base64 encoding, decompression cap,
/// or profile schema is invalid or yields zero mods.
pub fn decode_mp1_code(code: &str) -> Result<Mp1Profile, MigrateError> {
    match decode_share_code(code) {
        Ok(doc) => mp1_profile_from_doc(doc),
        Err(
            err @ (ModProfileError::InvalidPrefix
            | ModProfileError::BadBase64
            | ModProfileError::UnsupportedFormat(_)
            | ModProfileError::UnsupportedVersion(_)
            | ModProfileError::WrongGame(_)
            | ModProfileError::InvalidModRef(_)),
        ) => Err(map_modprofile_err(err)),
        Err(ModProfileError::TooLarge) => Err(MigrateError::TooLarge),
        Err(
            ModProfileError::Compress(_)
            | ModProfileError::Decompress(_)
            | ModProfileError::BadJson(_)
            | ModProfileError::Io { .. },
        ) => {
            let json_bytes = extract_mp1_json_bytes(code)?;
            parse_mp1_json(&json_bytes)
        }
    }
}

fn extract_mp1_json_bytes(code: &str) -> Result<Vec<u8>, MigrateError> {
    let trimmed = code.trim();
    let payload = trimmed
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("mp1:"))
        .map(|_| trimmed[4..].trim())
        .ok_or(MigrateError::InvalidPrefix)?;
    if payload.is_empty() {
        return Err(MigrateError::InvalidPrefix);
    }
    if payload.len() > MAX_MP1_COMPRESSED_BYTES * 2 {
        return Err(MigrateError::TooLarge);
    }

    let raw = decode_base64(payload)?;
    if raw.len() > MAX_MP1_COMPRESSED_BYTES {
        return Err(MigrateError::TooLarge);
    }

    if raw.first() == Some(&b'{') || raw.first() == Some(&b'[') {
        Ok(raw)
    } else {
        decompress_bounded(&raw)
    }
}

/// Read a Grimoire `.modprofile` or `.modprofile.json` file containing either
/// raw JSON or an `mp1:` code.
///
/// # Errors
///
/// Returns [`MigrateError::Io`] on read failure or the validation errors of
/// [`decode_mp1_code`].
pub fn read_modprofile_file(path: &Path) -> Result<Mp1Profile, MigrateError> {
    let bytes = read_untrusted_bounded(path, modprofile::MAX_PROFILE_FILE_BYTES)?;
    if let Some(trimmed) = trimmed_mp1_text(&bytes) {
        return decode_mp1_code(&trimmed);
    }
    let val: Value =
        serde_json::from_slice(&bytes).map_err(|e| MigrateError::BadJson(e.to_string()))?;
    if val.get("format").is_some() {
        let doc = parse_json(&bytes).map_err(map_modprofile_err)?;
        return mp1_profile_from_doc(doc);
    }
    if bytes.len() > MAX_MP1_JSON_BYTES {
        return Err(MigrateError::TooLarge);
    }
    parse_legacy_mp1_json(&val)
}

fn read_untrusted_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, MigrateError> {
    let file = crate::fs_util::open_regular_untrusted(path).map_err(|source| MigrateError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut bytes = Vec::new();
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| MigrateError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    if bytes.len() > max_bytes {
        return Err(MigrateError::TooLarge);
    }
    Ok(bytes)
}

fn trimmed_mp1_text(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let trimmed = text.trim();
    trimmed
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("mp1:"))
        .then(|| trimmed.to_owned())
}

#[cold]
#[inline(never)]
fn map_modprofile_err(err: ModProfileError) -> MigrateError {
    match err {
        ModProfileError::InvalidPrefix => MigrateError::InvalidPrefix,
        ModProfileError::TooLarge => MigrateError::TooLarge,
        ModProfileError::BadBase64 => MigrateError::BadBase64,
        ModProfileError::Compress(msg) | ModProfileError::Decompress(msg) => {
            MigrateError::Decompress(msg)
        }
        ModProfileError::BadJson(msg) => MigrateError::BadJson(msg),
        other @ (ModProfileError::UnsupportedFormat(_)
        | ModProfileError::UnsupportedVersion(_)
        | ModProfileError::WrongGame(_)
        | ModProfileError::InvalidModRef(_)) => MigrateError::BadJson(other.to_string()),
        ModProfileError::Io { path, source } => MigrateError::Io { path, source },
    }
}

/// Scan standard OS application directories for existing Deadlock Mod Manager
/// or Grimoire installations and any exported Interchange bundles or
/// `.modprofile` files inside them.
#[must_use]
pub fn detect_managers() -> Vec<DetectedManager> {
    let candidates = standard_manager_roots();
    detect_managers_in(&candidates)
}

/// Scan the provided `(kind, root)` candidate folders.
#[must_use]
pub fn detect_managers_in(candidates: &[(ManagerKind, PathBuf)]) -> Vec<DetectedManager> {
    let mut seen_roots = BTreeSet::new();
    let mut out = Vec::new();

    for (kind, root) in candidates {
        let Ok(meta) = fs::symlink_metadata(root) else {
            continue;
        };
        if crate::fs_util::is_dir_link(&meta) || !meta.is_dir() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(root) else {
            continue;
        };
        if !seen_roots.insert(canonical) {
            continue;
        }

        let mut bundle_paths = Vec::new();
        let mut modprofile_paths = Vec::new();
        let mut mod_count = 0usize;
        scan_dir_shallow(
            root,
            0,
            &mut bundle_paths,
            &mut modprofile_paths,
            &mut mod_count,
        );
        bundle_paths.sort();
        bundle_paths.dedup();
        modprofile_paths.sort();
        modprofile_paths.dedup();

        if !bundle_paths.is_empty() || !modprofile_paths.is_empty() || mod_count > 0 {
            out.push(DetectedManager {
                kind: *kind,
                name: match kind {
                    ManagerKind::Dmm => "Deadlock Mod Manager",
                    ManagerKind::Grimoire => "Grimoire",
                },
                root: root.clone(),
                bundle_paths,
                modprofile_paths,
                mod_count,
            });
        }
    }

    out
}

fn scan_dir_shallow(
    dir: &Path,
    depth: usize,
    bundles: &mut Vec<PathBuf>,
    modprofiles: &mut Vec<PathBuf>,
    mod_count: &mut usize,
) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if crate::fs_util::is_dir_link(&meta) {
            continue;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if meta.is_file() {
            if name_str == crate::interchange::MANIFEST {
                bundles.push(dir.to_path_buf());
            } else if is_modprofile_filename(&name_str) {
                modprofiles.push(path);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("vpk"))
            {
                *mod_count += 1;
            }
        } else if meta.is_dir() && depth < 2 {
            scan_dir_shallow(&path, depth + 1, bundles, modprofiles, mod_count);
        }
    }
}

fn is_modprofile_filename(name: &str) -> bool {
    has_non_empty_suffix_ascii_ci(name, ".modprofile")
        || has_non_empty_suffix_ascii_ci(name, ".modprofile.json")
}

fn has_non_empty_suffix_ascii_ci(haystack: &str, suffix: &str) -> bool {
    haystack
        .len()
        .checked_sub(suffix.len())
        .filter(|&start| start > 0)
        .and_then(|start| haystack.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

fn standard_manager_roots() -> Vec<(ManagerKind, PathBuf)> {
    let mut base_dirs = Vec::new();
    if let Some(cfg) = crate::platform::config_dir() {
        base_dirs.push(cfg);
    }
    if let Some(cache) = crate::platform::cache_dir() {
        base_dirs.push(cache);
    }
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        base_dirs.push(home.join(".local/share"));
        base_dirs.push(home.join("Downloads"));
    }
    #[cfg(windows)]
    if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        base_dirs.push(profile.join("Downloads"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        base_dirs.push(local);
    }

    let dmm_names = [
        "deadlock-mod-manager",
        "DeadlockModManager",
        "Deadlock Mod Manager",
        "dev.deadlockmods.DeadlockModManager",
    ];
    let grimoire_names = ["grimoire", "Grimoire", "deadlock-grimoire"];

    let mut out = Vec::new();
    for base in base_dirs {
        for sub in dmm_names {
            out.push((ManagerKind::Dmm, base.join(sub)));
        }
        for sub in grimoire_names {
            out.push((ManagerKind::Grimoire, base.join(sub)));
        }
    }
    out
}

fn decompress_bounded(raw: &[u8]) -> Result<Vec<u8>, MigrateError> {
    match read_bounded(GzDecoder::new(raw)) {
        Ok(v) => return Ok(v),
        Err(MigrateError::TooLarge) => return Err(MigrateError::TooLarge),
        Err(_) => {}
    }
    match read_bounded(ZlibDecoder::new(raw)) {
        Ok(v) => return Ok(v),
        Err(MigrateError::TooLarge) => return Err(MigrateError::TooLarge),
        Err(_) => {}
    }
    read_bounded(DeflateDecoder::new(raw)).map_err(|e| match e {
        MigrateError::TooLarge => MigrateError::TooLarge,
        _ => MigrateError::Decompress("unsupported or corrupt stream".to_owned()),
    })
}

fn read_bounded<R: io::Read>(reader: R) -> Result<Vec<u8>, MigrateError> {
    let mut out = Vec::new();
    reader
        .take(u64::try_from(MAX_MP1_JSON_BYTES).unwrap_or(u64::MAX) + 1)
        .read_to_end(&mut out)
        .map_err(|e| MigrateError::Decompress(e.to_string()))?;
    if out.len() > MAX_MP1_JSON_BYTES {
        return Err(MigrateError::TooLarge);
    }
    Ok(out)
}

fn decode_base64(input: &str) -> Result<Vec<u8>, MigrateError> {
    let mut clean: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut pad_count = 0usize;
    while clean.last() == Some(&b'=') {
        clean.pop();
        pad_count += 1;
    }
    if pad_count > 2 || clean.len() % 4 == 1 || clean.contains(&b'=') {
        return Err(MigrateError::BadBase64);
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
            _ => return Err(MigrateError::BadBase64),
        };
        acc = (acc << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((acc >> bits) & 0xff).unwrap_or(0));
        }
    }
    if bits > 0 && (acc & ((1 << bits) - 1)) != 0 && bits >= 6 {
        return Err(MigrateError::BadBase64);
    }
    Ok(out)
}

fn parse_mp1_json(bytes: &[u8]) -> Result<Mp1Profile, MigrateError> {
    let val: Value =
        serde_json::from_slice(bytes).map_err(|e| MigrateError::BadJson(e.to_string()))?;
    if val.get("format").is_some() {
        let doc = parse_json(bytes).map_err(map_modprofile_err)?;
        return mp1_profile_from_doc(doc);
    }
    parse_legacy_mp1_json(&val)
}

fn mp1_profile_from_doc(doc: ModProfileDoc) -> Result<Mp1Profile, MigrateError> {
    let profile_name = {
        let trimmed = doc.profile.name.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    };
    let mut mods = Vec::with_capacity(doc.mods.len());
    for m in doc.mods {
        if let ModRef::GameBanana {
            submission_id,
            file_id,
            section,
            vpk_index,
            vpk_stem,
        } = m.mod_ref
        {
            let is_audio = match section.as_deref() {
                Some(sec) => is_audio_label(sec),
                None => m
                    .hint
                    .as_ref()
                    .and_then(|h| h.category.as_deref())
                    .is_some_and(is_audio_label),
            };
            let name = m
                .hint
                .and_then(|h| h.name)
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty());
            mods.push(Mp1Mod {
                remote_id: submission_id.to_string(),
                name,
                is_audio,
                enabled: m.enabled,
                file_id: Some(file_id),
                vpk_index,
                vpk_stem,
                priority: Some(m.priority),
            });
        }
    }
    if mods.is_empty() {
        return Err(MigrateError::EmptyProfile);
    }
    mods.sort_by_key(|m| m.priority);
    Ok(Mp1Profile {
        name: profile_name,
        mods,
    })
}

fn parse_legacy_mp1_json(val: &Value) -> Result<Mp1Profile, MigrateError> {
    let profile_name = val
        .get("name")
        .or_else(|| val.get("n"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);

    let list = match val {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(map) => map
            .get("mods")
            .or_else(|| map.get("m"))
            .or_else(|| map.get("entries"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or_else(|| MigrateError::BadJson("missing `mods` array".to_owned()))?,
        _ => {
            return Err(MigrateError::BadJson(
                "expected JSON object or array".to_owned(),
            ));
        }
    };

    let mut mods = Vec::with_capacity(list.len());
    for entry in list {
        if let Some(m) = parse_mod_entry(entry) {
            mods.push(m);
        }
    }
    if mods.is_empty() {
        return Err(MigrateError::EmptyProfile);
    }

    Ok(Mp1Profile {
        name: profile_name,
        mods,
    })
}

fn is_audio_label(label: &str) -> bool {
    label.eq_ignore_ascii_case("sound") || label.eq_ignore_ascii_case("audio")
}

fn value_as_id(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()
                && trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .then(|| trimmed.to_owned())
        }
        Value::Number(n) => n.as_u64().map(|u| u.to_string()),
        _ => None,
    }
}

fn parse_mod_entry(entry: &Value) -> Option<Mp1Mod> {
    if let Some(id) = value_as_id(entry) {
        return Some(Mp1Mod {
            remote_id: id,
            name: None,
            is_audio: false,
            enabled: true,
            file_id: None,
            vpk_index: None,
            vpk_stem: None,
            priority: None,
        });
    }
    if let Value::Array(arr) = entry {
        let id = arr.first().and_then(value_as_id)?;
        let is_audio = arr
            .get(1)
            .and_then(Value::as_str)
            .is_some_and(is_audio_label);
        let enabled = arr.get(2).and_then(Value::as_bool).unwrap_or(true);
        return Some(Mp1Mod {
            remote_id: id,
            name: None,
            is_audio,
            enabled,
            file_id: None,
            vpk_index: None,
            vpk_stem: None,
            priority: None,
        });
    }
    let obj = entry.as_object()?;
    let id = obj
        .get("remoteId")
        .or_else(|| obj.get("remote_id"))
        .or_else(|| obj.get("gbId"))
        .or_else(|| obj.get("id"))
        .or_else(|| obj.get("m"))
        .and_then(value_as_id)?;
    let name = obj
        .get("name")
        .or_else(|| obj.get("n"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let is_audio = obj
        .get("isAudio")
        .or_else(|| obj.get("is_audio"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            obj.get("type")
                .or_else(|| obj.get("t"))
                .and_then(Value::as_str)
                .is_some_and(is_audio_label)
        });
    let enabled = obj
        .get("enabled")
        .or_else(|| obj.get("e"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    Some(Mp1Mod {
        remote_id: id,
        name,
        is_audio,
        enabled,
        file_id: None,
        vpk_index: None,
        vpk_stem: None,
        priority: None,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use flate2::Compression;
    use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};

    use super::*;

    fn encode_b64_url(bytes: &[u8]) -> String {
        const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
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
        out
    }

    #[test]
    fn decodes_gzip_zlib_and_deflate_mp1_codes() {
        let json = br#"{"name":"Sweaty Comp","mods":[{"id":12345,"name":"No Hats"},{"remoteId":"999","type":"Sound","enabled":false}]}"#;

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(json).unwrap();
        let gz_code = format!("mp1:{}", encode_b64_url(&gz.finish().unwrap()));
        let parsed = decode_mp1_code(&gz_code).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Sweaty Comp"));
        assert_eq!(parsed.mods.len(), 2);
        assert_eq!(parsed.mods[0].remote_id, "12345");
        assert!(!parsed.mods[0].is_audio);
        assert!(parsed.mods[0].enabled);
        assert_eq!(parsed.mods[1].remote_id, "999");
        assert!(parsed.mods[1].is_audio);
        assert!(!parsed.mods[1].enabled);

        let mut zl = ZlibEncoder::new(Vec::new(), Compression::default());
        zl.write_all(json).unwrap();
        let zl_code = format!("MP1:{}", encode_b64_url(&zl.finish().unwrap()));
        assert_eq!(decode_mp1_code(&zl_code).unwrap(), parsed);

        let mut df = DeflateEncoder::new(Vec::new(), Compression::default());
        df.write_all(json).unwrap();
        let df_code = format!("mp1:{}", encode_b64_url(&df.finish().unwrap()));
        assert_eq!(decode_mp1_code(&df_code).unwrap(), parsed);
    }

    #[test]
    fn rejects_bomb_and_malformed_codes() {
        assert!(matches!(
            decode_mp1_code("not-mp1"),
            Err(MigrateError::InvalidPrefix)
        ));
        assert!(matches!(
            decode_mp1_code("mp1:!!!"),
            Err(MigrateError::BadBase64)
        ));
        assert!(matches!(
            decode_mp1_code("mp1:A"),
            Err(MigrateError::BadBase64)
        ));
        assert!(matches!(
            decode_mp1_code("mp1:AA==="),
            Err(MigrateError::BadBase64)
        ));

        let big = vec![b' '; MAX_MP1_JSON_BYTES + 2048];
        let mut gz = GzEncoder::new(Vec::new(), Compression::best());
        gz.write_all(&big).unwrap();
        let bomb_code = format!("mp1:{}", encode_b64_url(&gz.finish().unwrap()));
        assert!(matches!(
            decode_mp1_code(&bomb_code),
            Err(MigrateError::TooLarge)
        ));
    }

    #[test]
    fn reads_modprofile_file_and_detects_managers_in_roots() {
        let dir = tempfile::tempdir().unwrap();
        let dmm = dir.path().join("dmm");
        let export = dmm.join("exports").join("deadlock-mods-export-1");
        fs::create_dir_all(&export).unwrap();
        fs::write(export.join(crate::interchange::MANIFEST), "{}").unwrap();
        fs::write(dmm.join("pak01_dir.vpk"), b"vpk").unwrap();

        let grimoire = dir.path().join("grimoire");
        fs::create_dir_all(&grimoire).unwrap();
        let mp = grimoire.join("comp.modprofile");
        fs::write(&mp, br#"{"n":"Comp","m":[{"m":"777"}]}"#).unwrap();

        let prof = read_modprofile_file(&mp).unwrap();
        assert_eq!(prof.name.as_deref(), Some("Comp"));
        assert_eq!(prof.mods.len(), 1);
        assert_eq!(prof.mods[0].remote_id, "777");

        let found =
            detect_managers_in(&[(ManagerKind::Dmm, dmm), (ManagerKind::Grimoire, grimoire)]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].kind, ManagerKind::Dmm);
        assert_eq!(found[0].bundle_paths.len(), 1);
        assert_eq!(found[0].mod_count, 1);
        assert_eq!(found[1].kind, ManagerKind::Grimoire);
        assert_eq!(found[1].modprofile_paths.len(), 1);
    }

    #[test]
    fn decodes_real_grimoire_v1_1_mp1_code_and_modprofile_json() {
        let raw = br#"{
          "format": "mod-profile",
          "schemaVersion": "1.1",
          "game": { "steamAppId": 1422450, "gameBananaGameId": 20948, "name": "Deadlock" },
          "exportedAt": "2026-05-15T18:22:01.000Z",
          "exportedBy": { "tool": "grimoire", "version": "1.35.1" },
          "profile": { "name": "Grimoire Comp", "description": "clean", "author": "slush97" },
          "mods": [
            {
              "source": "gamebanana",
              "ref": { "submissionId": 555001, "fileId": 888001, "section": "Sound", "vpkStem": "announcer_clean", "vpkIndex": 2 },
              "enabled": false,
              "priority": 20,
              "hint": { "name": "Clean Announcer" }
            },
            {
              "source": "gamebanana",
              "ref": { "submissionId": 555002, "fileId": 888002, "section": "Mod", "vpkStem": "no_hats" },
              "enabled": true,
              "priority": 5,
              "hint": { "name": "No Hats" }
            }
          ]
        }"#;

        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(raw).unwrap();
        let code = format!("mp1:{}", encode_b64_url(&gz.finish().unwrap()));

        let parsed = decode_mp1_code(&code).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Grimoire Comp"));
        assert_eq!(parsed.mods.len(), 2);
        // Sorted by priority ascending: priority 5 first, priority 20 second.
        assert_eq!(parsed.mods[0].remote_id, "555002");
        assert_eq!(parsed.mods[0].name.as_deref(), Some("No Hats"));
        assert!(!parsed.mods[0].is_audio);
        assert!(parsed.mods[0].enabled);
        assert_eq!(parsed.mods[0].file_id, Some(888002));
        assert_eq!(parsed.mods[0].vpk_index, None);
        assert_eq!(parsed.mods[0].vpk_stem.as_deref(), Some("no_hats"));
        assert_eq!(parsed.mods[0].priority, Some(5));

        assert_eq!(parsed.mods[1].remote_id, "555001");
        assert_eq!(parsed.mods[1].name.as_deref(), Some("Clean Announcer"));
        assert!(parsed.mods[1].is_audio);
        assert!(!parsed.mods[1].enabled);
        assert_eq!(parsed.mods[1].file_id, Some(888001));
        assert_eq!(parsed.mods[1].vpk_index, Some(2));
        assert_eq!(parsed.mods[1].vpk_stem.as_deref(), Some("announcer_clean"));
        assert_eq!(parsed.mods[1].priority, Some(20));

        let doc = decode_mp1_document(&code).unwrap();
        assert_eq!(doc.profile.name, "Grimoire Comp");
        assert_eq!(doc.mods.len(), 2);

        let dir = tempfile::tempdir().unwrap();
        let grimoire = dir.path().join("grimoire");
        fs::create_dir_all(&grimoire).unwrap();
        let json_path = grimoire.join("Loadout.ModProfile.JSON");
        let legacy_path = grimoire.join("old.modprofile");
        let code_file_path = grimoire.join("shared.modprofile");
        fs::write(&json_path, raw).unwrap();
        fs::write(&legacy_path, br#"{"name":"Legacy","mods":[{"id":123}]}"#).unwrap();
        fs::write(&code_file_path, code.as_bytes()).unwrap();

        let from_file = read_modprofile_file(&json_path).unwrap();
        assert_eq!(from_file, parsed);
        let doc_from_json = read_modprofile_document(&json_path).unwrap();
        assert_eq!(doc_from_json, doc);
        let doc_from_code_file = read_modprofile_document(&code_file_path).unwrap();
        assert_eq!(doc_from_code_file, doc);

        let found = detect_managers_in(&[(ManagerKind::Grimoire, grimoire)]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].modprofile_paths.len(), 3);
        assert!(found[0].modprofile_paths.contains(&json_path));
        assert!(found[0].modprofile_paths.contains(&legacy_path));
        assert!(found[0].modprofile_paths.contains(&code_file_path));
    }

    #[test]
    fn v1_1_validation_failures_do_not_fall_back_to_legacy_loose_json() {
        let wrong_game = br#"{
          "format": "mod-profile",
          "schemaVersion": "1.1",
          "game": { "steamAppId": 730 },
          "profile": { "name": "CS2" },
          "mods": [{ "id": 123 }]
        }"#;
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(wrong_game).unwrap();
        let code = format!("mp1:{}", encode_b64_url(&gz.finish().unwrap()));
        assert!(matches!(
            decode_mp1_code(&code),
            Err(MigrateError::BadJson(_))
        ));

        let dir = tempfile::tempdir().unwrap();
        let bad_file = dir.path().join("bad.modprofile.json");
        fs::write(&bad_file, wrong_game).unwrap();
        assert!(matches!(
            read_modprofile_file(&bad_file),
            Err(MigrateError::BadJson(_))
        ));
    }
}
