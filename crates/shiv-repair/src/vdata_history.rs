use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::{Mutex, PoisonError, Weak};
use vpkmanager::source2::kv3::{Seg as Kv3Seg, Value as Kv3Value};

const MAGIC: &[u8; 8] = b"DMMVDH03";
const EXACT_MAGIC: &[u8; 8] = b"DMMVDH02";
const LEGACY_MAGIC: &[u8; 8] = b"DMMVDH01";
const FINGERPRINT_SIZE: usize = 32;
const MIN_COMPARABLE_ROWS: usize = 32;
const MAX_CHANGED_PERCENT: usize = 10;

type Fingerprint = [u8; FINGERPRINT_SIZE];
/// Sorted, unique `(binding key, value)` pairs. A flat list costs 64 bytes a
/// pair; a map of sets cost several hundred (about 60 MB for the embedded index).
type StringBindings = Vec<(Fingerprint, Fingerprint)>;

#[derive(Debug, Clone)]
struct FingerprintChange {
    key: Fingerprint,
    value: Option<Fingerprint>,
}

#[derive(Debug, Clone)]
struct BuildDelta {
    version: u32,
    rows: Vec<FingerprintChange>,
    exact_rows: Vec<FingerprintChange>,
    fields: Vec<FingerprintChange>,
}

#[derive(Debug, Clone)]
struct TableHistory {
    exact: bool,
    builds: Vec<BuildDelta>,
}

struct CandidateIntent {
    rows: Vec<(Fingerprint, Fingerprint, bool)>,
    fields: Vec<(Fingerprint, Fingerprint, bool)>,
}

impl CandidateIntent {
    fn new(root: &Kv3Value) -> Self {
        fn fields(
            name: &str,
            value: &Kv3Value,
            path: &mut Vec<Kv3Seg>,
            output: &mut Vec<(Fingerprint, Fingerprint, bool)>,
        ) {
            if let Kv3Value::Object(values) = value {
                for (key, value) in values {
                    if key.eq_ignore_ascii_case("_editor") {
                        continue;
                    }
                    path.push(Kv3Seg::Key(key.clone()));
                    fields(name, value, path, output);
                    path.pop();
                }
            } else {
                output.push((
                    field_key(name, path),
                    value_fingerprint(value, FingerprintMode::Exact),
                    contains_double(value),
                ));
            }
        }
        let mut intent = Self {
            rows: Vec::new(),
            fields: Vec::new(),
        };
        if let Kv3Value::Object(rows) = root {
            for (name, value) in rows {
                intent.rows.push((
                    row_key(name),
                    value_fingerprint(value, FingerprintMode::Exact),
                    contains_double(value),
                ));
                fields(name, value, &mut Vec::new(), &mut intent.fields);
            }
        }
        intent
    }
}

#[derive(Debug, Clone, Default)]
pub struct VdataHistoryIndex {
    // Shared, so combining with the embedded index does not copy it.
    tables: Arc<BTreeMap<String, TableHistory>>,
    fallback: Arc<BTreeMap<String, TableHistory>>,
    observed_strings: Arc<StringBindings>,
    /// Bindings of the index this one was combined with (`with_observed`).
    fallback_strings: Arc<StringBindings>,
}

/// Immutable fingerprints of one observed game table. Keeping these separate
/// lets callers reuse exact-source observations without retaining decoded trees.
pub struct VdataSnapshot {
    discovery: BTreeMap<Fingerprint, Fingerprint>,
    exact: BTreeMap<Fingerprint, Fingerprint>,
    fields: BTreeMap<Fingerprint, Fingerprint>,
    bindings: BTreeMap<Fingerprint, Fingerprint>,
}

impl VdataSnapshot {
    pub fn new(file_path: &str, root: &Kv3Value) -> Result<Self, String> {
        let discovery = row_fingerprints(root, FingerprintMode::Discovery)
            .ok_or("Observed VData root is not an object")?;
        let exact = row_fingerprints(root, FingerprintMode::Exact)
            .ok_or("Observed VData root is not an object")?;
        let fields = field_fingerprints(root, FingerprintMode::Exact)
            .ok_or("Observed VData root is not an object")?;
        Ok(Self {
            discovery,
            exact,
            fields,
            bindings: string_bindings(file_path, root),
        })
    }

    #[must_use]
    pub fn cache_size(&self) -> usize {
        // Charge map entries and B-tree allocation overhead conservatively.
        (self.discovery.len() + self.exact.len() + self.fields.len() + self.bindings.len())
            .saturating_mul(192)
    }
}

#[derive(Debug, Clone)]
pub struct VdataBaselineMatch {
    pub build_version: u32,
    pub comparable_rows: usize,
    pub changed_rows: usize,
    rows: BTreeMap<Fingerprint, Fingerprint>,
    fields: BTreeMap<Fingerprint, Fingerprint>,
    exact: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BaselineStatus {
    Matched,
    LegacyApproximate,
    Ambiguous,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BaselineEvidence {
    pub status: BaselineStatus,
    pub build_versions: Vec<u32>,
    pub comparable_rows: usize,
    pub changed_rows: usize,
}

/// File name of the packed VData history asset.
pub const VDATA_HISTORY_ASSET_NAME: &str = "vdata-history.bin.lzma2";
/// Detach signature file name paired with [`VDATA_HISTORY_ASSET_NAME`].
pub const VDATA_HISTORY_SIG_NAME: &str = "vdata-history.bin.lzma2.minisig";
/// Upper bound on the downloaded packed VData history asset size.
pub const MAX_VDATA_HISTORY_PACKED_BYTES: u64 = 16 * 1024 * 1024;
/// Upper bound on a `.minisig` file.
pub const MAX_VDATA_HISTORY_SIG_BYTES: usize = 1024;
const MAX_VDATA_HISTORY_RAW_BYTES: usize = 32 * 1024 * 1024;
const MAX_VDATA_HISTORY_DICT_BYTES: u32 = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
enum FingerprintMode {
    Discovery,
    Exact,
}

/// Decode an 8-byte header + raw LZMA2 `vdata-history.bin.lzma2` payload.
///
/// # Errors
///
/// Returns a diagnostic message when the header is truncated/out of bounds or
/// the LZMA2 stream or index body fails validation.
pub fn decode_packed_lzma2(packed: &[u8]) -> Result<VdataHistoryIndex, String> {
    let (header, stream) = packed
        .split_at_checked(8)
        .ok_or_else(|| "VData history asset is shorter than its 8-byte header".to_string())?;
    let raw_len = u32::from_le_bytes(
        header[..4]
            .try_into()
            .map_err(|_| "invalid VData history length header".to_string())?,
    ) as usize;
    let dict_size = u32::from_le_bytes(
        header[4..8]
            .try_into()
            .map_err(|_| "invalid VData history dictionary header".to_string())?,
    );
    if raw_len == 0 || raw_len > MAX_VDATA_HISTORY_RAW_BYTES {
        return Err(format!(
            "VData history unpacked size {raw_len} is outside 1..={MAX_VDATA_HISTORY_RAW_BYTES}"
        ));
    }
    if dict_size == 0 || dict_size > MAX_VDATA_HISTORY_DICT_BYTES {
        return Err(format!(
            "VData history dictionary size {dict_size} is outside 1..={MAX_VDATA_HISTORY_DICT_BYTES}"
        ));
    }
    let decoder = BufReader::with_capacity(
        64 * 1024,
        lzma_rust2::Lzma2Reader::new(stream, dict_size, None),
    );
    VdataHistoryIndex::from_reader(decoder, raw_len)
}

/// Default on-disk cache path for [`VDATA_HISTORY_ASSET_NAME`].
#[must_use]
pub fn default_vdata_history_cache_path() -> Option<PathBuf> {
    shiv_core::cache_dir().map(|dir| dir.join(VDATA_HISTORY_ASSET_NAME))
}

/// Default on-disk cache path for [`VDATA_HISTORY_SIG_NAME`].
#[must_use]
pub fn default_vdata_history_sig_path() -> Option<PathBuf> {
    shiv_core::cache_dir().map(|dir| dir.join(VDATA_HISTORY_SIG_NAME))
}

fn read_cached_sig(sig_path: &Path) -> Option<String> {
    let bytes =
        shiv_core::fs_util::read_regular_bytes_limited(sig_path, MAX_VDATA_HISTORY_SIG_BYTES)
            .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn write_cache_file(path: &Path, bytes: &[u8], label: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create VData history {label} folder: {e}"))?;
    }
    crate::api::write_atomic(path, bytes, None)
        .map_err(|e| format!("Could not write VData history {label}: {e}"))
}

fn remove_cached_file(path: &Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!(
            "Could not remove stale VData history file {}: {error}",
            path.display()
        );
    }
}

/// True when both `cache_path` and `sig_path` are regular files within bounds
/// and `verify` accepts the cached payload under the cached signature.
#[must_use]
pub fn has_valid_signed_vdata_history(
    cache_path: &Path,
    sig_path: &Path,
    verify: impl FnOnce(&[u8], &str) -> Result<(), String>,
) -> bool {
    let Some(sig) = read_cached_sig(sig_path) else {
        return false;
    };
    let Ok(bytes) = shiv_core::fs_util::read_regular_bytes_limited(
        cache_path,
        MAX_VDATA_HISTORY_PACKED_BYTES as usize,
    ) else {
        return false;
    };
    verify(&bytes, &sig).is_ok()
}

/// Remove `cache_path` and `sig_path` if either exists without a valid signature.
pub fn remove_unverified_vdata_history(
    cache_path: &Path,
    sig_path: &Path,
    verify: impl FnOnce(&[u8], &str) -> Result<(), String>,
) {
    if (cache_path.exists() || sig_path.exists())
        && !has_valid_signed_vdata_history(cache_path, sig_path, verify)
    {
        remove_cached_file(cache_path);
        remove_cached_file(sig_path);
    }
}

/// Synchronize `cache_path` and `sig_path` against a remote minisign signature.
///
/// Fetches the signature first, skips `fetch_packed` when the cached payload is
/// already signed with the same signature, verifies `verify` + [`decode_packed_lzma2`]
/// before touching disk, and preserves any existing cache on error. Returns
/// `Ok(true)` when a new verified cache was written.
///
/// # Errors
///
/// Propagates `fetch_sig`, `fetch_packed`, signature verification, LZMA2 decode,
/// and atomic write failures.
pub fn sync_signed_vdata_history_at(
    cache_path: &Path,
    sig_path: &Path,
    fetch_sig: impl FnOnce() -> Result<String, String>,
    fetch_packed: impl FnOnce() -> Result<Vec<u8>, String>,
    verify: impl Fn(&[u8], &str) -> Result<(), String>,
) -> Result<bool, String> {
    let raw_sig = fetch_sig()?;
    let remote_sig = raw_sig.trim();
    if remote_sig.is_empty() || remote_sig.len() > MAX_VDATA_HISTORY_SIG_BYTES {
        return Err("VData history signature is empty or exceeds size limit".to_string());
    }
    if read_cached_sig(sig_path).as_deref() == Some(remote_sig)
        && let Ok(cached) = shiv_core::fs_util::read_regular_bytes_limited(
            cache_path,
            MAX_VDATA_HISTORY_PACKED_BYTES as usize,
        )
        && verify(&cached, remote_sig).is_ok()
    {
        return Ok(false);
    }

    let packed = fetch_packed()?;
    if packed.len() as u64 > MAX_VDATA_HISTORY_PACKED_BYTES {
        return Err(format!(
            "VData history download is {} bytes, above limit {MAX_VDATA_HISTORY_PACKED_BYTES}",
            packed.len()
        ));
    }
    verify(&packed, remote_sig)?;
    let _ = decode_packed_lzma2(&packed)?;

    write_cache_file(cache_path, &packed, "cache")?;
    write_cache_file(sig_path, remote_sig.as_bytes(), "signature")?;
    Ok(true)
}

#[cfg(not(test))]
fn load_cached_vdata_history(path: &Path) -> Option<VdataHistoryIndex> {
    let bytes = match shiv_core::fs_util::read_regular_bytes_limited(
        path,
        MAX_VDATA_HISTORY_PACKED_BYTES as usize,
    ) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            log::debug!("No cached VData history at {}", path.display());
            return None;
        }
        Err(error) => {
            log::warn!(
                "Could not read cached VData history {}: {error}",
                path.display()
            );
            return None;
        }
    };
    match decode_packed_lzma2(&bytes) {
        Ok(index) => Some(index),
        Err(error) => {
            log::warn!(
                "Ignoring unreadable cached VData history {}: {error}",
                path.display()
            );
            None
        }
    }
}

