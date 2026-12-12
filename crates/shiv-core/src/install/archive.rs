//! Archive format detection, decompression-bomb budget, and safe VPK extraction.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::addons::{PakKind, parse_pak};

use super::{ENTRY_COPY_BYTES, InstallError, Limits, SHIV_DIR, TMP_DIR, io_err, tally_disk_write};

/// A unique directory under `<addons>/.shiv/tmp`, removed (with now-empty parents) on drop.
pub(super) struct Staging {
    path: PathBuf,
    tmp_root: PathBuf,
    shiv_dir: PathBuf,
}

impl Staging {
    pub(super) fn create(addons_dir: &Path) -> Result<Self, InstallError> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let unique = format!(
            "{}-{nanos}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let shiv_dir = addons_dir.join(SHIV_DIR);
        let tmp_root = shiv_dir.join(TMP_DIR);
        let path = tmp_root.join(unique);
        let staging = Self {
            path,
            tmp_root,
            shiv_dir,
        };
        // Drop cleans up even when creation half-succeeds.
        fs::create_dir_all(&staging.path).map_err(io_err(&staging.path))?;
        Ok(staging)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        let _ = fs::remove_dir(&self.tmp_root);
        let _ = fs::remove_dir(&self.shiv_dir);
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Format {
    Zip,
    Rar,
    SevenZ,
    /// A bare VPK file, not an archive.
    Vpk,
}

/// Valve's VPK header signature, 0x55aa1234 little-endian.
const VPK_SIGNATURE: [u8; 4] = [0x34, 0x12, 0xaa, 0x55];

pub(super) fn detect_format(archive: &Path) -> Result<Format, InstallError> {
    let mut magic = [0u8; 6];
    let mut f = File::open(archive).map_err(io_err(archive))?;
    let mut filled = 0;
    while filled < magic.len() {
        match f.read(&mut magic[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(io_err(archive)(e)),
        }
    }
    let head = &magic[..filled];
    if head.starts_with(b"PK\x03\x04") {
        Ok(Format::Zip)
    } else if head.starts_with(b"Rar!\x1a\x07") {
        Ok(Format::Rar)
    } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        Ok(Format::SevenZ)
    } else if head.starts_with(&VPK_SIGNATURE) {
        Ok(Format::Vpk)
    } else {
        Err(InstallError::UnsupportedArchive)
    }
}

/// Bytes still allowed to be extracted; `exceeded` records that the cap was the cause
/// of a read error so it can be reported as [`InstallError::TooLarge`].
pub(super) struct Budget {
    pub(super) remaining: u64,
    pub(super) exceeded: bool,
}

impl Budget {
    fn charge(&mut self, bytes: u64) -> Result<(), InstallError> {
        if let Some(r) = self.remaining.checked_sub(bytes) {
            self.remaining = r;
            Ok(())
        } else {
            self.exceeded = true;
            Err(InstallError::TooLarge)
        }
    }
}

struct Budgeted<'a, R> {
    inner: R,
    budget: &'a mut Budget,
}

impl<R: Read> Read for Budgeted<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        if self.budget.charge(n as u64).is_err() {
            return Err(io::Error::other("extraction size limit exceeded"));
        }
        Ok(n)
    }
}

/// Copy `reader` into a new file at `dest` (creating parents), counting
/// the budget. `scratch` is the write buffer, reused across entries: the
/// archive readers hand out small reads (the zip entry reader returns
/// 8 KiB a call), and staging them into full scratch-sized writes keeps a
/// large archive's file writes in the hundreds, not the tens of
/// thousands (docs/perf-results.md).
pub(super) fn write_entry(
    reader: impl Read,
    dest: &Path,
    budget: &mut Budget,
    scratch: &mut [u8],
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(InstallError::Cancelled);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let mut out = File::create(dest).map_err(io_err(dest))?;
    let mut limited = Budgeted {
        inner: reader,
        budget,
    };
    let mut staged = 0usize;
    let mut cancelled = false;
    let outcome = loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        if staged == scratch.len() {
            if let Err(e) = out.write_all(scratch) {
                break Err(e);
            }
            tally_disk_write(scratch.len() as u64);
            staged = 0;
        }
        match limited.read(&mut scratch[staged..]) {
            Ok(0) => {
                if staged > 0 {
                    if let Err(e) = out.write_all(&scratch[..staged]) {
                        break Err(e);
                    }
                    tally_disk_write(staged as u64);
                }
                break Ok(());
            }
            Ok(n) => staged += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    if cancelled {
        return Err(InstallError::Cancelled);
    }
    match outcome {
        Err(_) if limited.budget.exceeded => Err(InstallError::TooLarge),
        Err(e) => Err(io_err(dest)(e)),
        Ok(()) => Ok(()),
    }
}

fn is_vpk_name(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".vpk")
}

