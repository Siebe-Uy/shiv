//! Diffing live `gameinfo.gi` against `.shiv-orig` and restoring/re-applying
//! from `.shiv-orig` cleanly for profile switching.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;

use kv_parser::{SourceDocument, SourceKind};

use crate::game::GamePaths;
use crate::perf::{
    BACKUP_SUFFIX, ConfigEntry, OFF_TAG, ORIGINAL_SUFFIX, PerfError, edit, edit_error, io_err,
    lock_gameinfo, parse_doc, parse_entry_line, path_key, preserve_live_search_paths, read_text,
    rel, resolve, sibling, split_lines, store_gameinfo_record, values_equal, write_atomic,
};

struct ScalarMap {
    entries: Vec<ConfigEntry>,
    index: HashMap<String, usize>,
}

fn collect_scalars(doc: &SourceDocument) -> ScalarMap {
    let mut entries: Vec<ConfigEntry> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for site in &doc.sites {
        let SourceKind::Scalar { value, .. } = &site.kind else {
            continue;
        };
        let Some(r) = rel(site).filter(|r| r.len() >= 2) else {
            continue;
        };
        if r[0].eq_ignore_ascii_case("FileSystem") {
            continue;
        }
        let key = path_key(r);
        if let Some(&i) = index.get(&key) {
            entries[i].value = Some(value.clone());
        } else {
            index.insert(key, entries.len());
            entries.push(ConfigEntry {
                path: r.to_vec(),
                value: Some(value.clone()),
            });
        }
    }
    ScalarMap { entries, index }
}

fn collect_commented_off(text: &str, doc: &SourceDocument, out: &mut Vec<Vec<String>>) {
    let objects: Vec<(&[String], usize, usize)> = doc
        .sites
        .iter()
        .filter_map(|site| match site.kind {
            SourceKind::Object { open, close } => rel(site)
                .filter(|r| !r.is_empty())
                .map(|r| (r, open, close)),
            SourceKind::Scalar { .. } => None,
        })
        .collect();
    for line in split_lines(text) {
        let trimmed = line.content.trim_start();
        let Some(rest) = trimmed.strip_prefix(OFF_TAG) else {
            continue;
        };
        let Some((key, _)) = parse_entry_line(rest) else {
            continue;
        };
        // Find the innermost object block containing this line.
        let parent = objects
            .iter()
            .filter(|(r, open, close)| {
                !r[0].eq_ignore_ascii_case("FileSystem")
                    && line.start > *open
                    && line.start < *close
            })
            .max_by_key(|(r, _, _)| r.len());
        if let Some((parent_path, _, _)) = parent {
            let mut full = parent_path.to_vec();
            full.push(key.to_owned());
            out.push(full);
        }
    }
}

/// Compute the minimal set of [`ConfigEntry`] edits needed to reproduce the
/// current `gameinfo.gi` starting from `gameinfo.gi.shiv-orig`.
///
/// Returns an empty vector when `.shiv-orig` does not exist (no edits applied
/// by Shiv yet) or when all settings match `.shiv-orig`.
///
/// # Errors
///
/// Returns [`PerfError::NotText`], [`PerfError::Unparsable`], or [`PerfError::Io`]
/// if `gameinfo.gi` or `.shiv-orig` cannot be read or parsed.
pub fn diff_from_original(paths: &GamePaths) -> Result<Vec<ConfigEntry>, PerfError> {
    let path = resolve(&paths.gameinfo)?;
    let orig_path = sibling(&path, ORIGINAL_SUFFIX);
    if !orig_path.exists() {
        return Ok(Vec::new());
    }
    let orig_text = read_text(&orig_path)?;
    let live_text = read_text(&path)?;
    let orig_doc = parse_doc(&orig_path, &orig_text)?;
    let live_doc = parse_doc(&path, &live_text)?;

    let orig_map = collect_scalars(&orig_doc);
    let live_map = collect_scalars(&live_doc);

    let mut diff = Vec::new();
    let mut emitted: HashMap<String, usize> = HashMap::new();

    for entry in &live_map.entries {
        let key = path_key(&entry.path);
        let live_val = entry.value.as_deref().unwrap_or("");
        let changed = match orig_map
            .index
            .get(&key)
            .and_then(|&i| orig_map.entries[i].value.as_deref())
        {
            Some(orig_val) => !values_equal(orig_val, live_val),
            None => true,
        };
        if changed {
            emitted.insert(key, diff.len());
            diff.push(entry.clone());
        }
    }

    for entry in &orig_map.entries {
        let key = path_key(&entry.path);
        if !live_map.index.contains_key(&key) && !emitted.contains_key(&key) {
            emitted.insert(key, diff.len());
            diff.push(ConfigEntry {
                path: entry.path.clone(),
                value: None,
            });
        }
    }

    let mut commented = Vec::new();
    collect_commented_off(&live_text, &live_doc, &mut commented);
    for path_vec in commented {
        let key = path_key(&path_vec);
        if !live_map.index.contains_key(&key) && !emitted.contains_key(&key) {
            emitted.insert(key, diff.len());
            diff.push(ConfigEntry {
                path: path_vec,
                value: None,
            });
        }
    }

    Ok(diff)
}

