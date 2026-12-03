//! Process allocator tuning, worker thread helpers, serialized disk saves,
//! and verified link/folder opening shared across Shiv frontends.

use std::any::Any;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

/// Lower glibc's mmap/trim thresholds to 64 KiB and bound arenas before spawning
/// workers so freed decoded thumbnails and repair buffers return promptly to the OS.
pub fn tune_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: mallopt only changes allocator tuning; it is called before any
    // other thread exists.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 64 * 1024);
        libc::mallopt(libc::M_ARENA_MAX, 2);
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

type SaveJob = (
    Box<dyn FnOnce() -> Result<(), String> + Send>,
    Box<dyn FnOnce(String) + Send>,
);

#[derive(Default)]
struct WriterSlot {
    pending: Option<SaveJob>,
    running: bool,
}

/// Serializes and coalesces background disk writes into a single pending slot
/// and at most one active writer thread so rapid edits never spawn a thread
/// per save or overwrite newer state.
pub struct SerialWriter {
    slot: Arc<Mutex<WriterSlot>>,
}

impl SerialWriter {
    /// Create a new coalesced background writer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            slot: Arc::new(Mutex::new(WriterSlot::default())),
        }
    }

    /// Queue `work` to run on the writer thread, replacing any unstarted queued
    /// save and forwarding any error to `on_err`.
    pub fn spawn_save(
        &self,
        worker_name: &str,
        work: impl FnOnce() -> Result<(), String> + Send + 'static,
        on_err: impl FnOnce(String) + Send + 'static,
    ) -> bool {
        let mut guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        guard.pending = Some((Box::new(work), Box::new(on_err)));
        if guard.running {
            return true;
        }
        guard.running = true;
        drop(guard);

        let slot = Arc::clone(&self.slot);
        let started = spawn_worker(
            worker_name,
            move || {
                loop {
                    let next = {
                        let mut guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
                        let Some(job) = guard.pending.take() else {
                            guard.running = false;
                            return;
                        };
                        job
                    };
                    let (work, on_err) = next;
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
                        .map_err(|payload| panic_text(payload.as_ref()))
                        .and_then(|r| r);
                    if let Err(err) = result {
                        on_err(err);
                    }
                }
            },
            |_| {},
        );
        if !started {
            let mut guard = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            guard.running = false;
            guard.pending = None;
        }
        started
    }
}

/// Block until process `pid` exits using Linux `pidfd_open` + `poll`, returning
/// `true` once `pid` has exited or `false` if kernel pidfd watching is unavailable.
///
/// Worker body: blocks on an external process handle, never holding any lock.
#[must_use]
pub fn wait_pid_exit(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

        let Ok(raw_pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        if raw_pid <= 0 {
            return false;
        }
        // SAFETY: `SYS_pidfd_open` takes valid scalar pid and flags `0`, returning
        // a fresh owned file descriptor on success or `-1` on error.
        let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, raw_pid, 0 as libc::c_uint) };
        if fd < 0 {
            return false;
        }
        // SAFETY: `fd` is a newly created valid file descriptor from `pidfd_open`.
        let owned = unsafe { OwnedFd::from_raw_fd(fd as std::os::fd::RawFd) };
        let mut pfd = libc::pollfd {
            fd: owned.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            // SAFETY: `pfd` points to a single initialized `pollfd` struct.
            let rc = unsafe { libc::poll(&raw mut pfd, 1, -1) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return false;
            }
            return true;
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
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
    use std::sync::atomic::Ordering;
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
