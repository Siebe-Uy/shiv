//! Read-only directory inspection for installed mod VPKs.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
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

const ROOT_METADATA_FILES: &[&str] = &[
    "addoninfo.txt",
    "modinfo.json",
    "manifest.json",
    "readme",
    "readme.txt",
    "readme.md",
    "license",
    "license.txt",
    "license.md",
    "changelog.txt",
    "changelog.md",
    "credits.txt",
    "credits.md",
];

const IGNORED_OS_JUNK_FILES: &[&str] = &[".ds_store", "thumbs.db", "desktop.ini"];

/// Whether `path` inside a VPK is non-conflicting mod metadata (such as
/// root-level `addoninfo.txt`, `modinfo.json`, `manifest.json`, `readme`, or
/// `license` files from CompLock / mod packers) or OS archive junk
/// (`.DS_Store`, `Thumbs.db`, `desktop.ini`, `__MACOSX/...`) that should be
/// ignored when detecting cross-mod file conflicts.
#[must_use]
pub fn is_non_conflicting_metadata(path: &str) -> bool {
    let trimmed = path.trim_start_matches(['/', '\\']);
    if trimmed.is_empty() {
        return true;
    }
    if trimmed
        .split(['/', '\\'])
        .any(|seg| seg.eq_ignore_ascii_case("__macosx"))
    {
        return true;
    }
    let file_name = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if IGNORED_OS_JUNK_FILES
        .iter()
        .any(|name| file_name.eq_ignore_ascii_case(name))
    {
        return true;
    }
    !trimmed.contains(['/', '\\'])
        && ROOT_METADATA_FILES
            .iter()
            .any(|name| file_name.eq_ignore_ascii_case(name))
}

fn mod_key(m: &InstalledMod) -> Option<String> {
    if let Some(s) = &m.sidecar {
        return Some(s.mod_id.clone());
    }
    let first = m.vpks.first()?;
    let name = first.file.file_name()?.to_str()?;
    let base = name.strip_suffix(addons::DISABLED_EXT).unwrap_or(name);
    Some(format!("file:{base}"))
}

/// Summary of one mod inside a VPK file conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModFileOwner {
    pub mod_id: String,
    pub mod_name: String,
    pub pak_number: Option<u32>,
    pub pak_name: String,
}

/// One inner VPK path claimed by two or more distinct enabled mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileConflict {
    pub path: String,
    pub winner: ModFileOwner,
    pub overridden: Vec<ModFileOwner>,
}

/// Pairwise conflict aggregate between a winning mod and an overridden mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictPairSummary {
    pub winner_id: String,
    pub winner_name: String,
    pub winner_pak: Option<u32>,
    pub loser_id: String,
    pub loser_name: String,
    pub loser_pak: Option<u32>,
    pub file_count: usize,
    pub sample_paths: Vec<String>,
}

/// Cross-mod file conflict scan across enabled VPKs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConflictReport {
    pub scanned_mods: usize,
    pub conflicts: Vec<FileConflict>,
    pub pairs: Vec<ConflictPairSummary>,
}

/// Scan all enabled VPKs under `addons` (and any overflow shards `addons2..=addons10`)
/// for cross-mod file overlaps.
#[must_use]
pub fn scan_conflicts(addons: &Path) -> ConflictReport {
    let dirs: Vec<PathBuf> = addons::existing_shards(addons)
        .into_iter()
        .map(|(_, dir)| dir)
        .collect();
    scan_conflicts_in(&dirs)
}

struct EnabledVpkSource {
    shard_idx: usize,
    pak_sort: u32,
    pak_num: Option<u32>,
    pak_name: String,
    mod_id: String,
    mod_name: String,
    file: PathBuf,
}

