//! Per-profile `gameinfo.gi` configuration snapshots (preset kind + diff entries
//! against `gameinfo.gi.shiv-orig`), saved on apply/restore/switch and re-applied
//! when switching profiles.

use std::fs;
use std::io::{self, Read as _};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::game::GamePaths;
use crate::perf::{self, ConfigEntry, PerfError, Tier};
use crate::profiles::{self, ProfileError};

const FILE_NAME: &str = "gameinfo-profile.json";
const MAX_PROFILE_GAMEINFO_BYTES: u64 = 512 * 1024;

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

fn snapshot_path(paths: &GamePaths, id: &str) -> Option<PathBuf> {
    Some(
        profiles::folder_of(paths, id)?
            .join(".shiv")
            .join(FILE_NAME),
    )
}

/// Read the saved `gameinfo.gi` snapshot for profile `id`, or `None` when absent/invalid.
#[must_use]
pub fn load_profile_gameinfo(paths: &GamePaths, id: &str) -> Option<ProfileGameinfo> {
    let path = snapshot_path(paths, id)?;
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_PROFILE_GAMEINFO_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_PROFILE_GAMEINFO_BYTES {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

pub(crate) fn save_profile_gameinfo_for(
    paths: &GamePaths,
    id: &str,
    preset_hint: Option<GameinfoPresetKind>,
) -> Result<Option<ProfileGameinfo>, ProfileError> {
    if !paths.gameinfo.is_file() || crate::vanilla::is_active(paths) {
        return Ok(None);
    }
    let Some(path) = snapshot_path(paths, id) else {
        return Err(ProfileError::Unknown);
    };
    let entries = perf::diff_from_original(paths)?;
    let preset = if entries.is_empty() {
        GameinfoPresetKind::Stock
    } else if let Some(hint) = preset_hint {
        hint
    } else if let Some(prev) = load_profile_gameinfo(paths, id)
        && prev.preset != GameinfoPresetKind::Stock
    {
        prev.preset
    } else {
        GameinfoPresetKind::Custom
    };
    let snapshot = ProfileGameinfo { preset, entries };
    let bytes = serde_json::to_vec_pretty(&snapshot).map_err(io::Error::other)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    crate::fs_util::write_atomic(&path, &bytes)?;
    Ok(Some(snapshot))
}

/// Save the live `gameinfo.gi` overrides into the currently active profile.
///
/// # Errors
///
/// Returns [`ProfileError::Perf`] if `gameinfo.gi` cannot be read/parsed, or
/// [`ProfileError::Io`] on filesystem failure.
pub fn save_active_gameinfo(
    paths: &GamePaths,
    preset_hint: Option<GameinfoPresetKind>,
) -> Result<Option<ProfileGameinfo>, ProfileError> {
    if !profiles::is_set_up(paths) {
        return Ok(None);
    }
    let loaded = profiles::load(paths)?;
    save_profile_gameinfo_for(paths, &loaded.active, preset_hint)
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
    use super::*;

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
        let mut perms = fs::metadata(&paths.gameinfo).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&paths.gameinfo, perms).unwrap();

        let err = profiles::switch(&paths, &clean.id).unwrap_err();
        assert!(matches!(err, ProfileError::Perf(_)));
        assert_eq!(
            profiles::load(&paths).unwrap().active,
            profiles::DEFAULT_ID,
            "failed gameinfo apply must roll back addons symlink to previous profile"
        );
    }
}
