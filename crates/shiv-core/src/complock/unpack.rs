//! CompLock part URL construction, raw-DEFLATE chunk assembly, CRC verification, and pak reuse.

use std::path::{Path, PathBuf};

use super::MIRROR_REPO;
use super::pack::is_safe_release_tag;
use super::types::Part;

/// A part's url as a full download url. Relative `/dl/pack/*.z` paths resolve
/// to [`MIRROR_REPO`]'s latest GitHub Release; an `https://` (or loopback
/// `http://`) url passes through, and anything else is refused.
#[must_use]
pub fn part_url(url: &str) -> Option<String> {
    part_url_for_tag(url, None)
}

/// Resolve a CompLock part URL against a specific [`MIRROR_REPO`] GitHub Release
/// tag when `release_tag` is safe and present, or `releases/latest/download/`
/// otherwise. Passes through `https://` and loopback `http://` URLs.
#[must_use]
pub fn part_url_for_tag(url: &str, release_tag: Option<&str>) -> Option<String> {
    if url.is_empty()
        || url
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || url.contains('\\')
    {
        return None;
    }
    if url.starts_with("https://") || is_loopback_http(url) {
        return Some(url.to_owned());
    }
    let name = url.strip_prefix("/dl/pack/")?;
    if name.is_empty()
        || name.contains('/')
        || name == "."
        || name == ".."
        || !Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("z"))
    {
        return None;
    }
    if let Some(tag) = release_tag.filter(|t| is_safe_release_tag(t)) {
        Some(format!(
            "https://github.com/{MIRROR_REPO}/releases/download/{tag}/{name}"
        ))
    } else {
        Some(format!(
            "https://github.com/{MIRROR_REPO}/releases/latest/download/{name}"
        ))
    }
}

