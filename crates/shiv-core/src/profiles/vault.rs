//! Content-addressed immutable blob vault under `citadel/.shiv/blobs/`.
//!
//! Blobs are stored once at `citadel/.shiv/blobs/<p2>/<sha256>.blob` with
//! read-only permissions so hardlinked copies in `citadel/addons/` remain
//! strictly copy-on-write safe.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::fs_util::{
    LinkStrategy, clone_or_link, open_regular_untrusted, remove_file_readonly, same_file_identity,
    set_readonly_file,
};
use crate::hex_lower;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Metadata returned when a file is ingested into the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlobMeta {
    pub sha256: String,
    pub size_bytes: u64,
}

/// Summary of unreferenced blobs reclaimed by `gc_report` in tests.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct GcReport {
    pub removed_blobs: usize,
    pub freed_bytes: u64,
}

fn blobs_root(citadel: &Path) -> PathBuf {
    citadel.join(".shiv").join("blobs")
}

fn temp_blob_path(parent: &Path, sha256: &str) -> PathBuf {
    parent.join(format!(
        ".{sha256}.shiv-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

/// True when `s` is an exact 64-character lowercase ASCII hexadecimal SHA-256 digest.
pub(crate) fn is_valid_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Resolve `<citadel>/.shiv/blobs/<p2>/<sha256>.blob`, returning `None` if `sha256`
/// fails [`is_valid_sha256`].
pub(crate) fn blob_path(citadel: &Path, sha256: &str) -> Option<PathBuf> {
    if !is_valid_sha256(sha256) {
        return None;
    }
    Some(
        blobs_root(citadel)
            .join(&sha256[..2])
            .join(format!("{sha256}.blob")),
    )
}

fn resolve_blob_path(citadel: &Path, sha256: &str) -> io::Result<PathBuf> {
    blob_path(citadel, sha256)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid blob sha256"))
}

fn ensure_existing_blob_readonly(dest: &Path, size_bytes: u64) -> bool {
    let Ok(meta) = fs::symlink_metadata(dest) else {
        return false;
    };
    if !meta.is_file() || meta.len() != size_bytes {
        return false;
    }
    if !meta.permissions().readonly() && set_readonly_file(dest).is_err() {
        return false;
    }
    true
}

fn is_temp_blob_name(name: &str) -> bool {
    name.starts_with('.')
        && name.contains(".shiv-")
        && Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB hash buffer avoids per-file heap allocation"
)]
fn stream_to_staging_blob(src: &Path, staging: &Path) -> io::Result<BlobMeta> {
    let mut reader = open_regular_untrusted(src)?;
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(staging)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size_bytes: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        size_bytes = size_bytes.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    writer.sync_all()?;
    drop(writer);
    set_readonly_file(staging)?;
    Ok(BlobMeta {
        sha256: hex_lower(&hasher.finalize()),
        size_bytes,
    })
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB hash buffer avoids per-file heap allocation"
)]
fn hash_file(src: &Path) -> io::Result<BlobMeta> {
    let mut reader = open_regular_untrusted(src)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut size_bytes: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        hasher.update(&buf[..n]);
        size_bytes = size_bytes.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    Ok(BlobMeta {
        sha256: hex_lower(&hasher.finalize()),
        size_bytes,
    })
}

#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB hash buffer avoids per-file heap allocation"
)]
fn write_temp_blob(src: &Path, tmp: &Path, expected: &BlobMeta) -> io::Result<()> {
    let mut reader = open_regular_untrusted(src)?;
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(tmp)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        writer.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        written = written.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
    }
    if written != expected.size_bytes || hex_lower(&hasher.finalize()) != expected.sha256 {
        return Err(io::Error::other("source file changed during vault ingest"));
    }
    writer.sync_all()?;
    drop(writer);
    set_readonly_file(tmp)
}

