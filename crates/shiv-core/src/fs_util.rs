use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn sibling_temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    path.with_file_name(format!(
        ".{name}.shiv-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

/// Strategy used by [`clone_or_link`] to materialize a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkStrategy {
    Reflink,
    Hardlink,
    Copy,
}

/// Write `bytes` to `path` via a unique sibling temporary file, flushing and
/// renaming into place. On any error the temporary file is removed.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_with_permissions(path, bytes, None)
}

/// Like [`write_atomic`], applying `permissions` to the temporary file before
/// renaming into place.
pub(crate) fn write_atomic_with_permissions(
    path: &Path,
    bytes: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    let tmp = sibling_temp_path(path);
    let written = (|| -> io::Result<()> {
        let mut file = File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(perms) = permissions {
            fs::set_permissions(&tmp, perms)?;
        }
        Ok(())
    })();
    if let Err(e) = written {
        let _ = remove_file_readonly(&tmp);
        return Err(e);
    }
    commit_temp_file(&tmp, path)
}

#[cfg(target_os = "linux")]
fn try_reflink(src: &Path, tmp: &Path) -> io::Result<bool> {
    use std::os::fd::AsRawFd;

    let src_file = File::open(src)?;
    let dst_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)?;
    // SAFETY: `dst_file` and `src_file` are valid open file descriptors for this ioctl.
    let rc = unsafe { libc::ioctl(dst_file.as_raw_fd(), libc::FICLONE, src_file.as_raw_fd()) };
    if rc == 0 {
        drop(dst_file);
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    drop(dst_file);
    let _ = fs::remove_file(tmp);
    match err.raw_os_error() {
        Some(
            libc::EOPNOTSUPP
            | libc::EXDEV
            | libc::EINVAL
            | libc::ENOSYS
            | libc::ENOTTY
            | libc::EPERM,
        ) => Ok(false),
        _ => Err(err),
    }
}

#[cfg(target_os = "macos")]
fn try_reflink(src: &Path, tmp: &Path) -> io::Result<bool> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let src_c = CString::new(src.as_os_str().as_bytes()).map_err(|_| {
        io::Error::new(io::ErrorKind::InvalidInput, "source path contains NUL byte")
    })?;
    let tmp_c = CString::new(tmp.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "temp path contains NUL byte"))?;
    // SAFETY: `src_c` and `tmp_c` are valid NUL-terminated C strings for the call.
    let rc = unsafe { libc::clonefile(src_c.as_ptr(), tmp_c.as_ptr(), 0) };
    if rc == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    let _ = fs::remove_file(tmp);
    match err.raw_os_error() {
        Some(libc::ENOTSUP | libc::EOPNOTSUPP | libc::EXDEV | libc::ENOSYS | libc::EINVAL) => {
            Ok(false)
        }
        _ => Err(err),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "matches fallible signature of Linux/macOS try_reflink implementations"
)]
fn try_reflink(_src: &Path, _tmp: &Path) -> io::Result<bool> {
    Ok(false)
}

#[cfg(windows)]
mod win_posix {
    use std::ffi::c_void;
    use std::fs;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const INVALID_HANDLE_VALUE: *mut c_void = std::ptr::without_provenance_mut(usize::MAX);

    const FILE_DISPOSITION_INFO_EX: i32 = 21;
    const FILE_RENAME_INFO_EX: i32 = 22;

    const FILE_DISPOSITION_DELETE: u32 = 0x0000_0001;
    const FILE_DISPOSITION_POSIX_SEMANTICS: u32 = 0x0000_0002;
    const FILE_DISPOSITION_IGNORE_READONLY_ATTRIBUTE: u32 = 0x0000_0010;

    const FILE_RENAME_REPLACE_IF_EXISTS: u32 = 0x0000_0001;
    const FILE_RENAME_POSIX_SEMANTICS: u32 = 0x0000_0002;
    const FILE_RENAME_IGNORE_READONLY_ATTRIBUTE: u32 = 0x0000_0040;

