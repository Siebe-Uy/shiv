//! Wire types for the Deadlock Mods API. Only fields the Browse/Install
//! screens need are modelled; everything non-essential is optional so an API
//! addition or a null never breaks parsing. Unknown fields are ignored.

use std::fmt;
use std::io;

use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::http::deserialize_null_default;

/// One mod from `GET /v2/mods`. `id`, `remote_id` and `name` are required: a row
/// missing any of them is invalid. A null in a non-Option field also makes the
/// row invalid (`list_mods` skips such rows). Dates are kept as the ISO-8601 strings the API
/// sends: they sort correctly as text and avoid a date dependency.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModDto {
    /// Remote (`GameBanana`) id; this is what `/v2/mods/{id}/downloads` takes.
    pub remote_id: String,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub remote_url: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub likes: u64,
    #[serde(default)]
    pub download_count: u64,
    #[serde(default)]
    pub downloadable: bool,
    #[serde(default)]
    pub images: Vec<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub hero: Option<String>,
    #[serde(default)]
    pub is_audio: bool,
    #[serde(default, rename = "isNSFW")]
    pub is_nsfw: bool,
    #[serde(default)]
    pub remote_added_at: Option<String>,
    #[serde(default)]
    pub remote_updated_at: Option<String>,
    #[serde(default)]
    pub files_updated_at: Option<String>,
    /// The author's catalog id (`/v2/mod-authors/{id}`); groups a mod's author's mods.
    #[serde(default)]
    pub mod_author_id: Option<String>,
    #[serde(default)]
    pub metadata: Option<Box<ModMetadata>>,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(std::mem::size_of::<ModDto>() <= 368);

/// Extra per-mod data. Every part is optional and lenient: a bad entry here
/// must never invalidate the mod row.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModMetadata {
    #[serde(default)]
    pub donation_links: Option<Vec<DonationLink>>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct DonationLink {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
}

const DONATION_HOSTS: &[&str] = &[
    "ko-fi.com",
    "patreon.com",
    "buymeacoffee.com",
    "paypal.com",
    "paypal.me",
    "liberapay.com",
];

/// True for an `https` URL on a known donation host (a `www.` prefix is
/// fine). Ports, credentials, whitespace and control characters are refused.
#[must_use]
pub fn is_donation_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty() || host.contains(['@', ':', '\\']) {
        return false;
    }
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    DONATION_HOSTS.contains(&host)
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.filter(|s| !s.is_empty())
}

fn shrink_opt(opt: &mut Option<String>) {
    if let Some(s) = opt {
        s.shrink_to_fit();
    }
}

fn shrink_str_vec(vec: &mut Vec<String>) {
    for s in vec.iter_mut() {
        s.shrink_to_fit();
    }
    vec.shrink_to_fit();
}

impl DonationLink {
    /// Release excess capacity from parsed URL and platform buffers.
    pub fn shrink_to_fit(&mut self) {
        shrink_opt(&mut self.url);
        shrink_opt(&mut self.platform);
    }
}

impl ModMetadata {
    /// Release excess capacity from nested donation link allocations.
    pub fn shrink_to_fit(&mut self) {
        if let Some(links) = &mut self.donation_links {
            for link in links.iter_mut() {
                link.shrink_to_fit();
            }
            links.shrink_to_fit();
        }
    }
}

impl ModDto {
    /// Release excess capacity across every owned string and vector field so a
    /// long-lived catalog keeps minimal heap slack.
    pub fn shrink_to_fit(&mut self) {
        self.remote_id.shrink_to_fit();
        self.id.shrink_to_fit();
        self.name.shrink_to_fit();
        shrink_opt(&mut self.description);
        shrink_opt(&mut self.remote_url);
        shrink_opt(&mut self.category);
        shrink_opt(&mut self.author);
        shrink_str_vec(&mut self.images);
        shrink_opt(&mut self.thumbnail_url);
        shrink_opt(&mut self.hero);
        shrink_opt(&mut self.remote_added_at);
        shrink_opt(&mut self.remote_updated_at);
        shrink_opt(&mut self.files_updated_at);
        shrink_opt(&mut self.mod_author_id);
        if let Some(meta) = &mut self.metadata {
            meta.shrink_to_fit();
        }
    }

