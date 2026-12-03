//! Client-side search, filter, sort and paging over the full mod catalog
//! (`GET /v2/mods` takes no parameters).

use std::cmp::Reverse;

use memchr::{memchr, memchr2, memmem};

use crate::dto::ModDto;

const INTERNED_NONE: u16 = u16::MAX;
const INTERNED_FALLBACK: u16 = u16::MAX - 1;
const DESC_NONE: u32 = u32::MAX;
const DESC_ASCII: u32 = u32::MAX - 1;
const DESC_FALLBACK: u32 = u32::MAX - 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    /// Most recently added first.
    #[default]
    Newest,
    /// Most recently updated first ([`ModDto::last_updated`]).
    Updated,
    MostDownloaded,
    MostLiked,
    /// A to Z, case-insensitive.
    Name,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModQuery {
    pub search: Option<String>,
    pub sort: SortKey,
    /// Case-insensitive exact category match.
    pub category: Option<String>,
    /// Case-insensitive exact hero match; a mod passes when its hero is any
    /// of these. Empty means no hero filter.
    pub heroes: Vec<String>,
    /// Only mods by this author (`ModDto::mod_author_id`).
    pub author_id: Option<String>,
    /// Zero-based page index.
    pub page: usize,
    /// Items per page; 0 is treated as 1.
    pub page_size: usize,
}

impl Default for ModQuery {
    fn default() -> Self {
        Self {
            search: None,
            sort: SortKey::default(),
            category: None,
            heroes: Vec::new(),
            author_id: None,
            page: 0,
            page_size: 50,
        }
    }
}

/// Borrowed filter and sort view for [`CatalogIndex::query_ref`] so interactive
/// keystrokes avoid cloning filter strings.
#[derive(Debug, Clone, Copy, Default)]
pub struct ModQueryRef<'a> {
    pub search: Option<&'a str>,
    pub sort: SortKey,
    pub category: Option<&'a str>,
    pub heroes: &'a [String],
    pub author_id: Option<&'a str>,
}

