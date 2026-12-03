//! Read-only directory inspection for installed mod VPKs.

use std::path::{Path, PathBuf};

use crate::addons;
use crate::sidecar::{self, InstalledMod};

/// One file inside a VPK pak directory tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpkFileEntry {
    /// Directory prefix inside the pak (`""` for files at the pak root).
    pub dir: String,
    /// File name including extension (for example `"hero.vmdl_c"`).
    pub name: String,
    /// Normalized forward-slash path inside the pak.
    pub full_path: String,
    /// Total file size in bytes (`preload_bytes + entry_length`).
    pub size: u64,
}

/// Directory listing of a single dir VPK file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VpkPakContents {
    /// Display file name (with `.disabled` stripped when inactive).
    pub pak_name: String,
    /// Whether this VPK is currently enabled on disk.
    pub enabled: bool,
    /// Sorted entries inside the pak directory.
    pub entries: Vec<VpkFileEntry>,
    /// Sum of `size` across all entries in bytes.
    pub total_size: u64,
    /// Parse error if the VPK header/directory could not be read.
    pub error: Option<String>,
}

fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    a.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(b.bytes().map(|byte| byte.to_ascii_lowercase()))
}

/// Inspect a single dir VPK's directory without reading file payloads.
#[must_use]
pub fn inspect_vpk(path: &Path, enabled: bool) -> VpkPakContents {
    let raw_name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let pak_name = raw_name
        .strip_suffix(addons::DISABLED_EXT)
        .unwrap_or(&raw_name)
        .to_owned();

    let parsed = match vpk_parser::VpkParser::parse_directory_from_file(path) {
        Ok(entries) => entries,
        Err(error) => {
            return VpkPakContents {
                pak_name,
                enabled,
                entries: Vec::new(),
                total_size: 0,
                error: Some(error.to_string()),
            };
        }
    };

    let mut total_size: u64 = 0;
    let mut entries: Vec<VpkFileEntry> = parsed
        .into_iter()
        .filter_map(|entry| {
            let normalized = if entry.full_path.contains('\\') {
                std::borrow::Cow::Owned(entry.full_path.replace('\\', "/"))
            } else {
                std::borrow::Cow::Borrowed(entry.full_path.as_str())
            };
            let trimmed = normalized.trim_start_matches('/');
            if trimmed.is_empty() {
                return None;
            }
            let (dir, name) = match trimmed.rsplit_once('/') {
                Some((d, f)) => (d.to_owned(), f.to_owned()),
                None => (String::new(), trimmed.to_owned()),
            };
            let size = u64::from(entry.preload_bytes) + u64::from(entry.entry_length);
            total_size = total_size.saturating_add(size);
            Some(VpkFileEntry {
                dir,
                name,
                full_path: trimmed.to_owned(),
                size,
            })
        })
        .collect();

    entries.sort_by(|a, b| {
        cmp_ascii_ci(&a.dir, &b.dir)
            .then_with(|| cmp_ascii_ci(&a.name, &b.name))
            .then_with(|| a.dir.cmp(&b.dir))
            .then_with(|| a.name.cmp(&b.name))
    });

    VpkPakContents {
        pak_name,
        enabled,
        entries,
        total_size,
        error: None,
    }
}

/// Inspect an explicit list of `(path, enabled)` dir VPKs.
#[must_use]
pub fn inspect_vpks(vpks: &[(PathBuf, bool)]) -> Vec<VpkPakContents> {
    vpks.iter()
        .map(|(path, enabled)| inspect_vpk(path, *enabled))
        .collect()
}

fn mod_key(m: &InstalledMod) -> Option<String> {
    if let Some(s) = &m.sidecar {
        return Some(s.mod_id.clone());
    }
    let first = m.vpks.first()?;
    let name = first.file.file_name()?.to_str()?;
    Some(
        name.strip_suffix(addons::DISABLED_EXT)
            .unwrap_or(name)
            .to_owned(),
    )
}

/// Inspect all VPKs belonging to `mod_id` in `addons`.
#[must_use]
pub fn inspect_mod(addons: &Path, mod_id: &str) -> Vec<VpkPakContents> {
    let Some(found) = sidecar::group(addons)
        .into_iter()
        .find(|m| mod_key(m).as_deref() == Some(mod_id))
    else {
        return Vec::new();
    };
    found
        .vpks
        .iter()
        .map(|v| inspect_vpk(&v.file, v.enabled))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    #[test]
    fn inspect_vpk_reads_nested_and_root_entries_with_sizes_and_sorted_order() {
        let root = tempdir().unwrap();
        let src = root.path().join("src");
        fs::create_dir_all(src.join("materials/models")).unwrap();
        fs::create_dir_all(src.join("scripts")).unwrap();
        fs::write(src.join("addoninfo.txt"), b"\"AddonInfo\" {}\n").unwrap();
        fs::write(src.join("scripts/heroes.vdata_c"), vec![1u8; 42]).unwrap();
        fs::write(src.join("materials/models/skin.vtex_c"), vec![2u8; 128]).unwrap();

        let pak = root.path().join("pak05_dir.vpk.disabled");
        let vpk_out = root.path().join("pak05_dir.vpk");
        vpkmanager::pack_directory(&src, &vpk_out).unwrap();
        fs::rename(&vpk_out, &pak).unwrap();

        let inspected = inspect_vpk(&pak, false);
        assert_eq!(inspected.pak_name, "pak05_dir.vpk");
        assert!(!inspected.enabled);
        assert_eq!(inspected.error, None);
        assert_eq!(inspected.entries.len(), 3);
        // Root entry (`dir == ""`) sorts before subdirectories.
        assert_eq!(inspected.entries[0].dir, "");
        assert_eq!(inspected.entries[0].name, "addoninfo.txt");
        assert_eq!(inspected.entries[0].size, 15);
        assert_eq!(
            inspected.entries[1].full_path,
            "materials/models/skin.vtex_c"
        );
        assert_eq!(inspected.entries[1].size, 128);
        assert_eq!(inspected.entries[2].full_path, "scripts/heroes.vdata_c");
        assert_eq!(inspected.entries[2].size, 42);
        assert_eq!(inspected.total_size, 15 + 128 + 42);
    }

    #[test]
    fn inspect_vpk_reports_corrupt_file_error_without_panicking() {
        let root = tempdir().unwrap();
        let bad = root.path().join("pak99_dir.vpk");
        fs::write(&bad, b"not a valid vpk").unwrap();

        let inspected = inspect_vpk(&bad, true);
        assert_eq!(inspected.pak_name, "pak99_dir.vpk");
        assert!(inspected.enabled);
        assert!(inspected.entries.is_empty());
        assert!(inspected.error.is_some());
    }

    #[test]
    fn inspect_mod_finds_sidecar_and_unmanaged_vpks() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        let src = root.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("readme.txt"), b"hello").unwrap();

        let pak = addons.join("pak12_dir.vpk");
        vpkmanager::pack_directory(&src, &pak).unwrap();

        // Unmanaged mod uses enabled file name as its key.
        let unmanaged = inspect_mod(&addons, "pak12_dir.vpk");
        assert_eq!(unmanaged.len(), 1);
        assert_eq!(unmanaged[0].entries[0].full_path, "readme.txt");
    }
}
