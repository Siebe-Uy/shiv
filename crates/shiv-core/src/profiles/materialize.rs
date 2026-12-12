//! Live addons capture and idempotent Vault-backed profile materialization.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::addons::{self, AddonsError, PakKind};
use crate::complock;
use crate::fs_util::{
    is_dir_link, is_plain_filename, remove_dir_all_readonly, remove_file_readonly,
    same_file_identity, write_atomic,
};
use crate::game::GamePaths;
use crate::install::{InstallError, InstallPermit};
use crate::modprofile::{
    LocalBlobRef, LocalModRecord, LocalProfileState, ModProfileDoc, ModProfileError,
};
use crate::mount;
use crate::pak_slot;
use crate::profiles::{DEFAULT_ID, ProfileError, gameinfo, store, vault};
use crate::sidecar::{self, InstalledMod, Sidecar, Stamp};
use crate::timestamp::rfc3339_utc_now;
use crate::vanilla;

const SHARD_ARRAY_LEN: usize = addons::MAX_SHARDS as usize + 1;

/// Capture the current live state of `citadel/addons` (and any overflow
/// shards `addons2..=10`) plus `gameinfo.gi` overrides into profile `id`.
pub(crate) fn capture_live_into_profile(
    paths: &GamePaths,
    id: &str,
    _permit: InstallPermit<'_>,
) -> Result<ModProfileDoc, ProfileError> {
    if store::profile_file(paths, id).is_none() {
        return Err(ProfileError::Unknown);
    }
    let citadel = citadel_dir(paths)?;
    ensure_plain_shard_dirs(&paths.addons)?;

    let mut doc = match store::read_profile_doc(paths, id) {
        Ok(existing) => existing,
        Err(ProfileError::Unknown) => {
            ModProfileDoc::new(if id == DEFAULT_ID { "Default" } else { id })
        }
        Err(err) => return Err(err),
    };

    let known = collect_known_blobs(citadel, &doc);
    let captured_mods = capture_all_shards(citadel, &paths.addons, &known)?;
    let mut ext = doc.shiv_extension().unwrap_or_default();
    let (local_id, created_at, last_used) = match ext.local.take() {
        Some(prev) => (
            if prev.id.is_empty() {
                id.to_owned()
            } else {
                prev.id
            },
            prev.created_at,
            prev.last_used,
        ),
        None => (id.to_owned(), Some(rfc3339_utc_now()), None),
    };
    ext.local = Some(LocalProfileState {
        id: local_id,
        created_at,
        last_used,
        mods: captured_mods,
    });
    doc.set_shiv_extension(&ext)?;
    store::write_profile_doc(paths, id, &doc)?;

    if let Some(gi) = gameinfo::save_profile_gameinfo_for(paths, id, None)? {
        ext.gameinfo = Some(gi);
        doc.set_shiv_extension(&ext)?;
    }

    Ok(doc)
}

/// Idempotently materialize profile `id`'s mods, sidecars, overflow shards,
/// and `gameinfo.gi` overrides into `citadel/addons`.
pub(crate) fn materialize_profile(
    paths: &GamePaths,
    id: &str,
    _permit: InstallPermit<'_>,
) -> Result<(), ProfileError> {
    let citadel = citadel_dir(paths)?;
    ensure_plain_shard_dirs(&paths.addons)?;

    let doc = store::read_profile_doc(paths, id)?;
    let local_mods = doc
        .shiv_extension()
        .and_then(|s| s.local)
        .map_or_default(|l| l.mods);

    validate_profile_blobs(citadel, &local_mods)?;
    let plan = build_materialization_plan(&paths.addons, &local_mods)?;
    gameinfo::check_can_apply_target_gameinfo(paths, id)?;

    fs::create_dir_all(store::profiles_dir(paths))?;
    let sentinel = store::switching_sentinel(paths);
    write_atomic(&sentinel, id.as_bytes())?;

    fs::create_dir_all(&paths.addons)?;
    prune_all_shards(&paths.addons, &plan)?;

    materialize_planned_mods(citadel, &paths.addons, &local_mods, &plan)?;

    remove_empty_overflow_shards(&paths.addons);

    gameinfo::apply_target_gameinfo(paths, id)?;
    if paths.gameinfo.is_file() && !vanilla::is_active(paths) {
        let _ = mount::sync_shard_mounts(paths);
    }

    remove_if_exists(&sentinel)?;
    Ok(())
}