    /// Preferred thumbnail URL, falling back to the first gallery image when identical or omitted.
    #[must_use]
    pub fn effective_thumbnail_url(&self) -> Option<&str> {
        self.thumbnail_url
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.images.first().map(String::as_str))
            .filter(|s| !s.is_empty())
    }

    /// The first donation link the author offers on a known host, as
    /// `(platform, url)`. The platform falls back to `"Support the author"`.
    #[must_use]
    pub fn donation_link(&self) -> Option<(&str, &str)> {
        let links = self.metadata.as_ref()?.donation_links.as_ref()?;
        links.iter().find_map(|l| {
            let url = l.url.as_deref()?.trim();
            is_donation_url(url).then(|| {
                let platform = l
                    .platform
                    .as_deref()
                    .map(str::trim)
                    .filter(|p| !p.is_empty());
                (platform.unwrap_or("Support the author"), url)
            })
        })
    }

    /// The mod's file version: the date its files changed, else its `GameBanana`
    /// update date. Shiv records this in the sidecar at install time and
    /// compares it with the catalog to spot updates. Empty strings count as missing.
    #[must_use]
    pub fn version(&self) -> Option<&str> {
        non_empty(self.files_updated_at.as_deref())
            .or_else(|| non_empty(self.remote_updated_at.as_deref()))
    }

    /// When the mod last changed: the `GameBanana` update date, else the date
    /// its files changed. Empty strings count as missing.
    #[must_use]
    pub fn last_updated(&self) -> Option<&str> {
        non_empty(self.remote_updated_at.as_deref())
            .or_else(|| non_empty(self.files_updated_at.as_deref()))
    }
}

/// One downloadable file from `GET /v2/mods/{id}/downloads`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadFile {
    pub url: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub name: String,
    /// Bytes; the API reports 0 for override downloads of unknown size.
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub md5_checksum: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct DownloadsResponse {
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub downloads: Vec<DownloadFile>,
}

/// Selected download metadata inside a DMM shared profile payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedProfileDownload {
    pub remote_id: String,
    pub file: String,
    pub url: String,
    #[serde(default)]
    pub size: u64,
}

/// One file inside a shared mod's multi-file selection tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedProfileModFile {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub is_selected: bool,
    #[serde(default)]
    pub archive_name: String,
}

/// Selected VPK file tree stored alongside a shared profile mod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedProfileFileTree {
    #[serde(default)]
    pub files: Vec<SharedProfileModFile>,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default)]
    pub has_multiple_files: bool,
}

/// One mod reference in a shared profile (`v1`/`v2`/`v3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedProfileMod {
    pub remote_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub submission_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_download: Option<SharedProfileDownload>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_downloads: Option<Vec<SharedProfileDownload>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_tree: Option<SharedProfileFileTree>,
}

/// Inner payload of a DMM shared profile document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedProfilePayload {
    #[serde(default)]
    pub mods: Vec<SharedProfileMod>,
    #[serde(default)]
    pub load_order: Vec<String>,
}