struct PreparedGameinfoEdit {
    path: PathBuf,
    live_text: String,
    next: String,
    orig_path: PathBuf,
}

fn prepare_apply_from_original(
    paths: &GamePaths,
    entries: &[ConfigEntry],
) -> Result<Option<PreparedGameinfoEdit>, PerfError> {
    if crate::vanilla::is_active(paths) {
        return Err(PerfError::VanillaActive);
    }
    let path = resolve(&paths.gameinfo)?;
    let live_text = read_text(&path)?;
    let orig_path = sibling(&path, ORIGINAL_SUFFIX);
    let base_text = if orig_path.exists() {
        read_text(&orig_path)?
    } else if entries.is_empty() {
        return Ok(None);
    } else {
        live_text.clone()
    };

    let edited = edit(&path, &base_text, entries)?;
    let next = preserve_live_search_paths(&path, &live_text, &path, edited)?;
    if next == live_text {
        return Ok(None);
    }
    if let Some(error) = edit_error(&path) {
        return Err(if error.kind() == io::ErrorKind::PermissionDenied {
            PerfError::ReadOnly(path)
        } else {
            io_err("open", &path)(error)
        });
    }
    Ok(Some(PreparedGameinfoEdit {
        path,
        live_text,
        next,
        orig_path,
    }))
}

/// Verify that [`apply_from_original`] would succeed without mutating `gameinfo.gi`.
///
/// # Errors
///
/// Same error contract as [`apply_from_original`].
pub fn check_apply_from_original(
    paths: &GamePaths,
    entries: &[ConfigEntry],
) -> Result<(), PerfError> {
    let _guard = lock_gameinfo();
    prepare_apply_from_original(paths, entries).map(|_| ())
}