fn materialize_planned_mods(
    citadel: &Path,
    addons: &Path,
    local_mods: &[LocalModRecord],
    plan: &MaterializationPlan<'_>,
) -> Result<(), ProfileError> {
    let mut placed_slots: Vec<Vec<Option<PlacedBlob>>> = local_mods
        .iter()
        .map(|m| vec![None; m.blobs.len()])
        .collect();

    materialize_preslotted(citadel, addons, plan, &mut placed_slots)?;
    write_preslotted_sidecars(addons, local_mods, plan, &placed_slots)?;

    // Place CompLock unslotted mods and write their sidecars before allocating
    // non-CompLock slots so `pak_slot::free_slots` sees `.shiv/complock-*.json`.
    materialize_unslotted_pass(citadel, addons, local_mods, plan, &mut placed_slots, true)?;
    materialize_unslotted_pass(citadel, addons, local_mods, plan, &mut placed_slots, false)?;
    Ok(())
}

pub(crate) struct TempMaterializedDir {
    root: PathBuf,
    addons_dir: PathBuf,
}

impl TempMaterializedDir {
    fn create() -> io::Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let base = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let pid = std::process::id();
        for _ in 0..64 {
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = base.join(format!("shiv-export-{pid}-{nanos}-{seq}"));
            #[cfg_attr(
                not(unix),
                allow(unused_mut, reason = "mode() is only applied on Unix")
            )]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&root) {
                Ok(()) => {
                    let addons_dir = root.join("profile");
                    if let Err(err) = fs::create_dir(&addons_dir) {
                        let _ = fs::remove_dir(&root);
                        return Err(err);
                    }
                    return Ok(Self { root, addons_dir });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not allocate unique export temporary directory",
        ))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.addons_dir
    }
}

impl Drop for TempMaterializedDir {
    fn drop(&mut self) {
        let _ = remove_dir_all_readonly(&self.root);
    }
}

pub(crate) fn materialize_doc_into_temp(
    citadel: &Path,
    doc: &ModProfileDoc,
) -> Result<TempMaterializedDir, ProfileError> {
    let out = TempMaterializedDir::create()?;

    let local_mods = doc
        .shiv_extension()
        .and_then(|s| s.local)
        .map_or_default(|l| l.mods);

    if local_mods.is_empty() {
        return Ok(out);
    }

    validate_profile_blobs(citadel, &local_mods)?;
    let plan = build_materialization_plan(&out.addons_dir, &local_mods)?;
    materialize_planned_mods(citadel, &out.addons_dir, &local_mods, &plan)?;
    Ok(out)
}

pub(crate) fn citadel_dir(paths: &GamePaths) -> Result<&Path, ProfileError> {
    paths.addons.parent().ok_or_else(|| {
        ProfileError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "addons path has no parent directory",
        ))
    })
}

