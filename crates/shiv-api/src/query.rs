//! Client-side search, filter, sort and paging over the full mod catalog
//! (`GET /v2/mods` takes no parameters).

use crate::dto::ModDto;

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

fn contains_ignore_case(haystack: &str, lower_needle: &str) -> bool {
    if lower_needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && lower_needle.is_ascii() {
        let h = haystack.as_bytes();
        let n = lower_needle.as_bytes();
        if n.len() > h.len() {
            return false;
        }
        return h
            .windows(n.len())
            .any(|window| window.eq_ignore_ascii_case(n));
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
        for b in text.bytes() {
            dst.push(char::from(b.to_ascii_lowercase()));
        }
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

fn sort_by_key_indices<F>(len: usize, cmp: F) -> Vec<u32>
where
    F: FnMut(usize, usize) -> std::cmp::Ordering,
{
    let mut indices: Vec<usize> = (0..len).collect();
    let mut cmp = cmp;
    indices.sort_by(|&a, &b| cmp(a, b));
    indices
        .into_iter()
        .filter_map(|i| u32::try_from(i).ok())
        .collect()
}

/// Precomputed lowercase search corpus and per-[`SortKey`] index order for a
/// loaded catalog. Building once on the catalog worker makes subsequent
/// searches allocation-free and removes per-keystroke re-sorting.
#[derive(Debug, Clone, Default)]
pub struct CatalogIndex {
    search_blob: String,
    search_ranges: Vec<(u32, u32)>,
    by_newest: Vec<u32>,
    by_updated: Vec<u32>,
    by_downloaded: Vec<u32>,
    by_liked: Vec<u32>,
    by_name: Vec<u32>,
}

impl CatalogIndex {
    /// Build a search and sort index for `mods`.
    #[must_use]
    pub fn build(mods: &[ModDto]) -> Self {
        let est_bytes: usize = mods
            .iter()
            .map(|m| {
                m.name.len()
                    + m.author.as_deref().map_or(0, str::len)
                    + m.description.as_deref().map_or(0, str::len)
                    + 2
            })
            .sum();
        let mut search_blob = String::with_capacity(est_bytes);
        let mut search_ranges = Vec::with_capacity(mods.len());
        let mut overflowed = false;
        for m in mods {
            let start = search_blob.len();
            push_lowercase(&mut search_blob, &m.name);
            search_blob.push('\x1f');
            if let Some(author) = m.author.as_deref() {
                push_lowercase(&mut search_blob, author);
            }
            search_blob.push('\x1f');
            if let Some(desc) = m.description.as_deref() {
                push_lowercase(&mut search_blob, desc);
            }
            let len = search_blob.len() - start;
            if let (Ok(s), Ok(l)) = (u32::try_from(start), u32::try_from(len))
                && !overflowed
            {
                search_ranges.push((s, l));
            } else {
                overflowed = true;
                search_ranges.push((u32::MAX, 0));
            }
        }
        search_blob.shrink_to_fit();
        search_ranges.shrink_to_fit();
        let len = mods.len();
        Self {
            search_blob,
            search_ranges,
            by_newest: sort_by_key_indices(len, |a, b| {
                mods[b].remote_added_at.cmp(&mods[a].remote_added_at)
            }),
            by_updated: sort_by_key_indices(len, |a, b| {
                mods[b].last_updated().cmp(&mods[a].last_updated())
            }),
            by_downloaded: sort_by_key_indices(len, |a, b| {
                mods[b].download_count.cmp(&mods[a].download_count)
            }),
            by_liked: sort_by_key_indices(len, |a, b| mods[b].likes.cmp(&mods[a].likes)),
            by_name: sort_by_key_indices(len, |a, b| cmp_ignore_case(&mods[a].name, &mods[b].name)),
        }
    }

    fn matches_indexed_search(&self, mods: &[ModDto], idx: usize, lower_needle: &str) -> bool {
        if let Some(&(start, len)) = self.search_ranges.get(idx)
            && start != u32::MAX
        {
            let s = start as usize;
            let e = s + len as usize;
            if let Some(slice) = self.search_blob.get(s..e) {
                return slice.contains(lower_needle);
            }
        }
        matches_search(&mods[idx], lower_needle)
    }

    /// Filter `mods` using pre-sorted index order and the precomputed
    /// lowercase search corpus without requiring owned filter strings. Falls
    /// back to linear scan if `mods` does not match the indexed length.
    #[must_use]
    pub fn query_ref(&self, mods: &[ModDto], q: &ModQueryRef<'_>) -> Vec<usize> {
        if self.search_ranges.len() != mods.len() {
            return query_indices_ref(mods, q);
        }
        let ordered = match q.sort {
            SortKey::Newest => &self.by_newest,
            SortKey::Updated => &self.by_updated,
            SortKey::MostDownloaded => &self.by_downloaded,
            SortKey::MostLiked => &self.by_liked,
            SortKey::Name => &self.by_name,
        };
        let needle = q
            .search
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let category = q.category.map(str::to_lowercase);
        let heroes: Vec<String> = q.heroes.iter().map(|h| h.to_lowercase()).collect();

        let mut hits = Vec::new();
        for &raw_idx in ordered {
            let idx = raw_idx as usize;
            let m = &mods[idx];
            if let Some(a) = q.author_id
                && m.mod_author_id.as_deref() != Some(a)
            {
                continue;
            }
            if let Some(c) = category.as_deref()
                && !m
                    .category
                    .as_deref()
                    .is_some_and(|mc| eq_ignore_case(mc, c))
            {
                continue;
            }
            if !heroes.is_empty()
                && !m
                    .hero
                    .as_deref()
                    .is_some_and(|h| heroes.iter().any(|wanted| eq_ignore_case(h, wanted)))
            {
                continue;
            }
            if let Some(n) = needle.as_deref()
                && !self.matches_indexed_search(mods, idx, n)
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
