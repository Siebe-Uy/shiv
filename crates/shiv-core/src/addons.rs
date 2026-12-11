//! The addons directory model: `pakNN_dir.vpk` files, optionally `.disabled`.

use std::path::{Path, PathBuf};
use std::{fs, io};

/// Extension appended to a pak file's name while it is disabled.
pub(crate) const DISABLED_EXT: &str = ".disabled";
/// The engine loads at most 99 paks per search path.
pub const PAK_CAPACITY: u32 = 99;
/// Maximum number of addons shards (`addons`, `addons2` ..= `addons10`).
pub const MAX_SHARDS: u32 = 10;

const SHARD_NAMES: [&str; MAX_SHARDS as usize] = [
    "addons", "addons2", "addons3", "addons4", "addons5", "addons6", "addons7", "addons8",
    "addons9", "addons10",
];

fn shard_name_str(shard: u32) -> Option<&'static str> {
    let idx = usize::try_from(shard.checked_sub(1)?).ok()?;
    SHARD_NAMES.get(idx).copied()
}

/// Directory name for 1-based shard `shard` (`1 => "addons"`, `2..=10 => "addons2"..="addons10"`).
#[must_use]
pub fn shard_name(shard: u32) -> Option<String> {
    shard_name_str(shard).map(str::to_owned)
}

/// Search path string in `gameinfo.gi` for 1-based shard `shard`.
#[must_use]
pub fn shard_search_path(shard: u32) -> Option<String> {
    shard_name_str(shard).map(|name| format!("citadel/{name}"))
}

/// True when `dir` is a live game `addons` directory rather than a profile
/// or staging directory.
#[must_use]
pub fn is_live_addons_dir(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("addons"))
}

/// Filesystem directory for 1-based shard `shard` (`addons` siblings on live
/// `citadel/addons`, or `.shards/addonsN` inside staged/profile folders).
#[must_use]
pub fn shard_dir(addons: &Path, shard: u32) -> Option<PathBuf> {
    let name = shard_name_str(shard)?;
    if shard == 1 {
        Some(addons.to_path_buf())
    } else if is_live_addons_dir(addons) {
        Some(addons.with_file_name(name))
    } else {
        Some(addons.join(".shards").join(name))
    }
}

fn scan_overflow_dir(root: &Path) -> Option<Vec<(u32, PathBuf)>> {
    let entries = fs::read_dir(root).ok()?;
    let mut present = [false; MAX_SHARDS as usize];
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if !(7..=8).contains(&s.len()) {
            continue;
        }
        for (idx, expected) in SHARD_NAMES.iter().enumerate().skip(1) {
            let matched = if cfg!(windows) {
                s.eq_ignore_ascii_case(expected)
            } else {
                s == *expected
            };
            if matched {
                if entry
                    .file_type()
                    .is_ok_and(|ft| ft.is_dir() || (ft.is_symlink() && entry.path().is_dir()))
                {
                    present[idx] = true;
                }
                break;
            }
        }
    }
    let mut out = Vec::new();
    for (idx, found) in present.into_iter().enumerate().skip(1) {
        if found && let Ok(shard) = u32::try_from(idx + 1) {
            out.push((shard, root.join(SHARD_NAMES[idx])));
        }
    }
    Some(out)
}

pub(crate) fn overflow_shards(addons: &Path) -> Vec<(u32, PathBuf)> {
    if is_live_addons_dir(addons) {
        let Some(parent) = addons.parent() else {
            return Vec::new();
        };
        if let Some(found) = scan_overflow_dir(parent) {
            return found;
        }
        let mut out = Vec::new();
        let mut probe = parent.to_path_buf();
        for (idx, name) in SHARD_NAMES.iter().enumerate().skip(1) {
            probe.push(name);
            if probe.is_dir()
                && let Ok(shard) = u32::try_from(idx + 1)
            {
                out.push((shard, probe.clone()));
            }
            probe.pop();
        }
        out
    } else {
        let shards_root = addons.join(".shards");
        scan_overflow_dir(&shards_root).unwrap_or_default()
    }
}

/// All existing addons shards in Source 2 load order: shard 1 (`addons`) is
/// always included first, followed by any existing `addons2`..=`addons10` folders.
#[must_use]
pub fn existing_shards(addons: &Path) -> Vec<(u32, PathBuf)> {
    let mut out = vec![(1, addons.to_path_buf())];
    out.extend(overflow_shards(addons));
    out
}

