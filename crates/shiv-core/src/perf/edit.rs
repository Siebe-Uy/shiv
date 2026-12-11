//! Source-preserving `gameinfo.gi` line edits and post-edit parse verification.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::Path;

use kv_parser::{SourceDocument, SourceKind};

use super::catalog::{path_eq, path_key};
use super::gameinfo::{parse_doc, parse_options, rel};
use super::{ConfigEntry, OFF_TAG, PerfError, io_err};

pub(crate) fn has_addons_path(text: &str) -> bool {
    text.split('\n').any(|raw_line| {
        let line = raw_line.trim_start();
        let Some(after_game) = line.strip_prefix("Game") else {
            return false;
        };
        if !after_game.chars().next().is_some_and(char::is_whitespace) {
            return false;
        }
        let rest = after_game.trim_start();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        rest.starts_with("citadel/addons")
    })
}

/// `(body_start, body_end)` of the `SearchPaths` block, the span CompLock's
/// `Find` returns: after the `{` line, up to the line that closes the block.
pub(crate) fn search_block(text: &str) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut line = 0;
    while line < bytes.len() {
        if let Some(body) = search_open(bytes, line) {
            let end = closing_brace(bytes, body)?;
            return Some((body, end));
        }
        line = next_line(bytes, line)?;
    }
    None
}

fn search_open(bytes: &[u8], line: usize) -> Option<usize> {
    let mut j = line;
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'"') {
        j += 1;
    }
    let key = b"SearchPaths";
    if bytes.get(j..j + key.len()) != Some(key) {
        return None;
    }
    j += key.len();
    if bytes.get(j) == Some(&b'"') {
        j += 1;
    }
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\r') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\n') {
        j += 1;
        while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
            j += 1;
        }
    }
    if bytes.get(j) != Some(&b'{') {
        return None;
    }
    j += 1;
    while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
        j += 1;
    }
    if bytes.get(j) == Some(&b'\r') {
        j += 1;
    }
    if bytes.get(j) != Some(&b'\n') {
        return None;
    }
    Some(j + 1)
}

fn closing_brace(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    if from > 0 && bytes.get(from - 1) != Some(&b'\n') {
        i = next_line(bytes, from)?;
    }
    while i < bytes.len() {
        let mut j = i;
        while bytes.get(j).is_some_and(|b| *b == b' ' || *b == b'\t') {
            j += 1;
        }
        if bytes.get(j) == Some(&b'}') {
            return Some(i);
        }
        i = next_line(bytes, i)?;
    }
    None
}

fn next_line(bytes: &[u8], from: usize) -> Option<usize> {
    let n = bytes[from..].iter().position(|&b| b == b'\n')?;
    let next = from + n + 1;
    (next <= bytes.len()).then_some(next)
}

pub(crate) struct SearchEntry {
    pub(crate) key: String,
    pub(crate) path: String,
}

pub(crate) fn search_entries(body: &str) -> Vec<SearchEntry> {
    let mut pos = 0;
    let mut list = Vec::new();
    while pos < body.len() {
        let stop = body[pos..].find('\n').map_or(body.len(), |n| pos + n + 1);
        let line = &body[pos..stop];
        let code = line.split_once("//").map_or(line, |(code, _)| code);
        let mut toks = code
            .split([' ', '\t', '\r', '\n'])
            .filter(|t| !t.is_empty());
        if let (Some(key), Some(path)) = (toks.next(), toks.next()) {
            list.push(SearchEntry {
                key: key.trim_matches('"').to_lowercase(),
                path: path.trim_matches('"').replace('\\', "/").to_lowercase(),
            });
        }
        if stop == pos {
            break;
        }
        pos = stop;
    }
    list
}

/// Write `contents` to `path` through a unique temp file in the same folder.
pub(crate) fn write_atomic(
    path: &Path,
    contents: &[u8],
    permissions: Option<fs::Permissions>,
) -> Result<(), PerfError> {
    let permissions = permissions.or_else(|| fs::metadata(path).ok().map(|m| m.permissions()));
    crate::fs_util::write_atomic_with_permissions(path, contents, permissions)
        .map_err(io_err("replace", path))
}

