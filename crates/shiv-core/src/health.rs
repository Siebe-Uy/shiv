//! Pre-launch health check: read-only inspection of the addons folder and
//! `gameinfo.gi`. Nothing here modifies, renames, or deletes `gameinfo.gi`,
//! and a read-only attribute is never cleared. Repair is separate.
//!
//! Search-path detection follows the old manager's `gameinfo_search_paths.rs`
//! (`KeyValues` sites under `GameInfo/FileSystem/SearchPaths`, conditions resolved
//! for the Windows game client) without its editing logic.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use kv_parser::{LineComment, ParseOptions, SourceDocument, SourceKind, SourceSite};
use vpk_parser::{VpkError, VpkParser};

use crate::addons::{self, PakKind, parse_pak};
use crate::game::GamePaths;
use crate::perf::{self, GameinfoState};

const DISABLED_EXT: &str = ".disabled";
/// `archive_index` of an entry whose data follows the directory tree.
const INLINE_ARCHIVE: u16 = 0x7fff;
/// Suffixes download tools and our own atomic writes leave behind.
const PARTIAL_SUFFIXES: [&str; 6] = [
    ".part",
    ".partial",
    ".crdownload",
    ".download",
    ".tmp",
    ".temp",
];
/// The mount mods need: `Game citadel/addons`.
pub const ADDONS_SEARCH_PATH: &str = "citadel/addons";
/// Folder inside `addons/.shiv/` holding quarantined broken VPKs.
pub const QUARANTINE_DIR: &str = "quarantine";

/// One quarantined VPK moved out of `addons/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantinedFile {
    pub name: String,
    pub size_bytes: u64,
    pub modified_secs: Option<u64>,
}

/// Summary of safe folder maintenance actions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderCleanupReport {
    pub removed_partials: Vec<String>,
    pub quarantined_files: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FindingKind {
    /// Not a VPK the engine can read (bad signature, version, or directory).
    UnreadableVpk,
    /// The header or directory declares more data than the file (or a chunk) holds.
    TruncatedVpk,
    /// An empty `.vpk` file.
    ZeroByte,
    /// A leftover download or staging file.
    PartialDownload,
    /// Two entries claim the same pak number.
    DuplicatePak,
    /// `gameinfo.gi` does not mount `citadel/addons`, so mods will not load.
    MissingSearchPath,
    /// `gameinfo.gi` is missing, unreadable or read-only.
    GameinfoUnwritable,
    /// The file is still the bytes Shiv wrote, and the expected text has moved.
    GameinfoOutdated,
    /// A game update replaced `gameinfo.gi`: the addons mount is gone and the
    /// bytes are not the ones Shiv recorded.
    GameinfoReset,
    /// `gameinfo.gi` still mounts addons, and it is neither the expected text
    /// nor the bytes Shiv recorded.
    GameinfoEdited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub kind: FindingKind,
    pub file: Option<PathBuf>,
    pub detail: String,
}

impl Finding {
    fn new(kind: FindingKind, file: &Path, detail: impl Into<String>) -> Self {
        Self {
            kind,
            file: Some(file.to_path_buf()),
            detail: detail.into(),
        }
    }
}

/// Inspect the install. Never fails and never modifies anything: problems that
/// stop the inspection itself (an unreadable folder) become findings too.
#[must_use]
pub fn check(paths: &GamePaths) -> Vec<Finding> {
    let mut findings = Vec::new();
    for (_shard, dir) in addons::existing_shards(&paths.addons) {
        check_addons(&dir, &mut findings);
    }
    check_gameinfo(paths, &mut findings);
    findings
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_default(|n| n.to_string_lossy().into_owned())
}

fn is_partial(name: &str) -> bool {
    PARTIAL_SUFFIXES
        .iter()
        .any(|s| name.len() >= s.len() && name[name.len() - s.len()..].eq_ignore_ascii_case(s))
}