fn copy_to_blob(src: &Path, dest: &Path, expected: &BlobMeta) -> io::Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "blob path has no parent"))?;
    fs::create_dir_all(parent)?;

    let tmp = temp_blob_path(parent, &expected.sha256);
    if let Err(err) = write_temp_blob(src, &tmp, expected) {
        let _ = remove_file_readonly(&tmp);
        return Err(err);
    }

    if fs::symlink_metadata(dest).is_ok() {
        if ensure_existing_blob_readonly(dest, expected.size_bytes) {
            let _ = remove_file_readonly(&tmp);
            return Ok(());
        }
        let _ = remove_file_readonly(dest);
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        let _ = remove_file_readonly(&tmp);
        if ensure_existing_blob_readonly(dest, expected.size_bytes) {
            return Ok(());
        }
        return Err(err);
    }
    Ok(())
}

fn is_cross_device(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    if err.raw_os_error() == Some(libc::EXDEV) {
        return true;
    }
    #[cfg(windows)]
    if err.raw_os_error() == Some(17) {
        return true;
    }
    false
}

/// Copy `src` into the vault at `citadel/.shiv/blobs/<p2>/<sha256>.blob` in a
/// single read+hash pass, marking the stored blob read-only and deduplicating
/// identical content.
pub(crate) fn ingest_copy(citadel: &Path, src: &Path) -> io::Result<BlobMeta> {
    let root = blobs_root(citadel);
    fs::create_dir_all(&root)?;
    let staging = temp_blob_path(&root, "staging");
    let meta = match stream_to_staging_blob(src, &staging) {
        Ok(meta) => meta,
        Err(err) => {
            let _ = remove_file_readonly(&staging);
            return Err(err);
        }
    };
    let dest = match resolve_blob_path(citadel, &meta.sha256) {
        Ok(dest) => dest,
        Err(err) => {
            let _ = remove_file_readonly(&staging);
            return Err(err);
        }
    };
    if ensure_existing_blob_readonly(&dest, meta.size_bytes) {
        let _ = remove_file_readonly(&staging);
        return Ok(meta);
    }
    if let Some(parent) = dest.parent()
        && let Err(err) = fs::create_dir_all(parent)
    {
        let _ = remove_file_readonly(&staging);
        return Err(err);
    }
    if fs::symlink_metadata(&dest).is_ok() {
        let _ = remove_file_readonly(&dest);
    }
    if let Err(err) = fs::rename(&staging, &dest) {
        let _ = remove_file_readonly(&staging);
        if ensure_existing_blob_readonly(&dest, meta.size_bytes) {
            return Ok(meta);
        }
        return Err(err);
    }
    Ok(meta)
}

/// Like [`ingest_copy`], reusing any matching known hardlinked Vault blob in O(1)
/// without re-reading or re-hashing unchanged files.
pub(crate) fn ingest_copy_with_known(
    citadel: &Path,
    src: &Path,
    known: &[(PathBuf, String, u64)],
) -> io::Result<BlobMeta> {
    if !known.is_empty()
        && let Ok(src_meta) = fs::symlink_metadata(src)
        && src_meta.is_file()
    {
        let src_len = src_meta.len();
        for (blob, sha256, size_bytes) in known {
            if *size_bytes == src_len
                && same_file_identity(src, blob)
                && ensure_existing_blob_readonly(blob, *size_bytes)
            {
                return Ok(BlobMeta {
                    sha256: sha256.clone(),
                    size_bytes: *size_bytes,
                });
            }
        }
    }
    ingest_copy(citadel, src)
}

/// Move `src` into the vault, deleting `src` if an identical blob already exists
/// and falling back to [`ingest_copy`] + removal across filesystems (`EXDEV`).
pub(crate) fn ingest_move(citadel: &Path, src: &Path) -> io::Result<BlobMeta> {
    let meta = hash_file(src)?;
    let dest = resolve_blob_path(citadel, &meta.sha256)?;
    if ensure_existing_blob_readonly(&dest, meta.size_bytes) {
        remove_file_readonly(src)?;
        return Ok(meta);
    }

    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "blob path has no parent"))?;
    fs::create_dir_all(parent)?;
    if fs::symlink_metadata(&dest).is_ok() {
        let _ = remove_file_readonly(&dest);
    }

    match fs::rename(src, &dest) {
        Ok(()) => {
            set_readonly_file(&dest)?;
            Ok(meta)
        }
        Err(err) if is_cross_device(&err) => {
            copy_to_blob(src, &dest, &meta)?;
            remove_file_readonly(src)?;
            Ok(meta)
        }
        Err(err) => Err(err),
    }
}

