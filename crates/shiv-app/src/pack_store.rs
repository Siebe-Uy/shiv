//! Shared live CompLock pack store.
//!
//! Holds the active `complock::PackLoad` and the latest known released Shiv
//! tag, refreshed in the background on startup and periodically thereafter.
//! Controllers snapshot `current()` instead of keeping independent copies.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use shiv_core::complock;

use crate::runtime::spawn_worker;

const FAILURE_BACKOFF: Duration = Duration::from_secs(30);

/// Fetches an artifact text file (`meta.json`, `pack-data.json`, or `enhanced.json`) by URL.
pub type PackFetch = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

/// Shared CompLock pack and release state read by UI controllers.
pub struct PackStore {
    pack: RwLock<Option<Arc<complock::PackLoad>>>,
    latest_release: RwLock<Option<String>>,
    fetch: Option<PackFetch>,
    cache_dir: Option<PathBuf>,
    fetched_at: Mutex<Option<Instant>>,
    attempted_at: Mutex<Option<Instant>>,
    busy: AtomicBool,
    last_offline: AtomicBool,
}

impl PackStore {
    /// Production store backed by pinned GitHub release assets and the user
    /// cache directory; offline and baked-only under tests or `test-support`.
    #[must_use]
    pub fn system(app_version: &str) -> Self {
        #[cfg(not(any(test, feature = "test-support")))]
        {
            let user_agent = format!("shiv/{app_version}");
            Self::new(
                Arc::new(move |url| fetch_artifact(url, &user_agent)),
                complock::pack_cache_dir(),
            )
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            let _ = app_version;
            Self::baked()
        }
    }

    /// Store using `fetch` and `cache_dir`; lazily loads [`complock::baked_pack`]
    /// on first [`PackStore::current`] access unless refreshed first.
    #[must_use]
    pub fn new(fetch: PackFetch, cache_dir: Option<PathBuf>) -> Self {
        Self {
            pack: RwLock::new(None),
            latest_release: RwLock::new(None),
            fetch: Some(fetch),
            cache_dir,
            fetched_at: Mutex::new(None),
            attempted_at: Mutex::new(None),
            busy: AtomicBool::new(false),
            last_offline: AtomicBool::new(false),
        }
    }

    /// Offline store pinned to [`complock::baked_pack`].
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn baked() -> Self {
        Self::fixed(complock::baked_pack())
    }

    /// Offline store pinned to `pack`.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn fixed(pack: complock::PackLoad) -> Self {
        Self {
            pack: RwLock::new(Some(Arc::new(pack))),
            latest_release: RwLock::new(None),
            fetch: None,
            cache_dir: None,
            fetched_at: Mutex::new(None),
            attempted_at: Mutex::new(None),
            busy: AtomicBool::new(false),
            last_offline: AtomicBool::new(false),
        }
    }

    /// Snapshot of the currently active CompLock pack, initializing lazily from
    /// [`complock::baked_pack`] on first demand.
    #[must_use]
    pub fn current(&self) -> Arc<complock::PackLoad> {
        if let Some(pack) = self
            .pack
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            return Arc::clone(pack);
        }
        let mut guard = self.pack.write().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(guard.get_or_insert_with(complock::baked_pack_arc))
    }

    /// Whether a background artifact fetch is currently in flight.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Whether the most recent live check could not reach the CompLock mirror
    /// or its GitHub Releases fallback.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        self.last_offline.load(Ordering::Acquire)
    }

    /// Latest known published Shiv release tag (e.g. `v0.7.0`), if checked.
    #[must_use]
    pub fn latest_release(&self) -> Option<String> {
        self.latest_release
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Record the latest published Shiv release tag observed by the updater.
    pub fn set_latest_release(&self, tag: Option<String>) {
        *self
            .latest_release
            .write()
            .unwrap_or_else(PoisonError::into_inner) = tag;
    }

    /// Whether `pack` requires prompting the user to update Shiv given the
    /// latest known release.
    #[must_use]
    pub fn needs_update(&self, pack: &complock::PackLoad) -> bool {
        let latest = self.latest_release();
        pack_needs_update(pack, latest.as_deref())
    }

    /// Refresh from the live site / fallback artifact if [`complock::PACK_REFRESH`]
    /// has elapsed since the last live check (and any recent failure backoff has
    /// expired), invoking `on_updated` on completion.
    pub fn refresh_if_due(store: &Arc<Self>, on_updated: impl FnOnce() + Send + 'static) {
        let now = Instant::now();
        let last = *store
            .fetched_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let attempted = *store
            .attempted_at
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if complock::pack_refresh_due(last, now)
            && attempted.is_none_or(|t| now.saturating_duration_since(t) >= FAILURE_BACKOFF)
        {
            Self::refresh(store, on_updated);
        }
    }

    /// Start a background artifact refresh unless offline or already running,
    /// invoking `on_updated` after storing a loaded pack.
    pub fn refresh(store: &Arc<Self>, on_updated: impl FnOnce() + Send + 'static) {
        let Some(fetch) = store.fetch.clone() else {
            return;
        };
        if store.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let cache = store.cache_dir.clone();
        let store_done = store.clone();
        let started = spawn_worker(
            "shiv-complock-pack",
            move || {
                let load = complock::load_pack(|url| fetch(url), cache.as_deref());
                let enhanced = complock::load_enhanced_hud(|url| fetch(url), cache.as_deref());
                load.with_enhanced_hud(enhanced)
            },
            move |result| {
                let now = Instant::now();
                *store_done
                    .attempted_at
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(now);
                if let Ok(load) = result {
                    let reached = load.origin() == complock::PackOrigin::Live
                        || load.waiting()
                        || load.too_old();
                    store_done.last_offline.store(!reached, Ordering::Release);
                    if reached {
                        *store_done
                            .fetched_at
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = Some(now);
                    }
                    *store_done
                        .pack
                        .write()
                        .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(load));
                    store_done.busy.store(false, Ordering::Release);
                    on_updated();
                } else {
                    store_done.last_offline.store(true, Ordering::Release);
                    store_done.busy.store(false, Ordering::Release);
                }
            },
        );
        if !started {
            store.busy.store(false, Ordering::Release);
        }
    }
}