fn collect_enabled_vpk_sources(dirs: &[PathBuf]) -> (usize, Vec<EnabledVpkSource>) {
    let mut sources: Vec<EnabledVpkSource> = Vec::new();
    let mut distinct_mods: BTreeSet<String> = BTreeSet::new();

    for (shard_idx, dir) in dirs.iter().enumerate() {
        for m in sidecar::group(dir) {
            let Some(mid) = mod_key(&m) else {
                continue;
            };
            let mname = m
                .sidecar
                .as_ref()
                .map_or_else(|| mid.clone(), |s| s.name.clone());
            let mut has_enabled = false;
            for vpk in &m.vpks {
                if !vpk.enabled {
                    continue;
                }
                has_enabled = true;
                let pak_name = vpk
                    .file
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                sources.push(EnabledVpkSource {
                    shard_idx,
                    pak_sort: vpk.pak.unwrap_or(u32::MAX),
                    pak_num: vpk.pak,
                    pak_name,
                    mod_id: mid.clone(),
                    mod_name: mname.clone(),
                    file: vpk.file.clone(),
                });
            }
            if has_enabled {
                distinct_mods.insert(mid);
            }
        }
    }

    sources.sort_by(|a, b| {
        a.shard_idx
            .cmp(&b.shard_idx)
            .then_with(|| a.pak_sort.cmp(&b.pak_sort))
            .then_with(|| cmp_ascii_ci(&a.pak_name, &b.pak_name))
    });
    (distinct_mods.len(), sources)
}

fn collect_path_owners(
    sources: &[EnabledVpkSource],
) -> BTreeMap<String, (String, Vec<ModFileOwner>)> {
    let mut owners_by_path: BTreeMap<String, (String, Vec<ModFileOwner>)> = BTreeMap::new();
    for src in sources {
        let Ok(entries) = vpk_parser::VpkParser::parse_directory_from_file(&src.file) else {
            continue;
        };
        for entry in entries {
            if is_non_conflicting_metadata(&entry.full_path) {
                continue;
            }
            let normalized = if entry.full_path.contains('\\') {
                std::borrow::Cow::Owned(entry.full_path.replace('\\', "/"))
            } else {
                std::borrow::Cow::Borrowed(entry.full_path.as_str())
            };
            let trimmed = normalized.trim_start_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let key = trimmed.to_ascii_lowercase();
            let slot = owners_by_path
                .entry(key)
                .or_insert_with(|| (trimmed.to_owned(), Vec::new()));
            if slot.1.iter().any(|o| o.mod_id == src.mod_id) {
                continue;
            }
            slot.1.push(ModFileOwner {
                mod_id: src.mod_id.clone(),
                mod_name: src.mod_name.clone(),
                pak_number: src.pak_num,
                pak_name: src.pak_name.clone(),
            });
        }
    }
    owners_by_path
}

fn summarize_conflicts(
    scanned_mods: usize,
    owners_by_path: BTreeMap<String, (String, Vec<ModFileOwner>)>,
) -> ConflictReport {
    const MAX_SAMPLE_PATHS: usize = 5;

    struct PairAccum {
        winner_name: String,
        winner_pak: Option<u32>,
        loser_name: String,
        loser_pak: Option<u32>,
        file_count: usize,
        sample_paths: Vec<String>,
    }

    let mut conflicts = Vec::new();
    let mut pair_map: BTreeMap<(String, String), PairAccum> = BTreeMap::new();

    for (_, (display_path, owners)) in owners_by_path {
        if owners.len() < 2 {
            continue;
        }
        let Some((winner, losers)) = owners.split_first() else {
            continue;
        };
        for loser in losers {
            let pair_key = (winner.mod_id.clone(), loser.mod_id.clone());
            let entry = pair_map.entry(pair_key).or_insert_with(|| PairAccum {
                winner_name: winner.mod_name.clone(),
                winner_pak: winner.pak_number,
                loser_name: loser.mod_name.clone(),
                loser_pak: loser.pak_number,
                file_count: 0,
                sample_paths: Vec::new(),
            });
            entry.file_count += 1;
            if entry.sample_paths.len() < MAX_SAMPLE_PATHS {
                entry.sample_paths.push(display_path.clone());
            }
        }
        conflicts.push(FileConflict {
            path: display_path,
            winner: winner.clone(),
            overridden: losers.to_vec(),
        });
    }

    let mut pairs: Vec<ConflictPairSummary> = pair_map
        .into_iter()
        .map(|((winner_id, loser_id), acc)| ConflictPairSummary {
            winner_id,
            winner_name: acc.winner_name,
            winner_pak: acc.winner_pak,
            loser_id,
            loser_name: acc.loser_name,
            loser_pak: acc.loser_pak,
            file_count: acc.file_count,
            sample_paths: acc.sample_paths,
        })
        .collect();

    pairs.sort_by(|a, b| {
        Reverse(a.file_count)
            .cmp(&Reverse(b.file_count))
            .then_with(|| cmp_ascii_ci(&a.winner_name, &b.winner_name))
            .then_with(|| cmp_ascii_ci(&a.loser_name, &b.loser_name))
    });

    ConflictReport {
        scanned_mods,
        conflicts,
        pairs,
    }
}