impl VdataHistoryIndex {
    /// String bindings remain exact even in the older numeric history format.
    #[must_use]
    pub fn observed_string_field(
        &self,
        file_path: &str,
        row_name: &str,
        field_name: &str,
        value: &str,
    ) -> bool {
        let key = field_key(row_name, &[Kv3Seg::Key(field_name.into())]);
        let value = value_fingerprint(&Kv3Value::String(value.into()), FingerprintMode::Exact);
        self.has_binding(&(string_binding_key(file_path, key), value))
    }

    fn has_binding(&self, pair: &(Fingerprint, Fingerprint)) -> bool {
        self.observed_strings.binary_search(pair).is_ok()
            || self.fallback_strings.binary_search(pair).is_ok()
    }

    /// The baseline history index (loaded from the verified on-demand disk cache,
    /// or empty until downloaded). Decoded on first use and freed once the last
    /// holder drops it; hold one across a batch of checks to decode it once.
    #[cfg(test)]
    #[must_use]
    pub fn embedded() -> Arc<Self> {
        static INDEX: std::sync::OnceLock<Arc<VdataHistoryIndex>> = std::sync::OnceLock::new();
        Arc::clone(INDEX.get_or_init(|| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("assets")
                .join(VDATA_HISTORY_ASSET_NAME);
            let packed = shiv_core::fs_util::read_regular_bytes_limited(
                &path,
                MAX_VDATA_HISTORY_PACKED_BYTES as usize,
            )
            .expect("test asset vdata-history.bin.lzma2 must be readable");
            Arc::new(
                decode_packed_lzma2(&packed)
                    .expect("test asset vdata-history.bin.lzma2 must decode cleanly"),
            )
        }))
    }

    /// The baseline history index (loaded from the verified on-demand disk cache,
    /// or empty until downloaded). Decoded on first use and freed once the last
    /// holder drops it; hold one across a batch of checks to decode it once.
    #[cfg(not(test))]
    #[must_use]
    pub fn embedded() -> Arc<Self> {
        static INDEX: Mutex<Weak<VdataHistoryIndex>> = Mutex::new(Weak::new());
        {
            let guard = INDEX.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(index) = guard.upgrade() {
                return index;
            }
        }
        let Some(index) =
            default_vdata_history_cache_path().and_then(|p| load_cached_vdata_history(&p))
        else {
            return Arc::new(VdataHistoryIndex::default());
        };
        let mut guard = INDEX.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = guard.upgrade() {
            return existing;
        }
        let arc = Arc::new(index);
        *guard = Arc::downgrade(&arc);
        arc
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        Self::parse_from(Reader::new(bytes))
    }

    fn from_reader<R: Read>(reader: R, total_len: usize) -> Result<Self, String> {
        Self::parse_from(StreamReader::new(reader, total_len))
    }

    fn parse_from<S: HistoryBytes>(mut reader: S) -> Result<Self, String> {
        let magic = reader.magic()?;
        if &magic != MAGIC && &magic != EXACT_MAGIC && &magic != LEGACY_MAGIC {
            return Err("VData history index has an invalid magic header".to_string());
        }
        let exact = &magic != LEGACY_MAGIC;
        let table_count = reader.u32()? as usize;
        let mut tables = BTreeMap::new();
        let mut observed_strings = StringBindings::new();
        if &magic == LEGACY_MAGIC || &magic == EXACT_MAGIC {
            // Each carried field value takes 65 input bytes and 64 here, so this
            // bounds the list without regrowing it (trimmed below).
            observed_strings.reserve(reader.remaining_len() / (2 * FINGERPRINT_SIZE + 1));
        }
        for _ in 0..table_count {
            let path = reader.string()?;
            let build_count = reader.u32()? as usize;
            if build_count > reader.remaining_len() / 12 {
                return Err("VData history build count exceeds its payload".into());
            }
            let prefix = (&magic != MAGIC).then(|| table_binding_hasher(&path));
            let mut builds = Vec::with_capacity(build_count);
            for _ in 0..build_count {
                let version = reader.u32()?;
                let rows = reader.changes()?;
                let exact_rows = if exact { reader.changes()? } else { Vec::new() };
                let fields = reader.changes()?;
                if let Some(prefix) = prefix.as_ref() {
                    // Older files only retain fingerprints, so carry all known field values forward.
                    observed_strings.extend(fields.iter().filter_map(|field| {
                        field
                            .value
                            .map(|value| (binding_key_with_prefix(prefix, field.key), value))
                    }));
                }
                builds.push(BuildDelta {
                    version,
                    rows,
                    exact_rows,
                    fields,
                });
            }
            tables.insert(
                normalize_path(&path).into_owned(),
                TableHistory { exact, builds },
            );
        }
        if &magic == MAGIC {
            let count = reader.u32()? as usize;
            if count > reader.remaining_len() / 36 {
                return Err("String binding count exceeds its payload".into());
            }
            observed_strings.reserve(reader.remaining_len() / FINGERPRINT_SIZE);
            let mut prev_key: Option<Fingerprint> = None;
            let mut deduped: Option<BTreeMap<Fingerprint, BTreeSet<Fingerprint>>> = None;
            for _ in 0..count {
                let key = reader.fingerprint()?;
                let value_count = reader.u32()? as usize;
                if value_count > reader.remaining_len() / FINGERPRINT_SIZE {
                    return Err("String binding value count exceeds its payload".into());
                }
                if let Some(map) = deduped.as_mut() {
                    let mut values = BTreeSet::new();
                    for _ in 0..value_count {
                        values.insert(reader.fingerprint()?);
                    }
                    map.insert(key, values);
                } else if prev_key.is_some_and(|prev| key <= prev) {
                    // Unsorted or duplicate keys keep last-key-wins map semantics;
                    // all prior keys were strictly increasing so none repeat yet.
                    let mut map: BTreeMap<Fingerprint, BTreeSet<Fingerprint>> = BTreeMap::new();
                    for (prev_k, prev_v) in observed_strings.drain(..) {
                        map.entry(prev_k).or_default().insert(prev_v);
                    }
                    let mut values = BTreeSet::new();
                    for _ in 0..value_count {
                        values.insert(reader.fingerprint()?);
                    }
                    map.insert(key, values);
                    deduped = Some(map);
                } else {
                    prev_key = Some(key);
                    for _ in 0..value_count {
                        observed_strings.push((key, reader.fingerprint()?));
                    }
                }
            }
            if let Some(deduped) = deduped {
                for (key, values) in deduped {
                    for value in values {
                        observed_strings.push((key, value));
                    }
                }
            }
        }
        if !reader.finish_empty()? {
            return Err("VData history index has trailing bytes".to_string());
        }
        observed_strings.sort_unstable();
        observed_strings.dedup();
        observed_strings.shrink_to_fit();
        Ok(Self {
            tables: Arc::new(tables),
            fallback: Arc::default(),
            observed_strings: Arc::new(observed_strings),
            fallback_strings: Arc::default(),
        })
    }

    #[must_use]
    #[cfg(test)]
    pub fn match_baseline(
        &self,
        file_path: &str,
        candidate_root: &Kv3Value,
    ) -> Option<VdataBaselineMatch> {
        self.match_with_evidence(file_path, candidate_root).0
    }

    #[must_use]
    pub fn match_with_evidence(
        &self,
        file_path: &str,
        candidate_root: &Kv3Value,
    ) -> (Option<VdataBaselineMatch>, BaselineEvidence) {
        let normalized = normalize_path(file_path);
        let mut primary = self.match_table(self.tables.get(normalized.as_ref()), candidate_root);
        let fallback = self.match_table(self.fallback.get(normalized.as_ref()), candidate_root);
        if primary.1.status == BaselineStatus::Unavailable {
            return fallback;
        }
        if fallback.1.status == BaselineStatus::Unavailable {
            return primary;
        }
        let quality = (primary.1.changed_rows * fallback.1.comparable_rows)
            .cmp(&(fallback.1.changed_rows * primary.1.comparable_rows))
            .then_with(|| fallback.1.comparable_rows.cmp(&primary.1.comparable_rows));
        match quality {
            std::cmp::Ordering::Less => return primary,
            std::cmp::Ordering::Greater => return fallback,
            std::cmp::Ordering::Equal => {}
        }
        let same_intent = if let (Some(current), Some(old)) = (&primary.0, &fallback.0) {
            let intent = CandidateIntent::new(candidate_root);
            current.intent(&intent) == old.intent(&intent)
        } else {
            false
        };
        primary.1.build_versions.extend(fallback.1.build_versions);
        primary.1.build_versions.sort_unstable();
        primary.1.build_versions.dedup();
        if !same_intent {
            primary.0 = None;
            primary.1.status = BaselineStatus::Ambiguous;
        }
        primary
    }

    fn match_table(
        &self,
        table: Option<&TableHistory>,
        candidate_root: &Kv3Value,
    ) -> (Option<VdataBaselineMatch>, BaselineEvidence) {
        let unavailable = || {
            (
                None,
                BaselineEvidence {
                    status: BaselineStatus::Unavailable,
                    build_versions: Vec::new(),
                    comparable_rows: 0,
                    changed_rows: 0,
                },
            )
        };
        let Some(table) = table else {
            return unavailable();
        };
        let Some(candidate_rows) = row_fingerprints(candidate_root, FingerprintMode::Discovery)
        else {
            return unavailable();
        };
        let mut rows = BTreeMap::new();
        let mut best: Option<(usize, usize)> = None;
        let mut best_indices = Vec::new();

        for (build_index, build) in table.builds.iter().enumerate() {
            apply_changes(&mut rows, &build.rows);
            let comparable = candidate_rows
                .keys()
                .filter(|key| rows.contains_key(*key))
                .count();
            let changed = candidate_rows
                .iter()
                .filter(|(key, value)| rows.get(*key).is_some_and(|known| known != *value))
                .count();
            if comparable < MIN_COMPARABLE_ROWS || changed * 100 > comparable * MAX_CHANGED_PERCENT
            {
                continue;
            }
            let replace = best.is_none_or(|(best_comparable, best_changed)| {
                changed * best_comparable < best_changed * comparable
                    || (changed * best_comparable == best_changed * comparable
                        && comparable > best_comparable)
            });
            if replace {
                best = Some((comparable, changed));
                best_indices.clear();
            }
            if best == Some((comparable, changed)) {
                best_indices.push(build_index);
            }
        }

        let Some((comparable_rows, changed_rows)) = best else {
            return unavailable();
        };
        let mut evidence = BaselineEvidence {
            status: if table.exact {
                BaselineStatus::Matched
            } else {
                BaselineStatus::LegacyApproximate
            },
            build_versions: best_indices
                .iter()
                .map(|index| table.builds[*index].version)
                .collect(),
            comparable_rows,
            changed_rows,
        };

        let mut rows = BTreeMap::new();
        let mut fields = BTreeMap::new();
        let mut selected = None;
        let mut selected_intent = None;
        let candidate_intent =
            (best_indices.len() > 1).then(|| CandidateIntent::new(candidate_root));
        let Some(&last_index) = best_indices.last() else {
            return (None, evidence);
        };
        for (index, build) in table.builds.iter().enumerate() {
            apply_changes(
                &mut rows,
                if table.exact {
                    &build.exact_rows
                } else {
                    &build.rows
                },
            );
            apply_changes(&mut fields, &build.fields);
            if !best_indices.contains(&index) {
                continue;
            }
            let baseline = VdataBaselineMatch {
                build_version: build.version,
                comparable_rows,
                changed_rows,
                rows: rows.clone(),
                fields: fields.clone(),
                exact: table.exact,
            };
            if let Some(candidate) = &candidate_intent {
                let intent = baseline.intent(candidate);
                if selected_intent
                    .as_ref()
                    .is_some_and(|known| known != &intent)
                {
                    evidence.status = BaselineStatus::Ambiguous;
                    return (None, evidence);
                }
                selected_intent = Some(intent);
            }
            selected = Some(baseline);
            if index == last_index {
                break;
            }
        }
        (selected, evidence)
    }

    #[must_use]
    pub fn with_observed(&self, observed: &Self) -> Self {
        let mut history = observed.clone();
        history.fallback = Arc::clone(&self.tables);
        // Both sides' bindings are visible; `self`'s are shared, not copied.
        if !observed.fallback_strings.is_empty() {
            history.observed_strings = Arc::new(union(
                &observed.observed_strings,
                &observed.fallback_strings,
            ));
        }
        history.fallback_strings = if self.fallback_strings.is_empty() {
            Arc::clone(&self.observed_strings)
        } else {
            Arc::new(union(&self.observed_strings, &self.fallback_strings))
        };
        history
    }

    #[cfg(test)]
    pub fn record(
        &mut self,
        file_path: &str,
        version: u32,
        root: &Kv3Value,
    ) -> Result<bool, String> {
        self.record_snapshot(file_path, version, &VdataSnapshot::new(file_path, root)?)
    }

    pub fn record_snapshot(
        &mut self,
        file_path: &str,
        version: u32,
        snapshot: &VdataSnapshot,
    ) -> Result<bool, String> {
        fn combine(old: &[FingerprintChange], next: &mut Vec<FingerprintChange>) {
            let mut values = BTreeMap::new();
            apply_changes(&mut values, old);
            apply_changes(&mut values, next);
            *next = map_changes(&BTreeMap::new(), &values);
        }

        let VdataSnapshot {
            discovery,
            exact,
            fields,
            bindings,
        } = snapshot;
        let new: Vec<_> = bindings
            .iter()
            .map(|(&key, &value)| (key, value))
            .filter(|pair| !self.has_binding(pair))
            .collect();
        let bindings_changed = !new.is_empty();
        if bindings_changed {
            let strings = Arc::make_mut(&mut self.observed_strings);
            strings.extend(new);
            strings.sort_unstable();
        }
        let table = Arc::make_mut(&mut self.tables)
            .entry(normalize_path(file_path).into_owned())
            .or_insert_with(|| TableHistory {
                exact: true,
                builds: Vec::new(),
            });
        if !table.exact {
            return Err("Observed history must use exact fingerprints".into());
        }
        let mut previous_rows = BTreeMap::new();
        let mut previous_exact = BTreeMap::new();
        let mut previous_fields = BTreeMap::new();
        for build in &table.builds {
            apply_changes(&mut previous_rows, &build.rows);
            apply_changes(&mut previous_exact, &build.exact_rows);
            apply_changes(&mut previous_fields, &build.fields);
        }
        if &previous_exact == exact && &previous_fields == fields {
            return Ok(bindings_changed);
        }
        table.builds.push(BuildDelta {
            version,
            rows: map_changes(&previous_rows, discovery),
            exact_rows: map_changes(&previous_exact, exact),
            fields: map_changes(&previous_fields, fields),
        });
        // Compact the retained prefix into one complete snapshot, keeping the latest 64 changes.
        if table.builds.len() > 64 {
            let oldest = table.builds.remove(0);
            let next = &mut table.builds[0];
            combine(&oldest.rows, &mut next.rows);
            combine(&oldest.exact_rows, &mut next.exact_rows);
            combine(&oldest.fields, &mut next.fields);
        }
        Ok(true)
    }

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut output = MAGIC.to_vec();
        push_u32(&mut output, self.tables.len())?;
        for (path, table) in self.tables.iter() {
            if !table.exact {
                return Err("Approximate history cannot be written as exact history".into());
            }
            push_string(&mut output, path)?;
            push_u32(&mut output, table.builds.len())?;
            for build in &table.builds {
                push_u32_value(&mut output, build.version);
                push_changes(&mut output, &build.rows)?;
                push_changes(&mut output, &build.exact_rows)?;
                push_changes(&mut output, &build.fields)?;
            }
        }
        if self.fallback_strings.is_empty() {
            write_string_bindings(&mut output, &self.observed_strings)?;
        } else {
            write_string_bindings(
                &mut output,
                &union(&self.observed_strings, &self.fallback_strings),
            )?;
        }
        Ok(output)
    }
}

