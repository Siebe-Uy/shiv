//! Persistence for saved crosshair presets (`<settings>/shiv/crosshair-presets.json`).

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::{CrosshairConfig, CrosshairError, io_err};

const MAX_PRESETS_BYTES: u64 = 512 * 1024;
static PRESET_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CrosshairPreset {
    pub id: String,
    pub name: String,
    pub config: CrosshairConfig,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CrosshairPresetStore {
    pub presets: Vec<CrosshairPreset>,
    pub active_preset_id: Option<String>,
}

/// Default location of `crosshair-presets.json` inside Shiv's settings directory.
#[must_use]
pub fn presets_path() -> Option<PathBuf> {
    crate::settings_dir().map(|dir| dir.join("crosshair-presets.json"))
}

/// Generate a unique preset identifier.
#[must_use]
pub fn new_preset_id() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let seq = PRESET_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("preset_{ms}_{seq}")
}

/// Load saved crosshair presets from `path`, falling back to empty on missing,
/// oversized, or malformed files.
#[must_use]
pub fn load_presets_from(path: &Path) -> CrosshairPresetStore {
    let Ok(file) = fs::File::open(path) else {
        return CrosshairPresetStore::default();
    };
    let mut bytes = Vec::new();
    if file
        .take(MAX_PRESETS_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
        || bytes.len() as u64 > MAX_PRESETS_BYTES
    {
        return CrosshairPresetStore::default();
    }
    serde_json::from_slice::<CrosshairPresetStore>(&bytes).unwrap_or_default()
}

/// Atomically persist `store` to `path`.
///
/// # Errors
///
/// Returns [`CrosshairError`] if `store` cannot be serialized or written atomically.
pub fn save_presets_to(path: &Path, store: &CrosshairPresetStore) -> Result<(), CrosshairError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(io_err("create", dir))?;
    let json = serde_json::to_vec_pretty(store)
        .map_err(|e| CrosshairError::io("serialize", path, std::io::Error::other(e)))?;
    crate::fs_util::write_atomic(path, &json).map_err(io_err("write", path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crosshair::Rgb;

    #[test]
    fn presets_store_round_trips_and_handles_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crosshair-presets.json");
        assert_eq!(load_presets_from(&path), CrosshairPresetStore::default());

        let store = CrosshairPresetStore {
            presets: vec![CrosshairPreset {
                id: new_preset_id(),
                name: "Neon Green".to_owned(),
                config: CrosshairConfig {
                    color: Rgb {
                        r: 0,
                        g: 255,
                        b: 128,
                    },
                    gap: 3.0,
                    ..CrosshairConfig::default()
                },
                created_at: "2026-12-11T15:00:00Z".to_owned(),
            }],
            active_preset_id: None,
        };
        save_presets_to(&path, &store).unwrap();
        assert_eq!(load_presets_from(&path), store);

        fs::write(&path, b"{not valid json").unwrap();
        assert_eq!(load_presets_from(&path), CrosshairPresetStore::default());
    }
}
