//! Per-profile `gameinfo.gi` configuration snapshots (preset kind + diff entries
//! against `gameinfo.gi.shiv-orig`), stored in `extensions.shiv.gameinfo` inside
//! `<id>.modprofile.json`.

use serde::{Deserialize, Serialize};

use crate::game::GamePaths;
use crate::install::InstallGuard;
use crate::perf::{self, ConfigEntry, PerfError, Tier};
use crate::profiles::{self, ProfileError, store};

/// Preset or source classification recorded for a profile's `gameinfo.gi` config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameinfoPresetKind {
    Stock,
    CompLock,
    Pretty,
    Balanced,
    Sweaty,
    Potato,
    Custom,
}

impl From<Tier> for GameinfoPresetKind {
    fn from(tier: Tier) -> Self {
        match tier {
            Tier::Pretty => Self::Pretty,
            Tier::Balanced => Self::Balanced,
            Tier::Sweaty => Self::Sweaty,
            Tier::Potato => Self::Potato,
        }
    }
}

/// Snapshot of a profile's `gameinfo.gi` overrides relative to `gameinfo.gi.shiv-orig`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileGameinfo {
    pub preset: GameinfoPresetKind,
    #[serde(default)]
    pub entries: Vec<ConfigEntry>,
}

impl From<PerfError> for ProfileError {
    fn from(err: PerfError) -> Self {
        Self::Perf(Box::new(err))
    }
}

/// Read the saved `gameinfo.gi` snapshot for profile `id`, or `None` when absent/invalid.
#[must_use]
pub fn load_profile_gameinfo(paths: &GamePaths, id: &str) -> Option<ProfileGameinfo> {
    let doc = store::read_profile_doc(paths, id).ok()?;
    doc.shiv_extension()?.gameinfo
}

pub(crate) fn save_profile_gameinfo_for(
    paths: &GamePaths,
    id: &str,
    preset_hint: Option<GameinfoPresetKind>,
) -> Result<Option<ProfileGameinfo>, ProfileError> {
    if !paths.gameinfo.is_file() || crate::vanilla::is_active(paths) {
        return Ok(None);
    }
    let mut doc = store::read_profile_doc(paths, id)?;
    let entries = perf::diff_from_original(paths)?;
    let preset = if entries.is_empty() {
        GameinfoPresetKind::Stock
    } else if let Some(hint) = preset_hint {
        hint
    } else if let Some(prev) = doc.shiv_extension().and_then(|s| s.gameinfo)
        && prev.preset != GameinfoPresetKind::Stock
    {
        prev.preset
    } else {
        GameinfoPresetKind::Custom
    };
    let snapshot = ProfileGameinfo { preset, entries };

    let mut ext = doc.shiv_extension().unwrap_or_default();
    ext.gameinfo = Some(snapshot.clone());
    doc.set_shiv_extension(&ext)?;
    store::write_profile_doc(paths, id, &doc)?;
    Ok(Some(snapshot))
}

/// Save the live `gameinfo.gi` overrides into the currently active profile.
///
/// # Errors
///
/// Returns [`ProfileError::Install`] if the install lock cannot be acquired,
/// [`ProfileError::Perf`] if `gameinfo.gi` cannot be read/parsed,
/// [`ProfileError::ModProfile`] if the profile document cannot be updated, or
/// [`ProfileError::Io`] on filesystem failure.
pub fn save_active_gameinfo(
    paths: &GamePaths,
    preset_hint: Option<GameinfoPresetKind>,
) -> Result<Option<ProfileGameinfo>, ProfileError> {
    if !paths.gameinfo.is_file() || crate::vanilla::is_active(paths) {
        return Ok(None);
    }
    let has_state = store::read_state(paths)?.is_some();
    if !has_state && !profiles::migrate_legacy::has_legacy_link(paths) {
        return Ok(None);
    }
    let (_guard, active_id) = if has_state {
        let guard = InstallGuard::acquire(&paths.addons)?;
        let active = match store::read_state(paths)? {
            Some(state) => state.active,
            None => profiles::load_with_permit(paths, Some(guard.permit()))?.active,
        };
        (guard, active)
    } else {
        let (guard, loaded) = profiles::acquire_and_load(paths)?;
        (guard, loaded.active)
    };
    save_profile_gameinfo_for(paths, &active_id, preset_hint)
}