/// Whether `pack` should prompt [`complock::UPDATE_NEEDED`] given `latest_release`.
#[must_use]
pub fn pack_needs_update(pack: &complock::PackLoad, latest_release: Option<&str>) -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (pack, latest_release);
        false
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        pack.needs_update(|min| {
            latest_release.is_some_and(|tag| shiv_api::tag_is_at_least(tag, min))
        })
    }
}

/// Fetches CompLock mirror or GitHub Releases metadata with origin pinning and
/// explicit byte caps (called only inside [`PackStore::refresh`] worker threads).
#[cfg(all(not(target_arch = "wasm32"), not(any(test, feature = "test-support"))))]
fn fetch_artifact(url: &str, user_agent: &str) -> Result<String, String> {
    if url == complock::MIRROR_META_URL {
        let cap = u64::try_from(complock::MAX_META_BYTES).unwrap_or(u64::MAX);
        return shiv_api::complock_mirror_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    if url == complock::MIRROR_PACK_URL {
        let cap = u64::try_from(complock::MAX_PACK_BYTES).unwrap_or(u64::MAX);
        return shiv_api::complock_mirror_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    if url == complock::ENHANCED_HUD_URL {
        let cap = u64::try_from(complock::MAX_ENHANCED_BYTES).unwrap_or(u64::MAX);
        return shiv_api::complock_mirror_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    if url == complock::ARTIFACT_META_URL {
        let cap = u64::try_from(complock::MAX_META_BYTES).unwrap_or(u64::MAX);
        return shiv_api::release_asset_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    if url == complock::ARTIFACT_PACK_URL {
        let cap = u64::try_from(complock::MAX_PACK_BYTES).unwrap_or(u64::MAX);
        return shiv_api::release_asset_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    if url == complock::ARTIFACT_ENHANCED_HUD_URL {
        let cap = u64::try_from(complock::MAX_ENHANCED_BYTES).unwrap_or(u64::MAX);
        return shiv_api::release_asset_text(url, user_agent, cap).map_err(|e| e.to_string());
    }
    Err(format!("refused unexpected CompLock artifact URL: {url}"))
}

#[cfg(all(target_arch = "wasm32", not(any(test, feature = "test-support"))))]
fn fetch_artifact(_url: &str, _user_agent: &str) -> Result<String, String> {
    Err("network fetches are unavailable in WebAssembly preview".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;
    use std::time::Duration;

    fn live_meta_and_pack() -> (String, String) {
        let pack_json = r#"{"game":"6860","gameinfo":"GameInfo { ConVars { fps_max \"1\" } }","files":{"soundcap":{"parts":[{"name":"pak10_dir.vpk","size":100,"crc":123456789,"csize":50,"url":["/dl/pack/soundcap-new.z"]}]}},"base":[],"option":[{"id":"soundcap","group":"perf","title":"Sound cap","pak":"soundcap","updated":{"date":"2026-12-01"}}]}"#.to_owned();
        let meta_json = format!(
            r#"{{"schema":{},"model":{},"requires_shiv":null,"game":"6860","fetched":"2026-12-01","source":"https://deadlockconfig.com/","source_sha256":"96a3daca089a305fc2fd57be42acd89e7e18937971783fa1113d310c47f3f9e4","release_tag":"packs-b6860-2ed68946"}}"#,
            complock::ARTIFACT_SCHEMA,
            complock::MODEL_LEVEL,
        );
        (meta_json, pack_json)
    }

    #[test]
    fn live_refresh_updates_pack_from_mirror_worker_and_notifies_callback() {
        let (meta_json, pack_json) = live_meta_and_pack();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in = calls.clone();
        let temp = tempfile::tempdir().unwrap();
        let store = Arc::new(PackStore::new(
            Arc::new(move |url| {
                calls_in.fetch_add(1, Ordering::SeqCst);
                if url == complock::MIRROR_META_URL {
                    Ok(meta_json.clone())
                } else if url == complock::MIRROR_PACK_URL {
                    Ok(pack_json.clone())
                } else if url == complock::ENHANCED_HUD_URL
                    || url == complock::ARTIFACT_ENHANCED_HUD_URL
                {
                    Err("no enhanced".into())
                } else {
                    Err(format!("unexpected {url}"))
                }
            }),
            Some(temp.path().to_path_buf()),
        ));

        let (tx, rx) = mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!store.is_busy());
        assert!(!store.is_offline());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert_eq!(store.current().origin(), complock::PackOrigin::Live);
        assert_eq!(store.current().release_tag(), Some("packs-b6860-2ed68946"));
    }

    #[test]
    fn live_refresh_falls_back_to_github_release_when_mirror_worker_fails() {
        let (meta_json, pack_json) = live_meta_and_pack();
        let temp = tempfile::tempdir().unwrap();
        let store = Arc::new(PackStore::new(
            Arc::new(move |url| {
                if url == complock::MIRROR_META_URL {
                    Err("worker down".into())
                } else if url == complock::ARTIFACT_META_URL {
                    Ok(meta_json.clone())
                } else if url == complock::ARTIFACT_PACK_URL {
                    Ok(pack_json.clone())
                } else {
                    Err(format!("unexpected {url}"))
                }
            }),
            Some(temp.path().to_path_buf()),
        ));

        let (tx, rx) = mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!store.is_busy());
        assert!(!store.is_offline());
        assert_eq!(store.current().origin(), complock::PackOrigin::Live);
    }

    #[test]
    fn failed_fetch_sets_offline_and_respects_backoff_while_manual_refresh_retries() {
        let temp = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in = calls.clone();
        let store = Arc::new(PackStore::new(
            Arc::new(move |_| {
                calls_in.fetch_add(1, Ordering::SeqCst);
                Err("network down".into())
            }),
            Some(temp.path().to_path_buf()),
        ));
        let (tx, rx) = mpsc::channel();
        PackStore::refresh_if_due(&store, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!store.is_busy());
        assert!(store.is_offline());
        assert_eq!(store.current().origin(), complock::PackOrigin::Baked);
        let first_calls = calls.load(Ordering::SeqCst);
        assert!(first_calls >= 1);

        // Auto refresh_if_due within FAILURE_BACKOFF does not hit network again.
        PackStore::refresh_if_due(&store, || {});
        assert!(!store.is_busy());
        assert_eq!(calls.load(Ordering::SeqCst), first_calls);

        // Forced manual refresh bypasses FAILURE_BACKOFF.
        let (tx2, rx2) = mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = tx2.send(());
        });
        rx2.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(calls.load(Ordering::SeqCst) > first_calls);
    }

    #[test]
    fn concurrent_refresh_while_busy_is_deduplicated() {
        let (meta_json, pack_json) = live_meta_and_pack();
        let calls = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let calls_in = calls.clone();

        let store = Arc::new(PackStore::new(
            Arc::new(move |url| {
                calls_in.fetch_add(1, Ordering::SeqCst);
                if url == complock::MIRROR_META_URL {
                    let _ = entered_tx.send(());
                    let _ = release_rx.lock().unwrap().recv();
                    Err("worker down".into())
                } else if url == complock::ARTIFACT_META_URL {
                    Ok(meta_json.clone())
                } else if url == complock::ARTIFACT_PACK_URL {
                    Ok(pack_json.clone())
                } else {
                    Err("no enhanced".into())
                }
            }),
            None,
        ));

        let (done_tx, done_rx) = mpsc::channel();
        PackStore::refresh(&store, move || {
            let _ = done_tx.send(());
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(store.is_busy());

        // Second refresh while busy must be ignored cleanly.
        let second_called = Arc::new(AtomicBool::new(false));
        let second_flag = second_called.clone();
        PackStore::refresh(&store, move || {
            second_flag.store(true, Ordering::SeqCst);
        });

        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!store.is_busy());
        assert!(!second_called.load(Ordering::SeqCst));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn pack_needs_update_checks_release_tag_against_app_min() {
        let meta = format!(
            r#"{{"schema":{},"model":{},"requires_shiv":"99.0.0","game":"6860","fetched":"2026-12-02","source_sha256":"{}"}}"#,
            complock::ARTIFACT_SCHEMA,
            complock::MODEL_LEVEL + 1,
            "a".repeat(64),
        );
        let load = complock::load_pack(
            |url| {
                if url == complock::MIRROR_META_URL {
                    Err("worker down".into())
                } else if url == complock::ARTIFACT_META_URL {
                    Ok(meta.clone())
                } else {
                    Err("unexpected".into())
                }
            },
            None,
        );
        assert!(load.waiting());
        assert!(!pack_needs_update(&load, None));
        assert!(!pack_needs_update(&load, Some("v98.9.9")));
        assert!(pack_needs_update(&load, Some("v99.0.0")));
    }
}