fn starts_with_drive_letter(component: &str) -> bool {
    let b = component.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Interpret an entry name as a relative path of plain names. Backslashes are
/// separators on every platform. Absolute paths, `..`, drive/prefix components
/// (anywhere) and empty names are rejected.
fn relative_entry_path(entry_name: &str, allow_empty: bool) -> Result<PathBuf, InstallError> {
    let unsafe_path = || InstallError::UnsafePath(entry_name.to_owned());
    let normalized = entry_name.replace('\\', "/");
    let mut relative = PathBuf::new();
    for component in Path::new(&normalized).components() {
        match component {
            Component::Normal(part) if starts_with_drive_letter(&part.to_string_lossy()) => {
                return Err(unsafe_path());
            }
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(unsafe_path());
            }
        }
    }
    if relative.as_os_str().is_empty() && !allow_empty {
        return Err(unsafe_path());
    }
    Ok(relative)
}

const S_IFMT: u32 = 0o170_000;
const S_IFLNK: u32 = 0o120_000;

pub(super) fn extract(
    format: Format,
    archive: &Path,
    dest: &Path,
    limits: Limits,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    let mut budget = Budget {
        remaining: limits.max_bytes,
        exceeded: false,
    };
    extract_with_budget(format, archive, dest, limits, &mut budget, cancel)
}

pub(super) fn extract_with_budget(
    format: Format,
    archive: &Path,
    dest: &Path,
    limits: Limits,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    match format {
        Format::Zip => extract_zip(archive, dest, limits, budget, cancel),
        Format::Rar => extract_rar(archive, dest, limits, budget, cancel),
        Format::SevenZ => extract_7z(archive, dest, limits, budget, cancel),
        Format::Vpk => copy_vpk(archive, dest, budget, cancel),
    }
}

/// Stage a bare VPK by copying it (the source stays untouched). A
/// `pakNN_dir.vpk` brings its `pakNN_<digits>.vpk` chunk files along.
#[allow(
    clippy::large_stack_arrays,
    reason = "64 KiB copy buffer avoids heap allocation"
)]
fn copy_vpk(
    file: &Path,
    dest: &Path,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_vpk_name(n))
        .unwrap_or("mod.vpk")
        .to_owned();
    let mut sources = vec![(file.to_path_buf(), name.clone())];
    if let (Some((number, PakKind::Dir)), Some(dir)) = (parse_pak(&name), file.parent()) {
        for entry in fs::read_dir(dir).map_err(io_err(dir))?.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            let Some(n) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if matches!(parse_pak(&n), Some((c, PakKind::Chunk(_))) if c == number) {
                sources.push((entry.path(), n));
            }
        }
    }
    let mut buf = [0u8; 64 * 1024];
    for (from, n) in sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let len = fs::metadata(&from).map_err(io_err(&from))?.len();
        budget.charge(len)?;
        let to = dest.join(&n);
        let mut reader = File::open(&from).map_err(io_err(&from))?;
        let mut writer = File::create(&to).map_err(io_err(&to))?;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(InstallError::Cancelled);
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_err(&from)(e)),
            };
            writer.write_all(&buf[..n]).map_err(io_err(&to))?;
            tally_disk_write(n as u64);
        }
    }
    Ok(())
}

/// Counts listed entries against the cap.
fn count_entry(seen: &mut usize, limits: Limits) -> Result<(), InstallError> {
    *seen += 1;
    if *seen > limits.max_entries {
        return Err(InstallError::TooLarge);
    }
    Ok(())
}