pub(super) fn is_loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let host = if let Some(inner) = authority.strip_prefix('[') {
        inner.split_once(']').map_or("", |(h, _)| h)
    } else {
        authority.split(':').next().unwrap_or("")
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

/// The raw-DEFLATE stream of a pak split into numbered pieces: the pieces
/// concatenate, in order, into the one stream — the site splits mid-stream,
/// so a piece's back-references reach into the pieces before it.
#[must_use]
pub fn assemble(pieces: &[&[u8]]) -> Vec<u8> {
    let total: usize = pieces.iter().map(|p| p.len()).sum();
    let mut stream = Vec::with_capacity(total);
    for piece in pieces {
        stream.extend_from_slice(piece);
    }
    stream
}

/// The bytes a raw-DEFLATE stream (zlib `wbits=-15`, the site's part
/// format) holds. The parts concatenate into one stream first; the result
/// is the decompressed VPK, gated separately by
/// [`verify_decompressed`].
///
/// # Errors
///
/// The stream is not valid DEFLATE, or it ends before its last block.
pub fn inflate(stream: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::DeflateDecoder::new(stream)
        .read_to_end(&mut out)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// The VPK a pak's downloaded piece files hold, written to `dest`: the
/// pieces read as one stream (see [`assemble`]), inflated as it copies, and
/// gated on the part's declared size, compressed size, CRC, the SHA-256
/// prefix in `url`, and the VPK signature. A mismatch removes the partial
/// `dest`. Output past `size` stops before that chunk is written. Memory
/// stays at the copy buffer: the pieces are never held whole.
///
/// # Errors
///
/// A piece file cannot be read; the concatenated stream is not valid
/// DEFLATE ([`inflate`]'s refusal); the bytes are not the declared part
/// (too large, wrong size, compressed size, CRC, SHA-256 prefix, or
/// signature); `dest` cannot be written.
pub fn unpack_pak(
    pieces: &[std::path::PathBuf],
    dest: &std::path::Path,
    crc_wanted: u32,
    size: u64,
    csize: u64,
    url: &str,
) -> Result<(), String> {
    const COPY: usize = 256 * 1024;
    const VPK_SIGNATURE: [u8; 4] = [0x34, 0x12, 0xaa, 0x55];
    use sha2::{Digest, Sha256};
    use std::io::Read as _;
    let unpacked = (|| -> Result<(), String> {
        let compressed = compressed_len(pieces)?;
        if compressed != csize {
            return Err(format!(
                "the compressed part is {compressed} bytes, the pack data declares {csize}"
            ));
        }
        let mut chain = Pieces::new(pieces)?;
        let buffered = std::io::BufReader::with_capacity(COPY, &mut chain);
        let mut decoder = flate2::read::DeflateDecoder::new(buffered);
        let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
        let mut buf = vec![0u8; COPY];
        let mut written = 0u64;
        let mut crc_hasher = crc32fast::Hasher::new();
        let want_prefix = url_sha_prefix(url);
        let mut sha = want_prefix.map(|_| Sha256::new());
        let mut head = [0u8; 4];
        let mut head_len = 0usize;
        loop {
            let n = decoder.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            let chunk = &buf[..n];
            let next = written.saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
            if next > size {
                return Err("the part is larger than the site says; nothing replaced".into());
            }
            if head_len < head.len() {
                let take = (head.len() - head_len).min(chunk.len());
                head[head_len..head_len + take].copy_from_slice(&chunk[..take]);
                head_len += take;
                if head_len == head.len() && head != VPK_SIGNATURE {
                    return Err("the decompressed part is not a VPK".into());
                }
            }
            std::io::Write::write_all(&mut file, chunk).map_err(|e| e.to_string())?;
            crc_hasher.update(chunk);
            if let Some(h) = &mut sha {
                h.update(chunk);
            }
            written = next;
        }
        drop(file);
        if head_len < head.len() || head != VPK_SIGNATURE {
            return Err("the decompressed part is not a VPK".into());
        }
        let crc = crc_hasher.finalize();
        if written != size {
            return Err(format!(
                "the part decompressed to {written} bytes, the pack data declares {size}"
            ));
        }
        if crc != crc_wanted {
            return Err(format!(
                "the part's CRC is {crc:#x}, the pack data declares {crc_wanted:#x}"
            ));
        }
        if let (Some(prefix), Some(h)) = (want_prefix, sha) {
            let hex = sha_hex(&h.finalize());
            if !hex.starts_with(prefix) {
                return Err(format!(
                    "the part's SHA-256 does not start with {prefix}; nothing replaced"
                ));
            }
        }
        Ok(())
    })();
    if unpacked.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    unpacked
}

fn compressed_len(pieces: &[std::path::PathBuf]) -> Result<u64, String> {
    let mut total = 0u64;
    for piece in pieces {
        let len = std::fs::metadata(piece).map_err(|e| e.to_string())?.len();
        total = total
            .checked_add(len)
            .ok_or_else(|| "the compressed part is larger than the counter holds".to_owned())?;
    }
    Ok(total)
}

/// The 10 hex digits CompLock reads from the first piece url
/// (`name.<10 hex>[.<digits>].z`). Absent when the url has no such suffix.
fn url_sha_prefix(url: &str) -> Option<&str> {
    let stem = url.strip_suffix(".z")?;
    let (body, tail) = stem.rsplit_once('.')?;
    if is_sha_prefix(tail) {
        return Some(tail);
    }
    if tail.is_empty() || !tail.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hex = body.rsplit_once('.').map(|(_, hex)| hex)?;
    is_sha_prefix(hex).then_some(hex)
}

fn is_sha_prefix(hex: &str) -> bool {
    hex.len() == 10 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn sha_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0xf)]));
    }
    out
}

/// Several piece files read as one stream, in order.
struct Pieces {
    files: Vec<std::fs::File>,
    at: usize,
}

impl Pieces {
    fn new(paths: &[std::path::PathBuf]) -> Result<Self, String> {
        Ok(Pieces {
            files: paths
                .iter()
                .map(|p| std::fs::File::open(p).map_err(|e| e.to_string()))
                .collect::<Result<_, _>>()?,
            at: 0,
        })
    }
}

impl std::io::Read for Pieces {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.at < self.files.len() {
            let n = std::io::Read::read(&mut self.files[self.at], buf)?;
            if n > 0 {
                return Ok(n);
            }
            self.at += 1;
        }
        Ok(0)
    }
}