/// Apply `entries` on top of `gameinfo.gi.shiv-orig` (or the live file when
/// `.shiv-orig` does not yet exist), preserving the `citadel/addons` mount.
/// Passing an empty `entries` slice restores stock settings cleanly.
///
/// # Errors
///
/// Same error contract as [`crate::perf::apply`].
pub fn apply_from_original(paths: &GamePaths, entries: &[ConfigEntry]) -> Result<(), PerfError> {
    let _guard = lock_gameinfo();
    let Some(PreparedGameinfoEdit {
        path,
        live_text,
        next,
        orig_path,
    }) = prepare_apply_from_original(paths, entries)?
    else {
        return Ok(());
    };
    let permissions = fs::metadata(&path)
        .map_err(io_err("read", &path))?
        .permissions();
    if !orig_path.exists() {
        crate::fs_util::write_atomic_with_permissions(
            &orig_path,
            live_text.as_bytes(),
            Some(permissions.clone()),
        )
        .map_err(io_err("replace", &orig_path))?;
    }
    crate::fs_util::write_atomic_with_permissions(
        &sibling(&path, BACKUP_SUFFIX),
        live_text.as_bytes(),
        Some(permissions.clone()),
    )
    .map_err(io_err("replace", &path))?;
    write_atomic(&path, next.as_bytes(), Some(permissions.clone()))?;
    if let Err(err) = store_gameinfo_record(&paths.addons, &next, &next) {
        let _ = write_atomic(&path, live_text.as_bytes(), Some(permissions));
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf::{apply, read_current};

    const STOCK: &str = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t}\r\n\t}\r\n\tSceneSystem\r\n\t{\r\n\t\tVolumetricFog\t\t1\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tr_shadows\t\t1\r\n\t\tfps_max\t\t400\r\n\t}\r\n}\r\n";

    fn setup_game() -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::create_dir_all(&paths.addons).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        crate::mount::fix_addons_mount(&paths).unwrap();
        (dir, paths)
    }

    #[test]
    fn round_trip_modified_added_fog_and_commented_entries_and_stock_restore() {
        let (_d, paths) = setup_game();
        assert!(diff_from_original(&paths).unwrap().is_empty());

        let edits = vec![
            ConfigEntry {
                path: vec!["ConVars".into(), "r_shadows".into()],
                value: Some("0".into()),
            },
            ConfigEntry {
                path: vec!["ConVars".into(), "r_aspectratio".into()],
                value: Some("2.15".into()),
            },
            ConfigEntry {
                path: vec!["SceneSystem".into(), "VolumetricFog".into()],
                value: Some("0".into()),
            },
            ConfigEntry {
                path: vec!["ConVars".into(), "fps_max".into()],
                value: None,
            },
        ];
        apply(&paths, &edits).unwrap();

        let captured = diff_from_original(&paths).unwrap();
        assert!(
            captured
                .iter()
                .any(|e| { e.path == ["ConVars", "r_shadows"] && e.value.as_deref() == Some("0") })
        );
        assert!(captured.iter().any(|e| {
            e.path == ["ConVars", "r_aspectratio"] && e.value.as_deref() == Some("2.15")
        }));
        assert!(captured.iter().any(|e| {
            e.path == ["SceneSystem", "VolumetricFog"] && e.value.as_deref() == Some("0")
        }));
        assert!(
            captured
                .iter()
                .any(|e| e.path == ["ConVars", "fps_max"] && e.value.is_none())
        );

        // Reset to stock while preserving addons mount.
        apply_from_original(&paths, &[]).unwrap();
        assert!(diff_from_original(&paths).unwrap().is_empty());
        let current = read_current(&paths).unwrap();
        assert!(
            current
                .iter()
                .any(|e| { e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("400") })
        );
        assert!(
            !current
                .iter()
                .any(|e| e.path == ["ConVars", "r_aspectratio"])
        );
        assert!(
            crate::health::mounts_addons(&fs::read_to_string(&paths.gameinfo).unwrap()).unwrap()
        );

        // Re-apply captured profile settings cleanly.
        apply_from_original(&paths, &captured).unwrap();
        let after = diff_from_original(&paths).unwrap();
        assert_eq!(after.len(), captured.len());
        assert!(
            crate::health::mounts_addons(&fs::read_to_string(&paths.gameinfo).unwrap()).unwrap()
        );
    }

    #[test]
    fn refuses_vanilla_session_and_readonly_file() {
        let (_d, paths) = setup_game();
        let orig = fs::read_to_string(&paths.gameinfo).unwrap();

        // Vanilla active refuses without modifying disk.
        let vanilla_bak = crate::vanilla::backup_path(&paths);
        fs::write(&vanilla_bak, "vanilla").unwrap();
        assert!(matches!(
            apply_from_original(
                &paths,
                &[ConfigEntry {
                    path: vec!["ConVars".into(), "r_shadows".into()],
                    value: Some("0".into()),
                }]
            ),
            Err(PerfError::VanillaActive)
        ));
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), orig);
        fs::remove_file(&vanilla_bak).unwrap();

        // Read-only file refuses without modifying disk.
        let mut perms = fs::metadata(&paths.gameinfo).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&paths.gameinfo, perms).unwrap();
        let res = apply_from_original(
            &paths,
            &[ConfigEntry {
                path: vec!["ConVars".into(), "r_shadows".into()],
                value: Some("0".into()),
            }],
        );
        assert!(matches!(res, Err(PerfError::ReadOnly(_))));
        assert_eq!(fs::read_to_string(&paths.gameinfo).unwrap(), orig);
    }
}