fn extract_zip(
    archive: &Path,
    dest: &Path,
    limits: Limits,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    let mut scratch = vec![0u8; ENTRY_COPY_BYTES];
    let file = File::open(archive).map_err(io_err(archive))?;
    let mut zip = zip::ZipArchive::new(BufReader::with_capacity(scratch.len(), file))?;

    let mut seen = 0;
    let mut declared: u64 = 0;
    let mut vpk_entries: Vec<(usize, PathBuf)> = Vec::new();
    for i in 0..zip.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let entry = zip.by_index_raw(i)?;
        count_entry(&mut seen, limits)?;
        let name = entry.name()?;
        let rel = relative_entry_path(&name, entry.is_dir())?;
        if entry.unix_mode().is_some_and(|m| m & S_IFMT == S_IFLNK) {
            return Err(InstallError::UnsafePath(format!("symlink entry {name}")));
        }
        if !entry.is_dir() && is_vpk_name(&name) {
            declared = declared.saturating_add(entry.size());
            vpk_entries.push((i, rel));
        }
    }
    if declared > limits.max_bytes {
        return Err(InstallError::TooLarge);
    }
    if vpk_entries.is_empty() {
        return Err(InstallError::NoVpk);
    }

    for (i, rel) in vpk_entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let entry = zip.by_index(i)?;
        let dest_path = dest.join(rel);
        write_entry(entry, &dest_path, budget, &mut scratch, cancel)?;
    }
    Ok(())
}