/// One line of the text with its own ending.
pub(crate) struct Line<'a> {
    pub(crate) start: usize,
    pub(crate) content: &'a str,
    pub(crate) eol: &'a str,
}

pub(crate) fn split_lines(text: &str) -> Vec<Line<'_>> {
    let mut lines = Vec::new();
    let mut start = 0;
    for segment in text.split_inclusive('\n') {
        let content = segment
            .strip_suffix('\n')
            .map_or(segment, |s| s.strip_suffix('\r').unwrap_or(s));
        lines.push(Line {
            start,
            content,
            eol: &segment[content.len()..],
        });
        start += segment.len();
    }
    lines
}

fn line_index(lines: &[Line], offset: usize) -> usize {
    lines
        .partition_point(|l| l.start <= offset)
        .saturating_sub(1)
}

fn indent_of(content: &str) -> &str {
    &content[..content.len() - content.trim_start_matches([' ', '\t']).len()]
}

/// The token starting at byte `start`: its end and text without quotes.
/// Same rules as kv-parser with escape sequences off.
fn read_token(content: &str, start: usize) -> Option<(usize, &str)> {
    let rest = content.get(start..)?;
    if let Some(quoted) = rest.strip_prefix('"') {
        let close = quoted.find('"')?;
        return Some((start + close + 2, &quoted[..close]));
    }
    if rest.starts_with(['[', '#', '{', '}']) {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut end = 0;
    while end < bytes.len() {
        match bytes[end] {
            b' ' | b'\t' | b'\r' | b'\n' | b'"' | b'{' | b'}' => break,
            b'/' if matches!(bytes.get(end + 1), Some(b'/' | b'*')) => break,
            _ => end += 1,
        }
    }
    (end > 0).then(|| (start + end, &rest[..end]))
}

/// A `key value` line: the key, and the value token's range within the line.
pub(crate) fn parse_entry_line(content: &str) -> Option<(&str, Range<usize>)> {
    let key_start = indent_of(content).len();
    let (key_end, key) = read_token(content, key_start)?;
    let value_start = key_end + indent_of(&content[key_end..]).len();
    let (value_end, _) = read_token(content, value_start)?;
    let rest = content[value_end..].trim_start_matches([' ', '\t']);
    let alone = rest.is_empty() || rest.starts_with("//") || rest.starts_with('[');
    alone.then_some((key, value_start..value_end))
}

/// Whether `value` reads back as one token without quotes.
fn is_bare_token(value: &str) -> bool {
    !value.is_empty()
        && !value.starts_with('#')
        && !value.contains("//")
        && !value.contains("/*")
        && !value
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '{' | '}' | '[' | ']'))
}

fn is_writable_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Strings other code finds anywhere in gameinfo.gi (the addons mount).
fn is_reserved(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("citadel/addons") || lower.contains("searchpaths")
}

/// Whether `value` can be written between quotes without changing how
/// gameinfo.gi parses.
#[must_use]
pub fn is_writable_value(value: &str) -> bool {
    !value
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\' | '{' | '}'))
        && !value.contains("//")
        && !value.contains("/*")
        && !is_reserved(value)
}

/// `line` with the value token at `range` set to `value`, keeping its quoting.
fn with_value(line: &str, range: Range<usize>, value: &str) -> String {
    let original = &line[range.clone()];
    let token = if original.starts_with('"') || !is_bare_token(value) {
        format!("\"{value}\"")
    } else {
        value.to_string()
    };
    format!("{}{token}{}", &line[..range.start], &line[range.end..])
}

#[cold]
#[inline(never)]
fn entry_err(entry: &ConfigEntry, reason: impl Into<String>) -> PerfError {
    PerfError::entry(entry.path.join("/"), reason)
}