/// CRC-32 (the IEEE polynomial the site's own pack builder uses) of
/// `bytes`, as the pack data states it for each decompressed VPK.
#[must_use]
pub fn crc32(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

/// [`crc32`] of the file at `path`.
///
/// # Errors
///
/// The error from opening or reading the file.
pub fn crc32_file(path: &Path) -> std::io::Result<u32> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize())
}

/// A pak already on disk whose bytes are a pack [`Part`] (length, then CRC-32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReusedPart {
    pub path: PathBuf,
    /// Set when this call renamed the file onto the part's name.
    pub moved_from: Option<String>,
    /// Chunk files that still sit beside [`Self::path`] because the part's
    /// name was already a different file. [`ReusedChunk::name`] is the name
    /// each one takes beside the part. Empty after a rename: those chunks
    /// moved with the dir VPK.
    pub chunks: Vec<ReusedChunk>,
}

/// One `pakNN_###.vpk` that belongs with a reused dir VPK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReusedChunk {
    pub path: PathBuf,
    /// The name beside the part: `pak01_000.vpk` when the part is `pak01_dir.vpk`.
    pub name: String,
}

/// Write a sidecar for pack files already on disk (a browser or zip install,
/// or a pak [`claim_reusable`] just moved into place). The files stay where
/// they are. `stamps` stays empty: Shiv did not download these bytes.
///
/// # Errors
///
/// The sidecar id or the write, as [`crate::sidecar::write`].
pub fn adopt_reused(
    addons: &Path,
    meta: &crate::install::ModMeta,
    names: &[String],
) -> Result<(), crate::sidecar::SidecarError> {
    crate::sidecar::write(
        addons,
        &crate::sidecar::Sidecar {
            mod_id: meta.mod_id.clone(),
            name: meta.name.clone(),
            version: meta.version.clone(),
            version_label: meta.version_label.clone(),
            thumbnail_url: meta.thumbnail_url.clone(),
            vpks: names.to_vec(),
            nsfw: Some(meta.nsfw),
            hero: meta.hero.clone(),
            category: meta.category.clone(),
            notes: None,
            source: None,
            stamps: None,
            unverified: None,
            files: None,
            position_locked: None,
        },
    )
}

/// Find `part`'s bytes under any `pakNN` name. Nothing is renamed.
///
/// `None` when nothing in `addons` has the part's length and CRC. When the
/// part's name is free (no file, `.disabled` sibling, or sidecar claim on
/// its slot) and the matched file is unmanaged, [`ReusedPart::moved_from`] is
/// the name a later [`claim_reusable`] would move, and [`ReusedPart::chunks`]
/// are the chunk files that would follow. Otherwise the match stays described
/// where it is and `moved_from` is `None`.
///
/// # Errors
///
/// Invalid part name or reading a candidate.
pub fn locate_reusable(addons: &Path, part: &Part) -> std::io::Result<Option<ReusedPart>> {
    if !crate::fs_util::is_plain_filename(&part.name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid part file name {:?}", part.name),
        ));
    }
    let Some(found) = find_reusable(addons, part)? else {
        return Ok(None);
    };
    let dest = addons.join(&part.name);
    if found == dest {
        return Ok(Some(ReusedPart {
            path: dest,
            moved_from: None,
            chunks: Vec::new(),
        }));
    }
    let moves = chunk_moves(&found, &dest)?;
    let occupied =
        crate::pak_slot::occupied(addons).map_err(|e| std::io::Error::other(e.to_string()))?;
    let slot_taken =
        crate::addons::parse_pak(&part.name).is_some_and(|(n, _)| occupied.contains(&n));
    let owned_by_sidecar = crate::sidecar::group(addons)
        .into_iter()
        .any(|m| m.sidecar.is_some() && m.vpks.iter().any(|v| v.file == found));
    let blocked = owned_by_sidecar
        || slot_taken
        || dest.exists()
        || disabled_sibling(&dest).exists()
        || moves
            .iter()
            .any(|(_, target)| target.exists() || disabled_sibling(target).exists());
    let from = found
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_owned();
    Ok(Some(ReusedPart {
        path: found,
        moved_from: (!blocked).then_some(from),
        chunks: moves
            .into_iter()
            .map(|(path, target)| ReusedChunk {
                name: target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_owned(),
                path,
            })
            .collect(),
    }))
}