    const ERROR_INVALID_FUNCTION: i32 = 1;
    const ERROR_NOT_SUPPORTED: i32 = 50;
    const ERROR_INVALID_PARAMETER: i32 = 87;

    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> *mut c_void;
        fn SetFileInformationByHandle(
            h_file: *mut c_void,
            file_information_class: i32,
            lp_file_information: *const c_void,
            dw_buffer_size: u32,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    struct WinHandle(*mut c_void);

    impl Drop for WinHandle {
        fn drop(&mut self) {
            // SAFETY: `self.0` is an open handle from `CreateFileW` closed once here.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    fn open_delete_handle(path: &Path) -> io::Result<WinHandle> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: `wide` is NUL-terminated UTF-16 and outlives `CreateFileW`.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                DELETE,
                FILE_SHARE_ALL,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        Ok(WinHandle(handle))
    }

    fn is_unsupported_info_ex(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error(),
            Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
        )
    }

    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "Windows-only fallback clearing FILE_ATTRIBUTE_READONLY"
    )]
    pub(super) fn clear_readonly_attribute(path: &Path) {
        if let Ok(meta) = fs::symlink_metadata(path) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                let _ = fs::set_permissions(path, perms);
            }
        }
    }

    /// Unlink a read-only file via `FileDispositionInfoEx` without stripping
    /// `FILE_ATTRIBUTE_READONLY` from hardlinked siblings; returns `Ok(false)`
    /// when the OS/FS rejects `FileDispositionInfoEx`.
    pub(super) fn try_dispose_readonly_ex(path: &Path) -> io::Result<bool> {
        #[repr(C)]
        struct FileDispositionInfoEx {
            flags: u32,
        }

        let handle = open_delete_handle(path)?;
        let info = FileDispositionInfoEx {
            flags: FILE_DISPOSITION_DELETE
                | FILE_DISPOSITION_POSIX_SEMANTICS
                | FILE_DISPOSITION_IGNORE_READONLY_ATTRIBUTE,
        };
        let size = u32::try_from(std::mem::size_of::<FileDispositionInfoEx>()).unwrap_or(u32::MAX);
        // SAFETY: `handle.0` has `DELETE` access and `info` is valid for `size` bytes.
        let ok = unsafe {
            SetFileInformationByHandle(
                handle.0,
                FILE_DISPOSITION_INFO_EX,
                (&raw const info).cast(),
                size,
            )
        };
        if ok != 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if is_unsupported_info_ex(&err) {
            return Ok(false);
        }
        Err(err)
    }

    /// Rename `tmp` over a read-only `dst` via `FileRenameInfoEx` without
    /// mutating shared MFT attributes; returns `Ok(false)` when unsupported.
    pub(super) fn try_rename_readonly_ex(tmp: &Path, dst: &Path) -> io::Result<bool> {
        #[repr(C)]
        struct FileRenameInfoHeader {
            flags: u32,
            root_directory: *mut c_void,
            file_name_length: u32,
            file_name: [u16; 1],
        }

        let abs_dst = std::path::absolute(dst)?;
        let wide: Vec<u16> = abs_dst.as_os_str().encode_wide().collect();
        if wide.is_empty() || wide.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination path is empty or contains NUL",
            ));
        }
        let name_bytes = u32::try_from(wide.len() * 2).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "destination path is too long")
        })?;
        let name_offset = std::mem::offset_of!(FileRenameInfoHeader, file_name);
        let total_bytes =
            (name_offset + (wide.len() + 1) * 2).max(std::mem::size_of::<FileRenameInfoHeader>());
        let total_u32 = u32::try_from(total_bytes).map_err(|_| {
            io::Error::new(io::ErrorKind::InvalidInput, "destination path is too long")
        })?;

        let mut buf = vec![0u64; total_bytes.div_ceil(8)];
        let header = FileRenameInfoHeader {
            flags: FILE_RENAME_REPLACE_IF_EXISTS
                | FILE_RENAME_POSIX_SEMANTICS
                | FILE_RENAME_IGNORE_READONLY_ATTRIBUTE,
            root_directory: std::ptr::null_mut(),
            file_name_length: name_bytes,
            file_name: [0],
        };
        let name_offset_units = name_offset / 2;
        // SAFETY: `buf` is 8-byte aligned and sized for `FileRenameInfoHeader` plus `wide`.
        unsafe {
            std::ptr::write(buf.as_mut_ptr().cast::<FileRenameInfoHeader>(), header);
            let dst_units = buf.as_mut_ptr().cast::<u16>().add(name_offset_units);
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst_units, wide.len());
        }

        let handle = open_delete_handle(tmp)?;
        // SAFETY: `handle.0` has `DELETE` access and `buf` holds `total_bytes` valid bytes.
        let ok = unsafe {
            SetFileInformationByHandle(
                handle.0,
                FILE_RENAME_INFO_EX,
                buf.as_ptr().cast(),
                total_u32,
            )
        };
        if ok != 0 {
            return Ok(true);
        }
        let err = io::Error::last_os_error();
        if is_unsupported_info_ex(&err) {
            return Ok(false);
        }
        Err(err)
    }
}