impl VdataBaselineMatch {
    #[must_use]
    pub fn contains_row(&self, row_name: &str) -> bool {
        self.rows.contains_key(&row_key(row_name))
    }

    #[must_use]
    pub fn row_matches(&self, row_name: &str, value: &Kv3Value) -> bool {
        if !self.exact && contains_double(value) {
            return false;
        }
        self.rows
            .get(&row_key(row_name))
            .is_some_and(|known| *known == value_fingerprint(value, FingerprintMode::Exact))
    }

    #[must_use]
    pub fn field_matches(&self, row_name: &str, path: &[Kv3Seg], value: &Kv3Value) -> bool {
        if !self.exact && contains_double(value) {
            return false;
        }
        self.fields
            .get(&field_key(row_name, path))
            .is_some_and(|known| *known == value_fingerprint(value, FingerprintMode::Exact))
    }

    fn intent(&self, candidate: &CandidateIntent) -> Vec<Option<bool>> {
        candidate
            .rows
            .iter()
            .map(|(key, value, double)| {
                self.rows
                    .get(key)
                    .map(|known| (self.exact || !double) && known == value)
            })
            .chain(candidate.fields.iter().map(|(key, value, double)| {
                self.fields
                    .get(key)
                    .map(|known| (self.exact || !double) && known == value)
            }))
            .collect()
    }
}