fn check_addons(addons_dir: &Path, findings: &mut Vec<Finding>) {
    let vpks = match addons::list(addons_dir) {
        Ok(v) => v,
        Err(e) => {
            findings.push(Finding::new(
                FindingKind::UnreadableVpk,
                addons_dir,
                format!("The addons folder could not be read: {e}"),
            ));
            return;
        }
    };

    let mut by_pak: BTreeMap<u32, Vec<&Path>> = BTreeMap::new();
    for vpk in &vpks {
        if let Some(n) = vpk.pak {
            by_pak.entry(n).or_default().push(&vpk.file);
        }
        check_vpk(&vpk.file, findings);
        for chunk in &vpk.chunks {
            check_data_file(chunk, findings);
        }
    }
    for (n, files) in by_pak {
        if let [first, rest @ ..] = files.as_slice()
            && !rest.is_empty()
        {
            let names: Vec<String> = files.iter().map(|f| name_of(f)).collect();
            findings.push(Finding::new(
                FindingKind::DuplicatePak,
                first,
                format!("pak{n:02} is claimed by {}", names.join(" and ")),
            ));
        }
    }

    check_partials(addons_dir, findings);
}

/// Leftover download files in `addons` and `addons/.shiv`, and anything in the
/// installer's staging directory (`addons/.shiv/tmp`).
fn check_partials(addons_dir: &Path, findings: &mut Vec<Finding>) {
    let shiv = addons_dir.join(".shiv");
    for dir in [addons_dir, shiv.as_path()] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter(|e| is_partial(&e.file_name().to_string_lossy()))
            .map(|e| e.path())
            .collect();
        found.sort();
        for path in found {
            findings.push(Finding::new(
                FindingKind::PartialDownload,
                &path,
                "Leftover from an interrupted download or write",
            ));
        }
    }
    if let Ok(entries) = fs::read_dir(shiv.join("tmp")) {
        let mut found: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        found.sort();
        for path in found {
            findings.push(Finding::new(
                FindingKind::PartialDownload,
                &path,
                "Leftover staging from an interrupted install",
            ));
        }
    }
}

/// Size of a non-empty file, or a finding explaining why there is none.
fn file_len(path: &Path, findings: &mut Vec<Finding>) -> Option<u64> {
    match fs::metadata(path) {
        Ok(m) if m.len() == 0 => {
            findings.push(Finding::new(
                FindingKind::ZeroByte,
                path,
                "The file is empty",
            ));
            None
        }
        Ok(m) => Some(m.len()),
        Err(e) => {
            findings.push(Finding::new(
                FindingKind::UnreadableVpk,
                path,
                format!("The file could not be read: {e}"),
            ));
            None
        }
    }
}

/// Chunk files hold raw data without a header; only their size can be checked.
fn check_data_file(path: &Path, findings: &mut Vec<Finding>) {
    let _ = file_len(path, findings);
}

/// `pakNN_<digits>.vpk[.disabled]`.
fn is_chunk(path: &Path) -> bool {
    let name = name_of(path);
    let stem = name.strip_suffix(DISABLED_EXT).unwrap_or(&name);
    matches!(parse_pak(stem), Some((_, PakKind::Chunk(_))))
}

fn check_vpk(path: &Path, findings: &mut Vec<Finding>) {
    // A chunk without its dir VPK is listed on its own; it has no header.
    if is_chunk(path) {
        return check_data_file(path, findings);
    }
    let Some(len) = file_len(path, findings) else {
        return;
    };
    let truncated = |detail: String| Finding::new(FindingKind::TruncatedVpk, path, detail);
    let unreadable = |e: &VpkError| {
        Finding::new(
            FindingKind::UnreadableVpk,
            path,
            format!("Not a readable VPK: {e}"),
        )
    };

    let header = match VpkParser::header_from_file(path) {
        Ok(h) => h,
        Err(VpkError::BufferTooSmall { actual, .. }) if actual >= 4 => {
            return findings.push(truncated(format!(
                "The header is cut off after {len} bytes"
            )));
        }
        Err(e) => return findings.push(unreadable(&e)),
    };
    let data_start = VpkParser::header_size(header.version) + u64::from(header.tree_length);
    let declared = data_start
        + [
            header.file_data_section_size,
            header.archive_md5_section_size,
            header.other_md5_section_size,
            header.signature_section_size,
        ]
        .into_iter()
        .flatten()
        .map(u64::from)
        .sum::<u64>();
    if declared > len {
        return findings.push(truncated(format!(
            "The header declares {declared} bytes but the file has {len}"
        )));
    }
    let entries = match VpkParser::parse_directory_from_file(path) {
        Ok(e) => e,
        Err(e) => return findings.push(unreadable(&e)),
    };

    let mut chunk_needs: BTreeMap<u16, u64> = BTreeMap::new();
    for e in &entries {
        // An empty entry reads no data. Some packers still give it a
        // placeholder offset (0xFFFFFFFF), which must not count as truncation.
        if e.entry_length == 0 {
            continue;
        }
        let end = u64::from(e.entry_offset) + u64::from(e.entry_length);
        if e.archive_index == INLINE_ARCHIVE {
            if data_start + end > len {
                return findings.push(truncated(format!(
                    "{} ends past the end of the file",
                    e.full_path
                )));
            }
        } else {
            let need = chunk_needs.entry(e.archive_index).or_default();
            *need = (*need).max(end);
        }
    }
    for (index, need) in chunk_needs {
        check_chunk(path, index, need, findings);
    }
}