fn rename_replacing_readonly(tmp: &Path, dst: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        match fs::rename(tmp, dst) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                if win_posix::try_rename_readonly_ex(tmp, dst)? {
                    return Ok(());
                }
                win_posix::clear_readonly_attribute(dst);
                fs::rename(tmp, dst)
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(not(windows))]
    {
        fs::rename(tmp, dst)
    }
}

fn commit_temp_file(tmp: &Path, dst: &Path) -> io::Result<()> {
    if let Err(err) = rename_replacing_readonly(tmp, dst) {
        let _ = remove_file_readonly(tmp);
        return Err(err);
    }
    Ok(())
}

/// Materialize `src` at `dst` using the cheapest atomic strategy available
/// (`Reflink` -> `Hardlink` -> `Copy`) via a sibling temporary file so `dst`
/// is never half-written.
pub(crate) fn clone_or_link(src: &Path, dst: &Path) -> io::Result<LinkStrategy> {
    let tmp = sibling_temp_path(dst);
    if try_reflink(src, &tmp)? {
        commit_temp_file(&tmp, dst)?;
        return Ok(LinkStrategy::Reflink);
    }

    match fs::hard_link(src, &tmp) {
        Ok(()) => {
            commit_temp_file(&tmp, dst)?;
            return Ok(LinkStrategy::Hardlink);
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Err(err),
        Err(_) => {
            let _ = remove_file_readonly(&tmp);
        }
    }

    if let Err(err) = fs::copy(src, &tmp) {
        let _ = remove_file_readonly(&tmp);
        return Err(err);
    }
    commit_temp_file(&tmp, dst)?;
    Ok(LinkStrategy::Copy)
}

/// Mark `path` read-only (`0o444` on Unix; `readonly` attribute on Windows).
pub(crate) fn set_readonly_file(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to mark symlink read-only",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o444))
    }
    #[cfg(not(unix))]
    {
        let mut perms = meta.permissions();
        perms.set_readonly(true);
        fs::set_permissions(path, perms)
    }
}

/// Remove `path`, bypassing a Windows read-only attribute via POSIX
/// disposition semantics (preserving hardlinked siblings' attributes).
pub(crate) fn remove_file_readonly(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                if win_posix::try_dispose_readonly_ex(path)? {
                    return Ok(());
                }
                win_posix::clear_readonly_attribute(path);
                fs::remove_file(path)
            }
            Err(err) => Err(err),
        }
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// True when `a` and `b` refer to the same regular file inode on Unix.
///
/// Returns `false` for missing files, symlinks, non-hardlinked copies/reflinks,
/// and non-Unix platforms so callers fall back to size/mtime/hash checks.
pub(crate) fn same_file_identity(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (Ok(meta_a), Ok(meta_b)) = (fs::symlink_metadata(a), fs::symlink_metadata(b)) else {
            return false;
        };
        meta_a.is_file()
            && meta_b.is_file()
            && meta_a.dev() == meta_b.dev()
            && meta_a.ino() == meta_b.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = (a, b);
        false
    }
}

/// The file a symlink points at. A path that is not a symlink is returned
/// unchanged, so a later rename replaces that file and not the link.
pub(crate) fn resolve_file(path: &Path) -> io::Result<PathBuf> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(path),
        Ok(_) => Ok(path.to_path_buf()),
        Err(error) => Err(error),
    }
}

/// Open `path` for reading only if it resolves directly to a regular file
/// without following a final symlink or blocking on special files.
///
/// # Errors
///
/// Returns an [`io::Error`] when `path` does not exist, is a symlink/FIFO/directory,
/// or cannot be opened.
pub fn open_regular_untrusted(path: &Path) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt;

        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;

        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?
    };
    #[cfg(not(any(unix, windows)))]
    let file = {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_type().is_symlink() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "symlink refused",
            ));
        }
        File::open(path)?
    };

    let meta = file.metadata()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    Ok(file)
}

/// Read at most `max_bytes` from `path` after verifying via [`open_regular_untrusted`]
/// that it is a regular non-symlink file.
///
/// # Errors
///
/// Returns [`io::ErrorKind::InvalidData`] if the file exceeds `max_bytes`, or
/// any I/O error from opening or reading.
pub fn read_regular_bytes_limited(path: &Path, max_bytes: usize) -> io::Result<Vec<u8>> {
    let file = open_regular_untrusted(path)?;
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() > max_bytes {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "file exceeds byte limit",
        ));
    }
    Ok(bytes)
}