impl<'a> ModQueryRef<'a> {
    /// Borrows the filter and sort fields of an owned [`ModQuery`].
    #[must_use]
    pub fn from_owned(q: &'a ModQuery) -> Self {
        Self {
            search: q.search.as_deref(),
            sort: q.sort,
            category: q.category.as_deref(),
            heroes: &q.heroes,
            author_id: q.author_id.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModPage {
    pub items: Vec<ModDto>,
    /// Matches across all pages.
    pub total: usize,
    /// The requested page index, echoed back.
    pub page: usize,
    pub page_count: usize,
}

fn eq_ignore_case(a: &str, lower_b: &str) -> bool {
    if a.is_ascii() && lower_b.is_ascii() {
        a.eq_ignore_ascii_case(lower_b)
    } else {
        a.to_lowercase() == lower_b
    }
}

fn cmp_ignore_case(a: &str, b: &str) -> std::cmp::Ordering {
    if a.is_ascii() && b.is_ascii() {
        a.bytes()
            .map(|b| b.to_ascii_lowercase())
            .cmp(b.bytes().map(|b| b.to_ascii_lowercase()))
    } else {
        a.to_lowercase().cmp(&b.to_lowercase())
    }
}

fn contains_ascii_ci(hay: &[u8], lower_needle: &[u8]) -> bool {
    if lower_needle.is_empty() {
        return true;
    }
    let nlen = lower_needle.len();
    if nlen > hay.len() {
        return false;
    }
    let first_lo = lower_needle[0];
    let first_up = first_lo.to_ascii_uppercase();
    let tail = &lower_needle[1..];
    let mut pos = 0;
    let limit = hay.len() - nlen;
    while pos <= limit {
        let found = if first_lo == first_up {
            memchr(first_lo, &hay[pos..=limit])
        } else {
            memchr2(first_lo, first_up, &hay[pos..=limit])
        };
        let Some(rel) = found else {
            return false;
        };
        let hit = pos + rel;
        if hay[hit + 1..hit + nlen].eq_ignore_ascii_case(tail) {
            return true;
        }
        pos = hit + 1;
    }
    false
}

fn contains_ignore_case(haystack: &str, lower_needle: &str) -> bool {
    if lower_needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && lower_needle.is_ascii() {
        return contains_ascii_ci(haystack.as_bytes(), lower_needle.as_bytes());
    }
    haystack.to_lowercase().contains(lower_needle)
}

fn matches_search(m: &ModDto, lower_needle: &str) -> bool {
    let hit = |s: &str| contains_ignore_case(s, lower_needle);
    hit(&m.name)
        || m.author.as_deref().is_some_and(hit)
        || m.description.as_deref().is_some_and(hit)
}

fn push_lowercase(dst: &mut String, text: &str) {
    if text.is_ascii() {
        dst.reserve(text.len());
        let start = dst.len();
        dst.push_str(text);
        // SAFETY: we verified `text.is_ascii()`, and ASCII lowercase keeps valid UTF-8 byte lengths 1:1.
        let bytes = unsafe { dst.as_bytes_mut() };
        bytes[start..].make_ascii_lowercase();
        return;
    }
    for ch in text.chars() {
        if ch.is_ascii() {
            dst.push(ch.to_ascii_lowercase());
        } else {
            dst.extend(ch.to_lowercase());
        }
    }
}

fn sort_u64_desc<F: Fn(&ModDto) -> u64>(mods: &[ModDto], key: F) -> Vec<u32> {
    let mut keyed: Vec<(Reverse<u64>, u32)> = mods
        .iter()
        .enumerate()
        .filter_map(|(i, m)| u32::try_from(i).ok().map(|idx| (Reverse(key(m)), idx)))
        .collect();
    keyed.sort_unstable();
    keyed.into_iter().map(|(_, idx)| idx).collect()
}

fn sort_opt_str_desc<'a, F: Fn(&'a ModDto) -> Option<&'a str>>(
    mods: &'a [ModDto],
    key: F,
) -> Vec<u32> {
    let mut keyed: Vec<(Reverse<Option<&'a str>>, u32)> = mods
        .iter()
        .enumerate()
        .filter_map(|(i, m)| u32::try_from(i).ok().map(|idx| (Reverse(key(m)), idx)))
        .collect();
    keyed.sort_unstable();
    keyed.into_iter().map(|(_, idx)| idx).collect()
}

fn intern_ci(table: &mut Vec<String>, raw: Option<&str>, has_fallback: &mut bool) -> u16 {
    let Some(value) = raw else {
        return INTERNED_NONE;
    };
    if let Some(pos) = table
        .iter()
        .position(|existing| eq_ignore_case(value, existing))
    {
        return u16::try_from(pos).unwrap_or(INTERNED_FALLBACK);
    }
    if table.len() < usize::from(INTERNED_FALLBACK) {
        let Ok(id) = u16::try_from(table.len()) else {
            *has_fallback = true;
            return INTERNED_FALLBACK;
        };
        table.push(value.to_lowercase());
        id
    } else {
        *has_fallback = true;
        INTERNED_FALLBACK
    }
}

#[derive(Debug, Clone, Copy)]
struct HotRange {
    start: u32,
    name_len: u16,
    total_len: u16,
}

#[derive(Debug, Clone, Copy)]
struct DescSpan {
    start: u32,
    len: u32,
}

/// Precomputed compact search corpus, interned facet tables, and per-[`SortKey`]
/// index order for a loaded catalog.
#[derive(Debug, Clone, Default)]
pub struct CatalogIndex {
    hot_blob: String,
    hot_ranges: Vec<HotRange>,
    nonascii_desc_blob: String,
    desc_spans: Vec<DescSpan>,
    categories: Vec<String>,
    mod_category: Vec<u16>,
    has_cat_fallback: bool,
    heroes: Vec<String>,
    mod_hero: Vec<u16>,
    has_hero_fallback: bool,
    by_newest: Vec<u32>,
    by_updated: Vec<u32>,
    by_downloaded: Vec<u32>,
    by_liked: Vec<u32>,
    by_name: Vec<u32>,
}

fn build_name_order(
    mods: &[ModDto],
    hot_blob: &str,
    hot_ranges: &[HotRange],
    hot_overflowed: bool,
) -> Vec<u32> {
    if hot_overflowed {
        let mut keyed: Vec<(String, u32)> = mods
            .iter()
            .enumerate()
            .filter_map(|(i, m)| {
                u32::try_from(i)
                    .ok()
                    .map(|idx| (m.name.to_lowercase(), idx))
            })
            .collect();
        keyed.sort_unstable();
        keyed.into_iter().map(|(_, idx)| idx).collect()
    } else {
        let mut keyed: Vec<(&str, u32)> = hot_ranges
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                let idx = u32::try_from(i).ok()?;
                let s = r.start as usize;
                let e = s + usize::from(r.name_len);
                hot_blob.get(s..e).map(|name| (name, idx))
            })
            .collect();
        keyed.sort_unstable();
        keyed.into_iter().map(|(_, idx)| idx).collect()
    }
}