#[derive(Debug, thiserror::Error)]
pub enum AddonsError {
    #[error("io error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{0} is not a pakNN_dir.vpk file")]
    NotAPak(PathBuf),
    #[error("{target} already exists")]
    TargetExists { target: PathBuf },
    #[error(
        "{dir} already holds {PAK_CAPACITY} paks; overflow goes to the next shard (`addons2` ..= `addons10`)"
    )]
    Full { dir: PathBuf },
}

#[cfg(all(target_pointer_width = "64", not(windows)))]
const _: () = assert!(std::mem::size_of::<AddonsError>() <= 40);
#[cfg(all(target_pointer_width = "64", windows))]
const _: () = assert!(std::mem::size_of::<AddonsError>() <= 48);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledVpk {
    pub file: PathBuf,
    /// `Some(NN)` for `pakNN_dir.vpk`; `None` for any other hand-added VPK.
    pub pak: Option<u32>,
    pub enabled: bool,
    /// `pakNN_<digits>.vpk[.disabled]` chunk files that belong to this dir VPK.
    pub chunks: Vec<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PakKind {
    Dir,
    /// The digits of `pakNN_<digits>.vpk`, kept verbatim.
    Chunk(String),
}

/// Parse an enabled-form file name `pakNN_dir.vpk` / `pakNN_<digits>.vpk`
/// (case-sensitive, lowercase `pak`, `01..=99`).
pub(crate) fn parse_pak(stem: &str) -> Option<(u32, PakKind)> {
    let rest = stem.strip_prefix("pak")?.strip_suffix(".vpk")?;
    let (num, tail) = rest.split_once('_')?;
    if num.len() != 2 || !num.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: u32 = num.parse().ok()?;
    if !(1..=PAK_CAPACITY).contains(&number) {
        return None;
    }
    if tail == "dir" {
        Some((number, PakKind::Dir))
    } else if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) {
        Some((number, PakKind::Chunk(tail.to_owned())))
    } else {
        None
    }
}

/// Split `*.vpk[.disabled]` into (enabled-form stem, enabled).
pub(crate) fn split_name(name: &str) -> Option<(&str, bool)> {
    let (stem, enabled) = match name.strip_suffix(DISABLED_EXT) {
        Some(s) => (s, false),
        None => (name, true),
    };
    let is_vpk = Path::new(stem)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("vpk"));
    is_vpk.then_some((stem, enabled))
}

/// List VPK files directly in `addons` (pak-named or hand-added); other entries are ignored.
/// Chunk files are folded into their `pakNN_dir` entry; a chunk without a dir file stays
/// as an unknown row. A missing directory is empty.
///
/// # Errors
///
/// [`AddonsError::Io`] when the directory cannot be read for a reason other
/// than not existing.
pub fn list(addons: &Path) -> Result<Vec<InstalledVpk>, AddonsError> {
    let io_err = |source| AddonsError::Io {
        path: addons.to_path_buf(),
        source,
    };
    let entries = match fs::read_dir(addons) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_err(e)),
    };
    let mut out: Vec<InstalledVpk> = Vec::new();
    let mut chunks: Vec<(u32, InstalledVpk)> = Vec::new();
    for entry in entries {
        let entry = entry.map_err(io_err)?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !entry.file_type().map_err(io_err)?.is_file() {
            continue;
        }
        let Some((stem, enabled)) = split_name(&name) else {
            continue;
        };
        let (pak, chunk_of) = match parse_pak(stem) {
            Some((n, PakKind::Dir)) => (Some(n), None),
            Some((n, PakKind::Chunk(_))) => (None, Some(n)),
            None => (None, None),
        };
        let vpk = InstalledVpk {
            file: entry.path(),
            pak,
            enabled,
            chunks: Vec::new(),
        };
        match chunk_of {
            Some(n) => chunks.push((n, vpk)),
            None => out.push(vpk),
        }
    }
    chunks.sort_by(|a, b| a.1.file.cmp(&b.1.file));
    for (n, chunk) in chunks {
        let owner = out
            .iter_mut()
            .filter(|v| v.pak == Some(n))
            .min_by_key(|v| !v.enabled);
        match owner {
            Some(dir) => dir.chunks.push(chunk.file),
            None => out.push(chunk),
        }
    }
    out.sort_by_key(|v| (v.pak, !v.enabled));
    Ok(out)
}