fn disabled_sibling(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".disabled");
    PathBuf::from(name)
}

/// Find `part`'s bytes under any `pakNN` name and, when the part's name is
/// free, rename them there (chunks of that number follow the dir VPK).
///
/// `None` when nothing in `addons` has the part's length and CRC. When the
/// part's name is already taken or the match is owned by a sidecar, the match
/// stays put: `path` is that other file and `moved_from` is `None`.
///
/// # Errors
///
/// Invalid part name, reading a candidate, or renaming the match onto a free name.
pub fn claim_reusable(
    addons: &Path,
    part: &Part,
    _permit: crate::install::InstallPermit<'_>,
) -> std::io::Result<Option<ReusedPart>> {
    let Some(found) = locate_reusable(addons, part)? else {
        return Ok(None);
    };
    let Some(from) = found.moved_from.clone() else {
        return Ok(Some(found));
    };
    let dest = addons.join(&part.name);
    let moves = found
        .chunks
        .iter()
        .map(|chunk| (chunk.path.clone(), dest.with_file_name(&chunk.name)))
        .collect::<Vec<_>>();
    rename_pak(&found.path, &dest, &moves)?;
    Ok(Some(ReusedPart {
        path: dest,
        moved_from: Some(from),
        chunks: Vec::new(),
    }))
}

fn find_reusable(addons: &Path, part: &Part) -> std::io::Result<Option<PathBuf>> {
    let direct = addons.join(&part.name);
    if let Ok(meta) = std::fs::metadata(&direct)
        && meta.is_file()
        && meta.len() == part.size
        && crc32_file(&direct)? == part.crc
    {
        return Ok(Some(direct));
    }
    let entries = match std::fs::read_dir(addons) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut other = None;
    for entry in entries {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        if name == part.name || crate::addons::parse_pak(&name).is_none() {
            continue;
        }
        let path = entry.path();
        let meta = entry.metadata()?;
        if !meta.is_file() || meta.len() != part.size {
            continue;
        }
        if crc32_file(&path)? != part.crc {
            continue;
        }
        if name.eq_ignore_ascii_case(&part.name) {
            return Ok(Some(path));
        }
        other = Some(path);
    }
    Ok(other)
}

fn rename_pak(from: &Path, dest: &Path, chunks: &[(PathBuf, PathBuf)]) -> std::io::Result<()> {
    std::fs::rename(from, dest)?;
    let mut done: Vec<(&Path, &Path)> = vec![(from, dest)];
    for (chunk, target) in chunks {
        if let Err(err) = std::fs::rename(chunk, target) {
            for &(orig, moved) in done.iter().rev() {
                let _ = std::fs::rename(moved, orig);
            }
            return Err(err);
        }
        done.push((chunk.as_path(), target.as_path()));
    }
    Ok(())
}

fn chunk_moves(from: &Path, dest: &Path) -> std::io::Result<Vec<(PathBuf, PathBuf)>> {
    let Some(from_name) = from.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };
    let Some(dest_name) = dest.file_name().and_then(|n| n.to_str()) else {
        return Ok(Vec::new());
    };
    let Some((from_n, crate::addons::PakKind::Dir)) = crate::addons::parse_pak(from_name) else {
        return Ok(Vec::new());
    };
    let Some((dest_n, _)) = crate::addons::parse_pak(dest_name) else {
        return Ok(Vec::new());
    };
    if from_n == dest_n {
        return Ok(Vec::new());
    }
    let Some(dir) = from.parent() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let Some((n, crate::addons::PakKind::Chunk(digits))) = crate::addons::parse_pak(&name)
        else {
            continue;
        };
        if n != from_n {
            continue;
        }
        out.push((
            entry.path(),
            dir.join(format!("pak{dest_n:02}_{digits}.vpk")),
        ));
    }
    Ok(out)
}

/// Whether `bytes` are the part the pack data describes: exactly `size`
/// bytes carrying the declared `crc` of the decompressed VPK.
#[must_use]
pub fn verify_decompressed(bytes: &[u8], crc: u32, size: u64) -> bool {
    u64::try_from(bytes.len()).is_ok_and(|len| len == size) && crc32(bytes) == crc
}