/// Shared profile document returned by `GET /v2/profiles/{id}` and sent to `POST /v2/profiles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedProfile {
    pub version: String,
    pub payload: SharedProfilePayload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ShareProfileRequest {
    pub hardware_id: String,
    pub name: String,
    pub version: String,
    pub profile: SharedProfile,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct ShareProfileResponse {
    pub id: Option<String>,
    pub status: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// Serialize a catalog slice directly to `writer` as JSON.
///
/// # Errors
///
/// Returns [`ApiError::Parse`] when serialization or writing fails.
pub fn write_catalog_writer(writer: impl io::Write, mods: &[ModDto]) -> Result<(), ApiError> {
    serde_json::to_writer(writer, mods).map_err(|e| ApiError::Parse(e.to_string()))
}

/// Stream-parse a JSON catalog array (`GET /v2/mods`) from `reader`, skipping invalid elements.
///
/// # Errors
///
/// Returns [`ApiError::Parse`] on malformed JSON syntax or [`ApiError::Network`]
/// when reading `reader` fails.
pub fn parse_catalog_reader(
    reader: impl io::Read,
    capacity_hint: usize,
) -> Result<Vec<ModDto>, ApiError> {
    let mut stream = ChunkReader::new(reader);
    match stream.next_non_ws()? {
        Some(b'[') => stream.cursor += 1,
        _ => {
            return Err(ApiError::Parse(
                "expected a JSON array of catalog mods".into(),
            ));
        }
    }
    if matches!(stream.next_non_ws()?, Some(b']')) {
        stream.cursor += 1;
        stream.ensure_trailing_ws_only()?;
        return Ok(Vec::new());
    }

    let mut mods = Vec::with_capacity(capacity_hint);
    loop {
        let Some(first) = stream.next_non_ws()? else {
            return Err(ApiError::Parse("unexpected EOF in catalog array".into()));
        };
        if first == b']' {
            return Err(ApiError::Parse("trailing comma in catalog array".into()));
        }
        let mut elem_start = stream.cursor;
        let elem_end = match first {
            b'{' | b'[' => stream.scan_container(&mut elem_start)?,
            b'"' => stream.scan_quoted(&mut elem_start)?,
            _ => stream.scan_primitive(&mut elem_start)?,
        };
        let row: StreamingRow = serde_json::from_slice(&stream.buf[elem_start..elem_end])
            .map_err(|e| ApiError::Parse(e.to_string()))?;
        if let Some(m) = row.0 {
            mods.push(m);
        }
        match stream.next_non_ws()? {
            Some(b',') => stream.cursor += 1,
            Some(b']') => {
                stream.cursor += 1;
                stream.ensure_trailing_ws_only()?;
                return Ok(mods);
            }
            _ => {
                return Err(ApiError::Parse(
                    "expected ',' or ']' after catalog array entry".into(),
                ));
            }
        }
    }
}

const CATALOG_CHUNK: usize = 256 * 1024;

struct ChunkReader<R> {
    reader: R,
    buf: Vec<u8>,
    cursor: usize,
    filled: usize,
    eof: bool,
}

impl<R: io::Read> ChunkReader<R> {
    fn new(reader: R) -> Self {
        Self {
            reader,
            buf: vec![0u8; CATALOG_CHUNK],
            cursor: 0,
            filled: 0,
            eof: false,
        }
    }

    fn compact_and_fill(&mut self, keep_from: &mut usize) -> Result<bool, ApiError> {
        if self.eof {
            return Ok(false);
        }
        let keep = *keep_from;
        if keep > 0 {
            let unread = self.filled - keep;
            self.buf.copy_within(keep..self.filled, 0);
            self.cursor -= keep;
            self.filled = unread;
            *keep_from = 0;
        }
        if self.filled == self.buf.len() {
            let new_len = self.buf.len().saturating_mul(2);
            self.buf.resize(new_len, 0);
        }
        loop {
            match self.reader.read(&mut self.buf[self.filled..]) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(false);
                }
                Ok(n) => {
                    self.filled += n;
                    return Ok(true);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(ApiError::Network(e.to_string())),
            }
        }
    }

    fn next_non_ws(&mut self) -> Result<Option<u8>, ApiError> {
        loop {
            while self.cursor < self.filled {
                let b = self.buf[self.cursor];
                if !matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                    return Ok(Some(b));
                }
                self.cursor += 1;
            }
            let mut keep = self.cursor;
            if !self.compact_and_fill(&mut keep)? {
                return Ok(None);
            }
        }
    }

    fn scan_quoted(&mut self, elem_start: &mut usize) -> Result<usize, ApiError> {
        self.cursor += 1;
        loop {
            if self.cursor == self.filled && !self.compact_and_fill(elem_start)? {
                return Err(ApiError::Parse("unterminated JSON string".into()));
            }
            if let Some(rel) = memchr::memchr2(b'"', b'\\', &self.buf[self.cursor..self.filled]) {
                self.cursor += rel;
                let hit = self.buf[self.cursor];
                self.cursor += 1;
                if hit == b'"' {
                    return Ok(self.cursor);
                }
                if self.cursor == self.filled && !self.compact_and_fill(elem_start)? {
                    return Err(ApiError::Parse("unterminated string escape".into()));
                }
                self.cursor += 1;
            } else {
                self.cursor = self.filled;
            }
        }
    }

    fn scan_container(&mut self, elem_start: &mut usize) -> Result<usize, ApiError> {
        let mut depth: usize = 0;
        let mut in_str = false;
        loop {
            if self.cursor == self.filled && !self.compact_and_fill(elem_start)? {
                return Err(ApiError::Parse("unexpected EOF in catalog entry".into()));
            }
            if in_str {
                if let Some(rel) = memchr::memchr2(b'"', b'\\', &self.buf[self.cursor..self.filled])
                {
                    self.cursor += rel;
                    let hit = self.buf[self.cursor];
                    self.cursor += 1;
                    if hit == b'"' {
                        in_str = false;
                    } else {
                        if self.cursor == self.filled && !self.compact_and_fill(elem_start)? {
                            return Err(ApiError::Parse("unterminated string escape".into()));
                        }
                        self.cursor += 1;
                    }
                } else {
                    self.cursor = self.filled;
                }
                continue;
            }
            let end = self.filled;
            let mut i = self.cursor;
            while i < end {
                match self.buf[i] {
                    b'"' => {
                        self.cursor = i + 1;
                        in_str = true;
                        break;
                    }
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            self.cursor = i;
                            return Ok(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            if !in_str {
                self.cursor = end;
            }
        }
    }

    fn scan_primitive(&mut self, elem_start: &mut usize) -> Result<usize, ApiError> {
        loop {
            if self.cursor == self.filled && !self.compact_and_fill(elem_start)? {
                return Ok(self.cursor);
            }
            while self.cursor < self.filled {
                if matches!(
                    self.buf[self.cursor],
                    b' ' | b'\t' | b'\r' | b'\n' | b',' | b']'
                ) {
                    return Ok(self.cursor);
                }
                self.cursor += 1;
            }
        }
    }

    fn ensure_trailing_ws_only(&mut self) -> Result<(), ApiError> {
        if self.next_non_ws()?.is_some() {
            return Err(ApiError::Parse(
                "trailing characters after catalog array".into(),
            ));
        }
        Ok(())
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct CatalogRows(pub Vec<ModDto>);

impl<'de> Deserialize<'de> for CatalogRows {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RowsVisitor;

        impl<'de> Visitor<'de> for RowsVisitor {
            type Value = CatalogRows;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON array of catalog mods")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut mods = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                while let Some(row) = seq.next_element::<StreamingRow>()? {
                    if let Some(m) = row.0 {
                        mods.push(m);
                    }
                }
                Ok(CatalogRows(mods))
            }
        }

        deserializer.deserialize_seq(RowsVisitor)
    }
}

struct StreamingRow(Option<ModDto>);

impl<'de> Deserialize<'de> for StreamingRow {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(StreamingRowVisitor)
    }
}

struct StreamingRowVisitor;

impl<'de> Visitor<'de> for StreamingRowVisitor {
    type Value = StreamingRow;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a catalog mod object")
    }

    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
        Ok(StreamingRow(None))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(StreamingRow(None))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut dto = ModDto::default();
        let mut has_id = false;
        let mut has_remote_id = false;
        let mut has_name = false;
        let mut valid = true;

        while let Some(key) = map.next_key::<ModField>()? {
            if !valid {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            valid = apply_mod_field(
                key,
                &mut map,
                &mut dto,
                &mut has_id,
                &mut has_remote_id,
                &mut has_name,
            )?;
        }

        if valid && has_id && has_remote_id && has_name {
            if let (Some(thumb), Some(first)) = (
                dto.thumbnail_url.as_deref(),
                dto.images.first().map(String::as_str),
            ) && thumb == first
            {
                dto.thumbnail_url = None;
            }
            Ok(StreamingRow(Some(dto)))
        } else {
            Ok(StreamingRow(None))
        }
    }
}