fn check_entry(entry: &ConfigEntry) -> Result<(), PerfError> {
    if entry.path.len() < 2 {
        return Err(entry_err(entry, "it is not inside a block"));
    }
    if entry.path[0].eq_ignore_ascii_case("FileSystem") {
        return Err(entry_err(entry, "FileSystem is never edited"));
    }
    if !entry.path.iter().all(|k| is_writable_key(k)) || entry.path.iter().any(|k| is_reserved(k)) {
        return Err(entry_err(entry, "it is not a key gameinfo.gi can hold"));
    }
    if entry
        .value
        .as_deref()
        .is_some_and(|v| !is_writable_value(v))
    {
        return Err(entry_err(
            entry,
            "the value has characters gameinfo.gi can't hold",
        ));
    }
    Ok(())
}

/// The edited text, or why it can't be edited safely.
pub(crate) fn edit(path: &Path, text: &str, entries: &[ConfigEntry]) -> Result<String, PerfError> {
    let doc = parse_doc(path, text)?;
    let lines = split_lines(text);
    let fallback_eol = if text.contains("\r\n") { "\r\n" } else { "\n" };

    let mut planned: Vec<&ConfigEntry> = Vec::new();
    for entry in entries {
        check_entry(entry)?;
        match planned.iter_mut().find(|e| path_eq(&e.path, &entry.path)) {
            Some(slot) => *slot = entry,
            None => planned.push(entry),
        }
    }

    let objects: Vec<(&[String], usize, usize)> = doc
        .sites
        .iter()
        .filter_map(|site| match site.kind {
            SourceKind::Object { open, close } => rel(site).map(|r| (r, open, close)),
            SourceKind::Scalar { .. } => None,
        })
        .collect();

    let mut replaced: HashMap<usize, String> = HashMap::new();
    let mut inserted: HashMap<usize, Vec<String>> = HashMap::new();
    for entry in &planned {
        apply_entry_edit(entry, &doc, &lines, &objects, &mut replaced, &mut inserted)?;
    }

    let mut out = String::with_capacity(text.len() + 64 * inserted.len());
    for (i, line) in lines.iter().enumerate() {
        let eol = if line.eol.is_empty() {
            fallback_eol
        } else {
            line.eol
        };
        for new in inserted.get(&i).into_iter().flatten() {
            out.push_str(new);
            out.push_str(eol);
        }
        out.push_str(replaced.get(&i).map_or(line.content, String::as_str));
        out.push_str(line.eol);
    }
    verify(path, &doc, &out, &planned)?;
    Ok(out)
}