pub(crate) fn check_can_apply_target_gameinfo(
    paths: &GamePaths,
    target_id: &str,
) -> Result<(), ProfileError> {
    if !paths.gameinfo.is_file() || crate::vanilla::is_active(paths) {
        return Ok(());
    }
    let target_gi = load_profile_gameinfo(paths, target_id);
    let entries = target_gi.as_ref().map_or(&[][..], |g| g.entries.as_slice());
    perf::check_apply_from_original(paths, entries)?;
    Ok(())
}

pub(crate) fn apply_target_gameinfo(
    paths: &GamePaths,
    target_id: &str,
) -> Result<(), ProfileError> {
    if !paths.gameinfo.is_file() || crate::vanilla::is_active(paths) {
        return Ok(());
    }
    let target_gi = load_profile_gameinfo(paths, target_id);
    let entries = target_gi.as_ref().map_or(&[][..], |g| g.entries.as_slice());
    perf::apply_from_original(paths, entries)?;
    Ok(())
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::modprofile::{LocalProfileState, ModProfileDoc, ShivExtension};
    use crate::profiles::store::ProfilesStateFile;

    const STOCK: &str = "\"GameInfo\"\r\n{\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t}\r\n\t}\r\n\tSceneSystem\r\n\t{\r\n\t\tVolumetricFog\t\t1\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tr_shadows\t\t1\r\n\t\tfps_max\t\t400\r\n\t}\r\n}\r\n";

    fn game_with_gameinfo() -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::create_dir_all(&paths.addons).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        crate::mount::fix_addons_mount(&paths).unwrap();
        profiles::load(&paths).unwrap();
        (dir, paths)
    }

    fn declarative_game_with_gameinfo() -> (tempfile::TempDir, GamePaths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::create_dir_all(&paths.addons).unwrap();
        fs::write(&paths.gameinfo, STOCK).unwrap();
        crate::mount::fix_addons_mount(&paths).unwrap();

        let mut def_doc = ModProfileDoc::new("Default");
        def_doc
            .set_shiv_extension(&ShivExtension {
                local: Some(LocalProfileState {
                    id: "default".to_owned(),
                    created_at: None,
                    last_used: None,
                    mods: vec![],
                }),
                ..ShivExtension::default()
            })
            .unwrap();
        def_doc
            .extensions
            .as_object_mut()
            .unwrap()
            .insert("otherTool".to_owned(), json!({"keep": 42}));
        store::write_profile_doc(&paths, "default", &def_doc).unwrap();

        let comp_doc = ModProfileDoc::new("Comp");
        store::write_profile_doc(&paths, "comp", &comp_doc).unwrap();

        store::write_state(
            &paths,
            &ProfilesStateFile {
                version: 1,
                active: "default".to_owned(),
                order: vec!["default".to_owned(), "comp".to_owned()],
            },
        )
        .unwrap();

        (dir, paths)
    }

    #[test]
    fn declarative_gameinfo_saves_loads_and_applies_inside_modprofile_doc() {
        let (_d, paths) = declarative_game_with_gameinfo();

        assert_eq!(load_profile_gameinfo(&paths, "default"), None);

        perf::apply(
            &paths,
            &[
                ConfigEntry {
                    path: vec!["ConVars".into(), "r_aspectratio".into()],
                    value: Some("2.15".into()),
                },
                ConfigEntry {
                    path: vec!["ConVars".into(), "fps_max".into()],
                    value: Some("240".into()),
                },
            ],
        )
        .unwrap();

        let saved = save_active_gameinfo(&paths, Some(GameinfoPresetKind::CompLock))
            .unwrap()
            .unwrap();
        assert_eq!(saved.preset, GameinfoPresetKind::CompLock);
        assert_eq!(saved.entries.len(), 2);

        let loaded = load_profile_gameinfo(&paths, "default").unwrap();
        assert_eq!(loaded, saved);

        // Saving gameinfo preserves local state and unknown third-party extensions.
        let doc = store::read_profile_doc(&paths, "default").unwrap();
        assert_eq!(doc.shiv_extension().unwrap().local.unwrap().id, "default");
        assert_eq!(doc.extensions.get("otherTool"), Some(&json!({"keep": 42})));
        assert!(!paths.addons.with_file_name("shiv_profiles").exists());

        // Switching/applying target declarative profile ("comp" has no gameinfo -> stock).
        apply_target_gameinfo(&paths, "comp").unwrap();
        let current = perf::read_current(&paths).unwrap();
        assert!(
            !current
                .iter()
                .any(|e| e.path == ["ConVars", "r_aspectratio"])
        );
        assert!(
            current
                .iter()
                .any(|e| e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("400"))
        );

        // Save Stock snapshot explicitly into "comp", then restore "default".
        let comp_saved = save_profile_gameinfo_for(&paths, "comp", None)
            .unwrap()
            .unwrap();
        assert_eq!(comp_saved.preset, GameinfoPresetKind::Stock);
        assert!(comp_saved.entries.is_empty());

        apply_target_gameinfo(&paths, "default").unwrap();
        let restored = perf::read_current(&paths).unwrap();
        assert!(restored.iter().any(|e| {
            e.path == ["ConVars", "r_aspectratio"] && e.value.as_deref() == Some("2.15")
        }));
    }

    #[test]
    fn profile_switch_saves_and_restores_complock_preset_and_custom_gameinfo() {
        let (_d, paths) = game_with_gameinfo();

        // Active "default" profile applies CompLock + custom convar tweak.
        perf::apply(
            &paths,
            &[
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
                    value: Some("240".into()),
                },
            ],
        )
        .unwrap();
        let saved = save_active_gameinfo(&paths, Some(GameinfoPresetKind::CompLock))
            .unwrap()
            .unwrap();
        assert_eq!(saved.preset, GameinfoPresetKind::CompLock);
        assert_eq!(saved.entries.len(), 3);

        // Create a second profile ("Stock") and switch to it -> gameinfo resets to stock.
        let clean = profiles::create(&paths, "Clean").unwrap();
        profiles::switch(&paths, &clean.id).unwrap();
        let clean_gi = perf::read_current(&paths).unwrap();
        assert!(
            !clean_gi
                .iter()
                .any(|e| e.path == ["ConVars", "r_aspectratio"])
        );
        assert!(
            clean_gi
                .iter()
                .any(|e| { e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("400") })
        );
        assert!(clean_gi.iter().any(|e| {
            e.path == ["SceneSystem", "VolumetricFog"] && e.value.as_deref() == Some("1")
        }));

        // Apply Sweaty preset on "Clean" and add a manual tweak.
        perf::apply(
            &paths,
            &[ConfigEntry {
                path: vec!["ConVars".into(), "r_shadows".into()],
                value: Some("0".into()),
            }],
        )
        .unwrap();
        save_active_gameinfo(&paths, Some(GameinfoPresetKind::Sweaty)).unwrap();
        perf::apply(
            &paths,
            &[ConfigEntry {
                path: vec!["ConVars".into(), "fps_max".into()],
                value: Some("180".into()),
            }],
        )
        .unwrap();

        // Switch back to "default" -> CompLock settings return, AND "clean" keeps Sweaty + 180.
        profiles::switch(&paths, profiles::DEFAULT_ID).unwrap();
        let def_gi = perf::read_current(&paths).unwrap();
        assert!(def_gi.iter().any(|e| {
            e.path == ["ConVars", "r_aspectratio"] && e.value.as_deref() == Some("2.15")
        }));
        assert!(
            def_gi
                .iter()
                .any(|e| { e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("240") })
        );

        let clean_snap = load_profile_gameinfo(&paths, &clean.id).unwrap();
        assert_eq!(clean_snap.preset, GameinfoPresetKind::Sweaty);
        assert!(
            clean_snap
                .entries
                .iter()
                .any(|e| { e.path == ["ConVars", "r_shadows"] && e.value.as_deref() == Some("0") })
        );
        assert!(
            clean_snap
                .entries
                .iter()
                .any(|e| { e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("180") })
        );

        // Switch back to "Clean" -> Sweaty + fps_max=180 are restored.
        profiles::switch(&paths, &clean.id).unwrap();
        let restored_clean = perf::read_current(&paths).unwrap();
        assert!(
            restored_clean
                .iter()
                .any(|e| { e.path == ["ConVars", "r_shadows"] && e.value.as_deref() == Some("0") })
        );
        assert!(
            restored_clean
                .iter()
                .any(|e| { e.path == ["ConVars", "fps_max"] && e.value.as_deref() == Some("180") })
        );
        assert!(
            !restored_clean
                .iter()
                .any(|e| e.path == ["ConVars", "r_aspectratio"])
        );

        // Inspect summary and diff report gameinfo state cleanly.
        let sum_default = profiles::inspect_profile(&paths, profiles::DEFAULT_ID).unwrap();
        let sum_clean = profiles::inspect_profile(&paths, &clean.id).unwrap();
        assert_eq!(
            sum_default.gameinfo.as_ref().map(|g| g.preset),
            Some(GameinfoPresetKind::CompLock)
        );
        assert_eq!(
            sum_clean.gameinfo.as_ref().map(|g| g.preset),
            Some(GameinfoPresetKind::Sweaty)
        );
        let diff = profiles::diff_summaries(&sum_clean, &sum_default);
        assert!(diff.gameinfo_differs);
    }

    #[test]
    fn duplicate_inherits_active_gameinfo_and_readonly_switch_rolls_back() {
        let (_d, paths) = game_with_gameinfo();

        perf::apply(
            &paths,
            &[ConfigEntry {
                path: vec!["ConVars".into(), "r_aspectratio".into()],
                value: Some("2.15".into()),
            }],
        )
        .unwrap();
        save_active_gameinfo(&paths, Some(GameinfoPresetKind::CompLock)).unwrap();

        let dup = profiles::duplicate(&paths, profiles::DEFAULT_ID, "Comp Copy").unwrap();
        let dup_snap = load_profile_gameinfo(&paths, &dup.id).unwrap();
        assert_eq!(dup_snap.preset, GameinfoPresetKind::CompLock);
        assert_eq!(dup_snap.entries.len(), 1);

        let clean = profiles::create(&paths, "Clean").unwrap();
        let sentinel = paths
            .addons
            .with_file_name(".shiv")
            .join("profiles")
            .join(".switching");
        let stray = paths.addons.join("pak01_dir.vpk");
        fs::write(&stray, b"keep-live-vpk").unwrap();
        let mut perms = fs::metadata(&paths.gameinfo).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&paths.gameinfo, perms).unwrap();

        let err = profiles::switch(&paths, &clean.id).unwrap_err();
        assert!(matches!(err, ProfileError::Perf(_)));
        assert!(
            !sentinel.exists(),
            "refused switch must not leave .switching sentinel"
        );
        assert!(stray.exists(), "refused switch must not mutate addons");
        assert_eq!(
            profiles::load(&paths).unwrap().active,
            profiles::DEFAULT_ID,
            "failed gameinfo apply must roll back active profile to previous profile"
        );
    }

    #[test]
    fn save_active_gameinfo_refuses_when_install_lock_is_held_externally() {
        let (_d, paths) = declarative_game_with_gameinfo();
        perf::apply(
            &paths,
            &[ConfigEntry {
                path: vec!["ConVars".into(), "r_aspectratio".into()],
                value: Some("2.15".into()),
            }],
        )
        .unwrap();

        let shiv = paths.addons.join(".shiv");
        fs::create_dir_all(&shiv).unwrap();
        let lock_file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(shiv.join("lock"))
            .unwrap();
        assert!(lock_file.try_lock().is_ok());

        let err = save_active_gameinfo(&paths, Some(GameinfoPresetKind::CompLock)).unwrap_err();
        assert!(matches!(
            err,
            ProfileError::Install(inner)
                if matches!(*inner, crate::install::InstallError::AlreadyInstalling)
        ));
        assert_eq!(load_profile_gameinfo(&paths, "default"), None);
    }
}