fn extract_7z(
    archive: &Path,
    dest: &Path,
    limits: Limits,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    let file = fs::File::open(archive).map_err(io_err(archive))?;
    let mut reader = sevenz_rust2::ArchiveReader::new(file, sevenz_rust2::Password::empty())?;

    let mut seen = 0;
    let mut declared: u64 = 0;
    let mut remaining_vpks: usize = 0;
    for entry in &reader.archive().files {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        count_entry(&mut seen, limits)?;
        relative_entry_path(entry.name(), entry.is_directory())?;
        let attrs = entry.windows_attributes();
        let reparse = attrs & 0x400 != 0;
        let unix_symlink = attrs & 0x8000 != 0 && (attrs >> 16) & S_IFMT == S_IFLNK;
        if entry.has_windows_attributes && (reparse || unix_symlink) {
            return Err(InstallError::UnsafePath(format!(
                "symlink entry {}",
                entry.name()
            )));
        }
        if !entry.is_directory() && !entry.is_anti_item() && is_vpk_name(entry.name()) {
            declared = declared.saturating_add(entry.size());
            remaining_vpks += 1;
        }
    }
    if declared > limits.max_bytes {
        return Err(InstallError::TooLarge);
    }
    if remaining_vpks == 0 {
        return Err(InstallError::NoVpk);
    }

    let mut failure: Option<InstallError> = None;
    let mut finished_early = false;
    let mut scratch = vec![0u8; ENTRY_COPY_BYTES];
    let result = reader.for_each_entries(|entry, data| {
        if cancel.load(Ordering::Relaxed) {
            failure = Some(InstallError::Cancelled);
            return Err(sevenz_rust2::Error::Other("extraction cancelled".into()));
        }
        if entry.is_directory() || entry.is_anti_item() || !is_vpk_name(entry.name()) {
            return Ok(true);
        }
        let outcome = relative_entry_path(entry.name(), false)
            .and_then(|rel| write_entry(data, &dest.join(rel), budget, &mut scratch, cancel));
        match outcome {
            Ok(()) => {
                remaining_vpks -= 1;
                if remaining_vpks == 0 {
                    finished_early = true;
                    return Err(sevenz_rust2::Error::Other("all VPKs extracted".into()));
                }
                Ok(true)
            }
            Err(e) => {
                failure = Some(e);
                Err(sevenz_rust2::Error::Other("extraction aborted".into()))
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    if !finished_early {
        result?;
    }
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn extract_rar(
    _archive: &Path,
    _dest: &Path,
    _limits: Limits,
    _budget: &mut Budget,
    _cancel: &AtomicBool,
) -> Result<(), InstallError> {
    Err(InstallError::RarUnsupported)
}

#[cfg(not(target_arch = "wasm32"))]
fn extract_rar(
    archive: &Path,
    dest: &Path,
    limits: Limits,
    budget: &mut Budget,
    cancel: &AtomicBool,
) -> Result<(), InstallError> {
    let mut seen = 0;
    let mut declared: u64 = 0;
    let mut remaining_vpks: usize = 0;
    for header in unrar::Archive::new(archive).open_for_listing()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let header = header?;
        let name = header.filename.to_string_lossy().into_owned();
        count_entry(&mut seen, limits)?;
        relative_entry_path(&name, header.is_directory())?;
        // Windows hosts store attribute flags (no file-type bits); 0x400 is the reparse point.
        let reparse = header.file_attr & S_IFMT == 0 && header.file_attr & 0x400 != 0;
        if header.file_attr & S_IFMT == S_IFLNK || reparse {
            return Err(InstallError::UnsafePath(format!("symlink entry {name}")));
        }
        if header.is_file() && is_vpk_name(&name) {
            remaining_vpks += 1;
            declared = declared.saturating_add(header.unpacked_size);
        }
    }
    if declared > limits.max_bytes {
        return Err(InstallError::TooLarge);
    }
    if remaining_vpks == 0 {
        return Err(InstallError::NoVpk);
    }

    let mut open = unrar::Archive::new(archive).open_for_processing()?;
    while let Some(header) = open.read_header()? {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let name = header.entry().filename.to_string_lossy().into_owned();
        open = if header.entry().is_file() && is_vpk_name(&name) {
            if header.entry().unpacked_size > budget.remaining {
                budget.exceeded = true;
                return Err(InstallError::TooLarge);
            }
            let target = dest.join(relative_entry_path(&name, false)?);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(io_err(parent))?;
                ensure_no_symlink_chain(dest, parent)?;
            }
            let next = header.extract_to(&target)?;
            // Header metadata is untrusted: check what the library really wrote.
            let meta = fs::symlink_metadata(&target).map_err(io_err(&target))?;
            if !meta.file_type().is_file() {
                let _ = fs::remove_file(&target);
                return Err(InstallError::UnsafePath(format!(
                    "non-regular entry {name}"
                )));
            }
            budget.charge(meta.len())?;
            tally_disk_write(meta.len());
            remaining_vpks -= 1;
            if remaining_vpks == 0 {
                break;
            }
            next
        } else {
            header.skip()?
        };
    }
    Ok(())
}

pub(super) struct StagedVpk {
    pub(super) file: PathBuf,
    /// `pakNN` number it had in the archive, if it followed the naming.
    pub(super) original: Option<u32>,
    pub(super) sort_name: String,
    /// `(digits, path)` of `pakNN_<digits>.vpk` siblings that move with it.
    pub(super) chunks: Vec<(String, PathBuf)>,
}

pub(super) fn collect_vpks(root: &Path) -> Result<Vec<StagedVpk>, InstallError> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).map_err(io_err(&dir))? {
            let entry = entry.map_err(io_err(&dir))?;
            let kind = entry.file_type().map_err(io_err(&dir))?;
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                files.push(entry.path());
            }
        }
    }

    let mut chunks: BTreeMap<(PathBuf, u32), Vec<(String, PathBuf)>> = BTreeMap::new();
    let mut dirs: Vec<StagedVpk> = Vec::new();
    for file in files {
        let Some(name) = file.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let parent = file.parent().map_or_default(Path::to_path_buf);
        match parse_pak(&name) {
            Some((num, PakKind::Chunk(digits))) => {
                chunks
                    .entry((parent, num))
                    .or_default()
                    .push((digits, file));
            }
            Some((num, PakKind::Dir)) => dirs.push(StagedVpk {
                original: Some(num),
                sort_name: name.to_ascii_lowercase(),
                file,
                chunks: Vec::new(),
            }),
            None if is_vpk_name(&name) => dirs.push(StagedVpk {
                original: None,
                sort_name: name.to_ascii_lowercase(),
                file,
                chunks: Vec::new(),
            }),
            None => {}
        }
    }
    for vpk in &mut dirs {
        if let (Some(num), Some(parent)) = (vpk.original, vpk.file.parent())
            && let Some(mut found) = chunks.remove(&(parent.to_path_buf(), num))
        {
            found.sort();
            vpk.chunks = found;
        }
    }
    dirs.sort_by(|a, b| {
        (a.original.unwrap_or(u32::MAX), &a.sort_name, &a.file).cmp(&(
            b.original.unwrap_or(u32::MAX),
            &b.sort_name,
            &b.file,
        ))
    });
    Ok(dirs)
}

/// No existing directory between `root` (exclusive) and `dir` (inclusive) may be a symlink.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(super) fn ensure_no_symlink_chain(root: &Path, dir: &Path) -> Result<(), InstallError> {
    let rel = dir.strip_prefix(root).unwrap_or(dir);
    let mut cur = root.to_path_buf();
    for c in rel.components() {
        cur.push(c);
        match fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() => {
                return Err(InstallError::UnsafePath(format!(
                    "symlinked directory {}",
                    cur.display()
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_err(&cur)(e)),
        }
    }
    Ok(())
}