/// Scan all enabled VPKs across `dirs` (in Source 2 search-path priority order)
/// for cross-mod file overlaps without reading file payloads.
#[must_use]
pub fn scan_conflicts_in(dirs: &[PathBuf]) -> ConflictReport {
    let (scanned_mods, sources) = collect_enabled_vpk_sources(dirs);
    let owners_by_path = collect_path_owners(&sources);
    summarize_conflicts(scanned_mods, owners_by_path)
}

/// Inspect all VPKs belonging to `mod_id` across `addons` (and overflow shards).
#[must_use]
pub fn inspect_mod(addons: &Path, mod_id: &str) -> Vec<VpkPakContents> {
    let file_id = format!("file:{mod_id}");
    let Some(found) = sidecar::group_all_shards(addons).into_iter().find(|m| {
        let key = mod_key(m);
        key.as_deref() == Some(mod_id) || key.as_deref() == Some(file_id.as_str())
    }) else {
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

    fn pack_test_vpk(dest: &Path, files: &[&str]) {
        let root = tempdir().unwrap();
        let src = root.path().join("src");
        for rel in files {
            let p = src.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, rel.as_bytes()).unwrap();
        }
        vpkmanager::pack_directory(&src, dest).unwrap();
    }

    fn write_test_sidecar(addons: &Path, id: &str, name: &str, vpks: &[&str]) {
        sidecar::write(
            addons,
            &sidecar::Sidecar {
                mod_id: id.into(),
                name: name.into(),
                version: None,
                version_label: None,
                thumbnail_url: None,
                vpks: vpks.iter().map(|s| (*s).to_owned()).collect(),
                nsfw: None,
                hero: None,
                category: None,
                notes: None,
                source: None,
                stamps: None,
                unverified: None,
                files: None,
                position_locked: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn scan_conflicts_detects_overlap_and_picks_lowest_pak_winner() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        pack_test_vpk(
            &addons.join("pak02_dir.vpk"),
            &["materials/hero.vmat_c", "sounds/a.vsnd_c"],
        );
        pack_test_vpk(
            &addons.join("pak07_dir.vpk"),
            &["materials/hero.vmat_c", "scripts/other.vdata_c"],
        );
        write_test_sidecar(&addons, "mod-win", "Winner Skin", &["pak02_dir.vpk"]);
        write_test_sidecar(&addons, "mod-lose", "Loser Skin", &["pak07_dir.vpk"]);

        let report = scan_conflicts(&addons);
        assert_eq!(report.scanned_mods, 2);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].path, "materials/hero.vmat_c");
        assert_eq!(report.conflicts[0].winner.mod_id, "mod-win");
        assert_eq!(report.conflicts[0].winner.pak_number, Some(2));
        assert_eq!(report.conflicts[0].overridden.len(), 1);
        assert_eq!(report.conflicts[0].overridden[0].mod_id, "mod-lose");
        assert_eq!(report.pairs.len(), 1);
        assert_eq!(report.pairs[0].file_count, 1);
    }

    #[test]
    fn scan_conflicts_ignores_disabled_and_same_mod_and_addoninfo() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        pack_test_vpk(
            &addons.join("pak01_dir.vpk"),
            &["addoninfo.txt", "materials/shared.vmat_c"],
        );
        pack_test_vpk(
            &addons.join("pak02_dir.vpk"),
            &["addoninfo.txt", "materials/shared.vmat_c"],
        );
        pack_test_vpk(
            &addons.join("pak03_dir.vpk.disabled"),
            &["materials/shared.vmat_c"],
        );
        write_test_sidecar(
            &addons,
            "same-mod",
            "Multi Pak",
            &["pak01_dir.vpk", "pak02_dir.vpk"],
        );
        write_test_sidecar(&addons, "off-mod", "Disabled Mod", &["pak03_dir.vpk"]);

        let report = scan_conflicts(&addons);
        assert_eq!(report.scanned_mods, 1);
        assert!(report.conflicts.is_empty());
        assert!(report.pairs.is_empty());
    }

    #[test]
    fn scan_conflicts_handles_three_way_and_case_insensitive_paths() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        pack_test_vpk(&addons.join("pak01_dir.vpk"), &["Materials/Skin.vmat_c"]);
        pack_test_vpk(&addons.join("pak04_dir.vpk"), &["materials/skin.vmat_c"]);
        pack_test_vpk(&addons.join("pak08_dir.vpk"), &["MATERIALS/SKIN.VMAT_C"]);
        write_test_sidecar(&addons, "m1", "First", &["pak01_dir.vpk"]);
        write_test_sidecar(&addons, "m2", "Second", &["pak04_dir.vpk"]);
        write_test_sidecar(&addons, "m3", "Third", &["pak08_dir.vpk"]);

        let report = scan_conflicts(&addons);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].winner.mod_id, "m1");
        assert_eq!(report.conflicts[0].overridden.len(), 2);
        assert_eq!(report.pairs.len(), 2);
    }

    #[test]
    fn scan_conflicts_tolerates_corrupt_vpk() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();
        fs::write(addons.join("pak01_dir.vpk"), b"corrupt").unwrap();
        pack_test_vpk(&addons.join("pak02_dir.vpk"), &["scripts/a.vdata_c"]);

        let report = scan_conflicts(&addons);
        assert_eq!(report.scanned_mods, 2);
        assert!(report.conflicts.is_empty());
    }

    #[test]
    fn non_conflicting_metadata_matches_root_metadata_and_os_junk_only() {
        for ignored in [
            "",
            "/",
            "addoninfo.txt",
            "/AddonInfo.TXT",
            "modinfo.json",
            "MODINFO.JSON",
            "\\manifest.json",
            "README.md",
            "LICENSE",
            "materials/.DS_Store",
            "sounds\\Thumbs.db",
            "__MACOSX/materials/hero.vmat_c",
        ] {
            assert!(
                is_non_conflicting_metadata(ignored),
                "expected {ignored:?} to be ignored"
            );
        }

        for real in [
            "panorama/layout/citadel_hud_top_bar_player.vxml_c",
            "scripts/modinfo.json",
            "scripts/manifest.json",
            "materials/readme.txt",
            "toolscenelightrigs.vdata_c",
        ] {
            assert!(
                !is_non_conflicting_metadata(real),
                "expected {real:?} to be treated as a real game file"
            );
        }
    }

    #[test]
    fn scan_conflicts_ignores_complock_metadata_and_os_junk_across_mods() {
        let root = tempdir().unwrap();
        let addons = root.path().join("addons");
        fs::create_dir_all(&addons).unwrap();

        pack_test_vpk(
            &addons.join("pak01_dir.vpk"),
            &[
                "addoninfo.txt",
                "modinfo.json",
                "materials/Thumbs.db",
                "__MACOSX/._hero.vmat_c",
                "panorama/layout/citadel_hud_top_bar_player.vxml_c",
            ],
        );
        pack_test_vpk(
            &addons.join("pak02_dir.vpk"),
            &[
                "addoninfo.txt",
                "modinfo.json",
                "materials/Thumbs.db",
                "__MACOSX/._hero.vmat_c",
                "particles/pruned.vpcf_c",
            ],
        );
        pack_test_vpk(
            &addons.join("pak03_dir.vpk"),
            &["addoninfo.txt", "modinfo.json", "sounds/cap.vsnd_c"],
        );
        pack_test_vpk(
            &addons.join("pak17_dir.vpk"),
            &["panorama/layout/citadel_hud_top_bar_player.vxml_c"],
        );

        write_test_sidecar(
            &addons,
            "complock-hud",
            "CompLock HUD++",
            &["pak01_dir.vpk"],
        );
        write_test_sidecar(
            &addons,
            "complock-particles",
            "CompLock Particle Pruning",
            &["pak02_dir.vpk"],
        );
        write_test_sidecar(
            &addons,
            "complock-soundcap",
            "CompLock Sound Cap",
            &["pak03_dir.vpk"],
        );
        write_test_sidecar(&addons, "ranks-mod", "Deadlock Ranks", &["pak17_dir.vpk"]);

        let report = scan_conflicts(&addons);
        assert_eq!(report.scanned_mods, 4);
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.pairs.len(), 1);
        assert_eq!(
            report.conflicts[0].path,
            "panorama/layout/citadel_hud_top_bar_player.vxml_c"
        );
        assert_eq!(report.pairs[0].winner_id, "complock-hud");
        assert_eq!(report.pairs[0].loser_id, "ranks-mod");
        assert_eq!(report.pairs[0].file_count, 1);
    }
}
