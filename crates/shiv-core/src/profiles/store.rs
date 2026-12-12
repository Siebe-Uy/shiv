//! Declarative `.modprofile.json` store and `state.json` index under
//! `citadel/.shiv/profiles/`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::fs_util::{is_plain_filename, read_regular_bytes_limited, write_atomic};
use crate::game::GamePaths;
use crate::modprofile::{ModProfileDoc, ModProfileError, read_file, write_file};
use crate::profiles::ProfileError;

const STATE_VERSION: u32 = 1;
const STATE_FILE: &str = "state.json";
const SWITCHING_SENTINEL: &str = ".switching";
const PROFILE_EXT: &str = ".modprofile.json";
const MAX_STATE_BYTES: usize = 256 * 1024;

/// Declarative profile index stored at `citadel/.shiv/profiles/state.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ProfilesStateFile {
    pub version: u32,
    pub active: String,
    #[serde(default)]
    pub order: Vec<String>,
}

/// Directory holding declarative `.modprofile.json` files and `state.json`
/// (`citadel/.shiv/profiles`).
#[must_use]
pub(crate) fn profiles_dir(paths: &GamePaths) -> PathBuf {
    paths.addons.with_file_name(".shiv").join("profiles")
}

/// Sentinel file present only while a profile switch/materialization is in
/// flight (`citadel/.shiv/profiles/.switching`).
#[must_use]
pub(crate) fn switching_sentinel(paths: &GamePaths) -> PathBuf {
    profiles_dir(paths).join(SWITCHING_SENTINEL)
}

fn state_file(paths: &GamePaths) -> PathBuf {
    profiles_dir(paths).join(STATE_FILE)
}

pub(crate) fn is_safe_profile_id(id: &str) -> bool {
    !id.starts_with('.')
        && is_plain_filename(id)
        && !id.eq_ignore_ascii_case("state")
        && !id.eq_ignore_ascii_case("state.json")
}

/// Resolve `citadel/.shiv/profiles/<id>.modprofile.json`, returning `None` when
/// `id` is unsafe (`..`, `.hidden`, `state`, separators, or control chars).
#[must_use]
pub(crate) fn profile_file(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    is_safe_profile_id(id).then(|| profiles_dir(paths).join(format!("{id}{PROFILE_EXT}")))
}

/// Read `citadel/.shiv/profiles/state.json`, returning `Ok(None)` when absent.
///
/// # Errors
///
/// Returns an [`io::Error`] if the file is a symlink/special file, exceeds
/// [`MAX_STATE_BYTES`], or contains invalid/unsupported state JSON.
pub(crate) fn read_state(paths: &GamePaths) -> io::Result<Option<ProfilesStateFile>> {
    let path = state_file(paths);
    let bytes = match read_regular_bytes_limited(&path, MAX_STATE_BYTES) {
        Ok(b) => b,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut state: ProfilesStateFile = serde_json::from_slice(&bytes)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if state.version != STATE_VERSION || !is_safe_profile_id(&state.active) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid profiles state.json",
        ));
    }
    state.order.retain(|id| is_safe_profile_id(id));
    Ok(Some(state))
}

/// Atomically write `citadel/.shiv/profiles/state.json`.
///
/// # Errors
///
/// Returns an [`io::Error`] if directory creation, serialization, or atomic
/// replacement fails.
pub(crate) fn write_state(paths: &GamePaths, state: &ProfilesStateFile) -> io::Result<()> {
    fs::create_dir_all(profiles_dir(paths))?;
    let bytes = serde_json::to_vec_pretty(state)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    write_atomic(&state_file(paths), &bytes)
}

/// Read and validate `citadel/.shiv/profiles/<id>.modprofile.json`.
///
/// # Errors
///
/// Returns [`ProfileError::Unknown`] when `id` is unsafe or the file is missing,
/// or [`ProfileError::ModProfile`] on validation or read failures.
pub(crate) fn read_profile_doc(paths: &GamePaths, id: &str) -> Result<ModProfileDoc, ProfileError> {
    let path = profile_file(paths, id).ok_or(ProfileError::Unknown)?;
    match read_file(&path) {
        Ok(doc) => Ok(doc),
        Err(ModProfileError::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
            Err(ProfileError::Unknown)
        }
        Err(err) => Err(err.into()),
    }
}

/// Validate and atomically write `citadel/.shiv/profiles/<id>.modprofile.json`.
///
/// # Errors
///
/// Returns [`ProfileError::Unknown`] when `id` is unsafe, or
/// [`ProfileError::ModProfile`] on validation or write failures.
pub(crate) fn write_profile_doc(
    paths: &GamePaths,
    id: &str,
    doc: &ModProfileDoc,
) -> Result<(), ProfileError> {
    let path = profile_file(paths, id).ok_or(ProfileError::Unknown)?;
    write_file(&path, doc).map_err(ProfileError::from)
}