/// Enable or disable a VPK and its chunk files by renaming in place; the stems (and
/// pak number) never change.
///
/// The decision is made from what is on disk, not from `vpk.enabled`, so a stale
/// caller flag cannot cause a wrong rename. Every target is checked before the first
/// rename and renames already done are undone if a later one fails.
///
/// # Errors
///
/// [`AddonsError::NotAPak`] when the file has no readable name,
/// [`AddonsError::TargetExists`] when the enabled or disabled form of any
/// chunk already exists, [`AddonsError::Io`] when a check or rename fails.
/// Nothing has been renamed when an error returns.
pub fn set_enabled(vpk: &InstalledVpk, enabled: bool) -> Result<(), AddonsError> {
    let name = vpk
        .file
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AddonsError::NotAPak(vpk.file.clone()))?;
    let stem = name.strip_suffix(DISABLED_EXT).unwrap_or(name);
    let dir = vpk.file.parent().map_or_default(Path::to_path_buf);

    let mut stems = vec![stem.to_owned()];
    if let Some((number, PakKind::Dir)) = parse_pak(stem) {
        let io_err = |source| AddonsError::Io {
            path: dir.clone(),
            source,
        };
        for entry in fs::read_dir(&dir).map_err(io_err)? {
            let entry = entry.map_err(io_err)?;
            let Some(n) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if let Some((s, _)) = split_name(&n)
                && matches!(parse_pak(s), Some((c, PakKind::Chunk(_))) if c == number)
                && !stems.iter().any(|x| x == s)
            {
                stems.push(s.to_owned());
            }
        }
    }

    let mut renames: Vec<(PathBuf, PathBuf)> = Vec::new();
    for (i, s) in stems.iter().enumerate() {
        let on_path = dir.join(s);
        let off_path = dir.join(format!("{s}{DISABLED_EXT}"));
        let (want, other) = if enabled {
            (on_path, off_path)
        } else {
            (off_path, on_path)
        };
        match (want.exists(), other.exists()) {
            (true, true) => return Err(AddonsError::TargetExists { target: want }),
            (false, true) => renames.push((other, want)),
            (false, false) if i == 0 => {
                return Err(AddonsError::Io {
                    path: other,
                    source: io::Error::from(io::ErrorKind::NotFound),
                });
            }
            (true | false, false) => {}
        }
    }
    let mut done: Vec<&(PathBuf, PathBuf)> = Vec::new();
    for r in &renames {
        if let Err(source) = fs::rename(&r.0, &r.1) {
            for (from, to) in done.into_iter().rev() {
                let _ = fs::rename(to, from);
            }
            return Err(AddonsError::Io {
                path: r.0.clone(),
                source,
            });
        }
        done.push(r);
    }
    Ok(())
}

/// Rename files in two phases (everything to a temporary name, then to its
/// target) so moves may swap or chain names. Every source must exist and every
/// target must be free or itself be moved; renames already done are undone if
/// a later one fails.
pub(crate) fn apply_moves(moves: &[(PathBuf, PathBuf)]) -> Result<(), AddonsError> {
    let sources: std::collections::HashSet<&Path> =
        moves.iter().map(|(f, _)| f.as_path()).collect();
    let mut targets: std::collections::HashSet<&Path> =
        std::collections::HashSet::with_capacity(moves.len());
    let tmp = |p: &Path| {
        let mut name = p.as_os_str().to_owned();
        name.push(".reorder");
        PathBuf::from(name)
    };
    for (from, to) in moves {
        if !from.exists() {
            return Err(AddonsError::Io {
                path: from.clone(),
                source: io::Error::from(io::ErrorKind::NotFound),
            });
        }
        if !targets.insert(to.as_path()) || (to.exists() && !sources.contains(to.as_path())) {
            return Err(AddonsError::TargetExists { target: to.clone() });
        }
        let staging = tmp(from);
        if staging.exists() {
            return Err(AddonsError::TargetExists { target: staging });
        }
    }
    let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut step = |from: PathBuf, to: PathBuf| match fs::rename(&from, &to) {
        Ok(()) => {
            done.push((from, to));
            Ok(())
        }
        Err(source) => Err(AddonsError::Io { path: from, source }),
    };
    let result = moves
        .iter()
        .try_for_each(|(from, _)| step(from.clone(), tmp(from)))
        .and_then(|()| {
            moves
                .iter()
                .try_for_each(|(from, to)| step(tmp(from), to.clone()))
        });
    if result.is_err() {
        for (from, to) in done.into_iter().rev() {
            let _ = fs::rename(to, from);
        }
    }
    result
}