/// `pakNN_dir.vpk[.disabled]` -> its chunk `pakNN_<index>.vpk`, in either form.
fn check_chunk(dir_vpk: &Path, index: u16, need: u64, findings: &mut Vec<Finding>) {
    let name = name_of(dir_vpk);
    let stem = name.strip_suffix(DISABLED_EXT).unwrap_or(&name);
    let Some(prefix) = stem.strip_suffix("_dir.vpk") else {
        return;
    };
    let chunk = format!("{prefix}_{index:03}.vpk");
    let parent = dir_vpk.parent().unwrap_or(Path::new(""));
    let candidates = [
        parent.join(&chunk),
        parent.join(format!("{chunk}{DISABLED_EXT}")),
    ];
    let Some(found) = candidates.iter().find(|p| p.is_file()) else {
        findings.push(Finding::new(
            FindingKind::TruncatedVpk,
            dir_vpk,
            format!("The chunk file {chunk} is missing"),
        ));
        return;
    };
    match fs::metadata(found) {
        // An empty chunk is already reported as ZeroByte.
        Ok(m) if m.len() == 0 => {}
        Ok(m) if m.len() < need => findings.push(Finding::new(
            FindingKind::TruncatedVpk,
            found,
            format!(
                "{} declares {need} bytes in this chunk but it has {}",
                name_of(dir_vpk),
                m.len()
            ),
        )),
        Ok(_) => {}
        Err(e) => findings.push(Finding::new(
            FindingKind::UnreadableVpk,
            found,
            format!("The file could not be read: {e}"),
        )),
    }
}

/// Conditions as the Windows game client resolves them (Deadlock runs under
/// Proton on Linux, so the host OS is irrelevant).
#[must_use]
pub fn client_symbol(name: &str) -> Option<bool> {
    match name.to_ascii_uppercase().as_str() {
        "WIN32" | "WIN64" | "WINDOWS" => Some(true),
        "LINUX" | "OSX" | "OSX64" | "POSIX" | "X360" | "PS3" | "GAMECONSOLE" => Some(false),
        _ => None,
    }
}