fn contains_double(value: &Kv3Value) -> bool {
    match value {
        Kv3Value::Double(_) => true,
        Kv3Value::Array(values) => values.iter().any(contains_double),
        Kv3Value::Object(fields) => fields
            .iter()
            .filter(|(key, _)| !key.eq_ignore_ascii_case("_editor"))
            .any(|(_, value)| contains_double(value)),
        _ => false,
    }
}

/// Encodes historical full-table snapshots into a delta-compressed fingerprint index.
/// This is public so the repository's maintenance utility can refresh the embedded asset.
pub fn encode_history_index(tables: &[(String, Vec<(u32, Kv3Value)>)]) -> Result<Vec<u8>, String> {
    let mut output = Vec::new();
    output.extend_from_slice(MAGIC);
    push_u32(&mut output, tables.len())?;
    let mut strings = StringBindings::new();
    for (path, snapshots) in tables {
        push_string(&mut output, path)?;
        push_u32(&mut output, snapshots.len())?;
        let mut previous_rows = BTreeMap::new();
        let mut previous_exact_rows = BTreeMap::new();
        let mut previous_fields = BTreeMap::new();
        for (version, root) in snapshots {
            strings.extend(string_bindings(path, root));
            let rows = row_fingerprints(root, FingerprintMode::Discovery).ok_or_else(|| {
                format!("Historical {path} build {version} root is not an object")
            })?;
            let exact_rows = row_fingerprints(root, FingerprintMode::Exact).ok_or_else(|| {
                format!("Historical {path} build {version} root is not an object")
            })?;
            let fields = field_fingerprints(root, FingerprintMode::Exact).ok_or_else(|| {
                format!("Historical {path} build {version} root is not an object")
            })?;
            push_u32_value(&mut output, *version);
            push_changes(&mut output, &map_changes(&previous_rows, &rows))?;
            push_changes(&mut output, &map_changes(&previous_exact_rows, &exact_rows))?;
            push_changes(&mut output, &map_changes(&previous_fields, &fields))?;
            previous_rows = rows;
            previous_exact_rows = exact_rows;
            previous_fields = fields;
        }
    }
    strings.sort_unstable();
    strings.dedup();
    write_string_bindings(&mut output, &strings)?;
    Ok(output)
}

fn table_binding_hasher(file_path: &str) -> Sha256 {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, normalize_path(file_path).as_bytes());
    hasher
}

fn binding_key_with_prefix(prefix: &Sha256, field: Fingerprint) -> Fingerprint {
    let mut hasher = prefix.clone();
    hash_part(&mut hasher, &field);
    hasher.finalize().into()
}

fn string_binding_key(file_path: &str, field: Fingerprint) -> Fingerprint {
    binding_key_with_prefix(&table_binding_hasher(file_path), field)
}

fn string_bindings(file_path: &str, root: &Kv3Value) -> BTreeMap<Fingerprint, Fingerprint> {
    fn visit(
        prefix: &Sha256,
        row: &str,
        value: &Kv3Value,
        path: &mut Vec<Kv3Seg>,
        output: &mut BTreeMap<Fingerprint, Fingerprint>,
    ) {
        match value {
            Kv3Value::Object(fields) => {
                for (key, value) in fields {
                    if key.eq_ignore_ascii_case("_editor") {
                        continue;
                    }
                    path.push(Kv3Seg::Key(key.clone()));
                    visit(prefix, row, value, path, output);
                    path.pop();
                }
            }
            Kv3Value::String(_) => {
                output.insert(
                    binding_key_with_prefix(prefix, field_key(row, path)),
                    value_fingerprint(value, FingerprintMode::Exact),
                );
            }
            _ => {}
        }
    }
    let mut output = BTreeMap::new();
    if let Kv3Value::Object(rows) = root {
        let prefix = table_binding_hasher(file_path);
        let mut path = Vec::new();
        for (row, value) in rows {
            path.clear();
            visit(&prefix, row, value, &mut path, &mut output);
        }
    }
    output
}

fn union(a: &[(Fingerprint, Fingerprint)], b: &[(Fingerprint, Fingerprint)]) -> StringBindings {
    let mut all = Vec::with_capacity(a.len() + b.len());
    all.extend_from_slice(a);
    all.extend_from_slice(b);
    all.sort_unstable();
    all.dedup();
    all
}

/// `bindings` is sorted, so each key's values are adjacent and in order.
fn write_string_bindings(output: &mut Vec<u8>, bindings: &StringBindings) -> Result<(), String> {
    let groups: Vec<_> = bindings.chunk_by(|a, b| a.0 == b.0).collect();
    push_u32(output, groups.len())?;
    for group in groups {
        output.extend_from_slice(&group[0].0);
        push_u32(output, group.len())?;
        for (_, value) in group {
            output.extend_from_slice(value);
        }
    }
    Ok(())
}

fn row_fingerprints(
    root: &Kv3Value,
    mode: FingerprintMode,
) -> Option<BTreeMap<Fingerprint, Fingerprint>> {
    let Kv3Value::Object(rows) = root else {
        return None;
    };
    Some(
        rows.iter()
            .map(|(name, value)| (row_key(name), value_fingerprint(value, mode)))
            .collect(),
    )
}

fn field_fingerprints(
    root: &Kv3Value,
    mode: FingerprintMode,
) -> Option<BTreeMap<Fingerprint, Fingerprint>> {
    let Kv3Value::Object(rows) = root else {
        return None;
    };
    let mut fields = BTreeMap::new();
    let mut path = Vec::new();
    for (row_name, row) in rows {
        path.clear();
        collect_field_fingerprints(row_name, row, &mut path, &mut fields, mode);
    }
    Some(fields)
}

fn collect_field_fingerprints(
    row_name: &str,
    value: &Kv3Value,
    path: &mut Vec<Kv3Seg>,
    output: &mut BTreeMap<Fingerprint, Fingerprint>,
    mode: FingerprintMode,
) {
    if let Kv3Value::Object(fields) = value {
        for (key, child) in fields {
            if key.eq_ignore_ascii_case("_editor") {
                continue;
            }
            path.push(Kv3Seg::Key(key.clone()));
            collect_field_fingerprints(row_name, child, path, output, mode);
            path.pop();
        }
    } else {
        output.insert(field_key(row_name, path), value_fingerprint(value, mode));
    }
}

