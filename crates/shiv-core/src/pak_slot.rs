//! Which pak numbers a new mod may take.
//!
//! [`occupied`] is the only set of numbers that are not free. [`free_slots`]
//! is the only way to take some for a new mod.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;

use crate::addons::{self, AddonsError, parse_pak, split_name};
use crate::sidecar;

fn file_pak_numbers(addons: &Path) -> Result<Vec<u32>, AddonsError> {
    let io_err = |source| AddonsError::Io {
        path: addons.to_path_buf(),
        source,
    };
    let entries = match fs::read_dir(addons) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(e)),
    };
    let mut used = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err)?;
        if !entry.file_type().map_err(io_err)?.is_file() {
            continue;
        }
        if let Some(n) = entry.file_name().to_str()
            && let Some((stem, _)) = split_name(n)
            && let Some((num, _)) = parse_pak(stem)
        {
            used.push(num);
        }
    }
    Ok(used)
}

fn scan_sidecars(addons: &Path) -> Result<(BTreeSet<u32>, bool), AddonsError> {
    let mut used: BTreeSet<u32> = file_pak_numbers(addons)?.into_iter().collect();
    let sidecar_dir = addons.join(sidecar::DIR);
    let entries = match fs::read_dir(&sidecar_dir) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((used, false)),
        Err(source) => {
            return Err(AddonsError::Io {
                path: sidecar_dir,
                source,
            });
        }
    };
    let mut has_complock = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
            continue;
        };
        if id.starts_with(crate::complock::MOD_PREFIX) {
            has_complock = true;
        }
        if let Ok(Some(sc)) = sidecar::read(addons, id) {
            used.extend(sc.vpks.iter().filter_map(|v| parse_pak(v).map(|(n, _)| n)));
        }
    }
    Ok((used, has_complock))
}

pub(crate) fn occupied(addons: &Path) -> Result<BTreeSet<u32>, AddonsError> {
    Ok(scan_sidecars(addons)?.0)
}

pub(crate) fn free_slots(addons: &Path, count: usize) -> Result<Vec<u32>, AddonsError> {
    let (used, has_complock) = scan_sidecars(addons)?;
    let reserved = if has_complock {
        crate::complock::last_slot().min(addons::PAK_CAPACITY)
    } else {
        0
    };
    let mut free: Vec<u32> = (reserved + 1..=addons::PAK_CAPACITY)
        .chain(1..=reserved)
        .filter(|n| !used.contains(n))
        .take(count)
        .collect();
    if free.len() < count {
        return Err(AddonsError::Full {
            dir: addons.to_path_buf(),
        });
    }
    free.sort_unstable();
    Ok(free)
}

/// Allocate `count` free pak slots across shards `1..=addons::MAX_SHARDS`,
/// trying `addons` first and overflowing into `addons2`..=`addons10`.
pub(crate) fn allocate_shard_slots(
    addons: &Path,
    count: usize,
) -> Result<(u32, std::path::PathBuf, Vec<u32>), AddonsError> {
    for shard in 1..=addons::MAX_SHARDS {
        let Some(dir) = addons::shard_dir(addons, shard) else {
            continue;
        };
        match free_slots(&dir, count) {
            Ok(slots) => return Ok((shard, dir, slots)),
            Err(AddonsError::Full { .. }) => {}
            Err(err) => return Err(err),
        }
    }
    Err(AddonsError::Full {
        dir: addons.to_path_buf(),
    })
}