fn ensure_plain_shard_dirs(addons: &Path) -> Result<(), ProfileError> {
    for shard in 1..=addons::MAX_SHARDS {
        let Some(dir) = addons::shard_dir(addons, shard) else {
            continue;
        };
        match fs::symlink_metadata(&dir) {
            Ok(meta) if is_dir_link(&meta) || !meta.is_dir() => {
                return Err(ProfileError::ForeignLink(dir));
            }
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn is_plain_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_dir_link(&meta))
}

fn is_unmanaged_id(mod_id: &str) -> bool {
    mod_id.starts_with("file:")
}

fn is_complock_id(mod_id: &str) -> bool {
    mod_id.starts_with(complock::MOD_PREFIX)
}

fn is_valid_sidecar_id(mod_id: &str) -> bool {
    !mod_id.is_empty()
        && mod_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_reserved_shiv_json(stem: &str) -> bool {
    stem.eq_ignore_ascii_case("gameinfo")
        || stem.eq_ignore_ascii_case("interchange")
        || stem.eq_ignore_ascii_case("repair-prefs")
        || stem.eq_ignore_ascii_case("repair-resolutions")
}

fn shard_slot_index(shard: u32) -> Option<usize> {
    (1..=addons::MAX_SHARDS)
        .contains(&shard)
        .then(|| usize::try_from(shard).ok())
        .flatten()
}

#[derive(Clone, Copy)]
pub(crate) enum IngestMode {
    Copy,
    Move,
}

pub(crate) fn ingest_shards_into_records(
    citadel: &Path,
    shards: &[(u32, PathBuf)],
    mode: IngestMode,
) -> Result<Vec<LocalModRecord>, ProfileError> {
    ingest_shards_with_known(citadel, shards, mode, &[])
}

fn collect_known_blobs(citadel: &Path, doc: &ModProfileDoc) -> Vec<(PathBuf, String, u64)> {
    let Some(local) = doc.shiv_extension().and_then(|s| s.local) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for rec in local.mods {
        for b in rec.blobs {
            if let Some(dir_path) = vault::blob_path(citadel, &b.dir_blob)
                && let Ok(meta) = fs::symlink_metadata(&dir_path)
            {
                out.push((dir_path, b.dir_blob, meta.len()));
            }
            for chunk_sha in b.chunk_blobs {
                if let Some(chunk_path) = vault::blob_path(citadel, &chunk_sha)
                    && let Ok(meta) = fs::symlink_metadata(&chunk_path)
                {
                    out.push((chunk_path, chunk_sha, meta.len()));
                }
            }
        }
    }
    out
}

fn ingest_shards_with_known(
    citadel: &Path,
    shards: &[(u32, PathBuf)],
    mode: IngestMode,
    known: &[(PathBuf, String, u64)],
) -> Result<Vec<LocalModRecord>, ProfileError> {
    let mut records: Vec<LocalModRecord> = Vec::new();
    let mut managed_index: BTreeMap<String, usize> = BTreeMap::new();

    for (shard, dir) in shards {
        for installed in sidecar::group(dir) {
            capture_installed_mod(
                citadel,
                *shard,
                &installed,
                mode,
                known,
                &mut records,
                &mut managed_index,
            )?;
        }
    }

    Ok(records)
}

fn capture_all_shards(
    citadel: &Path,
    addons: &Path,
    known: &[(PathBuf, String, u64)],
) -> Result<Vec<LocalModRecord>, ProfileError> {
    let shards = addons::existing_shards(addons);
    ingest_shards_with_known(citadel, &shards, IngestMode::Copy, known)
}

fn ingest_blob(
    citadel: &Path,
    src: &Path,
    mode: IngestMode,
    known: &[(PathBuf, String, u64)],
) -> io::Result<vault::BlobMeta> {
    match mode {
        IngestMode::Copy => vault::ingest_copy_with_known(citadel, src, known),
        IngestMode::Move => vault::ingest_move(citadel, src),
    }
}

fn capture_installed_mod(
    citadel: &Path,
    shard: u32,
    installed: &InstalledMod,
    mode: IngestMode,
    known: &[(PathBuf, String, u64)],
    records: &mut Vec<LocalModRecord>,
    managed_index: &mut BTreeMap<String, usize>,
) -> Result<(), ProfileError> {
    let mut blobs = Vec::with_capacity(installed.vpks.len());
    for vpk in &installed.vpks {
        let dir_meta = ingest_blob(citadel, &vpk.file, mode, known)?;
        let mut chunk_blobs = Vec::with_capacity(vpk.chunks.len());
        let mut size_bytes = dir_meta.size_bytes;
        for chunk in &vpk.chunks {
            let chunk_meta = ingest_blob(citadel, chunk, mode, known)?;
            size_bytes = size_bytes.saturating_add(chunk_meta.size_bytes);
            chunk_blobs.push(chunk_meta.sha256);
        }
        blobs.push(LocalBlobRef {
            dir_blob: dir_meta.sha256,
            chunk_blobs,
            pak_number: vpk.pak.unwrap_or(0),
            shard,
            size_bytes,
        });
    }

    if let Some(sc) = &installed.sidecar
        && is_valid_sidecar_id(&sc.mod_id)
        && !is_reserved_shiv_json(&sc.mod_id)
    {
        if let Some(&idx) = managed_index.get(&sc.mod_id) {
            records[idx].enabled &= installed.is_enabled();
            records[idx].blobs.extend(blobs);
            return Ok(());
        }
        managed_index.insert(sc.mod_id.clone(), records.len());
        records.push(LocalModRecord {
            mod_id: sc.mod_id.clone(),
            name: sc.name.clone(),
            enabled: installed.is_enabled(),
            version: sc.version.clone(),
            version_label: sc.version_label.clone(),
            thumbnail_url: sc.thumbnail_url.clone(),
            nsfw: sc.nsfw,
            hero: sc.hero.clone(),
            category: sc.category.clone(),
            notes: sc.notes.clone(),
            source: sc.source.clone(),
            unverified: sc.unverified,
            files: sc.files.clone(),
            position_locked: sc.position_locked,
            blobs,
        });
        return Ok(());
    }

    let first_name = installed
        .vpks
        .first()
        .and_then(|v| v.file.file_name())
        .and_then(|n| n.to_str())
        .ok_or_else(|| AddonsError::NotAPak(PathBuf::from("unmanaged.vpk")))?;
    let stem = first_name
        .strip_suffix(addons::DISABLED_EXT)
        .unwrap_or(first_name);
    records.push(LocalModRecord {
        mod_id: format!("file:{stem}"),
        name: stem.to_owned(),
        enabled: installed.is_enabled(),
        version: None,
        version_label: None,
        thumbnail_url: None,
        nsfw: None,
        hero: None,
        category: None,
        notes: None,
        source: None,
        unverified: None,
        files: None,
        position_locked: None,
        blobs,
    });
    Ok(())
}

fn validate_vault_blob(citadel: &Path, sha: &str) -> Result<PathBuf, ProfileError> {
    let path = vault::blob_path(citadel, sha).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid vault blob digest {sha:?}"),
        )
    })?;
    let meta = fs::symlink_metadata(&path)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("vault blob {} is not a regular file", path.display()),
        )
        .into());
    }
    Ok(path)
}

