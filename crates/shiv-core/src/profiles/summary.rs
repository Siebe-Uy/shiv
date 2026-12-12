//! Read-only profile summary inspection, mod counting, and diff computation.

use std::collections::{HashMap, HashSet};
use std::fs;

use crate::game::GamePaths;
use crate::modprofile::ModProfileDoc;
use crate::profiles::{DEFAULT_ID, ProfileError, ProfileGameinfo, load, migrate_legacy, store};
use crate::sidecar;

/// Summary of one mod inside a profile, ordered as Source 2 loads mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileModEntry {
    pub mod_id: String,
    pub name: String,
    pub version: Option<String>,
    pub enabled: bool,
    pub pak_numbers: Vec<u32>,
    pub size_bytes: u64,
    pub source_name: Option<String>,
    pub is_audio: bool,
}

/// Counts, disk footprint, and ordered mod list for a single profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileSummary {
    pub total_mods: usize,
    pub enabled_mods: usize,
    pub total_bytes: u64,
    pub mods: Vec<ProfileModEntry>,
    pub gameinfo: Option<ProfileGameinfo>,
}

/// Difference between a base profile (typically the active profile) and a target profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileDiff {
    /// Mods present in `target` that are absent in `base`.
    pub added: Vec<ProfileModEntry>,
    /// Mods present in `base` that are absent in `target`.
    pub removed: Vec<ProfileModEntry>,
    /// Mods present in both whose enabled state differs: `(target_entry, base_enabled)`.
    pub toggled: Vec<(ProfileModEntry, bool)>,
    /// True when `target`'s `gameinfo.gi` config differs from `base`'s.
    pub gameinfo_differs: bool,
}

impl ProfileDiff {
    /// True when both profiles contain the same mods with identical enabled states
    /// and matching `gameinfo.gi` snapshots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.toggled.is_empty()
            && !self.gameinfo_differs
    }
}

/// Compare `target` against `base` (pure, zero disk I/O).
#[must_use]
pub fn diff_summaries(base: &ProfileSummary, target: &ProfileSummary) -> ProfileDiff {
    let base_by_id: HashMap<&str, &ProfileModEntry> =
        base.mods.iter().map(|m| (m.mod_id.as_str(), m)).collect();
    let target_ids: HashSet<&str> = target.mods.iter().map(|m| m.mod_id.as_str()).collect();

    let mut added = Vec::new();
    let mut toggled = Vec::new();
    for m in &target.mods {
        match base_by_id.get(m.mod_id.as_str()) {
            None => added.push(m.clone()),
            Some(base_m) if base_m.enabled != m.enabled => {
                toggled.push((m.clone(), base_m.enabled));
            }
            Some(_) => {}
        }
    }
    let removed = base
        .mods
        .iter()
        .filter(|m| !target_ids.contains(m.mod_id.as_str()))
        .cloned()
        .collect();
    let gameinfo_differs = base.gameinfo != target.gameinfo;
    ProfileDiff {
        added,
        removed,
        toggled,
        gameinfo_differs,
    }
}

fn is_audio_category(category: Option<&str>) -> bool {
    category.is_some_and(|c| {
        let lc = c.to_ascii_lowercase();
        lc.contains("audio") || lc.contains("sound") || lc.contains("music") || lc.contains("vo")
    })
}

fn sort_summary_entries(mods: &mut [ProfileModEntry]) {
    mods.sort_by(|a, b| {
        b.enabled
            .cmp(&a.enabled)
            .then_with(|| {
                let pa = a.pak_numbers.first().copied().unwrap_or(u32::MAX);
                let pb = b.pak_numbers.first().copied().unwrap_or(u32::MAX);
                pa.cmp(&pb)
            })
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });
}

