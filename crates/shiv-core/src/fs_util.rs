use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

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
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = path.with_file_name(format!(
        ".{name}.shiv-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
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
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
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

/// Build an NTFS `REPARSE_DATA_BUFFER` (`IO_REPARSE_TAG_MOUNT_POINT`) for a directory junction.
#[cfg(any(windows, test))]
pub(crate) fn encode_junction_reparse_buffer(abs_target: &str) -> io::Result<Vec<u8>> {
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const MAX_REPARSE_DATA_BUFFER_SIZE: usize = 16 * 1024;

    if abs_target.is_empty() || abs_target.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "junction target must be non-empty without NUL bytes",
        ));
    }
    let clean = strip_windows_verbatim(Path::new(abs_target));
    let print_str = clean.to_str().ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "junction target is not UTF-8")
    })?;
    let sub_str = if let Some(unc) = print_str.strip_prefix(r"\\") {
        format!(r"\??\UNC\{unc}")
    } else {
        format!(r"\??\{print_str}")
    };

    let sub_units: Vec<u16> = sub_str.encode_utf16().collect();
    let print_units: Vec<u16> = print_str.encode_utf16().collect();
    let sub_len = u16::try_from(sub_units.len() * 2).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "junction target path is too long",
        )
    })?;
    let print_len = u16::try_from(print_units.len() * 2).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "junction target path is too long",
        )
    })?;
    let reparse_data_len = 8u16
        .checked_add(sub_len)
        .and_then(|n| n.checked_add(2))
        .and_then(|n| n.checked_add(print_len))
        .and_then(|n| n.checked_add(2))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "junction target exceeds buffer",
            )
        })?;
    let total_len = 8 + usize::from(reparse_data_len);
    if total_len > MAX_REPARSE_DATA_BUFFER_SIZE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "junction reparse buffer exceeds 16 KiB limit",
        ));
    }

    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    out.extend_from_slice(&reparse_data_len.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&sub_len.to_le_bytes());
    out.extend_from_slice(&(sub_len + 2).to_le_bytes());
    out.extend_from_slice(&print_len.to_le_bytes());
    for unit in sub_units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    for unit in print_units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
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
#[cfg(any(windows, test))]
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

/// Create an NTFS directory junction at `link` pointing to `target`.
#[cfg(windows)]
pub(crate) fn create_dir_junction(target: &Path, link: &Path) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const GENERIC_WRITE: u32 = 0x4000_0000;
    const FILE_SHARE_ALL: u32 = 0x0000_0007;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const INVALID_HANDLE_VALUE: *mut c_void = std::ptr::without_provenance_mut(usize::MAX);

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
        fn DeviceIoControl(
            h_device: *mut c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    let abs = fs::canonicalize(target)?;
    let clean = strip_windows_verbatim(&abs);
    let abs_str = clean.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "junction target path is not valid UTF-8",
        )
    })?;
    let buf = encode_junction_reparse_buffer(abs_str)?;

    fs::create_dir(link)?;
    let wide: Vec<u16> = link.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated UTF-16 and outlives the CreateFileW call.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_ALL,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        let err = io::Error::last_os_error();
        let _ = fs::remove_dir(link);
        return Err(err);
    }

    let mut returned = 0u32;
    let in_len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
    // SAFETY: `handle` is an open directory reparse handle and `buf` lives for the call.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            FSCTL_SET_REPARSE_POINT,
            buf.as_ptr().cast(),
            in_len,
            std::ptr::null_mut(),
            0,
            &raw mut returned,
            std::ptr::null_mut(),
        )
    };
    let io_err = if ok == 0 {
        Some(io::Error::last_os_error())
    } else {
        None
    };
    // SAFETY: `handle` is valid and closed once here.
    unsafe {
        CloseHandle(handle);
    }
    if let Some(err) = io_err {
        let _ = fs::remove_dir(link);
        return Err(err);
    }
    Ok(())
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

    #[test]
    fn encode_junction_reparse_buffer_sets_tag_offsets_and_utf16() {
        let buf = encode_junction_reparse_buffer(r"\\?\C:\Deadlock\addons").unwrap();
        let tag = u32::from_le_bytes(buf[0..4].try_into().unwrap());
        let data_len = u16::from_le_bytes(buf[4..6].try_into().unwrap());
        let sub_off = u16::from_le_bytes(buf[8..10].try_into().unwrap());
        let sub_len = u16::from_le_bytes(buf[10..12].try_into().unwrap());
        let print_off = u16::from_le_bytes(buf[12..14].try_into().unwrap());
        let print_len = u16::from_le_bytes(buf[14..16].try_into().unwrap());

        assert_eq!(tag, 0xA000_0003);
        assert_eq!(sub_off, 0);
        assert_eq!(print_off, sub_len + 2);
        assert_eq!(usize::from(data_len) + 8, buf.len());
        assert_eq!(
            usize::from(sub_len),
            r"\??\C:\Deadlock\addons".encode_utf16().count() * 2
        );
        assert_eq!(
            usize::from(print_len),
            r"C:\Deadlock\addons".encode_utf16().count() * 2
        );
    }

    #[test]
    fn encode_junction_reparse_buffer_rejects_empty_and_nul() {
        assert!(encode_junction_reparse_buffer("").is_err());
        assert!(encode_junction_reparse_buffer("C:\\bad\0path").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn create_and_remove_windows_junction_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let link = dir.path().join("addons");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("pak01_dir.vpk"), b"vpk").unwrap();

        create_dir_junction(&target, &link).unwrap();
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
}