fn apply_entry_edit(
    entry: &ConfigEntry,
    doc: &SourceDocument,
    lines: &[Line<'_>],
    objects: &[(&[String], usize, usize)],
    replaced: &mut HashMap<usize, String>,
    inserted: &mut HashMap<usize, Vec<String>>,
) -> Result<(), PerfError> {
    let scalars: Vec<(usize, &Range<usize>)> = doc
        .sites
        .iter()
        .filter_map(|site| match &site.kind {
            SourceKind::Scalar { value_range, .. }
                if rel(site).is_some_and(|r| path_eq(r, &entry.path)) =>
            {
                Some((site.key_start, value_range))
            }
            _ => None,
        })
        .collect();

    if !scalars.is_empty() {
        for (key_start, range) in scalars {
            let i = line_index(lines, key_start);
            let line = &lines[i];
            let local = range.start - line.start..range.end - line.start;
            if parse_entry_line(line.content).map(|(_, r)| r) != Some(local.clone()) {
                return Err(entry_err(entry, "it shares its line with other settings"));
            }
            let new = if let Some(value) = entry.value.as_deref() {
                with_value(line.content, local, value)
            } else {
                let indent = indent_of(line.content);
                format!("{indent}{OFF_TAG}{}", &line.content[indent.len()..])
            };
            replaced.insert(i, new);
        }
        return Ok(());
    }

    let Some(value) = entry.value.as_deref() else {
        return Ok(());
    };
    if objects.iter().any(|(r, ..)| path_eq(r, &entry.path)) {
        return Err(entry_err(
            entry,
            "it is a block in gameinfo.gi, not a value",
        ));
    }
    insert_into_block(entry, value, doc, lines, objects, replaced, inserted)
}

fn insert_into_block(
    entry: &ConfigEntry,
    value: &str,
    doc: &SourceDocument,
    lines: &[Line<'_>],
    objects: &[(&[String], usize, usize)],
    replaced: &mut HashMap<usize, String>,
    inserted: &mut HashMap<usize, Vec<String>>,
) -> Result<(), PerfError> {
    let (parent, key) = entry.path.split_at(entry.path.len() - 1);
    let key = &key[0];
    let Some(&(_, open, close)) = objects.iter().rev().find(|(r, ..)| path_eq(r, parent)) else {
        return Err(entry_err(
            entry,
            format!("gameinfo.gi has no {} block", parent.join("/")),
        ));
    };
    let (open_line, close_line) = (line_index(lines, open), line_index(lines, close));

    let nested: Vec<(usize, usize)> = objects
        .iter()
        .filter(|(r, o, c)| r.len() == parent.len() + 1 && *o > open && *c < close)
        .map(|&(_, o, c)| (o, c))
        .collect();
    let restored = (open_line + 1..close_line).find_map(|i| {
        let line = &lines[i];
        if nested
            .iter()
            .any(|&(o, c)| line.start > o && line.start < c)
        {
            return None;
        }
        let indent = indent_of(line.content);
        let rest = line.content[indent.len()..].strip_prefix(OFF_TAG)?;
        let (k, range) = parse_entry_line(rest)?;
        k.eq_ignore_ascii_case(key)
            .then(|| (i, format!("{indent}{}", with_value(rest, range, value))))
    });
    if let Some((i, new)) = restored {
        replaced.insert(i, new);
        return Ok(());
    }

    let before_close = &lines[close_line].content[..close - lines[close_line].start];
    if open_line == close_line || !before_close.trim().is_empty() {
        return Err(entry_err(
            entry,
            format!("the {} block closes on a shared line", parent.join("/")),
        ));
    }
    let indent = doc
        .sites
        .iter()
        .filter(|s| s.key_start > open && s.key_start < close)
        .find(|s| rel(s).is_some_and(|r| r.len() == parent.len() + 1))
        .map_or_else(
            || format!("{}\t", indent_of(lines[close_line].content)),
            |s| {
                let line = &lines[line_index(lines, s.key_start)];
                indent_of(line.content).to_string()
            },
        );
    inserted
        .entry(close_line)
        .or_default()
        .push(format!("{indent}\"{key}\"\t\t\"{value}\""));
    Ok(())
}

/// The edited text parses, keeps its blocks and every value not planned, and
/// holds exactly the planned values.
fn verify(
    path: &Path,
    before: &SourceDocument,
    text: &str,
    planned: &[&ConfigEntry],
) -> Result<(), PerfError> {
    let failed = |reason: &str| PerfError::unparsable(path, format!("the edit {reason}"));
    let after =
        SourceDocument::parse(text, parse_options()).map_err(|_| failed("would not parse back"))?;
    let planned_keys: HashSet<String> = planned.iter().map(|e| path_key(&e.path)).collect();
    let others = |doc: &SourceDocument| -> Vec<(String, Option<String>)> {
        doc.sites
            .iter()
            .filter(|s| !rel(s).is_some_and(|r| planned_keys.contains(&path_key(r))))
            .map(|s| {
                let value = match &s.kind {
                    SourceKind::Scalar { value, .. } => Some(value.clone()),
                    SourceKind::Object { .. } => None,
                };
                (path_key(&s.path), value)
            })
            .collect()
    };
    if others(before) != others(&after) {
        return Err(failed("would change other settings"));
    }
    for entry in planned {
        let values: Vec<&str> = after
            .sites
            .iter()
            .filter(|s| rel(s).is_some_and(|r| path_eq(r, &entry.path)))
            .filter_map(|s| match &s.kind {
                SourceKind::Scalar { value, .. } => Some(value.as_str()),
                SourceKind::Object { .. } => None,
            })
            .collect();
        let ok = match entry.value.as_deref() {
            Some(v) => !values.is_empty() && values.iter().all(|x| *x == v),
            None => values.is_empty(),
        };
        if !ok {
            return Err(failed(&format!("would not set {}", entry.path.join("/"))));
        }
    }
    Ok(())
}