struct HeroFilter {
    mask: u64,
    extra: Vec<u16>,
    any_known: bool,
    fallback_lower: Vec<String>,
}

enum CategoryFilter {
    Any,
    NoMatch,
    Id(u16),
}

impl CatalogIndex {
    /// Build a search and sort index for `mods`.
    #[must_use]
    pub fn build(mods: &[ModDto]) -> Self {
        let len = mods.len();
        let est_hot: usize = mods
            .iter()
            .map(|m| m.name.len() + m.author.as_deref().map_or(0, |a| a.len() + 1))
            .sum();
        let est_nonascii: usize = mods
            .iter()
            .filter_map(|m| m.description.as_deref())
            .filter(|d| !d.is_ascii())
            .map(str::len)
            .sum();

        let mut hot_blob = String::with_capacity(est_hot);
        let mut hot_ranges = Vec::with_capacity(len);
        let mut hot_overflowed = false;
        let mut nonascii_desc_blob = String::with_capacity(est_nonascii);
        let mut desc_spans = Vec::with_capacity(len);
        let mut desc_overflowed = false;
        let mut categories = Vec::new();
        let mut mod_category = Vec::with_capacity(len);
        let mut has_cat_fallback = false;
        let mut heroes = Vec::new();
        let mut mod_hero = Vec::with_capacity(len);
        let mut has_hero_fallback = false;

        for m in mods {
            hot_ranges.push(Self::push_hot_entry(
                &mut hot_blob,
                &m.name,
                m.author.as_deref(),
                &mut hot_overflowed,
            ));
            desc_spans.push(Self::push_desc_entry(
                &mut nonascii_desc_blob,
                m.description.as_deref(),
                &mut desc_overflowed,
            ));
            mod_category.push(intern_ci(
                &mut categories,
                m.category.as_deref(),
                &mut has_cat_fallback,
            ));
            mod_hero.push(intern_ci(
                &mut heroes,
                m.hero.as_deref(),
                &mut has_hero_fallback,
            ));
        }
        hot_blob.shrink_to_fit();
        hot_ranges.shrink_to_fit();
        nonascii_desc_blob.shrink_to_fit();
        desc_spans.shrink_to_fit();
        categories.shrink_to_fit();
        heroes.shrink_to_fit();

        let by_name = build_name_order(mods, &hot_blob, &hot_ranges, hot_overflowed);
        Self {
            hot_blob,
            hot_ranges,
            nonascii_desc_blob,
            desc_spans,
            categories,
            mod_category,
            has_cat_fallback,
            heroes,
            mod_hero,
            has_hero_fallback,
            by_newest: sort_opt_str_desc(mods, |m| m.remote_added_at.as_deref()),
            by_updated: sort_opt_str_desc(mods, ModDto::last_updated),
            by_downloaded: sort_u64_desc(mods, |m| m.download_count),
            by_liked: sort_u64_desc(mods, |m| m.likes),
            by_name,
        }
    }

