//! Shiv desktop UI: a thin Slint shell over shiv-core and shiv-api.

#![cfg_attr(windows, windows_subsystem = "windows")]
// A panic on the event loop takes the whole app down; workers catch panics
// and report them as messages instead (docs/code-quality.md).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)
)]

#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::pedantic,
    reason = "Slint-generated UI bindings"
)]
mod generated {
    slint::include_modules!();
}
pub use generated::*;

use shiv_core::game::{self, GameError, GamePaths};

mod browse;
mod cli;
mod clipboard;
mod conflict;
mod crosshair;
mod describe;
mod detail_tabs;
mod dnd;
mod downloads;
#[cfg(any(debug_assertions, feature = "dev-probe"))]
mod frame_probe;
mod installed;
mod launch;
mod link_target;
mod log;
mod pack_store;
mod performance;
mod profiles;
mod repair;
mod settings;
mod source_filter;
mod sources;
mod thumbs;
mod updater;

/// The API serves its routes under `/api` (`/api/v2/mods`, ...).
pub(crate) const DEFAULT_API_URL: &str = "https://api.deadlockmods.app/api";

static GAME_ROOT_OVERRIDE: std::sync::OnceLock<std::sync::RwLock<Option<std::path::PathBuf>>> =
    std::sync::OnceLock::new();

fn game_root_slot() -> &'static std::sync::RwLock<Option<std::path::PathBuf>> {
    GAME_ROOT_OVERRIDE.get_or_init(|| std::sync::RwLock::new(None))
}

static GAME_LOCATE_CACHE: std::sync::OnceLock<
    std::sync::Mutex<Option<(std::time::Instant, GamePaths)>>,
> = std::sync::OnceLock::new();

pub(crate) fn set_game_root_override(root: Option<std::path::PathBuf>) {
    if let Ok(mut guard) = game_root_slot().write() {
        *guard = root;
    }
    if let Ok(mut cache) = GAME_LOCATE_CACHE
        .get_or_init(|| std::sync::Mutex::new(None))
        .lock()
    {
        *cache = None;
    }
}

/// Worker body: where Deadlock lives. In debug builds, `SHIV_GAME_ROOT`
/// (the `Deadlock` folder) overrides everything for testing against a
/// throwaway install. Otherwise an explicit Settings path override wins when
/// set, falling back to Steam auto-detection.
pub(crate) fn locate_game() -> Result<GamePaths, GameError> {
    const LOCATE_TTL: std::time::Duration = std::time::Duration::from_secs(3);

    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("SHIV_GAME_ROOT").filter(|v| !v.is_empty()) {
        return Ok(GamePaths::from_root(root.into()));
    }
    if let Ok(guard) = game_root_slot().read()
        && let Some(root) = guard.as_ref()
    {
        return Ok(GamePaths::from_root(root.clone()));
    }
    let slot = GAME_LOCATE_CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = slot.lock()
        && let Some((at, paths)) = guard.as_ref()
        && at.elapsed() < LOCATE_TTL
    {
        return Ok(paths.clone());
    }
    let located = game::locate()?;
    if let Ok(mut guard) = slot.lock() {
        *guard = Some((std::time::Instant::now(), located.clone()));
    }
    Ok(located)
}

/// Worker body: whether the located Deadlock install is currently running,
/// reusing the cached [`locate_game`] lookup and honoring overrides.
pub(crate) fn game_running_here() -> bool {
    locate_game().is_ok_and(|paths| game::running_at(&paths.root))
}

/// glibc otherwise raises its mmap and trim thresholds as large blocks are
/// freed (up to 32 and 64 MiB), after which worker threads' freed memory (a
/// repair check, decoded images) stays resident and `malloc_trim` cannot
/// release a thread arena's top. A 64 KiB threshold returns every decoded
/// thumbnail (`240x135x4 = 129,600` bytes) directly to the OS on free.
fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes allocator tuning; it is called before any
    // other thread exists.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 64 * 1024);
    }
}

/// Return freed heap pages to the OS (glibc only keeps them otherwise).
pub(crate) fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases free memory held by the allocator;
    // it takes no pointers and is safe to call from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Run `work` on a named worker thread and pass its result to `done`, also on
/// that thread (it posts back to the event loop). A panic in `work` reaches
/// `done` as `Err` with a readable message, so every caller clears its busy
/// flag or in-flight marker and shows an error instead of hanging (release
/// builds unwind). Returns false when the thread could not be started; `done`
/// is then not called.
pub(crate) fn spawn_worker<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(Result<T, String>) + Send + 'static,
) -> bool {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                .map_err(|payload| panic_text(payload.as_ref()));
            done(result);
        })
        .is_ok()
}

/// The message for a worker that panicked.
pub(crate) fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    let detail = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown cause".to_owned());
    format!(
        "Shiv hit an internal error and stopped this task ({detail}). Try again; if it keeps happening, please report it."
    )
}

/// Serializes background disk writes by generation so older queued writes
/// skip cleanly and never overwrite a newer state snapshot.
pub(crate) struct SerialWriter {
    generation: std::cell::Cell<u64>,
    latest: std::sync::Arc<std::sync::atomic::AtomicU64>,
    lock: std::sync::Arc<std::sync::Mutex<u64>>,
}

impl SerialWriter {
    pub(crate) fn new() -> Self {
        Self {
            generation: std::cell::Cell::new(0),
            latest: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            lock: std::sync::Arc::new(std::sync::Mutex::new(0)),
        }
    }

    pub(crate) fn spawn_save(
        &self,
        worker_name: &str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        on_err: impl FnOnce(String) + Send + 'static,
    ) -> bool {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.latest
            .store(generation, std::sync::atomic::Ordering::Release);
        let latest = std::sync::Arc::clone(&self.latest);
        let lock = std::sync::Arc::clone(&self.lock);
        spawn_worker(
            worker_name,
            move || {
                if generation < latest.load(std::sync::atomic::Ordering::Acquire) {
                    return Ok(());
                }
                let mut done = lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if generation < *done
                    || generation < latest.load(std::sync::atomic::Ordering::Acquire)
                {
                    return Ok(());
                }
                let result = work();
                *done = generation;
                result
            },
            move |result| {
                if let Err(err) = result.and_then(|r| r) {
                    on_err(err);
                }
            },
        )
    }
}

/// Link-opening worker callback shared by UI controllers.
pub(crate) type LinkOpener = std::sync::Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Validate `url` as an `https://` web link and run `opener` on a worker thread.
/// Non-https URLs are silently ignored (returning `true` so no thread-spawn error
/// banner is shown).
pub(crate) fn spawn_open_link(
    worker_name: &str,
    url: String,
    opener: LinkOpener,
    on_err: impl FnOnce(String) + Send + 'static,
) -> bool {
    if !shiv_core::link::is_web_link(&url) {
        return true;
    }
    spawn_worker(
        worker_name,
        move || opener(&url),
        move |result| {
            if let Err(err) = result.and_then(|r| r) {
                on_err(err);
            }
        },
    )
}

/// Worker body: open a verified web URL in the OS browser.
pub(crate) fn open_system_link(url: &str) -> Result<(), String> {
    shiv_core::link::open_web_link(url).map_err(|e| e.to_string())
}

/// Worker body: open an existing local folder in the OS file manager.
pub(crate) fn open_system_folder(path: &std::path::Path) -> Result<(), String> {
    shiv_core::link::open_folder(path).map_err(|e| e.to_string())
}

/// Trigger the initial load/refresh hook for the currently active `Screen`.
pub(crate) fn refresh_screen(app: &App) {
    match app.get_screen() {
        Screen::Browse => app.global::<BrowseState>().invoke_shown(),
        Screen::Installed => app.global::<InstalledState>().invoke_refresh(),
        Screen::Crosshair => app.global::<CrosshairState>().invoke_shown(),
        Screen::Complock | Screen::Performance => app.global::<PerfState>().invoke_shown(),
        Screen::Repair => app.global::<RepairState>().invoke_shown(),
        Screen::Profiles => app.global::<ProfilesState>().invoke_shown(),
        Screen::Activity => {}
        Screen::Settings => {
            app.global::<SettingsState>().invoke_shown();
            if app.global::<SettingsState>().get_tab() == 1 {
                app.global::<SourcesState>().invoke_refresh();
            }
        }
    }
}

/// Switch to `target` from Rust and trigger its initial load/shown hook
/// (setting `screen` from Rust does not fire Slint's `changed screen`).
fn activate_screen(app: &App, target: Screen) {
    app.set_screen(target);
    refresh_screen(app);
}

/// Show the Repair screen (from a stale-package notice elsewhere).
pub(crate) fn open_repair(app: &App) {
    app.set_screen(Screen::Repair);
    // `changed screen` also asks for a check; a second request while the
    // first runs is dropped, so this costs nothing when both fire.
    app.global::<RepairState>().invoke_shown();
}

