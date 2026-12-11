//! On-disk cache for the Browse catalog (`catalog-cache.json` + `catalog-cache.etag`).
//!
//! Enables instant cold-start search/browse from disk before the network refresh
//! finishes, and conditional `If-None-Match` refreshes (`304 Not Modified`).

use std::fs;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use shiv_api::{ModDto, parse_catalog_reader, write_catalog_writer};

const CACHE_FILE: &str = "catalog-cache.json";
const ETAG_FILE: &str = "catalog-cache.etag";
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ETAG_BYTES: usize = 256;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Cached catalog snapshot read from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedCatalog {
    pub etag: Option<String>,
    pub mods: Vec<ModDto>,
}

/// Worker body: read cached `ETag` if present and within byte bounds.
fn read_etag(dir: &Path) -> Option<String> {
    let path = dir.join(ETAG_FILE);
    let s = shiv_core::fs_util::read_regular_string_limited(&path, MAX_ETAG_BYTES).ok()?;
    let trimmed = s.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Worker body: write a file atomically via a unique sibling temp file.
fn write_atomic_file(
    path: &Path,
    write_fn: impl FnOnce(&mut dyn Write) -> io::Result<()>,
) -> io::Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("cache");
    let tmp = path.with_file_name(format!(
        ".{name}.shiv-{}-{}.tmp",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let res = (|| -> io::Result<()> {
        let file = fs::File::create(&tmp)?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        write_fn(&mut writer)?;
        writer.flush()?;
        let file = writer
            .into_inner()
            .map_err(io::IntoInnerError::into_error)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

/// Worker body: stream-load a cached catalog from `dir`, returning `None` if missing,
/// oversized, or corrupt.
#[must_use]
pub fn load_from(dir: &Path) -> Option<CachedCatalog> {
    let path = dir.join(CACHE_FILE);
    let file = shiv_core::fs_util::open_regular_untrusted(&path).ok()?;
    let meta = file.metadata().ok()?;
    if meta.len() == 0 || meta.len() > MAX_CACHE_BYTES {
        return None;
    }
    let hint = usize::try_from((meta.len() / 900).clamp(64, 32_768)).unwrap_or(2048);
    let limited = file.take(MAX_CACHE_BYTES);
    let mods = parse_catalog_reader(BufReader::with_capacity(64 * 1024, limited), hint).ok()?;
    if mods.is_empty() {
        return None;
    }
    let etag = read_etag(dir);
    Some(CachedCatalog { etag, mods })
}

/// Worker body: load the cached catalog from Shiv's default cache directory.
#[must_use]
pub fn load() -> Option<CachedCatalog> {
    let dir = shiv_core::cache_dir()?;
    load_from(&dir)
}

/// Worker body: atomically persist `mods` and optional `etag` into `dir`.
///
/// # Errors
///
/// Returns any filesystem or serialization error encountered while writing.
pub fn save_to(dir: &Path, etag: Option<&str>, mods: &[ModDto]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let cache_path = dir.join(CACHE_FILE);
    write_atomic_file(&cache_path, |writer| {
        write_catalog_writer(writer, mods).map_err(io::Error::other)
    })?;
    let etag_path = dir.join(ETAG_FILE);
    match etag
        .map(str::trim)
        .filter(|e| !e.is_empty() && e.len() <= MAX_ETAG_BYTES)
    {
        Some(tag) => {
            write_atomic_file(&etag_path, |writer| writer.write_all(tag.as_bytes()))?;
        }
        None => {
            let _ = fs::remove_file(&etag_path);
        }
    }
    Ok(())
}

/// Worker body: atomically persist `mods` and optional `etag` to Shiv's cache directory.
///
/// # Errors
///
/// Returns [`io::ErrorKind::NotFound`] when no cache directory is available, or
/// any I/O error from [`save_to`].
pub fn save(etag: Option<&str>, mods: &[ModDto]) -> io::Result<()> {
    let Some(dir) = shiv_core::cache_dir() else {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no cache directory available",
        ));
    };
    save_to(&dir, etag, mods)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mod(id: &str, name: &str) -> ModDto {
        ModDto {
            remote_id: id.to_owned(),
            id: format!("m-{id}"),
            name: name.to_owned(),
            likes: 10,
            download_count: 50,
            downloadable: true,
            is_audio: false,
            is_nsfw: false,
            ..ModDto::default()
        }
    }

    #[test]
    fn round_trip_preserves_mods_and_etag() {
        let dir = tempfile::tempdir().unwrap();
        let mods = vec![sample_mod("1", "Alpha"), sample_mod("2", "Beta")];
        save_to(dir.path(), Some("\"v42\""), &mods).unwrap();
        let loaded = load_from(dir.path()).unwrap();
        assert_eq!(loaded.etag.as_deref(), Some("\"v42\""));
        assert_eq!(loaded.mods, mods);

        save_to(dir.path(), None, &mods).unwrap();
        let reloaded = load_from(dir.path()).unwrap();
        assert_eq!(reloaded.etag, None);
    }

    #[test]
    fn corrupt_and_oversized_files_return_none() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CACHE_FILE), b"{not-an-array").unwrap();
        assert!(load_from(dir.path()).is_none());

        let big = fs::File::create(dir.path().join(CACHE_FILE)).unwrap();
        big.set_len(MAX_CACHE_BYTES + 1).unwrap();
        assert!(load_from(dir.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_cache_and_etag_files() {
        let dir = tempfile::tempdir().unwrap();
        let real_dir = tempfile::tempdir().unwrap();
        let mods = vec![sample_mod("1", "Alpha")];
        save_to(real_dir.path(), Some("\"v9\""), &mods).unwrap();

        std::os::unix::fs::symlink(
            real_dir.path().join(CACHE_FILE),
            dir.path().join(CACHE_FILE),
        )
        .unwrap();
        assert!(load_from(dir.path()).is_none());

        fs::remove_file(dir.path().join(CACHE_FILE)).unwrap();
        fs::copy(
            real_dir.path().join(CACHE_FILE),
            dir.path().join(CACHE_FILE),
        )
        .unwrap();
        std::os::unix::fs::symlink(real_dir.path().join(ETAG_FILE), dir.path().join(ETAG_FILE))
            .unwrap();
        let loaded = load_from(dir.path()).unwrap();
        assert_eq!(loaded.etag, None);
    }
}
