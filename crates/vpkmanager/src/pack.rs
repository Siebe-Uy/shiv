//! A minimal VPK v2 writer.
//!
//! Everything is written into the directory file's inline data section
//! (archive index `0x7fff`) rather than split across `_NNN.vpk` companions: an
//! edited hero skin is a handful of megabytes, and a single self-contained file
//! is what an addon folder wants.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};

use crate::error::{Result, VpkManagerError};

const VPK_SIGNATURE: u32 = 0x55aa_1234;
const VPK_VERSION: u32 = 2;
const INLINE_ARCHIVE_INDEX: u16 = 0x7fff;
const ENTRY_TERMINATOR: u16 = 0xffff;
const IO_CHUNK_BYTES: usize = 256 * 1024;

struct PackedEntry {
    filename: String,
    crc32: u32,
    offset: u32,
    length: u32,
}

type Tree = BTreeMap<String, BTreeMap<String, Vec<PackedEntry>>>;
type TreeBuild = (Tree, Vec<(PathBuf, u32)>, usize);

fn write_cstring(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(value.as_bytes());
    out.push(0);
}

fn write_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn write_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn safe_relative_path(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return None;
            }
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn collect_files(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(std::fs::DirEntry::path);

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_files(root, &path, files)?;
        } else if file_type.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|e| VpkManagerError::Vpk(format!("invalid pack path: {e}")))?;
            if let Some(safe) = safe_relative_path(relative) {
                files.push(safe);
            }
        }
    }

    Ok(())
}

fn split_entry_path(relative: &Path) -> Result<(String, String, String)> {
    let extension = relative
        .extension()
        .and_then(|value| value.to_str())
        .ok_or_else(|| {
            VpkManagerError::Vpk(format!(
                "packed file has no extension: {}",
                relative.display()
            ))
        })?
        .to_ascii_lowercase();
    let filename = relative
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| {
            VpkManagerError::Vpk(format!(
                "packed file has no filename: {}",
                relative.display()
            ))
        })?
        .to_ascii_lowercase();
    let parent = relative.parent().unwrap_or_else(|| Path::new(""));
    let path = if parent.as_os_str().is_empty() {
        " ".to_string()
    } else {
        parent
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => part.to_str().map(str::to_ascii_lowercase),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/")
    };

    Ok((extension, path, filename))
}

fn hash_file_crc32(source_path: &Path, relative: &Path, buf: &mut [u8]) -> Result<(u32, u32)> {
    let mut file = fs::File::open(source_path)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut total: u64 = 0;
    loop {
        let read = file.read(buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
        total = total.saturating_add(read as u64);
    }
    let length = u32::try_from(total).map_err(|_| {
        VpkManagerError::Vpk(format!(
            "packed file is too large for VPK: {}",
            relative.display()
        ))
    })?;
    Ok((hasher.finalize(), length))
}

fn build_tree(root: &Path, files: Vec<PathBuf>, buf: &mut [u8]) -> Result<TreeBuild> {
    let mut tree = Tree::new();
    let mut sources = Vec::with_capacity(files.len());
    let mut data_len: usize = 0;

    for relative in files {
        let source_path = root.join(&relative);
        let (crc32, length) = hash_file_crc32(&source_path, &relative, buf)?;
        let offset = u32::try_from(data_len)
            .map_err(|_| VpkManagerError::Vpk("VPK data section is too large".to_string()))?;
        data_len = data_len
            .checked_add(length as usize)
            .filter(|end| u32::try_from(*end).is_ok())
            .ok_or_else(|| VpkManagerError::Vpk("VPK data section is too large".to_string()))?;

        let (extension, path, filename) = split_entry_path(&relative)?;
        tree.entry(extension)
            .or_default()
            .entry(path)
            .or_default()
            .push(PackedEntry {
                filename,
                crc32,
                offset,
                length,
            });
        sources.push((source_path, length));
    }

    Ok((tree, sources, data_len))
}

fn build_directory_tree(tree: Tree) -> Vec<u8> {
    let mut out = Vec::new();
    for (extension, paths) in tree {
        write_cstring(&mut out, &extension);
        for (path, mut entries) in paths {
            entries.sort_by(|left, right| left.filename.cmp(&right.filename));
            write_cstring(&mut out, &path);
            for entry in entries {
                write_cstring(&mut out, &entry.filename);
                write_u32(&mut out, entry.crc32);
                write_u16(&mut out, 0);
                write_u16(&mut out, INLINE_ARCHIVE_INDEX);
                write_u32(&mut out, entry.offset);
                write_u32(&mut out, entry.length);
                write_u16(&mut out, ENTRY_TERMINATOR);
            }
            out.push(0);
        }
        out.push(0);
    }
    out.push(0);
    out
}

fn write_header(out: &mut Vec<u8>, tree_len: usize, data_len: usize) -> Result<()> {
    let tree_size = u32::try_from(tree_len)
        .map_err(|_| VpkManagerError::Vpk("VPK tree is too large".to_string()))?;
    let data_size = u32::try_from(data_len)
        .map_err(|_| VpkManagerError::Vpk("VPK data section is too large".to_string()))?;

    write_u32(out, VPK_SIGNATURE);
    write_u32(out, VPK_VERSION);
    write_u32(out, tree_size);
    write_u32(out, data_size);
    write_u32(out, 0);
    write_u32(out, 0);
    write_u32(out, 0);
    Ok(())
}

pub fn pack_directory(source_dir: &Path, output_path: &Path) -> Result<usize> {
    if !source_dir.is_dir() {
        return Err(VpkManagerError::Vpk(format!(
            "source directory does not exist: {}",
            source_dir.display()
        )));
    }

    if output_path.starts_with(source_dir) {
        return Err(VpkManagerError::Vpk(
            "output VPK cannot be written inside the packed files directory".to_string(),
        ));
    }

    let mut files = Vec::new();
    collect_files(source_dir, source_dir, &mut files)?;
    if files.is_empty() {
        return Err(VpkManagerError::Vpk(
            "workspace has no files to pack".to_string(),
        ));
    }

    let file_count = files.len();
    let mut buf = vec![0u8; IO_CHUNK_BYTES];
    let (tree, sources, data_len) = build_tree(source_dir, files, &mut buf)?;
    let directory_tree = build_directory_tree(tree);
    let mut header = Vec::with_capacity(28);
    write_header(&mut header, directory_tree.len(), data_len)?;

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = output_path.with_extension("vpk.tmp");
    if tmp_path.exists() {
        fs::remove_file(&tmp_path)?;
    }
    let write_result: Result<()> = (|| {
        let file = fs::File::create(&tmp_path)?;
        let mut writer = BufWriter::with_capacity(IO_CHUNK_BYTES, file);
        writer.write_all(&header)?;
        writer.write_all(&directory_tree)?;
        for (source_path, expected_len) in &sources {
            let mut src = fs::File::open(source_path)?;
            let mut remaining = u64::from(*expected_len);
            while remaining > 0 {
                let cap = buf.len().min(remaining as usize);
                let read = src.read(&mut buf[..cap])?;
                if read == 0 {
                    return Err(VpkManagerError::Vpk(format!(
                        "packed file shrunk during VPK write: {}",
                        source_path.display()
                    )));
                }
                writer.write_all(&buf[..read])?;
                remaining -= read as u64;
            }
        }
        writer.flush()?;
        let file = writer
            .into_inner()
            .map_err(std::io::IntoInnerError::into_error)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if output_path.exists() {
        fs::remove_file(output_path)?;
    }
    fs::rename(tmp_path, output_path)?;

    Ok(file_count)
}