/// Return every safe profile id that has a regular `<id>.modprofile.json` file
/// under `citadel/.shiv/profiles/`, sorted deterministically.
#[must_use]
pub(crate) fn list_profile_ids(paths: &GamePaths) -> Vec<String> {
    let mut ids = Vec::new();
    let Ok(entries) = fs::read_dir(profiles_dir(paths)) else {
        return ids;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(id) = name.strip_suffix(PROFILE_EXT) else {
            continue;
        };
        if is_safe_profile_id(id) {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    ids
}

/// Collect the union of every `dir_blob` and `chunk_blobs` hash referenced by
/// all `.modprofile.json` files under `citadel/.shiv/profiles/`.
///
/// Fails closed if any discovered manifest cannot be read or validated so Vault
/// garbage collection never runs with an incomplete reference set.
pub(crate) fn collect_all_referenced_blobs(
    paths: &GamePaths,
) -> Result<BTreeSet<String>, ProfileError> {
    let mut out = BTreeSet::new();
    for id in list_profile_ids(paths) {
        let doc = read_profile_doc(paths, &id)?;
        let Some(ext) = doc.shiv_extension() else {
            continue;
        };
        let Some(local) = ext.local else {
            continue;
        };
        for m in local.mods {
            for b in m.blobs {
                if !b.dir_blob.is_empty() {
                    out.insert(b.dir_blob);
                }
                for chunk in b.chunk_blobs {
                    if !chunk.is_empty() {
                        out.insert(chunk);
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use serde_json::json;
    use tempfile::tempdir;

    use super::*;
    use crate::game::GamePaths;
    use crate::modprofile::{
        LocalBlobRef, LocalModRecord, LocalProfileState, ModProfileDoc, ModRef, PortableMod,
        ShivExtension,
    };
    use crate::perf::{ConfigEntry, Tier};
    use crate::profiles::{GameinfoPresetKind, ProfileError, ProfileGameinfo};

    fn test_paths() -> (tempfile::TempDir, GamePaths) {
        let dir = tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(&paths.addons).unwrap();
        (dir, paths)
    }

    #[test]
    fn profile_file_rejects_unsafe_ids() {
        let (_dir, paths) = test_paths();
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            ".switching",
            "state",
            "STATE",
            "state.json",
            "a/b",
            "a\\b",
            "a\0b",
            "bad\nid",
        ] {
            assert!(
                profile_file(&paths, bad).is_none(),
                "expected {bad:?} to be rejected"
            );
        }

        let p = profile_file(&paths, "comp-1").unwrap();
        assert_eq!(p, profiles_dir(&paths).join("comp-1.modprofile.json"));
        assert_eq!(
            switching_sentinel(&paths),
            profiles_dir(&paths).join(".switching")
        );
    }

    #[test]
    fn state_file_round_trips_and_rejects_invalid() {
        let (_dir, paths) = test_paths();
        assert_eq!(read_state(&paths).unwrap(), None);

        let state = ProfilesStateFile {
            version: 1,
            active: "default".to_owned(),
            order: vec!["default".to_owned(), "comp".to_owned()],
        };
        write_state(&paths, &state).unwrap();
        assert_eq!(read_state(&paths).unwrap(), Some(state));

        let bad_ver = ProfilesStateFile {
            version: 99,
            active: "default".to_owned(),
            order: vec!["default".to_owned()],
        };
        write_state(&paths, &bad_ver).unwrap();
        assert!(read_state(&paths).is_err());

        let bad_active = ProfilesStateFile {
            version: 1,
            active: "../escape".to_owned(),
            order: vec![],
        };
        write_state(&paths, &bad_active).unwrap();
        assert!(read_state(&paths).is_err());
    }

    #[test]
    fn profile_doc_round_trips_with_shiv_and_unknown_extensions() {
        let (_dir, paths) = test_paths();

        let mut doc = ModProfileDoc::new("Competitive");
        doc.mods.push(PortableMod {
            source: "gamebanana".to_owned(),
            mod_ref: ModRef::GameBanana {
                submission_id: 12345,
                file_id: 67890,
                section: Some("Mod".to_owned()),
                vpk_index: Some(0),
                vpk_stem: Some("pak01_dir".to_owned()),
            },
            enabled: true,
            priority: 1,
            hint: None,
        });
        doc.set_shiv_extension(&ShivExtension {
            gameinfo: Some(ProfileGameinfo {
                preset: GameinfoPresetKind::from(Tier::Sweaty),
                entries: vec![ConfigEntry {
                    path: vec!["ConVars".into(), "fps_max".into()],
                    value: Some("240".into()),
                }],
            }),
            local: Some(LocalProfileState {
                id: "comp".to_owned(),
                created_at: Some("2026-12-11T00:00:00Z".to_owned()),
                last_used: None,
                mods: vec![LocalModRecord {
                    mod_id: "gb:12345".to_owned(),
                    name: "Clean HUD".to_owned(),
                    enabled: true,
                    version: Some("1.0".to_owned()),
                    version_label: None,
                    thumbnail_url: None,
                    nsfw: None,
                    hero: None,
                    category: None,
                    notes: None,
                    source: Some("gamebanana".to_owned()),
                    unverified: None,
                    files: Some(vec!["pak01_dir.vpk".to_owned()]),
                    position_locked: None,
                    blobs: vec![LocalBlobRef {
                        dir_blob: "a".repeat(64),
                        chunk_blobs: vec!["b".repeat(64)],
                        pak_number: 1,
                        shard: 1,
                        size_bytes: 1024,
                    }],
                }],
            }),
            ..ShivExtension::default()
        })
        .unwrap();
        doc.extensions
            .as_object_mut()
            .unwrap()
            .insert("thirdPartyTool".to_owned(), json!({"flag": true, "v": 2}));

        write_profile_doc(&paths, "comp", &doc).unwrap();
        let loaded = read_profile_doc(&paths, "comp").unwrap();
        assert_eq!(loaded, doc);
        assert_eq!(
            loaded.extensions.get("thirdPartyTool"),
            Some(&json!({"flag": true, "v": 2}))
        );

        assert!(matches!(
            read_profile_doc(&paths, "nonexistent"),
            Err(ProfileError::Unknown)
        ));
        assert!(matches!(
            read_profile_doc(&paths, "../bad"),
            Err(ProfileError::Unknown)
        ));
    }

    #[test]
    fn collect_all_referenced_blobs_returns_union_across_profiles() {
        let (_dir, paths) = test_paths();

        let h1 = "1".repeat(64);
        let h2 = "2".repeat(64);
        let h3 = "3".repeat(64);
        let h4 = "4".repeat(64);
        let h5 = "5".repeat(64);
        let h6 = "6".repeat(64);

        let make_doc = |id: &str, blobs: Vec<LocalBlobRef>| {
            let mut doc = ModProfileDoc::new(id);
            doc.set_shiv_extension(&ShivExtension {
                local: Some(LocalProfileState {
                    id: id.to_owned(),
                    created_at: None,
                    last_used: None,
                    mods: vec![LocalModRecord {
                        mod_id: format!("mod-{id}"),
                        name: format!("Mod {id}"),
                        enabled: true,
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
                    }],
                }),
                ..ShivExtension::default()
            })
            .unwrap();
            doc
        };

        let doc_a = make_doc(
            "a",
            vec![
                LocalBlobRef {
                    dir_blob: h1.clone(),
                    chunk_blobs: vec![h2.clone(), h3.clone()],
                    pak_number: 1,
                    shard: 1,
                    size_bytes: 100,
                },
                LocalBlobRef {
                    dir_blob: h4.clone(),
                    chunk_blobs: vec![],
                    pak_number: 2,
                    shard: 1,
                    size_bytes: 200,
                },
            ],
        );
        let doc_b = make_doc(
            "b",
            vec![
                LocalBlobRef {
                    dir_blob: h1.clone(),
                    chunk_blobs: vec![h2.clone()],
                    pak_number: 1,
                    shard: 1,
                    size_bytes: 100,
                },
                LocalBlobRef {
                    dir_blob: h5.clone(),
                    chunk_blobs: vec![h6.clone()],
                    pak_number: 3,
                    shard: 2,
                    size_bytes: 300,
                },
            ],
        );

        write_profile_doc(&paths, "a", &doc_a).unwrap();
        write_profile_doc(&paths, "b", &doc_b).unwrap();

        // Noise files/dirs in profiles/ must be ignored.
        fs::write(profiles_dir(&paths).join(".hidden.modprofile.json"), b"{}").unwrap();
        fs::create_dir_all(profiles_dir(&paths).join("dir.modprofile.json")).unwrap();
        write_state(
            &paths,
            &ProfilesStateFile {
                version: 1,
                active: "a".to_owned(),
                order: vec!["a".to_owned(), "b".to_owned()],
            },
        )
        .unwrap();

        let expected: BTreeSet<String> = [h1, h2, h3, h4, h5, h6].into_iter().collect();
        assert_eq!(collect_all_referenced_blobs(&paths).unwrap(), expected);
    }
}