#[inline]
fn set_req_str<'de, A: MapAccess<'de>>(
    map: &mut A,
    target: &mut String,
    seen: &mut bool,
) -> Result<bool, A::Error> {
    match map.next_value::<StrictString>()?.0 {
        Some(v) => {
            *target = v;
            *seen = true;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[inline]
fn set_opt_str<'de, A: MapAccess<'de>>(
    map: &mut A,
    target: &mut Option<String>,
) -> Result<bool, A::Error> {
    match map.next_value::<OptString>()?.0 {
        FieldValue::Valid(v) => {
            *target = v;
            Ok(true)
        }
        FieldValue::Invalid => Ok(false),
    }
}

#[inline]
fn set_bool<'de, A: MapAccess<'de>>(map: &mut A, target: &mut bool) -> Result<bool, A::Error> {
    match map.next_value::<StrictBool>()?.0 {
        Some(v) => {
            *target = v;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[inline]
fn set_u64<'de, A: MapAccess<'de>>(map: &mut A, target: &mut u64) -> Result<bool, A::Error> {
    match map.next_value::<StrictU64>()?.0 {
        Some(v) => {
            *target = v;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[inline]
fn set_str_vec<'de, A: MapAccess<'de>>(
    map: &mut A,
    target: &mut Vec<String>,
) -> Result<bool, A::Error> {
    match map.next_value::<StrictStringVec>()?.0 {
        Some(v) => {
            *target = v;
            Ok(true)
        }
        None => Ok(false),
    }
}

#[derive(Clone, Copy)]
enum ModField {
    Id,
    RemoteId,
    Name,
    Description,
    RemoteUrl,
    Category,
    Author,
    Likes,
    DownloadCount,
    Downloadable,
    Images,
    ThumbnailUrl,
    Hero,
    IsAudio,
    IsNsfw,
    RemoteAddedAt,
    RemoteUpdatedAt,
    FilesUpdatedAt,
    ModAuthorId,
    Metadata,
    Other,
}

impl<'de> Deserialize<'de> for ModField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = ModField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a mod JSON field name")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "id" => ModField::Id,
                    "remoteId" => ModField::RemoteId,
                    "name" => ModField::Name,
                    "description" => ModField::Description,
                    "remoteUrl" => ModField::RemoteUrl,
                    "category" => ModField::Category,
                    "author" => ModField::Author,
                    "likes" => ModField::Likes,
                    "downloadCount" => ModField::DownloadCount,
                    "downloadable" => ModField::Downloadable,
                    "images" => ModField::Images,
                    "thumbnailUrl" => ModField::ThumbnailUrl,
                    "hero" => ModField::Hero,
                    "isAudio" => ModField::IsAudio,
                    "isNSFW" => ModField::IsNsfw,
                    "remoteAddedAt" => ModField::RemoteAddedAt,
                    "remoteUpdatedAt" => ModField::RemoteUpdatedAt,
                    "filesUpdatedAt" => ModField::FilesUpdatedAt,
                    "modAuthorId" => ModField::ModAuthorId,
                    "metadata" => ModField::Metadata,
                    _ => ModField::Other,
                })
            }
        }
        deserializer.deserialize_str(V)
    }
}

#[inline]
fn apply_mod_field<'de, A: MapAccess<'de>>(
    key: ModField,
    map: &mut A,
    dto: &mut ModDto,
    has_id: &mut bool,
    has_remote_id: &mut bool,
    has_name: &mut bool,
) -> Result<bool, A::Error> {
    match key {
        ModField::Id => set_req_str(map, &mut dto.id, has_id),
        ModField::RemoteId => set_req_str(map, &mut dto.remote_id, has_remote_id),
        ModField::Name => set_req_str(map, &mut dto.name, has_name),
        ModField::Description => set_opt_str(map, &mut dto.description),
        ModField::RemoteUrl => set_opt_str(map, &mut dto.remote_url),
        ModField::Category => set_opt_str(map, &mut dto.category),
        ModField::Author => set_opt_str(map, &mut dto.author),
        ModField::Likes => set_u64(map, &mut dto.likes),
        ModField::DownloadCount => set_u64(map, &mut dto.download_count),
        ModField::Downloadable => set_bool(map, &mut dto.downloadable),
        ModField::Images => set_str_vec(map, &mut dto.images),
        ModField::ThumbnailUrl => set_opt_str(map, &mut dto.thumbnail_url),
        ModField::Hero => set_opt_str(map, &mut dto.hero),
        ModField::IsAudio => set_bool(map, &mut dto.is_audio),
        ModField::IsNsfw => set_bool(map, &mut dto.is_nsfw),
        ModField::RemoteAddedAt => set_opt_str(map, &mut dto.remote_added_at),
        ModField::RemoteUpdatedAt => set_opt_str(map, &mut dto.remote_updated_at),
        ModField::FilesUpdatedAt => set_opt_str(map, &mut dto.files_updated_at),
        ModField::ModAuthorId => set_opt_str(map, &mut dto.mod_author_id),
        ModField::Metadata => match map.next_value::<OptMetadata>()?.0 {
            FieldValue::Valid(v) => {
                dto.metadata = v;
                Ok(true)
            }
            FieldValue::Invalid => Ok(false),
        },
        ModField::Other => {
            map.next_value::<IgnoredAny>()?;
            Ok(true)
        }
    }
}

#[derive(Clone, Copy)]
enum MetadataField {
    DonationLinks,
    Other,
}

impl<'de> Deserialize<'de> for MetadataField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = MetadataField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a metadata field name")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(if v == "donationLinks" {
                    MetadataField::DonationLinks
                } else {
                    MetadataField::Other
                })
            }
        }
        deserializer.deserialize_str(V)
    }
}