    fn push_hot_entry(
        hot_blob: &mut String,
        name: &str,
        author: Option<&str>,
        overflowed: &mut bool,
    ) -> HotRange {
        let h_start = hot_blob.len();
        push_lowercase(hot_blob, name);
        let name_len = hot_blob.len() - h_start;
        if let Some(author) = author {
            hot_blob.push('\x1f');
            push_lowercase(hot_blob, author);
        }
        let total_len = hot_blob.len() - h_start;
        if !*overflowed
            && let (Ok(start), Ok(nl), Ok(tl)) = (
                u32::try_from(h_start),
                u16::try_from(name_len),
                u16::try_from(total_len),
            )
        {
            HotRange {
                start,
                name_len: nl,
                total_len: tl,
            }
        } else {
            *overflowed = true;
            HotRange {
                start: u32::MAX,
                name_len: 0,
                total_len: 0,
            }
        }
    }

    fn push_desc_entry(
        nonascii_desc_blob: &mut String,
        desc: Option<&str>,
        overflowed: &mut bool,
    ) -> DescSpan {
        match desc {
            None => DescSpan {
                start: DESC_NONE,
                len: 0,
            },
            Some(d) if d.is_ascii() => DescSpan {
                start: DESC_ASCII,
                len: 0,
            },
            Some(d) => {
                let d_start = nonascii_desc_blob.len();
                push_lowercase(nonascii_desc_blob, d);
                let d_len = nonascii_desc_blob.len() - d_start;
                if !*overflowed
                    && let (Ok(s), Ok(l)) = (u32::try_from(d_start), u32::try_from(d_len))
                    && s < DESC_FALLBACK
                {
                    DescSpan { start: s, len: l }
                } else {
                    *overflowed = true;
                    DescSpan {
                        start: DESC_FALLBACK,
                        len: 0,
                    }
                }
            }
        }
    }

    fn matches_indexed_search(
        &self,
        mods: &[ModDto],
        idx: usize,
        lower_needle: &str,
        finder: &memmem::Finder<'_>,
        needle_is_ascii: bool,
    ) -> bool {
        let hot = self.hot_ranges[idx];
        if hot.start == u32::MAX {
            let m = &mods[idx];
            if contains_ignore_case(&m.name, lower_needle)
                || m.author
                    .as_deref()
                    .is_some_and(|a| contains_ignore_case(a, lower_needle))
            {
                return true;
            }
        } else {
            let s = hot.start as usize;
            let e = s + usize::from(hot.total_len);
            if let Some(slice) = self.hot_blob.get(s..e)
                && finder.find(slice.as_bytes()).is_some()
            {
                return true;
            }
        }

        let span = self.desc_spans[idx];
        match span.start {
            DESC_NONE => false,
            DESC_ASCII => {
                needle_is_ascii
                    && mods[idx]
                        .description
                        .as_deref()
                        .is_some_and(|d| contains_ascii_ci(d.as_bytes(), lower_needle.as_bytes()))
            }
            DESC_FALLBACK => mods[idx]
                .description
                .as_deref()
                .is_some_and(|d| contains_ignore_case(d, lower_needle)),
            start => {
                let s = start as usize;
                let e = s + span.len as usize;
                self.nonascii_desc_blob
                    .get(s..e)
                    .is_some_and(|slice| finder.find(slice.as_bytes()).is_some())
            }
        }
    }

    fn resolve_category_filter(&self, category: Option<&str>) -> CategoryFilter {
        let Some(c) = category else {
            return CategoryFilter::Any;
        };
        let found = self
            .categories
            .iter()
            .position(|existing| eq_ignore_case(c, existing))
            .and_then(|pos| u16::try_from(pos).ok());
        match found {
            Some(id) => CategoryFilter::Id(id),
            None if self.has_cat_fallback => CategoryFilter::Id(INTERNED_FALLBACK),
            None => CategoryFilter::NoMatch,
        }
    }