/// Read at most `max_bytes` of UTF-8 text from `path` via [`read_regular_bytes_limited`].
///
/// # Errors
///
/// Returns [`io::ErrorKind::InvalidData`] if the file exceeds `max_bytes` or is
/// not valid UTF-8, or any I/O error from opening or reading.
pub fn read_regular_string_limited(path: &Path, max_bytes: usize) -> io::Result<String> {
    let bytes = read_regular_bytes_limited(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Verify that a sibling temporary file can be created and removed in `path`'s
/// parent directory without touching `path`.
#[cfg(windows)]
pub(crate) fn probe_writable_dir(path: &Path) -> io::Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(
        ".{name}.shiv-probe-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)?;
    drop(file);
    let _ = fs::remove_file(&tmp);
    Ok(())
}

/// True when `name` is a single safe path component (no separators, `..`,
/// `.`, NUL bytes, or control characters).
pub(crate) fn is_plain_filename(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', '\0']) || name.chars().any(char::is_control) {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(c)), None) if c == name
    )
}

/// Strip Windows verbatim (`\\?\`, `\??\`) prefixes while normalizing UNC paths.
pub(crate) fn strip_windows_verbatim(path: &Path) -> PathBuf {
    let Some(raw) = path.to_str() else {
        return path.to_path_buf();
    };
    if let Some(unc) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\??\UNC\"))
    {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix(r"\??\"))
    {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

/// True when `meta` describes a directory symlink or Windows NTFS junction point.
pub(crate) fn is_dir_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || ((meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 && meta.is_dir())
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Remove a directory link without deleting the target directory's contents.
pub(crate) fn remove_dir_link(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        fs::remove_dir(path)
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// Recursively remove `dir`, clearing read-only attributes on Windows and unlinking
/// directory symlinks/junctions without following them.
pub(crate) fn remove_dir_all_readonly(dir: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if is_dir_link(&meta) {
        return remove_dir_link(dir);
    }
    if !meta.is_dir() {
        return remove_file_readonly(dir);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let child_meta = fs::symlink_metadata(&path)?;
        if is_dir_link(&child_meta) {
            remove_dir_link(&path)?;
        } else if child_meta.is_dir() {
            remove_dir_all_readonly(&path)?;
        } else {
            remove_file_readonly(&path)?;
        }
    }
    fs::remove_dir(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_windows_verbatim_handles_drive_and_nt_prefixes() {
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\\?\C:\Games\Deadlock")),
            Path::new(r"C:\Games\Deadlock")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\??\D:\Mod")),
            Path::new(r"D:\Mod")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\\?\UNC\nas\share\mods")),
            Path::new(r"\\nas\share\mods")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new("/home/user/deadlock")),
            Path::new("/home/user/deadlock")
        );
    }

    #[cfg(unix)]
    #[test]
    fn remove_dir_link_unlinks_symlink_without_touching_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("addons");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("pak01_dir.vpk"), b"vpk").unwrap();

        std::os::unix::fs::symlink(&target, &link).unwrap();
        let meta = fs::symlink_metadata(&link).unwrap();
        assert!(is_dir_link(&meta));
        assert!(link.join("pak01_dir.vpk").is_file());

        remove_dir_link(&link).unwrap();
        assert!(!link.exists());
        assert!(target.join("pak01_dir.vpk").is_file());
    }

    #[test]
    fn read_regular_string_limited_enforces_cap() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("ok.txt");
        fs::write(&p, b"hello").unwrap();
        assert_eq!(read_regular_string_limited(&p, 5).unwrap(), "hello");
        assert!(read_regular_bytes_limited(&p, 4).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn open_regular_untrusted_rejects_symlink_and_directory() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.txt");
        let link = dir.path().join("link.txt");
        fs::write(&target, b"secret").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert!(open_regular_untrusted(&target).is_ok());
        assert!(open_regular_untrusted(&link).is_err());
        assert!(open_regular_untrusted(dir.path()).is_err());
    }

    #[test]
    fn clone_or_link_preserves_bytes_and_uses_zero_copy_on_local_fs() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("vault.vpk");
        let dst = dir.path().join("pak01_dir.vpk");
        fs::write(&src, b"vpk-blob-contents").unwrap();
        set_readonly_file(&src).unwrap();

        let strategy = clone_or_link(&src, &dst).unwrap();
        assert!(matches!(
            strategy,
            LinkStrategy::Reflink | LinkStrategy::Hardlink
        ));
        assert_eq!(fs::read(&dst).unwrap(), b"vpk-blob-contents");
        #[cfg(unix)]
        assert_eq!(
            same_file_identity(&src, &dst),
            strategy == LinkStrategy::Hardlink
        );

        let other = dir.path().join("other.vpk");
        fs::write(&other, b"updated-vpk-contents").unwrap();
        clone_or_link(&other, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"updated-vpk-contents");
        assert_eq!(fs::read(&src).unwrap(), b"vpk-blob-contents");
        assert!(fs::metadata(&src).unwrap().permissions().readonly());
    }

    #[test]
    fn clone_or_link_missing_source_fails_without_leaving_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing.vpk");
        let dst = dir.path().join("dst.vpk");

        assert!(clone_or_link(&missing, &dst).is_err());
        assert!(!dst.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn set_readonly_file_blocks_write_and_remove_file_readonly_unlinks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blob.vpk");
        fs::write(&path, b"immutable").unwrap();

        set_readonly_file(&path).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());

        remove_file_readonly(&path).unwrap();
        assert!(!path.exists());

        #[cfg(unix)]
        {
            let target = dir.path().join("target.vpk");
            let link = dir.path().join("link.vpk");
            fs::write(&target, b"target").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(set_readonly_file(&link).is_err());
            assert!(!fs::metadata(&target).unwrap().permissions().readonly());
        }
    }

    #[test]
    fn write_atomic_over_hardlinked_destination_preserves_readonly_source() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("vault-blob.vpk");
        let dst = dir.path().join("pak01_dir.vpk");
        fs::write(&src, b"vault-original").unwrap();
        set_readonly_file(&src).unwrap();
        fs::hard_link(&src, &dst).unwrap();
        #[cfg(unix)]
        assert!(same_file_identity(&src, &dst));

        write_atomic(&dst, b"new-content").unwrap();

        assert_eq!(fs::read(&dst).unwrap(), b"new-content");
        assert_eq!(fs::read(&src).unwrap(), b"vault-original");
        assert!(fs::metadata(&src).unwrap().permissions().readonly());
        #[cfg(unix)]
        assert!(!same_file_identity(&src, &dst));
    }

    #[test]
    fn hardlinked_readonly_dst_replace_and_remove_preserve_source_readonly() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("vault-blob.vpk");
        let other = dir.path().join("replacement.vpk");
        let dst = dir.path().join("pak01_dir.vpk");
        let dst2 = dir.path().join("pak02_dir.vpk");
        fs::write(&src, b"vault-original").unwrap();
        fs::write(&other, b"replacement-content").unwrap();
        set_readonly_file(&src).unwrap();
        fs::hard_link(&src, &dst).unwrap();
        fs::hard_link(&src, &dst2).unwrap();

        clone_or_link(&other, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"replacement-content");
        assert_eq!(fs::read(&src).unwrap(), b"vault-original");
        assert!(fs::metadata(&src).unwrap().permissions().readonly());

        remove_file_readonly(&dst2).unwrap();
        assert!(!dst2.exists());
        assert_eq!(fs::read(&src).unwrap(), b"vault-original");
        assert!(fs::metadata(&src).unwrap().permissions().readonly());
    }

    #[test]
    fn same_file_identity_rejects_copies_missing_files_and_symlinks() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.vpk");
        let b = dir.path().join("b.vpk");
        let missing = dir.path().join("missing.vpk");
        fs::write(&a, b"same-bytes").unwrap();
        fs::write(&b, b"same-bytes").unwrap();

        assert!(!same_file_identity(&a, &b));
        assert!(!same_file_identity(&a, &missing));

        #[cfg(unix)]
        {
            let link = dir.path().join("link.vpk");
            std::os::unix::fs::symlink(&a, &link).unwrap();
            assert!(!same_file_identity(&a, &link));
        }
    }

    #[test]
    fn remove_dir_all_readonly_removes_nested_readonly_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("tree");
        let nested = root.join("sub");
        fs::create_dir_all(&nested).unwrap();
        let f1 = root.join("a.vpk");
        let f2 = nested.join("b.vpk");
        fs::write(&f1, b"a").unwrap();
        fs::write(&f2, b"b").unwrap();
        set_readonly_file(&f1).unwrap();
        set_readonly_file(&f2).unwrap();

        remove_dir_all_readonly(&root).unwrap();
        assert!(!root.exists());
    }
}