fn check_gameinfo(paths: &GamePaths, findings: &mut Vec<Finding>) {
    let gameinfo = &paths.gameinfo;
    let bytes = match fs::read(gameinfo) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            findings.push(Finding::new(
                FindingKind::GameinfoUnwritable,
                gameinfo,
                "gameinfo.gi is missing; verify the game files in Steam",
            ));
            return;
        }
        Err(e) => {
            findings.push(Finding::new(
                FindingKind::GameinfoUnwritable,
                gameinfo,
                format!("gameinfo.gi could not be read: {e}"),
            ));
            return;
        }
    };
    // Same replaceability answer as the editor without modifying gameinfo.gi:
    // read-only attributes block the replace, while a Windows sharing violation
    // that still allows DELETE and sibling temp files does not.
    if let Some(e) = perf::edit_error(gameinfo) {
        findings.push(Finding::new(
            FindingKind::GameinfoUnwritable,
            gameinfo,
            format!("gameinfo.gi is not writable: {e}"),
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    match parse_gameinfo_doc(&text).and_then(|doc| {
        let mounted = mounted_shards_in(&doc)?;
        let missing_boot = if mounted.contains(&1) {
            missing_boot_mounts(&doc)?
        } else {
            Vec::new()
        };
        let missing_companion = if mounted.contains(&1) {
            missing_companion_mounts(&doc, paths.gameinfo.parent())?
        } else {
            Vec::new()
        };
        Ok((mounted, missing_boot, missing_companion))
    }) {
        Ok((mounted, missing_boot, missing_companion)) => {
            if !mounted.contains(&1) {
                findings.push(Finding::new(
                    FindingKind::MissingSearchPath,
                    gameinfo,
                    format!("SearchPaths has no active `Game {ADDONS_SEARCH_PATH}` entry"),
                ));
            }
            for (shard, _) in addons::existing_shards(&paths.addons) {
                if shard > 1
                    && !mounted.contains(&shard)
                    && let Some(search_path) = addons::shard_search_path(shard)
                {
                    findings.push(Finding::new(
                        FindingKind::MissingSearchPath,
                        gameinfo,
                        format!("SearchPaths has no active `Game {search_path}` entry"),
                    ));
                }
            }
            if !missing_boot.is_empty() {
                findings.push(Finding::new(
                    FindingKind::MissingSearchPath,
                    gameinfo,
                    format!(
                        "SearchPaths is missing required boot mounts ({})",
                        missing_boot.join(", ")
                    ),
                ));
            }
            for search_path in missing_companion {
                findings.push(Finding::new(
                    FindingKind::MissingSearchPath,
                    gameinfo,
                    format!("SearchPaths has no active `Game {search_path}` entry"),
                ));
            }
        }
        Err(e) => findings.push(Finding::new(
            FindingKind::MissingSearchPath,
            gameinfo,
            format!("gameinfo.gi could not be parsed, so the addons search path is unknown: {e}"),
        )),
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return;
    };
    let Some(record) = perf::load_gameinfo_record(&paths.addons) else {
        return;
    };
    let expected = record.expected.as_deref().unwrap_or(text);
    let kind = match perf::classify_gameinfo(text, expected, Some(record.stamp)) {
        GameinfoState::Ok => return,
        GameinfoState::Outdated => FindingKind::GameinfoOutdated,
        GameinfoState::Reset => FindingKind::GameinfoReset,
        GameinfoState::Edited => FindingKind::GameinfoEdited,
    };
    findings.push(Finding::new(kind, gameinfo, gameinfo_state_detail(kind)));
}

fn gameinfo_state_detail(kind: FindingKind) -> &'static str {
    match kind {
        FindingKind::GameinfoOutdated => {
            "gameinfo.gi is still the copy Shiv wrote, and the expected text has changed"
        }
        FindingKind::GameinfoReset => {
            "gameinfo.gi no longer mounts citadel/addons; a game update replaced it"
        }
        FindingKind::GameinfoEdited => {
            "gameinfo.gi mounts citadel/addons but is not the copy Shiv wrote"
        }
        _ => "",
    }
}

fn parse_gameinfo_doc(text: &str) -> Result<SourceDocument, kv_parser::KvError> {
    // Source 2 reads backslashes literally in gameinfo.gi.
    SourceDocument::parse(
        text,
        ParseOptions {
            allow_escape_sequences: false,
            ..ParseOptions::default()
        },
    )
}

pub(crate) fn normalize_search_path(value: &str) -> Cow<'_, str> {
    if !value.contains('\\') {
        return Cow::Borrowed(value.trim_end_matches('/'));
    }
    let replaced = value.replace('\\', "/");
    let trimmed = replaced.trim_end_matches('/');
    if trimmed.len() == replaced.len() {
        Cow::Owned(replaced)
    } else {
        Cow::Owned(trimmed.to_owned())
    }
}

fn site_has_search_role<'a>(site: &'a SourceSite, want_role: &str) -> Option<&'a str> {
    let [root, fs_key, sp, role] = site.path.as_slice() else {
        return None;
    };
    let SourceKind::Scalar { value, .. } = &site.kind else {
        return None;
    };
    if root.eq_ignore_ascii_case("GameInfo")
        && fs_key.eq_ignore_ascii_case("FileSystem")
        && sp.eq_ignore_ascii_case("SearchPaths")
        && role.split('+').any(|r| r.eq_ignore_ascii_case(want_role))
    {
        Some(value.as_str())
    } else {
        None
    }
}