fn validate_profile_blobs(citadel: &Path, mods: &[LocalModRecord]) -> Result<(), ProfileError> {
    for rec in mods {
        if !is_unmanaged_id(&rec.mod_id)
            && (!is_valid_sidecar_id(&rec.mod_id) || is_reserved_shiv_json(&rec.mod_id))
        {
            return Err(ModProfileError::InvalidModRef(format!(
                "invalid or reserved mod id {:?}",
                rec.mod_id
            ))
            .into());
        }
        for blob in &rec.blobs {
            validate_vault_blob(citadel, &blob.dir_blob)?;
            for chunk in &blob.chunk_blobs {
                validate_vault_blob(citadel, chunk)?;
            }
        }
    }
    Ok(())
}

fn unmanaged_non_pak_filename(mod_id: &str) -> Option<&str> {
    let name = mod_id.strip_prefix("file:")?;
    if !is_plain_filename(name) {
        return None;
    }
    let (stem, enabled) = addons::split_name(name)?;
    if !enabled {
        return None;
    }
    match addons::parse_pak(stem) {
        Some((_, PakKind::Dir)) => None,
        _ => Some(name),
    }
}

enum BlobTarget {
    PreSlottedPak { shard: u32, pak_number: u32 },
    PreSlottedNonPak { shard: u32, file_name: String },
    NeedsSlot { preferred_shard: u32 },
}

struct PlannedBlob<'a> {
    mod_idx: usize,
    blob_idx: usize,
    dir_blob: &'a str,
    chunk_blobs: &'a [String],
    enabled: bool,
    target: BlobTarget,
}

struct MaterializationPlan<'a> {
    items: Vec<PlannedBlob<'a>>,
    mod_has_unslotted: Vec<bool>,
    keep_vpks: [BTreeSet<String>; SHARD_ARRAY_LEN],
    expected_preslotted_sidecars: [BTreeMap<String, Vec<String>>; SHARD_ARRAY_LEN],
}

