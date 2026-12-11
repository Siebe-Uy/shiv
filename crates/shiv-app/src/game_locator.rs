//! Cached game-install discovery honoring explicit settings and test overrides.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, Instant};

use shiv_core::game::{self, GameError, GamePaths};

static GAME_ROOT_OVERRIDE: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();

fn game_root_slot() -> &'static RwLock<Option<PathBuf>> {
    GAME_ROOT_OVERRIDE.get_or_init(|| RwLock::new(None))
}

static GAME_LOCATE_CACHE: OnceLock<Mutex<Option<(Instant, GamePaths)>>> = OnceLock::new();

/// Override the detected Deadlock installation directory (from Settings) and
/// clear any cached auto-detection result.
pub fn set_game_root_override(root: Option<PathBuf>) {
    let old_root = {
        let mut guard = game_root_slot()
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *guard, root)
    };
    drop(old_root);
    let old_cache = {
        let mut cache = GAME_LOCATE_CACHE
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        cache.take()
    };
    drop(old_cache);
}

/// Worker body: where Deadlock lives. In debug builds, `SHIV_GAME_ROOT`
/// (the `Deadlock` folder) overrides everything for testing against a
/// throwaway install. Otherwise an explicit Settings path override wins when
/// set, falling back to Steam auto-detection.
///
/// # Errors
/// Returns a [`GameError`] when no valid Deadlock installation can be located.
pub fn locate_game() -> Result<GamePaths, GameError> {
    const LOCATE_TTL: Duration = Duration::from_secs(3);

    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("SHIV_GAME_ROOT").filter(|v| !v.is_empty()) {
        return Ok(GamePaths::from_root(root.into()));
    }
    let override_root = {
        let guard = game_root_slot()
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        guard.clone()
    };
    if let Some(root) = override_root {
        return Ok(GamePaths::from_root(root));
    }
    let slot = GAME_LOCATE_CACHE.get_or_init(|| Mutex::new(None));
    let cached = {
        let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        guard
            .as_ref()
            .filter(|(at, _)| at.elapsed() < LOCATE_TTL)
            .map(|(_, paths)| paths.clone())
    };
    if let Some(paths) = cached {
        return Ok(paths);
    }
    let located = game::locate()?;
    let old = {
        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
        guard.replace((Instant::now(), located.clone()))
    };
    drop(old);
    Ok(located)
}

/// Worker body: whether the located Deadlock install is currently running,
/// reusing the cached [`locate_game`] lookup and honoring overrides.
#[must_use]
pub fn game_running_here() -> bool {
    locate_game().is_ok_and(|paths| game::running_at(&paths.root))
}