pub(crate) fn search_paths_object(
    doc: &SourceDocument,
) -> Result<Option<(usize, usize, usize)>, kv_parser::KvError> {
    for site in &doc.sites {
        let [root, fs_key, sp] = site.path.as_slice() else {
            continue;
        };
        if root.eq_ignore_ascii_case("GameInfo")
            && fs_key.eq_ignore_ascii_case("FileSystem")
            && sp.eq_ignore_ascii_case("SearchPaths")
            && let SourceKind::Object { open, close } = site.kind
            && site.applies(client_symbol)?
        {
            return Ok(Some((site.key_start, open, close)));
        }
    }
    Ok(None)
}

pub(crate) fn has_active_search_path(
    doc: &SourceDocument,
    want_role: &str,
    want_path: &str,
) -> Result<bool, kv_parser::KvError> {
    for site in &doc.sites {
        let Some(value) = site_has_search_role(site, want_role) else {
            continue;
        };
        if normalize_search_path(value).eq_ignore_ascii_case(want_path)
            && site.applies(client_symbol)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn mounts_any_addons_in(doc: &SourceDocument) -> Result<bool, kv_parser::KvError> {
    for site in &doc.sites {
        let Some(value) = site_has_search_role(site, "Game") else {
            continue;
        };
        let norm = normalize_search_path(value);
        let is_addons = norm.eq_ignore_ascii_case(ADDONS_SEARCH_PATH)
            || (norm.len() > ADDONS_SEARCH_PATH.len()
                && norm[..ADDONS_SEARCH_PATH.len()].eq_ignore_ascii_case(ADDONS_SEARCH_PATH)
                && norm.as_bytes()[ADDONS_SEARCH_PATH.len()] == b'/');
        if is_addons && site.applies(client_symbol)? {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn search_paths_fences(
    comments: &[LineComment],
    body: &Range<usize>,
) -> Vec<Range<usize>> {
    const DMM_V2_START: &str = "// Deadlock Mod Manager - Start (SearchPaths v2)";
    const DMM_V2_INLINE_START: &str = "// Deadlock Mod Manager - Start (SearchPaths v2, inline)";
    const DMM_V2_END: &str = "// Deadlock Mod Manager (SearchPaths v2) - End";
    const DMM_V2_TAG: &str = "// Deadlock Mod Manager (SearchPaths v2)";

    let mut stack: Vec<(&str, usize)> = Vec::new();
    let mut fences = Vec::new();
    for comment in comments.iter().filter(|c| body.contains(&c.start)) {
        if comment.text == DMM_V2_START || comment.text == DMM_V2_INLINE_START {
            stack.push((DMM_V2_TAG, comment.start));
        } else if comment.text == DMM_V2_END {
            if stack.last().is_some_and(|(open, _)| *open == DMM_V2_TAG)
                && let Some((_, start)) = stack.pop()
                && stack.is_empty()
            {
                fences.push(start..comment.start);
            }
        } else if let Some(name) = [" BEGIN", " START", " - Start"]
            .iter()
            .find_map(|suffix| comment.text.strip_suffix(suffix))
        {
            stack.push((name, comment.start));
        } else if let Some(name) = [" END", " - End"]
            .iter()
            .find_map(|suffix| comment.text.strip_suffix(suffix))
            && stack.last().is_some_and(|(open, _)| *open == name)
            && let Some((_, start)) = stack.pop()
            && stack.is_empty()
        {
            fences.push(start..comment.start);
        }
    }
    if let Some((_, start)) = stack.first() {
        fences.push(*start..body.end);
    }
    fences
}

pub(crate) fn step_outside_fence(fences: &[Range<usize>], at: usize) -> usize {
    fences
        .iter()
        .find(|fence| fence.start < at && at <= fence.end)
        .map_or(at, |fence| fence.start)
}

fn missing_boot_mounts(doc: &SourceDocument) -> Result<Vec<String>, kv_parser::KvError> {
    const REQUIRED: [(&str, &str); 4] = [
        ("Mod", "citadel"),
        ("Write", "citadel"),
        ("Mod", "core"),
        ("Write", "core"),
    ];
    let mut missing = Vec::new();
    for (role, path) in REQUIRED {
        if !has_active_search_path(doc, role, path)? {
            missing.push(format!("{role} {path}"));
        }
    }
    Ok(missing)
}

fn missing_companion_mounts(
    doc: &SourceDocument,
    citadel_dir: Option<&Path>,
) -> Result<Vec<&'static str>, kv_parser::KvError> {
    const COMPANIONS: [(&str, &str); 3] = [
        ("grimoire", "citadel/grimoire"),
        ("addons1", "citadel/addons1"),
        ("deadworks_addons/vpks", "citadel/deadworks_addons/vpks"),
    ];
    let Some(citadel) = citadel_dir else {
        return Ok(Vec::new());
    };
    let mut missing = Vec::new();
    for (rel_dir, search_path) in COMPANIONS {
        if citadel.join(rel_dir).is_dir() && !has_active_search_path(doc, "Game", search_path)? {
            missing.push(search_path);
        }
    }
    Ok(missing)
}

fn shard_of_search_path(value: &str) -> Option<u32> {
    let trimmed = normalize_search_path(value);
    if trimmed.eq_ignore_ascii_case(ADDONS_SEARCH_PATH) {
        return Some(1);
    }
    let (root, rest) = trimmed.split_once('/')?;
    if !root.eq_ignore_ascii_case("citadel") {
        return None;
    }
    rest.strip_prefix("addons")
        .or_else(|| rest.strip_prefix("ADDONS"))
        .and_then(|n| n.parse::<u32>().ok())
        .filter(|n| (2..=addons::MAX_SHARDS).contains(n))
}

/// Active addons shards (`1` for `citadel/addons`, `2..=10` for `citadel/addonsN`)
/// mounted for the Windows client in `doc`.
pub(crate) fn mounted_shards_in(doc: &SourceDocument) -> Result<BTreeSet<u32>, kv_parser::KvError> {
    let mut shards = BTreeSet::new();
    for site in &doc.sites {
        let Some(value) = site_has_search_role(site, "Game") else {
            continue;
        };
        if let Some(shard) = shard_of_search_path(value)
            && site.applies(client_symbol)?
        {
            shards.insert(shard);
        }
    }
    Ok(shards)
}

/// True when `doc` already holds a `Game` (or `Game+...`) `citadel/addons`
/// search path that applies to the Windows client.
pub(crate) fn mounts_addons_in(doc: &SourceDocument) -> Result<bool, kv_parser::KvError> {
    Ok(mounted_shards_in(doc)?.contains(&1))
}

/// True when `GameInfo/FileSystem/SearchPaths` holds a `Game` (or `Game+...`)
/// entry for `citadel/addons` that applies to the Windows client.
#[cfg(test)]
pub(crate) fn mounts_addons(text: &str) -> Result<bool, kv_parser::KvError> {
    let doc = parse_gameinfo_doc(text)?;
    mounts_addons_in(&doc)
}

fn quarantine_dir(paths: &GamePaths) -> PathBuf {
    paths.addons.join(".shiv").join(QUARANTINE_DIR)
}

fn remove_dir_entries_safely(
    dir: &Path,
    predicate: impl Fn(&str) -> bool,
    report: &mut FolderCleanupReport,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = name_of(&path);
        if !predicate(&name) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            report
                .skipped
                .push((name, "Refused symlinked entry".to_owned()));
            continue;
        }
        let res = if meta.is_dir() {
            fs::remove_dir_all(&path)
        } else if meta.is_file() {
            crate::fs_util::remove_file_readonly(&path)
        } else {
            continue;
        };
        match res {
            Ok(()) => report.removed_partials.push(name),
            Err(e) => report.skipped.push((name, e.to_string())),
        }
    }
}

/// Remove leftover `.part`/`.tmp` downloads and stale staging directories
/// without touching installed `.vpk` files or following symlinks.
///
/// # Errors
///
/// Returns an error if the game is running or acquiring the install lock fails.
pub fn clean_partials_with(
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
) -> Result<FolderCleanupReport, String> {
    if game_running() {
        return Err("Close Deadlock before cleaning the addons folder".to_owned());
    }
    let _guard = crate::install::InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    if game_running() {
        return Err("Close Deadlock before cleaning the addons folder".to_owned());
    }
    let mut report = FolderCleanupReport::default();
    let shiv = paths.addons.join(".shiv");
    remove_dir_entries_safely(&paths.addons, is_partial, &mut report);
    remove_dir_entries_safely(&shiv, is_partial, &mut report);
    remove_dir_entries_safely(&shiv.join("tmp"), |n| !n.is_empty(), &mut report);
    Ok(report)
}

/// Move unreadable, truncated, or zero-byte regular VPK files out of `addons`
/// into `addons/.shiv/quarantine/` so they are preserved rather than deleted.
///
/// # Errors
///
/// Returns an error if the game is running, acquiring the install lock fails,
/// or creating the quarantine folder fails.
pub fn quarantine_broken_vpks_with(
    paths: &GamePaths,
    game_running: impl Fn() -> bool,
) -> Result<FolderCleanupReport, String> {
    if game_running() {
        return Err("Close Deadlock before quarantining broken files".to_owned());
    }
    let _guard = crate::install::InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    if game_running() {
        return Err("Close Deadlock before quarantining broken files".to_owned());
    }
    let mut report = FolderCleanupReport::default();
    let mut candidates: Vec<PathBuf> = check(paths)
        .into_iter()
        .filter(|f| {
            matches!(
                f.kind,
                FindingKind::UnreadableVpk | FindingKind::TruncatedVpk | FindingKind::ZeroByte
            )
        })
        .filter_map(|f| f.file)
        .filter(|p| p.parent() == Some(paths.addons.as_path()))
        .collect();
    candidates.sort();
    candidates.dedup();
    if candidates.is_empty() {
        return Ok(report);
    }

    let qdir = quarantine_dir(paths);
    fs::create_dir_all(&qdir).map_err(|e| e.to_string())?;

    for src in candidates {
        let name = name_of(&src);
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            report
                .skipped
                .push((name, "Refused non-regular or symlinked file".to_owned()));
            continue;
        }
        let mut dest = qdir.join(&name);
        let mut suffix = 1u32;
        while dest.exists() {
            dest = qdir.join(format!("{name}.{suffix}"));
            suffix += 1;
        }
        match fs::rename(&src, &dest) {
            Ok(()) => report.quarantined_files.push(name),
            Err(e) => report.skipped.push((name, e.to_string())),
        }
    }
    Ok(report)
}

/// List regular files currently held in `addons/.shiv/quarantine/`.
#[must_use]
pub fn list_quarantined(paths: &GamePaths) -> Vec<QuarantinedFile> {
    let qdir = quarantine_dir(paths);
    let Ok(entries) = fs::read_dir(&qdir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let modified_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        items.push(QuarantinedFile {
            name: name_of(&path),
            size_bytes: meta.len(),
            modified_secs,
        });
    }
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items
}

/// Move a quarantined file back to `addons/<name>`, refusing overwrites and symlinks.
///
/// # Errors
///
/// Returns an error if the game is running, `name` is unsafe, a symlink is
/// involved, or `addons/<name>` already exists.
pub fn restore_quarantined_with(
    paths: &GamePaths,
    name: &str,
    game_running: impl Fn() -> bool,
) -> Result<PathBuf, String> {
    if game_running() {
        return Err("Close Deadlock before restoring quarantined files".to_owned());
    }
    if !crate::fs_util::is_plain_filename(name) {
        return Err(format!("Invalid quarantined file name: {name}"));
    }
    let _guard = crate::install::InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    let src = quarantine_dir(paths).join(name);
    let meta = fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("Refusing non-regular quarantined file: {name}"));
    }
    let dest = paths.addons.join(name);
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(format!(
            "Cannot restore {name}: a file with that name already exists in addons"
        ));
    }
    fs::rename(&src, &dest).map_err(|e| e.to_string())?;
    Ok(dest)
}