#[derive(Clone)]
struct PlacedBlob {
    shard: u32,
    enabled_dir_name: String,
    files: Vec<PathBuf>,
}

struct ReservationState {
    paks: [BTreeSet<u32>; SHARD_ARRAY_LEN],
    non_pak: [BTreeSet<String>; SHARD_ARRAY_LEN],
    keep_vpks: [BTreeSet<String>; SHARD_ARRAY_LEN],
}

impl ReservationState {
    fn new() -> Self {
        Self {
            paks: std::array::from_fn(|_| BTreeSet::new()),
            non_pak: std::array::from_fn(|_| BTreeSet::new()),
            keep_vpks: std::array::from_fn(|_| BTreeSet::new()),
        }
    }
}

fn classify_blob(
    rec: &LocalModRecord,
    blob: &LocalBlobRef,
    state: &mut ReservationState,
) -> BlobTarget {
    let preferred_shard = if shard_slot_index(blob.shard).is_some() {
        blob.shard
    } else {
        1
    };
    let s_idx = shard_slot_index(preferred_shard).unwrap_or(1);

    if blob.pak_number == 0
        && blob.chunk_blobs.is_empty()
        && let Some(name) = unmanaged_non_pak_filename(&rec.mod_id)
        && !chunk_conflicts_with_pak(name, &state.paks[s_idx])
        && state.non_pak[s_idx].insert(name.to_ascii_lowercase())
    {
        state.keep_vpks[s_idx].insert(disk_filename(name, rec.enabled));
        return BlobTarget::PreSlottedNonPak {
            shard: preferred_shard,
            file_name: name.to_owned(),
        };
    }

    if let Some(b_idx) = shard_slot_index(blob.shard)
        && (1..=addons::PAK_CAPACITY).contains(&blob.pak_number)
        && !state.paks[b_idx].contains(&blob.pak_number)
        && !pak_conflicts_with_reserved_chunk(blob.pak_number, &state.non_pak[b_idx])
    {
        state.paks[b_idx].insert(blob.pak_number);
        record_pak_keep_names(
            &mut state.keep_vpks[b_idx],
            blob.pak_number,
            blob.chunk_blobs.len(),
            rec.enabled,
        );
        return BlobTarget::PreSlottedPak {
            shard: blob.shard,
            pak_number: blob.pak_number,
        };
    }

    BlobTarget::NeedsSlot { preferred_shard }
}

fn build_materialization_plan<'a>(
    addons: &Path,
    mods: &'a [LocalModRecord],
) -> Result<MaterializationPlan<'a>, ProfileError> {
    let mut state = ReservationState::new();
    let mut mod_has_unslotted = vec![false; mods.len()];
    let mut items = Vec::new();
    let mut expected_preslotted_sidecars: [BTreeMap<String, Vec<String>>; SHARD_ARRAY_LEN] =
        std::array::from_fn(|_| BTreeMap::new());

    for (mod_idx, rec) in mods.iter().enumerate() {
        for (blob_idx, blob) in rec.blobs.iter().enumerate() {
            let target = classify_blob(rec, blob, &mut state);
            if matches!(target, BlobTarget::NeedsSlot { .. }) {
                mod_has_unslotted[mod_idx] = true;
            }
            items.push(PlannedBlob {
                mod_idx,
                blob_idx,
                dir_blob: &blob.dir_blob,
                chunk_blobs: &blob.chunk_blobs,
                enabled: rec.enabled,
                target,
            });
        }
    }

    verify_unslotted_capacity(addons, &items, &state.paks)?;

    for item in &items {
        if mod_has_unslotted[item.mod_idx] {
            continue;
        }
        let rec = &mods[item.mod_idx];
        if is_unmanaged_id(&rec.mod_id) {
            continue;
        }
        if let BlobTarget::PreSlottedPak { shard, pak_number } = item.target
            && let Some(s_idx) = shard_slot_index(shard)
        {
            expected_preslotted_sidecars[s_idx]
                .entry(rec.mod_id.clone())
                .or_default()
                .push(pak_dir_name(pak_number));
        }
    }

    Ok(MaterializationPlan {
        items,
        mod_has_unslotted,
        keep_vpks: state.keep_vpks,
        expected_preslotted_sidecars,
    })
}