fn row_key(row_name: &str) -> Fingerprint {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, b"row");
    hash_part_ascii_lower(&mut hasher, row_name);
    hasher.finalize().into()
}

fn field_key(row_name: &str, path: &[Kv3Seg]) -> Fingerprint {
    let mut hasher = Sha256::new();
    hash_part(&mut hasher, b"field");
    hash_part_ascii_lower(&mut hasher, row_name);
    for segment in path {
        match segment {
            Kv3Seg::Key(key) => {
                hash_part(&mut hasher, b"key");
                hash_part_ascii_lower(&mut hasher, key);
            }
            Kv3Seg::Index(index) => {
                hash_part(&mut hasher, b"index");
                hash_part(&mut hasher, &index.to_le_bytes());
            }
        }
    }
    hasher.finalize().into()
}

fn value_fingerprint(value: &Kv3Value, mode: FingerprintMode) -> Fingerprint {
    let mut hasher = Sha256::new();
    hash_value(&mut hasher, value, mode);
    hasher.finalize().into()
}

fn hash_value(hasher: &mut Sha256, value: &Kv3Value, mode: FingerprintMode) {
    match value {
        Kv3Value::Null => hash_part(hasher, b"null"),
        Kv3Value::Bool(value) => hash_parts_into(hasher, &[b"bool", &[u8::from(*value)]]),
        Kv3Value::Int(value) => hash_parts_into(hasher, &[b"int", &value.to_le_bytes()]),
        Kv3Value::UInt(value) => hash_parts_into(hasher, &[b"uint", &value.to_le_bytes()]),
        Kv3Value::Double(value) => {
            // Compiler noise can identify a likely build, but cannot prove an edit was absent.
            let value = match mode {
                FingerprintMode::Discovery => canonical_double(*value),
                FingerprintMode::Exact => *value,
            };
            hash_parts_into(hasher, &[b"double", &value.to_bits().to_le_bytes()]);
        }
        Kv3Value::String(value) => hash_parts_into(hasher, &[b"string", value.as_bytes()]),
        Kv3Value::Binary(value) => hash_parts_into(hasher, &[b"binary", value]),
        Kv3Value::Array(values) => {
            hash_part(hasher, b"array");
            hash_part(hasher, &values.len().to_le_bytes());
            for value in values {
                hash_value(hasher, value, mode);
            }
        }
        Kv3Value::Object(fields) => {
            hash_part(hasher, b"object");
            let mut fields = fields
                .iter()
                .filter(|(key, _)| !key.eq_ignore_ascii_case("_editor"))
                .collect::<Vec<_>>();
            fields.sort_by(|(left, _), (right, _)| cmp_ascii_ci(left, right));
            hash_part(hasher, &fields.len().to_le_bytes());
            for (key, value) in fields {
                hash_part_ascii_lower(hasher, key);
                hash_value(hasher, value, mode);
            }
        }
    }
}

fn canonical_double(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let exponent = value.abs().log10().floor() as i32;
    let scale = 10f64.powi(2 - exponent);
    (value * scale).round() / scale
}

fn hash_parts_into(hasher: &mut Sha256, parts: &[&[u8]]) {
    for part in parts {
        hash_part(hasher, part);
    }
}

fn hash_part(hasher: &mut Sha256, part: &[u8]) {
    hasher.update(part.len().to_le_bytes());
    hasher.update(part);
}

fn hash_part_ascii_lower(hasher: &mut Sha256, value: &str) {
    let bytes = value.as_bytes();
    hasher.update(bytes.len().to_le_bytes());
    if !bytes.iter().any(u8::is_ascii_uppercase) {
        hasher.update(bytes);
        return;
    }
    let mut buf = [0u8; 128];
    for chunk in bytes.chunks(buf.len()) {
        for (dst, &src) in buf[..chunk.len()].iter_mut().zip(chunk) {
            *dst = src.to_ascii_lowercase();
        }
        hasher.update(&buf[..chunk.len()]);
    }
}

fn cmp_ascii_ci(left: &str, right: &str) -> Ordering {
    left.bytes()
        .map(|b| b.to_ascii_lowercase())
        .cmp(right.bytes().map(|b| b.to_ascii_lowercase()))
}

fn map_changes(
    previous: &BTreeMap<Fingerprint, Fingerprint>,
    current: &BTreeMap<Fingerprint, Fingerprint>,
) -> Vec<FingerprintChange> {
    let keys = previous
        .keys()
        .chain(current.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    keys.into_iter()
        .filter_map(|key| {
            let previous = previous.get(&key);
            let current = current.get(&key);
            (previous != current).then(|| FingerprintChange {
                key,
                value: current.copied(),
            })
        })
        .collect()
}

fn apply_changes(values: &mut BTreeMap<Fingerprint, Fingerprint>, changes: &[FingerprintChange]) {
    for change in changes {
        if let Some(value) = change.value {
            values.insert(change.key, value);
        } else {
            values.remove(&change.key);
        }
    }
}

fn push_changes(output: &mut Vec<u8>, changes: &[FingerprintChange]) -> Result<(), String> {
    push_u32(output, changes.len())?;
    for change in changes {
        output.extend_from_slice(&change.key);
        output.push(u8::from(change.value.is_some()));
        if let Some(value) = change.value {
            output.extend_from_slice(&value);
        }
    }
    Ok(())
}

fn push_string(output: &mut Vec<u8>, value: &str) -> Result<(), String> {
    push_u32(output, value.len())?;
    output.extend_from_slice(value.as_bytes());
    Ok(())
}

fn push_u32(output: &mut Vec<u8>, value: usize) -> Result<(), String> {
    let value = u32::try_from(value).map_err(|_| "VData history index is too large".to_string())?;
    push_u32_value(output, value);
    Ok(())
}

fn push_u32_value(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn normalize_path(path: &str) -> Cow<'_, str> {
    if !path.bytes().any(|b| b == b'\\' || b.is_ascii_uppercase()) {
        return Cow::Borrowed(path);
    }
    Cow::Owned(path.replace('\\', "/").to_ascii_lowercase())
}

trait HistoryBytes {
    fn remaining_len(&self) -> usize;
    fn magic(&mut self) -> Result<[u8; 8], String>;
    fn u32(&mut self) -> Result<u32, String>;
    fn fingerprint(&mut self) -> Result<Fingerprint, String>;
    fn take_u8(&mut self) -> Result<u8, String>;
    fn string(&mut self) -> Result<String, String>;
    fn finish_empty(self) -> Result<bool, String>;

    fn changes(&mut self) -> Result<Vec<FingerprintChange>, String> {
        let count = self.u32()? as usize;
        if count > self.remaining_len() / (FINGERPRINT_SIZE + 1) {
            return Err("VData history change count exceeds its payload".into());
        }
        let mut changes = Vec::with_capacity(count);
        for _ in 0..count {
            let key = self.fingerprint()?;
            let value = match self.take_u8()? {
                0 => None,
                1 => Some(self.fingerprint()?),
                _ => return Err("VData history index contains an invalid change tag".to_string()),
            };
            changes.push(FingerprintChange { key, value });
        }
        Ok(changes)
    }
}

struct Reader<'a> {
    remaining: &'a [u8],
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { remaining: bytes }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        if self.remaining.len() < count {
            return Err("VData history index is truncated".to_string());
        }
        let (value, remaining) = self.remaining.split_at(count);
        self.remaining = remaining;
        Ok(value)
    }
}

impl HistoryBytes for Reader<'_> {
    fn remaining_len(&self) -> usize {
        self.remaining.len()
    }

    fn magic(&mut self) -> Result<[u8; 8], String> {
        self.take(MAGIC.len())?
            .try_into()
            .map_err(|_| "VData history index is truncated".to_string())
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes: [u8; 4] = self
            .take(4)?
            .try_into()
            .map_err(|_| "VData history index is truncated".to_string())?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn fingerprint(&mut self) -> Result<Fingerprint, String> {
        self.take(FINGERPRINT_SIZE)?
            .try_into()
            .map_err(|_| "VData history index is truncated".to_string())
    }

    fn take_u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.u32()? as usize;
        String::from_utf8(self.take(length)?.to_vec())
            .map_err(|_| "VData history index contains invalid UTF-8".to_string())
    }

    fn finish_empty(self) -> Result<bool, String> {
        Ok(self.remaining.is_empty())
    }
}

struct StreamReader<R> {
    inner: R,
    remaining: usize,
}

impl<R: Read> StreamReader<R> {
    fn new(inner: R, remaining: usize) -> Self {
        Self { inner, remaining }
    }

    fn read_exact_buf(&mut self, buf: &mut [u8]) -> Result<(), String> {
        if self.remaining < buf.len() {
            return Err("VData history index is truncated".to_string());
        }
        self.inner
            .read_exact(buf)
            .map_err(|_| "VData history index is truncated".to_string())?;
        self.remaining -= buf.len();
        Ok(())
    }
}

