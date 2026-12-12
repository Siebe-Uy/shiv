//! One-time transparent migration from legacy symlink `citadel/shiv_profiles/`
//! to the content-addressed Vault and `.modprofile.json` store.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::addons;
use crate::fs_util::{
    is_dir_link, is_plain_filename, read_regular_bytes_limited, remove_dir_all_readonly,
    remove_dir_link, strip_windows_verbatim,
};
use crate::game::GamePaths;
use crate::install::{InstallError, InstallPermit};
use crate::modprofile::{LocalProfileState, ModProfileDoc, ShivExtension};
use crate::perf;
use crate::profiles::materialize::{self, IngestMode};
use crate::profiles::store::{self, ProfilesStateFile};
use crate::profiles::{
    DEFAULT_ID, GameinfoPresetKind, LockHold, ProfileError, ProfileGameinfo, slug,
};
use crate::sidecar;
use crate::timestamp::rfc3339_utc_now;
use crate::vanilla;

const LEGACY_DIR: &str = "shiv_profiles";
const LEGACY_INDEX: &str = "profiles.json";
const LEGACY_GAMEINFO_FILE: &str = "gameinfo-profile.json";
const MAX_LEGACY_INDEX_BYTES: usize = 512 * 1024;
const MAX_LEGACY_GAMEINFO_BYTES: usize = 512 * 1024;

#[derive(Deserialize, Default)]
struct LegacyIndex {
    #[serde(default)]
    profiles: Vec<LegacyProfileMeta>,
}

#[derive(Deserialize)]
struct LegacyProfileMeta {
    id: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default)]
    last_used: Option<String>,
}

fn legacy_root(paths: &GamePaths) -> PathBuf {
    paths.addons.with_file_name(LEGACY_DIR)
}

fn is_safe_legacy_id_raw(id: &str) -> bool {
    !id.starts_with('.') && is_plain_filename(id) && id != LEGACY_INDEX
}

fn same_dir_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if cfg!(windows)
        && let (Some(sa), Some(sb)) = (a.to_str(), b.to_str())
    {
        return sa.eq_ignore_ascii_case(sb);
    }
    false
}

fn resolve_link_target(link_path: &Path) -> Option<PathBuf> {
    let target = fs::read_link(link_path).ok()?;
    let resolved = if target.is_relative() {
        link_path.parent()?.join(target)
    } else {
        target
    };
    Some(strip_windows_verbatim(&resolved))
}

fn matches_dir(a: &Path, b: &Path) -> bool {
    let clean_b = strip_windows_verbatim(b);
    same_dir_path(a, &clean_b)
        || fs::canonicalize(&clean_b)
            .ok()
            .map(|c| strip_windows_verbatim(&c))
            .is_some_and(|c| same_dir_path(a, &c))
}

pub(crate) fn legacy_active_id(paths: &GamePaths) -> Option<String> {
    let target = resolve_link_target(&paths.addons)?;
    let parent = target.parent()?;
    if !matches_dir(parent, &legacy_root(paths)) {
        return None;
    }
    target
        .file_name()?
        .to_str()
        .filter(|id| is_safe_legacy_id_raw(id))
        .map(str::to_owned)
}

fn is_legacy_shard_link(paths: &GamePaths, shard_path: &Path) -> bool {
    let Some(target) = resolve_link_target(shard_path) else {
        return false;
    };
    let Some(shards_dir) = target.parent() else {
        return false;
    };
    if shards_dir.file_name().and_then(|n| n.to_str()) != Some(".shards") {
        return false;
    }
    let Some(profile_dir) = shards_dir.parent() else {
        return false;
    };
    let Some(root_dir) = profile_dir.parent() else {
        return false;
    };
    profile_dir
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(is_safe_legacy_id_raw)
        && matches_dir(root_dir, &legacy_root(paths))
}

pub(crate) fn has_legacy_link(paths: &GamePaths) -> bool {
    fs::symlink_metadata(&paths.addons).is_ok_and(|meta| is_dir_link(&meta))
        && legacy_active_id(paths).is_some()
}

pub(crate) fn needs_migration(paths: &GamePaths) -> bool {
    has_legacy_link(paths)
        || fs::symlink_metadata(legacy_root(paths))
            .is_ok_and(|meta| meta.is_dir() && !is_dir_link(&meta))
}