    fn resolve_hero_filter<S: AsRef<str>>(&self, heroes: &[S]) -> Option<HeroFilter> {
        if heroes.is_empty() {
            return None;
        }
        let mut mask: u64 = 0;
        let mut extra = Vec::new();
        let mut any_known = false;
        for wanted in heroes {
            let wanted = wanted.as_ref();
            if let Some(pos) = self
                .heroes
                .iter()
                .position(|existing| eq_ignore_case(wanted, existing))
            {
                any_known = true;
                if pos < 64 {
                    mask |= 1u64 << pos;
                } else if let Ok(id) = u16::try_from(pos) {
                    extra.push(id);
                }
            }
        }
        let fallback_lower = if self.has_hero_fallback {
            heroes.iter().map(|h| h.as_ref().to_lowercase()).collect()
        } else {
            Vec::new()
        };
        Some(HeroFilter {
            mask,
            extra,
            any_known,
            fallback_lower,
        })
    }

    fn matches_hero(&self, mods: &[ModDto], idx: usize, filter: &HeroFilter) -> bool {
        let got_hero = self.mod_hero[idx];
        if got_hero == INTERNED_NONE {
            return false;
        }
        if got_hero == INTERNED_FALLBACK {
            return mods[idx].hero.as_deref().is_some_and(|h| {
                filter
                    .fallback_lower
                    .iter()
                    .any(|wanted| eq_ignore_case(h, wanted))
            });
        }
        if got_hero < 64 {
            (filter.mask & (1u64 << got_hero)) != 0
        } else {
            filter.extra.contains(&got_hero)
        }
    }

    /// Filter `mods` using pre-sorted index order and the precomputed
    /// lowercase search corpus without requiring owned filter strings. Falls
    /// back to linear scan if `mods` does not match the indexed length.
    #[must_use]
    pub fn query_ref(&self, mods: &[ModDto], q: &ModQueryRef<'_>) -> Vec<usize> {
        if self.hot_ranges.len() != mods.len() {
            return query_indices_ref(mods, q);
        }
        let ordered = match q.sort {
            SortKey::Newest => &self.by_newest,
            SortKey::Updated => &self.by_updated,
            SortKey::MostDownloaded => &self.by_downloaded,
            SortKey::MostLiked => &self.by_liked,
            SortKey::Name => &self.by_name,
        };
        let raw_needle = q.search.map(str::trim).filter(|s| !s.is_empty());
        if q.author_id.is_none()
            && q.category.is_none()
            && q.heroes.is_empty()
            && raw_needle.is_none()
        {
            return ordered.iter().map(|&i| i as usize).collect();
        }

        let matched_cat = match self.resolve_category_filter(q.category) {
            CategoryFilter::Any => None,
            CategoryFilter::NoMatch => return Vec::new(),
            CategoryFilter::Id(id) => Some(id),
        };
        let hero_filter = self.resolve_hero_filter(q.heroes);
        if let Some(hf) = &hero_filter
            && !hf.any_known
            && !self.has_hero_fallback
        {
            return Vec::new();
        }
        let cat_lower_fallback = (matched_cat == Some(INTERNED_FALLBACK))
            .then(|| q.category.map(str::to_lowercase))
            .flatten();

        let mut stack_buf = [0u8; 64];
        let mut heap_needle: Option<String> = None;
        let lower_needle: Option<&str> = raw_needle.map(|raw| {
            if raw.is_ascii() && raw.len() <= stack_buf.len() {
                let dst = &mut stack_buf[..raw.len()];
                dst.copy_from_slice(raw.as_bytes());
                dst.make_ascii_lowercase();
                // SAFETY: `raw.is_ascii()` guarantees ASCII lowercase bytes remain valid UTF-8.
                unsafe { std::str::from_utf8_unchecked(dst) }
            } else {
                heap_needle.insert(raw.to_lowercase()).as_str()
            }
        });
        let finder = lower_needle.map(|n| memmem::Finder::new(n.as_bytes()));
        let needle_is_ascii = lower_needle.is_some_and(str::is_ascii);

        let mut hits = Vec::new();
        for &raw_idx in ordered {
            let idx = raw_idx as usize;
            if let Some(want_id) = matched_cat {
                if self.mod_category[idx] != want_id {
                    continue;
                }
                if want_id == INTERNED_FALLBACK
                    && !cat_lower_fallback.as_deref().is_some_and(|c| {
                        mods[idx]
                            .category
                            .as_deref()
                            .is_some_and(|mc| eq_ignore_case(mc, c))
                    })
                {
                    continue;
                }
            }
            if let Some(hf) = &hero_filter
                && !self.matches_hero(mods, idx, hf)
            {
                continue;
            }
            if let Some(a) = q.author_id
                && mods[idx].mod_author_id.as_deref() != Some(a)
            {
                continue;
            }
            if let (Some(n), Some(f)) = (lower_needle, finder.as_ref())
                && !self.matches_indexed_search(mods, idx, n, f, needle_is_ascii)
            {
                continue;
            }
            hits.push(idx);
        }
        hits
    }