fn chunk_conflicts_with_pak(name: &str, reserved_paks: &BTreeSet<u32>) -> bool {
    matches!(addons::parse_pak(name), Some((pak, PakKind::Chunk(_))) if reserved_paks.contains(&pak))
}

fn pak_conflicts_with_reserved_chunk(pak_number: u32, reserved_non_pak: &BTreeSet<String>) -> bool {
    reserved_non_pak.iter().any(|name| {
        matches!(addons::parse_pak(name), Some((pak, PakKind::Chunk(_))) if pak == pak_number)
    })
}

fn verify_unslotted_capacity(
    addons: &Path,
    items: &[PlannedBlob<'_>],
    reserved_paks: &[BTreeSet<u32>; SHARD_ARRAY_LEN],
) -> Result<(), ProfileError> {
    let mut counts: [usize; SHARD_ARRAY_LEN] = std::array::from_fn(|i| reserved_paks[i].len());
    for item in items {
        let BlobTarget::NeedsSlot { preferred_shard } = item.target else {
            continue;
        };
        let mut placed = false;
        for shard in shard_search_order(preferred_shard) {
            let Some(s_idx) = shard_slot_index(shard) else {
                continue;
            };
            if counts[s_idx] < addons::PAK_CAPACITY as usize {
                counts[s_idx] += 1;
                placed = true;
                break;
            }
        }
        if !placed {
            return Err(AddonsError::Full {
                dir: addons.to_path_buf(),
            }
            .into());
        }
    }
    Ok(())
}

fn shard_search_order(preferred: u32) -> impl Iterator<Item = u32> {
    let start = if (1..=addons::MAX_SHARDS).contains(&preferred) {
        preferred
    } else {
        1
    };
    (start..=addons::MAX_SHARDS).chain(1..start)
}

fn pak_dir_name(pak_number: u32) -> String {
    format!("pak{pak_number:02}_dir.vpk")
}

fn pak_chunk_name(pak_number: u32, chunk_idx: usize) -> String {
    format!("pak{pak_number:02}_{chunk_idx:03}.vpk")
}

fn disk_filename(enabled_name: &str, enabled: bool) -> String {
    if enabled {
        enabled_name.to_owned()
    } else {
        format!("{enabled_name}{}", addons::DISABLED_EXT)
    }
}

fn record_pak_keep_names(
    keep: &mut BTreeSet<String>,
    pak_number: u32,
    chunk_count: usize,
    enabled: bool,
) {
    keep.insert(disk_filename(&pak_dir_name(pak_number), enabled));
    for idx in 0..chunk_count {
        keep.insert(disk_filename(&pak_chunk_name(pak_number, idx), enabled));
    }
}

fn prune_all_shards(addons: &Path, plan: &MaterializationPlan<'_>) -> Result<(), ProfileError> {
    for shard in 1..=addons::MAX_SHARDS {
        let Some(s_idx) = shard_slot_index(shard) else {
            continue;
        };
        let Some(shard_dir) = addons::shard_dir(addons, shard) else {
            continue;
        };
        if is_plain_real_dir(&shard_dir) {
            prune_shard_dir(
                &shard_dir,
                &plan.keep_vpks[s_idx],
                &plan.expected_preslotted_sidecars[s_idx],
            )?;
        }
    }
    Ok(())
}

fn prune_shard_dir(
    shard_dir: &Path,
    keep_vpks: &BTreeSet<String>,
    expected_sidecars: &BTreeMap<String, Vec<String>>,
) -> Result<(), ProfileError> {
    for entry in fs::read_dir(shard_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        if let Some(name) = file_name.to_str()
            && addons::split_name(name).is_some()
            && !keep_vpks.contains(name)
        {
            remove_file_readonly(&entry.path())?;
        }
    }

    let shiv_dir = shard_dir.join(sidecar::DIR);
    if !is_plain_real_dir(&shiv_dir) {
        return Ok(());
    }
    for entry in fs::read_dir(&shiv_dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(stem) = file_name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if !is_valid_sidecar_id(stem) || is_reserved_shiv_json(stem) {
            continue;
        }
        if let Ok(Some(sc)) = sidecar::read(shard_dir, stem)
            && sc.mod_id == stem
            && expected_sidecars
                .get(stem)
                .is_none_or(|want| want != &sc.vpks)
        {
            remove_file_readonly(&entry.path())?;
        }
    }
    Ok(())
}

fn materialize_preslotted(
    citadel: &Path,
    addons: &Path,
    plan: &MaterializationPlan<'_>,
    placed_slots: &mut [Vec<Option<PlacedBlob>>],
) -> Result<(), ProfileError> {
    for item in &plan.items {
        let placed = match &item.target {
            BlobTarget::PreSlottedPak { shard, pak_number } => {
                let shard_dir = resolve_shard_dir_creating(addons, *shard)?;
                materialize_pak_entry(
                    citadel,
                    &shard_dir,
                    *shard,
                    *pak_number,
                    item.dir_blob,
                    item.chunk_blobs,
                    item.enabled,
                )?
            }
            BlobTarget::PreSlottedNonPak { shard, file_name } => {
                let shard_dir = resolve_shard_dir_creating(addons, *shard)?;
                let dest = shard_dir.join(disk_filename(file_name, item.enabled));
                ensure_blob_at(citadel, item.dir_blob, &dest)?;
                PlacedBlob {
                    shard: *shard,
                    enabled_dir_name: file_name.clone(),
                    files: vec![dest],
                }
            }
            BlobTarget::NeedsSlot { .. } => continue,
        };
        placed_slots[item.mod_idx][item.blob_idx] = Some(placed);
    }
    Ok(())
}

fn materialize_unslotted_pass(
    citadel: &Path,
    addons: &Path,
    mods: &[LocalModRecord],
    plan: &MaterializationPlan<'_>,
    placed_slots: &mut [Vec<Option<PlacedBlob>>],
    only_complock: bool,
) -> Result<(), ProfileError> {
    for item in &plan.items {
        let BlobTarget::NeedsSlot { preferred_shard } = item.target else {
            continue;
        };
        let rec = &mods[item.mod_idx];
        if is_complock_id(&rec.mod_id) != only_complock {
            continue;
        }
        let mut placed = None;
        for shard in shard_search_order(preferred_shard) {
            let Some(shard_dir) = addons::shard_dir(addons, shard) else {
                continue;
            };
            let pak_number = match pak_slot::free_slots(&shard_dir, 1) {
                Ok(slots) => {
                    let Some(&slot) = slots.first() else {
                        continue;
                    };
                    slot
                }
                Err(AddonsError::Full { .. }) => continue,
                Err(err) => return Err(err.into()),
            };
            if shard > 1 {
                fs::create_dir_all(&shard_dir)?;
            }
            placed = Some(materialize_pak_entry(
                citadel,
                &shard_dir,
                shard,
                pak_number,
                item.dir_blob,
                item.chunk_blobs,
                item.enabled,
            )?);
            break;
        }
        let Some(done) = placed else {
            return Err(AddonsError::Full {
                dir: addons.to_path_buf(),
            }
            .into());
        };
        placed_slots[item.mod_idx][item.blob_idx] = Some(done);

        if !is_unmanaged_id(&rec.mod_id) && placed_slots[item.mod_idx].iter().all(Option::is_some) {
            write_mod_sidecars(addons, rec, &placed_slots[item.mod_idx])?;
        }
    }
    Ok(())
}

fn resolve_shard_dir_creating(addons: &Path, shard: u32) -> Result<PathBuf, ProfileError> {
    let shard_dir = addons::shard_dir(addons, shard).ok_or_else(|| AddonsError::Full {
        dir: addons.to_path_buf(),
    })?;
    if shard > 1 {
        fs::create_dir_all(&shard_dir)?;
    }
    Ok(shard_dir)
}

fn materialize_pak_entry(
    citadel: &Path,
    shard_dir: &Path,
    shard: u32,
    pak_number: u32,
    dir_blob: &str,
    chunk_blobs: &[String],
    enabled: bool,
) -> Result<PlacedBlob, ProfileError> {
    let enabled_dir_name = pak_dir_name(pak_number);
    let dir_dest = shard_dir.join(disk_filename(&enabled_dir_name, enabled));
    ensure_blob_at(citadel, dir_blob, &dir_dest)?;

    let mut files = Vec::with_capacity(1 + chunk_blobs.len());
    files.push(dir_dest);
    for (idx, chunk_sha) in chunk_blobs.iter().enumerate() {
        let chunk_name = disk_filename(&pak_chunk_name(pak_number, idx), enabled);
        let chunk_dest = shard_dir.join(chunk_name);
        ensure_blob_at(citadel, chunk_sha, &chunk_dest)?;
        files.push(chunk_dest);
    }

    Ok(PlacedBlob {
        shard,
        enabled_dir_name,
        files,
    })
}

fn ensure_blob_at(citadel: &Path, sha: &str, dest: &Path) -> Result<(), ProfileError> {
    let blob = validate_vault_blob(citadel, sha)?;
    if same_file_identity(&blob, dest) {
        return Ok(());
    }
    vault::materialize_blob(citadel, sha, dest)?;
    Ok(())
}

fn write_preslotted_sidecars(
    addons: &Path,
    mods: &[LocalModRecord],
    plan: &MaterializationPlan<'_>,
    placed_slots: &[Vec<Option<PlacedBlob>>],
) -> Result<(), ProfileError> {
    for (mod_idx, rec) in mods.iter().enumerate() {
        if plan.mod_has_unslotted[mod_idx] || is_unmanaged_id(&rec.mod_id) {
            continue;
        }
        write_mod_sidecars(addons, rec, &placed_slots[mod_idx])?;
    }
    Ok(())
}

fn write_mod_sidecars(
    addons: &Path,
    rec: &LocalModRecord,
    slots: &[Option<PlacedBlob>],
) -> Result<(), ProfileError> {
    let mut by_shard: BTreeMap<u32, Vec<(&str, &[PathBuf])>> = BTreeMap::new();
    for placed in slots.iter().flatten() {
        by_shard
            .entry(placed.shard)
            .or_default()
            .push((placed.enabled_dir_name.as_str(), placed.files.as_slice()));
    }
    for (shard, entries) in by_shard {
        let shard_dir = resolve_shard_dir_creating(addons, shard)?;
        let mut vpks = Vec::with_capacity(entries.len());
        let mut stamps = Vec::with_capacity(entries.len());
        for (name, files) in entries {
            let stamp =
                Stamp::of_files(files.iter().map(PathBuf::as_path)).map_err(InstallError::from)?;
            vpks.push(name.to_owned());
            stamps.push(stamp);
        }
        let desired = Sidecar {
            mod_id: rec.mod_id.clone(),
            name: rec.name.clone(),
            version: rec.version.clone(),
            version_label: rec.version_label.clone(),
            thumbnail_url: rec.thumbnail_url.clone(),
            vpks,
            nsfw: rec.nsfw,
            hero: rec.hero.clone(),
            category: rec.category.clone(),
            notes: rec.notes.clone(),
            source: rec.source.clone(),
            stamps: Some(stamps),
            unverified: rec.unverified,
            files: rec.files.clone(),
            position_locked: rec.position_locked,
        };
        if matches!(sidecar::read(&shard_dir, &rec.mod_id), Ok(Some(existing)) if existing == desired)
        {
            continue;
        }
        sidecar::write(&shard_dir, &desired).map_err(InstallError::from)?;
    }
    Ok(())
}

fn remove_empty_overflow_shards(addons: &Path) {
    for shard in 2..=addons::MAX_SHARDS {
        let Some(dir) = addons::shard_dir(addons, shard) else {
            continue;
        };
        if !is_plain_real_dir(&dir) {
            continue;
        }
        let shiv_dir = dir.join(sidecar::DIR);
        if is_plain_real_dir(&shiv_dir) {
            let _ = fs::remove_dir(&shiv_dir);
        }
        let _ = fs::remove_dir(&dir);
    }
}

fn remove_if_exists(path: &Path) -> io::Result<()> {
    match remove_file_readonly(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(all(test, any(unix, windows)))]
#[path = "materialize_tests.rs"]
mod tests;