#[derive(Clone, Copy)]
enum DonationLinkField {
    Url,
    Platform,
    Other,
}

impl<'de> Deserialize<'de> for DonationLinkField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = DonationLinkField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a donation link field name")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(match v {
                    "url" => DonationLinkField::Url,
                    "platform" => DonationLinkField::Platform,
                    _ => DonationLinkField::Other,
                })
            }
        }
        deserializer.deserialize_str(V)
    }
}

fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

fn drain_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
    Ok(())
}

struct StrictString(Option<String>);
impl<'de> Deserialize<'de> for StrictString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictString;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("string")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(StrictString(Some(v.to_owned())))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(StrictString(Some(v)))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(StrictString(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(StrictString(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(StrictString(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(StrictString(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictString(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(StrictString(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(StrictString(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

enum FieldValue<T> {
    Invalid,
    Valid(Option<T>),
}

struct OptString(FieldValue<String>);
impl<'de> Deserialize<'de> for OptString {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptString;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional string")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Valid(None)))
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Valid(Some(v.to_owned()))))
            }
            fn visit_string<E: de::Error>(self, v: String) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Valid(Some(v))))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Invalid))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Invalid))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Invalid))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptString(FieldValue::Invalid))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(OptString(FieldValue::Invalid))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(OptString(FieldValue::Invalid))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct StrictU64(Option<u64>);
impl<'de> Deserialize<'de> for StrictU64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictU64;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("u64")
            }
            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(StrictU64(Some(v)))
            }
            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(StrictU64(u64::try_from(v).ok()))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(StrictU64(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(StrictU64(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(StrictU64(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictU64(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(StrictU64(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(StrictU64(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct StrictBool(Option<bool>);
impl<'de> Deserialize<'de> for StrictBool {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictBool;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("bool")
            }
            fn visit_bool<E: de::Error>(self, v: bool) -> Result<Self::Value, E> {
                Ok(StrictBool(Some(v)))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(StrictBool(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(StrictBool(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(StrictBool(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(StrictBool(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictBool(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(StrictBool(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(StrictBool(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct StrictStringVec(Option<Vec<String>>);
impl<'de> Deserialize<'de> for StrictStringVec {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictStringVec;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("array of strings")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = Vec::with_capacity(seq.size_hint().unwrap_or(0));
                let mut valid = true;
                while let Some(elem) = seq.next_element::<StrictString>()? {
                    match elem.0 {
                        Some(s) if valid => out.push(s),
                        _ => valid = false,
                    }
                }
                Ok(StrictStringVec(valid.then_some(out)))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictStringVec(None))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(StrictStringVec(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptMetadata(FieldValue<Box<ModMetadata>>);
impl<'de> Deserialize<'de> for OptMetadata {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptMetadata;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional metadata object")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Valid(None)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut donation_links = None;
                let mut valid = true;
                while let Some(key) = map.next_key::<MetadataField>()? {
                    if !valid {
                        map.next_value::<IgnoredAny>()?;
                        continue;
                    }
                    match key {
                        MetadataField::DonationLinks => {
                            match map.next_value::<OptDonationLinks>()?.0 {
                                FieldValue::Valid(v) => donation_links = v,
                                FieldValue::Invalid => valid = false,
                            }
                        }
                        MetadataField::Other => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(OptMetadata(if valid {
                    FieldValue::Valid(donation_links.map(|links| {
                        Box::new(ModMetadata {
                            donation_links: Some(links),
                        })
                    }))
                } else {
                    FieldValue::Invalid
                }))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Invalid))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Invalid))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Invalid))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Invalid))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OptMetadata(FieldValue::Invalid))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(OptMetadata(FieldValue::Invalid))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct OptDonationLinks(FieldValue<Vec<DonationLink>>);
impl<'de> Deserialize<'de> for OptDonationLinks {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = OptDonationLinks;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("optional array of donation links")
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Valid(None)))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut first_valid: Option<DonationLink> = None;
                let mut valid = true;
                while let Some(item) = seq.next_element::<StrictDonationLink>()? {
                    match item.0 {
                        Some(link) if valid => {
                            if first_valid.is_none()
                                && link
                                    .url
                                    .as_deref()
                                    .map(str::trim)
                                    .is_some_and(is_donation_url)
                            {
                                first_valid = Some(link);
                            }
                        }
                        _ => valid = false,
                    }
                }
                Ok(OptDonationLinks(if valid {
                    FieldValue::Valid(first_valid.map(|link| vec![link]))
                } else {
                    FieldValue::Invalid
                }))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                drain_map(map)?;
                Ok(OptDonationLinks(FieldValue::Invalid))
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct StrictDonationLink(Option<DonationLink>);
impl<'de> Deserialize<'de> for StrictDonationLink {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = StrictDonationLink;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("donation link object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut link = DonationLink::default();
                let mut valid = true;
                while let Some(key) = map.next_key::<DonationLinkField>()? {
                    if !valid {
                        map.next_value::<IgnoredAny>()?;
                        continue;
                    }
                    match key {
                        DonationLinkField::Url => match map.next_value::<OptString>()?.0 {
                            FieldValue::Valid(v) => link.url = v,
                            FieldValue::Invalid => valid = false,
                        },
                        DonationLinkField::Platform => match map.next_value::<OptString>()?.0 {
                            FieldValue::Valid(v) => link.platform = v,
                            FieldValue::Invalid => valid = false,
                        },
                        DonationLinkField::Other => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(StrictDonationLink(valid.then_some(link)))
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_u64<E: de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_unit<E: de::Error>(self) -> Result<Self::Value, E> {
                Ok(StrictDonationLink(None))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
                drain_seq(seq)?;
                Ok(StrictDonationLink(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donation_urls_need_https_and_a_known_host() {
        assert!(is_donation_url("https://ko-fi.com/lilotty"));
        assert!(is_donation_url("https://www.patreon.com/x"));
        assert!(is_donation_url("https://PayPal.me/x"));
        assert!(!is_donation_url("http://ko-fi.com/x"));
        assert!(!is_donation_url("https://evil.test/ko-fi.com"));
        assert!(!is_donation_url("https://ko-fi.com@evil.test/x"));
        assert!(!is_donation_url("https://ko-fi.com.evil.test/x"));
        assert!(!is_donation_url("https://ko-fi.com:444/x"));
        assert!(!is_donation_url("https://ko-fi.com/x\nbar"));
        assert!(!is_donation_url("https://ko-fi.com/x y"));
        assert!(!is_donation_url("javascript:alert(1)"));
        assert!(!is_donation_url(""));
    }

    #[test]
    fn a_mod_offers_its_first_safe_donation_link() {
        let m: ModDto = serde_json::from_str(
            r#"{"id":"a","remoteId":"1","name":"n","modAuthorId":"auth",
            "metadata":{"donationLinks":[{"url":"https://evil.test/x","platform":"Ko-fi"},
            {"platform":"Patreon"},{"url":"https://ko-fi.com/me","platform":"Ko-fi"}]}}"#,
        )
        .unwrap();
        assert_eq!(m.donation_link(), Some(("Ko-fi", "https://ko-fi.com/me")));
        assert_eq!(m.mod_author_id.as_deref(), Some("auth"));
        let none: ModDto = serde_json::from_str(
            r#"{"id":"a","remoteId":"1","name":"n","metadata":{"donationLinks":null}}"#,
        )
        .unwrap();
        assert_eq!(none.donation_link(), None);
    }

    #[test]
    fn streaming_catalog_rows_skips_malformed_entries_without_failing() {
        let rows: CatalogRows = serde_json::from_str(
            r#"[
                {"id":"ok","remoteId":"1","name":"Good","likes":5,"unknown":{"nested":[1,2]}},
                {"id":"missing-name","remoteId":"2"},
                {"id":"null-likes","remoteId":"3","name":"Bad","likes":null},
                42,
                null,
                {"id":"ok2","remoteId":"4","name":"Good 2","tags":["a","b"]}
            ]"#,
        )
        .unwrap();
        assert_eq!(rows.0.len(), 2);
        assert_eq!(rows.0[0].id, "ok");
        assert_eq!(rows.0[1].id, "ok2");
    }

    #[test]
    fn shrink_to_fit_trims_spare_capacity_without_altering_values() {
        let mut s = String::with_capacity(256);
        s.push_str("abc");
        let mut dto = ModDto {
            id: s.clone(),
            remote_id: "1".into(),
            name: "Mod".into(),
            description: Some(s.clone()),
            metadata: Some(Box::new(ModMetadata {
                donation_links: Some({
                    let mut v = Vec::with_capacity(8);
                    let mut url = String::with_capacity(128);
                    url.push_str("https://ko-fi.com/x");
                    v.push(DonationLink {
                        url: Some(url),
                        platform: Some(String::with_capacity(32)),
                    });
                    v
                }),
            })),
            ..ModDto::default()
        };
        dto.shrink_to_fit();
        assert_eq!(dto.id, "abc");
        assert_eq!(dto.id.capacity(), dto.id.len());
        assert_eq!(dto.description.as_ref().unwrap().capacity(), 3);
        let links = dto
            .metadata
            .as_ref()
            .unwrap()
            .donation_links
            .as_ref()
            .unwrap();
        assert_eq!(links.capacity(), links.len());
        assert_eq!(links[0].url.as_ref().unwrap().capacity(), 19);
    }

    #[test]
    fn parse_catalog_reader_handles_chunk_boundaries_and_dedups_fields() {
        struct TinyReader<'a> {
            data: &'a [u8],
            pos: usize,
            step: usize,
        }
        impl io::Read for TinyReader<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = (self.data.len() - self.pos).min(self.step).min(buf.len());
                buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
                self.pos += n;
                Ok(n)
            }
        }

        let empty = parse_catalog_reader(io::Cursor::new(b"  [] \n"), 4).unwrap();
        assert!(empty.is_empty());

        let payload = br#"[
            {"id":"a","remoteId":"1","name":"One","description":"Line \\\"quoted\\\" \\\\ end","images":["https://cdn.example/1.webp"],"thumbnailUrl":"https://cdn.example/1.webp","metadata":{"donationLinks":[{"url":"https://evil.test/x"}]}},
            {"id":"bad","name":"MissingRemote"},
            {"id":"b","remoteId":"2","name":"Two","metadata":{}}
        ]"#;
        let mods = parse_catalog_reader(
            TinyReader {
                data: payload,
                pos: 0,
                step: 7,
            },
            2,
        )
        .unwrap();
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].thumbnail_url, None);
        assert_eq!(
            mods[0].effective_thumbnail_url(),
            Some("https://cdn.example/1.webp")
        );
        assert!(mods[0].metadata.is_none());
        assert!(mods[1].metadata.is_none());

        assert!(matches!(
            parse_catalog_reader(
                io::Cursor::new(br#"[{"id":"a","remoteId":"1","name":"A"},]"#),
                1
            ),
            Err(ApiError::Parse(_))
        ));
        assert!(matches!(
            parse_catalog_reader(io::Cursor::new(b"[] trailing"), 1),
            Err(ApiError::Parse(_))
        ));
        assert!(matches!(
            parse_catalog_reader(io::Cursor::new(br#"{"not":"an array"}"#), 1),
            Err(ApiError::Parse(_))
        ));
    }
}