    /// Filter `mods` using pre-sorted index order and the precomputed
    /// lowercase search corpus. Falls back to [`query_indices`] if `mods`
    /// does not match the indexed length.
    #[must_use]
    pub fn query(&self, mods: &[ModDto], q: &ModQuery) -> Vec<usize> {
        self.query_ref(mods, &ModQueryRef::from_owned(q))
    }
}

fn query_indices_ref(mods: &[ModDto], q: &ModQueryRef<'_>) -> Vec<usize> {
    let needle = q
        .search
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    let category = q.category.map(str::to_lowercase);
    let heroes: Vec<String> = q.heroes.iter().map(|h| h.to_lowercase()).collect();

    let mut hits: Vec<usize> = mods
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            q.author_id
                .is_none_or(|a| m.mod_author_id.as_deref() == Some(a))
        })
        .filter(|(_, m)| {
            category.as_deref().is_none_or(|c| {
                m.category
                    .as_deref()
                    .is_some_and(|mc| eq_ignore_case(mc, c))
            })
        })
        .filter(|(_, m)| {
            heroes.is_empty()
                || m.hero
                    .as_deref()
                    .is_some_and(|h| heroes.iter().any(|wanted| eq_ignore_case(h, wanted)))
        })
        .filter(|(_, m)| needle.as_deref().is_none_or(|n| matches_search(m, n)))
        .map(|(idx, _)| idx)
        .collect();

    match q.sort {
        SortKey::Newest => {
            hits.sort_by(|&a, &b| mods[b].remote_added_at.cmp(&mods[a].remote_added_at));
        }
        SortKey::Updated => {
            hits.sort_by(|&a, &b| mods[b].last_updated().cmp(&mods[a].last_updated()));
        }
        SortKey::MostDownloaded => {
            hits.sort_by_key(|&idx| std::cmp::Reverse(mods[idx].download_count));
        }
        SortKey::MostLiked => hits.sort_by_key(|&idx| std::cmp::Reverse(mods[idx].likes)),
        SortKey::Name => hits.sort_by(|&a, &b| cmp_ignore_case(&mods[a].name, &mods[b].name)),
    }

    hits
}

/// Filter and sort `mods` according to `q`, returning matching indices into
/// `mods` in sorted order without cloning any [`ModDto`].
#[must_use]
pub fn query_indices(mods: &[ModDto], q: &ModQuery) -> Vec<usize> {
    query_indices_ref(mods, &ModQueryRef::from_owned(q))
}