/// Permanently delete a single regular file inside `addons/.shiv/quarantine/`.
///
/// # Errors
///
/// Returns an error if the game is running, `name` is unsafe, or removal fails.
pub fn delete_quarantined_with(
    paths: &GamePaths,
    name: &str,
    game_running: impl Fn() -> bool,
) -> Result<(), String> {
    if game_running() {
        return Err("Close Deadlock before deleting quarantined files".to_owned());
    }
    if !crate::fs_util::is_plain_filename(name) {
        return Err(format!("Invalid quarantined file name: {name}"));
    }
    let _guard = crate::install::InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    let src = quarantine_dir(paths).join(name);
    let meta = fs::symlink_metadata(&src).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("Refusing non-regular quarantined file: {name}"));
    }
    crate::fs_util::remove_file_readonly(&src).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn clean_partials_and_quarantine_round_trip() {
        let dir = tempdir().unwrap();
        let paths = GamePaths::from_root(dir.path().to_path_buf());
        fs::create_dir_all(paths.addons.join(".shiv/tmp")).unwrap();
        fs::create_dir_all(paths.gameinfo.parent().unwrap()).unwrap();
        fs::write(
            &paths.gameinfo,
            "GameInfo { FileSystem { SearchPaths { Game citadel/addons\n } } }",
        )
        .unwrap();

        fs::write(paths.addons.join("dl.vpk.part"), b"partial").unwrap();
        fs::write(paths.addons.join(".shiv/tmp/leftover"), b"tmp").unwrap();
        fs::write(paths.addons.join("pak01_dir.vpk"), b"").unwrap();
        fs::write(paths.addons.join("pak02_dir.vpk"), b"corrupt").unwrap();

        assert!(clean_partials_with(&paths, || true).is_err());
        let cleaned = clean_partials_with(&paths, || false).unwrap();
        assert!(cleaned.removed_partials.contains(&"dl.vpk.part".to_owned()));
        assert!(!paths.addons.join("dl.vpk.part").exists());
        assert!(!paths.addons.join(".shiv/tmp/leftover").exists());

        let q = quarantine_broken_vpks_with(&paths, || false).unwrap();
        assert_eq!(q.quarantined_files, ["pak01_dir.vpk", "pak02_dir.vpk"]);
        assert!(!paths.addons.join("pak01_dir.vpk").exists());
        let listed = list_quarantined(&paths);
        assert_eq!(listed.len(), 2);

        // Refuses path traversal.
        assert!(restore_quarantined_with(&paths, "../evil", || false).is_err());
        assert!(delete_quarantined_with(&paths, "../evil", || false).is_err());

        // Refuses overwriting an existing file on restore.
        fs::write(paths.addons.join("pak01_dir.vpk"), b"existing").unwrap();
        assert!(restore_quarantined_with(&paths, "pak01_dir.vpk", || false).is_err());
        fs::remove_file(paths.addons.join("pak01_dir.vpk")).unwrap();

        restore_quarantined_with(&paths, "pak01_dir.vpk", || false).unwrap();
        assert!(paths.addons.join("pak01_dir.vpk").exists());
        crate::fs_util::set_readonly_file(&quarantine_dir(&paths).join("pak02_dir.vpk")).unwrap();
        delete_quarantined_with(&paths, "pak02_dir.vpk", || false).unwrap();
        assert!(list_quarantined(&paths).is_empty());
    }

    #[test]
    fn partial_suffixes() {
        assert!(is_partial("pak01_dir.vpk.part"));
        assert!(is_partial("X.CRDOWNLOAD"));
        assert!(!is_partial("pak01_dir.vpk"));
        assert!(!is_partial("pak01_dir.vpk.disabled"));
    }

    #[test]
    fn search_path_roles_and_conditions() {
        let doc = |entry: &str| {
            format!("GameInfo {{ FileSystem {{ SearchPaths {{ {entry}\n Game core }} }} }}")
        };
        assert!(mounts_addons(&doc("Game citadel/addons")).unwrap());
        assert!(mounts_addons(&doc("\"Game+Mod\" \"citadel/addons\"")).unwrap());
        assert!(mounts_addons(&doc("Game citadel/addons [$WIN64]")).unwrap());
        assert!(!mounts_addons(&doc("Game citadel/addons [!$WIN64]")).unwrap());
        assert!(!mounts_addons(&doc("Mod citadel/addons")).unwrap());
        assert!(!mounts_addons(&doc("Game citadel/addons2")).unwrap());
    }
}
