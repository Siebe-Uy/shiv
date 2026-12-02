//! Process allocator tuning, worker thread helpers, serialized disk saves,
//! and verified link/folder opening shared across Shiv frontends.

use std::any::Any;
use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// Lower glibc's mmap and trim thresholds to 64 KiB before spawning workers
/// so freed decoded thumbnails and repair buffers return directly to the OS.
pub fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes allocator tuning; it is called before any
    // other thread exists.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 64 * 1024);
    }
}

/// Return freed heap pages to the OS (glibc only keeps them otherwise).
pub fn release_freed_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases free memory held by the allocator;
    // it takes no pointers and is safe to call from any thread.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Run `work` on a named worker thread and pass its result to `done` on that
/// thread. A panic in `work` reaches `done` as `Err` with a user-facing
/// message so callers never leave busy flags stuck. Returns `false` if the
/// thread could not be started (in which case `done` is not called).
pub fn spawn_worker<T: Send + 'static>(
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

/// Format a worker panic payload into a user-facing error message.
#[must_use]
pub fn panic_text(payload: &(dyn Any + Send)) -> String {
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
pub struct SerialWriter {
    generation: Cell<u64>,
    latest: Arc<AtomicU64>,
    lock: Arc<Mutex<u64>>,
}

impl SerialWriter {
    /// Create a new generation-ordered background writer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            generation: Cell::new(0),
            latest: Arc::new(AtomicU64::new(0)),
            lock: Arc::new(Mutex::new(0)),
        }
    }

    /// Queue `work` on a named worker thread, skipping superseded snapshots and
    /// forwarding any error to `on_err`.
    pub fn spawn_save(
        &self,
        worker_name: &str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        on_err: impl FnOnce(String) + Send + 'static,
    ) -> bool {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.latest.store(generation, Ordering::Release);
        let latest = Arc::clone(&self.latest);
        let lock = Arc::clone(&self.lock);
        spawn_worker(
            worker_name,
            move || {
                if generation < latest.load(Ordering::Acquire) {
                    return Ok(());
                }
                let mut done = lock.lock().unwrap_or_else(PoisonError::into_inner);
                if generation < *done || generation < latest.load(Ordering::Acquire) {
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

impl Default for SerialWriter {
    fn default() -> Self {
        Self::new()
    }
}

/// Link-opening worker callback shared by UI controllers.
pub type LinkOpener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Validate `url` as an `https://` web link and run `opener` on a worker thread.
/// Non-https URLs are silently ignored (returning `true` so no thread-spawn error
/// banner is shown).
pub fn spawn_open_link(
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
///
/// # Errors
/// Returns an error message when the link is rejected or the OS launcher fails.
pub fn open_system_link(url: &str) -> Result<(), String> {
    shiv_core::link::open_web_link(url).map_err(|e| e.to_string())
}

/// Worker body: open an existing local folder in the OS file manager.
///
/// # Errors
/// Returns an error message when `path` is invalid or the OS file manager fails.
pub fn open_system_folder(path: &Path) -> Result<(), String> {
    shiv_core::link::open_folder(path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn spawn_worker_delivers_ok_and_catches_panics() {
        let (tx, rx) = mpsc::channel();
        assert!(spawn_worker(
            "test-ok",
            || 42u32,
            move |r| {
                let _ = tx.send(r);
            }
        ));
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), Ok(42));

        let (tx, rx) = mpsc::channel();
        assert!(spawn_worker(
            "test-panic",
            || -> u32 { panic!("boom") },
            move |r| {
                let _ = tx.send(r);
            },
        ));
        let err = rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap_err();
        assert!(err.contains("boom"), "{err}");
    }

    #[test]
    fn serial_writer_skips_superseded_saves() {
        let writer = SerialWriter::new();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let release_rx = Arc::new(Mutex::new(release_rx));
        let executed = Arc::new(Mutex::new(Vec::new()));

        let ex1 = executed.clone();
        let rx1 = release_rx.clone();
        assert!(writer.spawn_save(
            "save-1",
            move || {
                let _ = started_tx.send(());
                let _ = rx1.lock().unwrap().recv();
                ex1.lock().unwrap().push(1);
                Ok(())
            },
            |_| {},
        ));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let ex2 = executed.clone();
        assert!(writer.spawn_save(
            "save-2",
            move || {
                ex2.lock().unwrap().push(2);
                Ok(())
            },
            |_| {},
        ));

        let (done_tx, done_rx) = mpsc::channel();
        let ex3 = executed.clone();
        assert!(writer.spawn_save(
            "save-3",
            move || {
                ex3.lock().unwrap().push(3);
                let _ = done_tx.send(());
                Ok(())
            },
            |_| {},
        ));

        release_tx.send(()).unwrap();
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(*executed.lock().unwrap(), vec![1, 3]);
    }

    #[test]
    fn spawn_open_link_ignores_non_https_and_runs_https() {
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = called.clone();
        let opener: LinkOpener = Arc::new(move |_| {
            flag.store(true, Ordering::SeqCst);
            Ok(())
        });
        assert!(spawn_open_link(
            "link-skip",
            "http://example.invalid".into(),
            opener.clone(),
            |_| {}
        ));
        assert!(!called.load(Ordering::SeqCst));

        let (tx, rx) = mpsc::channel();
        let opener: LinkOpener = Arc::new(move |url| {
            let _ = tx.send(url.to_owned());
            Ok(())
        });
        assert!(spawn_open_link(
            "link-ok",
            "https://deadlockmods.app/mods/1".into(),
            opener,
            |_| {}
        ));
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            "https://deadlockmods.app/mods/1"
        );
    }
}