impl<R: Read> HistoryBytes for StreamReader<R> {
    fn remaining_len(&self) -> usize {
        self.remaining
    }

    fn magic(&mut self) -> Result<[u8; 8], String> {
        let mut buf = [0u8; 8];
        self.read_exact_buf(&mut buf)?;
        Ok(buf)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let mut buf = [0u8; 4];
        self.read_exact_buf(&mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    fn fingerprint(&mut self) -> Result<Fingerprint, String> {
        let mut buf = [0u8; FINGERPRINT_SIZE];
        self.read_exact_buf(&mut buf)?;
        Ok(buf)
    }

    fn take_u8(&mut self) -> Result<u8, String> {
        let mut buf = [0u8; 1];
        self.read_exact_buf(&mut buf)?;
        Ok(buf[0])
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.u32()? as usize;
        if length > self.remaining {
            return Err("VData history index is truncated".to_string());
        }
        let mut buf = vec![0u8; length];
        self.read_exact_buf(&mut buf)?;
        String::from_utf8(buf).map_err(|_| "VData history index contains invalid UTF-8".to_string())
    }

    fn finish_empty(mut self) -> Result<bool, String> {
        if self.remaining != 0 {
            return Ok(false);
        }
        let mut extra = [0u8; 1];
        match self.inner.read(&mut extra) {
            Ok(0) => Ok(true),
            Ok(_) => Ok(false),
            Err(err) => Err(format!(
                "VData history index decompression failed at tail: {err}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(cooldown: i64, stamina: i64) -> Kv3Value {
        Kv3Value::Object(vec![
            (
                "ability_celeste".to_string(),
                Kv3Value::Object(vec![("cooldown".to_string(), Kv3Value::Int(cooldown))]),
            ),
            (
                "upgrade_improved_stamina".to_string(),
                Kv3Value::Object(vec![("value".to_string(), Kv3Value::Int(stamina))]),
            ),
        ])
    }

    #[test]
    fn string_bindings_survive_compaction_roundtrip_and_remain_scoped_to_table_and_row() {
        let path = "scripts/heroes.vdata_c";
        let row = "hero_copper";
        let mut history = VdataHistoryIndex::default();
        for version in 1..=70 {
            let root = Kv3Value::Object(vec![(
                row.into(),
                Kv3Value::Object(vec![(
                    "m_strModelName".into(),
                    Kv3Value::String(format!("models/version_{version}.vmdl")),
                )]),
            )]);
            assert!(history.record(path, version, &root).unwrap());
        }
        let restored = VdataHistoryIndex::from_bytes(&history.to_bytes().unwrap()).unwrap();
        assert!(restored.observed_string_field(
            path,
            row,
            "m_strModelName",
            "models/version_1.vmdl"
        ));
        assert!(restored.observed_string_field(
            path,
            row,
            "m_strModelName",
            "models/version_70.vmdl"
        ));
        assert!(!restored.observed_string_field(
            "scripts/other.vdata_c",
            row,
            "m_strModelName",
            "models/version_1.vmdl"
        ));
        assert!(!restored.observed_string_field(
            path,
            "hero_other",
            "m_strModelName",
            "models/version_1.vmdl"
        ));
        assert!(!restored.observed_string_field(
            path,
            row,
            "m_strModelName",
            "models/version_71.vmdl"
        ));
    }

    #[test]
    fn exact_v2_bindings_upgrade_to_durable_history() {
        let root = Kv3Value::Object(vec![(
            "hero_copper".into(),
            Kv3Value::Object(vec![(
                "m_strModelName".into(),
                Kv3Value::String("models/original.vmdl".into()),
            )]),
        )]);
        let mut bytes =
            encode_history_index(&[("scripts/heroes.vdata_c".into(), vec![(1, root)])]).unwrap();
        // One v3 ledger entry: count, key, value count, value.
        bytes.truncate(bytes.len() - 72);
        bytes[..8].copy_from_slice(EXACT_MAGIC);
        let history = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        let restored = VdataHistoryIndex::from_bytes(&history.to_bytes().unwrap()).unwrap();
        assert!(restored.observed_string_field(
            "scripts/heroes.vdata_c",
            "hero_copper",
            "m_strModelName",
            "models/original.vmdl"
        ));
        assert_eq!(&history.to_bytes().unwrap()[..8], MAGIC);
    }

    #[test]
    fn round_trips_and_matches_the_closest_baseline() {
        let path = "scripts/abilities.vdata_c";
        // Repeat rows so this small fixture meets the same confidence threshold as production.
        let mut candidate_rows = match root(32, 100) {
            Kv3Value::Object(rows) => rows,
            _ => unreachable!(),
        };
        for index in 0..40 {
            candidate_rows.push((format!("unchanged_{index}"), Kv3Value::Int(index)));
        }
        let mut snapshots = Vec::new();
        for (version, cooldown) in [(100, 30), (101, 32), (102, 34)] {
            let mut rows = match root(cooldown, 1) {
                Kv3Value::Object(rows) => rows,
                _ => unreachable!(),
            };
            for index in 0..40 {
                rows.push((format!("unchanged_{index}"), Kv3Value::Int(index)));
            }
            snapshots.push((version, Kv3Value::Object(rows)));
        }
        let bytes = encode_history_index(&[(path.to_string(), snapshots)]).unwrap();
        let index = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        let baseline = index
            .match_baseline(path, &Kv3Value::Object(candidate_rows))
            .unwrap();
        assert_eq!(baseline.build_version, 101);
        assert_eq!(baseline.changed_rows, 1);
        assert!(baseline.field_matches(
            "ability_celeste",
            &[Kv3Seg::Key("cooldown".to_string())],
            &Kv3Value::Int(32)
        ));
        assert!(!baseline.field_matches(
            "upgrade_improved_stamina",
            &[Kv3Seg::Key("value".to_string())],
            &Kv3Value::Int(100)
        ));
    }

    fn with_padding(value: f64) -> Kv3Value {
        let mut rows = vec![(
            "authored".into(),
            Kv3Value::Object(vec![("scale".into(), Kv3Value::Double(value))]),
        )];
        rows.extend((0..40).map(|index| (format!("padding_{index}"), Kv3Value::Int(index))));
        Kv3Value::Object(rows)
    }

    #[test]
    fn discovery_tolerance_never_discards_small_authored_double_edits() {
        let path = "scripts/example.vdata_c";
        let bytes = encode_history_index(&[(path.into(), vec![(1, with_padding(1.001))])]).unwrap();
        let history = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        let (baseline, evidence) = history.match_with_evidence(path, &with_padding(1.004));
        assert_eq!(evidence.status, BaselineStatus::Matched);
        let baseline = baseline.unwrap();
        assert!(!baseline.row_matches("authored", with_padding(1.004).get("authored").unwrap()));
        assert!(!baseline.field_matches(
            "authored",
            &[Kv3Seg::Key("scale".into())],
            &Kv3Value::Double(1.004)
        ));
        assert!(baseline.field_matches(
            "authored",
            &[Kv3Seg::Key("scale".into())],
            &Kv3Value::Double(1.001)
        ));
    }

    #[test]
    fn tied_builds_are_accepted_only_when_they_agree_on_authored_changes() {
        let path = "scripts/example.vdata_c";
        let bytes = encode_history_index(&[(
            path.into(),
            vec![(1, with_padding(1.001)), (2, with_padding(1.004))],
        )])
        .unwrap();
        let history = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        let (baseline, evidence) = history.match_with_evidence(path, &with_padding(1.004));
        assert!(baseline.is_none());
        assert_eq!(evidence.status, BaselineStatus::Ambiguous);
        assert_eq!(evidence.build_versions, vec![1, 2]);
        let (baseline, evidence) = history.match_with_evidence(path, &with_padding(1.003));
        assert!(baseline.is_some());
        assert_eq!(evidence.status, BaselineStatus::Matched);
        assert_eq!(evidence.build_versions, vec![1, 2]);
    }

    #[test]
    fn legacy_history_can_discover_builds_but_cannot_prove_double_values_unchanged() {
        let path = "scripts/example.vdata_c";
        let root = with_padding(1.001);
        let mut bytes = LEGACY_MAGIC.to_vec();
        push_u32(&mut bytes, 1).unwrap();
        push_string(&mut bytes, path).unwrap();
        push_u32(&mut bytes, 1).unwrap();
        push_u32_value(&mut bytes, 1);
        push_changes(
            &mut bytes,
            &map_changes(
                &BTreeMap::new(),
                &row_fingerprints(&root, FingerprintMode::Discovery).unwrap(),
            ),
        )
        .unwrap();
        push_changes(
            &mut bytes,
            &map_changes(
                &BTreeMap::new(),
                &field_fingerprints(&root, FingerprintMode::Discovery).unwrap(),
            ),
        )
        .unwrap();
        let history = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        let (baseline, evidence) = history.match_with_evidence(path, &root);
        assert_eq!(evidence.status, BaselineStatus::LegacyApproximate);
        let baseline = baseline.unwrap();
        assert!(!baseline.row_matches("authored", root.get("authored").unwrap()));
        assert!(!baseline.field_matches(
            "authored",
            &[Kv3Seg::Key("scale".into())],
            &Kv3Value::Double(1.001)
        ));
        assert!(baseline.row_matches("padding_1", &Kv3Value::Int(1)));
        assert!(VdataHistoryIndex::embedded().tables.len() >= 2);
    }

    #[test]
    fn malformed_history_is_rejected_without_large_allocations() {
        let mut bytes = MAGIC.to_vec();
        bytes.extend(u32::MAX.to_le_bytes());
        assert!(VdataHistoryIndex::from_bytes(&bytes).is_err());
        for length in 0..8 {
            assert!(VdataHistoryIndex::from_bytes(&MAGIC[..length]).is_err());
        }
    }

    #[test]
    fn observed_history_round_trips_and_compacts_retained_deltas() {
        let path = "scripts/example.vdata_c";
        let mut history = VdataHistoryIndex::default();
        for version in 0..70 {
            assert!(
                history
                    .record(path, version, &with_padding(f64::from(version)))
                    .unwrap()
            );
        }
        assert!(!history.record(path, 70, &with_padding(69.0)).unwrap());
        let bytes = history.to_bytes().unwrap();
        let restored = VdataHistoryIndex::from_bytes(&bytes).unwrap();
        assert_eq!(restored.tables[path].builds.len(), 64);
        for version in 6..70 {
            let baseline = restored
                .match_baseline(path, &with_padding(f64::from(version)))
                .unwrap();
            assert_eq!(baseline.build_version, version);
            assert!(baseline.field_matches(
                "authored",
                &[Kv3Seg::Key("scale".into())],
                &Kv3Value::Double(f64::from(version))
            ));
        }
        assert!(VdataHistoryIndex::embedded().to_bytes().is_err());
    }

    #[test]
    fn observed_and_embedded_candidates_cannot_disagree_silently() {
        let path = "scripts/example.vdata_c";
        let mut older = VdataHistoryIndex::default();
        older.record(path, 1, &with_padding(1.001)).unwrap();
        let mut newer = VdataHistoryIndex::default();
        newer.record(path, 2, &with_padding(1.004)).unwrap();
        let combined = older.with_observed(&newer);
        let (baseline, evidence) = combined.match_with_evidence(path, &with_padding(1.004));
        assert!(baseline.is_none());
        assert_eq!(evidence.status, BaselineStatus::Ambiguous);
        assert_eq!(evidence.build_versions, vec![1, 2]);
        let combined = older.with_observed(&VdataHistoryIndex::default());
        assert_eq!(
            combined
                .match_baseline(path, &with_padding(1.001))
                .unwrap()
                .build_version,
            1
        );
        older.record(path, 2, &with_padding(1.004)).unwrap();
        let mut current = VdataHistoryIndex::default();
        current.record(path, 3, &with_padding(50.0)).unwrap();
        let (baseline, evidence) = older
            .with_observed(&current)
            .match_with_evidence(path, &with_padding(1.004));
        assert!(baseline.is_none());
        assert_eq!(evidence.status, BaselineStatus::Ambiguous);
        assert_eq!(evidence.build_versions, vec![1, 2]);
    }

    // The string bindings used to be a `BTreeMap<key, BTreeSet<value>>`; the
    // tests below keep that model beside the flat sorted list and compare.
    type Model = BTreeMap<Fingerprint, BTreeSet<Fingerprint>>;

    fn fp(n: u8) -> Fingerprint {
        [n; FINGERPRINT_SIZE]
    }

    fn flatten(model: &Model) -> StringBindings {
        model
            .iter()
            .flat_map(|(key, values)| values.iter().map(move |value| (*key, *value)))
            .collect()
    }

    fn model_union(a: &Model, b: &Model) -> Model {
        let mut out = a.clone();
        for (key, values) in b {
            out.entry(*key).or_default().extend(values);
        }
        out
    }

    /// The old writer: one key, its count and its values, in map order.
    fn old_bindings_bytes(model: &Model) -> Vec<u8> {
        let mut output = Vec::new();
        push_u32(&mut output, model.len()).unwrap();
        for (key, values) in model {
            output.extend_from_slice(key);
            push_u32(&mut output, values.len()).unwrap();
            for value in values {
                output.extend_from_slice(value);
            }
        }
        output
    }

    /// A current-format file with no tables whose binding section lists
    /// `groups` verbatim (duplicate keys allowed), and the old decode of it
    /// (a later duplicate key replaced the earlier set).
    fn exact_file(groups: &[(u8, &[u8])]) -> (Vec<u8>, Model) {
        let mut bytes = MAGIC.to_vec();
        push_u32_value(&mut bytes, 0);
        push_u32(&mut bytes, groups.len()).unwrap();
        let mut model = Model::new();
        for (key, values) in groups {
            bytes.extend_from_slice(&fp(*key));
            push_u32(&mut bytes, values.len()).unwrap();
            for value in *values {
                bytes.extend_from_slice(&fp(*value));
            }
            model.insert(fp(*key), values.iter().map(|value| fp(*value)).collect());
        }
        (bytes, model)
    }

    fn assert_matches_model(index: &VdataHistoryIndex, model: &Model) {
        let mut all = union(&index.observed_strings, &index.fallback_strings);
        all.dedup();
        assert_eq!(all, flatten(model));
        for key in 0..12 {
            for value in 0..12 {
                let pair = (fp(key), fp(value));
                let expected = model.get(&pair.0).is_some_and(|set| set.contains(&pair.1));
                assert_eq!(index.has_binding(&pair), expected, "{key} {value}");
            }
        }
    }

    #[test]
    fn flat_bindings_decode_combine_and_write_like_the_old_map() {
        // Key 1 appears twice: the old decode kept only the second set.
        let (base_bytes, base_model) =
            exact_file(&[(1, &[1, 2]), (2, &[3]), (1, &[4, 5]), (3, &[6, 7])]);
        assert_eq!(base_model[&fp(1)], BTreeSet::from([fp(4), fp(5)]));
        let base = VdataHistoryIndex::from_bytes(&base_bytes).unwrap();
        assert_eq!(*base.observed_strings, flatten(&base_model));
        assert_matches_model(&base, &base_model);
        assert_eq!(
            &base.to_bytes().unwrap()[12..],
            old_bindings_bytes(&base_model)
        );
        assert_eq!(
            base.to_bytes().unwrap(),
            base_bytes[..12]
                .iter()
                .copied()
                .chain(old_bindings_bytes(&base_model))
                .collect::<Vec<_>>()
        );

        // (2, 3) and (3, 7) are on both sides; (2, 8) and key 9 only here.
        let (observed_bytes, observed_model) = exact_file(&[(2, &[3, 8]), (3, &[7]), (9, &[10])]);
        let observed = VdataHistoryIndex::from_bytes(&observed_bytes).unwrap();
        let cases = [
            (observed, model_union(&observed_model, &base_model)),
            (VdataHistoryIndex::default(), base_model.clone()),
        ];
        for (observed, expected) in cases {
            let combined = base.with_observed(&observed);
            assert_matches_model(&combined, &expected);
            let mut old_bytes = MAGIC.to_vec();
            push_u32_value(&mut old_bytes, 0);
            old_bytes.extend(old_bindings_bytes(&expected));
            assert_eq!(combined.to_bytes().unwrap(), old_bytes);
            // Combining a combined index again still sees the same union.
            let again = VdataHistoryIndex::default().with_observed(&combined);
            assert_matches_model(&again, &expected);
            assert_eq!(again.to_bytes().unwrap(), old_bytes);
        }
        // An empty base adds nothing.
        let alone = VdataHistoryIndex::default().with_observed(&base);
        assert_matches_model(&alone, &base_model);
    }

    #[test]
    fn legacy_and_exact_decodes_carry_field_values_like_the_old_map() {
        let change = |key: u8, value: Option<u8>| FingerprintChange {
            key: fp(key),
            value: value.map(fp),
        };
        // The second table normalizes to the first one's path: the old decode
        // replaced the table but kept the bindings it had already carried.
        let tables: [(&str, Vec<Vec<FingerprintChange>>); 2] = [
            (
                "scripts/a.vdata_c",
                vec![
                    vec![change(1, Some(1)), change(2, Some(2)), change(3, None)],
                    vec![change(1, Some(1)), change(2, Some(4))],
                ],
            ),
            (
                "Scripts\\A.vdata_c",
                vec![vec![change(1, Some(1)), change(5, Some(6))]],
            ),
        ];
        for magic in [LEGACY_MAGIC, EXACT_MAGIC] {
            let mut bytes = magic.to_vec();
            push_u32_value(&mut bytes, 2);
            let mut model = Model::new();
            for (path, builds) in &tables {
                push_string(&mut bytes, path).unwrap();
                push_u32(&mut bytes, builds.len()).unwrap();
                for (version, fields) in builds.iter().enumerate() {
                    push_u32_value(&mut bytes, u32::try_from(version).unwrap());
                    push_changes(&mut bytes, &[]).unwrap();
                    if magic == EXACT_MAGIC {
                        push_changes(&mut bytes, &[]).unwrap();
                    }
                    push_changes(&mut bytes, fields).unwrap();
                    for field in fields {
                        if let Some(value) = field.value {
                            model
                                .entry(string_binding_key(path, field.key))
                                .or_default()
                                .insert(value);
                        }
                    }
                }
            }
            let index = VdataHistoryIndex::from_bytes(&bytes).unwrap();
            assert_eq!(index.tables.len(), 1);
            let strings = &*index.observed_strings;
            assert!(
                strings.windows(2).all(|pair| pair[0] < pair[1]),
                "sorted, unique"
            );
            assert_eq!(*strings, flatten(&model));
            assert_eq!(strings.len(), 4);
            assert!(index.fallback_strings.is_empty());
        }
    }

    #[test]
    fn recording_reports_new_bindings_like_the_old_map() {
        let path = "scripts/heroes.vdata_c";
        let table = |model: &str| {
            Kv3Value::Object(vec![(
                "hero_a".into(),
                Kv3Value::Object(vec![(
                    "m_strModelName".into(),
                    Kv3Value::String(model.into()),
                )]),
            )])
        };
        let (old, new) = (table("models/old.vmdl"), table("models/new.vmdl"));
        let mut embedded = VdataHistoryIndex::default();
        embedded.record(path, 1, &old).unwrap();
        // The table is already learned, so only the bindings decide the result.
        let mut observed = VdataHistoryIndex::default();
        observed.record(path, 1, &old).unwrap();
        observed.observed_strings = Arc::default();

        // Old model: the combined set held the embedded bindings, so
        // re-recording the same value inserted nothing.
        let mut combined = embedded.with_observed(&observed);
        let mut old_model = Model::new();
        for (key, value) in string_bindings(path, &old) {
            old_model.entry(key).or_default().insert(value);
        }
        assert_matches_model(&combined, &old_model);
        assert!(!combined.record(path, 1, &old).unwrap());
        assert!(combined.observed_strings.is_empty());
        assert!(combined.observed_string_field(
            path,
            "hero_a",
            "m_strModelName",
            "models/old.vmdl"
        ));
        assert!(!combined.observed_string_field(
            path,
            "hero_a",
            "m_strModelName",
            "models/new.vmdl"
        ));

        // Without the embedded binding the same record is new.
        let mut alone = VdataHistoryIndex::default().with_observed(&observed);
        assert!(alone.record(path, 1, &old).unwrap());
        assert!(!alone.record(path, 1, &old).unwrap());

        // A value in neither side is new and then known; the table changes too.
        assert!(combined.record(path, 2, &new).unwrap());
        assert!(combined.observed_string_field(
            path,
            "hero_a",
            "m_strModelName",
            "models/new.vmdl"
        ));
        let mut bytes_model = old_model;
        for (key, value) in string_bindings(path, &new) {
            bytes_model.entry(key).or_default().insert(value);
        }
        let written = combined.to_bytes().unwrap();
        let tail = old_bindings_bytes(&bytes_model);
        assert_eq!(&written[written.len() - tail.len()..], tail.as_slice());
        let restored = VdataHistoryIndex::from_bytes(&written).unwrap();
        assert_eq!(*restored.observed_strings, flatten(&bytes_model));
    }

    #[test]
    fn committed_packed_asset_decodes() {
        let asset_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(VDATA_HISTORY_ASSET_NAME);
        let packed = std::fs::read(&asset_path).unwrap();
        let decoded = decode_packed_lzma2(&packed).unwrap();
        assert!(decoded.tables.len() >= 2);
        assert!(Arc::ptr_eq(
            &VdataHistoryIndex::embedded(),
            &VdataHistoryIndex::embedded()
        ));
    }

    #[test]
    fn decode_packed_lzma2_rejects_malformed_headers_and_streams() {
        assert!(decode_packed_lzma2(&[0u8; 7]).is_err());

        let mut zero_len = Vec::new();
        zero_len.extend_from_slice(&0u32.to_le_bytes());
        zero_len.extend_from_slice(&8192u32.to_le_bytes());
        assert!(decode_packed_lzma2(&zero_len).is_err());

        let mut oversized_len = Vec::new();
        oversized_len.extend_from_slice(&((MAX_VDATA_HISTORY_RAW_BYTES as u32) + 1).to_le_bytes());
        oversized_len.extend_from_slice(&8192u32.to_le_bytes());
        assert!(decode_packed_lzma2(&oversized_len).is_err());

        let mut zero_dict = Vec::new();
        zero_dict.extend_from_slice(&64u32.to_le_bytes());
        zero_dict.extend_from_slice(&0u32.to_le_bytes());
        assert!(decode_packed_lzma2(&zero_dict).is_err());

        let mut oversized_dict = Vec::new();
        oversized_dict.extend_from_slice(&64u32.to_le_bytes());
        oversized_dict.extend_from_slice(&(MAX_VDATA_HISTORY_DICT_BYTES + 1).to_le_bytes());
        assert!(decode_packed_lzma2(&oversized_dict).is_err());

        let mut corrupt_stream = Vec::new();
        corrupt_stream.extend_from_slice(&64u32.to_le_bytes());
        corrupt_stream.extend_from_slice(&8192u32.to_le_bytes());
        corrupt_stream.extend_from_slice(b"not-valid-lzma2");
        assert!(decode_packed_lzma2(&corrupt_stream).is_err());
    }

    #[test]
    fn sync_signed_vdata_history_verifies_updates_and_preserves_valid_cache() {
        let dir = tempfile::tempdir().unwrap();
        let cache_path = dir.path().join("nested").join(VDATA_HISTORY_ASSET_NAME);
        let sig_path = dir.path().join("nested").join(VDATA_HISTORY_SIG_NAME);
        let asset_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(VDATA_HISTORY_ASSET_NAME);
        let real_packed = std::fs::read(&asset_path).unwrap();

        let sign = |bytes: &[u8], tag: &str| {
            let hash = crate::hex_lower(&Sha256::digest(bytes));
            format!("{tag}:{hash}")
        };
        let verify = |bytes: &[u8], sig: &str| -> Result<(), String> {
            let Some((_, hex)) = sig.split_once(':') else {
                return Err("malformed test signature".into());
            };
            if crate::hex_lower(&Sha256::digest(bytes)) == hex {
                Ok(())
            } else {
                Err("signature mismatch".into())
            }
        };

        // Missing cache: downloads & writes both `.lzma2` and `.minisig`.
        let sig_v1 = sign(&real_packed, "v1");
        let updated = sync_signed_vdata_history_at(
            &cache_path,
            &sig_path,
            || Ok(sig_v1.clone()),
            || Ok(real_packed.clone()),
            verify,
        )
        .unwrap();
        assert!(updated);
        assert!(has_valid_signed_vdata_history(
            &cache_path,
            &sig_path,
            verify
        ));

        // Same remote sig: skips `fetch_packed`.
        let updated = sync_signed_vdata_history_at(
            &cache_path,
            &sig_path,
            || Ok(sig_v1.clone()),
            || Err("fetch_packed must not run when sig matches".into()),
            verify,
        )
        .unwrap();
        assert!(!updated);

        // New remote sig with valid new payload updates cache.
        let sig_v2 = sign(&real_packed, "v2");
        let updated = sync_signed_vdata_history_at(
            &cache_path,
            &sig_path,
            || Ok(sig_v2.clone()),
            || Ok(real_packed.clone()),
            verify,
        )
        .unwrap();
        assert!(updated);
        assert_eq!(std::fs::read_to_string(&sig_path).unwrap(), sig_v2);

        // Invalid signature: returns Err and leaves existing valid cache untouched.
        let err = sync_signed_vdata_history_at(
            &cache_path,
            &sig_path,
            || Ok("v3:deadbeef".into()),
            || Ok(real_packed.clone()),
            verify,
        )
        .unwrap_err();
        assert!(err.contains("mismatch"), "unexpected err: {err}");
        assert_eq!(std::fs::read_to_string(&sig_path).unwrap(), sig_v2);
        assert!(has_valid_signed_vdata_history(
            &cache_path,
            &sig_path,
            verify
        ));

        // Valid signature over corrupt LZMA2 bytes: returns Err and leaves existing cache untouched.
        let corrupt = b"corrupt-lzma2-payload".to_vec();
        let corrupt_sig = sign(&corrupt, "v4");
        assert!(
            sync_signed_vdata_history_at(
                &cache_path,
                &sig_path,
                || Ok(corrupt_sig),
                || Ok(corrupt),
                verify,
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(&sig_path).unwrap(), sig_v2);
        assert_eq!(std::fs::read(&cache_path).unwrap(), real_packed);

        // Valid cache survives `remove_unverified_vdata_history`; tampered cache is removed.
        remove_unverified_vdata_history(&cache_path, &sig_path, verify);
        assert!(cache_path.exists() && sig_path.exists());
        std::fs::write(&cache_path, b"tampered").unwrap();
        remove_unverified_vdata_history(&cache_path, &sig_path, verify);
        assert!(!cache_path.exists() && !sig_path.exists());
    }
}