/// Worker body: the game check of the screens without injected deps (Browse
/// installs, conflict resolution). The unit tests run on machines where
/// Deadlock may be open, so there it is pinned to "not running"; the screens
/// with deps test the running case through their own `running`.
pub(crate) fn game_running() -> bool {
    #[cfg(test)]
    {
        false
    }
    #[cfg(not(test))]
    {
        game_running_here()
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // Flags print and exit before anything opens a window or a log.
    match cli::parse(std::env::args_os().skip(1)) {
        cli::Cli::Run => {}
        cli::Cli::Print(text) => {
            use std::io::Write as _;
            let _ = std::io::stdout().write_all(text.as_bytes());
            return Ok(());
        }
        cli::Cli::Fail(text) => {
            use std::io::Write as _;
            let _ = std::io::stderr().write_all(text.as_bytes());
            std::process::exit(2);
        }
    }
    log::init();
    let result = run();
    if let Err(e) = &result {
        log::line(format_args!("exited with an error: {e}"));
    }
    result
}

fn run() -> Result<(), slint::PlatformError> {
    tune_allocator();
    if let Err(e) = dnd::select_backend() {
        // Slint falls back to its default backend; only file drops are lost.
        log::line(format_args!("custom winit backend unavailable: {e}"));
    }
    let app_settings = shiv_core::settings::load();
    if let Some(override_root) = app_settings
        .game_path_override
        .as_deref()
        .map(std::path::Path::new)
        .and_then(|p| game::validate_root(p).ok())
    {
        set_game_root_override(Some(override_root.root));
    }
    let app = App::new()?;
    app.set_app_version(format!("v{}", env!("CARGO_PKG_VERSION")).into());
    // Override for testing (e.g. an unreachable URL to see the Retry state).
    let api_url = std::env::var("SHIV_API_URL").unwrap_or_else(|_| DEFAULT_API_URL.to_owned());
    let cache = browse::attach(&app, &api_url);
    let pack = std::sync::Arc::new(pack_store::PackStore::system());
    installed::attach(&app, cache, pack.clone());
    if app_settings.show_nsfw_by_default {
        browse::set_show_nsfw(true);
    }
    conflict::attach(&app);
    launch::attach(&app);
    repair::attach(&app);
    crosshair::attach(&app);
    performance::attach(&app, &api_url, pack.clone());
    profiles::attach(&app);
    sources::attach(&app);
    settings::attach(&app, app_settings.clone());
    // Browse lists the added sources' mods from the start, not only once
    // the Sources screen has been opened (and a remembered source filter
    // has something to show).
    sources::load();
    downloads::attach(&app);
    clipboard::attach(&app);
    dnd::attach(&app);
    updater::attach(&app, pack.clone(), app_settings.auto_check_updates);
    pack_store::PackStore::refresh(&app.as_weak(), &pack);
    #[cfg(all(unix, not(target_vendor = "apple")))]
    warm_fallback_fonts();
    let saved_screen = settings::screen_for(app_settings.effective_startup_screen());
    // Debug builds only: `SHIV_SCREEN` overrides the remembered startup screen.
    #[cfg(debug_assertions)]
    let start_screen = std::env::var("SHIV_SCREEN")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map_or(saved_screen, |n| {
            const ALL: [Screen; 9] = [
                Screen::Browse,
                Screen::Installed,
                Screen::Crosshair,
                Screen::Complock,
                Screen::Performance,
                Screen::Repair,
                Screen::Profiles,
                Screen::Activity,
                Screen::Settings,
            ];
            ALL[n.min(ALL.len() - 1)]
        });
    #[cfg(not(debug_assertions))]
    let start_screen = saved_screen;
    if start_screen != Screen::Browse {
        activate_screen(&app, start_screen);
    }
    let out = app.run();
    #[cfg(any(debug_assertions, feature = "dev-probe"))]
    frame_probe::report_if_enabled();
    out
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn warm_fallback_fonts() {
    use std::collections::HashSet;

    use slint::fontique_011::fontique::{FallbackKey, FamilyId, GenericFamily, Script};

    let mut collection = slint::fontique_011::shared_collection();
    // Slint's parley text shaper walks SansSerif/SystemUi/Hani lazily on the
    // first missing glyph, calling fontconfig + mmap on every uncached family.
    // Warming them on a worker populates the shared SystemFonts::family_map
    // while the catalog downloads so scrolling never hits a ~68 ms stall.
    let _ = spawn_worker(
        "shiv-font-warm",
        move || {
            let mut seen = HashSet::<FamilyId>::new();
            for generic in [
                GenericFamily::SansSerif,
                GenericFamily::SystemUi,
                GenericFamily::Emoji,
            ] {
                let ids: Vec<FamilyId> = collection.generic_families(generic).collect();
                for id in ids {
                    if seen.insert(id) {
                        let _ = collection.family(id);
                    }
                }
            }
            for script in [
                *b"Hani", *b"Cyrl", *b"Hira", *b"Kana", *b"Hang", *b"Grek", *b"Arab", *b"Zyyy",
            ] {
                let ids: Vec<FamilyId> = collection
                    .fallback_families(FallbackKey::new(Script::from_bytes(script), None))
                    .collect();
                for id in ids {
                    if seen.insert(id) {
                        let _ = collection.family(id);
                    }
                }
            }
        },
        |_| {},
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use i_slint_backend_testing::ElementHandle;
    use slint::{ComponentHandle, Model, Timer, TimerMode};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    /// Run the event loop until `cond` holds or `timeout` passes. A quit
    /// request left over from an earlier run can end a run early, so the loop
    /// is re-entered until the deadline.
    fn run_until(app: &App, timeout: Duration, cond: impl Fn(&App) -> bool + 'static) -> bool {
        let cond: Rc<dyn Fn(&App) -> bool> = Rc::new(cond);
        let start = Instant::now();
        loop {
            let met = Rc::new(Cell::new(false));
            let quit = Rc::new(Cell::new(false));
            let (flag, sent) = (met.clone(), quit.clone());
            let weak = app.as_weak();
            let check = cond.clone();
            let timer = Timer::default();
            timer.start(TimerMode::Repeated, Duration::from_millis(10), move || {
                if sent.get() {
                    return;
                }
                let done = weak.upgrade().is_some_and(|a| check(&a));
                if done || start.elapsed() > timeout {
                    flag.set(done);
                    sent.set(true);
                    let _ = slint::quit_event_loop();
                }
            });
            slint::run_event_loop().expect("event loop");
            if met.get() {
                return true;
            }
            if quit.get() || start.elapsed() > timeout {
                return false;
            }
        }
    }

    #[test]
    fn a_panicking_worker_still_reports_back() {
        let (tx, rx) = std::sync::mpsc::channel();
        let sent = tx.clone();
        assert!(spawn_worker(
            "shiv-test-ok",
            || 7,
            move |r| sent.send(r).expect("send")
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(Ok(7)));
        assert!(spawn_worker(
            "shiv-test-panic",
            || -> i32 { panic!("boom {}", 1) },
            move |r| tx.send(r).expect("send")
        ));
        let text = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("reported")
            .expect_err("panicked");
        assert!(
            text.contains("internal error") && text.contains("boom 1"),
            "{text}"
        );
    }

    fn test_vpk_v1(entries: &[(&str, &str, &str, &[u8])]) -> Vec<u8> {
        let mut tree = Vec::new();
        let mut blobs = Vec::new();
        for (ext, dir, name, data) in entries {
            tree.extend_from_slice(ext.as_bytes());
            tree.push(0);
            tree.extend_from_slice(dir.as_bytes());
            tree.push(0);
            tree.extend_from_slice(name.as_bytes());
            tree.push(0);
            tree.extend_from_slice(&shiv_core::complock::crc32(data).to_le_bytes());
            tree.extend_from_slice(&0u16.to_le_bytes());
            tree.extend_from_slice(&0x7fffu16.to_le_bytes());
            let off = u32::try_from(blobs.len()).expect("test blob offset");
            let len = u32::try_from(data.len()).expect("test blob length");
            tree.extend_from_slice(&off.to_le_bytes());
            tree.extend_from_slice(&len.to_le_bytes());
            tree.extend_from_slice(&0xffffu16.to_le_bytes());
            blobs.extend_from_slice(data);
            tree.push(0);
            tree.push(0);
        }
        tree.push(0);
        let mut out = Vec::new();
        out.extend_from_slice(&0x55aa_1234u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let tree_len = u32::try_from(tree.len()).expect("test tree len");
        out.extend_from_slice(&tree_len.to_le_bytes());
        out.extend_from_slice(&tree);
        out.extend_from_slice(&blobs);
        out
    }

    fn click(app: &App, label: &str) {
        let el = ElementHandle::find_by_accessible_label(app, label)
            .next()
            .unwrap_or_else(|| panic!("no element labelled {label:?}"));
        el.invoke_accessible_default_action();
    }

    fn scroll_to_button(
        app: &App,
        scroll_id: &str,
        label: &str,
    ) -> i_slint_backend_testing::ElementHandle {
        let find = || {
            ElementHandle::find_by_accessible_label(app, label).find(|e| {
                e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
            })
        };
        if let Some(el) = find() {
            return el;
        }
        let sv = ElementHandle::find_by_element_id(app, scroll_id)
            .next()
            .unwrap_or_else(|| panic!("no scroll container {scroll_id:?}"));
        for _ in 0..35 {
            if let Some(el) = find() {
                return el;
            }
            sv.scroll(0.0, -240.0);
            run_until(app, Duration::from_millis(20), |_| false);
        }
        for _ in 0..35 {
            if let Some(el) = find() {
                return el;
            }
            sv.scroll(0.0, 240.0);
            run_until(app, Duration::from_millis(20), |_| false);
        }
        panic!("no button labelled {label:?} inside {scroll_id:?} after scrolling");
    }

    /// Review focus: API unreachable on startup shows an error with Retry,
    /// and the other screens are still reachable. Then the install state
    /// machine against a stub API. This is the only test that initialises the
    /// Slint platform (it can be set once per process), hence one function.
    #[test]
    fn api_unreachable_shows_retry_and_navigation_still_works() {
        i_slint_backend_testing::init_integration_test_with_system_time();
        // A port that was just free: connection refused.
        let addr = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .expect("bind");
        let app = App::new().expect("app");
        let expected_ver = format!("v{}", env!("CARGO_PKG_VERSION"));
        app.set_app_version(expected_ver.as_str().into());
        browse::attach(&app, &format!("http://{addr}"));
        app.show().expect("show");
        assert!(
            ElementHandle::find_by_accessible_label(&app, &format!("Shiv version {expected_ver}"))
                .next()
                .is_none(),
            "version label is omitted from sidebar chrome and shown in Settings instead"
        );

        let failed = |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Failed;
        assert!(run_until(&app, Duration::from_secs(20), failed));
        let state = app.global::<BrowseState>();
        assert!(state.get_error_text().contains("could not be reached"));

        click(&app, "Retry");
        assert_eq!(state.get_load_state(), LoadState::Loading);
        assert!(run_until(&app, Duration::from_secs(20), failed));

        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Downloads").count(),
            0
        );
        for (expected, label) in [
            (Screen::Installed, "Installed"),
            (Screen::Crosshair, "Crosshair"),
            (Screen::Complock, "CompLock"),
            (Screen::Performance, "Gameinfo.gi"),
            (Screen::Repair, "Repair"),
            (Screen::Profiles, "Profiles"),
            (Screen::Activity, "Activity"),
            (Screen::Settings, "Settings"),
            (Screen::Browse, "Browse"),
        ] {
            click(&app, label);
            assert_eq!(app.get_screen(), expected, "{label}");
        }
        let api = stub_api();
        install_cancel_and_failure(&api);
        nsfw_flow(&api);
        installed_nsfw_flow(&api);
        download_picker_flow(&api);
        detail_flow();
        local_pak_contents_flow();
        #[cfg(unix)]
        profiles_flow();
        installed_screen();
        registry_flow();
        registry_blocked_flow();
        launch_flow();
        repair_flow();
        crosshair_flow();
        performance_flow();
        complock_options_flow();
        complock_artifact_store_flow();
        drift_reset_flow();
        downloads::storm::progress_storm_flow(&app);
        activity_flow();
        settings_and_tracker_flow();
        clipboard_url_flow();
    }

    fn complock_artifact_store_flow() {
        use shiv_core::complock;
        use shiv_core::perf::CatalogCache;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(temp.path().join("game"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let baked_pak = complock::release_for("complock-soundcap", None).expect("baked soundcap");
        let vpk = temp.path().join("pak03_dir.vpk");
        std::fs::write(&vpk, b"seed soundcap bytes").expect("seed vpk");
        let guard = shiv_core::install::InstallGuard::acquire(&paths.addons).expect("guard");
        shiv_core::install::install_files_in_slots(
            &[vpk],
            shiv_core::install::ModMeta {
                mod_id: "complock-soundcap".into(),
                name: "CompLock Sound cap".into(),
                version: Some(complock::revision(baked_pak)),
                version_label: complock::updated_date("complock-soundcap").map(str::to_owned),
                thumbnail_url: None,
                nsfw: false,
                hero: None,
                category: None,
            },
            &paths,
            || false,
            complock::last_slot(),
            None,
            guard.permit(),
        )
        .expect("seed soundcap");
        drop(guard);

        let pack_json = r#"{"game":"6860","gameinfo":"GameInfo { ConVars { fps_max \"1\" } }","files":{"soundcap":{"parts":[{"name":"pak10_dir.vpk","size":100,"crc":123456789,"csize":50,"url":["/dl/pack/soundcap-new.z"]}]}},"base":[],"option":[{"id":"soundcap","group":"perf","title":"Sound cap","pak":"soundcap","updated":{"date":"2026-12-01"}}]}"#;
        let meta_json = format!(
            r#"{{"schema":{},"model":{},"requires_shiv":null,"game":"6860","fetched":"2026-12-01","source":"https://deadlockconfig.com/","source_sha256":"96a3daca089a305fc2fd57be42acd89e7e18937971783fa1113d310c47f3f9e4"}}"#,
            complock::ARTIFACT_SCHEMA,
            complock::MODEL_LEVEL,
        );
        let allow_live = Arc::new(AtomicBool::new(false));
        let allow_live_fetch = allow_live.clone();
        let cache_dir = temp.path().join("pack-cache");
        let store = Arc::new(pack_store::PackStore::new(
            Arc::new(move |url| {
                if !allow_live_fetch.load(Ordering::Acquire) {
                    return Err("offline before artifact refresh".into());
                }
                if url == complock::ARTIFACT_META_URL {
                    Ok(meta_json.clone())
                } else if url == complock::ARTIFACT_PACK_URL {
                    Ok(pack_json.to_owned())
                } else {
                    Err(format!("unexpected url {url}"))
                }
            }),
            Some(cache_dir),
        ));

        let app = App::new().expect("app");
        let located = paths.clone();
        let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
        let cache = browse::attach_with(&app, DEFAULT_API_URL, &locate);
        installed::attach_with(
            &app,
            cache,
            installed::Deps {
                locate: locate.clone(),
                running: Arc::new(|| false),
                download: Arc::new(|_, _| Err("no network in tests".into())),
                pack: store.clone(),
            },
        );
        app.show().expect("show");
        app.set_screen(Screen::Installed);
        let store_idle = store.clone();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            let s = a.global::<InstalledState>();
            s.get_load_state() == LoadState::Ready && !s.get_busy() && !store_idle.is_busy()
        }));
        assert!(
            app.global::<InstalledState>()
                .get_rows()
                .iter()
                .find(|r| r.id.as_str() == "complock-soundcap")
                .is_some_and(|r| !r.update),
            "baked soundcap should initially be up to date"
        );

        allow_live.store(true, Ordering::Release);
        pack_store::PackStore::refresh(&app.as_weak(), &store);
        assert!(
            run_until(&app, Duration::from_secs(20), |a| {
                a.global::<InstalledState>()
                    .get_rows()
                    .iter()
                    .find(|r| r.id.as_str() == "complock-soundcap")
                    .is_some_and(|r| r.update && r.update_label.as_str() == "Update to 2026-12-01")
            }),
            "live artifact should surface update in Installed without changing assets"
        );

        let waiting_meta = format!(
            r#"{{"schema":{},"model":{},"requires_shiv":"0.8.0","game":"6860","fetched":"2026-12-02","source_sha256":"{}"}}"#,
            complock::ARTIFACT_SCHEMA,
            complock::MODEL_LEVEL + 1,
            "a".repeat(64),
        );
        let waiting_store = Arc::new(pack_store::PackStore::new(
            Arc::new(move |url| {
                if url == complock::ARTIFACT_META_URL {
                    Ok(waiting_meta.clone())
                } else {
                    Err(format!("waiting model must not fetch {url}"))
                }
            }),
            None,
        ));
        let app2 = App::new().expect("app2");
        let located2 = paths;
        performance::attach_with(
            &app2,
            performance::Deps {
                locate: Arc::new(move || Ok(located2.clone())),
                running: Arc::new(|| false),
                fetch: Arc::new(|_| Ok(Some(("\"e1\"".into(), PERF_CATALOG.as_bytes().to_vec())))),
                cache: Some(CatalogCache::new(temp.path().join("perf-cache"))),
                pack_download: Arc::new(|_, _, _, _| Err("no downloads in tests".into())),
                pack: waiting_store.clone(),
            },
        );
        app2.show().expect("show2");
        app2.set_screen(Screen::Complock);
        app2.global::<PerfState>().invoke_shown();
        pack_store::PackStore::refresh(&app2.as_weak(), &waiting_store);
        let waiting_check = waiting_store.clone();
        assert!(run_until(&app2, Duration::from_secs(20), move |a| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && waiting_check.current().waiting()
        }));
        assert!(
            app2.global::<PerfState>().get_complock().available,
            "card must stay usable while requires_shiv release is unknown"
        );

        waiting_store.set_latest_release(Some("v0.7.0".into()));
        performance::pack_changed();
        assert!(
            app2.global::<PerfState>().get_complock().available,
            "card must stay usable before v0.8.0 ships"
        );

        waiting_store.set_latest_release(Some("v0.8.0".into()));
        performance::pack_changed();
        let card = app2.global::<PerfState>().get_complock();
        assert!(!card.available);
        assert_eq!(card.subtitle.as_str(), complock::UPDATE_NEEDED);
    }

    /// Drift on the Installed screen (issue #21) over a temp game: a
    /// CompLock pak installed from the soundcap fixture shows nothing; a
    /// hand-added pak whose addoninfo names a pack entry CompLock retired
    /// shows Retired with no reset; edited files show Modified, Reset to
    /// release reinstalls the published bytes and keeps the edited ones,
    /// Restore previous puts them back, and both refuse while Deadlock runs.
    fn drift_reset_flow() {
        use shiv_core::complock;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let work = temp.path().join("work");
        std::fs::create_dir_all(&work).expect("work");
        let served = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../shiv-core/tests/data/complock-soundcap-part.z"
        ))
        .expect("the soundcap fixture");
        let id = "complock-soundcap";
        let pak = complock::release_for(id, None).expect("soundcap is published");
        let piece = work.join("piece.z");
        std::fs::write(&piece, &served).expect("piece");
        let release = work.join(&pak.parts[0].name);
        complock::unpack_pak(
            std::slice::from_ref(&piece),
            &release,
            pak.parts[0].crc,
            pak.parts[0].size,
            pak.parts[0].csize,
            pak.parts[0].urls.first().map(String::as_str).unwrap_or(""),
        )
        .expect("unpack the fixture");
        let meta = shiv_core::install::ModMeta {
            mod_id: id.into(),
            name: "Sound cap".into(),
            version: Some(complock::revision(pak)),
            version_label: complock::updated_date(id).map(str::to_owned),
            thumbnail_url: None,
            nsfw: false,
            hero: None,
            category: None,
        };
        shiv_core::install::install_files(
            std::slice::from_ref(&release),
            meta,
            &paths,
            || false,
            shiv_core::install::InstallGuard::acquire(&paths.addons)
                .expect("install lock")
                .permit(),
        )
        .expect("install soundcap");
        let installed = || {
            shiv_core::sidecar::group(&paths.addons)
                .into_iter()
                .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == id))
                .expect("soundcap installed")
                .vpks[0]
                .file
                .clone()
        };
        let src = tempfile::tempdir().expect("src");
        std::fs::write(
            src.path().join("addoninfo.txt"),
            "\"AddonInfo\"\n{\n    addontitle \"Thicker outlines (Vulkan) - HoppCX\"\n    addonauthor \"HoppCX\"\n}\n",
        )
        .expect("addoninfo");
        vpkmanager::pack_directory(src.path(), &paths.addons.join("pak58_dir.vpk"))
            .expect("retired pak");

        let running = Arc::new(AtomicBool::new(false));
        let downloads = Arc::new(AtomicUsize::new(0));
        let (flag, count, located) = (running.clone(), downloads.clone(), paths.clone());
        let app = App::new().expect("app");
        installed::attach_with(
            &app,
            Arc::new(thumbs::Cache::with_fetcher(1 << 20, |_| None)),
            installed::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
                download: Arc::new(move |url, dest| {
                    assert!(
                        url.starts_with("https://deadlockconfig.com/dl/"),
                        "the part url resolved on the site: {url}"
                    );
                    count.fetch_add(1, Ordering::Relaxed);
                    std::fs::write(dest, &served).map_err(|e| e.to_string())
                }),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.show().expect("show");
        let row = |a: &App, key: &str| {
            a.global::<InstalledState>()
                .get_rows()
                .iter()
                .find(|r| r.id.as_str() == key)
        };
        let settled = |a: &App| {
            let s = a.global::<InstalledState>();
            s.get_load_state() == LoadState::Ready && !s.get_busy()
        };
        app.set_screen(Screen::Installed);
        assert!(run_until(&app, Duration::from_secs(20), settled));
        let pristine = row(&app, id).expect("soundcap row");
        assert_eq!(pristine.drift.as_str(), "");
        assert!(!pristine.can_reset && !pristine.can_restore);
        let retired = row(&app, "pak58_dir.vpk").expect("the hand-added pak");
        assert_eq!(
            retired.drift.as_str(),
            installed::drift_text(shiv_core::drift::Drift::Retired)
        );
        assert!(!retired.can_reset && !retired.can_restore);

        let published = std::fs::read(installed()).expect("installed bytes");
        let mut edited = published.clone();
        edited.extend_from_slice(b"edited by hand");
        std::fs::write(installed(), &edited).expect("edit");
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a)
                && row(a, id).is_some_and(|r| {
                    r.can_reset
                        && r.drift.as_str()
                            == installed::drift_text(shiv_core::drift::Drift::Modified)
                })
        }));

        running.store(true, Ordering::Relaxed);
        click(&app, "Reset to release");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text().contains("running")
        }));
        assert_eq!(std::fs::read(installed()).expect("read"), edited);
        assert_eq!(
            downloads.load(Ordering::Relaxed),
            0,
            "refused before the download"
        );
        running.store(false, Ordering::Relaxed);
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a) && !a.global::<InstalledState>().get_game_running()
        }));

        click(&app, "Reset to release");
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a)
                && row(a, id)
                    .is_some_and(|r| r.drift.as_str() == "" && r.can_restore && !r.can_reset)
        }));
        assert_eq!(std::fs::read(installed()).expect("read"), published);
        assert_eq!(downloads.load(Ordering::Relaxed), pak.parts[0].urls.len());
        assert!(
            app.global::<InstalledState>()
                .get_banner_text()
                .contains("Reset Sound cap to release"),
            "{}",
            app.global::<InstalledState>().get_banner_text()
        );

        running.store(true, Ordering::Relaxed);
        click(&app, "Restore previous");
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            a.global::<crate::RestoreState>().get_open()
        }));
        let restore = app.global::<crate::RestoreState>();
        assert_eq!(restore.get_mod_name().as_str(), "Sound cap");
        assert!(!restore.get_backup_version().is_empty());
        click(&app, "Restore");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !a.global::<crate::RestoreState>().get_open()
                && !s.get_busy()
                && s.get_banner_text().contains("running")
        }));
        assert_eq!(std::fs::read(installed()).expect("read"), published);
        running.store(false, Ordering::Relaxed);
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a) && !a.global::<InstalledState>().get_game_running()
        }));

        click(&app, "Restore previous");
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            a.global::<crate::RestoreState>().get_open()
        }));
        click(&app, "Restore");
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a)
                && row(a, id).is_some_and(|r| {
                    r.can_reset
                        && r.drift.as_str()
                            == installed::drift_text(shiv_core::drift::Drift::Modified)
                })
        }));
        assert!(
            app.global::<InstalledState>()
                .get_banner_text()
                .contains("Restored Sound cap"),
            "{}",
            app.global::<InstalledState>().get_banner_text()
        );
        assert_eq!(std::fs::read(installed()).expect("read"), edited);

        // An outdated (but unmodified) CompLock mod offers "Update to <date>"
        // instead of "Reset to release" (#70) and never prints CRC32 in detail (#63).
        std::fs::write(installed(), &published).expect("put published bytes back");
        let mut outdated = shiv_core::sidecar::read(&paths.addons, id)
            .expect("sidecar")
            .expect("present");
        outdated.version = Some("crc32:00000000".into());
        outdated.version_label = Some("2026-10-01".into());
        let ok_stamp = shiv_core::sidecar::Stamp::of_files(std::iter::once(installed().as_path()))
            .expect("stamp");
        outdated.stamps = Some(vec![ok_stamp]);
        shiv_core::sidecar::write(&paths.addons, &outdated).expect("write outdated");
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a)
                && row(a, id).is_some_and(|r| {
                    r.pill.as_str() == "Update available" && r.update && !r.can_reset
                })
        }));
        let outdated_row = row(&app, id).expect("outdated row");
        assert_eq!(outdated_row.source_label.as_str(), "CompLock");
        assert_eq!(outdated_row.detail.as_str(), "Updated 2026-10-01");
        assert!(outdated_row.about.contains("crc32:00000000"));
        assert!(
            outdated_row.update_label.starts_with("Update to "),
            "{}",
            outdated_row.update_label
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Reset to release").count(),
            0
        );
        click(&app, &outdated_row.update_label);
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            settled(a) && row(a, id).is_some_and(|r| !r.update && r.drift.as_str() == "")
        }));
        assert!(
            app.global::<InstalledState>()
                .get_banner_text()
                .contains("Updated Sound cap"),
            "{}",
            app.global::<InstalledState>().get_banner_text()
        );
        app.hide().expect("hide");
    }

    /// Real-artifact check for issue #21: the Installed screen over a temp
    /// copy of an addons folder (`SHIV_ADDONS_COPY`, never the live one)
    /// prints every row's drift; a pak whose addoninfo names a pack entry
    /// CompLock retired (Thicker outlines) shows Retired with no reset.
    /// Initialises the Slint platform, so run it on its own.
    #[test]
    #[ignore = "needs SHIV_ADDONS_COPY, a copy of a real addons folder"]
    fn real_addons_show_their_drift() {
        use std::sync::Arc;
        let Ok(copy) = std::env::var("SHIV_ADDONS_COPY") else {
            return;
        };
        i_slint_backend_testing::init_integration_test_with_system_time();
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let status = std::process::Command::new("cp")
            .arg("-a")
            .arg(format!("{copy}/."))
            .arg(&paths.addons)
            .status()
            .expect("cp");
        assert!(status.success());
        let located = paths.clone();
        let app = App::new().expect("app");
        installed::attach_with(
            &app,
            Arc::new(thumbs::Cache::with_fetcher(1 << 20, |_| None)),
            installed::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(|| false),
                download: Arc::new(|_, _| Err("no network in this check".into())),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.show().expect("show");
        app.set_screen(Screen::Installed);
        assert!(run_until(&app, Duration::from_secs(60), |a| {
            let s = a.global::<InstalledState>();
            s.get_load_state() == LoadState::Ready && !s.get_busy()
        }));
        let rows: Vec<_> = app.global::<InstalledState>().get_rows().iter().collect();
        for r in &rows {
            eprintln!(
                "{:<28} {:<40} drift={:?} reset={} restore={}",
                r.id, r.name, r.drift, r.can_reset, r.can_restore
            );
        }
        let retired = installed::drift_text(shiv_core::drift::Drift::Retired);
        let outline_ids: Vec<String> = shiv_core::sidecar::group(&paths.addons)
            .iter()
            .filter(|m| {
                m.vpks.iter().any(|v| {
                    shiv_core::complock::identify(&v.file)
                        .is_some_and(|i| i.title.starts_with("Thicker outlines"))
                })
            })
            .map(|m| {
                m.sidecar.as_ref().map_or_else(
                    || {
                        m.vpks[0]
                            .file
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .into_owned()
                    },
                    |s| s.mod_id.clone(),
                )
            })
            .collect();
        let outlines: Vec<_> = rows
            .iter()
            .filter(|r| outline_ids.iter().any(|id| id == r.id.as_str()))
            .collect();
        assert!(
            !outlines.is_empty(),
            "the copy has the Thicker outlines pak"
        );
        assert!(outlines.iter().all(|r| r.drift == retired && !r.can_reset));
        app.hide().expect("hide");
    }

    /// Real-artifact check for CompLock pak installs: the Performance
    /// screen with the app's own dependencies (real client, real site, real
    /// game-running check), only `locate` pointed at a temp copy of an
    /// addons folder and gameinfo.gi (`SHIV_ADDONS_COPY`,
    /// `SHIV_GAMEINFO_COPY`). Initialises the Slint platform: run it alone.
    #[test]
    #[ignore = "network; needs SHIV_ADDONS_COPY and SHIV_GAMEINFO_COPY"]
    fn real_complock_paks_install_through_the_ui() {
        use std::sync::Arc;
        let (Ok(addons), Ok(gameinfo)) = (
            std::env::var("SHIV_ADDONS_COPY"),
            std::env::var("SHIV_GAMEINFO_COPY"),
        ) else {
            return;
        };
        i_slint_backend_testing::init_integration_test_with_system_time();
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        assert!(
            std::process::Command::new("cp")
                .arg("-a")
                .arg(format!("{addons}/."))
                .arg(&paths.addons)
                .status()
                .expect("cp")
                .success()
        );
        std::fs::copy(&gameinfo, &paths.gameinfo).expect("gameinfo");
        let mut deps =
            performance::Deps::system(DEFAULT_API_URL, Arc::new(pack_store::PackStore::baked()));
        let located = paths.clone();
        deps.locate = Arc::new(move || Ok(located.clone()));
        let app = App::new().expect("app");
        downloads::attach(&app);
        performance::attach_with(&app, deps);
        app.show().expect("show");
        app.set_screen(Screen::Complock);
        app.global::<PerfState>().invoke_shown();
        assert!(run_until(&app, Duration::from_secs(60), |a| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && s.get_pack_rows().row_count() > 0
        }));
        let rows: Vec<_> = app.global::<PerfState>().get_pack_rows().iter().collect();
        let paks: Vec<String> = rows
            .iter()
            .filter(|r| r.has_pak)
            .map(|r| r.id.to_string())
            .collect();
        eprintln!("pak rows: {paks:?}");
        for id in &paks {
            app.global::<PerfState>()
                .invoke_install_pack(id.as_str().into());
        }
        let settled = |a: &App| {
            let rows: Vec<_> = a.global::<DownloadsState>().get_rows().iter().collect();
            !rows.is_empty()
                && rows.iter().all(|r| {
                    matches!(
                        r.phase,
                        DownloadPhase::Done | DownloadPhase::Failed | DownloadPhase::Cancelled
                    )
                })
        };
        let done = run_until(&app, Duration::from_secs(300), settled);
        for r in app.global::<DownloadsState>().get_rows().iter() {
            eprintln!("download {} {:?} {}", r.id, r.phase, r.detail);
        }
        for m in shiv_core::sidecar::group(&paths.addons) {
            eprintln!(
                "{:?} {:?}",
                m.sidecar.map(|s| s.mod_id),
                m.vpks.iter().map(|v| v.file.clone()).collect::<Vec<_>>()
            );
        }
        assert!(done, "the downloads settled");
        for r in app.global::<DownloadsState>().get_rows().iter() {
            assert_eq!(r.phase, DownloadPhase::Done, "{}: {}", r.id, r.detail);
        }
        app.hide().expect("hide");
    }

    /// Renders the Performance page at the default window size with the
    /// software renderer and the live CompLock catalog, to
    /// `SHIV_RENDER_OUT` (a PNG path); `SHIV_SMOKE_SEED` gives `gameinfo.gi`
    /// and `addons/`. `SHIV_RENDER_SECTION=1` shows All settings instead.
    /// Initialises the Slint platform: run it alone.
    #[test]
    #[ignore = "network; needs SHIV_RENDER_OUT and SHIV_SMOKE_SEED"]
    fn real_render_performance_page() {
        use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
        use std::sync::Arc;
        let (Ok(out), Ok(seed)) = (
            std::env::var("SHIV_RENDER_OUT"),
            std::env::var("SHIV_SMOKE_SEED"),
        ) else {
            return;
        };
        slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
            mock_time: false,
            threading: true,
            renderer_name: Some("software".into()),
        })))
        .expect("platform");
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let seed = std::path::PathBuf::from(seed);
        assert!(
            std::process::Command::new("cp")
                .arg("-a")
                .arg(seed.join("addons/."))
                .arg(&paths.addons)
                .status()
                .expect("cp")
                .success()
        );
        std::fs::copy(seed.join("gameinfo.gi"), &paths.gameinfo).expect("gameinfo");
        let app = App::new().expect("app");
        let located = paths.clone();
        let mut perf =
            performance::Deps::system(DEFAULT_API_URL, Arc::new(pack_store::PackStore::baked()));
        perf.locate = Arc::new(move || Ok(located.clone()));
        performance::attach_with(&app, perf);
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        app.show().expect("show");
        let section = std::env::var("SHIV_RENDER_SECTION")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        app.set_screen(if section == 1 {
            Screen::Performance
        } else {
            Screen::Complock
        });
        app.global::<PerfState>().invoke_shown();
        assert!(run_until(&app, Duration::from_secs(60), |a| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && s.get_pack_rows().row_count() > 0
        }));
        run_until(&app, Duration::from_millis(300), |_| false);
        let shot = app.window().take_snapshot().expect("snapshot");
        image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
            .expect("image")
            .save(&out)
            .expect("png");
        eprintln!("rendered {}x{} to {out}", shot.width(), shot.height());
        app.hide().expect("hide");
    }

    /// Render the offline shell (with sample sidebar state: version, profile,
    /// tracker icons, Launch + vanilla) to `SHIV_SNAPSHOT_OUT`. Run alone.
    #[test]
    #[ignore = "snapshot; set SHIV_SNAPSHOT_OUT"]
    fn render_app_snapshot() {
        use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
        use shiv_core::settings::AppSettings;
        use shiv_core::steam_user::SteamAccount;
        use slint::{ModelRc, SharedString, VecModel};
        use std::rc::Rc;
        use std::sync::Arc;

        let Ok(out) = std::env::var("SHIV_SNAPSHOT_OUT") else {
            return;
        };
        slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
            mock_time: false,
            threading: true,
            renderer_name: Some("software".into()),
        })))
        .expect("platform");
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        std::fs::write(
            &paths.gameinfo,
            "\"GameInfo\"\n{\n\tFileSystem { SearchPaths { Game citadel/addons } }\n}\n",
        )
        .expect("gameinfo");
        let api = stub_api();

        let app = App::new().expect("app");
        app.set_app_version(format!("v{}", env!("CARGO_PKG_VERSION")).into());
        let located = paths.clone();
        browse::attach_with(
            &app,
            &api,
            &(Arc::new(move || Ok(located.clone())) as browse::Locate),
        );
        let mut ldeps = launch::Deps {
            locate: {
                let p = paths.clone();
                Arc::new(move || Ok(p.clone()))
            },
            check: Arc::new(|_| Vec::new()),
            launch: Arc::new(|_, _| Ok(())),
            running: Arc::new(|| false),
            vanilla: Arc::new(|_, _| Ok(())),
            fix_mount: Arc::new(|_| Ok(false)),
            can_detect: true,
            poll: Duration::from_millis(50),
            timeout: Duration::from_secs(1),
        };
        ldeps.can_detect = true;
        launch::attach_with(&app, ldeps);
        let mut saved = AppSettings::default();
        if std::env::var_os("SHIV_SNAPSHOT_TOP").is_some() {
            saved.nav_layout = shiv_core::settings::NavLayout::TopBar;
        }
        settings::attach_with(
            &app,
            saved,
            settings::Deps {
                settings_path: Some(temp.path().join("settings.json")),
                discover_accounts: Arc::new(|| {
                    vec![SteamAccount {
                        account_id: 64_826_869,
                        persona_name: "luxus".into(),
                        account_name: "pureluxus".into(),
                        most_recent: true,
                        auto_login: true,
                        timestamp: 1_795_801_798,
                    }]
                }),
                detect_game: {
                    let p = paths.clone();
                    Arc::new(move || Ok(p.clone()))
                },
                opener: Arc::new(|_| Ok(())),
            },
        );
        app.global::<ProfilesState>().set_set_up(true);
        app.global::<ProfilesState>()
            .set_names(ModelRc::from(Rc::new(VecModel::from(vec![
                SharedString::from("Default"),
                SharedString::from("Comp"),
            ]))));
        app.global::<ProfilesState>().set_active_index(0);
        let (width, height) = std::env::var("SHIV_SNAPSHOT_SIZE")
            .ok()
            .and_then(|raw| {
                let (w, h) = raw.split_once('x')?;
                Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))
            })
            .unwrap_or((1120.0, 760.0));
        app.window()
            .set_size(slint::LogicalSize::new(width, height));
        app.show().expect("show");
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            a.global::<SettingsState>().get_tracker_ready()
                && a.global::<BrowseState>().get_load_state() == LoadState::Ready
        }));
        if std::env::var_os("SHIV_SNAPSHOT_GAMEINFO").is_some() {
            let tiers = Rc::new(VecModel::from(vec![
                PerfTier {
                    label: "Pretty".into(),
                    name: "Pretty".into(),
                    blurb: String::new().into(),
                    available: true,
                },
                PerfTier {
                    label: "Balanced".into(),
                    name: "Balanced".into(),
                    blurb: String::new().into(),
                    available: true,
                },
                PerfTier {
                    label: "Sweaty".into(),
                    name: "Sweaty".into(),
                    blurb: String::new().into(),
                    available: true,
                },
                PerfTier {
                    label: "Potato".into(),
                    name: "Potato".into(),
                    blurb: String::new().into(),
                    available: true,
                },
            ]));
            let perf = app.global::<PerfState>();
            perf.set_load_state(LoadState::Ready);
            perf.set_presets_locked(true);
            perf.set_tiers(ModelRc::from(tiers));
            perf.set_status("Catalog preview · CompLock mods are enabled".into());
            perf.set_list_note("Individual settings stay editable.".into());
            app.set_screen(Screen::Performance);
        }
        run_until(&app, Duration::from_millis(250), |_| false);
        let shot = app.window().take_snapshot().expect("snapshot");
        image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec())
            .expect("image")
            .save(&out)
            .expect("png");
        eprintln!(
            "rendered snapshot {}x{} to {out}",
            shot.width(),
            shot.height()
        );
        app.hide().expect("hide");
    }

    /// End-to-end smoke of the release against live sources, in a temp
    /// game root seeded from copies (`SHIV_SMOKE_SEED`: a folder holding
    /// `addons/`, `gameinfo.gi` and optionally a saved `shiv-sources.json`).
    /// Every screen gets the app's own dependencies except `locate`. Each
    /// flow is recorded pass/fail; the test fails if any flow failed.
    /// Initialises the Slint platform: run it alone.
    #[test]
    #[ignore = "network; needs SHIV_SMOKE_SEED"]
    #[allow(clippy::too_many_lines, reason = "one scripted smoke, flow by flow")]
    fn real_end_to_end_smoke() {
        use shiv_core::registry::Registry;
        use std::sync::Arc;
        let Ok(seed) = std::env::var("SHIV_SMOKE_SEED") else {
            return;
        };
        i_slint_backend_testing::init_integration_test_with_system_time();
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let seed = std::path::PathBuf::from(seed);
        assert!(
            std::process::Command::new("cp")
                .arg("-a")
                .arg(seed.join("addons/."))
                .arg(&paths.addons)
                .status()
                .expect("cp")
                .success()
        );
        std::fs::copy(seed.join("gameinfo.gi"), &paths.gameinfo).expect("gameinfo");
        if seed.join("shiv-sources.json").is_file() {
            std::fs::copy(
                seed.join("shiv-sources.json"),
                paths.root.join("shiv-sources.json"),
            )
            .expect("sources");
        }

        let seeded: Vec<shiv_core::sidecar::Sidecar> = shiv_core::sidecar::group(&paths.addons)
            .into_iter()
            .filter_map(|m| m.sidecar)
            .collect();
        let app = App::new().expect("app");
        let located = paths.clone();
        let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
        let cache = browse::attach_with(&app, DEFAULT_API_URL, &locate);
        sources::attach_with(&app, locate.clone());
        let client = Arc::new(shiv_api::Client::new(DEFAULT_API_URL));
        installed::attach_with(
            &app,
            cache,
            installed::Deps {
                locate: locate.clone(),
                running: Arc::new(shiv_core::game::running_here),
                download: Arc::new(move |url, dest| {
                    client
                        .fetch_cancellable(
                            url,
                            dest,
                            &std::sync::atomic::AtomicBool::new(false),
                            |_, _| {},
                            None,
                        )
                        .map_err(|e| e.to_string())
                }),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        let mut perf =
            performance::Deps::system(DEFAULT_API_URL, Arc::new(pack_store::PackStore::baked()));
        perf.locate = locate.clone();
        performance::attach_with(&app, perf);
        downloads::attach(&app);
        app.show().expect("show");

        let mut table: Vec<(&str, bool, String)> = Vec::new();
        let wait = |secs: u64, cond: Box<dyn Fn(&App) -> bool>| {
            run_until(&app, Duration::from_secs(secs), move |a| cond(a))
        };

        // Sources: the saved list loads, and our live descriptor is added.
        app.set_screen(Screen::Settings);
        app.global::<SettingsState>().set_tab(1);
        app.global::<SourcesState>().invoke_refresh();
        let loaded = wait(
            20,
            Box::new(|a| {
                let s = a.global::<crate::SourcesState>();
                s.get_banner_text().is_empty() && s.get_add_error().is_empty()
            }),
        );
        let sources = app.global::<crate::SourcesState>();
        table.push((
            "sources: saved list loads",
            loaded && sources.get_banner_text().is_empty(),
            sources.get_banner_text().to_string(),
        ));
        sources.set_add_url("https://luxus.github.io/deadlock-mods/dmm-source.json".into());
        sources.invoke_add();
        let reviewed = wait(
            30,
            Box::new(|a| {
                a.global::<crate::SourcesState>().get_review_open()
                    || !a.global::<crate::SourcesState>().get_add_error().is_empty()
            }),
        );
        let review_ok = reviewed && sources.get_review_open();
        let review_detail = format!("{} {}", sources.get_review_name(), sources.get_add_error());
        if review_ok {
            sources.invoke_confirm_add();
        }
        let added = review_ok
            && wait(10, Box::new(|_| true))
            && Registry::load(&paths).is_ok_and(|r| {
                r.sources().iter().any(|s| {
                    s.descriptor_url.ends_with("/deadlock-mods/dmm-source.json")
                        && !s.api_origins.is_empty()
                })
            });
        table.push((
            "sources: add our dmm-source.json",
            added,
            format!("{review_detail} {}", sources.get_add_error()),
        ));

        // Browse: our registry's mod is listed.
        let registry = Registry::load(&paths).ok();
        let source = registry
            .as_ref()
            .and_then(|r| r.sources().iter().find(|s| s.source_id == "luxus").cloned());
        let iqb = source
            .as_ref()
            .map(|s| s.mod_id_of("improved-quickbuy"))
            .unwrap_or_default();
        app.set_screen(Screen::Browse);
        let wanted = iqb.clone();
        let listed = !iqb.is_empty()
            && wait(
                60,
                Box::new(move |a| {
                    let mods = a.global::<BrowseState>().get_mods();
                    (0..mods.row_count())
                        .filter_map(|i| mods.row_data(i))
                        .any(|r| r.id.as_str() == wanted)
                }),
            );
        table.push(("browse: registry mod listed", listed, iqb.clone()));

        // Install the registry mod from Browse.
        app.global::<BrowseState>()
            .invoke_install(iqb.as_str().into());
        let sidecar = paths.addons.join(format!(".shiv/{iqb}.json"));
        let s2 = sidecar.clone();
        let installed_ok = listed && wait(120, Box::new(move |_| s2.is_file()));
        let version = shiv_core::sidecar::read(&paths.addons, &iqb)
            .ok()
            .flatten()
            .and_then(|s| s.version);
        table.push((
            "browse: install registry mod",
            installed_ok,
            format!("{version:?}"),
        ));

        // CompLock: HUD++ and the two-part pak through CompLock.
        app.set_screen(Screen::Complock);
        app.global::<PerfState>().invoke_shown();
        let perf_ready = wait(
            60,
            Box::new(|a| {
                let s = a.global::<PerfState>();
                s.get_load_state() == LoadState::Ready && s.get_pack_rows().row_count() > 0
            }),
        );
        // Every pak CompLock offers, all started at once: the downloads race,
        // the slots must not. Each option installs its pak, or its default
        // choice's; HUD++ its default damage numbers.
        let mut wanted: Vec<(String, String)> = vec![(
            "hud".to_owned(),
            shiv_core::complock::hud()
                .and_then(|h| {
                    h.pak_of_choice(h.choices.iter().position(|c| c.default).unwrap_or(0))
                })
                .map(|p| p.parts[0].name.clone())
                .unwrap_or_default(),
        )];
        for o in shiv_core::complock::options() {
            let pak = o.pak.as_ref().or_else(|| {
                o.choices
                    .iter()
                    .find(|c| c.default)
                    .or(o.choices.first())
                    .and_then(|c| c.pak.as_ref())
            });
            if let Some(pak) = pak {
                wanted.push((o.id.clone(), pak.parts[0].name.clone()));
            }
        }
        for (id, _) in &wanted {
            app.global::<PerfState>()
                .invoke_install_pack(id.as_str().into());
        }
        let ids: Vec<String> = wanted
            .iter()
            .map(|(id, _)| format!("complock-{id}"))
            .collect();
        let all = ids.clone();
        let settled = perf_ready
            && wait(
                600,
                Box::new(move |a| {
                    let rows = a.global::<crate::DownloadsState>().get_rows();
                    all.iter().all(|id| {
                        rows.iter().any(|r| {
                            r.id.as_str() == id
                                && matches!(r.phase, DownloadPhase::Done | DownloadPhase::Failed)
                        })
                    })
                }),
            );
        let mut pack_ok = settled;
        let mut pack_detail = String::new();
        let mut slots_ok = settled;
        let mut slots_detail = String::new();
        for ((id, name), mod_id) in wanted.iter().zip(&ids) {
            let row = app
                .global::<crate::DownloadsState>()
                .get_rows()
                .iter()
                .find(|r| r.id.as_str() == mod_id);
            pack_ok &= row.as_ref().is_some_and(|r| r.phase == DownloadPhase::Done);
            pack_detail.push_str(&format!(
                "{id}: {} ",
                row.map(|r| r.detail.to_string()).unwrap_or_default()
            ));
            let got = shiv_core::sidecar::read(&paths.addons, mod_id)
                .ok()
                .flatten()
                .map(|s| s.vpks.join(","))
                .unwrap_or_default();
            slots_ok &= got == *name && paths.addons.join(name).is_file();
            slots_detail.push_str(&format!("{id} {got} (site {name}); "));
        }
        table.push(("complock: install every pak at once", pack_ok, pack_detail));
        table.push((
            "complock: slots follow the site (HUD++ pak01 ...)",
            slots_ok,
            slots_detail,
        ));
        // A mod that sat on a CompLock slot is still installed, elsewhere.
        let others_ok = seeded.iter().all(|s| {
            shiv_core::sidecar::read(&paths.addons, &s.mod_id)
                .ok()
                .flatten()
                .is_some_and(|now| now.vpks.iter().all(|v| paths.addons.join(v).is_file()))
        });
        let others: Vec<String> = seeded
            .iter()
            .filter_map(|s| {
                shiv_core::sidecar::read(&paths.addons, &s.mod_id)
                    .ok()
                    .flatten()
            })
            .map(|s| format!("{} {}", s.name, s.vpks.join(",")))
            .collect();
        table.push(("complock: other mods kept", others_ok, others.join("; ")));

        // CompLock: stage their convars and apply them to gameinfo.gi.
        app.global::<PerfState>().invoke_stage_complock();
        app.global::<PerfState>().invoke_apply();
        let applied = wait(
            30,
            Box::new(|a| {
                let s = a.global::<PerfState>();
                !s.get_busy()
                    && (s.get_result_title() == "Settings applied" || s.get_result_error())
            }),
        );
        let perf = app.global::<PerfState>();
        table.push((
            "complock: apply convars",
            applied && perf.get_result_title() == "Settings applied",
            format!("{} {}", perf.get_result_title(), perf.get_result_detail()),
        ));

        // Update in place: HUD++ again is still one mod.
        app.global::<PerfState>().invoke_install_pack("hud".into());
        let updated = wait(
            120,
            Box::new(|a| {
                a.global::<PerfState>()
                    .get_pack_rows()
                    .iter()
                    .any(|r| r.id == "hud" && !r.installing && r.install_label == "Installed")
            }),
        );
        let hud_mods = shiv_core::sidecar::group(&paths.addons)
            .iter()
            .filter(|m| {
                m.sidecar
                    .as_ref()
                    .is_some_and(|s| s.mod_id == "complock-hud")
            })
            .count();
        let hud_slot = shiv_core::sidecar::read(&paths.addons, "complock-hud")
            .ok()
            .flatten()
            .map(|s| s.vpks.join(","))
            .unwrap_or_default();
        table.push((
            "complock: update HUD++ in place",
            updated && hud_mods == 1 && hud_slot == "pak01_dir.vpk",
            format!("{hud_mods} hud mods at {hud_slot}"),
        ));

        // Installed: modify the registry mod, reset to release, restore.
        app.set_screen(Screen::Installed);
        let file = shiv_core::sidecar::group(&paths.addons)
            .into_iter()
            .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == iqb))
            .map(|m| m.vpks[0].file.clone());
        let mut reset_ok = false;
        let mut reset_detail = String::new();
        if let Some(file) = file {
            let published = std::fs::read(&file).unwrap_or_default();
            let mut edited = published.clone();
            edited.extend_from_slice(b"smoke edit");
            std::fs::write(&file, &edited).expect("edit");
            app.global::<crate::InstalledState>().invoke_refresh();
            let id = iqb.clone();
            let modified = wait(
                30,
                Box::new(move |a| {
                    let s = a.global::<crate::InstalledState>();
                    !s.get_busy()
                        && s.get_rows()
                            .iter()
                            .any(|r| r.id.as_str() == id && r.can_reset)
                }),
            );
            reset_detail.push_str(&format!("modified={modified} "));
            app.global::<crate::InstalledState>()
                .invoke_reset(iqb.as_str().into());
            let id = iqb.clone();
            let reset = wait(
                120,
                Box::new(move |a| {
                    let s = a.global::<crate::InstalledState>();
                    !s.get_busy()
                        && s.get_rows()
                            .iter()
                            .any(|r| r.id.as_str() == id && r.can_restore && r.drift.is_empty())
                }),
            );
            let now = shiv_core::sidecar::group(&paths.addons)
                .into_iter()
                .find(|m| m.sidecar.as_ref().is_some_and(|s| s.mod_id == iqb))
                .map(|m| std::fs::read(&m.vpks[0].file).unwrap_or_default());
            reset_detail.push_str(&format!(
                "reset={reset} bytes={} banner={:?} ",
                now.as_deref() == Some(published.as_slice()),
                app.global::<crate::InstalledState>().get_banner_text()
            ));
            app.global::<crate::InstalledState>()
                .invoke_restore(iqb.as_str().into());
            let id = iqb.clone();
            let restored = wait(
                60,
                Box::new(move |a| {
                    let s = a.global::<crate::InstalledState>();
                    !s.get_busy()
                        && s.get_rows()
                            .iter()
                            .any(|r| r.id.as_str() == id && r.can_reset)
                }),
            );
            reset_detail.push_str(&format!("restored={restored}"));
            reset_ok =
                modified && reset && now.as_deref() == Some(published.as_slice()) && restored;
        }
        table.push((
            "installed: modified -> reset -> restore",
            reset_ok,
            reset_detail,
        ));

        // Installed: uninstall the registry mod and HUD++.
        let mut gone = true;
        for id in [iqb.clone(), "complock-hud".to_owned()] {
            app.global::<crate::InstalledState>()
                .invoke_uninstall(id.as_str().into());
            let i2 = id.clone();
            gone &= wait(
                30,
                Box::new(move |a| {
                    let s = a.global::<crate::InstalledState>();
                    !s.get_busy() && !s.get_rows().iter().any(|r| r.id.as_str() == i2)
                }),
            );
            gone &= shiv_core::sidecar::read(&paths.addons, &id)
                .ok()
                .flatten()
                .is_none();
        }
        table.push((
            "installed: uninstall",
            gone,
            app.global::<crate::InstalledState>()
                .get_banner_text()
                .to_string(),
        ));

        eprintln!("\n| flow | result | detail |\n|---|---|---|");
        for (flow, ok, detail) in &table {
            eprintln!(
                "| {flow} | {} | {} |",
                if *ok { "PASS" } else { "FAIL" },
                detail.trim()
            );
        }
        app.hide().expect("hide");
        assert!(table.iter().all(|(_, ok, _)| *ok), "a flow failed");
    }

    /// A tiny install for the repair engine (as in shiv-repair's own tests):
    /// the game ships two heroes; the installed mod carries an outdated copy
    /// of the table without the newer one, which a repair restores.
    pub(crate) fn repair_fixture(root: &std::path::Path) -> shiv_core::game::GamePaths {
        use shiv_core::sidecar::{self, Sidecar};
        use vpkmanager::source2::kv3::{self, Value};

        fn compiled(rows: Vec<(String, Value)>) -> Vec<u8> {
            let payload = kv3::encode(&Value::Object(rows), &kv3::Format([0; 16]));
            let total = 32 + payload.len();
            let mut b = vec![0u8; total];
            b[0..4].copy_from_slice(&u32::try_from(total).unwrap().to_le_bytes());
            b[4..6].copy_from_slice(&12u16.to_le_bytes());
            b[8..12].copy_from_slice(&8u32.to_le_bytes());
            b[12..16].copy_from_slice(&1u32.to_le_bytes());
            b[16..20].copy_from_slice(b"DATA");
            b[20..24].copy_from_slice(&12u32.to_le_bytes());
            b[24..28].copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
            b[32..].copy_from_slice(&payload);
            b
        }
        fn hero(id: i64) -> Value {
            Value::Object(vec![("m_HeroID".to_string(), Value::Int(id))])
        }
        fn pack(src: &std::path::Path, rows: Vec<(String, Value)>, out: &std::path::Path) {
            let file = src.join("scripts/heroes.vdata_c");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, compiled(rows)).unwrap();
            vpkmanager::pack_directory(src, out).unwrap();
        }

        let paths = shiv_core::game::GamePaths::from_root(root.join("Deadlock"));
        let citadel = paths.root.join("game").join("citadel");
        std::fs::create_dir_all(&paths.addons).unwrap();
        std::fs::write(citadel.join("steam.inf"), "ClientVersion=100\n").unwrap();
        std::fs::write(
            &paths.gameinfo,
            "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame citadel/addons\n\t\t\tGame citadel\n\t\t\tGame core\n\t\t}\n\t}\n}\n",
        )
        .unwrap();
        pack(
            &root.join("game-src"),
            vec![("hero_a".into(), hero(1)), ("hero_new".into(), hero(2))],
            &citadel.join("pak01_dir.vpk"),
        );
        pack(
            &root.join("mod-src"),
            vec![("hero_a".into(), hero(1))],
            &paths.addons.join("pak01_dir.vpk"),
        );
        sidecar::write(
            &paths.addons,
            &Sidecar {
                mod_id: "data".into(),
                name: "Data mod".into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
            },
        )
        .unwrap();
        paths
    }

    /// Writes the repair fixture to `$SHIV_FIXTURE_DIR` for manual checks and
    /// screenshots (`SHIV_GAME_ROOT=$SHIV_FIXTURE_DIR/Deadlock`).
    #[test]
    #[ignore = "writes a fixture for manual runs"]
    fn write_repair_fixture() {
        let dir = std::env::var_os("SHIV_FIXTURE_DIR").expect("SHIV_FIXTURE_DIR");
        let paths = repair_fixture(std::path::Path::new(&dir));
        println!("SHIV_GAME_ROOT={}", paths.root.display());
    }

    /// Repair against the temp fixture (never the real install): the check
    /// runs off the UI thread when the screen is shown; Apply and Undo are
    /// refused while a check runs; a running game refuses Apply with a
    /// message; Apply asks first, backs up, writes the package and re-checks;
    /// Undo puts everything back; a changed mod marks the package stale.
    fn repair_flow() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = repair_fixture(temp.path());
        let overlay = paths.root.join("game/citadel/shiv_repair/pak01_dir.vpk");
        let mod_vpk = paths.addons.join("pak01_dir.vpk");
        let mod_bytes = std::fs::read(&mod_vpk).expect("mod");
        let gameinfo = std::fs::read(&paths.gameinfo).expect("gameinfo");

        let running = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(AtomicBool::new(false));
        let (flag, gate_in, located) = (running.clone(), gate.clone(), paths.clone());
        let app = App::new().expect("app");
        repair::attach_with(
            &app,
            repair::Deps {
                locate: Arc::new(move || {
                    while gate_in.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(located.clone())
                }),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
            },
        );
        app.show().expect("show");
        let state = app.global::<RepairState>();
        let idle = |a: &App| {
            let s = a.global::<RepairState>();
            !s.get_scanning() && !s.get_busy() && s.get_load_state() == LoadState::Ready
        };
        let status = |a: &App| {
            a.global::<RepairState>()
                .get_rows()
                .row_data(0)
                .map(|r| r.status.to_string())
        };

        // Nothing runs until the screen is shown; then the check is off-thread.
        assert_eq!(state.get_load_state(), LoadState::Loading);
        assert!(!state.get_scanning());
        app.set_screen(Screen::Repair);
        assert!(run_until(&app, Duration::from_secs(60), idle));
        let r = state.get_rows().row_data(0).expect("row");
        assert_eq!(r.name.as_str(), "Data mod");
        assert_eq!(r.tone, RepairTone::Fixable);
        assert_eq!(r.status.as_str(), "Fixable");
        assert!(
            r.changes
                .row_data(0)
                .is_some_and(|c| c.contains("scripts/heroes.vdata_c")),
            "{:?}",
            r.changes.row_data(0)
        );
        assert_eq!(state.get_fixable_count(), 1);
        assert!(state.get_can_apply() && !state.get_can_undo() && !state.get_stale());
        assert_eq!(state.get_apply_label().as_str(), "Repair 1 mod");
        assert_eq!(state.get_summary().as_str(), "1 mod, 1 fixable");

        // Busy guard: while a check is in flight, Apply, Undo and another
        // check are dropped (no second worker, nothing written).
        gate.store(true, Ordering::Relaxed);
        state.invoke_rescan();
        assert!(state.get_scanning());
        state.invoke_apply();
        state.invoke_undo();
        assert!(!state.get_busy());
        run_until(&app, Duration::from_millis(300), |_| false);
        assert!(!overlay.exists());
        assert_eq!(
            status(&app).as_deref(),
            Some("Fixable"),
            "list kept while re-checking"
        );
        gate.store(false, Ordering::Relaxed);
        assert!(run_until(&app, Duration::from_secs(60), idle));

        // Game running: the check reports it, and Apply (even if invoked
        // directly) is refused by the engine with a plain message.
        running.store(true, Ordering::Relaxed);
        state.invoke_rescan();
        assert!(run_until(&app, Duration::from_secs(60), idle));
        assert!(state.get_game_running());
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && a.global::<RepairState>().get_result_title() != ""));
        assert!(state.get_result_error());
        assert_eq!(state.get_result_title().as_str(), "Repair failed");
        assert!(
            state
                .get_result_lines()
                .row_data(0)
                .is_some_and(|l| l.contains("Deadlock is running")),
        );
        assert!(!overlay.exists());
        assert_eq!(std::fs::read(&paths.gameinfo).expect("gameinfo"), gameinfo);
        running.store(false, Ordering::Relaxed);
        click(&app, "Re-scan");
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && !a.global::<RepairState>().get_game_running()));
        click(&app, "Dismiss");
        assert_eq!(state.get_result_title().as_str(), "");

        // Apply asks first; Cancel writes nothing.
        click(&app, "Repair 1 mod");
        assert_eq!(state.get_confirm(), RepairConfirm::Apply);
        click(&app, "Cancel");
        assert_eq!(state.get_confirm(), RepairConfirm::None);
        assert!(!overlay.exists());

        // Apply: backup, package, gameinfo mount; the mod VPK is untouched.
        click(&app, "Repair 1 mod");
        click(&app, "Apply repair");
        assert_eq!(state.get_confirm(), RepairConfirm::None);
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && a.global::<RepairState>().get_result_title()
                == "Repaired 1 mod"));
        assert!(!state.get_result_error());
        let lines: Vec<String> = (0..state.get_result_lines().row_count())
            .filter_map(|i| state.get_result_lines().row_data(i).map(|l| l.to_string()))
            .collect();
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("Backup of the replaced files: ")),
            "{lines:?}"
        );
        assert!(overlay.exists());
        assert_eq!(std::fs::read(&mod_vpk).expect("mod"), mod_bytes);
        assert_ne!(std::fs::read(&paths.gameinfo).expect("gameinfo"), gameinfo);
        assert_eq!(status(&app).as_deref(), Some("Repaired"));
        assert_eq!(state.get_fixable_count(), 0);
        assert!(state.get_can_undo());

        // Undo asks first, then puts the package and gameinfo back.
        click(&app, "Undo last repair");
        assert_eq!(state.get_confirm(), RepairConfirm::Undo);
        click(&app, "Undo repair");
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && a.global::<RepairState>().get_result_title()
                == "Last repair undone"));
        assert!(!overlay.exists());
        assert_eq!(std::fs::read(&paths.gameinfo).expect("gameinfo"), gameinfo);
        assert_eq!(std::fs::read(&mod_vpk).expect("mod"), mod_bytes);
        assert_eq!(status(&app).as_deref(), Some("Fixable"));
        assert!(!state.get_can_undo());

        // A mod changed after a repair: the package is stale ("needs re-apply").
        click(&app, "Repair 1 mod");
        click(&app, "Apply repair");
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && a.global::<RepairState>().get_result_title()
                == "Repaired 1 mod"));
        let later = std::time::SystemTime::now() + Duration::from_secs(120);
        std::fs::File::options()
            .write(true)
            .open(&mod_vpk)
            .and_then(|f| f.set_modified(later))
            .expect("touch");
        click(&app, "Re-scan");
        let went_stale = run_until(&app, Duration::from_secs(60), move |a| {
            idle(a) && a.global::<RepairState>().get_stale()
        });
        assert!(
            went_stale,
            "{:?} {:?} {} {:?}",
            status(&app),
            shiv_repair::overlay_state(&paths),
            overlay.exists(),
            std::fs::metadata(&mod_vpk).and_then(|m| m.modified())
        );
        assert_eq!(state.get_apply_label().as_str(), "Re-apply repairs");
        assert!(state.get_can_apply());
        assert!(state.get_has_package());

        // The stale package is flagged outside Repair too: on Installed and
        // in the Launch review, each with a way to the Repair screen.
        let launches = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (counter, located) = (launches.clone(), paths.clone());
        launch::attach_with(
            &app,
            launch::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                check: Arc::new(shiv_core::health::check),
                launch: Arc::new(move |_, _| {
                    counter.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
                running: Arc::new(|| false),
                vanilla: Arc::new(|_, _| Ok(())),
                fix_mount: Arc::new(shiv_core::mount::fix_addons_mount),
                can_detect: true,
                poll: Duration::from_millis(10),
                timeout: Duration::from_secs(5),
            },
        );
        let located = paths.clone();
        installed::attach_with(
            &app,
            Arc::new(thumbs::Cache::with_fetcher(1 << 20, |_| None)),
            installed::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(|| false),
                download: Arc::new(|_, _| Err("no network in tests".into())),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.set_screen(Screen::Installed);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            s.get_load_state() == LoadState::Ready && !s.get_busy() && s.get_repair_stale()
        }));
        click(&app, "Open Repair");
        assert_eq!(app.get_screen(), Screen::Repair);
        assert!(run_until(&app, Duration::from_secs(60), idle));
        let launch = app.global::<LaunchState>();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_repair_stale()
        }));
        assert_eq!(launch.get_problems_short().as_str(), "1 problem");
        // Launch stops at the review instead of launching with it.
        launch.invoke_launch();
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<LaunchState>()
            .get_dialog_open()));
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        launch.invoke_open_repair();
        assert!(!launch.get_dialog_open());
        assert_eq!(app.get_screen(), Screen::Repair);
        assert!(run_until(&app, Duration::from_secs(60), idle));

        // Remove repair package: asks, unmounts and deletes, independent of
        // Undo; gameinfo.gi is as before any repair.
        click(&app, "Remove repair package");
        assert_eq!(state.get_confirm(), RepairConfirm::Remove);
        click(&app, "Remove package");
        assert!(run_until(&app, Duration::from_secs(60), move |a| idle(a)
            && a.global::<RepairState>().get_result_title()
                == "Removed the repair package"));
        assert!(!state.get_result_error());
        assert!(!overlay.exists());
        assert!(!paths.root.join("game/citadel/shiv_repair").exists());
        assert_eq!(std::fs::read(&paths.gameinfo).expect("gameinfo"), gameinfo);
        assert_eq!(std::fs::read(&mod_vpk).expect("mod"), mod_bytes);
        assert!(!state.get_has_package() && !state.get_stale());
        assert!(state.get_can_undo());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && !s.get_repair_stale()
        }));
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && !s.get_repair_stale()
        }));
    }

    /// Crosshair against a temp install and a temp Steam userdata folder
    /// (never the real ones): showing the screen loads the hero settings
    /// off-thread; a slider edit updates the values the preview draws and the
    /// commands; a running game refuses Apply; Apply writes the hero settings,
    /// keeps the user's other settings and drops the old autoexec block;
    /// edits are dropped while an apply writes; unapplied edits survive a
    /// re-show; a missing Steam shows a clear error.
    /// A small perf catalog: one preset per tier plus a retired "lean" one
    /// (skipped), one denied convar and one deny pattern (which also denies
    /// some of CompLock's settings, so their admission is not empty).
    pub(crate) const PERF_CATALOG: &str = r#"{"schemaVersion":1,"version":"2026.11.07-1","generatedAt":"x",
      "categories":[{"id":"lighting","label":"Lighting","weight":2}],
      "convars":[
        {"name":"fps_max","kind":"int","min":0,"max":1000,"default":"400","help":"Frame rate cap","category":"other"},
        {"name":"r_ssao","kind":"bool","help":"Ambient occlusion","category":"lighting"},
        {"name":"sv_cheats","kind":"bool","category":"other"},
        {"name":"r_mode","kind":"enum","enumValues":[{"value":"0","label":"Low"},{"value":"1","label":"High"}],"category":"other"}
      ],
      "presets":[
        {"id":"b","name":"Bal","author":"me","tier":"balanced","blurb":"Even.","source":{"kind":"bundled"},
         "entries":[{"path":["ConVars","r_ssao"],"value":"false"},{"path":["ConVars","fps_max"],"value":"240"},{"path":["ConVars","sv_cheats"],"value":"1"}]},
        {"id":"p","name":"Pretty","author":"me","tier":"pretty","blurb":"Nice.","source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_ssao"],"value":"true"},{"path":["ConVars","r_mode"],"value":"1"}]},
        {"id":"s","name":"Sweat","author":"me","tier":"sweaty","blurb":"Fast.","source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_ssao"],"value":"false"}]},
        {"id":"t","name":"Potato","author":"me","tier":"potato","blurb":"Fastest.","source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_ssao"],"value":"0"}]},
        {"id":"l","name":"Lean","author":"me","tier":"lean","blurb":"Old.","source":{"kind":"bundled"},"entries":[{"path":["ConVars","r_ssao"],"value":"0"}]}
      ],
      "rules":{"excludedSections":["FileSystem"],"guardedSections":[],"denied":[{"path":["ConVars","sv_cheats"],"reason":"Turns on cheats."},{"pattern":"^ik_","reason":"Inverse kinematics debugging."}]}}"#;

    /// Performance against a temp gameinfo.gi and a stub catalog: presets
    /// stage changes, the editor follows kind, range and the deny rules,
    /// Apply is refused while the game runs and then writes with a backup;
    /// the CompLock card stages their set through the same admission and
    /// Apply writes it.
    fn performance_flow() {
        use shiv_core::perf::CatalogCache;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let original = "GameInfo\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame citadel\n\t\t}\n\t}\n\tConVars\n\t{\n\t\t\"r_ssao\"\t\t\"true\" // keep me\n\t\tfps_max 400\n\t}\n}\n";
        std::fs::write(&paths.gameinfo, original).expect("gameinfo");

        let running = Arc::new(AtomicBool::new(false));
        let fetches = Arc::new(AtomicUsize::new(0));
        let (flag, count, located) = (running.clone(), fetches.clone(), paths.clone());
        let pack_bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../shiv-core/tests/data/complock-soundcap-part.z"
        ))
        .expect("the soundcap fixture");
        let served = pack_bytes.clone();
        let app = App::new().expect("app");
        performance::attach_with(
            &app,
            performance::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
                fetch: Arc::new(move |etag| {
                    count.fetch_add(1, Ordering::Relaxed);
                    // The saved copy is current once it has the ETag.
                    if etag == Some("\"e1\"") {
                        return Ok(None);
                    }
                    Ok(Some(("\"e1\"".into(), PERF_CATALOG.as_bytes().to_vec())))
                }),
                cache: Some(CatalogCache::new(temp.path().join("cache"))),
                pack_download: Arc::new(move |url, dest, cancel, progress| {
                    assert!(
                        url.starts_with("https://deadlockconfig.com/dl/"),
                        "the part url resolved on the site: {url}"
                    );
                    std::fs::write(dest, &served).expect("serve the part");
                    progress(served.len() as u64, Some(served.len() as u64));
                    if cancel.load(Ordering::Relaxed) {
                        return Err("cancelled".into());
                    }
                    Ok(())
                }),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.show().expect("show");
        let state = app.global::<PerfState>();
        let ready = |a: &App| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && s.get_status().contains("settings set")
        };
        app.set_screen(Screen::Complock);
        assert!(run_until(&app, Duration::from_secs(20), ready));
        assert_eq!(
            state.get_status().as_str(),
            "Catalog 2026.11.07-1 · 2 settings set in gameinfo.gi"
        );
        let tiers: Vec<_> = state.get_tiers().iter().collect();
        let labels: Vec<_> = tiers.iter().map(|t| t.label.to_string()).collect();
        assert_eq!(labels, ["Pretty", "Balanced", "Sweaty", "Potato"]);
        assert!(tiers.iter().all(|t| t.available));
        assert!(tiers[1].name.contains("Bal"));
        // Settings the file sets come first.
        let rows: Vec<_> = state.get_rows().iter().collect();
        assert_eq!(rows[0].name.as_str(), "fps_max");
        assert_eq!(rows[0].current.as_str(), "400");
        assert_eq!(rows[1].name.as_str(), "r_ssao");
        assert_eq!(state.get_rows().row_count(), 4);

        // At the default window size the CompLock options are the CompLock
        // page's one scroll, from the profile bar down to the footer: no small
        // box of their own (it was 198 px). Switching to Performance keeps the
        // catalog loaded.
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        run_until(&app, Duration::from_millis(50), |_| false);
        assert_eq!(app.get_screen(), Screen::Complock);
        let options = ElementHandle::find_by_element_id(&app, "PerfShell::complock-options")
            .next()
            .expect("the CompLock options list");
        let bottom = options.absolute_position().y + options.size().height;
        assert!(options.size().height > 360.0, "{:?}", options.size());
        let footer = ElementHandle::find_by_element_id(&app, "PerfShell::footer")
            .next()
            .expect("the Apply footer");
        assert!(
            (bottom - footer.absolute_position().y).abs() < 1.0,
            "reaches the footer: {bottom}"
        );
        click(&app, "Gameinfo.gi");
        assert_eq!(app.get_screen(), Screen::Performance);
        assert_eq!(
            ElementHandle::find_by_element_id(&app, "PerfShell::complock-options").count(),
            0
        );
        assert_eq!(fetches.load(Ordering::Relaxed), 1);

        // A preset stages its allowed ConVars edits; nothing is written yet.
        click(&app, "Balanced preset");
        assert_eq!(state.get_active_tier(), 1);
        let changes: Vec<_> = state.get_changes().iter().collect();
        assert_eq!(changes.len(), 2, "sv_cheats is denied");
        assert_eq!(changes[0].name.as_str(), "fps_max");
        assert_eq!(changes[0].before.as_str(), "400");
        assert_eq!(changes[0].after.as_str(), "240");
        assert_eq!(state.get_apply_label().as_str(), "Apply 2 changes");
        assert_eq!(
            std::fs::read_to_string(&paths.gameinfo).expect("read"),
            original
        );

        // The editor follows the convar's kind and range, and the search
        // filter survives a CompLock round trip (#perf-search-state).
        state.invoke_search("fps".into());
        assert_eq!(state.get_rows().row_count(), 1);
        click(&app, "CompLock");
        assert_eq!(app.get_screen(), Screen::Complock);
        click(&app, "Gameinfo.gi");
        assert_eq!(app.get_screen(), Screen::Performance);
        assert_eq!(state.get_search_query().as_str(), "fps");
        assert_eq!(state.get_rows().row_count(), 1);
        click(&app, "fps_max");
        let e = state.get_editor();
        assert!(e.open);
        assert_eq!(e.control, PerfControl::Slider);
        assert_eq!(e.value.as_str(), "240");
        assert_eq!(e.maximum, 1000.0);
        assert!(e.limits.contains("Range 0 to 1000"), "{}", e.limits);
        assert_eq!(e.help.as_str(), "Frame rate cap");
        state.invoke_set_text("5000".into());
        assert_eq!(state.get_editor().value.as_str(), "1000", "clamped");
        state.invoke_set_text("fast".into());
        assert!(state.get_editor().note.contains("whole number"));
        assert_eq!(
            state.get_rows().row_data(0).expect("row").pending.as_str(),
            "1000"
        );
        // Back to the file's value: no longer a change.
        state.invoke_set_number(400.0);
        assert_eq!(state.get_changes().row_count(), 1);
        state.invoke_set_number(300.0);

        // A denied convar can't be edited.
        state.invoke_search("cheats".into());
        click(&app, "sv_cheats");
        assert_eq!(state.get_editor().control, PerfControl::Locked);
        assert!(state.get_editor().note.contains("cheats"));
        state.invoke_toggle();
        assert_eq!(state.get_changes().row_count(), 2);

        // Enum: a choice; picking the file's value changes nothing.
        state.invoke_search("r_mode".into());
        click(&app, "r_mode");
        assert_eq!(state.get_editor().control, PerfControl::Choice);
        state.invoke_pick_option(1);
        assert_eq!(state.get_changes().row_count(), 3);
        // The changes list opens from the footer.
        click(&app, "Review");
        run_until(&app, Duration::from_millis(50), |_| false);
        click(&app, "Undo r_mode");
        assert_eq!(state.get_changes().row_count(), 2);

        // Comment out: r_ssao goes off.
        state.invoke_search("".into());
        click(&app, "r_ssao");
        assert_eq!(state.get_editor().control, PerfControl::Toggle);
        click(&app, "Comment out");
        let changes: Vec<_> = state.get_changes().iter().collect();
        assert_eq!(changes[1].after.as_str(), "commented out");

        // Game running: Apply is refused and nothing is written.
        let idle = |a: &App| !a.global::<PerfState>().get_busy();
        running.store(true, Ordering::Relaxed);
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(state.get_result_error());
        assert!(state.get_result_detail().contains("Deadlock is running"));
        assert!(state.get_game_running());
        assert_eq!(
            std::fs::read_to_string(&paths.gameinfo).expect("read"),
            original
        );
        assert_eq!(state.get_changes().row_count(), 2, "edits survive");
        running.store(false, Ordering::Relaxed);

        // Apply writes only the listed keys and keeps a backup.
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(!state.get_result_error(), "{}", state.get_result_detail());
        assert_eq!(state.get_result_title().as_str(), "Settings applied");
        let written = std::fs::read_to_string(&paths.gameinfo).expect("read");
        assert_eq!(
            written,
            original
                .replace("fps_max 400", "fps_max 300")
                .replace("\t\t\"r_ssao\"", "\t\t// shiv off: \"r_ssao\"")
        );
        let backup = paths.gameinfo.with_file_name("gameinfo.gi.bak");
        assert_eq!(std::fs::read_to_string(backup).expect("backup"), original);
        let first = shiv_core::perf::original_backup_path(&paths);
        assert_eq!(
            std::fs::read_to_string(&first).expect("shiv-orig"),
            original
        );
        assert!(
            state
                .get_result_detail()
                .contains(&first.display().to_string()),
            "{}",
            state.get_result_detail()
        );
        assert_eq!(state.get_changes().row_count(), 0);
        assert_eq!(state.get_active_tier(), -1);
        assert_eq!(state.get_apply_label().as_str(), "Apply");
        assert!(
            state.get_status().contains("1 settings set"),
            "{}",
            state.get_status()
        );

        // Showing again re-reads the file (the catalog is not fetched again).
        std::fs::write(&paths.gameinfo, original).expect("game update");
        state.invoke_shown();
        let reread = |a: &App| {
            a.global::<PerfState>()
                .get_status()
                .contains("2 settings set")
        };
        assert!(run_until(&app, Duration::from_secs(20), reread));
        assert_eq!(fetches.load(Ordering::Relaxed), 1);

        // Leaving the screen drops the catalog and the list but keeps the
        // pending edits; coming back reloads from the cache (a 304).
        click(&app, "Balanced preset");
        assert_eq!(state.get_changes().row_count(), 2);
        app.set_screen(Screen::Browse);
        let dropped = |a: &App| a.global::<PerfState>().get_rows().row_count() == 0;
        assert!(run_until(&app, Duration::from_secs(20), dropped));
        assert_eq!(state.get_tiers().row_count(), 0);
        assert!(!state.get_editor().open);
        assert_eq!(state.get_changes().row_count(), 2, "pending edits are kept");
        app.set_screen(Screen::Performance);
        let back = |a: &App| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && s.get_rows().row_count() == 4
        };
        assert!(run_until(&app, Duration::from_secs(20), back));
        assert_eq!(fetches.load(Ordering::Relaxed), 2);
        assert_eq!(state.get_changes().row_count(), 2);
        assert_eq!(state.get_active_tier(), 1);
        assert_eq!(state.get_tiers().row_count(), 4);

        // The CompLock card is catalog-gated like the tiers and states the
        // admission honestly: the fixture's deny pattern leaves their ik_
        // settings out, the count says so, and the card carries the site's
        // compatibility note.
        let fixture = shiv_core::perf::Catalog::parse(PERF_CATALOG.as_bytes()).expect("fixture");
        let complock = fixture.admitted(&shiv_core::complock::entries());
        assert!(
            complock.skipped > 0,
            "the fixture's deny pattern bites their set"
        );
        assert!(
            complock
                .entries
                .iter()
                .all(|e| !e.path[1].starts_with("ik_")),
            "denied entries are not admitted"
        );
        let card = state.get_complock();
        assert_eq!(card.title.as_str(), "CompLock engine settings");
        assert!(card.available, "{}", card.subtitle);
        assert!(
            card.subtitle
                .contains(&format!("build {}", shiv_core::complock::game())),
            "{}",
            card.subtitle
        );
        assert!(
            card.subtitle.contains(shiv_core::complock::fetched()),
            "{}",
            card.subtitle
        );
        assert!(
            card.subtitle
                .contains(&format!("{} settings", complock.entries.len())),
            "{}",
            card.subtitle
        );
        assert!(
            card.subtitle
                .contains(&format!("{} left out", complock.skipped)),
            "{}",
            card.subtitle
        );
        assert!(card.note.contains("hero models"), "{}", card.note);

        // Staging CompLock from the CompLock screen replaces the staged preset,
        // and nothing is written until Apply.
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Balanced preset")
                .next()
                .is_some()
        );
        click(&app, "CompLock");
        assert_eq!(app.get_screen(), Screen::Complock);
        assert!(
            ElementHandle::find_by_accessible_label(&app, "CompLock (recommended) preset")
                .next()
                .is_some()
        );
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Balanced preset")
                .next()
                .is_none()
        );
        click(&app, "CompLock (recommended) preset");
        assert!(state.get_complock_staged());
        assert_eq!(
            state.get_active_tier(),
            -1,
            "staging CompLock replaces the staged preset"
        );
        assert_eq!(state.get_result_title().as_str(), "CompLock set staged");
        assert!(
            state.get_result_detail().contains("left out"),
            "{}",
            state.get_result_detail()
        );
        assert_eq!(
            state.get_changes().row_count(),
            complock.entries.len() - 1,
            "their fps_max 400 is already the file's value"
        );
        assert_eq!(
            std::fs::read_to_string(&paths.gameinfo).expect("read"),
            original,
            "nothing is written until Apply"
        );

        // Apply writes their set and reports it.
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(!state.get_result_error(), "{}", state.get_result_detail());
        assert_eq!(state.get_result_title().as_str(), "Settings applied");
        assert_eq!(state.get_changes().row_count(), 0);
        assert!(!state.get_complock_staged());
        assert!(
            state.get_complock_applied(),
            "CompLock profile remains marked active after apply"
        );
        let written = shiv_core::perf::read_current(&paths).expect("written");
        for e in &complock.entries {
            assert!(
                written.contains(e),
                "{} missing from the written file",
                e.path[1]
            );
        }
        assert!(
            state
                .get_status()
                .contains(&format!("{} settings set", complock.entries.len() + 1)),
            "{}",
            state.get_status()
        );
    }

    /// The CompLock options under their card, against a temp gameinfo.gi and
    /// a stub part download (the soundcap fixture bytes from shiv-core's
    /// tests, whose crc and size the embedded asset declares): the rows
    /// render with counts derived from the same embedded data, a convar
    /// option stages on and then its off value, the FOV slider stages
    /// r_aspectratio, a HUD choice stages its line and resolves its pak, a
    /// pak option installs end to end — download, unpack, CRC gate, install
    /// as a mod with progress on Downloads — and a re-install updates in
    /// place. What the harness cannot drive: the live site's bytes (the
    /// fixture stands in for them; shiv-core's tests pin the crc contract)
    /// and the multi-piece download (the soundcap part is one piece).
    fn complock_options_flow() {
        use shiv_core::complock;
        use slint::Model;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        std::fs::write(
            &paths.gameinfo,
            "GameInfo\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t{\n\t\t\tGame citadel\n\t\t}\n\t}\n\tConVars\n\t{\n\t\tfps_max 400\n\t}\n}\n",
        )
        .expect("gameinfo");

        let fixture = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../shiv-core/tests/data/complock-soundcap-part.z"
        ))
        .expect("the soundcap fixture");
        let (running, fetches, fail_pack_once) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicBool::new(false)),
        );
        let (flag, count, located, served, fail_pack) = (
            running.clone(),
            fetches.clone(),
            paths.clone(),
            fixture.clone(),
            fail_pack_once.clone(),
        );
        let app = App::new().expect("app");
        downloads::attach(&app);
        performance::attach_with(
            &app,
            performance::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
                fetch: Arc::new(move |etag| {
                    count.fetch_add(1, Ordering::Relaxed);
                    if etag == Some("\"e1\"") {
                        return Ok(None);
                    }
                    Ok(Some(("\"e1\"".into(), PERF_CATALOG.as_bytes().to_vec())))
                }),
                cache: Some(shiv_core::perf::CatalogCache::new(
                    temp.path().join("cache"),
                )),
                pack_download: Arc::new(move |url, dest, cancel, progress| {
                    assert!(
                        url.starts_with("https://deadlockconfig.com/dl/"),
                        "the part url resolved on the site: {url}"
                    );
                    if fail_pack.swap(false, Ordering::SeqCst) {
                        return Err("simulated download error".into());
                    }
                    std::fs::write(dest, &served).expect("serve the part");
                    progress(served.len() as u64, Some(served.len() as u64));
                    if cancel.load(Ordering::Relaxed) {
                        return Err("cancelled".into());
                    }
                    Ok(())
                }),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.show().expect("show");
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        let state = app.global::<PerfState>();
        app.set_screen(Screen::Complock);
        let ready = |a: &App| {
            let s = a.global::<PerfState>();
            s.get_load_state() == LoadState::Ready && s.get_pack_rows().row_count() > 0
        };
        assert!(run_until(&app, Duration::from_secs(20), ready));

        // The rows are the embedded data: the HUD base and the FOV field
        // under their heading, and the options under a heading per group
        // that has any.
        let expected_rows = 3
            + complock::groups()
                .iter()
                .filter(|g| {
                    complock::options()
                        .iter()
                        .any(|o| o.group.as_deref() == Some(g.id.as_str()))
                })
                .count()
            + complock::options().len();
        assert_eq!(state.get_pack_rows().row_count(), expected_rows);
        let pack_row = |app: &App, id: &str| {
            app.global::<PerfState>()
                .get_pack_rows()
                .iter()
                .find(|r| r.id == id)
                .expect("the row")
        };
        let soundcap = pack_row(&app, "soundcap");
        assert!(soundcap.has_pak && !soundcap.has_toggle);
        assert!(
            soundcap.install_label.starts_with("Install"),
            "{}",
            soundcap.install_label
        );
        assert_eq!(soundcap.by.as_str(), "By HoppCX");
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Builders").count(),
            0
        );
        assert_eq!(state.get_complock().by.as_str(), "By HoppCX and jcStani");
        assert_eq!(state.get_complock().link_url.as_str(), complock::SITE);
        let hpbars = pack_row(&app, "hpbars");
        assert_eq!(hpbars.by.as_str(), "By jcStani");
        assert_eq!(hpbars.link_url.as_str(), complock::HPBAR_BUILDER_URL);
        assert_eq!(
            hpbars.link_text.as_str(),
            "Make your own in the HP Bar Builder"
        );
        assert_eq!(hpbars.detected_badge.as_str(), "");
        assert!(!state.get_hitsound_detected());
        let opened_links = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = opened_links.clone();
        performance::set_opener(move |u| {
            sink.lock().expect("lock").push(u.to_owned());
            Ok(())
        });
        scroll_to_button(
            &app,
            "PerfShell::complock-options",
            "Make your own in the HP Bar Builder",
        )
        .invoke_accessible_default_action();
        scroll_to_button(
            &app,
            "PerfShell::complock-options",
            "deadlockconfig.com/docs/hitsound/",
        )
        .invoke_accessible_default_action();
        scroll_to_button(&app, "PerfShell::complock-options", "Open Hitsound Builder")
            .invoke_accessible_default_action();
        if let Some(sv) =
            ElementHandle::find_by_element_id(&app, "PerfShell::complock-options").next()
        {
            sv.scroll(0.0, 20_000.0);
            run_until(&app, Duration::from_millis(20), |_| false);
        }
        for label in [
            "HoppCX",
            "jcStani",
            "ko-fi.com/deadlockconfig",
            "deadlockconfig.com",
            "Discord",
        ] {
            click(&app, label);
        }
        let check_links = opened_links.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            check_links.lock().expect("lock").len() == 8
        }));
        assert_eq!(
            opened_links.lock().expect("lock").as_slice(),
            [
                complock::HPBAR_BUILDER_URL,
                complock::HITSOUND_BUILDER_URL,
                complock::HITSOUND_BUILDER_URL,
                complock::HOPPCX_URL,
                complock::JCSTANI_URL,
                complock::KOFI_URL,
                complock::SITE_URL,
                complock::DISCORD_URL,
            ]
        );
        let ragdolls = pack_row(&app, "ragdolls");
        assert!(ragdolls.has_toggle && !ragdolls.has_pak);
        assert!(
            !ragdolls.checked,
            "the fixture's file leaves ragdolls unset"
        );
        let hud = pack_row(&app, "hud");
        assert!(
            hud.has_pak && hud.choices.row_count() == complock::hud().expect("hud").choices.len()
        );
        assert!(
            ElementHandle::find_by_accessible_label(&app, "gameinfo.gi Profile")
                .next()
                .is_some(),
            "CompLock shows the gameinfo.gi Profile heading"
        );
        let fov_row = pack_row(&app, "fov");
        assert!(fov_row.step > 0.0, "the FOV row carries the slider");
        assert!(
            fov_row.detail.contains("Deadlock default 0 (106\u{b0})")
                && fov_row
                    .detail
                    .contains("CompLock recommended 2.15 (116\u{b0})"),
            "unexpected FOV detail: {}",
            fov_row.detail
        );
        assert_eq!(
            fov_row.value_text.as_str(),
            "0 (106\u{b0} \u{b7} Deadlock default)"
        );

        // A convar option with no gameinfo_else stages on, then turns off by
        // leaving its line out: nothing stays staged.
        state.invoke_toggle_pack("ragdolls".into());
        let changes: Vec<_> = state.get_changes().iter().collect();
        let ragdoll_change = changes
            .iter()
            .find(|c| c.name == "cl_disable_ragdolls")
            .expect("the on value staged");
        assert_eq!(ragdoll_change.after.as_str(), "true");
        assert!(pack_row(&app, "ragdolls").checked);
        state.invoke_toggle_pack("ragdolls".into());
        assert!(
            !state
                .get_changes()
                .iter()
                .any(|c| c.name == "cl_disable_ragdolls"),
            "off leaves the line out"
        );
        assert!(!pack_row(&app, "ragdolls").checked);

        // The FOV slider maps stop indices to 0 (Deadlock default) and the site's
        // aspect-ratio values, showing degrees next to the raw value.
        let fov_spec = complock::fov().expect("fov");
        let stops = performance::fov_stops(fov_spec);
        let idx_2_3 = stops
            .iter()
            .position(|&v| (v - 2.3).abs() < 1e-6)
            .expect("2.3 stop") as f32;
        state.invoke_set_fov(idx_2_3);
        let changes: Vec<_> = state.get_changes().iter().collect();
        let fov_change = changes
            .iter()
            .find(|c| c.name == "r_aspectratio")
            .expect("the FOV staged");
        assert_eq!(fov_change.after.as_str(), "2.3");
        assert_eq!(
            pack_row(&app, "fov").value_text.as_str(),
            "2.3 (120\u{b0} \u{b7} +14\u{b0})"
        );
        state.invoke_set_fov(0.0);
        let changes: Vec<_> = state.get_changes().iter().collect();
        let fov_default_change = changes
            .iter()
            .find(|c| c.name == "r_aspectratio")
            .expect("the default FOV staged");
        assert_eq!(fov_default_change.after.as_str(), "0");
        assert_eq!(
            pack_row(&app, "fov").value_text.as_str(),
            "0 (106\u{b0} \u{b7} Deadlock default)"
        );

        // A HUD choice stages its convar line and resolves its own pak.
        let hidden = complock::hud()
            .expect("hud")
            .choices
            .iter()
            .position(|c| c.id == "hidden")
            .expect("the hidden damage choice");
        state.invoke_pick_pack_choice("hud".into(), hidden as i32);
        let changes: Vec<_> = state.get_changes().iter().collect();
        assert!(
            changes
                .iter()
                .any(|c| c.name == "citadel_damage_text_batching_window_individual"),
            "the choice's line staged: {changes:?}"
        );

        // Kai on 0.3.1: leaving Performance by the nav and coming back left
        // the CompLock list empty. Real pointer clicks on the nav, as he did.
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        run_until(&app, Duration::from_millis(50), |_| false);
        let nav = |label: &str| {
            ElementHandle::find_by_accessible_label(&app, label)
                .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Tab))
                .unwrap_or_else(|| panic!("nav {label}"))
        };
        pointer_click(&app, &nav("Installed"));
        assert_eq!(app.get_screen(), Screen::Installed);
        run_until(&app, Duration::from_millis(100), |_| false);
        pointer_click(&app, &nav("CompLock"));
        assert_eq!(app.get_screen(), Screen::Complock);
        assert!(
            run_until(&app, Duration::from_secs(20), ready),
            "the CompLock options are back after a nav round trip: {} rows",
            state.get_pack_rows().row_count()
        );
        assert_eq!(state.get_pack_rows().row_count(), expected_rows);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Sound stack update cap")
                .next()
                .is_some(),
            "the soundcap row is on screen"
        );

        // Installing a CompLock option while a Performance preset is staged
        // auto-switches the config profile to CompLock and shows the compatibility notice.
        pointer_click(&app, &nav("Gameinfo.gi"));
        assert_eq!(app.get_screen(), Screen::Performance);
        click(&app, "Balanced preset");
        assert_eq!(state.get_active_tier(), 1);
        assert!(!state.get_complock_staged());
        pointer_click(&app, &nav("CompLock"));
        assert_eq!(app.get_screen(), Screen::Complock);
        run_until(&app, Duration::from_millis(50), |_| false);
        let label = pack_row(&app, "soundcap").install_label.to_string();
        let install = ElementHandle::find_by_accessible_label(&app, &label)
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
            .unwrap_or_else(|| panic!("the {label:?} button"));
        pointer_click(&app, &install);
        assert!(state.get_complock_staged());
        assert_eq!(state.get_active_tier(), -1);
        assert!(
            state.get_switch_notice().contains("CompLock"),
            "{}",
            state.get_switch_notice()
        );
        let clicked_sidecar = paths.addons.join(".shiv/complock-soundcap.json");
        assert!(
            run_until(&app, Duration::from_millis(500), move |a| {
                a.global::<PerfState>()
                    .get_pack_rows()
                    .iter()
                    .any(|r| r.id == "soundcap" && r.installing)
                    || clicked_sidecar.is_file()
            }),
            "the click started the install"
        );
        let sidecar = paths.addons.join(".shiv/complock-soundcap.json");
        let sidecar_there = move |_a: &App| sidecar.is_file();
        assert!(run_until(&app, Duration::from_secs(20), sidecar_there));
        let done = |a: &App| {
            let rows = a.global::<crate::DownloadsState>().get_rows();
            rows.iter().any(|r| r.id.as_str() == "complock-soundcap")
                && a.global::<PerfState>()
                    .get_pack_rows()
                    .iter()
                    .any(|r| r.id == "soundcap" && r.install_label == "Installed" && r.current)
        };
        assert!(
            run_until(&app, Duration::from_secs(20), done),
            "the Downloads row finished and the option shows installed"
        );
        let downloads_row = app
            .global::<crate::DownloadsState>()
            .get_rows()
            .iter()
            .find(|r| r.id.as_str() == "complock-soundcap")
            .expect("the Downloads row");
        assert_eq!(downloads_row.phase, DownloadPhase::Done);
        assert!(downloads_row.name.contains("Sound stack update cap"));
        let mod_vpks: Vec<_> = std::fs::read_dir(&paths.addons)
            .expect("addons")
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".vpk"))
            .collect();
        assert_eq!(mod_vpks.len(), 1, "{mod_vpks:?}");
        let written = std::fs::read(
            paths
                .addons
                .join(mod_vpks.first().expect("the vpk").clone()),
        )
        .expect("the installed vpk");
        assert_eq!(
            written,
            complock::inflate(&fixture).expect("the fixture inflates"),
            "the installed bytes are the part's declared VPK"
        );

        // Switching directly from CompLock to Gameinfo.gi after installing a
        // non-HP-bars CompLock option shows the presets locked and refuses pick_tier.
        click(&app, "Gameinfo.gi");
        assert_eq!(app.get_screen(), Screen::Performance);
        assert!(
            run_until(&app, Duration::from_secs(20), |a| a
                .global::<PerfState>()
                .get_presets_locked()),
            "direct switch to Gameinfo.gi locks presets"
        );
        state.invoke_pick_tier(1);
        assert_eq!(state.get_active_tier(), -1);
        click(&app, "CompLock");
        assert_eq!(app.get_screen(), Screen::Complock);
        run_until(&app, Duration::from_millis(50), |_| false);

        // Kai (t309u): installed and current reads "Installed", not
        // "Update"; Reinstall forces it, with a real click, in place: still
        // one mod, one VPK.
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Update")
                .all(|e| e.accessible_role()
                    != Some(i_slint_backend_testing::AccessibleRole::Button)),
            "no Update button while nothing changed"
        );
        let sidecar_file = paths.addons.join(".shiv/complock-soundcap.json");
        let before = std::fs::metadata(&sidecar_file)
            .and_then(|m| m.modified())
            .ok();
        run_until(&app, Duration::from_millis(1100), |_| false);
        let scroll_soundcap_into_view = || {
            if let Some(sv) =
                ElementHandle::find_by_element_id(&app, "PerfShell::complock-options").next()
            {
                for _ in 0..10 {
                    let c = ElementHandle::find_by_accessible_label(&app, "Sound stack update cap")
                        .find(|e| {
                            e.accessible_role()
                                == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                        })
                        .expect("the soundcap card");
                    if c.absolute_position().y + c.size().height <= 640.0 {
                        break;
                    }
                    sv.scroll(0.0, -180.0);
                    run_until(&app, Duration::from_millis(20), |_| false);
                }
            }
            ElementHandle::find_by_accessible_label(&app, "Sound stack update cap")
                .find(|e| {
                    e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                })
                .expect("the soundcap card")
        };
        // Reinstall shows while the pointer is on the card; scroll it into the
        // viewport first in case the intro/notice banner pushed it near the footer.
        let card = scroll_soundcap_into_view();
        let (at, size) = (card.absolute_position(), card.size());
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(
                    at.x + size.width / 2.0,
                    at.y + size.height / 2.0,
                ),
            });
        run_until(&app, Duration::from_millis(50), |_| false);
        let reinstall = ElementHandle::find_by_accessible_label(&app, "Reinstall")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
            .expect("the Reinstall button");
        pointer_click(&app, &reinstall);
        let addons = paths.addons.clone();
        let one_vpk = move |_a: &App| {
            std::fs::read_dir(&addons)
                .map(|entries| {
                    entries
                        .filter(|e| {
                            e.as_ref()
                                .is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".vpk"))
                        })
                        .count()
                })
                .is_ok_and(|n| n == 1)
        };
        let settled = Rc::new(move |a: &App| {
            one_vpk(a)
                && a.global::<PerfState>()
                    .get_pack_rows()
                    .iter()
                    .any(|r| r.id == "soundcap" && !r.installing && r.install_label == "Installed")
        });
        let rewritten = sidecar_file.clone();
        let first = settled.clone();
        assert!(
            run_until(&app, Duration::from_secs(20), move |a| first(a)
                && std::fs::metadata(&rewritten)
                    .and_then(|m| m.modified())
                    .ok()
                    != before),
            "the re-install replaced the mod's files"
        );

        // A pak installed at another revision (the site moved on) is an
        // update: the Update button shows, and a click brings it current.
        let mut old = shiv_core::sidecar::read(&paths.addons, "complock-soundcap")
            .expect("read")
            .expect("the sidecar");
        old.version = Some("crc32:00000000".into());
        shiv_core::sidecar::write(&paths.addons, &old).expect("write");
        state.invoke_shown();
        assert!(
            run_until(&app, Duration::from_secs(10), |a| a
                .global::<PerfState>()
                .get_pack_rows()
                .iter()
                .any(|r| r.id == "soundcap"
                    && r.install_label == "Update"
                    && !r.current)),
            "an older revision reads Update"
        );
        run_until(&app, Duration::from_millis(100), |_| false);
        let _ = scroll_soundcap_into_view();
        assert!(
            run_until(&app, Duration::from_secs(5), |a| {
                ElementHandle::find_by_accessible_label(a, "Update").any(|e| {
                    e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button)
                })
            }),
            "the Update button appeared"
        );
        let update = ElementHandle::find_by_accessible_label(&app, "Update")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Button))
            .expect("the Update button");
        pointer_click(&app, &update);
        let after_update = settled.clone();
        assert!(
            run_until(&app, Duration::from_secs(20), move |a| after_update(a)),
            "the update brought it current"
        );
        // Reinstalling while CompLock profile is already applied does not show a switch notice.
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), |a| !a
            .global::<PerfState>()
            .get_busy()));
        assert_eq!(state.get_switch_notice().as_str(), "");
        state.invoke_install_pack("soundcap".into());
        assert_eq!(state.get_switch_notice().as_str(), "");
        assert!(
            run_until(&app, Duration::from_secs(20), move |a| settled(a)),
            "reinstalling under active CompLock profile brought it current"
        );
        let sidecars: Vec<_> = std::fs::read_dir(paths.addons.join(".shiv"))
            .expect("the sidecar dir")
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("complock-"))
            .collect();
        assert_eq!(sidecars, ["complock-soundcap.json"], "one mod, same id");

        // Particle Pruning publishes its paks only on its choices: untouched,
        // its default choice is the one Install fetches. The stub serves the
        // soundcap bytes, so the CRC gate refuses them, and the failure is
        // told here on the Performance screen, not only on Downloads.
        let particles = complock::options()
            .iter()
            .find(|o| o.pak.is_none() && o.choices.iter().any(|c| c.pak.is_some()))
            .expect("an option whose paks hang off its choices");
        let row = app
            .global::<PerfState>()
            .get_pack_rows()
            .iter()
            .find(|r| r.id.as_str() == particles.id)
            .expect("its row");
        assert!(row.has_pak, "Install shows before any choice is picked");
        assert!(
            row.install_label.starts_with("Install"),
            "{}",
            row.install_label
        );
        state.invoke_install_pack(particles.id.as_str().into());
        let mod_id = format!("complock-{}", particles.id);
        let failed_id = mod_id.clone();
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .iter()
                .any(|r| r.id.as_str() == failed_id && r.phase == DownloadPhase::Failed)
        }));
        let failure = app
            .global::<crate::DownloadsState>()
            .get_rows()
            .iter()
            .find(|r| r.id.as_str() == mod_id)
            .expect("the Downloads row")
            .detail;
        assert!(state.get_result_error());
        assert!(
            state.get_result_title().contains(particles.title.as_str()),
            "{}",
            state.get_result_title()
        );
        assert_eq!(state.get_result_detail(), failure);

        // Web-builder paks on disk (custom HP bar stylesheet + hitsound pack)
        // are detected on load and surfaced on Performance without a Builders tab.
        let custom_hp = test_vpk_v1(&[(
            "vcss_c",
            "panorama/styles",
            "unit_status_v2",
            b"DATA/* ---- HP Bar Builder style ---- */rule{}",
        )]);
        std::fs::write(paths.addons.join("pak81_dir.vpk"), custom_hp).expect("write hpbar");
        let hitsound_pak = test_vpk_v1(&[
            ("vsndevts_c", "soundevents", "damage", b"ev"),
            (
                "vsnd_c",
                "sounds/hit_indicators",
                "damage_send_default_01",
                b"snd",
            ),
        ]);
        std::fs::write(paths.addons.join("pak82_dir.vpk"), hitsound_pak).expect("write hitsound");
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<PerfState>();
            s.get_hitsound_detected()
                && s.get_pack_rows().iter().any(|r| {
                    r.id == "hpbars"
                        && r.detected_badge.as_str() == "Custom build"
                        && r.installed
                        && r.current
                })
        }));

        // Staging a preset before a CompLock mod is enabled, then enabling
        // CompLock on disk and reloading, discards preset-derived changes and
        // active-tier while keeping individually edited settings intact.
        let original = "GameInfo\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame citadel\n\t\t}\n\t}\n\tConVars\n\t{\n\t\t\"r_ssao\"\t\t\"true\"\n\t\tfps_max 400\n\t}\n}\n";
        let soundcap_sc = shiv_core::sidecar::read(&paths.addons, "complock-soundcap")
            .expect("read")
            .expect("soundcap sidecar");
        let soundcap_vpk = paths.addons.join(&soundcap_sc.vpks[0]);
        let soundcap_disabled = paths
            .addons
            .join(format!("{}.disabled", soundcap_sc.vpks[0]));
        std::fs::rename(&soundcap_vpk, &soundcap_disabled).expect("disable soundcap");
        std::fs::write(&paths.gameinfo, original).expect("reset gameinfo");
        performance::reload();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<PerfState>();
            !s.get_presets_locked() && s.get_changes().row_count() == 0
        }));
        click(&app, "Gameinfo.gi");
        assert_eq!(app.get_screen(), Screen::Performance);
        click(&app, "Balanced preset");
        assert_eq!(state.get_active_tier(), 1);
        assert!(
            state
                .get_changes()
                .iter()
                .any(|c| c.name.as_str() == "r_ssao"),
            "preset staged r_ssao"
        );
        state.invoke_search("fps".into());
        click(&app, "fps_max");
        state.invoke_set_number(333.0);
        state.invoke_search("".into());
        std::fs::rename(&soundcap_disabled, &soundcap_vpk).expect("re-enable soundcap");
        performance::reload();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<PerfState>();
            s.get_presets_locked() && s.get_active_tier() == -1
        }));
        let surviving: Vec<_> = state.get_changes().iter().collect();
        assert_eq!(surviving.len(), 1, "{surviving:?}");
        assert_eq!(surviving[0].name.as_str(), "fps_max");
        assert_eq!(surviving[0].after.as_str(), "333");
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), |a| !a
            .global::<PerfState>()
            .get_busy()));
        let after_apply = std::fs::read_to_string(&paths.gameinfo).expect("read");
        assert!(after_apply.contains("fps_max 333"), "{after_apply}");
        assert!(
            after_apply.contains("\"r_ssao\"\t\t\"true\""),
            "discarded preset did not overwrite r_ssao: {after_apply}"
        );

        // Retrying a failed CompLock install via Downloads also refreshes
        // presets_locked when switching directly to Gameinfo.gi.
        std::fs::remove_file(&soundcap_vpk).expect("remove vpk");
        shiv_core::sidecar::remove(&paths.addons, "complock-soundcap").expect("remove sidecar");
        performance::reload();
        assert!(run_until(&app, Duration::from_secs(20), |a| !a
            .global::<PerfState>()
            .get_presets_locked()));
        click(&app, "CompLock");
        assert_eq!(app.get_screen(), Screen::Complock);
        fail_pack_once.store(true, Ordering::SeqCst);
        state.invoke_install_pack("soundcap".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .iter()
                .any(|r| r.id.as_str() == "complock-soundcap" && r.phase == DownloadPhase::Failed)
        }));
        assert!(!state.get_presets_locked());
        app.global::<crate::DownloadsState>()
            .invoke_retry("complock-soundcap".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .iter()
                .any(|r| r.id.as_str() == "complock-soundcap" && r.phase == DownloadPhase::Done)
        }));
        click(&app, "Gameinfo.gi");
        assert_eq!(app.get_screen(), Screen::Performance);
        assert!(
            run_until(&app, Duration::from_secs(20), |a| a
                .global::<PerfState>()
                .get_presets_locked()),
            "retry_pack locked presets on direct switch"
        );
    }

    fn crosshair_flow() {
        use shiv_core::crosshair::{self as core, CrosshairConfig};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let temp = tempfile::tempdir().expect("tempdir");
        let paths = shiv_core::game::GamePaths::from_root(temp.path().join("Deadlock"));
        std::fs::create_dir_all(paths.autoexec.parent().expect("cfg dir")).expect("mkdir");
        let user_dir = temp.path().join("Steam/userdata/42/1422450");
        let lst = core::user_settings_path(&user_dir);
        std::fs::create_dir_all(lst.parent().expect("remote cfg")).expect("mkdir");
        std::fs::write(
            &lst,
            core::EMPTY_SETTINGS.replace(
                "base = {}",
                "base = { crosshair_themed = \"true\" mouse_sens = \"1.5\" crosshair_pip_gap = \"5\" }",
            ),
        )
        .expect("hero settings");
        // An autoexec crosshair from the first release would override the
        // hero settings at every launch; Apply removes it.
        let user = "bind mouse4 \"+jump\"\nfps_max 240\n";
        std::fs::write(
            &paths.autoexec,
            format!(
                "{user}// === Shiv - Crosshair Settings (DO NOT EDIT) ===\ncitadel_crosshair_pip_gap 9\n// === End Shiv Crosshair Settings ===\n"
            ),
        )
        .expect("autoexec");

        let running = Arc::new(AtomicBool::new(false));
        let gate = Arc::new(AtomicBool::new(false));
        let no_steam = Arc::new(AtomicBool::new(false));
        let (flag, gate_in, located) = (running.clone(), gate.clone(), paths.clone());
        let (no_steam_in, user_in) = (no_steam.clone(), user_dir.clone());
        let app = App::new().expect("app");
        crosshair::attach_with(
            &app,
            crosshair::Deps {
                locate: Arc::new(move || {
                    while gate_in.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Ok(located.clone())
                }),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
                user_dir: Arc::new(move || {
                    if no_steam_in.load(Ordering::Relaxed) {
                        Err(core::CrosshairError::SteamNotFound)
                    } else {
                        Ok(user_in.clone())
                    }
                }),
            },
        );
        app.show().expect("show");
        let state = app.global::<CrosshairState>();
        let idle = |a: &App| {
            let s = a.global::<CrosshairState>();
            !s.get_loading() && !s.get_busy()
        };

        // Defaults until shown; showing reads the hero settings on a worker.
        assert_eq!(state.get_values().pip_gap, 0.0);
        // (`changed screen` runs on the event loop, not inside set_screen.)
        app.set_screen(Screen::Crosshair);
        let loaded = |a: &App| {
            let s = a.global::<CrosshairState>();
            !s.get_loading() && s.get_values().pip_gap == 5.0
        };
        assert!(run_until(&app, Duration::from_secs(20), loaded));
        let v = state.get_values();
        assert_eq!(v.pip_gap, 5.0);
        assert_eq!(v.gap_px, 21.0);
        assert_eq!(
            state.get_status().as_str(),
            "Same as the crosshair in your Steam settings"
        );
        assert_eq!(state.get_account_label().as_str(), "Steam account 42");
        assert!(state.get_themed_warning());

        // A slider step (through its accessibility action, like a keyboard
        // or screen reader would) updates the preview's values at once.
        let slider = |e: &ElementHandle| {
            e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Slider)
        };
        let gap = ElementHandle::find_by_accessible_label(&app, "Gap")
            .find(slider)
            .expect("gap slider");
        assert_eq!(gap.accessible_value().as_deref(), Some("5"));
        gap.invoke_accessible_increment_action();
        assert_eq!(state.get_status().as_str(), "Changes not applied yet");
        // Reverting back to the saved value clears the dirty status cleanly.
        gap.invoke_accessible_decrement_action();
        assert_eq!(
            state.get_status().as_str(),
            "Same as the crosshair in your Steam settings"
        );
        gap.invoke_accessible_increment_action();
        let v = state.get_values();
        assert_eq!(v.pip_gap, 6.0);
        assert_eq!(v.gap_px, 23.0, "preview gap: 11 + 2 per step above 0");
        assert_eq!(gap.accessible_value().as_deref(), Some("6"));
        let commands = state.get_commands();
        assert!(commands.contains("citadel_crosshair_pip_gap 6;"));
        assert!(
            !commands.contains('\n'),
            "commands string must stay unwrapped for copying: {commands}"
        );
        run_until(&app, Duration::from_millis(50), |_| false);
        let win_w = app.window().size().width as f32 / app.window().scale_factor();
        assert!(
            win_w <= 1280.0,
            "Crosshair page should fit at a normal window width, got {win_w}"
        );
        let cmd_box = ElementHandle::find_by_element_id(&app, "CrosshairPage::commands-box")
            .next()
            .expect("CrosshairPage::commands-box");
        let cmd_input = ElementHandle::find_by_element_id(&app, "CrosshairPage::commands-input")
            .next()
            .expect("CrosshairPage::commands-input");
        assert!(
            cmd_box.absolute_position().x + cmd_box.size().width <= win_w + 1.0,
            "commands box overflowed window width: pos={:?} size={:?} win_w={win_w}",
            cmd_box.absolute_position(),
            cmd_box.size(),
        );
        assert!(
            cmd_input.size().height > 24.0,
            "expected wrapped multi-line commands input, got height={}",
            cmd_input.size().height,
        );
        let copy_btn = ElementHandle::find_by_accessible_label(&app, "Copy")
            .next()
            .expect("Copy button");
        assert!(
            copy_btn.absolute_position().x + copy_btn.size().width <= win_w + 1.0,
            "Copy button clipped outside window: pos={:?} size={:?} win_w={win_w}",
            copy_btn.absolute_position(),
            copy_btn.size(),
        );
        copy_btn.invoke_accessible_default_action();
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Copied")
                .next()
                .is_some()
        );
        assert_eq!(state.get_status().as_str(), "Changes not applied yet");
        eprintln!(
            "crosshair preview after Gap +1: pip_gap={} gap_px={} commands={}",
            v.pip_gap,
            v.gap_px,
            state.get_commands()
        );
        let opacity = ElementHandle::find_by_accessible_label(&app, "Opacity")
            .find(slider)
            .expect("opacity slider");
        opacity.invoke_accessible_decrement_action();
        assert_eq!(state.get_values().pip_opacity, 0.9);
        assert_eq!(opacity.accessible_value().as_deref(), Some("90%"));
        // The switch, not the "Outline" text beside it.
        ElementHandle::find_by_accessible_label(&app, "Outline")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch))
            .expect("outline switch")
            .invoke_accessible_default_action();
        assert!(state.get_values().pip_border);
        click(&app, "Preset colour 2");
        assert_eq!(state.get_values().hex.as_str(), "#FF0000");
        let edited = CrosshairConfig {
            gap: 6.0,
            pip_opacity: 0.9,
            pip_border: true,
            color: core::Rgb { r: 255, g: 0, b: 0 },
            ..CrosshairConfig::default()
        };

        // Re-showing keeps unapplied edits.
        state.invoke_shown();
        assert!(state.get_loading());
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert_eq!(state.get_values().pip_gap, 6.0);

        // Game running: Apply is refused and nothing is written.
        let before = std::fs::read_to_string(&lst).expect("read");
        running.store(true, Ordering::Relaxed);
        state.invoke_apply();
        assert!(state.get_busy());
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(state.get_result_error());
        assert!(state.get_result_detail().contains("Deadlock is running"));
        assert!(state.get_game_running());
        assert_eq!(std::fs::read_to_string(&lst).expect("read"), before);
        running.store(false, Ordering::Relaxed);

        // Busy guard: while an apply is in flight, edits and a second apply
        // are dropped.
        // The stale "running" flag does not disable the button: the worker
        // re-checks (the game has closed meanwhile).
        gate.store(true, Ordering::Relaxed);
        assert!(state.get_game_running());
        click(&app, "Apply crosshair");
        assert!(state.get_busy());
        state.invoke_edit(CrosshairField::PipGap, 40.0);
        state.invoke_apply();
        assert_eq!(state.get_values().pip_gap, 6.0);
        gate.store(false, Ordering::Relaxed);
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(!state.get_result_error(), "{}", state.get_result_detail());
        assert_eq!(state.get_result_title().as_str(), "Crosshair applied");
        assert!(!state.get_game_running());
        assert_eq!(
            state.get_status().as_str(),
            "Same as the crosshair in your Steam settings"
        );
        assert!(!state.get_themed_warning());
        let text = std::fs::read_to_string(&lst).expect("read");
        assert!(text.contains("mouse_sens = \"1.5\""), "{text}");
        assert!(text.contains("crosshair_pip_gap = \"6\""), "{text}");
        assert_eq!(
            std::fs::read_to_string(&paths.autoexec).expect("read"),
            user
        );
        assert_eq!(core::load(&paths, &user_dir).expect("load"), Some(edited));

        // Reset shows the default; a fresh show (no edits) re-reads the file.
        click(&app, "Reset to default");
        assert_eq!(state.get_values().pip_gap, 0.0);
        click(&app, "Dismiss");
        assert_eq!(state.get_result_title().as_str(), "");
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert_eq!(state.get_values().pip_gap, 0.0, "unapplied reset is kept");
        // Applying the reset and showing again reads the default back.
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert_eq!(state.get_values().pip_gap, 0.0);
        assert_eq!(
            core::load(&paths, &user_dir).expect("load"),
            Some(CrosshairConfig::default())
        );

        // HUD++ detection (#102): installing complock-hud shows the CompLock
        // crosshair hint, and disabling it hides the hint again.
        assert!(!state.get_hud_installed());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let hud_vpk = paths.addons.join("pak01_dir.vpk");
        std::fs::write(&hud_vpk, b"vpk").expect("write hud vpk");
        shiv_core::sidecar::write(
            &paths.addons,
            &shiv_core::sidecar::Sidecar {
                mod_id: "complock-hud".into(),
                name: "CompLock HUD++".into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
            },
        )
        .expect("write hud sidecar");
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(state.get_hud_installed());
        assert!(
            ElementHandle::find_by_accessible_label(
                &app,
                "HUD++ is installed. Disable the custom crosshair in the CompLock / HUD++ settings in game, otherwise the crosshair configured here will not be visible."
            )
            .next()
            .is_some()
        );
        std::fs::rename(&hud_vpk, paths.addons.join("pak01_dir.vpk.disabled")).expect("disable");
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(!state.get_hud_installed());

        // No Steam: reading and applying both say so; editing still works.
        no_steam.store(true, Ordering::Relaxed);
        state.invoke_shown();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert!(state.get_result_error());
        assert_eq!(
            state.get_result_title().as_str(),
            "Couldn't read your crosshair settings"
        );
        assert!(
            state.get_result_detail().contains("Steam was not found"),
            "{}",
            state.get_result_detail()
        );
        state.invoke_edit(CrosshairField::PipGap, 3.0);
        assert_eq!(state.get_values().pip_gap, 3.0);
        state.invoke_apply();
        assert!(run_until(&app, Duration::from_secs(20), idle));
        assert_eq!(
            state.get_result_title().as_str(),
            "Couldn't apply the crosshair"
        );
        assert!(state.get_result_detail().contains("Steam was not found"));
        no_steam.store(false, Ordering::Relaxed);
    }

    /// Launch against a temp install with a fake launcher and a fake game
    /// process (Steam is never started): the startup check fills the sidebar
    /// quietly; Launch shows the dialog; Cancel launches nothing; Launch
    /// anyway after Review re-checks and shows changed findings instead of
    /// launching; screen changes refresh the count; a clean install launches
    /// at once; an opener failure shows. After a launch the status says
    /// Launching until the game process appears, then Running until it exits;
    /// Cancel launch stops waiting (and stops a still-running opener); no game
    /// process before the timeout says the launch could not be confirmed; a
    /// game started elsewhere is followed instead of launched again.
    fn launch_flow() {
        use shiv_core::game::GamePaths;
        use shiv_core::launch::LaunchError;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let root = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(root.path().to_path_buf());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        std::fs::write(
            &paths.gameinfo,
            "GameInfo { FileSystem { SearchPaths { Game citadel/addons\n Game citadel } } }",
        )
        .expect("gameinfo");
        let bad = paths.addons.join("pak01_dir.vpk");
        let bad2 = paths.addons.join("pak02_dir.vpk");
        std::fs::write(&bad, b"").expect("zero-byte vpk");

        let launches = Arc::new(AtomicUsize::new(0));
        let fail = Arc::new(AtomicBool::new(false));
        let locate_fail = Arc::new(AtomicBool::new(false));
        // The fake game process; a launch starts it while `starts` is set.
        let game = Arc::new(AtomicBool::new(false));
        let starts = Arc::new(AtomicBool::new(true));
        // While set, the launcher blocks like an opener that has not returned.
        let hold = Arc::new(AtomicBool::new(false));
        let opener_stopped = Arc::new(AtomicBool::new(false));
        let (counter, failing, locate_failing, game_in, starts_in, hold_in, stopped) = (
            launches.clone(),
            fail.clone(),
            locate_fail.clone(),
            game.clone(),
            starts.clone(),
            hold.clone(),
            opener_stopped.clone(),
        );
        let located = paths.clone();
        let vanilla_log = Arc::new(std::sync::Mutex::new(Vec::<bool>::new()));
        let vanilla_in = vanilla_log.clone();
        let game_seen = game.clone();
        let app = App::new().expect("app");
        launch::attach_with(
            &app,
            launch::Deps {
                locate: Arc::new(move || {
                    if locate_failing.load(Ordering::SeqCst) {
                        Err(shiv_core::game::GameError::NotFound)
                    } else {
                        Ok(located.clone())
                    }
                }),
                check: Arc::new(shiv_core::health::check),
                launch: Arc::new(move |_, cancel| {
                    if failing.load(Ordering::SeqCst) {
                        return Err(LaunchError::OpenerFailed {
                            program: "xdg-open".into(),
                            status: "exit status: 4".into(),
                        });
                    }
                    counter.fetch_add(1, Ordering::SeqCst);
                    while hold_in.load(Ordering::SeqCst) {
                        if cancel.load(Ordering::SeqCst) {
                            stopped.store(true, Ordering::SeqCst);
                            return Err(LaunchError::Cancelled);
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if starts_in.load(Ordering::SeqCst) {
                        game_in.store(true, Ordering::SeqCst);
                    }
                    Ok(())
                }),
                running: Arc::new(move || game_seen.load(Ordering::SeqCst)),
                vanilla: Arc::new(move |_, on| {
                    vanilla_in.lock().unwrap().push(on);
                    Ok(())
                }),
                fix_mount: Arc::new(shiv_core::mount::fix_addons_mount),
                can_detect: true,
                poll: Duration::from_millis(10),
                timeout: Duration::from_millis(1500),
            },
        );
        app.show().expect("show");
        let state = app.global::<LaunchState>();
        let count = |n: usize| {
            move |a: &App| {
                let s = a.global::<LaunchState>();
                !s.get_busy() && s.get_findings().row_count() == n
            }
        };
        // Launched `n` times and the game is up.
        let game_up_after = |n: usize| {
            let launch_count = launches.clone();
            move |a: &App| {
                let s = a.global::<LaunchState>();
                !s.get_busy() && s.get_running() && launch_count.load(Ordering::SeqCst) == n
            }
        };
        let dialog = |a: &App| a.global::<LaunchState>().get_dialog_open();
        let close_game = |app: &App| {
            game.store(false, Ordering::SeqCst);
            assert!(run_until(app, Duration::from_secs(20), |a| {
                let s = a.global::<LaunchState>();
                !s.get_running() && !s.get_busy()
            }));
            assert_eq!(
                app.global::<LaunchState>().get_status_text().as_str(),
                launch::EXITED_TEXT
            );
        };

        // Startup check: quiet (no busy state), sidebar count, no dialog, no launch.
        assert!(!state.get_busy());
        assert!(run_until(&app, Duration::from_secs(20), count(1)));
        assert_eq!(state.get_problems_short().as_str(), "1 problem");
        assert!(!state.get_dialog_open());
        assert_eq!(launches.load(Ordering::SeqCst), 0);

        // Launch: re-checks, then asks. Cancel launches nothing.
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), dialog));
        let row = state.get_findings().row_data(0).expect("row");
        assert_eq!(row.title.as_str(), "Empty VPK");
        assert_eq!(row.file.as_str(), "addons/pak01_dir.vpk");
        click(&app, "Cancel");
        assert!(!state.get_dialog_open());
        run_until(&app, Duration::from_millis(200), |_| false);
        assert_eq!(launches.load(Ordering::SeqCst), 0);

        // Review shows the earlier result; the disk changes meanwhile, so
        // Launch anyway re-checks and shows the new findings instead.
        click(&app, "Review");
        assert!(state.get_dialog_open());
        std::fs::write(&bad2, b"").expect("second zero-byte vpk");
        click(&app, "Launch anyway");
        assert!(run_until(&app, Duration::from_secs(20), move |a| dialog(a)
            && a.global::<LaunchState>().get_findings().row_count() == 2));
        assert_eq!(launches.load(Ordering::SeqCst), 0);
        // These findings are fresh: Launch anyway launches directly. The
        // status follows the game process: Running, then closed.
        click(&app, "Launch anyway");
        assert!(run_until(&app, Duration::from_secs(20), game_up_after(1)));
        assert_eq!(state.get_status_text().as_str(), launch::RUNNING_TEXT);
        assert!(!state.get_waiting());
        // Launch is refused while the game runs.
        state.invoke_launch();
        run_until(&app, Duration::from_millis(200), |_| false);
        assert_eq!(launches.load(Ordering::SeqCst), 1);
        close_game(&app);

        // Review with unchanged findings: the re-check matches, so it launches.
        click(&app, "Review");
        click(&app, "Launch anyway");
        assert!(run_until(&app, Duration::from_secs(20), game_up_after(2)));
        assert!(!state.get_dialog_open());
        close_game(&app);

        // Fixing the files elsewhere: a screen change refreshes the count.
        std::fs::remove_file(&bad).expect("remove");
        std::fs::remove_file(&bad2).expect("remove");
        app.set_screen(Screen::Crosshair);
        assert!(run_until(&app, Duration::from_secs(20), count(0)));

        // Clean: Launch goes straight through.
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), game_up_after(3)));
        assert!(!state.get_dialog_open());
        close_game(&app);

        // Launch without mods: mods go off for the session and come back
        // when the game exits.
        click(&app, "Launch without mods");
        assert!(run_until(&app, Duration::from_secs(20), game_up_after(4)));
        assert_eq!(
            vanilla_log.lock().unwrap().iter().filter(|on| **on).count(),
            1
        );
        close_game(&app);
        let log = vanilla_log.clone();
        assert!(run_until(&app, Duration::from_secs(20), move |_| {
            log.lock().unwrap().last() == Some(&false)
        }));

        // Steam takes the link but the game does not appear: Launching (with
        // Cancel launch) until Cancel; nothing is followed afterwards.
        starts.store(false, Ordering::SeqCst);
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<LaunchState>()
            .get_waiting()));
        assert!(state.get_busy());
        assert_eq!(state.get_busy_text().as_str(), launch::LAUNCHING_TEXT);
        click(&app, "Cancel launch");
        assert!(!state.get_waiting() && !state.get_busy() && !state.get_running());
        assert_eq!(state.get_status_text().as_str(), launch::CANCELLED_TEXT);
        assert!(!state.get_status_error());
        game.store(true, Ordering::SeqCst);
        run_until(&app, Duration::from_millis(300), |_| false);
        assert!(!state.get_running(), "a cancelled launch is not followed");
        game.store(false, Ordering::SeqCst);

        // ...or until the timeout: the status says it could not confirm.
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_status_error()
        }));
        assert!(!state.get_waiting() && !state.get_running());
        assert!(
            state.get_status_text().contains("Could not confirm"),
            "{}",
            state.get_status_text()
        );
        assert_eq!(launches.load(Ordering::SeqCst), 6);

        // Cancel while the opener itself has not returned: it is stopped.
        hold.store(true, Ordering::SeqCst);
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<LaunchState>()
            .get_waiting()));
        click(&app, "Cancel launch");
        assert!(!state.get_busy());
        let stopped = opener_stopped.clone();
        assert!(run_until(&app, Duration::from_secs(20), move |_| stopped
            .load(Ordering::SeqCst)));
        assert_eq!(state.get_status_text().as_str(), launch::CANCELLED_TEXT);
        hold.store(false, Ordering::SeqCst);
        starts.store(true, Ordering::SeqCst);

        // Started outside Shiv: Launch follows it instead of launching again,
        // and the state returns to ready when it exits.
        game.store(true, Ordering::SeqCst);
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_running()
        }));
        assert_eq!(
            state.get_status_text().as_str(),
            launch::ALREADY_RUNNING_TEXT
        );
        assert_eq!(launches.load(Ordering::SeqCst), 7);
        close_game(&app);

        // The opener refusing the link is shown as an error.
        fail.store(true, Ordering::SeqCst);
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_status_error()
        }));
        assert!(
            state
                .get_status_text()
                .contains("could not open the Steam link"),
            "{}",
            state.get_status_text()
        );
        assert!(!state.get_running() && !state.get_waiting());
        assert_eq!(launches.load(Ordering::SeqCst), 7);

        // A missing addons mount opens the warning. Fixing it (0 problems)
        // closes that dialog; Launch anyway does not stay up over a clean file.
        // Launch itself re-checks: a recent clean nav refresh would not.
        fail.store(false, Ordering::SeqCst);
        game.store(false, Ordering::SeqCst);
        std::fs::write(
            &paths.gameinfo,
            "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame\tcitadel\n\t\t}\n\t}\n}\n",
        )
        .expect("stock gameinfo");
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_dialog_open() && s.get_can_fix_mount()
        }));
        click(&app, "Fix mount");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && !s.get_dialog_open() && s.get_findings().row_count() == 0
        }));

        // A failing follow-up check while the launch dialog is open closes and
        // resets the dialog instead of showing "Ready to launch".
        std::fs::write(
            &paths.gameinfo,
            "\"GameInfo\"\n{\n\tFileSystem\n\t{\n\t\tSearchPaths\n\t\t{\n\t\t\tGame\tcitadel\n\t\t}\n\t}\n}\n",
        )
        .expect("stock gameinfo");
        click(&app, "Launch");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_dialog_open() && s.get_can_fix_mount()
        }));
        locate_fail.store(true, Ordering::SeqCst);
        click(&app, "Fix mount");
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_status_error() && !s.get_status_text().is_empty()
        }));
        assert!(!state.get_dialog_open());
        assert!(!state.get_can_fix_mount());
        assert!(!state.get_repair_stale());
        assert_eq!(state.get_findings().row_count(), 0);
        locate_fail.store(false, Ordering::SeqCst);

        // Where the game process cannot be detected (no process scanning):
        // the request is sent and that is all the status claims; no waiting,
        // no timeout, and the process check is never consulted.
        let sent = Arc::new(AtomicUsize::new(0));
        let (sent_in, located) = (sent.clone(), paths.clone());
        let app2 = App::new().expect("app");
        launch::attach_with(
            &app2,
            launch::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                check: Arc::new(shiv_core::health::check),
                launch: Arc::new(move |_, _| {
                    sent_in.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
                running: Arc::new(|| panic!("process scanning is unavailable")),
                vanilla: Arc::new(|_, _| Ok(())),
                fix_mount: Arc::new(shiv_core::mount::fix_addons_mount),
                can_detect: false,
                poll: Duration::from_millis(10),
                timeout: Duration::from_millis(200),
            },
        );
        app2.show().expect("show");
        let s2 = app2.global::<LaunchState>();
        assert!(run_until(&app2, Duration::from_secs(20), |a| !a
            .global::<LaunchState>()
            .get_busy()));
        s2.invoke_launch();
        assert!(run_until(&app2, Duration::from_secs(20), |a| {
            let s = a.global::<LaunchState>();
            !s.get_busy() && s.get_status_text() != ""
        }));
        assert_eq!(s2.get_status_text().as_str(), launch::SENT_TEXT);
        assert!(!s2.get_status_error() && !s2.get_waiting() && !s2.get_running());
        assert_eq!(sent.load(Ordering::SeqCst), 1);
        // Still there after a moment, then the note dismisses itself.
        // It must not turn into "could not confirm".
        run_until(&app2, Duration::from_millis(400), |_| false);
        assert_eq!(s2.get_status_text().as_str(), launch::SENT_TEXT);
        assert!(run_until(&app2, Duration::from_secs(6), |a| {
            a.global::<LaunchState>().get_status_text().is_empty()
        }));
        // Launch stays available.
        s2.invoke_launch();
        let again = sent.clone();
        assert!(run_until(&app2, Duration::from_secs(20), move |_| again
            .load(Ordering::SeqCst)
            == 2));
    }

    /// Installed screen against a temp addons dir (never the real one):
    /// listing, toggle, game-running gating, uninstall, and error states.
    /// A registry from descriptor to installed mod: the descriptor is
    /// reviewed before it is saved, its listings appear in Browse beside
    /// the catalog, an install downloads the artifact of the current
    /// release, and the sidecar records the content revision so a newer
    /// one updates.
    fn registry_flow() {
        use shiv_core::registry::Registry;
        use slint::Model;
        use std::sync::Arc;

        let vpk = b"\x34\x12\xaa\x55\x02\x00\x00\x00registry";
        let descriptor = r#"{"format":"dmm-source","protocolVersion":"1.0",
               "sourceId":"my-community","name":"Example Community","gameId":"deadlock",
               "catalog":{"kind":"static","indexUrl":"./catalog.json"},
               "networkOrigins":{"api":["ORIGIN"],"downloads":["ORIGIN"],"media":["ORIGIN"]}}"#;
        let artifact = vpk.to_vec();
        let api_catalog = r#"[{"id":"catalog","remoteId":"1","name":"Catalog Mod"}]"#;
        let revision = Arc::new(std::sync::atomic::AtomicUsize::new(1));
        let revision_for_server = Arc::clone(&revision);
        let d = descriptor.to_owned();
        let shot = stub_png();
        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub server");
        let url = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let origin = url.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let rev = revision_for_server.load(std::sync::atomic::Ordering::SeqCst);
                if req.url() == "/files/example.vpk" {
                    let _ = req.respond(tiny_http::Response::from_data(artifact.clone()));
                    continue;
                }
                if req.url() == "/files/shot.png" {
                    let _ = req.respond(tiny_http::Response::from_data(shot.clone()));
                    continue;
                }
                if req.url() == "/history.json" {
                    let _ = req.respond(tiny_http::Response::from_string(
                        r#"{"items":[{"id":"release-1","contentRevision":"revision-1",
                        "version":"1.0.0","publishedAt":"2026-11-01T12:00:00Z",
                        "changelog":"First release.",
                        "artifacts":[{"id":"example-vpk","filename":"example.vpk",
                        "format":"vpk","download":{"url":"../files/example.vpk"}}],
                        "installation":{"mode":"manual"}}],
                        "nextCursor":null}"#
                            .to_owned(),
                    ));
                    continue;
                }
                let (body, status) = match req.url() {
                    "/d.json" => (d.replace("ORIGIN", &origin), 200),
                    "/catalog.json" => (
                        format!(
                            r#"{{"snapshotId":"s{rev}","items":[{{"id":"example","availability":"available","detailUrl":"./mods/example.json"}}]}}"#
                        ),
                        200,
                    ),
                    "/mods/example.json" => (
                        format!(
                            r#"{{"id":"example","title":"Harmless Example","availability":"available","isNsfw":false,"author":"Example Community","description":"One VPK.","images":["../files/shot.png"],"releaseHistoryUrl":"../history.json","release":{{"id":"release-{rev}","contentRevision":"revision-{rev}","version":"1.0.0","artifacts":[{{"id":"example-vpk","filename":"example.vpk","format":"vpk","download":{{"url":"../files/example.vpk"}},"size":141}}],"installation":{{"mode":"manual"}}}}}}"#
                        ),
                        200,
                    ),
                    "/v2/mods" => (api_catalog.to_owned(), 200),
                    _ => (String::new(), 404),
                };
                let _ =
                    req.respond(tiny_http::Response::from_string(body).with_status_code(status));
            }
        });

        let root = tempfile::tempdir().expect("tempdir");
        let game_root = root.path().join("Deadlock");
        let paths = GamePaths::from_root(game_root.clone());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        source_filter::set_dir_for_test(Some(root.path().join("settings")));
        let app = App::new().expect("app");
        let located = paths.clone();
        let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
        let cache = browse::attach_with(&app, &url, &locate);
        sources::attach_with(&app, locate.clone());
        let reg_client = shiv_api::Client::new(&url);
        installed::attach_with(
            &app,
            cache,
            installed::Deps {
                locate,
                running: Arc::new(|| false),
                download: Arc::new(move |dl_url, dest| {
                    reg_client
                        .fetch_cancellable(
                            dl_url,
                            dest,
                            &std::sync::atomic::AtomicBool::new(false),
                            |_, _| {},
                            None,
                        )
                        .map_err(|e| e.to_string())
                }),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app.show().expect("show");

        // A list saved by Shiv 0.2.0 (no origins recorded) for this same
        // source loads, and the review below replaces its entry.
        std::fs::write(
            paths.root.join("shiv-sources.json"),
            format!(
                r#"[{{"descriptor_url":"{url}/old.json","origin":"{url}","source_id":"my-community","name":"Old Name"}}]"#
            ),
        )
        .expect("legacy list");

        // Adding a source reviews the descriptor before saving it.
        let state = app.global::<crate::SourcesState>();
        state.set_add_url(format!("{url}/d.json").into());
        state.invoke_add();
        assert!(run_until(&app, Duration::from_secs(5), |a| a
            .global::<crate::SourcesState>()
            .get_review_open()));
        assert_eq!(state.get_review_name(), "Example Community");
        assert_eq!(state.get_review_id(), "my-community");
        state.invoke_confirm_add();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<crate::SourcesState>().get_rows().row_count() == 1
        }));

        // The catalog loaded and Browse lists the registry's mod beside it,
        // with the screenshot its registry published as the thumbnail.
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            a.global::<BrowseState>().get_mods().row_count() == 2
        }));
        let mods = app.global::<BrowseState>().get_mods();
        let registry_row = (0..mods.row_count())
            .map(|i| mods.row_data(i).expect("row"))
            .find(|r| r.id.as_str() == "src-my_2dcommunity-example")
            .expect("the registry row");
        assert_eq!(registry_row.name.as_str(), "Harmless Example");
        assert_eq!(registry_row.state, InstallState::Idle);
        assert!(
            run_until(&app, Duration::from_secs(10), |a| {
                let mods = a.global::<BrowseState>().get_mods();
                (0..mods.row_count())
                    .filter_map(|i| mods.row_data(i))
                    .any(|r| r.id.as_str() == "src-my_2dcommunity-example" && r.has_thumb)
            }),
            "the registry's screenshot becomes the row's thumbnail"
        );

        // Kai's filter (t304u): narrow Browse to one source with real
        // clicks on the Source dropdown; the choice is remembered.
        let source_dropdown = || {
            ElementHandle::find_by_accessible_label(&app, "Source")
                .find(|e| {
                    e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Combobox)
                })
                .expect("the Source dropdown")
        };
        let pick_source = |label: &str| {
            pointer_click(&app, &source_dropdown());
            let wanted = label.to_owned();
            assert!(
                run_until(&app, Duration::from_secs(5), move |a| {
                    ElementHandle::find_by_accessible_label(a, &wanted).any(|e| {
                        e.accessible_role()
                            == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                    })
                }),
                "{label} offered"
            );
            let option = ElementHandle::find_by_accessible_label(&app, label)
                .find(|e| {
                    e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                })
                .expect("the option row");
            // The popup reports positions inside itself; it opens one
            // spacing step below the dropdown (widgets.slint).
            let (dd, at, size) = (source_dropdown(), option.absolute_position(), option.size());
            let (top, height) = (dd.absolute_position(), dd.size());
            pointer_click_at(
                &app,
                top.x + at.x + size.width / 2.0,
                top.y + height.height + 8.0 + at.y + size.height / 2.0,
            );
        };
        let ids = |a: &App| -> Vec<String> {
            let mods = a.global::<BrowseState>().get_mods();
            (0..mods.row_count())
                .filter_map(|i| mods.row_data(i))
                .map(|r| r.id.to_string())
                .collect()
        };
        assert_eq!(
            source_dropdown().accessible_value().as_deref(),
            Some("All sources (2)")
        );
        let options: Vec<String> = app
            .global::<BrowseState>()
            .get_sources()
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            options,
            ["All sources (2)", "GameBanana (1)", "Example Community (1)"]
        );
        pick_source("Example Community (1)");
        assert!(run_until(&app, Duration::from_secs(5), move |a| ids(a)
            == ["src-my_2dcommunity-example"]));
        assert_eq!(
            app.global::<BrowseState>().get_summary().as_str(),
            "1 of 2 mods"
        );
        assert_eq!(
            source_dropdown().accessible_value().as_deref(),
            Some("Example Community (1)")
        );
        // Narrowed to a source, the list does not wait on (or fail with)
        // the GameBanana catalog.
        let browse_state = app.global::<BrowseState>();
        let shows = |label: &str| ElementHandle::find_by_accessible_label(&app, label).count() > 0;
        browse_state.set_load_state(LoadState::Failed);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert!(!shows("Couldn't load mods"));
        assert!(shows("Harmless Example"));
        browse_state.set_load_state(LoadState::Loading);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert!(!shows("Loading mods") && shows("Harmless Example"));
        browse_state.set_load_state(LoadState::Ready);
        let mine = source_filter::SourceKey::Added {
            origin: url.clone(),
            source_id: "my-community".into(),
        };
        assert!(
            run_until(&app, Duration::from_secs(5), move |_| source_filter::load()
                == mine),
            "remembered"
        );
        // A restart (a fresh window over the same settings) comes back
        // filtered, once the source's catalog is in.
        {
            let again = App::new().expect("app");
            let located = paths.clone();
            let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
            let _ = browse::attach_with(&again, &url, &locate);
            sources::attach_with(&again, locate);
            sources::load();
            again.show().expect("show");
            assert!(
                run_until(&again, Duration::from_secs(10), move |a| ids(a)
                    == ["src-my_2dcommunity-example"]
                    && a.global::<BrowseState>().get_source_index() == 2),
                "{:?}",
                ids(&again)
            );
            again.hide().expect("hide");
        }
        // The restart re-attached Browse to its window: back to this one.
        let located = paths.clone();
        let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
        let _ = browse::attach_with(&app, &url, &locate);
        sources::attach_with(&app, locate);
        sources::load();
        assert!(run_until(&app, Duration::from_secs(10), move |a| ids(a)
            == ["src-my_2dcommunity-example"]));
        pick_source("GameBanana (1)");
        assert!(run_until(&app, Duration::from_secs(5), move |a| ids(a) == ["catalog"]));
        pick_source("All sources (2)");
        assert!(run_until(&app, Duration::from_secs(5), move |a| ids(a)
            .len()
            == 2));
        assert!(run_until(&app, Duration::from_secs(5), |_| {
            source_filter::load() == source_filter::SourceKey::All
        }));
        // With the catalog in the list, its failure stands in for it again.
        let browse_state = app.global::<BrowseState>();
        browse_state.set_load_state(LoadState::Failed);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert!(ElementHandle::find_by_accessible_label(&app, "Couldn't load mods").count() > 0);
        browse_state.set_load_state(LoadState::Ready);

        // Installing downloads the artifact, verifies it and records the
        // content revision as the mod's version.
        app.global::<BrowseState>()
            .invoke_install("src-my_2dcommunity-example".into());
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            let s = a.global::<crate::InstalledState>();
            s.get_rows().row_count() == 1 && !s.get_busy()
        }));
        let installed = app.global::<crate::InstalledState>();
        let row = installed.get_rows().row_data(0).expect("row");
        assert!(row.managed);
        assert_eq!(row.id.as_str(), "src-my_2dcommunity-example");
        assert_eq!(row.source_label.as_str(), "Example Community");
        assert_eq!(row.source_kind, crate::SourceKind::CustomRegistry);
        assert_eq!(row.detail.as_str(), "Version 1.0.0");
        assert!(!row.detail.contains("revision-1"), "{}", row.detail);
        assert!(!row.detail.contains("pak01"), "{}", row.detail);
        assert!(row.about.contains("revision-1") && row.about.contains("pak01"));
        assert_eq!(
            row.pill.as_str(),
            "Unverified",
            "this fixture publishes no checksum, and the revision matches so there is no drift pill"
        );

        // The registry mod's page opens too, and its Changelog tab reads
        // the release history its registry publishes.
        app.global::<BrowseState>()
            .invoke_open_detail("src-my_2dcommunity-example".into());
        let detail = app.global::<BrowseState>();
        assert!(run_until(&app, Duration::from_secs(10), |a| a
            .global::<BrowseState>()
            .get_detail_open()));
        detail.invoke_detail_tab_selected(2);
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            let s = a.global::<BrowseState>();
            s.get_changes_load() == TabLoad::Ready && s.get_changes().row_count() == 1
        }));
        let change = detail.get_changes().row_data(0).expect("the release");
        assert_eq!(change.title.as_str(), "Version 1.0.0 2026-11-01");
        assert_eq!(change.body.as_str(), "First release.");
        detail.invoke_close_detail();

        // A later snapshot publishes another content revision. Installed
        // compares the sidecar with the catalog just fetched, not a copy
        // baked into this build.
        revision.store(2, std::sync::atomic::Ordering::SeqCst);
        app.set_screen(Screen::Installed);
        app.global::<crate::SourcesState>().invoke_refresh();
        assert!(
            run_until(&app, Duration::from_secs(10), |a| {
                let s = a.global::<crate::InstalledState>();
                let rows = s.get_rows();
                rows.row_count() == 1
                    && s.get_update_count() == 1
                    && rows.row_data(0).is_some_and(|row| {
                        row.pill.as_str() == "Update available"
                            && row.update
                            && row.update_label.as_str() == "Update to 1.0.0"
                    })
            }),
            "a newer registry snapshot shows Update available"
        );
        assert!(ElementHandle::find_by_accessible_label(&app, "Check for updates").count() > 0);
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Refresh").count(),
            0
        );
        click(&app, "Update all (1)");
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            let s = a.global::<crate::InstalledState>();
            !s.get_busy()
                && s.get_update_count() == 0
                && s.get_banner_text().as_str() == "Updated 1 mod."
        }));
        let updated_sc = shiv_core::sidecar::read(&paths.addons, "src-my_2dcommunity-example")
            .expect("sidecar")
            .expect("present");
        assert_eq!(updated_sc.version.as_deref(), Some("revision-2"));

        // The store remembers the source; re-loading it finds the same one.
        let reloaded = Registry::load(&GamePaths::from_root(game_root)).expect("registry");
        assert_eq!(reloaded.sources().len(), 1);
        assert_eq!(reloaded.sources()[0].source_id, "my-community");
        assert_eq!(
            reloaded.sources()[0].descriptor_url,
            format!("{url}/d.json")
        );
        assert!(!reloaded.sources()[0].predates_origins());
        assert!(paths.addons.join("pak01_dir.vpk").is_file());

        // Built-in GameBanana toggle and docs links on Settings -> Sources (#68).
        app.set_screen(Screen::Settings);
        app.global::<SettingsState>().set_tab(1);
        app.global::<SourcesState>().invoke_refresh();
        let docs_links = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let docs_sink = docs_links.clone();
        sources::set_opener(move |u| {
            docs_sink.lock().expect("lock").push(u.to_owned());
            Ok(())
        });
        click(&app, "Mod sources guide");
        click(&app, "Developer docs");
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            docs_links.lock().expect("lock").len() == 2
        }));

        let gb_switch = ElementHandle::find_by_accessible_label(&app, "GameBanana")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch))
            .expect("GameBanana switch");
        gb_switch.invoke_accessible_default_action();
        assert!(!app.global::<SourcesState>().get_gamebanana_enabled());
        assert!(run_until(&app, Duration::from_secs(5), |_| {
            !source_filter::load_gamebanana_enabled()
        }));
        assert!(
            run_until(&app, Duration::from_secs(5), move |a| ids(a)
                == ["src-my_2dcommunity-example"]),
            "{:?}",
            ids(&app)
        );
        let disabled_sources: Vec<String> = app
            .global::<BrowseState>()
            .get_sources()
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            disabled_sources,
            ["All sources (1)", "Example Community (1)"]
        );
        let local = app.global::<crate::LocalInstallState>();
        app.global::<crate::InstalledState>().invoke_install_file();
        local.set_path("https://gamebanana.com/mods/123".into());
        local.invoke_install();
        assert!(
            local.get_error_text().contains("GameBanana is disabled"),
            "{}",
            local.get_error_text()
        );
        local.invoke_cancel();

        gb_switch.invoke_accessible_default_action();
        assert!(run_until(&app, Duration::from_secs(10), move |a| {
            ids(a).len() == 2
        }));

        let custom_switch = ElementHandle::find_by_accessible_label(&app, "Example Community")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch))
            .expect("Example Community switch");
        custom_switch.invoke_accessible_default_action();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<SourcesState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|row| !row.enabled && row.detail.as_str() == "Disabled")
        }));
        let check_off = paths.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            Registry::load(&check_off)
                .ok()
                .and_then(|r| r.sources().first().map(|s| !s.enabled))
                == Some(true)
        }));
        assert!(
            run_until(&app, Duration::from_secs(5), move |a| ids(a) == ["catalog"]),
            "{:?}",
            ids(&app)
        );
        let custom_disabled_sources: Vec<String> = app
            .global::<BrowseState>()
            .get_sources()
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            custom_disabled_sources,
            ["All sources (1)", "GameBanana (1)"]
        );

        let custom_switch = ElementHandle::find_by_accessible_label(&app, "Example Community")
            .find(|e| e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::Switch))
            .expect("Example Community switch");
        custom_switch.invoke_accessible_default_action();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<SourcesState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|row| row.enabled && row.detail.as_str() != "Disabled")
        }));
        let check_on = paths.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            Registry::load(&check_on)
                .ok()
                .and_then(|r| r.sources().first().map(|s| s.enabled))
                == Some(true)
        }));
        assert!(run_until(&app, Duration::from_secs(10), move |a| {
            ids(a).len() == 2
        }));
        let custom_reenabled_sources: Vec<String> = app
            .global::<BrowseState>()
            .get_sources()
            .iter()
            .map(|l| l.to_string())
            .collect();
        assert_eq!(
            custom_reenabled_sources,
            ["All sources (2)", "GameBanana (1)", "Example Community (1)"]
        );
        source_filter::set_dir_for_test(None);
    }

    /// Kai's "nur Quickbuy" (t325u): a source whose catalog lists mods
    /// Shiv cannot install must still show them, each with its reason, and
    /// say on its Sources card how many mods it lists, so neither a refused
    /// entry nor an outdated saved descriptor goes unnoticed. A changed
    /// snapshot shows on refresh.
    fn registry_blocked_flow() {
        use slint::Model;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let descriptor = r#"{"format":"dmm-source","protocolVersion":"1.0",
           "sourceId":"luxus","name":"luxus Deadlock mods","gameId":"deadlock",
           "catalog":{"kind":"static","indexUrl":"./catalog.json"},
           "networkOrigins":{"api":["ORIGIN"],"downloads":["ORIGIN"],"media":["ORIGIN"]}}"#;
        let catalog = r#"{"snapshotId":"SNAP","items":[
           {"id":"quickbuy","title":"Improved Quickbuy","availability":"available","detailUrl":"./mods/quickbuy.json"},
           {"id":"commend","title":"Commend","availability":"unavailable","detailUrl":"./mods/commend.json"},
           {"id":"links","title":"Profile Links","availability":"available","detailUrl":"./mods/links.json"}
           EXTRA]}"#;
        let detail = |id: &str, title: &str, availability: &str| {
            format!(
                r#"{{"id":"{id}","title":"{title}","availability":"{availability}",
                "release":{{"id":"r1","contentRevision":"rev-{id}","version":"1.0.0",
                "artifacts":[{{"id":"a","filename":"{id}.vpk","format":"vpk",
                "download":{{"url":"../files/{id}.vpk"}}}}],
                "installation":{{"mode":"manual"}}}}}}"#
            )
        };
        let (quickbuy, commend, outlines) = (
            detail("quickbuy", "Improved Quickbuy", "available"),
            detail("commend", "Commend", "unavailable"),
            detail("outlines", "Thicker Outlines", "available"),
        );
        let next = Arc::new(AtomicBool::new(false));
        let next_in = next.clone();
        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub server");
        let url = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let origin = url.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let later = next_in.load(Ordering::SeqCst);
                let (body, status) = match req.url() {
                    "/d.json" => (descriptor.replace("ORIGIN", &origin), 200),
                    "/catalog.json" if later => (
                        catalog.replace("SNAP", "s5").replace(
                            "EXTRA",
                            r#",{"id":"outlines","title":"Thicker Outlines","availability":"available","detailUrl":"./mods/outlines.json"}"#,
                        ),
                        200,
                    ),
                    "/catalog.json" => (catalog.replace("SNAP", "s4").replace("EXTRA", ""), 200),
                    "/mods/quickbuy.json" => (quickbuy.clone(), 200),
                    "/mods/commend.json" => (commend.clone(), 200),
                    "/mods/outlines.json" => (outlines.clone(), 200),
                    "/v2/mods" => ("[]".to_owned(), 200),
                    // Profile Links' detail is missing: the entry is refused.
                    _ => (String::new(), 404),
                };
                let _ =
                    req.respond(tiny_http::Response::from_string(body).with_status_code(status));
            }
        });

        let root = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(root.path().join("Deadlock"));
        std::fs::create_dir_all(&paths.addons).expect("addons");
        // Saved by an older Shiv: no origins recorded.
        std::fs::write(
            paths.root.join("shiv-sources.json"),
            format!(
                r#"[{{"descriptor_url":"{url}/d.json","origin":"{url}","source_id":"luxus","name":"luxus Deadlock mods"}}]"#
            ),
        )
        .expect("legacy list");
        source_filter::set_dir_for_test(Some(root.path().join("settings")));
        let app = App::new().expect("app");
        let located = paths.clone();
        let locate: browse::Locate = Arc::new(move || Ok(located.clone()));
        browse::attach_with(&app, &url, &locate);
        sources::attach_with(&app, locate);
        app.show().expect("show");
        sources::load();

        let row = |a: &App, id: &str| {
            let mods = a.global::<BrowseState>().get_mods();
            (0..mods.row_count())
                .filter_map(|i| mods.row_data(i))
                .find(|r| r.id.as_str() == id)
        };
        assert!(
            run_until(&app, Duration::from_secs(10), move |a| {
                ["quickbuy", "commend", "links"]
                    .iter()
                    .all(|id| row(a, &format!("src-luxus-{id}")).is_some())
            }),
            "every listed mod is a Browse row"
        );
        let quickbuy = row(&app, "src-luxus-quickbuy").expect("quickbuy");
        assert_eq!(quickbuy.state, InstallState::Idle);
        let commend = row(&app, "src-luxus-commend").expect("commend");
        assert_eq!(commend.state, InstallState::Unavailable);
        assert_eq!(commend.stats.as_str(), "Not available yet");
        let links = row(&app, "src-luxus-links").expect("links");
        assert_eq!(links.name.as_str(), "Profile Links");
        assert_eq!(links.state, InstallState::Unavailable);
        assert!(links.stats.starts_with("Refused: "), "{}", links.stats);

        let sources = app.global::<crate::SourcesState>();
        assert!(
            sources.get_banner_text().contains("Profile Links ("),
            "the refusal is in the banner: {}",
            sources.get_banner_text()
        );
        let card = sources.get_rows().row_data(0).expect("the card");
        assert_eq!(
            card.detail.as_str(),
            "3 mods \u{b7} 2 cannot be installed \u{b7} saved by an older Shiv: add its descriptor again to review it"
        );

        // The registry publishes a new snapshot; Refresh shows it.
        next.store(true, Ordering::SeqCst);
        sources.invoke_refresh();
        assert!(
            run_until(&app, Duration::from_secs(10), move |a| row(
                a,
                "src-luxus-outlines"
            )
            .is_some_and(|r| r.state == InstallState::Idle)),
            "the new snapshot's mod appears"
        );
        source_filter::set_dir_for_test(None);
    }

    fn installed_screen() {
        use shiv_core::game::{GameError, GamePaths};
        use shiv_core::sidecar::{self, Sidecar};
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let root = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(root.path().to_path_buf());
        let addons = paths.addons.clone();
        std::fs::create_dir_all(&addons).expect("addons");
        for f in ["pak01_dir.vpk", "pak01_000.vpk", "custom.vpk"] {
            std::fs::write(addons.join(f), b"x").expect("vpk");
        }
        sidecar::write(
            &addons,
            &Sidecar {
                mod_id: "m1".into(),
                name: "Test Mod".into(),
                version: Some("1.0".into()),
                version_label: None,
                thumbnail_url: None,
                vpks: vec!["pak01_dir.vpk".into()],
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
            },
        )
        .expect("sidecar");
        let exists = |n: &str| addons.join(n).exists();
        let running = Arc::new(AtomicBool::new(false));
        let located = paths.clone();
        let flag = running.clone();
        // While set, `locate` (and so every refresh) blocks on its worker thread.
        let gate = Arc::new(AtomicBool::new(false));
        let gate_in = gate.clone();
        // When set, the next game-running check panics on its worker.
        let boom = Arc::new(AtomicBool::new(false));
        let boom_in = boom.clone();
        // While set, an action's worker waits (refreshes do not).
        let hold = Arc::new(AtomicBool::new(false));
        let hold_in = hold.clone();
        let deps = installed::Deps {
            locate: Arc::new(move || {
                while gate_in.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(located.clone())
            }),
            running: Arc::new(move || {
                assert!(!boom_in.swap(false, Ordering::Relaxed), "test worker panic");
                while hold_in.load(Ordering::Relaxed)
                    && std::thread::current().name() == Some("shiv-installed-action")
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                flag.load(Ordering::Relaxed)
            }),
            download: Arc::new(|_, _| Err("no network in tests".into())),
            pack: Arc::new(pack_store::PackStore::baked()),
        };
        let app = App::new().expect("app");
        let cache = Arc::new(thumbs::Cache::with_fetcher(1 << 20, |_| None));
        installed::attach_with(&app, cache.clone(), deps);
        app.show().expect("show");
        let state = app.global::<InstalledState>();
        let enabled = |a: &App, i: usize| {
            a.global::<InstalledState>()
                .get_rows()
                .row_data(i)
                .map(|r| r.enabled)
        };

        // Showing the screen loads the list.
        app.set_screen(Screen::Installed);
        let ready = |a: &App| a.global::<InstalledState>().get_load_state() == LoadState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), ready));
        let rows = state.get_rows();
        assert_eq!(rows.row_count(), 2);
        let (r0, r1) = (rows.row_data(0).unwrap(), rows.row_data(1).unwrap());
        assert_eq!(
            (r0.name.as_str(), r0.managed, r0.enabled),
            ("Test Mod", true, true)
        );
        assert_eq!(r0.source_label.as_str(), "GameBanana");
        assert_eq!(r0.source_kind, crate::SourceKind::Gamebanana);
        assert_eq!((r1.name.as_str(), r1.managed), ("custom.vpk", false));
        assert_eq!(r1.source_label.as_str(), "Manual");
        assert_eq!(r1.source_kind, crate::SourceKind::Manual);
        assert!(r1.tag.starts_with("Not installed by Shiv"), "{}", r1.tag);
        assert!(!state.get_game_running());

        // Toggle off: dir and chunk gain `.disabled`, the pak number is untouched.
        state.invoke_toggle("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<InstalledState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|r| !r.enabled)
                && !a.global::<InstalledState>().get_busy()
        }));
        assert!(exists("pak01_dir.vpk.disabled") && exists("pak01_000.vpk.disabled"));
        assert!(!exists("pak01_dir.vpk") && !exists("pak01_000.vpk"));
        assert_eq!(
            state.get_rows().row_data(0).unwrap().name.as_str(),
            "Test Mod"
        );
        state.invoke_toggle("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<InstalledState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|r| r.enabled)
                && !a.global::<InstalledState>().get_busy()
        }));
        assert!(exists("pak01_dir.vpk") && exists("pak01_000.vpk"));
        assert!(!exists("pak01_dir.vpk.disabled"));

        // A second toggle while the follow-up refresh is pending is dropped, so
        // it cannot act on stale state; the disk matches the one accepted action.
        gate.store(true, Ordering::Relaxed);
        state.invoke_toggle("m1".into());
        assert!(state.get_busy());
        state.invoke_toggle("m1".into()); // ignored: busy
        run_until(&app, Duration::from_millis(500), |_| false);
        assert!(exists("pak01_dir.vpk.disabled"), "first toggle ran");
        assert!(state.get_busy(), "still busy while the refresh is pending");
        state.invoke_toggle("m1".into()); // acted-on but refresh pending: still ignored
        run_until(&app, Duration::from_millis(300), |_| false);
        assert!(exists("pak01_dir.vpk.disabled") && !exists("pak01_dir.vpk"));
        gate.store(false, Ordering::Relaxed);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_rows().row_data(0).is_some_and(|r| !r.enabled)
        }));
        state.invoke_toggle("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_rows().row_data(0).is_some_and(|r| r.enabled)
        }));
        assert!(exists("pak01_dir.vpk"));

        // A worker that panics mid-action: busy clears, an error shows, and
        // nothing was changed.
        boom.store(true, Ordering::Relaxed);
        state.invoke_toggle("m1".into());
        assert!(state.get_busy());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text() != ""
        }));
        assert!(
            state.get_banner_text().contains("internal error")
                && state.get_banner_text().contains("test worker panic"),
            "{}",
            state.get_banner_text()
        );
        assert!(exists("pak01_dir.vpk"));
        assert_eq!(enabled(&app, 0), Some(true));
        click(&app, "Dismiss");

        // A Refresh that finishes while an action still runs does not clear
        // busy: a second toggle cannot start beside the first.
        hold.store(true, Ordering::Relaxed);
        state.invoke_toggle("m1".into());
        assert!(state.get_busy());
        state.invoke_refresh();
        run_until(&app, Duration::from_millis(500), |_| false);
        assert!(state.get_busy(), "the action is still running");
        state.invoke_toggle("m1".into()); // ignored: an action runs
        hold.store(false, Ordering::Relaxed);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_rows().row_data(0).is_some_and(|r| !r.enabled)
        }));
        run_until(&app, Duration::from_millis(300), |_| false);
        assert!(exists("pak01_dir.vpk.disabled") && !exists("pak01_dir.vpk"));
        state.invoke_toggle("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_rows().row_data(0).is_some_and(|r| r.enabled)
        }));

        // Game running: refresh picks it up; actions are refused with an explanation.
        running.store(true, Ordering::Relaxed);
        state.invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<InstalledState>()
            .get_game_running()));
        assert!(!state.get_busy());
        // The worker re-checks the game: the toggle is refused...
        state.invoke_toggle("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text() != ""
        }));
        assert!(state.get_banner_text().starts_with("Could not disable"));
        click(&app, "Dismiss");
        // ...and so is the uninstall, through the GameRunning mapping.
        state.invoke_uninstall("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text() != ""
        }));
        assert!(state.get_banner_text().starts_with("Could not uninstall"));
        assert!(state.get_banner_text().contains("Deadlock is running"));
        assert!(exists("pak01_dir.vpk") && addons.join(".shiv/m1.json").exists());
        assert_eq!(enabled(&app, 0), Some(true));
        click(&app, "Dismiss");
        assert_eq!(state.get_banner_text(), "");

        // Game closed again: a stale "running" state clears on refresh.
        running.store(false, Ordering::Relaxed);
        state.invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(20), |a| !a
            .global::<InstalledState>()
            .get_game_running()));

        // Uninstall removes the VPKs, chunks and the sidecar; hand-added VPKs go too.
        state.invoke_uninstall("m1".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<InstalledState>()
            .get_rows()
            .row_count()
            == 1));
        assert!(!exists("pak01_dir.vpk") && !exists("pak01_000.vpk"));
        assert!(!addons.join(".shiv/m1.json").exists());
        assert!(exists("custom.vpk"));
        state.invoke_uninstall("custom.vpk".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<InstalledState>()
            .get_rows()
            .row_count()
            == 0));
        assert!(!exists("custom.vpk"));
        assert_eq!(state.get_load_state(), LoadState::Ready);
        assert_eq!(state.get_banner_text(), "");

        // Adopt a hand-added pak: only a sidecar is written, the file stays.
        std::fs::write(addons.join("pak55_dir.vpk"), b"hits").expect("vpk");
        state.invoke_refresh();
        let rows_are = |n: usize| {
            move |a: &App| {
                let s = a.global::<InstalledState>();
                s.get_rows().row_count() == n && !s.get_busy()
            }
        };
        assert!(run_until(&app, Duration::from_secs(20), rows_are(1)));
        state.invoke_edit("pak55_dir.vpk".into());
        let edit = app.global::<crate::ModEditState>();
        assert!(edit.get_open() && edit.get_adopt());
        edit.set_name("Hitsound".into());
        edit.set_notes("jcStani".into());
        edit.invoke_save();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy()
                && s.get_rows()
                    .row_data(0)
                    .is_some_and(|r| r.managed && r.local && r.name == "Hitsound")
        }));
        assert!(!edit.get_open());
        let r = state.get_rows().row_data(0).expect("row");
        assert_eq!(r.tag.as_str(), "jcStani");
        assert_eq!(
            std::fs::read(addons.join("pak55_dir.vpk")).expect("read"),
            b"hits"
        );

        // Dropping a file while LocalInstallDialog is empty populates it directly.
        state.invoke_install_file();
        let local = app.global::<crate::LocalInstallState>();
        assert!(local.get_open() && local.get_path().is_empty());
        let src = root.path().join("outline.vpk");
        std::fs::write(&src, b"\x34\x12\xaa\x55\x02\x00\x00\x00x").expect("src");
        installed::file_dropped(src.clone());
        assert_eq!(local.get_path().as_str(), src.to_string_lossy());
        assert_eq!(local.get_name(), "outline");
        assert!(
            !state.get_banner_text().contains("queued"),
            "{}",
            state.get_banner_text()
        );
        local.invoke_install();
        assert!(run_until(&app, Duration::from_secs(20), rows_are(2)));
        assert!(!local.get_open(), "{}", local.get_error_text());
        assert!(
            state.get_banner_text().contains("pak01_dir.vpk"),
            "{}",
            state.get_banner_text()
        );
        assert!(src.exists() && exists("pak01_dir.vpk"));

        // Rename it.
        let id = state.get_rows().row_data(0).expect("row").id;
        assert_eq!(state.get_rows().row_data(0).expect("row").name, "outline");
        state.invoke_edit(id.clone());
        assert!(edit.get_open() && !edit.get_adopt());
        assert_eq!(edit.get_name(), "outline");
        edit.set_name("Outlines".into());
        edit.invoke_save();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy()
                && s.get_rows()
                    .row_data(0)
                    .is_some_and(|r| r.name == "Outlines")
        }));

        // Update from file on the row: dropping a replacement file populates the
        // open dialog instead of queuing, percent-encoded file:// URIs resolve,
        // and calling replace while refreshing shows an error instead of a no-op.
        let old_bytes = std::fs::read(addons.join("pak01_dir.vpk")).expect("read");
        let v2 = root.path().join("outline v2.vpk");
        std::fs::write(&v2, b"\x34\x12\xaa\x55\x02\x00\x00\x00v2").expect("v2");
        state.invoke_update_file(id.clone());
        let update = app.global::<crate::UpdateFileState>();
        assert!(update.get_open() && !update.get_dropped());
        assert_eq!(update.get_target_name(), "Outlines");
        installed::file_dropped(v2.clone());
        assert_eq!(update.get_path().as_str(), v2.to_string_lossy());
        assert!(
            !state.get_banner_text().contains("queued"),
            "{}",
            state.get_banner_text()
        );
        gate.store(true, Ordering::Relaxed);
        state.invoke_refresh();
        assert!(state.get_busy());
        update.invoke_replace();
        assert!(
            update.get_error_text().contains("Wait"),
            "{}",
            update.get_error_text()
        );
        gate.store(false, Ordering::Relaxed);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            !a.global::<InstalledState>().get_busy()
        }));
        let uri_v2 = format!("file://{}", v2.display().to_string().replace(' ', "%20"));
        update.set_path(uri_v2.into());
        update.invoke_replace();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text().contains("Updated Outlines")
        }));
        assert!(!update.get_open(), "{}", update.get_error_text());
        assert_eq!(
            std::fs::read(addons.join("pak01_dir.vpk")).expect("read"),
            std::fs::read(&v2).expect("read")
        );
        let backups: Vec<_> = std::fs::read_dir(addons.join(".shiv/backup"))
            .expect("backup dir")
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read(backups[0].path().join("pak01_dir.vpk")).expect("backup"),
            old_bytes
        );
        let r = state.get_rows().row_data(0).expect("row");
        assert_eq!((r.name.as_str(), r.id.as_str()), ("Outlines", id.as_str()));

        // Dragging over the window shows the overlay; dropping hides it.
        installed::drop_hover(true);
        assert!(app.global::<crate::DropState>().get_hover());
        installed::drop_hover(false);
        assert!(!app.global::<crate::DropState>().get_hover());

        // Dropping a newer copy of the same file offers to replace the mod.
        let newer_dir = root.path().join("Downloads");
        std::fs::create_dir_all(&newer_dir).expect("dir");
        let v3 = newer_dir.join("outline_v2.vpk");
        std::fs::write(&v3, b"\x34\x12\xaa\x55\x02\x00\x00\x00v3").expect("v3");
        app.set_screen(Screen::Browse);
        installed::file_dropped(v3.clone());
        assert_eq!(
            app.get_screen(),
            Screen::Installed,
            "a drop shows the Installed screen"
        );
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::UpdateFileState>().get_open()
        }));
        assert!(update.get_dropped());
        assert_eq!(update.get_target_name(), "Outlines");
        assert!(update.get_reason_text().contains("same file name"));
        assert_eq!(update.get_path().as_str(), v3.to_string_lossy());
        // "Install as new mod" hands it to the install dialog instead.
        update.invoke_install_new();
        assert!(!update.get_open() && local.get_open());
        assert_eq!(local.get_path().as_str(), v3.to_string_lossy());
        assert_eq!(local.get_name(), "outline_v2");
        local.invoke_cancel();
        assert!(!local.get_open());

        // A file matching nothing goes straight to the install dialog.
        let other = newer_dir.join("Totally Different.vpk");
        std::fs::write(&other, b"\x34\x12\xaa\x55\x02\x00\x00\x00zz").expect("other");
        installed::file_dropped(other.clone());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::LocalInstallState>().get_open()
                && !a.global::<InstalledState>().get_busy()
        }));
        assert!(!update.get_open());
        assert_eq!(local.get_name(), "Totally Different");
        // Files dropped while a dialog is open are queued behind it, not
        // refused.
        let extra = newer_dir.join("Extra.vpk");
        std::fs::write(&extra, b"\x34\x12\xaa\x55\x02\x00\x00\x00ex").expect("extra");
        installed::files_dropped(vec![other.clone(), extra.clone()]);
        assert!(
            state.get_banner_text().contains("2 files queued"),
            "{}",
            state.get_banner_text()
        );
        local.invoke_cancel();
        // Cancelling stops the batch: the queued files are not processed.
        run_until(&app, Duration::from_millis(300), |_| false);
        assert!(!local.get_open() && !update.get_open());
        assert!(
            state.get_banner_text().contains("Stopped"),
            "{}",
            state.get_banner_text()
        );
        assert_eq!(
            state.get_rows().row_count(),
            2,
            "nothing extra installed from a stopped batch"
        );
        assert_eq!(
            std::fs::read(addons.join("pak01_dir.vpk")).expect("read"),
            std::fs::read(&v2).expect("read"),
            "nothing replaced without confirming"
        );

        // A batch processes one file at a time: the first installs as a new
        // mod, the second (a newer copy of Outlines) offers to replace it.
        let another = newer_dir.join("Another.vpk");
        std::fs::write(&another, b"\x34\x12\xaa\x55\x02\x00\x00\x00an").expect("another");
        installed::files_dropped(vec![another.clone(), v3.clone()]);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::LocalInstallState>().get_open()
                && !a.global::<InstalledState>().get_busy()
        }));
        assert_eq!(local.get_name(), "Another");
        local.invoke_install();
        // Once the dialog closes, the queue steps to the second file.
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<crate::UpdateFileState>().get_open()
        }));
        assert!(update.get_dropped());
        assert_eq!(update.get_target_name(), "Outlines");
        update.invoke_replace();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            let s = a.global::<InstalledState>();
            !s.get_busy() && s.get_banner_text().contains("Updated Outlines")
        }));
        assert!(!update.get_open() && !local.get_open());
        assert_eq!(state.get_rows().row_count(), 3);
        assert_eq!(
            std::fs::read(addons.join("pak01_dir.vpk")).expect("read"),
            std::fs::read(&v3).expect("read"),
            "the queued file replaced the mod it matched"
        );
        // Remove the mod the batch added so the checks below start clean.
        let another_id = (0..state.get_rows().row_count())
            .find_map(|i| {
                state
                    .get_rows()
                    .row_data(i)
                    .filter(|r| r.name.as_str() == "Another")
                    .map(|r| r.id.clone())
            })
            .expect("row");
        state.invoke_uninstall(another_id);
        assert!(run_until(&app, Duration::from_secs(20), rows_are(2)));

        // Edit which pak number the mod sits at; others move out of the way.
        state.invoke_edit(id.clone());
        assert!(edit.get_open() && !edit.get_adopt());
        assert_eq!(edit.get_pak_text(), "01");
        assert!(edit.get_has_pak());
        edit.set_pak_text(" pak40 ".into());
        edit.invoke_save();
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            !a.global::<InstalledState>().get_busy()
                && !a.global::<crate::ModEditState>().get_open()
        }));
        assert!(exists("pak40_dir.vpk"));
        assert!(!exists("pak01_dir.vpk"));
        // The Hitsound pak (55, at or above 40) shifted up by one.
        assert!(exists("pak56_dir.vpk"));
        assert!(!exists("pak55_dir.vpk"));
        let r = state.get_rows().row_data(0).expect("row");
        assert_eq!(r.id.as_str(), id.as_str());
        assert_eq!(r.source_label.as_str(), "Manual");
        assert!(
            !r.detail.contains("pak40") && r.about.contains("pak40"),
            "{} / {}",
            r.detail,
            r.about
        );
        assert_eq!(
            std::fs::read(addons.join("pak40_dir.vpk")).expect("read"),
            std::fs::read(&v3).expect("read"),
            "the file moved, its content and name stayed"
        );

        // An out-of-range number is refused without touching anything.
        state.invoke_edit(id.clone());
        assert_eq!(edit.get_pak_text(), "40");
        edit.set_pak_text("120".into());
        edit.invoke_save();
        assert!(edit.get_open() && edit.get_error_text().contains("01 to 99"));
        edit.invoke_cancel();
        assert!(!edit.get_open());
        assert!(exists("pak40_dir.vpk") && exists("pak56_dir.vpk"));

        // Install from a link: a stub server serves the file, progress shows
        // on the Downloads screen, and the result installs like a local file.
        let link_server = tiny_http::Server::http("127.0.0.1:0").expect("stub server");
        let link_url = format!("http://{}", link_server.server_addr().to_ip().expect("ip"));
        {
            let fast = b"\x34\x12\xaa\x55\x02\x00\x00\x00link".to_vec();
            let slow = b"\x34\x12\xaa\x55\x02\x00\x00\x00slow".to_vec();
            std::thread::spawn(move || {
                for req in link_server.incoming_requests() {
                    let resp = match req.url() {
                        "/dl/Haze%20Skin.vpk" => tiny_http::Response::from_data(fast.clone()),
                        "/dl/Slow%20Mod.vpk" => {
                            std::thread::sleep(Duration::from_millis(400));
                            tiny_http::Response::from_data(slow.clone())
                        }
                        _ => tiny_http::Response::from_string("not found").with_status_code(404),
                    };
                    let _ = req.respond(resp);
                }
            });
        }
        downloads::attach(&app);
        let dl_state = app.global::<crate::DownloadsState>();
        let before = state.get_rows().row_count();

        state.invoke_install_file();
        assert!(local.get_open());
        local.set_path(format!("{link_url}/dl/Haze%20Skin.vpk").into());
        local.set_name("".into());
        local.invoke_install();
        assert!(!local.get_open());
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<InstalledState>().get_rows().row_count() == before + 1
                && !a.global::<InstalledState>().get_busy()
        }));
        assert!(
            state.get_banner_text().starts_with("Installed "),
            "{}",
            state.get_banner_text()
        );
        // The decoded link name became the mod name and its recorded source.
        let r = state.get_rows().row_data(0).expect("row");
        assert_eq!(r.name.as_str(), "Haze Skin");
        assert!(r.local && r.managed);
        assert!(exists("pak01_dir.vpk"));
        let sc = shiv_core::sidecar::read(&addons, &r.id)
            .expect("sidecar")
            .expect("present");
        assert_eq!(sc.name, "Haze Skin");
        assert_eq!(sc.source.as_deref(), Some("Haze Skin.vpk"));
        // The Downloads screen holds the finished row, named like the mod.
        assert_eq!(dl_state.get_rows().row_count(), 1);
        let tr = dl_state.get_rows().row_data(0).expect("row");
        assert_eq!(
            (tr.name.as_str(), tr.phase),
            ("Haze Skin", DownloadPhase::Done)
        );

        // A slow link can be cancelled from the Downloads screen...
        state.invoke_install_file();
        local.set_path(format!("{link_url}/dl/Slow%20Mod.vpk").into());
        local.invoke_install();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|r| r.phase == DownloadPhase::Downloading)
        }));
        let slow_id = dl_state.get_rows().row_data(0).expect("row").id;
        dl_state.invoke_cancel(slow_id.clone());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|r| r.phase == DownloadPhase::Cancelled)
        }));
        assert_eq!(
            state.get_rows().row_count(),
            before + 1,
            "nothing installed from a cancelled download"
        );
        // ...and retried into the same row, once the download responds again.
        // The retry only starts once the cancelled worker has answered;
        // while it winds down the row refuses it, so one link can never
        // install twice. The stub delay is 400 ms per request.
        run_until(&app, Duration::from_millis(700), |_| false);
        dl_state.invoke_retry(slow_id);
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            let dl = a.global::<crate::DownloadsState>();
            dl.get_rows()
                .row_data(0)
                .is_some_and(|r| r.phase == DownloadPhase::Done)
                && a.global::<InstalledState>().get_rows().row_count() == before + 2
        }));
        // The rows are pak-ordered, so the retried mod sits after Haze Skin.
        let slow_installed = (0..state.get_rows().row_count()).any(|i| {
            state
                .get_rows()
                .row_data(i)
                .is_some_and(|r| r.name.as_str() == "Slow Mod")
        });
        assert!(slow_installed, "the retried download installed");

        // Clean up the link-installed mods so the checks below start clean.
        for _ in 0..2 {
            let rid = state.get_rows().row_data(0).expect("row").id;
            state.invoke_uninstall(rid);
            let left = state.get_rows().row_count() - 1;
            assert!(run_until(&app, Duration::from_secs(20), rows_are(left)));
        }

        // Cancelling while the install phase is stuck on the install lock,
        // then retrying: the retry waits for the cancelled worker's answer,
        // so one link can never install twice.
        let rows_before = state.get_rows().row_count();
        let guard = shiv_core::install::InstallGuard::acquire(&addons).expect("install lock");
        state.invoke_install_file();
        local.set_path(format!("{link_url}/dl/Haze%20Skin.vpk").into());
        local.invoke_install();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<crate::DownloadsState>()
                .get_rows()
                .row_data(0)
                .is_some_and(|r| r.phase == DownloadPhase::Installing)
        }));
        let stall_id = dl_state.get_rows().row_data(0).expect("row").id;
        dl_state.invoke_cancel(stall_id.clone());
        // The worker cannot answer while it waits on the lock, so the row
        // refuses a retry instead of running a second install beside it.
        dl_state.invoke_retry(stall_id.clone());
        run_until(&app, Duration::from_millis(300), |_| false);
        assert_eq!(
            dl_state.get_rows().row_data(0).expect("row").phase,
            DownloadPhase::Cancelled,
            "retry refused while the worker winds down"
        );
        assert_eq!(
            state.get_rows().row_count(),
            rows_before,
            "nothing installed from the refused retry"
        );
        // Freed, the worker answers its cancel; only then does a retry run.
        drop(guard);
        run_until(&app, Duration::from_millis(500), |_| false);
        dl_state.invoke_retry(stall_id);
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<InstalledState>().get_rows().row_count() == rows_before + 1
                && !a.global::<InstalledState>().get_busy()
        }));
        assert_eq!(
            dl_state.get_rows().row_data(0).expect("row").phase,
            DownloadPhase::Done
        );
        // One mod came in, not two.
        assert_eq!(state.get_rows().row_count(), rows_before + 1);
        let rid = state.get_rows().row_data(0).expect("row").id;
        state.invoke_uninstall(rid);
        assert!(run_until(
            &app,
            Duration::from_secs(20),
            rows_are(rows_before)
        ));

        // Clean up for the error-state checks below: whatever ids the
        // imports gave the mods, uninstall what the rows say is left.
        for _ in 0..state.get_rows().row_count() {
            let rid = state.get_rows().row_data(0).expect("row").id;
            state.invoke_uninstall(rid);
            let left = state.get_rows().row_count() - 1;
            assert!(run_until(&app, Duration::from_secs(20), rows_are(left)));
        }
        state.set_banner_text("".into());

        // Error states: game not found, addons folder unreadable; Retry recovers.
        let broken = Arc::new(AtomicBool::new(true));
        let missing = Arc::new(AtomicBool::new(true));
        let (b, m, p) = (broken.clone(), missing.clone(), paths.clone());
        let bad_root = tempfile::tempdir().expect("tempdir");
        let file_as_addons = GamePaths::from_root(bad_root.path().to_path_buf());
        std::fs::create_dir_all(file_as_addons.addons.parent().expect("parent")).expect("dirs");
        std::fs::write(&file_as_addons.addons, b"not a dir").expect("file");
        let app2 = App::new().expect("app");
        installed::attach_with(
            &app2,
            cache,
            installed::Deps {
                locate: Arc::new(move || {
                    if m.load(Ordering::Relaxed) {
                        Err(GameError::NotFound)
                    } else if b.load(Ordering::Relaxed) {
                        Ok(file_as_addons.clone())
                    } else {
                        Ok(p.clone())
                    }
                }),
                running: Arc::new(|| false),
                download: Arc::new(|_, _| Err("no network in tests".into())),
                pack: Arc::new(pack_store::PackStore::baked()),
            },
        );
        app2.show().expect("show");
        let s2 = app2.global::<InstalledState>();
        let failed = |a: &App| a.global::<InstalledState>().get_load_state() == LoadState::Failed;
        app2.set_screen(Screen::Installed);
        assert!(run_until(&app2, Duration::from_secs(20), failed));
        assert!(
            s2.get_error_text().contains("not found"),
            "{}",
            s2.get_error_text()
        );
        missing.store(false, Ordering::Relaxed);
        click(&app2, "Retry");
        assert!(run_until(&app2, Duration::from_secs(20), move |a| {
            a.global::<InstalledState>()
                .get_error_text()
                .contains("addons folder")
        }));
        assert_eq!(s2.get_load_state(), LoadState::Failed);
        broken.store(false, Ordering::Relaxed);
        click(&app2, "Retry");
        assert!(run_until(&app2, Duration::from_secs(20), |a| a
            .global::<InstalledState>()
            .get_load_state()
            == LoadState::Ready));
    }

    /// A 64x36 PNG: a white square on black, so a blurred copy differs from it.
    fn stub_png() -> Vec<u8> {
        let img = image::RgbImage::from_fn(64, 36, |x, y| {
            let on = (16..48).contains(&x) && (8..28).contains(&y);
            image::Rgb(if on { [255; 3] } else { [0; 3] })
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    }

    /// Catalog with a mod and an NSFW mod sharing one thumbnail, a mod with
    /// two download files and one with a single file. The download lists of
    /// m1 and m2 and every file URL are 404, so an install can never reach the
    /// real addons folder.
    fn stub_api() -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub server");
        let url = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let catalog = format!(
            r#"[{{"id":"m1","remoteId":"1","name":"Test Mod","downloadable":true,"thumbnailUrl":"{url}/t.png"}},
               {{"id":"m2","remoteId":"2","name":"Spicy Skin","downloadable":true,"isNSFW":true,"thumbnailUrl":"{url}/t.png"}},
               {{"id":"m3","remoteId":"3","name":"Two Files","downloadable":true}},
               {{"id":"m4","remoteId":"4","name":"One File","downloadable":true}}]"#
        );
        let two = format!(
            r#"{{"downloads":[{{"url":"{url}/f/main.zip","name":"Main.zip","size":2500000,"md5Checksum":"x"}},
               {{"url":"{url}/f/alt.zip","name":"Alt colours.zip","size":0}}]}}"#
        );
        let one =
            format!(r#"{{"downloads":[{{"url":"{url}/f/one.zip","name":"One.zip","size":10}}]}}"#);
        let png = stub_png();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let resp = if req.url() == "/v2/mods" {
                    tiny_http::Response::from_string(catalog.clone())
                } else if req.url() == "/v2/mods/3/downloads" {
                    tiny_http::Response::from_string(two.clone())
                } else if req.url() == "/v2/mods/4/downloads" {
                    tiny_http::Response::from_string(one.clone())
                } else if req.url() == "/t.png" {
                    tiny_http::Response::from_data(png.clone())
                } else {
                    tiny_http::Response::from_string("not found").with_status_code(404)
                };
                let _ = req.respond(resp);
            }
        });
        url
    }

    /// A press and release at the middle of `el`, through the window (the
    /// testing backend's mock click needs mock time, which these tests do not use).
    fn pointer_click(app: &App, el: &ElementHandle) {
        let (pos, size) = (el.absolute_position(), el.size());
        pointer_click_at(app, pos.x + size.width / 2.0, pos.y + size.height / 2.0);
    }

    fn pointer_click_at(app: &App, x: f32, y: f32) {
        use slint::platform::{PointerEventButton, WindowEvent};
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        app.window()
            .dispatch_event(WindowEvent::PointerPressed { position, button });
        app.window()
            .dispatch_event(WindowEvent::PointerReleased { position, button });
    }

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb(if (x / 8 + y / 8) % 2 == 0 {
                [250, 240, 230]
            } else {
                [10, 20, 30]
            })
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    }

    /// Catalog for the detail page: a mod with three images (the third is a
    /// 404) and two download files, an NSFW mod with two images, and thirty
    /// fillers so the list scrolls. Every file URL is a 404, so installs never
    /// reach an addons folder.
    fn detail_api() -> String {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("stub server");
        let url = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let mut mods = vec![
            format!(
                r#"{{"id":"m5","remoteId":"5","name":"Gallery Mod","downloadable":true,
                "author":"Ada","modAuthorId":"auth1","category":"Skins","hero":"Haze",
                "metadata":{{"donationLinks":[{{"url":"https://ko-fi.com/ada","platform":"Ko-fi"}}]}},"tags":["Sound"," ","Funny"],
                "likes":56,"downloadCount":1234,"remoteUrl":"https://gamebanana.com/mods/5",
                "remoteAddedAt":"2026-10-01T10:00:00Z","remoteUpdatedAt":"2026-11-05T09:00:00Z",
                "description":"<b>Hello</b> &amp; welcome.<br><br><ul><li>One</li><li>Two</li></ul><script>x()</script><a href=\"https://evil.test\">link</a>",
                "images":["{url}/g1.png","{url}/g2.png","{url}/g3.png"]}}"#
            ),
            format!(
                r#"{{"id":"m6","remoteId":"6","name":"Spicy Gallery","downloadable":true,"isNSFW":true,
                "remoteUrl":"javascript:alert(1)","images":["{url}/g1.png","{url}/g2.png"]}}"#
            ),
        ];
        for i in 1..=30 {
            mods.push(format!(
                r#"{{"id":"f{i}","remoteId":"10{i}","name":"Filler {i:02}","downloadable":true}}"#
            ));
        }
        let catalog = format!("[{}]", mods.join(","));
        let two = format!(
            r#"{{"downloads":[{{"url":"{url}/f/main.zip","name":"Main.zip","size":2500000}},
               {{"url":"{url}/f/alt.zip","name":"Alt.zip","size":0}}]}}"#
        );
        let (g1, g2) = (png_of(1920, 1080), png_of(800, 600));
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let resp = match req.url() {
                    "/v2/mods" => tiny_http::Response::from_string(catalog.clone()),
                    "/v2/mods/5/downloads" => tiny_http::Response::from_string(two.clone()),
                    "/g1.png" => tiny_http::Response::from_data(g1.clone()),
                    "/g2.png" => tiny_http::Response::from_data(g2.clone()),
                    _ => tiny_http::Response::from_string("not found").with_status_code(404),
                };
                let _ = req.respond(resp);
            }
        });
        url
    }

    /// Mod detail page: opened from a row, text from the catalog, gallery
    /// with lazy images, failed image placeholder, NSFW blur following the
    /// switch, install (with the file picker) sharing state with the list,
    /// the link, and Back restoring the list as it was and freeing images.
    fn detail_flow() {
        use browse::test_hooks as hooks;
        use i_slint_backend_testing::AccessibleRole;
        use std::sync::{Arc, Mutex};
        let api = detail_api();
        let app = App::new().expect("app");
        browse::attach(&app, &api);
        app.show().expect("show");
        let state = app.global::<BrowseState>();
        let ready = |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), ready));
        let row_named = |name: &str| {
            ElementHandle::find_by_accessible_label(&app, name)
                .find(|e| {
                    e.accessible_role() == Some(i_slint_backend_testing::AccessibleRole::ListItem)
                })
                .unwrap_or_else(|| panic!("no row {name:?}"))
        };

        // List state before: sorted by name, scrolled down.
        state.set_sort_index(4);
        state.invoke_sort_selected(4);
        let first = |a: &App| {
            a.global::<BrowseState>()
                .get_mods()
                .row_data(0)
                .map(|r| r.name.to_string())
        };
        assert_eq!(first(&app).as_deref(), Some("Filler 01"));
        // Element searches can scroll the list, so the click position is
        // worked out before scrolling: rows are 152 px, the fourth one sits
        // at 456 px, 56 px into the list once it is scrolled by 400 px.
        let list = ElementHandle::find_by_element_id(&app, "BrowsePage::mod-list")
            .next()
            .expect("mod list");
        let top = list.absolute_position();
        state.set_list_scroll(-400.0);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert_eq!(state.get_list_scroll(), -400.0);
        pointer_click_at(&app, top.x + 100.0, top.y + 56.0 + 76.0);
        assert!(state.get_detail_open());
        assert_eq!(hooks::detail_id().as_deref(), Some("f4"));
        assert_eq!(state.get_detail().name.as_str(), "Filler 04");
        assert_eq!(state.get_gallery_count(), 0);
        assert_eq!(state.get_gallery_state(), ImageState::None);
        assert_eq!(state.get_detail().description.as_str(), "");
        assert!(!state.get_detail().has_link);
        click(&app, "Back");
        assert!(!state.get_detail_open());
        assert_eq!(hooks::detail_id(), None);
        assert_eq!(state.get_sort_index(), 4);
        assert_eq!(state.get_list_scroll(), -400.0);
        assert_eq!(first(&app).as_deref(), Some("Filler 01"));
        assert_eq!(state.get_summary().as_str(), "32 mods");

        // Hero filter: pick Haze, then clear.
        assert_eq!(state.get_heroes().row_count(), 1);
        state.invoke_hero_toggled(0);
        assert_eq!(state.get_heroes_label().as_str(), "Haze");
        assert_eq!(state.get_summary().as_str(), "1 of 32 mods");
        state.invoke_heroes_cleared();
        assert_eq!(state.get_heroes_label().as_str(), "All heroes");
        assert_eq!(state.get_summary().as_str(), "32 mods");

        // Opened from another screen, Back returns there.
        assert!(!browse::show_detail_from("missing", Screen::Crosshair));
        assert!(browse::show_detail_from("f4", Screen::Crosshair));
        assert_eq!(app.get_screen(), Screen::Browse);
        assert!(state.get_detail_open());
        click(&app, "Back");
        assert!(!state.get_detail_open());
        assert_eq!(app.get_screen(), Screen::Crosshair);
        assert!(!state.get_has_return_screen());
        app.set_screen(Screen::Browse);

        // A pasted mod page link resolves through the catalog: the
        // submission's page opens, and Back returns to the caller's screen.
        assert!(browse::catalog_loaded());
        assert!(!browse::show_detail_for_submission(
            "999",
            false,
            Screen::Installed
        ));
        assert!(
            !browse::show_detail_for_submission("5", true, Screen::Installed),
            "a mod's id must not match a sound's page"
        );
        assert!(browse::show_detail_for_submission(
            "5",
            false,
            Screen::Installed
        ));
        assert_eq!(state.get_detail().name.as_str(), "Gallery Mod");
        click(&app, "Back");
        assert_eq!(app.get_screen(), Screen::Installed);
        app.set_screen(Screen::Browse);

        // The GameBanana tabs load on first use and reset when the page closes.
        let gb = tiny_http::Server::http("127.0.0.1:0").expect("gb stub");
        let gb_url = format!("http://{}", gb.server_addr().to_ip().expect("ip"));
        std::thread::spawn(move || {
            for req in gb.incoming_requests() {
                let body = match req.url() {
                    u if u.starts_with("/Mod/5/ProfilePage") => {
                        r#"{"_aFiles":[{"_sFile":"main.zip","_nFilesize":2500000,"_tsDateAdded":1,"_nDownloadCount":9}]}"#
                    }
                    u if u.starts_with("/Mod/5/Updates") => {
                        r#"{"_aMetadata":{"_nRecordCount":1,"_bIsComplete":true},"_aRecords":[{"_sName":"Fix","_sVersion":"1.1","_tsDateAdded":1,"_aChangeLog":[{"cat":"Bugfix","text":"Fixed it"}]}]}"#
                    }
                    _ => r#"{"_sErrorCode":"COMMENT_MODE_HIDDEN"}"#,
                };
                let _ = req.respond(tiny_http::Response::from_string(body));
            }
        });
        detail_tabs::attach_with(&app, shiv_api::GameBananaClient::new(&gb_url));
        assert!(browse::show_detail_from("m5", Screen::Browse));
        assert_eq!(state.get_detail_tab(), 0);
        assert_eq!(state.get_files_load(), TabLoad::Idle);
        state.invoke_detail_tab_selected(1);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_files_load() == TabLoad::Ready
        }));
        assert_eq!(state.get_files().row_count(), 1);
        assert_eq!(
            state.get_files().row_data(0).unwrap().title.as_str(),
            "main.zip"
        );
        state.invoke_detail_tab_selected(2);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_changes_load() == TabLoad::Ready
        }));
        let change = state.get_changes().row_data(0).unwrap();
        assert_eq!(change.title.as_str(), "Fix");
        assert!(change.body.contains("Bugfix: Fixed it"));
        assert!(!state.get_changes_more());
        state.invoke_detail_tab_selected(3);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_comments_load() == TabLoad::Hidden
        }));
        click(&app, "Back");
        assert_eq!(state.get_files().row_count(), 0);
        assert_eq!(state.get_files_load(), TabLoad::Idle);
        assert_eq!(state.get_detail_tab(), 0);

        // The author's page: Ada's mods only, then back to everything.
        assert!(browse::show_detail_from("m5", Screen::Crosshair));
        let d = state.get_detail();
        assert_eq!(d.author_id.as_str(), "auth1");
        assert_eq!(d.donation_label.as_str(), "Support on Ko-fi");
        state.invoke_author_selected();
        assert!(!state.get_detail_open());
        assert_eq!(app.get_screen(), Screen::Browse);
        assert_eq!(state.get_author_filter().as_str(), "Ada");
        assert_eq!(state.get_summary().as_str(), "1 of 32 mods");
        state.invoke_author_filter_cleared();
        assert_eq!(state.get_author_filter().as_str(), "");
        assert_eq!(state.get_summary().as_str(), "32 mods");

        // The gallery mod, opened with a real click on its row.
        state.invoke_search_edited("gallery".into());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_mods().row_count() == 2
        }));
        pointer_click(&app, &row_named("Gallery Mod"));
        assert!(state.get_detail_open());
        let d = state.get_detail();
        assert_eq!(d.name.as_str(), "Gallery Mod");
        assert_eq!(d.author.as_str(), "Ada");
        assert_eq!(d.kind.as_str(), "Skins \u{b7} Haze");
        assert_eq!(d.tags.as_str(), "Sound, Funny");
        assert_eq!((d.downloads.as_str(), d.likes.as_str()), ("1,234", "56"));
        assert_eq!(d.added.as_str(), "2026-10-01");
        assert!(d.updated.ends_with(" ago"), "{}", d.updated);
        assert_eq!(
            d.description.as_str(),
            "Hello & welcome.\n\n\u{2022} One\n\u{2022} Two\nlink"
        );
        assert!(d.has_link && !d.nsfw);

        // Gallery: the first image loads lazily, fitted to the gallery box.
        assert_eq!(state.get_gallery_count(), 3);
        assert_eq!(state.get_gallery_index(), 0);
        let image_ready =
            |a: &App| a.global::<BrowseState>().get_gallery_state() == ImageState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), image_ready));
        let size = |a: &App| {
            let s = a.global::<BrowseState>().get_gallery_image().size();
            (s.width, s.height)
        };
        assert_eq!(size(&app), browse::GALLERY_BOX);
        // Strip thumbnails come from the list's thumbnail cache; the third
        // image is missing and keeps its placeholder.
        let strip = |a: &App| -> Vec<bool> {
            a.global::<BrowseState>()
                .get_gallery_thumbs()
                .iter()
                .map(|t| t.has_image)
                .collect()
        };
        assert!(run_until(&app, Duration::from_secs(20), move |a| strip(a)
            == [true, true, false]));
        let thumb_size = |a: &App, i: usize| {
            let s = a
                .global::<BrowseState>()
                .get_gallery_thumbs()
                .row_data(i)
                .expect("thumb")
                .image
                .size();
            (s.width, s.height)
        };
        assert_eq!(thumb_size(&app, 0), (thumbs::DISPLAY_W, thumbs::DISPLAY_H));

        click(&app, "Next");
        assert_eq!(state.get_gallery_index(), 1);
        assert!(run_until(&app, Duration::from_secs(20), image_ready));
        assert_eq!(size(&app), (720, 540));
        state.invoke_gallery_step(1);
        assert_eq!(state.get_gallery_index(), 2);
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<BrowseState>().get_gallery_state() == ImageState::Failed
        }));
        assert_eq!(size(&app), (0, 0));
        // Wraps around; images seen before come from the cache at once.
        state.invoke_gallery_step(1);
        assert_eq!(state.get_gallery_index(), 0);
        assert_eq!(state.get_gallery_state(), ImageState::Ready);
        click(&app, "Previous");
        assert_eq!(state.get_gallery_index(), 2);
        assert_eq!(state.get_gallery_state(), ImageState::Failed);
        click(&app, "Image 2");
        assert_eq!(state.get_gallery_index(), 1);
        assert_eq!(state.get_gallery_state(), ImageState::Ready);
        state.invoke_gallery_select(7);
        assert_eq!(state.get_gallery_index(), 1);
        let (bytes, count) = hooks::gallery_usage();
        assert!(
            count <= 4 && bytes <= 4 * 960 * 540 * 4,
            "{bytes} bytes in {count}"
        );

        // Install from the detail page: the picker opens, and list and detail
        // show the same state throughout.
        let detail_state = |a: &App| {
            a.global::<BrowseState>()
                .get_detail_row()
                .row_data(0)
                .map(|r| r.state)
        };
        let list_state = |a: &App| {
            a.global::<BrowseState>()
                .get_mods()
                .row_data(0)
                .filter(|r| r.id == "m5")
                .map(|r| r.state)
        };
        let status = ElementHandle::find_by_element_id(&app, "ModDetailPage::status")
            .next()
            .expect("detail install controls");
        let in_status = |role: AccessibleRole, label: &str| {
            status
                .query_descendants()
                .match_accessible_role(role)
                .find_all()
                .into_iter()
                .find(|e| e.accessible_label().as_deref() == Some(label))
        };
        assert_eq!(detail_state(&app), Some(InstallState::Idle));
        in_status(AccessibleRole::Button, "Install")
            .expect("Install on the detail page")
            .invoke_accessible_default_action();
        assert_eq!(detail_state(&app), Some(InstallState::Downloading));
        assert_eq!(list_state(&app), Some(InstallState::Downloading));
        assert!(run_until(&app, Duration::from_secs(20), |a| a
            .global::<BrowseState>()
            .get_picker_open()));
        assert_eq!(state.get_picker_title().as_str(), "Install Gallery Mod");
        state.invoke_pick_download(0);
        let job = hooks::job_generation("m5").expect("job started");
        assert_eq!(hooks::job_url("m5"), Some(format!("{api}/f/main.zip")));
        assert_eq!(hooks::in_flight("m5"), Some(job));
        assert_eq!(detail_state(&app), Some(InstallState::Downloading));
        assert_eq!(list_state(&app), Some(InstallState::Downloading));
        assert!(in_status(AccessibleRole::Button, "Cancel").is_some());
        // The download is a 404 (or the game is not found): the banner shows
        // on the detail page and both go back to Install.
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<BrowseState>().get_banner_text() != "" && hooks::in_flight("m5").is_none()
        }));
        assert!(
            state
                .get_banner_text()
                .starts_with("Could not install Gallery Mod.")
        );
        assert_eq!(detail_state(&app), Some(InstallState::Idle));
        assert_eq!(list_state(&app), Some(InstallState::Idle));
        click(&app, "Dismiss");
        // An install seen on disk shows on both.
        hooks::installed_read(&["m5"], false);
        assert_eq!(detail_state(&app), Some(InstallState::Installed));
        assert_eq!(list_state(&app), Some(InstallState::Installed));
        assert!(in_status(AccessibleRole::Button, "Install").is_none());
        hooks::installed_read(&[], false);
        assert_eq!(detail_state(&app), Some(InstallState::Idle));

        // Open on GameBanana goes through the opener (stubbed here).
        let opened = Arc::new(Mutex::new(Vec::<String>::new()));
        let log = opened.clone();
        hooks::set_opener(move |url| {
            log.lock().expect("log").push(url.to_owned());
            Err("no browser here".into())
        });
        click(&app, "Open on GameBanana");
        let seen = opened.clone();
        assert!(run_until(&app, Duration::from_secs(10), |a| {
            a.global::<BrowseState>().get_banner_text() != ""
        }));
        assert_eq!(
            *seen.lock().expect("log"),
            ["https://gamebanana.com/mods/5"]
        );
        assert_eq!(
            state.get_banner_text().as_str(),
            "Could not open the link. no browser here"
        );
        click(&app, "Dismiss");

        // Back: the list is as it was, every decoded gallery image is gone,
        // and a result arriving late is dropped.
        click(&app, "Back");
        assert!(!state.get_detail_open());
        assert_eq!(hooks::gallery_usage(), (0, 0));
        assert_eq!(state.get_gallery_thumbs().row_count(), 0);
        assert_eq!(size(&app), (0, 0));
        hooks::late_gallery_result(&format!("{api}/g1.png"));
        assert_eq!(hooks::gallery_usage(), (0, 0));
        assert_eq!(state.get_mods().row_count(), 2);
        assert_eq!(state.get_sort_index(), 4);

        // NSFW: everything image-based is blurred until Show NSFW is on, and
        // the open page follows the switch both ways. A non-https link is
        // not offered.
        row_named("Spicy Gallery").invoke_accessible_default_action();
        assert!(state.get_detail().nsfw);
        assert!(!state.get_detail().has_link);
        // Loading or blurred, never the full image while the switch is off.
        let blurred = (browse::GALLERY_BOX.0 / 4, browse::GALLERY_BOX.1 / 4);
        assert!(run_until(&app, Duration::from_secs(20), move |a| {
            a.global::<BrowseState>().get_gallery_state() == ImageState::Ready
        }));
        assert_eq!(size(&app), blurred);
        assert!(run_until(&app, Duration::from_secs(20), move |a| strip(a)
            == [true, true]));
        assert_eq!(
            thumb_size(&app, 0),
            (thumbs::OBSCURED_W, thumbs::OBSCURED_H)
        );
        assert_eq!(
            thumb_size(&app, 1),
            (thumbs::OBSCURED_W, thumbs::OBSCURED_H)
        );
        let switch = ElementHandle::find_by_element_id(&app, "ModDetailPage::nsfw-switch")
            .next()
            .expect("Show NSFW on the detail page");
        switch.invoke_accessible_default_action();
        assert!(state.get_show_nsfw());
        assert_eq!(size(&app), browse::GALLERY_BOX);
        assert_eq!(thumb_size(&app, 0), (thumbs::DISPLAY_W, thumbs::DISPLAY_H));
        state.invoke_gallery_step(1);
        assert!(run_until(&app, Duration::from_secs(20), image_ready));
        assert_eq!(size(&app), (720, 540));
        switch.invoke_accessible_default_action();
        assert!(!state.get_show_nsfw());
        assert_eq!(size(&app), (180, 135));
        assert_eq!(
            thumb_size(&app, 1),
            (thumbs::OBSCURED_W, thumbs::OBSCURED_H)
        );
        click(&app, "Back");
        assert_eq!(hooks::gallery_usage(), (0, 0));
    }

    /// Installed thumbnails follow Show NSFW too: a mod whose sidecar
    /// records NSFW and an older sidecar whose mod the catalog marks NSFW
    /// are blurred, the switch on Browse unblurs them, and without a loaded
    /// catalog an older sidecar (no flag) is blurred until the catalog says
    /// it is not NSFW.
    fn installed_nsfw_flow(api: &str) {
        use shiv_core::game::GamePaths;
        use shiv_core::sidecar::{self, Sidecar};
        use std::sync::Arc;

        let root = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(root.path().to_path_buf());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let thumb = format!("{api}/t.png");
        for (i, (id, name, nsfw)) in [
            ("m1", "Plain Mod", Some(false)),
            // Installed before the flag existed; the catalog marks m2 NSFW.
            ("m2", "Old Spicy", None),
            // Installed before the flag existed; the catalog says not NSFW.
            ("m3", "Old Plain", None),
            // Flagged at install; no longer in the catalog.
            ("gone", "Flagged Spicy", Some(true)),
        ]
        .into_iter()
        .enumerate()
        {
            let vpk = format!("pak{:02}_dir.vpk", i + 1);
            std::fs::write(paths.addons.join(&vpk), b"x").expect("vpk");
            sidecar::write(
                &paths.addons,
                &Sidecar {
                    mod_id: id.into(),
                    name: name.into(),
                    version: None,
                    version_label: None,
                    thumbnail_url: Some(thumb.clone()),
                    vpks: vec![vpk],
                    nsfw,
                    hero: None,
                    category: None,
                    notes: None,
                    source: None,
                    stamps: None,
                    unverified: None,
                },
            )
            .expect("sidecar");
        }
        let deps = |p: &GamePaths| {
            let located = p.clone();
            installed::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(|| false),
                download: Arc::new(|_, _| Err("no network in tests".into())),
                pack: Arc::new(pack_store::PackStore::baked()),
            }
        };
        let width = |a: &App, name: &str| {
            a.global::<InstalledState>()
                .get_rows()
                .iter()
                .find(|r| r.name.as_str() == name)
                .filter(|r| r.has_thumb)
                .map(|r| r.thumb.size().width)
        };
        let blurred = Some(thumbs::OBSCURED_W);
        let full = Some(thumbs::DISPLAY_W);

        let app = App::new().expect("app");
        let cache = browse::attach(&app, api);
        installed::attach_with(&app, cache, deps(&paths));
        app.show().expect("show");
        let catalog_ready =
            |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), catalog_ready));
        app.set_screen(Screen::Installed);
        let shown = move |a: &App| {
            width(a, "Plain Mod") == full
                && width(a, "Old Plain") == full
                && width(a, "Old Spicy") == blurred
                && width(a, "Flagged Spicy") == blurred
        };
        assert!(run_until(&app, Duration::from_secs(20), shown));

        // The Browse switch unblurs Installed too, and blurs it again.
        let browse_state = app.global::<BrowseState>();
        browse_state.invoke_toggle_nsfw();
        assert_eq!(width(&app, "Old Spicy"), full);
        assert_eq!(width(&app, "Flagged Spicy"), full);
        assert_eq!(width(&app, "Plain Mod"), full);
        assert_eq!(width(&app, "Old Plain"), full);
        browse_state.invoke_toggle_nsfw();
        assert!(shown(&app));

        // No catalog (service unreachable): fail closed. Recorded NSFW and
        // both older sidecars are blurred; only recorded not-NSFW is shown.
        let app2 = App::new().expect("app");
        let cache2 = browse::attach(&app2, "http://127.0.0.1:9");
        installed::attach_with(&app2, cache2, deps(&paths));
        app2.show().expect("show");
        assert!(run_until(&app2, Duration::from_secs(20), |a| {
            a.global::<BrowseState>().get_load_state() == LoadState::Failed
        }));
        app2.set_screen(Screen::Installed);
        assert!(run_until(&app2, Duration::from_secs(20), move |a| {
            width(a, "Flagged Spicy") == blurred
                && width(a, "Old Spicy") == blurred
                && width(a, "Old Plain") == blurred
                && width(a, "Plain Mod") == full
        }));
        // Once a catalog loads, the older sidecar it calls not NSFW unblurs.
        browse::test_hooks::catalog_loaded_with_nsfw(&["m2"]);
        assert_eq!(width(&app2, "Old Plain"), full);
        assert_eq!(width(&app2, "Old Spicy"), blurred);
        assert_eq!(width(&app2, "Flagged Spicy"), blurred);
        assert_eq!(width(&app2, "Plain Mod"), full);
    }

    /// NSFW mods are listed with a tag and a blurred thumbnail; Show NSFW
    /// shows the real one and turns back off for a new session; search still
    /// finds them.
    fn nsfw_flow(api: &str) {
        use i_slint_backend_testing::AccessibleRole;
        let app = App::new().expect("app");
        browse::attach(&app, api);
        app.show().expect("show");
        let state = app.global::<BrowseState>();
        let thumbs_loaded = |a: &App| {
            let mods = a.global::<BrowseState>().get_mods();
            mods.row_count() == 4
                && mods.row_data(0).is_some_and(|r| r.has_thumb)
                && mods.row_data(1).is_some_and(|r| r.has_thumb)
        };
        assert!(run_until(&app, Duration::from_secs(20), thumbs_loaded));
        assert!(!state.get_show_nsfw());
        let row = |i: usize| state.get_mods().row_data(i).expect("row");
        assert!(!row(0).nsfw);
        assert!(row(1).nsfw);
        assert_eq!(row(1).name.as_str(), "Spicy Skin");
        let size = |i: usize| {
            let s = row(i).thumb.size();
            (s.width, s.height)
        };
        assert_eq!(size(0), (thumbs::DISPLAY_W, thumbs::DISPLAY_H));
        // Same source image, but only the reduced blurred copy is shown.
        assert_eq!(size(1), (thumbs::OBSCURED_W, thumbs::OBSCURED_H));

        let switch = ElementHandle::find_by_accessible_label(&app, "Show NSFW")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Switch))
            .expect("Show NSFW switch");
        switch.invoke_accessible_default_action();
        assert!(state.get_show_nsfw());
        assert_eq!(size(1), (thumbs::DISPLAY_W, thumbs::DISPLAY_H));
        switch.invoke_accessible_default_action();
        assert!(!state.get_show_nsfw());
        assert_eq!(size(1), (thumbs::OBSCURED_W, thumbs::OBSCURED_H));

        // Search finds NSFW mods too, and the clear button resets immediately.
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Clear search").count(),
            0
        );
        let search_input =
            ElementHandle::find_by_accessible_label(&app, "Search by name, author or description")
                .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
                .expect("browse search input");
        search_input.set_accessible_value("spicy");
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_mods().row_count() == 1
        }));
        assert!(row(0).nsfw);
        assert_eq!(state.get_summary().as_str(), "1 of 4 mods");
        click(&app, "Clear search");
        assert!(run_until(&app, Duration::from_millis(50), |a| {
            a.global::<BrowseState>().get_mods().row_count() == 4
        }));
        assert_eq!(search_input.accessible_value().as_deref(), Some(""));
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Clear search").count(),
            0
        );

        // A new session starts with NSFW blurred again.
        switch.invoke_accessible_default_action();
        let app2 = App::new().expect("app");
        browse::attach(&app2, api);
        assert!(!app2.global::<BrowseState>().get_show_nsfw());
        assert!(run_until(&app2, Duration::from_secs(20), thumbs_loaded));
        let r = app2
            .global::<BrowseState>()
            .get_mods()
            .row_data(1)
            .expect("row");
        assert_eq!(r.thumb.size().width, thumbs::OBSCURED_W);
    }

    /// Install shows progress state; Cancel returns to idle at once and later
    /// worker updates are ignored; a failing install surfaces a readable banner.
    fn install_cancel_and_failure(api: &str) {
        use browse::test_hooks as hooks;
        let app = App::new().expect("app");
        browse::attach(&app, api);
        downloads::attach(&app);
        app.show().expect("show");
        let state = app.global::<BrowseState>();
        let ready = |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Ready;
        assert!(
            run_until(&app, Duration::from_secs(20), ready),
            "{:?} {}",
            state.get_load_state(),
            state.get_error_text()
        );
        let row_state = |a: &App| {
            a.global::<BrowseState>()
                .get_mods()
                .row_data(0)
                .map(|r| r.state)
        };
        assert_eq!(row_state(&app), Some(InstallState::Idle));

        // The Installed badge follows re-reads of the addons folder (Browse
        // shown, or an uninstall on Installed); a superseded read is ignored.
        hooks::installed_read(&["m1"], false);
        assert_eq!(row_state(&app), Some(InstallState::Installed));
        hooks::installed_read(&[], true);
        assert_eq!(row_state(&app), Some(InstallState::Installed));
        hooks::installed_read(&[], false);
        assert_eq!(row_state(&app), Some(InstallState::Idle));

        // Deterministic: worker posts are only applied while the event loop
        // runs, so nothing below races with the real worker.
        // Install first asks for the download list; nothing is in flight yet.
        state.invoke_install("m1".into());
        assert_eq!(row_state(&app), Some(InstallState::Downloading));
        assert!(hooks::resolving("m1"));
        assert_eq!(hooks::in_flight("m1"), None);
        assert_eq!(hooks::job_generation("m1"), None);
        // One file: the job starts at once (the real list request's answer,
        // a 404, is ignored from now on).
        hooks::resolve("m1", &["http://127.0.0.1:9/never.zip"]);
        assert!(!hooks::resolving("m1"));
        assert!(!state.get_picker_open());
        assert_eq!(row_state(&app), Some(InstallState::Downloading));
        let first = hooks::job_generation("m1").expect("job");
        assert_eq!(hooks::in_flight("m1"), Some(first));
        let downloads = app.global::<DownloadsState>();
        let transfer = |a: &App| a.global::<DownloadsState>().get_rows().row_data(0);
        assert_eq!(downloads.get_rows().row_count(), 1);
        assert_eq!(transfer(&app).unwrap().name.as_str(), "Test Mod");
        assert_eq!(transfer(&app).unwrap().phase, DownloadPhase::Downloading);
        assert_eq!(downloads.get_active_count(), 1);
        // A second Install while the job runs is a no-op.
        state.invoke_install("m1".into());
        assert_eq!(hooks::job_generation("m1"), Some(first));

        // Cancel: the job goes, but the worker is still in flight, so the row
        // shows Cancelling and Install stays refused (no duplicate pak).
        state.invoke_cancel("m1".into());
        assert_eq!(hooks::job_generation("m1"), None);
        assert_eq!(row_state(&app), Some(InstallState::Cancelling));
        assert_eq!(transfer(&app).unwrap().phase, DownloadPhase::Cancelled);
        assert_eq!(downloads.get_active_count(), 0);
        state.invoke_install("m1".into());
        assert_eq!(hooks::job_generation("m1"), None);
        assert_eq!(hooks::in_flight("m1"), Some(first));

        // Stale progress from the cancelled worker is ignored.
        hooks::post_progress("m1", first);
        assert_eq!(hooks::job_generation("m1"), None);
        assert_eq!(row_state(&app), Some(InstallState::Cancelling));
        // Its Done (an error) clears the marker without a banner.
        hooks::post_done_error("m1", first);
        assert_eq!(transfer(&app).unwrap().phase, DownloadPhase::Cancelled);
        assert_eq!(hooks::in_flight("m1"), None);
        assert_eq!(row_state(&app), Some(InstallState::Idle));
        assert_eq!(state.get_banner_text(), "");
        // Drain the real worker's queued posts: still idle, still no banner.
        run_until(&app, Duration::from_millis(500), |_| false);
        assert_eq!(row_state(&app), Some(InstallState::Idle));
        assert_eq!(state.get_banner_text(), "");

        state.invoke_install("m1".into());
        let failed = |a: &App| a.global::<BrowseState>().get_banner_text() != "";
        assert!(run_until(&app, Duration::from_secs(20), failed));
        assert!(
            state
                .get_banner_text()
                .starts_with("Could not install Test Mod.")
        );
        assert_eq!(row_state(&app), Some(InstallState::Idle));
        // The failed attempt replaces the old row, with the reason.
        assert_eq!(downloads.get_rows().row_count(), 1);
        assert_eq!(transfer(&app).unwrap().phase, DownloadPhase::Failed);
        assert!(!transfer(&app).unwrap().detail.is_empty());
        downloads.invoke_clear_finished();
        assert_eq!(downloads.get_rows().row_count(), 0);
        click(&app, "Dismiss");
        assert_eq!(state.get_banner_text(), "");
    }

    /// More than one download file opens the picker; nothing is in flight
    /// until a file is chosen, Cancel leaves no trace, and the chosen file is
    /// the one installed. One file installs without asking.
    fn download_picker_flow(api: &str) {
        use browse::test_hooks as hooks;
        let app = App::new().expect("app");
        browse::attach(&app, api);
        app.show().expect("show");
        let state = app.global::<BrowseState>();
        let ready = |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), ready));
        let row_state = |a: &App, i: usize| {
            a.global::<BrowseState>()
                .get_mods()
                .row_data(i)
                .map(|r| r.state)
        };
        let picker = |a: &App| a.global::<BrowseState>().get_picker_open();

        state.invoke_install("m3".into());
        assert!(run_until(&app, Duration::from_secs(20), picker));
        assert_eq!(state.get_picker_title().as_str(), "Install Two Files");
        let files: Vec<(String, String)> = state
            .get_picker_files()
            .iter()
            .map(|r| (r.name.to_string(), r.size.to_string()))
            .collect();
        assert_eq!(
            files,
            [
                ("Main.zip".into(), "2.5 MB".into()),
                ("Alt colours.zip".into(), "Size unknown".into())
            ]
        );
        assert_eq!(hooks::in_flight("m3"), None);
        assert_eq!(hooks::job_generation("m3"), None);
        assert!(!hooks::resolving("m3"));
        assert_eq!(row_state(&app, 2), Some(InstallState::Idle));
        // Other installs wait while the picker is open.
        state.invoke_install("m4".into());
        assert!(!hooks::resolving("m4") && hooks::job_generation("m4").is_none());

        // Cancel: closed, nothing in flight, no banner.
        state.invoke_cancel_pick();
        assert!(!state.get_picker_open());
        assert_eq!(state.get_picker_files().row_count(), 0);
        assert_eq!(hooks::in_flight("m3"), None);
        assert_eq!(row_state(&app, 2), Some(InstallState::Idle));
        run_until(&app, Duration::from_millis(300), |_| false);
        assert_eq!(state.get_banner_text(), "");

        // Choosing a file starts the job for that file.
        state.invoke_install("m3".into());
        assert!(run_until(&app, Duration::from_secs(20), picker));
        state.invoke_pick_download(1);
        assert!(!state.get_picker_open());
        let job = hooks::job_generation("m3").expect("job started");
        assert_eq!(hooks::in_flight("m3"), Some(job));
        assert_eq!(
            hooks::job_url("m3").as_deref(),
            Some(format!("{api}/f/alt.zip").as_str())
        );
        // Its download is a 404 (or the game is not found): a banner, marker cleared.
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<BrowseState>().get_banner_text() != ""
        }));
        assert!(
            state
                .get_banner_text()
                .starts_with("Could not install Two Files."),
            "{}",
            state.get_banner_text()
        );
        assert_eq!(hooks::in_flight("m3"), None);
        click(&app, "Dismiss");

        // A file picked for a mod that left the list meanwhile: a short
        // banner, nothing started.
        hooks::pick_for_vanished_mod();
        assert!(!state.get_picker_open());
        assert!(
            state.get_banner_text().contains("no longer in the list"),
            "{}",
            state.get_banner_text()
        );
        assert_eq!(hooks::in_flight("vanished"), None);
        click(&app, "Dismiss");

        // Cancel while the list is still loading: back to idle, no picker later.
        state.invoke_install("m3".into());
        assert!(hooks::resolving("m3"));
        state.invoke_cancel("m3".into());
        assert!(!hooks::resolving("m3"));
        assert_eq!(row_state(&app, 2), Some(InstallState::Idle));
        run_until(&app, Duration::from_millis(500), |_| false);
        assert!(!state.get_picker_open());
        assert_eq!(state.get_banner_text(), "");

        // One file: no picker, the job starts.
        state.invoke_install("m4".into());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            hooks::job_generation("m4").is_some()
                || hooks::in_flight("m4").is_some()
                || a.global::<BrowseState>().get_banner_text() != ""
        }));
        assert!(!state.get_picker_open());
        assert!(run_until(&app, Duration::from_secs(20), |a| {
            a.global::<BrowseState>().get_banner_text() != "" && hooks::in_flight("m4").is_none()
        }));
        assert!(
            state
                .get_banner_text()
                .starts_with("Could not install One File."),
            "{}",
            state.get_banner_text()
        );
    }

    #[cfg(unix)]
    fn profiles_flow() {
        use shiv_core::game::GamePaths;
        use shiv_core::interchange;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        fn ready(a: &App) -> bool {
            let s = a.global::<ProfilesState>();
            s.get_load_state() == LoadState::Ready && !s.get_busy()
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let src_vpk = dir.path().join("source.vpk");
        {
            let content = tempfile::tempdir().expect("vpk content");
            std::fs::create_dir_all(content.path().join("materials")).expect("materials");
            std::fs::write(content.path().join("materials/x.vmat_c"), "x").expect("payload");
            vpkmanager::pack_directory(content.path(), &src_vpk).expect("pack vpk");
        }
        std::fs::copy(&src_vpk, paths.addons.join("pak01_dir.vpk")).expect("copy vpk");

        let (located, running) = (paths.clone(), Arc::new(AtomicBool::new(false)));
        let flag = running.clone();
        let app = App::new().expect("app");
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        app.set_screen(Screen::Profiles);
        profiles::attach_with(
            &app,
            profiles::Deps {
                locate: Arc::new(move || Ok(located.clone())),
                running: Arc::new(move || flag.load(Ordering::Relaxed)),
            },
        );
        app.show().expect("show");
        let state = app.global::<ProfilesState>();
        assert!(run_until(&app, Duration::from_secs(5), ready));
        assert!(!state.get_set_up());
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Turn on profiles").count() > 0,
            "Profiles pre-setup page should be mounted"
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Export current mods\u{2026}").count(),
            0,
            "Export current mods button should be hidden"
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Import bundle\u{2026}").count(),
            0,
            "Import bundle button should be hidden"
        );
        assert!(paths.addons.join("pak01_dir.vpk").is_file());

        // Non-profile fallback export works before profiles are turned on.
        let pre_exports = dir.path().join("pre-exports");
        std::fs::create_dir_all(&pre_exports).expect("pre_exports");
        profiles::export_profile_to("", pre_exports.clone());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            let s = a.global::<ProfilesState>();
            !s.get_busy() && s.get_banner_text().starts_with("Exported 1")
        }));
        let pre_bundle = std::fs::read_dir(&pre_exports)
            .expect("pre_exports")
            .flatten()
            .map(|e| e.path())
            .next()
            .expect("pre bundle");
        profiles::open_import_bundle(pre_bundle);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<ProfilesState>().get_import_open()
        }));
        assert!(state.get_import_summary().starts_with("1 mod"));
        state.invoke_cancel_import();
        assert!(!state.get_import_open());

        state.invoke_setup();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_set_up()
        }));
        assert_eq!(state.get_rows().row_count(), 1);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ElementHandle::find_by_accessible_label(a, "Rename").count() > 0
        }));
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Export").count(),
            0,
            "Per-row Export button should be hidden"
        );
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Import bundle\u{2026}").count(),
            0,
            "Import bundle button should be hidden"
        );
        assert_eq!(
            state.get_rows().row_data(0).unwrap().detail.as_str(),
            "1 mod"
        );

        // Duplicate name fails without wiping the create input; valid create clears it.
        state.set_create_name("default".into());
        state.invoke_create("default".into());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_banner_text() != ""
        }));
        assert_eq!(state.get_create_name(), "default");

        state.set_create_name("Alt".into());
        state.invoke_create("Alt".into());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_rows().row_count() == 2
        }));
        assert_eq!(state.get_create_name(), "");

        // Rename updates the row and clears rename state.
        let alt_id = state.get_rows().row_data(1).unwrap().id;
        state.set_rename_id(alt_id.clone());
        state.set_rename_draft("Alt Renamed".into());
        state.invoke_rename(alt_id, "Alt Renamed".into());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a)
                && a.global::<ProfilesState>()
                    .get_rows()
                    .row_data(1)
                    .is_some_and(|r| r.name == "Alt Renamed")
        }));
        assert_eq!(state.get_rename_id(), "");

        state.invoke_switch_index(1);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_active_index() == 1
        }));
        assert!(!paths.addons.join("pak01_dir.vpk").exists());

        // Export an inactive profile ("default") and verify profileName in manifest.
        let exports = dir.path().join("exports");
        std::fs::create_dir_all(&exports).expect("exports");
        profiles::export_profile_to("default", exports.clone());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a)
                && a.global::<ProfilesState>()
                    .get_banner_text()
                    .starts_with("Exported 1")
        }));
        let bundle = std::fs::read_dir(&exports)
            .expect("exports")
            .flatten()
            .map(|e| e.path())
            .next()
            .expect("bundle");
        let (_, doc) = interchange::read_manifest(&bundle).expect("manifest");
        assert_eq!(
            doc.source.and_then(|s| s.profile_name).as_deref(),
            Some("Default")
        );

        // Import bundle as a new profile without switching away from active row 1.
        profiles::open_import_bundle(bundle.clone());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_import_open()
        }));
        assert_eq!(state.get_import_new_name(), "Default");
        state.set_import_new_name("Imported Copy".into());
        state.set_import_as_new(true);
        state.set_import_switch_after(false);
        state.invoke_confirm_import();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a)
                && !a.global::<ProfilesState>().get_import_open()
                && a.global::<ProfilesState>().get_rows().row_count() == 3
        }));
        assert_eq!(state.get_active_index(), 1);
        assert_eq!(
            state.get_rows().row_data(2).unwrap().detail.as_str(),
            "1 mod"
        );

        // Import into existing profile (active row 1 "Alt Renamed"), then re-import skips it.
        profiles::open_import_bundle(bundle.clone());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_import_open()
        }));
        state.set_import_as_new(false);
        state.set_import_target_index(1);
        state.invoke_confirm_import();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a)
                && !a.global::<ProfilesState>().get_import_open()
                && a.global::<ProfilesState>()
                    .get_banner_text()
                    .starts_with("Imported 1 mods")
        }));
        assert!(paths.addons.join("pak01_dir.vpk").is_file());

        profiles::open_import_bundle(bundle);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a) && a.global::<ProfilesState>().get_import_open()
        }));
        state.set_import_as_new(false);
        state.set_import_target_index(1);
        state.invoke_confirm_import();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            ready(a)
                && !a.global::<ProfilesState>().get_import_open()
                && a.global::<ProfilesState>()
                    .get_banner_text()
                    .contains("already installed")
        }));

        running.store(true, Ordering::Relaxed);
        state.invoke_switch_index(0);
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<ProfilesState>()
                .get_banner_text()
                .contains("Deadlock is running")
        }));
        assert_eq!(state.get_active_index(), 1);
    }

    /// Persistent Activity screen (#65): records finished installs/updates/
    /// replacements/restores, formats source and version transitions, reloads
    /// persisted history across restarts, and clears persisted history.
    fn activity_flow() {
        use i_slint_backend_testing::AccessibleRole;
        use shiv_core::activity::ActivityKind;
        use slint::Model;

        let dir = tempfile::tempdir().expect("tempdir");
        downloads::set_dir_for_test(Some(dir.path().to_path_buf()));

        let app = App::new().expect("app");
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        downloads::attach(&app);
        app.show().expect("show");

        let tab = ElementHandle::find_by_accessible_label(&app, "Activity")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
            .expect("Activity tab");
        tab.invoke_accessible_default_action();
        assert_eq!(app.get_screen(), Screen::Activity);
        run_until(&app, Duration::from_millis(100), |_| false);
        assert_eq!(app.global::<DownloadsState>().get_rows().row_count(), 0);
        assert!(
            ElementHandle::find_by_accessible_label(&app, "No activity yet")
                .next()
                .is_some()
        );

        let backup_dir = dir
            .path()
            .join("Deadlock/game/citadel/addons/.shiv/backups/custom-skin");
        std::fs::create_dir_all(&backup_dir).expect("backup dir");

        downloads::record(
            ActivityKind::Installed,
            "Sound Pack",
            "Installed",
            downloads::ActivityMeta {
                to_version: Some("2026-10-01"),
                source: Some("CompLock"),
                target: Some("complock-sound"),
                ..downloads::ActivityMeta::default()
            },
        );
        downloads::record(
            ActivityKind::Updated,
            "Mini HUD",
            "Updated",
            downloads::ActivityMeta {
                from_version: Some("1.0.0"),
                to_version: Some("1.1.0"),
                source: Some("GameBanana"),
                target: Some("mini-hud"),
                ..downloads::ActivityMeta::default()
            },
        );
        downloads::record(
            ActivityKind::Replaced,
            "Custom Skin",
            "Replaced (backup in addons/old.vpk)",
            downloads::ActivityMeta {
                from_version: Some("0.9"),
                to_version: Some("1.0"),
                source: Some("Manual"),
                target: Some("custom-skin"),
                folder: Some(&backup_dir),
            },
        );
        downloads::record(
            ActivityKind::Replaced,
            "Custom Skin",
            "Replaced (backup in addons/new.vpk)",
            downloads::ActivityMeta {
                from_version: Some("1.0"),
                to_version: Some("1.1"),
                source: Some("Manual"),
                target: Some("custom-skin"),
                folder: Some(&backup_dir),
            },
        );
        downloads::record(
            ActivityKind::Restored,
            "Menu Audio",
            "Restored",
            downloads::ActivityMeta {
                from_version: Some("2026-11-22"),
                to_version: Some("2026-10-01"),
                source: Some("CompLock"),
                target: Some("menu-audio"),
                ..downloads::ActivityMeta::default()
            },
        );

        let rows = app.global::<DownloadsState>().get_rows();
        assert_eq!(rows.row_count(), 5);
        let row0 = rows.row_data(0).expect("row0");
        assert_eq!(row0.name, "Menu Audio");
        assert_eq!(row0.kind_label, "Restored");
        assert!(!row0.superseded);
        assert!(
            row0.when.contains("UTC") && row0.when.contains(':') && row0.when.contains('-'),
            "unexpected timestamp format: {}",
            row0.when
        );
        assert_eq!(
            row0.detail,
            "CompLock \u{b7} 2026-11-22 \u{2192} 2026-10-01 \u{b7} Restored"
        );
        let newest_skin = rows.row_data(1).expect("newest skin");
        assert_eq!(newest_skin.name, "Custom Skin");
        assert!(!newest_skin.superseded);
        assert_eq!(
            newest_skin.folder_label.as_str(),
            "addons/.shiv/backups/custom-skin"
        );
        let older_skin = rows.row_data(2).expect("older skin");
        assert_eq!(older_skin.name, "Custom Skin");
        assert!(older_skin.superseded);
        let row3 = rows.row_data(3).expect("row3");
        assert_eq!(row3.name, "Mini HUD");
        assert_eq!(row3.kind_label, "Updated");
        assert_eq!(
            row3.detail,
            "GameBanana \u{b7} 1.0.0 \u{2192} 1.1.0 \u{b7} Updated"
        );

        let opened_folders =
            std::sync::Arc::new(std::sync::Mutex::new(Vec::<std::path::PathBuf>::new()));
        let folder_sink = opened_folders.clone();
        downloads::set_folder_opener(move |p| {
            folder_sink.lock().expect("lock").push(p.to_path_buf());
            Ok(())
        });
        run_until(&app, Duration::from_millis(100), |_| false);
        let folder_btn = ElementHandle::find_by_accessible_label(
            &app,
            "Open folder addons/.shiv/backups/custom-skin",
        )
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .expect("clickable folder button");
        folder_btn.invoke_accessible_default_action();
        let expected_folder = backup_dir.clone();
        let check_opened = opened_folders.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            check_opened.lock().expect("lock").as_slice() == [expected_folder.as_path()]
        }));
        downloads::reset_folder_opener();
        assert!(
            ElementHandle::find_by_accessible_label(&app, "No activity yet")
                .next()
                .is_none()
        );
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Clear history")
                .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
                .is_some()
        );

        let history_path = dir.path().join("activity.json");
        let check_saved = history_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            std::fs::read_to_string(&check_saved)
                .is_ok_and(|s| s.contains("Sound Pack") && s.contains("Menu Audio"))
        }));

        // Restarting with a fresh App reloads persisted activity entries.
        let app2 = App::new().expect("app2");
        app2.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        downloads::attach(&app2);
        app2.show().expect("show2");
        assert!(run_until(&app2, Duration::from_secs(5), |a| {
            a.global::<DownloadsState>().get_rows().row_count() == 5
        }));
        let reloaded = app2.global::<DownloadsState>().get_rows();
        assert_eq!(reloaded.row_data(0).expect("row0").name, "Menu Audio");
        assert!(!reloaded.row_data(1).expect("row1").superseded);
        assert!(reloaded.row_data(2).expect("row2").superseded);
        assert_eq!(
            reloaded.row_data(2).expect("row2").folder_label.as_str(),
            "addons/.shiv/backups/custom-skin"
        );
        assert_eq!(
            reloaded.row_data(3).expect("row3").detail,
            "GameBanana \u{b7} 1.0.0 \u{2192} 1.1.0 \u{b7} Updated"
        );

        let tab2 = ElementHandle::find_by_accessible_label(&app2, "Activity")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
            .expect("Activity tab 2");
        tab2.invoke_accessible_default_action();
        let clear = ElementHandle::find_by_accessible_label(&app2, "Clear history")
            .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
            .expect("Clear history button");
        clear.invoke_accessible_default_action();
        assert_eq!(app2.global::<DownloadsState>().get_rows().row_count(), 0);
        let check_cleared = history_path.clone();
        assert!(run_until(&app2, Duration::from_secs(5), move |_| {
            std::fs::read_to_string(&check_cleared).is_ok_and(|s| s.trim() == "[]")
        }));

        downloads::set_dir_for_test(None);
    }

    fn settings_and_tracker_flow() {
        use i_slint_backend_testing::AccessibleRole;
        use shiv_core::settings::{self as core_settings, AppSettings, StartupScreen};
        use shiv_core::steam_user::{STEAM_ID64_BASE, SteamAccount};
        use slint::Model;
        use std::sync::Arc;

        let dir = tempfile::tempdir().expect("tempdir");
        let settings_path = dir.path().join("settings.json");
        let opened = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = opened.clone();

        let detected_root = dir.path().join("DetectedDeadlock");
        std::fs::create_dir_all(detected_root.join("game/citadel")).expect("detected root");
        std::fs::write(
            detected_root.join("game/citadel/gameinfo.gi"),
            "\"GameInfo\" {}\n",
        )
        .expect("detected gi");
        let custom_root = dir.path().join("CustomDeadlock");
        std::fs::create_dir_all(custom_root.join("game/citadel/addons")).expect("custom root");
        std::fs::write(
            custom_root.join("game/citadel/gameinfo.gi"),
            "\"GameInfo\" {}\n",
        )
        .expect("custom gi");
        let discover_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let discover_calls_dep = discover_calls.clone();
        let detected_for_dep = detected_root.clone();

        let app = App::new().expect("app");
        let expected_ver = format!("v{}", env!("CARGO_PKG_VERSION"));
        app.set_app_version(expected_ver.as_str().into());
        app.window()
            .set_size(slint::LogicalSize::new(1120.0, 760.0));
        settings::attach_with(
            &app,
            AppSettings::default(),
            settings::Deps {
                settings_path: Some(settings_path.clone()),
                discover_accounts: Arc::new(move || {
                    discover_calls_dep.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    vec![SteamAccount {
                        account_id: 64_826_869,
                        persona_name: "luxus".into(),
                        account_name: "pureluxus".into(),
                        most_recent: true,
                        auto_login: true,
                        timestamp: 1_795_801_798,
                    }]
                }),
                detect_game: Arc::new(move || Ok(GamePaths::from_root(detected_for_dep.clone()))),
                opener: Arc::new(move |url| {
                    sink.lock().expect("lock").push(url.to_owned());
                    Ok(())
                }),
            },
        );
        app.show().expect("show");
        assert!(
            ElementHandle::find_by_accessible_label(&app, &format!("Shiv version {expected_ver}"))
                .next()
                .is_none(),
            "version label hidden outside Settings"
        );

        assert!(run_until(&app, Duration::from_secs(5), |a| {
            let s = a.global::<SettingsState>();
            s.get_tracker_ready() && s.get_active_account_id().as_str() == "64826869"
        }));
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Your tracker profile")
                .next()
                .is_some()
        );

        let button_named = |a: &App, label: &str| {
            ElementHandle::find_by_accessible_label(a, label)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
        };
        let switch_named = |a: &App, label: &str| {
            ElementHandle::find_by_accessible_label(a, label)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Switch))
        };
        let tab_named = |a: &App, label: &str| {
            ElementHandle::find_by_accessible_label(a, label)
                .find(|e| e.accessible_role() == Some(AccessibleRole::Tab))
        };

        for (idx, label) in ["Deadlock Labs", "Deadchaps", "Statlocker", "Deadlock API"]
            .iter()
            .enumerate()
        {
            button_named(&app, label)
                .unwrap_or_else(|| panic!("tracker button {label}"))
                .invoke_accessible_default_action();
            let check_opened = opened.clone();
            assert!(run_until(&app, Duration::from_secs(5), move |_| {
                check_opened.lock().expect("lock").len() == idx + 1
            }));
        }
        assert_eq!(
            opened.lock().expect("lock").as_slice(),
            [
                "https://deadlocklabs.gg/player/64826869/",
                "https://www.deadchaps.gg/player/64826869",
                "https://statlocker.gg/profile/64826869",
                "https://deadlock-api.com/tracker/players/64826869",
            ]
        );

        tab_named(&app, "Settings")
            .expect("Settings tab")
            .invoke_accessible_default_action();
        assert_eq!(app.get_screen(), Screen::Settings);

        // Sources tab inside Settings exposes Sources controls.
        tab_named(&app, "Sources")
            .expect("Sources tab")
            .invoke_accessible_default_action();
        assert_eq!(app.global::<SettingsState>().get_tab(), 1);
        assert!(switch_named(&app, "GameBanana").is_some());
        assert!(button_named(&app, "Add source").is_some());

        tab_named(&app, "General")
            .expect("General tab")
            .invoke_accessible_default_action();
        assert_eq!(app.global::<SettingsState>().get_tab(), 0);

        // Manual override accepts SteamID64 and rejects invalid input without clobbering.
        let st = app.global::<SettingsState>();
        let click_general_btn = |label: &str| {
            scroll_to_button(&app, "SettingsPage::general-scroll", label)
                .invoke_accessible_default_action();
        };
        let override_id64 = (STEAM_ID64_BASE + 12_345).to_string();
        st.set_player_id_input(override_id64.into());
        click_general_btn("Apply override");
        assert_eq!(st.get_active_account_id().as_str(), "12345");
        assert!(st.get_has_player_id_override());
        assert_eq!(st.get_player_id_error().as_str(), "");
        assert!(
            st.get_tracker_account_summary()
                .contains("Overriding detected Steam account"),
            "{}",
            st.get_tracker_account_summary()
        );

        st.set_player_id_input("not-valid".into());
        click_general_btn("Apply override");
        assert!(!st.get_player_id_error().is_empty());
        assert_eq!(st.get_active_account_id().as_str(), "12345");
        st.invoke_player_id_edited();
        assert_eq!(st.get_player_id_error().as_str(), "");

        opened.lock().expect("lock").clear();
        button_named(&app, "Statlocker")
            .expect("Statlocker button")
            .invoke_accessible_default_action();
        let check_override_url = opened.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            check_override_url.lock().expect("lock").as_slice()
                == ["https://statlocker.gg/profile/12345"]
        }));

        click_general_btn("Use detected");
        assert_eq!(st.get_active_account_id().as_str(), "64826869");
        assert!(!st.get_has_player_id_override());

        // Per-tracker and master tracker-links toggles hide buttons immediately.
        let scroll_switch = |label: &str| {
            if let Some(el) = switch_named(&app, label) {
                return el;
            }
            let sv = ElementHandle::find_by_element_id(&app, "SettingsPage::general-scroll")
                .next()
                .expect("SettingsPage::general-scroll");
            for _ in 0..20 {
                sv.scroll(0.0, -180.0);
                run_until(&app, Duration::from_millis(20), |_| false);
                if let Some(el) = switch_named(&app, label) {
                    return el;
                }
            }
            for _ in 0..20 {
                sv.scroll(0.0, 180.0);
                run_until(&app, Duration::from_millis(20), |_| false);
                if let Some(el) = switch_named(&app, label) {
                    return el;
                }
            }
            panic!("switch {label:?} not found inside SettingsPage::general-scroll");
        };

        scroll_switch("Deadchaps").invoke_accessible_default_action();
        run_until(&app, Duration::from_millis(50), |_| false);
        assert!(!st.get_show_deadchaps());
        assert!(button_named(&app, "Deadchaps").is_none());
        assert!(button_named(&app, "Deadlock Labs").is_some());

        scroll_switch("Tracker profile links").invoke_accessible_default_action();
        run_until(&app, Duration::from_millis(50), |_| false);
        assert!(!st.get_tracker_ready());
        assert!(button_named(&app, "Deadlock Labs").is_none());

        // Sidebar section switches independently hide Crosshair, CompLock, and Performance.
        for label in ["Crosshair", "CompLock", "Gameinfo.gi"] {
            assert!(tab_named(&app, label).is_some(), "{label} initially shown");
            scroll_switch(label).invoke_accessible_default_action();
            run_until(&app, Duration::from_millis(50), |_| false);
            assert!(
                tab_named(&app, label).is_none(),
                "{label} hidden from sidebar"
            );
        }
        // Re-enable Performance and pick it as the startup section.
        scroll_switch("Gameinfo.gi").invoke_accessible_default_action();
        run_until(&app, Duration::from_millis(50), |_| false);
        assert!(tab_named(&app, "Gameinfo.gi").is_some());

        let perf_pos = st
            .get_startup_options()
            .iter()
            .position(|o| o.as_str() == "Gameinfo.gi")
            .expect("Performance in startup options");
        st.invoke_select_startup(perf_pos as i32);

        let check_saved = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            let loaded = core_settings::load_from(&check_saved);
            loaded.startup_screen == StartupScreen::Performance
                && loaded.hidden.crosshair
                && loaded.hidden.complock
                && !loaded.hidden.performance
                && loaded.hidden.tracker_links
                && loaded.tracker.hide_deadchaps
        }));

        // Fresh App starts directly on the persisted startup section.
        let reloaded = core_settings::load_from(&settings_path);
        let app2 = App::new().expect("app2");
        activate_screen(
            &app2,
            settings::screen_for(reloaded.effective_startup_screen()),
        );
        assert_eq!(app2.get_screen(), Screen::Performance);

        // Re-detect accounts button re-runs account discovery.
        let before_detect = discover_calls.load(std::sync::atomic::Ordering::SeqCst);
        let check_discover = discover_calls.clone();
        click_general_btn("Re-scan Steam");
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            check_discover.load(std::sync::atomic::Ordering::SeqCst) > before_detect
        }));

        // Updates card lives in Settings, displays Shiv's version, and lets users toggle auto checks.
        assert!(st.get_auto_check_updates());
        assert!(
            scroll_to_button(&app, "SettingsPage::general-scroll", "Check for updates").is_valid()
        );
        assert!(
            ElementHandle::find_by_accessible_label(&app, &format!("Shiv version {expected_ver}"))
                .next()
                .is_some(),
            "version label in Settings Updates card"
        );
        scroll_switch("Check for Shiv updates automatically").invoke_accessible_default_action();
        let check_updates_off = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            !core_settings::load_from(&check_updates_off).auto_check_updates
        }));
        scroll_switch("Check for Shiv updates automatically").invoke_accessible_default_action();
        let check_updates_on = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            core_settings::load_from(&check_updates_on).auto_check_updates
        }));

        // Detected install path & custom Deadlock path override (plus validation and reset).
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            !a.global::<SettingsState>()
                .get_detected_game_path()
                .is_empty()
        }));
        st.set_game_path_input(dir.path().join("missing").to_string_lossy().as_ref().into());
        click_general_btn("Save path");
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            !a.global::<SettingsState>().get_game_path_error().is_empty()
        }));
        assert!(!st.get_has_game_path_override());

        st.set_game_path_input(custom_root.to_string_lossy().as_ref().into());
        click_general_btn("Save path");
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            let s = a.global::<SettingsState>();
            s.get_has_game_path_override() && s.get_game_path_error().is_empty()
        }));
        click_general_btn("Use detected path");
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            !a.global::<SettingsState>().get_has_game_path_override()
        }));
        set_game_root_override(None);

        // NSFW default toggle persists cleanly.
        scroll_switch("Show NSFW mods by default").invoke_accessible_default_action();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<SettingsState>().get_show_nsfw_by_default()
        }));
        let check_nsfw_saved = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            core_settings::load_from(&check_nsfw_saved).show_nsfw_by_default
        }));
        scroll_switch("Show NSFW mods by default").invoke_accessible_default_action();

        // Hiding the chosen startup section falls back to Browse.
        scroll_switch("Gameinfo.gi").invoke_accessible_default_action();
        let check_fallback = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            let loaded = core_settings::load_from(&check_fallback);
            loaded.hidden.performance && loaded.startup_screen == StartupScreen::Browse
        }));

        // Top bar layout option (#104): switches navigation, trackers, and Launch
        // controls to the top bar, persists across restarts, and switches back.
        assert!(!st.get_top_bar_layout());
        assert_eq!(st.get_nav_layout_index(), 0);
        st.invoke_select_nav_layout(1);
        assert!(st.get_top_bar_layout());
        assert_eq!(st.get_nav_layout_index(), 1);
        run_until(&app, Duration::from_millis(50), |_| false);
        assert_eq!(
            ElementHandle::find_by_accessible_label(&app, "Installed")
                .filter(|e| e.accessible_role() == Some(AccessibleRole::Tab))
                .count(),
            1,
            "top-bar mode renders exactly one tab per section"
        );
        assert!(button_named(&app, "Launch").is_some());
        let installed_tab = tab_named(&app, "Installed").expect("top-bar Installed tab");
        installed_tab.invoke_accessible_default_action();
        assert_eq!(app.get_screen(), Screen::Installed);
        run_until(&app, Duration::from_millis(50), |_| false);
        let tab_pos = installed_tab.absolute_position();
        let tab_size = installed_tab.size();
        let label_el = installed_tab
            .query_descendants()
            .match_id("TopNavItem::label-text")
            .find_first()
            .expect("TopNavItem::label-text");
        let left_pad = label_el.absolute_position().x - tab_pos.x;
        let right_pad =
            (tab_pos.x + tab_size.width) - (label_el.absolute_position().x + label_el.size().width);
        assert!(
            left_pad >= 11.0 && right_pad >= 11.0 && (left_pad - right_pad).abs() <= 1.5,
            "expected symmetric tab padding >= 11px, got left={left_pad} right={right_pad} tab_w={} label_w={}",
            tab_size.width,
            label_el.size().width,
        );
        let underline_el = installed_tab
            .query_descendants()
            .match_id("TopNavItem::underline")
            .find_first()
            .expect("TopNavItem::underline");
        assert!(
            (underline_el.absolute_position().x - tab_pos.x).abs() <= 0.5
                && (underline_el.size().width - tab_size.width).abs() <= 0.5,
            "expected full-width underline, got x={} w={} vs tab x={} w={}",
            underline_el.absolute_position().x,
            underline_el.size().width,
            tab_pos.x,
            tab_size.width,
        );
        let hit_el = installed_tab
            .query_descendants()
            .match_id("TopNavItem::ta")
            .find_first()
            .expect("TopNavItem::ta");
        assert!(
            (hit_el.absolute_position().x - tab_pos.x).abs() <= 0.5
                && (hit_el.absolute_position().y - tab_pos.y).abs() <= 0.5
                && (hit_el.size().width - tab_size.width).abs() <= 0.5
                && (hit_el.size().height - tab_size.height).abs() <= 0.5,
            "expected hit area matching tab box, got {:?} {:?} vs {:?} {:?}",
            hit_el.absolute_position(),
            hit_el.size(),
            tab_pos,
            tab_size,
        );

        let check_top_bar = settings_path.clone();
        assert!(run_until(&app, Duration::from_secs(5), move |_| {
            core_settings::load_from(&check_top_bar).nav_layout == core_settings::NavLayout::TopBar
        }));

        let reloaded = core_settings::load_from(&settings_path);
        let app2 = App::new().expect("app2");
        settings::attach_with(
            &app2,
            reloaded.clone(),
            settings::Deps {
                settings_path: Some(settings_path.clone()),
                discover_accounts: Arc::new(Vec::new),
                detect_game: Arc::new(|| Err(shiv_core::game::GameError::NotFound)),
                opener: Arc::new(|_| Ok(())),
            },
        );
        activate_screen(
            &app2,
            settings::screen_for(reloaded.effective_startup_screen()),
        );
        assert!(app2.global::<SettingsState>().get_top_bar_layout());

        app2.global::<SettingsState>().invoke_select_nav_layout(0);
        assert!(!app2.global::<SettingsState>().get_top_bar_layout());
        assert_eq!(app2.global::<SettingsState>().get_nav_layout_index(), 0);
        let check_sidebar = settings_path.clone();
        assert!(run_until(&app2, Duration::from_secs(5), move |_| {
            core_settings::load_from(&check_sidebar).nav_layout == core_settings::NavLayout::Sidebar
        }));
    }

    fn clipboard_url_flow() {
        use std::sync::{Arc, Mutex};

        let api = detail_api();
        let deadlocker = tiny_http::Server::http("127.0.0.1:0").expect("deadlocker stub");
        let deadlocker_url = format!("http://{}", deadlocker.server_addr().to_ip().expect("ip"));
        std::thread::spawn(move || {
            for req in deadlocker.incoming_requests() {
                let resp = if req.url() == "/mods/mod_5" {
                    tiny_http::Response::from_string(
                        r#"{"mod":{"mod_link":"https://gamebanana.com/mods/5"}}"#,
                    )
                } else {
                    tiny_http::Response::from_string("not found").with_status_code(404)
                };
                let _ = req.respond(resp);
            }
        });

        let clip_text: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let reader_slot = clip_text.clone();
        let set_clip = |value: Option<&str>| {
            *clip_text.lock().unwrap() = value.map(str::to_owned);
        };

        let app = App::new().expect("app");
        let _cache = browse::attach(&app, &api);
        clipboard::attach_with(
            &app,
            Arc::new(move || reader_slot.lock().unwrap().clone()),
            Some(deadlocker_url),
        );
        app.show().expect("show");

        let ready = |a: &App| a.global::<BrowseState>().get_load_state() == LoadState::Ready;
        assert!(run_until(&app, Duration::from_secs(20), ready));

        app.set_screen(Screen::Installed);
        assert!(!app.global::<LocalInstallState>().get_open());
        assert!(!app.global::<BrowseState>().get_detail_open());

        // Plain text and unsupported URLs do nothing.
        for ignored in [
            "just plain clipboard text",
            "https://example.com/not-a-mod",
            "https://gamebanana.com/tools/999",
        ] {
            set_clip(Some(ignored));
            clipboard::window_focused();
            run_until(&app, Duration::from_millis(80), |_| false);
            assert_eq!(app.get_screen(), Screen::Installed, "{ignored}");
            assert!(!app.global::<BrowseState>().get_detail_open(), "{ignored}");
            assert!(!app.global::<LocalInstallState>().get_open(), "{ignored}");
        }

        // GameBanana mod URL opens mod details directly without opening LocalInstallDialog.
        set_clip(Some("https://gamebanana.com/mods/5"));
        clipboard::window_focused();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_detail_open()
        }));
        assert_eq!(app.get_screen(), Screen::Browse);
        assert!(!app.global::<LocalInstallState>().get_open());
        assert_eq!(
            app.global::<BrowseState>().get_detail().name.as_str(),
            "Gallery Mod"
        );
        assert!(
            ElementHandle::find_by_accessible_label(&app, "Back")
                .next()
                .is_some()
        );

        // Dismiss returns to the previous screen.
        click(&app, "Back");
        assert!(!app.global::<BrowseState>().get_detail_open());
        assert_eq!(app.get_screen(), Screen::Installed);

        // Regaining focus with the exact same clipboard URL does not re-open details.
        clipboard::window_focused();
        run_until(&app, Duration::from_millis(80), |_| false);
        assert!(!app.global::<BrowseState>().get_detail_open());
        assert_eq!(app.get_screen(), Screen::Installed);

        // Deadlocker mod URL resolves off the event loop and opens the mod details.
        set_clip(Some("https://deadlocker.net/mod/mod_5"));
        clipboard::window_focused();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_detail_open()
        }));
        assert_eq!(
            app.global::<BrowseState>().get_detail().name.as_str(),
            "Gallery Mod"
        );
        click(&app, "Back");
        assert_eq!(app.get_screen(), Screen::Installed);

        // Same deadlocker URL on next focus is not repeated.
        clipboard::window_focused();
        run_until(&app, Duration::from_millis(80), |_| false);
        assert!(!app.global::<BrowseState>().get_detail_open());

        // DMM 1-click link opens the mod details directly too.
        set_clip(Some("dlmm:https://gamebanana.com/dl/999,mod,5"));
        clipboard::window_focused();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            a.global::<BrowseState>().get_detail_open()
        }));
        click(&app, "Back");
        assert_eq!(app.get_screen(), Screen::Installed);

        // An open modal dialog (e.g. Install a mod) is never hijacked by focus detection.
        app.global::<LocalInstallState>().set_open(true);
        set_clip(Some("https://gamebanana.com/mods/6"));
        clipboard::window_focused();
        run_until(&app, Duration::from_millis(80), |_| false);
        assert!(!app.global::<BrowseState>().get_detail_open());
        assert!(app.global::<LocalInstallState>().get_open());
        app.global::<LocalInstallState>().set_open(false);
    }

    #[test]
    fn serial_writer_keeps_latest_generation() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("state.txt");
        let writer = SerialWriter::new();
        let started = Arc::new(std::sync::Barrier::new(2));
        let release_first = Arc::new(std::sync::Barrier::new(2));
        let skipped_ran = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();

        let p1 = path.clone();
        let s1 = Arc::clone(&started);
        let r1 = Arc::clone(&release_first);
        assert!(writer.spawn_save(
            "test-serial-1",
            move || {
                s1.wait();
                r1.wait();
                std::fs::write(&p1, "stale").map_err(|e| e.to_string())
            },
            |e| panic!("unexpected err: {e}"),
        ));

        started.wait();

        // While gen 1 holds the lock, queue gen 2 (superseded) and gen 3 ("fresh").
        let sr = Arc::clone(&skipped_ran);
        assert!(writer.spawn_save(
            "test-serial-2",
            move || {
                sr.store(true, Ordering::SeqCst);
                Ok(())
            },
            |e| panic!("unexpected err: {e}"),
        ));

        let p3 = path.clone();
        let tx3 = tx.clone();
        assert!(writer.spawn_save(
            "test-serial-3",
            move || {
                let res = std::fs::write(&p3, "fresh").map_err(|e| e.to_string());
                let _ = tx3.send(());
                res
            },
            |e| panic!("unexpected err: {e}"),
        ));

        release_first.wait();
        rx.recv_timeout(Duration::from_secs(5))
            .expect("gen 3 wrote");
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        assert!(writer.spawn_save(
            "test-serial-4",
            move || {
                let _ = done_tx.send(());
                Ok(())
            },
            |e| panic!("unexpected err: {e}"),
        ));
        done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("barrier flushed");
        assert!(
            !skipped_ran.load(Ordering::SeqCst),
            "superseded write skipped"
        );
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "fresh");
    }

    fn local_pak_contents_flow() {
        use shiv_core::game::GamePaths;
        use std::sync::Arc;

        let root = tempfile::tempdir().expect("tempdir");
        let paths = GamePaths::from_root(root.path().to_path_buf());
        std::fs::create_dir_all(&paths.addons).expect("addons");
        let src = root.path().join("src");
        std::fs::create_dir_all(src.join("scripts")).expect("scripts");
        std::fs::write(src.join("addoninfo.txt"), b"\"AddonInfo\" {}\n").expect("addoninfo");
        std::fs::write(src.join("scripts/heroes.vdata_c"), b"DATA").expect("vdata");
        let packed = paths.addons.join("pak03_dir.vpk");
        vpkmanager::pack_directory(&src, &packed).expect("pack");
        std::fs::rename(&packed, paths.addons.join("pak03_dir.vpk.disabled")).expect("disable");

        let app = App::new().expect("app");
        app.show().expect("show");
        let locate_root = paths.clone();
        let browse_locate: installed::Locate = Arc::new(move || Ok(locate_root.clone()));
        let installed_deps = installed::Deps {
            locate: browse_locate.clone(),
            running: Arc::new(|| false),
            download: Arc::new(|_, _| Err("unused".into())),
            pack: Arc::new(pack_store::PackStore::baked()),
        };
        let stub = tiny_http::Server::http("127.0.0.1:0").expect("stub");
        let api_url = format!("http://{}", stub.server_addr().to_ip().expect("ip"));
        std::thread::spawn(move || {
            for req in stub.incoming_requests() {
                let _ = req.respond(tiny_http::Response::from_string("[]"));
            }
        });
        let cache = browse::attach_with(&app, &api_url, &browse_locate);
        detail_tabs::attach_with(&app, shiv_api::GameBananaClient::new(&api_url));
        installed::attach_with(&app, cache, installed_deps);

        app.set_screen(Screen::Installed);
        app.global::<InstalledState>().invoke_refresh();
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            let s = a.global::<InstalledState>();
            s.get_load_state() == LoadState::Ready && s.get_rows().row_count() == 1
        }));

        app.global::<InstalledState>()
            .invoke_open_detail("pak03_dir.vpk".into());
        assert!(run_until(&app, Duration::from_secs(5), |a| {
            let b = a.global::<BrowseState>();
            b.get_detail_open() && b.get_pak_load() == TabLoad::Ready
        }));

        let browse_state = app.global::<BrowseState>();
        assert_eq!(app.get_screen(), Screen::Browse);
        assert_eq!(browse_state.get_detail_tab(), 4);
        assert!(browse_state.get_detail_installed());
        assert!(!browse_state.get_detail_has_remote_tabs());
        assert!(!browse_state.get_detail_has_changelog());
        assert_eq!(browse_state.get_pak_rows().row_count(), 4);
        assert_eq!(
            browse_state
                .get_pak_rows()
                .row_data(0)
                .unwrap()
                .label
                .as_str(),
            "pak03_dir.vpk (disabled)"
        );

        browse_state.invoke_pak_filter_edited("vdata".into());
        assert_eq!(browse_state.get_pak_rows().row_count(), 3);
        assert_eq!(
            browse_state.get_pak_summary().as_str(),
            "Showing 1 of 2 files"
        );
    }
}