pub(crate) fn check_no_foreign_links(
    paths: &GamePaths,
    allow_legacy: bool,
) -> Result<(), ProfileError> {
    for shard in 1..=addons::MAX_SHARDS {
        let Some(dir) = addons::shard_dir(&paths.addons, shard) else {
            continue;
        };
        match fs::symlink_metadata(&dir) {
            Ok(meta) if is_dir_link(&meta) => {
                let allowed = allow_legacy
                    && if shard == 1 {
                        legacy_active_id(paths).is_some()
                    } else {
                        is_legacy_shard_link(paths, &dir)
                    };
                if !allowed {
                    return Err(ProfileError::ForeignLink(dir));
                }
            }
            Ok(meta) if !meta.is_dir() => return Err(ProfileError::ForeignLink(dir)),
            Ok(_) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn read_legacy_index(root: &Path) -> LegacyIndex {
    let mut index: LegacyIndex =
        read_regular_bytes_limited(&root.join(LEGACY_INDEX), MAX_LEGACY_INDEX_BYTES)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
    index.profiles.retain(|p| is_safe_legacy_id_raw(&p.id));
    index
}

fn discover_legacy_profiles(root: &Path) -> Vec<LegacyProfileMeta> {
    let mut metas = read_legacy_index(root).profiles;
    metas.retain(|p| {
        fs::symlink_metadata(root.join(&p.id)).is_ok_and(|m| m.is_dir() && !is_dir_link(&m))
    });
    if let Ok(entries) = fs::read_dir(root) {
        let mut extras = Vec::new();
        for entry in entries.flatten() {
            let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let is_dir = entry
                .file_type()
                .is_ok_and(|ft| ft.is_dir() && !ft.is_symlink());
            if is_safe_legacy_id_raw(&id) && is_dir && !metas.iter().any(|p| p.id == id) {
                extras.push(id);
            }
        }
        extras.sort();
        for id in extras {
            let name = if id == DEFAULT_ID {
                "Default".to_owned()
            } else {
                id.clone()
            };
            metas.push(LegacyProfileMeta {
                id,
                name,
                description: None,
                created_at: None,
                last_used: None,
            });
        }
    }
    metas
}

fn allocate_unique_id(base_candidate: &str, used: &mut BTreeSet<String>) -> String {
    let base = if store::is_safe_profile_id(base_candidate) {
        base_candidate.to_owned()
    } else {
        format!("{}-profile", slug(base_candidate))
    };
    let mut candidate = base.clone();
    let mut n = 2usize;
    while !store::is_safe_profile_id(&candidate) || used.contains(&candidate) {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    used.insert(candidate.clone());
    candidate
}

fn read_legacy_gameinfo(profile_dir: &Path) -> Option<ProfileGameinfo> {
    let path = profile_dir.join(sidecar::DIR).join(LEGACY_GAMEINFO_FILE);
    let bytes = read_regular_bytes_limited(&path, MAX_LEGACY_GAMEINFO_BYTES).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn collect_legacy_profile_shards(
    paths: &GamePaths,
    profile_dir: &Path,
    is_linked_active: bool,
) -> Vec<(u32, PathBuf)> {
    let mut shards = vec![(1, profile_dir.to_path_buf())];
    let stored_shards = profile_dir.join(".shards");
    for shard in 2..=addons::MAX_SHARDS {
        let Some(name) = addons::shard_name(shard) else {
            continue;
        };
        let stored = stored_shards.join(&name);
        if fs::symlink_metadata(&stored).is_ok_and(|m| m.is_dir() && !is_dir_link(&m)) {
            shards.push((shard, stored));
        } else if is_linked_active
            && let Some(live) = addons::shard_dir(&paths.addons, shard)
            && fs::symlink_metadata(&live).is_ok_and(|m| m.is_dir() && !is_dir_link(&m))
        {
            shards.push((shard, live));
        }
    }
    shards
}

fn move_if_absent(src: &Path, dest: &Path) {
    if fs::symlink_metadata(dest).is_ok() {
        return;
    }
    if let Some(parent) = dest.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::rename(src, dest);
}

fn preserve_active_non_mod_entries(legacy_active_dir: &Path, live_addons: &Path) {
    if !fs::symlink_metadata(legacy_active_dir)
        .is_ok_and(|meta| meta.is_dir() && !is_dir_link(&meta))
    {
        return;
    }
    let Ok(entries) = fs::read_dir(legacy_active_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if name == ".shards" {
            continue;
        }
        if name == sidecar::DIR {
            let live_shiv = live_addons.join(sidecar::DIR);
            if let Ok(shiv_entries) = fs::read_dir(entry.path()) {
                for sub in shiv_entries.flatten() {
                    let sub_name = sub.file_name();
                    let Some(s) = sub_name.to_str() else {
                        continue;
                    };
                    let keep = matches!(
                        s,
                        "backup"
                            | "gameinfo.json"
                            | "repair-prefs.json"
                            | "repair-resolutions.json"
                            | "interchange.json"
                            | "repair-backups"
                            | "reset-backups"
                            | "quarantine"
                    );
                    if keep {
                        move_if_absent(&sub.path(), &live_shiv.join(s));
                    }
                }
            }
            continue;
        }
        if addons::split_name(name).is_some() {
            continue;
        }
        move_if_absent(&entry.path(), &live_addons.join(name));
    }
}

fn unlink_legacy_shard_links(addons: &Path) -> io::Result<()> {
    for shard in 2..=addons::MAX_SHARDS {
        let Some(dir) = addons::shard_dir(addons, shard) else {
            continue;
        };
        if let Ok(meta) = fs::symlink_metadata(&dir)
            && is_dir_link(&meta)
        {
            remove_dir_link(&dir)?;
        }
    }
    Ok(())
}

fn ingest_legacy_profiles(
    paths: &GamePaths,
    citadel: &Path,
    root: &Path,
    linked_legacy_id: Option<&str>,
    used_ids: &mut BTreeSet<String>,
) -> Result<(Vec<String>, BTreeMap<String, String>), ProfileError> {
    let legacy_metas = if fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        discover_legacy_profiles(root)
    } else {
        Vec::new()
    };

    let mut order: Vec<String> = Vec::with_capacity(legacy_metas.len().max(1));
    let mut id_map: BTreeMap<String, String> = BTreeMap::new();

    for meta in &legacy_metas {
        let new_id = allocate_unique_id(&meta.id, used_ids);
        id_map.insert(meta.id.clone(), new_id.clone());

        let legacy_dir = root.join(&meta.id);
        let is_linked_active = linked_legacy_id == Some(meta.id.as_str());
        let shards = collect_legacy_profile_shards(paths, &legacy_dir, is_linked_active);
        let mods = materialize::ingest_shards_into_records(citadel, &shards, IngestMode::Move)?;

        let mut gi = read_legacy_gameinfo(&legacy_dir);
        if gi.is_none()
            && is_linked_active
            && paths.gameinfo.is_file()
            && !vanilla::is_active(paths)
            && let Ok(entries) = perf::diff_from_original(paths)
            && !entries.is_empty()
        {
            gi = Some(ProfileGameinfo {
                preset: GameinfoPresetKind::Custom,
                entries,
            });
        }

        let display_name = if meta.name.trim().is_empty() {
            new_id.clone()
        } else {
            meta.name.clone()
        };
        let mut doc = ModProfileDoc::new(display_name);
        doc.profile.description.clone_from(&meta.description);
        doc.set_shiv_extension(&ShivExtension {
            gameinfo: gi,
            local: Some(LocalProfileState {
                id: new_id.clone(),
                created_at: meta.created_at.clone(),
                last_used: meta.last_used.clone(),
                mods,
            }),
            ..ShivExtension::default()
        })?;
        store::write_profile_doc(paths, &new_id, &doc)?;
        order.push(new_id);
    }

    Ok((order, id_map))
}

fn adopt_plain_addons_on_migrate(
    paths: &GamePaths,
    permit: InstallPermit<'_>,
    order: &mut Vec<String>,
    used_ids: &mut BTreeSet<String>,
) -> Result<(), ProfileError> {
    if order.is_empty() {
        let def_id = allocate_unique_id(DEFAULT_ID, used_ids);
        let now = rfc3339_utc_now();
        let mut doc = ModProfileDoc::new("Default");
        doc.set_shiv_extension(&ShivExtension {
            local: Some(LocalProfileState {
                id: def_id.clone(),
                created_at: Some(now.clone()),
                last_used: Some(now),
                mods: Vec::new(),
            }),
            ..ShivExtension::default()
        })?;
        store::write_profile_doc(paths, &def_id, &doc)?;
        materialize::capture_live_into_profile(paths, &def_id, permit)?;
        order.push(def_id);
    } else if !sidecar::group_all_shards(&paths.addons).is_empty() {
        let rec_id = allocate_unique_id("recovered", used_ids);
        let now = rfc3339_utc_now();
        let mut doc = ModProfileDoc::new("Recovered");
        doc.set_shiv_extension(&ShivExtension {
            local: Some(LocalProfileState {
                id: rec_id.clone(),
                created_at: Some(now),
                last_used: None,
                mods: Vec::new(),
            }),
            ..ShivExtension::default()
        })?;
        store::write_profile_doc(paths, &rec_id, &doc)?;
        materialize::capture_live_into_profile(paths, &rec_id, permit)?;
        order.push(rec_id);
    }
    Ok(())
}

pub(crate) fn migrate(paths: &GamePaths) -> Result<ProfilesStateFile, ProfileError> {
    migrate_with_permit(paths, None)
}

pub(crate) fn migrate_with_permit(
    paths: &GamePaths,
    permit: Option<InstallPermit<'_>>,
) -> Result<ProfilesStateFile, ProfileError> {
    check_no_foreign_links(paths, true)?;
    let citadel = materialize::citadel_dir(paths)?;
    let root = legacy_root(paths);

    let was_link = fs::symlink_metadata(&paths.addons).is_ok_and(|meta| is_dir_link(&meta));
    let linked_legacy_id = if was_link {
        legacy_active_id(paths)
    } else {
        None
    };

    if was_link && paths.addons.is_dir() && permit.is_some() {
        return Err(InstallError::AlreadyInstalling.into());
    }

    let mut replaced_before_lock = false;
    if was_link && !paths.addons.is_dir() {
        remove_dir_link(&paths.addons)?;
        fs::create_dir_all(&paths.addons)?;
        replaced_before_lock = true;
    } else if fs::symlink_metadata(&paths.addons).is_err() {
        fs::create_dir_all(&paths.addons)?;
    }

    let mut hold = LockHold::acquire_or(&paths.addons, permit)?;
    let mut used_ids: BTreeSet<String> = store::list_profile_ids(paths).into_iter().collect();
    let (mut order, id_map) = ingest_legacy_profiles(
        paths,
        citadel,
        &root,
        linked_legacy_id.as_deref(),
        &mut used_ids,
    )?;

    if !was_link || order.is_empty() {
        adopt_plain_addons_on_migrate(paths, hold.permit(), &mut order, &mut used_ids)?;
    }

    let active_id = linked_legacy_id
        .as_deref()
        .and_then(|old| id_map.get(old).cloned())
        .or_else(|| {
            order
                .iter()
                .find(|id| id.as_str() == DEFAULT_ID)
                .cloned()
                .or_else(|| order.first().cloned())
        })
        .unwrap_or_else(|| DEFAULT_ID.to_owned());

    if let Ok(mut active_doc) = store::read_profile_doc(paths, &active_id) {
        let mut ext = active_doc.shiv_extension().unwrap_or_default();
        if let Some(local) = &mut ext.local
            && local.last_used.is_none()
        {
            local.last_used = Some(rfc3339_utc_now());
            active_doc.set_shiv_extension(&ext)?;
            store::write_profile_doc(paths, &active_id, &active_doc)?;
        }
    }

    unlink_legacy_shard_links(&paths.addons)?;
    if was_link && !replaced_before_lock {
        match &mut hold {
            LockHold::Owned(guard) => {
                guard.replace_addons_dir_locked(&paths.addons, || {
                    remove_dir_link(&paths.addons)?;
                    fs::create_dir_all(&paths.addons)
                })?;
            }
            LockHold::Borrowed(_) => return Err(InstallError::AlreadyInstalling.into()),
        }
        if let Some(old_active) = &linked_legacy_id {
            preserve_active_non_mod_entries(&root.join(old_active), &paths.addons);
        }
    }

    let state = ProfilesStateFile {
        version: 1,
        active: active_id.clone(),
        order,
    };
    store::write_state(paths, &state)?;
    materialize::materialize_profile(paths, &active_id, hold.permit())?;
    drop(hold);

    if fs::symlink_metadata(&root).is_ok() {
        remove_dir_all_readonly(&root)?;
    }

    Ok(state)
}