fn summary_from_live(paths: &GamePaths, gameinfo: Option<ProfileGameinfo>) -> ProfileSummary {
    let grouped = sidecar::group_all_shards(&paths.addons);
    let mut mods = Vec::with_capacity(grouped.len());
    let mut enabled_mods = 0usize;
    let mut total_bytes = 0u64;

    for m in grouped {
        let enabled = m.vpks.iter().any(|v| v.enabled);
        if enabled {
            enabled_mods += 1;
        }
        let mut pak_numbers: Vec<u32> = m.vpks.iter().filter_map(|v| v.pak).collect();
        pak_numbers.sort_unstable();
        pak_numbers.dedup();

        let mut mod_bytes = 0u64;
        for v in &m.vpks {
            if let Ok(meta) = fs::metadata(&v.file) {
                mod_bytes = mod_bytes.saturating_add(meta.len());
            }
            for chunk in &v.chunks {
                if let Ok(meta) = fs::metadata(chunk) {
                    mod_bytes = mod_bytes.saturating_add(meta.len());
                }
            }
        }
        total_bytes = total_bytes.saturating_add(mod_bytes);

        let entry = if let Some(sc) = &m.sidecar {
            ProfileModEntry {
                mod_id: sc.mod_id.clone(),
                name: sc.name.clone(),
                version: sc
                    .version_label
                    .clone()
                    .or_else(|| sc.version.clone())
                    .filter(|s| !s.is_empty()),
                enabled,
                pak_numbers,
                size_bytes: mod_bytes,
                source_name: sc.source.clone(),
                is_audio: is_audio_category(sc.category.as_deref()),
            }
        } else {
            let first = m
                .vpks
                .first()
                .and_then(|v| v.file.file_name())
                .map_or_default(|n| n.to_string_lossy().into_owned());
            let stem = first.strip_suffix(".disabled").unwrap_or(&first);
            ProfileModEntry {
                mod_id: format!("file:{stem}"),
                name: stem.to_owned(),
                version: None,
                enabled,
                pak_numbers,
                size_bytes: mod_bytes,
                source_name: None,
                is_audio: false,
            }
        };
        mods.push(entry);
    }

    sort_summary_entries(&mut mods);
    ProfileSummary {
        total_mods: mods.len(),
        enabled_mods,
        total_bytes,
        mods,
        gameinfo,
    }
}

fn summary_from_doc(doc: &ModProfileDoc) -> ProfileSummary {
    let ext = doc.shiv_extension().unwrap_or_default();
    let local_mods = ext.local.map_or_default(|l| l.mods);
    let mut mods = Vec::with_capacity(local_mods.len());
    let mut enabled_mods = 0usize;
    let mut total_bytes = 0u64;

    for rec in local_mods {
        if rec.enabled {
            enabled_mods += 1;
        }
        let mut pak_numbers: Vec<u32> = rec
            .blobs
            .iter()
            .filter_map(|b| (b.pak_number > 0).then_some(b.pak_number))
            .collect();
        pak_numbers.sort_unstable();
        pak_numbers.dedup();
        let size_bytes = rec
            .blobs
            .iter()
            .map(|b| b.size_bytes)
            .fold(0u64, u64::saturating_add);
        total_bytes = total_bytes.saturating_add(size_bytes);

        mods.push(ProfileModEntry {
            mod_id: rec.mod_id,
            name: rec.name,
            version: rec.version_label.or(rec.version).filter(|s| !s.is_empty()),
            enabled: rec.enabled,
            pak_numbers,
            size_bytes,
            source_name: rec.source,
            is_audio: is_audio_category(rec.category.as_deref()),
        });
    }

    sort_summary_entries(&mut mods);
    ProfileSummary {
        total_mods: mods.len(),
        enabled_mods,
        total_bytes,
        mods,
        gameinfo: ext.gameinfo,
    }
}

/// Inspect a profile's mods in Source 2 load order along with enabled count and disk usage.
///
/// # Errors
///
/// Returns [`ProfileError::Unknown`] if `id` is not a valid existing profile.
pub fn inspect_profile(paths: &GamePaths, id: &str) -> Result<ProfileSummary, ProfileError> {
    match store::read_state(paths)? {
        Some(state) => {
            let doc = store::read_profile_doc(paths, id)?;
            if state.active == id {
                let gi = doc.shiv_extension().and_then(|s| s.gameinfo);
                Ok(summary_from_live(paths, gi))
            } else {
                Ok(summary_from_doc(&doc))
            }
        }
        None if migrate_legacy::needs_migration(paths) => {
            let loaded = load(paths)?;
            let doc = store::read_profile_doc(paths, id)?;
            if loaded.active == id {
                let gi = doc.shiv_extension().and_then(|s| s.gameinfo);
                Ok(summary_from_live(paths, gi))
            } else {
                Ok(summary_from_doc(&doc))
            }
        }
        None if id == DEFAULT_ID => Ok(summary_from_live(paths, None)),
        None => Err(ProfileError::Unknown),
    }
}

/// How many mods a profile holds (grouped via sidecar or unmanaged VPK).
#[must_use]
pub fn mod_count(paths: &GamePaths, id: &str) -> usize {
    match store::read_state(paths) {
        Ok(Some(state)) if state.active == id => sidecar::group_all_shards(&paths.addons).len(),
        Ok(Some(_)) => store::read_profile_doc(paths, id)
            .ok()
            .and_then(|doc| doc.shiv_extension())
            .and_then(|s| s.local)
            .map_or(0, |l| l.mods.len()),
        Ok(None) if migrate_legacy::needs_migration(paths) => {
            if load(paths).is_ok() {
                mod_count(paths, id)
            } else {
                0
            }
        }
        Ok(None) if id == DEFAULT_ID => sidecar::group_all_shards(&paths.addons).len(),
        _ => 0,
    }
}
