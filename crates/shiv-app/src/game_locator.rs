//! Cached game-install discovery honoring explicit settings and test overrides.

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, RwLock};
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
    if let Ok(mut guard) = game_root_slot().write() {
        *guard = root;
    }
    if let Ok(mut cache) = GAME_LOCATE_CACHE.get_or_init(|| Mutex::new(None)).lock() {
        *cache = None;
    }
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
    if let Ok(guard) = game_root_slot().read()
        && let Some(root) = guard.as_ref()
    {
        return Ok(GamePaths::from_root(root.clone()));
    }
    let slot = GAME_LOCATE_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = slot.lock()
        && let Some((at, paths)) = guard.as_ref()
        && at.elapsed() < LOCATE_TTL
    {
        return Ok(paths.clone());
    }
    let located = game::locate()?;
    if let Ok(mut guard) = slot.lock() {
        *guard = Some((Instant::now(), located.clone()));
    }
    Ok(located)
}

/// Worker body: whether the located Deadlock install is currently running,
/// reusing the cached [`locate_game`] lookup and honoring overrides.
#[must_use]
pub fn game_running_here() -> bool {
    locate_game().is_ok_and(|paths| game::running_at(&paths.root))
}