/// The file `vpk` (a dir file or chunk) would have under pak number `number`.
fn renumbered(file: &Path, number: u32) -> Option<PathBuf> {
    let name = file.file_name()?.to_str()?;
    let (stem, _) = split_name(name)?;
    parse_pak(stem)?;
    Some(file.with_file_name(format!("pak{number:02}{}", name.get(5..)?)))
}

/// What [`plan_reorder`] decided: the renames, and `(old, new)` enabled-form
/// dir file names of every VPK that moves.
pub(crate) struct ReorderPlan {
    pub moves: Vec<(PathBuf, PathBuf)>,
    pub names: Vec<(String, String)>,
}

fn enabled_name(path: &Path) -> String {
    let n = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    n.strip_suffix(DISABLED_EXT).unwrap_or(n).to_owned()
}

/// Plan giving the pak-numbered VPKs in `order` (dir files with their chunks,
/// enabled or not) the pak numbers they hold now, redistributed in `order`:
/// the first VPK gets the lowest number and so on. Gaps stay and VPKs whose
/// number does not change are left alone. VPKs without a pak number are
/// skipped.
pub(crate) fn plan_reorder(order: &[InstalledVpk]) -> Result<ReorderPlan, AddonsError> {
    let ranked: Vec<&InstalledVpk> = order.iter().filter(|v| v.pak.is_some()).collect();
    let mut numbers: Vec<u32> = ranked.iter().filter_map(|v| v.pak).collect();
    numbers.sort_unstable();
    plan_renumber(&ranked, &numbers)
}

/// Plan giving the pak-numbered VPKs `ranked` (dir files with their chunks,
/// enabled or not) the pak numbers `numbers`, one per VPK in order: the i-th
/// VPK takes `numbers[i]`. VPKs whose number does not change are left alone.
/// The caller supplies exactly one number per VPK.
pub(crate) fn plan_renumber(
    ranked: &[&InstalledVpk],
    numbers: &[u32],
) -> Result<ReorderPlan, AddonsError> {
    debug_assert_eq!(ranked.len(), numbers.len(), "one number per VPK");
    let mut plan = ReorderPlan {
        moves: Vec::new(),
        names: Vec::new(),
    };
    for (vpk, number) in ranked.iter().zip(numbers) {
        if vpk.pak == Some(*number) {
            continue;
        }
        for (i, file) in std::iter::once(&vpk.file).chain(&vpk.chunks).enumerate() {
            let to = renumbered(file, *number).ok_or_else(|| AddonsError::NotAPak(file.clone()))?;
            if i == 0 {
                plan.names.push((enabled_name(file), enabled_name(&to)));
            }
            plan.moves.push((file.clone(), to));
        }
    }
    Ok(plan)
}

#[allow(
    dead_code,
    reason = "crate tests are the only caller; an outside crate cannot take a slot"
)]
pub(crate) fn next_pak(addons: &Path) -> Result<u32, AddonsError> {
    crate::pak_slot::free_slots(addons, 1)?
        .into_iter()
        .next()
        .ok_or_else(|| AddonsError::Full {
            dir: addons.to_path_buf(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, name: &str) {
        fs::write(dir.join(name), b"x").unwrap();
    }

    #[test]
    fn next_pak_skips_used_numbers_including_disabled() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(next_pak(dir.path()).unwrap(), 1);
        touch(dir.path(), "pak01_dir.vpk");
        touch(dir.path(), "pak02_dir.vpk.disabled");
        assert_eq!(next_pak(dir.path()).unwrap(), 3);
        touch(dir.path(), "pak04_dir.vpk");
        assert_eq!(next_pak(dir.path()).unwrap(), 3, "the gap at 3");
    }

    #[test]
    fn next_pak_reports_full_directory() {
        let dir = tempfile::tempdir().unwrap();
        for n in 1..=99 {
            touch(dir.path(), &format!("pak{n:02}_dir.vpk"));
        }
        assert!(matches!(
            next_pak(dir.path()),
            Err(AddonsError::Full { .. })
        ));
    }

    #[test]
    fn next_pak_ignores_a_file_that_is_not_pak_nn() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "123456_mod.vpk");
        assert_eq!(next_pak(dir.path()).unwrap(), 1);
    }

    #[test]
    fn next_pak_counts_chunk_numbers() {
        let dir = tempfile::tempdir().unwrap();
        touch(dir.path(), "pak01_000.vpk");
        touch(dir.path(), "pak02_003.vpk.disabled");
        assert_eq!(next_pak(dir.path()).unwrap(), 3);
    }
}