/// Materialize the vault blob identified by `sha256` at `dest` via reflink,
/// hardlink, or copy fallback.
pub(crate) fn materialize_blob(
    citadel: &Path,
    sha256: &str,
    dest: &Path,
) -> io::Result<LinkStrategy> {
    let blob = resolve_blob_path(citadel, sha256)?;
    let meta = fs::symlink_metadata(&blob)?;
    if !meta.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "vault blob is not a regular file",
        ));
    }
    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    clone_or_link(&blob, dest)
}

fn parse_blob_sha256(entry: &fs::DirEntry) -> Option<String> {
    let file_name = entry.file_name();
    let name = file_name.to_str()?;
    let sha256 = name.strip_suffix(".blob")?;
    is_valid_sha256(sha256).then(|| sha256.to_owned())
}

fn gc_impl(
    citadel: &Path,
    referenced: &BTreeSet<String>,
    mut on_removed: impl FnMut(u64),
) -> io::Result<()> {
    let root = blobs_root(citadel);
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    }

    for prefix_entry in fs::read_dir(&root)? {
        let prefix_entry = prefix_entry?;
        let ft = prefix_entry.file_type()?;
        if ft.is_file() {
            if let Some(name) = prefix_entry.file_name().to_str()
                && is_temp_blob_name(name)
            {
                let _ = remove_file_readonly(&prefix_entry.path());
            }
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let prefix_path = prefix_entry.path();
        for blob_entry in fs::read_dir(&prefix_path)? {
            let blob_entry = blob_entry?;
            if !blob_entry.file_type()?.is_file() {
                continue;
            }
            if let Some(name) = blob_entry.file_name().to_str()
                && is_temp_blob_name(name)
            {
                let _ = remove_file_readonly(&blob_entry.path());
                continue;
            }
            let Some(sha256) = parse_blob_sha256(&blob_entry) else {
                continue;
            };
            if referenced.contains(&sha256) {
                continue;
            }
            let len = blob_entry.metadata()?.len();
            remove_file_readonly(&blob_entry.path())?;
            on_removed(len);
        }
        let _ = fs::remove_dir(&prefix_path);
    }
    Ok(())
}

/// Delete every vault blob whose SHA-256 is absent from `referenced`.
pub(crate) fn gc(citadel: &Path, referenced: &BTreeSet<String>) -> io::Result<()> {
    gc_impl(citadel, referenced, |_| {})
}

#[cfg(test)]
pub(crate) fn gc_report(citadel: &Path, referenced: &BTreeSet<String>) -> io::Result<GcReport> {
    let mut report = GcReport::default();
    gc_impl(citadel, referenced, |len| {
        report.removed_blobs += 1;
        report.freed_bytes = report.freed_bytes.saturating_add(len);
    })?;
    Ok(report)
}