/// Filter, sort and paginate `mods` according to `q`.
#[must_use]
pub fn apply_query(mods: &[ModDto], q: &ModQuery) -> ModPage {
    let hits = query_indices(mods, q);
    let total = hits.len();
    let page_size = q.page_size.max(1);
    let page_count = total.div_ceil(page_size);
    let items = hits
        .into_iter()
        .skip(q.page.saturating_mul(page_size))
        .take(page_size)
        .map(|idx| mods[idx].clone())
        .collect();
    ModPage {
        items,
        total,
        page: q.page,
        page_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn author_filter_keeps_only_that_authors_mods() {
        let by = |name: &str, a: Option<&str>| ModDto {
            name: name.into(),
            mod_author_id: a.map(str::to_owned),
            ..ModDto::default()
        };
        let mods = [by("a", Some("x")), by("b", Some("y")), by("c", None)];
        let q = ModQuery {
            author_id: Some("x".into()),
            ..ModQuery::default()
        };
        let names: Vec<_> = apply_query(&mods, &q)
            .items
            .into_iter()
            .map(|m| m.name)
            .collect();
        assert_eq!(names, ["a"]);
    }

    #[test]
    fn hero_filter_matches_any_selected_hero_case_insensitively() {
        let hero = |name: &str, h: Option<&str>| ModDto {
            name: name.into(),
            hero: h.map(str::to_owned),
            ..ModDto::default()
        };
        let mods = [
            hero("a", Some("Haze")),
            hero("b", Some("Viscous")),
            hero("c", None),
            hero("d", Some("Seven")),
        ];
        let names = |heroes: &[&str]| -> Vec<String> {
            let q = ModQuery {
                heroes: heroes.iter().map(|h| (*h).to_owned()).collect(),
                sort: SortKey::Name,
                ..ModQuery::default()
            };
            apply_query(&mods, &q)
                .items
                .into_iter()
                .map(|m| m.name)
                .collect()
        };
        assert_eq!(names(&[]), ["a", "b", "c", "d"]);
        assert_eq!(names(&["haze"]), ["a"]);
        assert_eq!(names(&["HAZE", "seven"]), ["a", "d"]);
        assert_eq!(names(&["Nobody"]), [] as [String; 0]);
    }

    fn m(name: &str, author: &str, cat: &str, dl: u64, likes: u64, added: &str) -> ModDto {
        ModDto {
            name: name.into(),
            author: Some(author.into()),
            category: Some(cat.into()),
            download_count: dl,
            likes,
            remote_added_at: Some(added.into()),
            remote_updated_at: Some(added.into()),
            ..ModDto::default()
        }
    }

    fn sample() -> Vec<ModDto> {
        vec![
            m("Bravo Skin", "Zed", "Skins", 10, 5, "2025-01-02T00:00:00Z"),
            m("alpha hud", "Amy", "HUD", 30, 1, "2025-03-01T00:00:00Z"),
            m(
                "Charlie Sound",
                "Bob",
                "Audio",
                20,
                9,
                "2025-02-01T00:00:00Z",
            ),
        ]
    }

    fn names(p: &ModPage) -> Vec<&str> {
        p.items.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn search_is_case_insensitive_over_name_author_description() {
        let mut mods = sample();
        mods[2].description = Some("Has a ROBOT voice".into());
        let q = |s: &str| ModQuery {
            search: Some(s.into()),
            ..ModQuery::default()
        };
        assert_eq!(names(&apply_query(&mods, &q("BRAVO"))), ["Bravo Skin"]);
        assert_eq!(names(&apply_query(&mods, &q("amy"))), ["alpha hud"]);
        assert_eq!(names(&apply_query(&mods, &q("robot"))), ["Charlie Sound"]);
        assert_eq!(apply_query(&mods, &q("nomatch")).total, 0);
        assert_eq!(apply_query(&mods, &q("  ")).total, 3);
    }

    #[test]
    fn category_filter() {
        let q = ModQuery {
            category: Some("hud".into()),
            ..ModQuery::default()
        };
        assert_eq!(names(&apply_query(&sample(), &q)), ["alpha hud"]);
    }

    #[test]
    fn sort_keys() {
        let run = |sort| {
            let p = apply_query(
                &sample(),
                &ModQuery {
                    sort,
                    ..ModQuery::default()
                },
            );
            p.items.into_iter().map(|m| m.name).collect::<Vec<_>>()
        };
        assert_eq!(
            run(SortKey::Newest),
            ["alpha hud", "Charlie Sound", "Bravo Skin"]
        );
        assert_eq!(
            run(SortKey::Updated),
            ["alpha hud", "Charlie Sound", "Bravo Skin"]
        );
        assert_eq!(
            run(SortKey::MostDownloaded),
            ["alpha hud", "Charlie Sound", "Bravo Skin"]
        );
        assert_eq!(
            run(SortKey::MostLiked),
            ["Charlie Sound", "Bravo Skin", "alpha hud"]
        );
        assert_eq!(
            run(SortKey::Name),
            ["alpha hud", "Bravo Skin", "Charlie Sound"]
        );
    }

    #[test]
    fn updated_falls_back_to_files_updated_and_missing_sorts_last() {
        let mut mods = sample();
        mods[0].remote_updated_at = None;
        mods[0].files_updated_at = Some("2025-04-01T00:00:00Z".into());
        mods[2].remote_updated_at = Some(String::new());
        let q = ModQuery {
            sort: SortKey::Updated,
            ..ModQuery::default()
        };
        assert_eq!(
            names(&apply_query(&mods, &q)),
            ["Bravo Skin", "alpha hud", "Charlie Sound"]
        );
    }

    #[test]
    fn paging_and_bounds() {
        let q = |page| ModQuery {
            page,
            page_size: 2,
            sort: SortKey::Name,
            ..ModQuery::default()
        };
        let p0 = apply_query(&sample(), &q(0));
        assert_eq!((p0.items.len(), p0.total, p0.page_count), (2, 3, 2));
        let p1 = apply_query(&sample(), &q(1));
        assert_eq!(names(&p1), ["Charlie Sound"]);
        let p9 = apply_query(&sample(), &q(9));
        assert_eq!(p9.items, [] as [ModDto; 0]);
        assert_eq!((p9.total, p9.page, p9.page_count), (3, 9, 2));
        let huge = apply_query(&sample(), &q(usize::MAX));
        assert_eq!(huge.items, [] as [ModDto; 0]);
    }

    #[test]
    fn empty_input() {
        let p = apply_query(&[], &ModQuery::default());
        assert_eq!((p.items.len(), p.total, p.page_count), (0, 0, 0));
        let zero = apply_query(
            &sample(),
            &ModQuery {
                page_size: 0,
                ..ModQuery::default()
            },
        );
        assert_eq!((zero.items.len(), zero.page_count), (1, 3));
    }

    #[test]
    fn query_indices_handles_ascii_and_unicode_case_folding() {
        let mut mods = sample();
        mods.push(m("Éclair HUD", "dev", "HUD", 1, 1, "2025-01-01"));
        let q = ModQuery {
            sort: SortKey::Name,
            category: Some("hud".into()),
            ..ModQuery::default()
        };
        let idxs = query_indices(&mods, &q);
        let indexed_names: Vec<&str> = idxs.iter().map(|&i| mods[i].name.as_str()).collect();
        let page = apply_query(&mods, &q);
        assert_eq!(indexed_names, names(&page));
        assert_eq!(indexed_names, ["alpha hud", "Éclair HUD"]);
    }

    #[test]
    fn catalog_index_matches_query_indices_across_sorts_and_unicode() {
        let mut mods = sample();
        let mut nonascii = m("Кроссхейр — Shadow", "dev", "HUD", 55, 10, "2026-01-01");
        nonascii.description = Some("Includes custom crosshair’s icons & ✨ effects".into());
        mods.push(nonascii);
        let index = CatalogIndex::build(&mods);

        for sort in [
            SortKey::Newest,
            SortKey::Updated,
            SortKey::MostDownloaded,
            SortKey::MostLiked,
            SortKey::Name,
        ] {
            for search in [
                None,
                Some("кроссхейр"),
                Some("crosshair’s"),
                Some("missing"),
            ] {
                let q = ModQuery {
                    search: search.map(str::to_owned),
                    sort,
                    ..ModQuery::default()
                };
                let borrowed = ModQueryRef::from_owned(&q);
                assert_eq!(index.query(&mods, &q), query_indices(&mods, &q), "{q:?}");
                assert_eq!(
                    index.query_ref(&mods, &borrowed),
                    index.query(&mods, &q),
                    "{q:?}"
                );
            }
        }
    }
}
