//! Single-writer `InstallGuard`, `InstallPermit` capability token, and OS file locking.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use super::{InstallError, SHIV_DIR, io_err};

static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Holds the install lock until dropped: the in-process mutex, then an
/// exclusive flock on `<addons>/.shiv/lock`. The kernel drops the flock
/// if this process dies. Not reentrant: acquiring it again on the same
/// thread waits forever, so pak changes take the permit instead of
/// locking themselves. A cancel check belongs after [`acquire`](Self::acquire),
/// before the permit is used.
pub struct InstallGuard {
    #[allow(dead_code, reason = "held for RAII cross-process file lock lifetime")]
    file: Option<FileLock>,
    #[allow(dead_code, reason = "held for RAII in-process mutex lifetime")]
    guard: std::sync::MutexGuard<'static, ()>,
}

impl InstallGuard {
    /// Take the install lock for `addons`, recovering the in-process mutex
    /// if a holder panicked.
    ///
    /// # Errors
    ///
    /// [`InstallError::Io`] when the lock file cannot be created or locked.
    pub fn acquire(addons: &Path) -> Result<Self, InstallError> {
        let guard = INSTALL_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let file = Some(FileLock::acquire(addons)?);
        Ok(Self { file, guard })
    }

    /// Temporarily drop the cross-process lock handle inside `addons` while
    /// replacing a legacy `addons` link with a plain directory, keeping the
    /// in-process mutex held, then reacquire the lock on the new `addons` dir.
    ///
    /// # Errors
    ///
    /// [`InstallError::AlreadyInstalling`] or [`InstallError::Io`].
    pub(crate) fn replace_addons_dir_locked<F>(
        &mut self,
        addons: &Path,
        replace: F,
    ) -> Result<(), InstallError>
    where
        F: FnOnce() -> io::Result<()>,
    {
        self.file = None;
        if let Err(err) = replace() {
            if let Ok(restored) = FileLock::acquire(addons) {
                self.file = Some(restored);
            }
            return Err(io_err(addons)(err));
        }
        self.file = Some(FileLock::acquire(addons)?);
        Ok(())
    }

    /// Mint the proof those functions require. It dies with this guard.
    #[must_use]
    pub fn permit(&self) -> InstallPermit<'_> {
        InstallPermit { guard: &self.guard }
    }
}

/// Proof an [`InstallGuard`] is still held.
///
/// Copy, so one guard covers every pak change in its scope. No other
/// constructor exists.
#[derive(Clone, Copy)]
pub struct InstallPermit<'a> {
    #[allow(
        dead_code,
        reason = "borrows InstallGuard mutex guard for lifetime check"
    )]
    guard: &'a std::sync::MutexGuard<'static, ()>,
}

/// Exclusive flock on `<addons>/.shiv/lock`, held until drop.
struct FileLock {
    file: File,
}

impl FileLock {
    fn acquire(addons: &Path) -> Result<Self, InstallError> {
        let dir = addons.join(SHIV_DIR);
        fs::create_dir_all(&dir).map_err(io_err(&dir))?;
        let path = dir.join("lock");
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(io_err(&path))?;
        lock_exclusive(&file).map_err(|err| {
            if lock_busy(&err) {
                InstallError::AlreadyInstalling
            } else {
                io_err(&path)(err)
            }
        })?;
        Ok(Self { file })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = unlock(&self.file);
    }
}

#[cfg(unix)]
fn lock_exclusive(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    loop {
        // SAFETY: `fd` is a live descriptor of `file`. LOCK_NB returns
        // instead of waiting when another process holds the lock. The
        // descriptor stays open until drop.
        let rc = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if rc == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::Interrupted {
            continue;
        }
        return Err(err);
    }
}

#[cfg(unix)]
fn unlock(file: &File) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    // SAFETY: `fd` is the descriptor `lock_exclusive` locked.
    let rc = unsafe { flock(file.as_raw_fd(), LOCK_UN) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(unix)]
pub(super) const LOCK_EX: i32 = 2;
#[cfg(unix)]
pub(super) const LOCK_NB: i32 = 4;
#[cfg(unix)]
pub(super) const LOCK_UN: i32 = 8;

#[cfg(unix)]
fn lock_busy(err: &io::Error) -> bool {
    // EAGAIN / EWOULDBLOCK: 11 on Linux, 35 on macOS/BSD.
    err.kind() == io::ErrorKind::WouldBlock || matches!(err.raw_os_error(), Some(11 | 35))
}

#[cfg(windows)]
fn lock_busy(err: &io::Error) -> bool {
    // ERROR_LOCK_VIOLATION = 33.
    err.kind() == io::ErrorKind::WouldBlock || err.raw_os_error() == Some(33)
}

#[cfg(not(any(unix, windows)))]
fn lock_busy(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::WouldBlock
}

#[cfg(unix)]
unsafe extern "C" {
    pub(super) fn flock(fd: i32, op: i32) -> i32;
}

#[cfg(windows)]
fn lock_exclusive(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    let mut overlapped = Overlapped::default();
    // SAFETY: `handle` is a live file handle and `overlapped` outlives the call.
    // LOCKFILE_FAIL_IMMEDIATELY returns when another process holds the lock.
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle(),
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            u32::MAX,
            u32::MAX,
            &raw mut overlapped,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
fn unlock(file: &File) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    let mut overlapped = Overlapped::default();
    // SAFETY: `handle` is the file `lock_exclusive` locked; the range matches.
    let ok = unsafe {
        UnlockFileEx(
            file.as_raw_handle(),
            0,
            u32::MAX,
            u32::MAX,
            &raw mut overlapped,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(windows)]
const LOCKFILE_EXCLUSIVE_LOCK: u32 = 2;
#[cfg(windows)]
const LOCKFILE_FAIL_IMMEDIATELY: u32 = 1;

#[cfg(windows)]
#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    event: *mut core::ffi::c_void,
}

#[cfg(windows)]
impl Default for Overlapped {
    fn default() -> Self {
        Self {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            event: core::ptr::null_mut(),
        }
    }
}

#[cfg(windows)]
unsafe extern "system" {
    fn LockFileEx(
        file: *mut core::ffi::c_void,
        flags: u32,
        reserved: u32,
        low: u32,
        high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn UnlockFileEx(
        file: *mut core::ffi::c_void,
        reserved: u32,
        low: u32,
        high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
}

#[cfg(not(any(unix, windows)))]
fn lock_exclusive(_file: &File) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no cross-process install lock on this os",
    ))
}

#[cfg(not(any(unix, windows)))]
fn unlock(_file: &File) -> io::Result<()> {
    Ok(())
}