/// Return the total byte size of all blobs stored in `citadel/.shiv/blobs/`.
pub(crate) fn disk_usage(citadel: &Path) -> u64 {
    let root = blobs_root(citadel);
    let Ok(prefixes) = fs::read_dir(&root) else {
        return 0;
    };
    let mut total = 0u64;
    for prefix_entry in prefixes.flatten() {
        if !prefix_entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            continue;
        }
        let Ok(blobs) = fs::read_dir(prefix_entry.path()) else {
            continue;
        };
        for blob_entry in blobs.flatten() {
            if !blob_entry.file_type().is_ok_and(|ft| ft.is_file()) {
                continue;
            }
            if parse_blob_sha256(&blob_entry).is_none() {
                continue;
            }
            if let Ok(meta) = blob_entry.metadata() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    use crate::fs_util::{clone_or_link, write_atomic};

    #[test]
    fn blob_path_validates_sha256_strictly() {
        let citadel = Path::new("/tmp/citadel");
        let valid = "a".repeat(64);
        assert!(is_valid_sha256(&valid));
        assert_eq!(
            blob_path(citadel, &valid),
            Some(
                citadel
                    .join(".shiv")
                    .join("blobs")
                    .join("aa")
                    .join(format!("{valid}.blob"))
            )
        );

        assert!(!is_valid_sha256(""));
        assert_eq!(blob_path(citadel, ""), None);

        let too_short = "a".repeat(63);
        assert!(!is_valid_sha256(&too_short));
        assert_eq!(blob_path(citadel, &too_short), None);

        let too_long = "a".repeat(65);
        assert!(!is_valid_sha256(&too_long));
        assert_eq!(blob_path(citadel, &too_long), None);

        let upper = "A".repeat(64);
        assert!(!is_valid_sha256(&upper));
        assert_eq!(blob_path(citadel, &upper), None);

        let non_hex = format!("g{}", "a".repeat(63));
        assert!(!is_valid_sha256(&non_hex));
        assert_eq!(blob_path(citadel, &non_hex), None);

        let traversal = format!("../{}", "a".repeat(61));
        assert!(!is_valid_sha256(&traversal));
        assert_eq!(blob_path(citadel, &traversal), None);
    }

    #[test]
    fn ingest_copy_stores_readonly_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let citadel = dir.path().join("citadel");
        fs::create_dir_all(&citadel).unwrap();

        let payload = b"vpk payload bytes for deduplication test";
        let src1 = dir.path().join("mod_a.vpk");
        let src2 = dir.path().join("mod_b.vpk");
        fs::write(&src1, payload).unwrap();
        fs::write(&src2, payload).unwrap();

        let meta1 = ingest_copy(&citadel, &src1).unwrap();
        assert_eq!(meta1.size_bytes, payload.len() as u64);
        assert!(is_valid_sha256(&meta1.sha256));

        let blob = blob_path(&citadel, &meta1.sha256).unwrap();
        assert!(blob.is_file());
        assert_eq!(fs::read(&blob).unwrap(), payload);
        assert!(
            fs::symlink_metadata(&blob)
                .unwrap()
                .permissions()
                .readonly()
        );
        assert!(src1.is_file());

        let meta2 = ingest_copy(&citadel, &src2).unwrap();
        assert_eq!(meta2, meta1);
        assert!(src2.is_file());
        assert_eq!(disk_usage(&citadel), payload.len() as u64);
    }

    #[test]
    fn ingest_move_removes_source_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let citadel = dir.path().join("citadel");
        fs::create_dir_all(&citadel).unwrap();

        let payload = b"moved vpk bytes";
        let src1 = dir.path().join("first.vpk");
        let src2 = dir.path().join("duplicate.vpk");
        fs::write(&src1, payload).unwrap();
        fs::write(&src2, payload).unwrap();

        let meta1 = ingest_move(&citadel, &src1).unwrap();
        assert!(!src1.exists(), "moved source should be removed");
        let blob = blob_path(&citadel, &meta1.sha256).unwrap();
        assert!(blob.is_file());
        assert!(
            fs::symlink_metadata(&blob)
                .unwrap()
                .permissions()
                .readonly()
        );
        assert_eq!(fs::read(&blob).unwrap(), payload);

        let meta2 = ingest_move(&citadel, &src2).unwrap();
        assert_eq!(meta2, meta1);
        assert!(!src2.exists(), "duplicate moved source should be removed");
        assert_eq!(fs::read(&blob).unwrap(), payload);
        assert_eq!(disk_usage(&citadel), payload.len() as u64);
    }

    #[test]
    fn materialize_blob_preserves_cow_isolation_on_replace() {
        let dir = tempfile::tempdir().unwrap();
        let citadel = dir.path().join("citadel");
        let addons = citadel.join("addons");
        fs::create_dir_all(&addons).unwrap();

        let orig = b"original immutable blob content";
        let src = dir.path().join("orig.vpk");
        fs::write(&src, orig).unwrap();
        let meta = ingest_copy(&citadel, &src).unwrap();
        let blob = blob_path(&citadel, &meta.sha256).unwrap();

        let a = addons.join("a.vpk");
        let b = addons.join("b.vpk");
        materialize_blob(&citadel, &meta.sha256, &a).unwrap();
        materialize_blob(&citadel, &meta.sha256, &b).unwrap();

        assert_eq!(fs::read(&a).unwrap(), orig);
        assert_eq!(fs::read(&b).unwrap(), orig);

        // Atomic write replacement of a.vpk must not touch b.vpk or the vault blob.
        let replacement = b"replacement content for a";
        write_atomic(&a, replacement).unwrap();
        assert_eq!(fs::read(&a).unwrap(), replacement);
        assert_eq!(fs::read(&b).unwrap(), orig);
        assert_eq!(fs::read(&blob).unwrap(), orig);

        // Replacing b.vpk via clone_or_link with a second blob must leave the first blob intact.
        let other_src = dir.path().join("other.vpk");
        let other_bytes = b"second distinct blob content";
        fs::write(&other_src, other_bytes).unwrap();
        let other_meta = ingest_copy(&citadel, &other_src).unwrap();
        let other_blob = blob_path(&citadel, &other_meta.sha256).unwrap();

        clone_or_link(&other_blob, &b).unwrap();
        assert_eq!(fs::read(&b).unwrap(), other_bytes);
        assert_eq!(fs::read(&blob).unwrap(), orig);
    }

    #[test]
    fn gc_removes_only_unreferenced_blobs_and_reports_usage() {
        let dir = tempfile::tempdir().unwrap();
        let citadel = dir.path().join("citadel");
        fs::create_dir_all(&citadel).unwrap();

        assert_eq!(disk_usage(&citadel), 0);
        assert_eq!(
            gc_report(&citadel, &BTreeSet::new()).unwrap(),
            GcReport::default()
        );

        let keep_bytes = b"keep me in vault";
        let drop1_bytes = b"drop me one";
        let drop2_bytes = b"drop me two longer";

        let f_keep = dir.path().join("keep.vpk");
        let f_drop1 = dir.path().join("drop1.vpk");
        let f_drop2 = dir.path().join("drop2.vpk");
        fs::write(&f_keep, keep_bytes).unwrap();
        fs::write(&f_drop1, drop1_bytes).unwrap();
        fs::write(&f_drop2, drop2_bytes).unwrap();

        let keep_meta = ingest_copy(&citadel, &f_keep).unwrap();
        let drop1_meta = ingest_copy(&citadel, &f_drop1).unwrap();
        let drop2_meta = ingest_copy(&citadel, &f_drop2).unwrap();

        let expected_total = (keep_bytes.len() + drop1_bytes.len() + drop2_bytes.len()) as u64;
        assert_eq!(disk_usage(&citadel), expected_total);

        let referenced = BTreeSet::from([keep_meta.sha256.clone()]);
        let report = gc_report(&citadel, &referenced).unwrap();

        assert_eq!(report.removed_blobs, 2);
        assert_eq!(
            report.freed_bytes,
            (drop1_bytes.len() + drop2_bytes.len()) as u64
        );
        assert!(blob_path(&citadel, &keep_meta.sha256).unwrap().is_file());
        assert!(!blob_path(&citadel, &drop1_meta.sha256).unwrap().exists());
        assert!(!blob_path(&citadel, &drop2_meta.sha256).unwrap().exists());
        assert_eq!(disk_usage(&citadel), keep_bytes.len() as u64);
    }

    #[test]
    fn materialize_and_ingest_reject_invalid_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let citadel = dir.path().join("citadel");
        fs::create_dir_all(&citadel).unwrap();

        let err_bad =
            materialize_blob(&citadel, "../bad", &dir.path().join("out.vpk")).unwrap_err();
        assert_eq!(err_bad.kind(), io::ErrorKind::InvalidInput);

        let missing = "0".repeat(64);
        let err_missing =
            materialize_blob(&citadel, &missing, &dir.path().join("out.vpk")).unwrap_err();
        assert_eq!(err_missing.kind(), io::ErrorKind::NotFound);

        #[cfg(unix)]
        {
            let target = dir.path().join("real.vpk");
            let link = dir.path().join("link.vpk");
            fs::write(&target, b"real").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                ingest_copy(&citadel, &link).unwrap_err().raw_os_error(),
                Some(libc::ELOOP)
            );
            assert_eq!(
                ingest_move(&citadel, &link).unwrap_err().raw_os_error(),
                Some(libc::ELOOP)
            );
            assert_eq!(disk_usage(&citadel), 0);
        }
    }
}
