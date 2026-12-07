//! Complete Browse catalog, hero/category/NSFW/source/author filters, multi-file download picker,
//! and Mod Detail view with 24-image gallery & lazy tabs.

mod detail_view;
mod list_view;
mod worker;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use rune::tok::{TextStyle, radius};
use rune::{AppHandle, Cursor, El, SurfaceFit, TextEdit, col, el, icon, row};
use rune_kit::Kit;
use shiv_api::{CatalogIndex, DownloadFile, ModDto, ModQueryRef, NativeListing, SortKey};
use shiv_app::describe;
use shiv_app::runtime::release_freed_memory;
use shiv_app::source_filter::{self, SourceKey};
use shiv_app::thumbs::{PixelBuffer, Shape, thumb_url};
use shiv_core::link::is_web_link;
use shiv_core::registry::AddedSource;

use crate::activity::ActivityState;
use crate::conflict::ConflictState;
use crate::detail_tabs::{DetailTab, DetailTabsState, TabTarget};
use crate::i18n;
use crate::icons;
use crate::theme::Palette;
use crate::thumbs_pool::{PIXEL_CACHE_CAP, ThumbPixels, ThumbPool};
use crate::ui_kit::{self, Tone};

pub(crate) const ROW_HEIGHT: f32 = 116.0;
pub(super) const SCROLL_SETTLE_MS: u64 = 140;
pub(super) const BROWSE_BLURB_MAX_CHARS: usize = 200;

pub(super) const CARD_TITLE: TextStyle = TextStyle::new(14.0, 650.0);
pub(super) const DETAIL_TITLE: TextStyle = TextStyle::new(20.0, 700.0);
pub(super) const METRIC: TextStyle = TextStyle::new(12.5, 650.0).mono();
pub(super) const DETAIL_METRIC: TextStyle = TextStyle::new(18.0, 700.0).mono();

pub(super) const SORTS: [SortKey; 5] = [
    SortKey::Newest,
    SortKey::Updated,
    SortKey::MostDownloaded,
    SortKey::MostLiked,
    SortKey::Name,
];

/// Active category filter in Browse.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum CategoryFilter {
    #[default]
    All,
    /// All audio/sound mods (`ModDto::is_audio` on GameBanana, or audio/sound categories).
    Sounds,
    /// Case-insensitive exact match on `ModDto::category`.
    Category(String),
}

pub(super) const PRIORITY_CATEGORIES: [&str; 5] =
    ["Skins", "HUD", "Model Replacement", "Models", "Maps"];

pub(super) fn is_audio_category_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "audio"
            | "sound"
            | "sounds"
            | "sound packs"
            | "in-game music"
            | "vos"
            | "item sounds"
            | "killsounds"
            | "killstreak music"
            | "music"
    )
}

pub(crate) fn is_audio_mod(m: &ModDto) -> bool {
    m.is_audio || m.category.as_deref().is_some_and(is_audio_category_name)
}

fn summarize_categories_iter<'a>(
    mods: impl Iterator<Item = &'a ModDto>,
) -> (Vec<(String, usize)>, usize) {
    let mut grouped: BTreeMap<String, (String, usize)> = BTreeMap::new();
    let mut audio_count = 0_usize;
    for m in mods {
        if is_audio_mod(m) {
            audio_count += 1;
        }
        if let Some(raw) = m
            .category
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            let key = raw.to_ascii_lowercase();
            grouped
                .entry(key)
                .and_modify(|(_, count)| *count += 1)
                .or_insert_with(|| (raw.to_owned(), 1));
        }
    }
    let mut list: Vec<(String, usize)> = grouped.into_values().collect();
    list.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
    });
    (list, audio_count)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LoadStatus {
    Loading,
    Ready,
    Error(String),
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveInstall {
    pub(crate) pct: u8,
    pub(crate) installing: bool,
    pub(crate) file_step: Option<(usize, usize)>,
    pub(crate) cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PickerInstallMode {
    Replace,
    Add,
}

#[derive(Clone)]
pub(crate) struct DownloadPickerEntry {
    pub(crate) file: DownloadFile,
    pub(crate) sha256: Option<String>,
    pub(crate) resolver: Option<String>,
}

#[derive(Clone)]
pub(crate) struct DownloadPickerModal {
    pub(crate) mod_id: String,
    pub(crate) mod_name: String,
    pub(crate) entries: Vec<DownloadPickerEntry>,
    pub(crate) selected: BTreeSet<usize>,
    pub(crate) installed_files: BTreeSet<String>,
    pub(crate) already_installed: bool,
    pub(crate) mode: PickerInstallMode,
    pub(crate) allowed_origins: Option<Vec<String>>,
    pub(crate) scroll_y_bits: Arc<AtomicU32>,
    pub(crate) max_scroll_bits: Arc<AtomicU32>,
}

impl DownloadPickerModal {
    pub(crate) fn new(
        mod_id: String,
        mod_name: String,
        entries: Vec<DownloadPickerEntry>,
        installed_files: BTreeSet<String>,
        already_installed: bool,
        mode: PickerInstallMode,
        allowed_origins: Option<Vec<String>>,
    ) -> Self {
        let mut selected = BTreeSet::new();
        if mode == PickerInstallMode::Replace && already_installed && !installed_files.is_empty() {
            for (idx, entry) in entries.iter().enumerate() {
                if installed_files.contains(entry.file.name.trim()) {
                    selected.insert(idx);
                }
            }
        }
        Self {
            mod_id,
            mod_name,
            entries,
            selected,
            installed_files,
            already_installed,
            mode,
            allowed_origins,
            scroll_y_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            max_scroll_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
        }
    }

    pub(crate) fn toggle(&mut self, idx: usize) {
        if idx < self.entries.len() && !self.selected.remove(&idx) {
            self.selected.insert(idx);
        }
    }

    pub(crate) fn select_all(&mut self) {
        self.selected.extend(0..self.entries.len());
    }

    pub(crate) fn clear_selection(&mut self) {
        self.selected.clear();
    }

    pub(crate) fn selected_entries(&self) -> Vec<DownloadPickerEntry> {
        self.selected
            .iter()
            .filter_map(|&idx| self.entries.get(idx).cloned())
            .collect()
    }

    pub(crate) fn selected_total_bytes(&self) -> u64 {
        self.selected
            .iter()
            .filter_map(|&idx| self.entries.get(idx)?.file.size)
            .sum()
    }

    pub(crate) fn is_entry_installed(&self, idx: usize) -> bool {
        self.entries
            .get(idx)
            .is_some_and(|e| self.installed_files.contains(e.file.name.trim()))
    }
}

#[derive(Clone)]
pub(crate) struct DetailSession {
    pub(crate) name: String,
    pub(crate) gallery: Vec<String>,
    pub(crate) gallery_idx: usize,
    pub(crate) local_only: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct SourceSpan {
    pub(crate) source: AddedSource,
    pub(crate) range: std::ops::Range<usize>,
}

/// Precomputed per-mod display metadata so catalog scroll frames never parse markup or rewrite URLs.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowMeta {
    pub(crate) blurb: Option<Box<str>>,
    pub(crate) thumb_url: Option<Box<str>>,
}

/// Cached quick-category pill descriptor rebuilt when active sources change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuickCategoryPill {
    pub(crate) key: Box<str>,
    pub(crate) label: Option<Box<str>>,
    pub(crate) filter: CategoryFilter,
}

/// Shared catalog + custom-source backing vector and prebuilt index, built on a worker thread.
#[derive(Clone, Debug)]
pub(crate) struct CatalogBundle {
    pub(crate) mods: Arc<Vec<ModDto>>,
    pub(crate) row_meta: Arc<[RowMeta]>,
    pub(crate) id_to_index: Arc<HashMap<Box<str>, usize>>,
    pub(crate) catalog_len: usize,
    pub(crate) source_spans: Vec<SourceSpan>,
    pub(crate) index: CatalogIndex,
}

impl Default for CatalogBundle {
    fn default() -> Self {
        Self {
            mods: Arc::new(Vec::new()),
            row_meta: Arc::from([]),
            id_to_index: Arc::new(HashMap::new()),
            catalog_len: 0,
            source_spans: Vec::new(),
            index: CatalogIndex::default(),
        }
    }
}

fn compute_row_meta(m: &mut ModDto) -> RowMeta {
    m.shrink_to_fit();
    RowMeta {
        blurb: m
            .description
            .as_deref()
            .and_then(|d| describe::compact_blurb(d, BROWSE_BLURB_MAX_CHARS))
            .map(String::into_boxed_str),
        thumb_url: thumb_url(m).map(String::into_boxed_str),
    }
}

impl CatalogBundle {
    /// Worker body: replaces custom-source mods on top of the existing base catalog off the UI thread.
    pub(crate) fn with_replaced_sources(
        base_mods: &[ModDto],
        base_meta: &[RowMeta],
        catalog_len: usize,
        sources: Vec<(AddedSource, Vec<ModDto>)>,
    ) -> Self {
        let catalog_len = catalog_len.min(base_mods.len());
        let extra: usize = sources.iter().map(|(_, list)| list.len()).sum();
        let mut catalog = Vec::with_capacity(catalog_len + extra);
        catalog.extend_from_slice(&base_mods[..catalog_len]);
        let mut source_spans = Vec::with_capacity(sources.len());
        for (source, list) in sources {
            let start = catalog.len();
            catalog.extend(list);
            let end = catalog.len();
            source_spans.push(SourceSpan {
                source,
                range: start..end,
            });
        }
        let mut row_meta = Vec::with_capacity(catalog.len());
        row_meta.extend(base_meta.iter().take(catalog_len).cloned());
        for m in &mut catalog[catalog_len..] {
            row_meta.push(compute_row_meta(m));
        }
        let mut id_to_index: HashMap<Box<str>, usize> = HashMap::with_capacity(catalog.len());
        for (idx, m) in catalog.iter().enumerate() {
            id_to_index.entry(m.id.as_str().into()).or_insert(idx);
        }
        catalog.shrink_to_fit();
        let index = CatalogIndex::build(&catalog);
        let bundle = Self {
            mods: Arc::new(catalog),
            row_meta: Arc::from(row_meta),
            id_to_index: Arc::new(id_to_index),
            catalog_len,
            source_spans,
            index,
        };
        release_freed_memory();
        bundle
    }
}

/// Worker body: packs catalog and custom-source mods into one `Arc<Vec<ModDto>>` and builds [`CatalogIndex`].
pub(crate) fn build_catalog_bundle(
    mut catalog: Vec<ModDto>,
    sources: Vec<(AddedSource, Vec<ModDto>)>,
) -> CatalogBundle {
    let catalog_len = catalog.len();
    let extra: usize = sources.iter().map(|(_, list)| list.len()).sum();
    catalog.reserve_exact(extra);
    let mut source_spans = Vec::with_capacity(sources.len());
    for (source, list) in sources {
        let start = catalog.len();
        catalog.extend(list);
        let end = catalog.len();
        source_spans.push(SourceSpan {
            source,
            range: start..end,
        });
    }
    let mut row_meta = Vec::with_capacity(catalog.len());
    let mut id_to_index: HashMap<Box<str>, usize> = HashMap::with_capacity(catalog.len());
    for (idx, m) in catalog.iter_mut().enumerate() {
        row_meta.push(compute_row_meta(m));
        id_to_index.entry(m.id.as_str().into()).or_insert(idx);
    }
    catalog.shrink_to_fit();
    let index = CatalogIndex::build(&catalog);
    CatalogBundle {
        mods: Arc::new(catalog),
        row_meta: Arc::from(row_meta),
        id_to_index: Arc::new(id_to_index),
        catalog_len,
        source_spans,
        index,
    }
}

pub(super) fn build_quick_category_pills(
    categories: &[(String, usize)],
    audio_count: usize,
) -> Vec<QuickCategoryPill> {
    let mut out = vec![QuickCategoryPill {
        key: "cat-All".into(),
        label: None,
        filter: CategoryFilter::All,
    }];
    let find_cat = |target: &str| {
        categories
            .iter()
            .find(|(c, _)| c.eq_ignore_ascii_case(target))
            .map(|(c, _)| c.clone())
    };
    let mut quick_names: Vec<String> = Vec::new();
    for target in PRIORITY_CATEGORIES {
        if quick_names.len() >= 4 {
            break;
        }
        if let Some(canon) = find_cat(target) {
            quick_names.push(canon);
        }
    }
    if quick_names.len() < 4 {
        for (cat, _) in categories {
            if quick_names.len() >= 4 {
                break;
            }
            if audio_count > 0 && is_audio_category_name(cat) {
                continue;
            }
            if !quick_names.iter().any(|q| q.eq_ignore_ascii_case(cat)) {
                quick_names.push(cat.clone());
            }
        }
    }

    let mut sounds_inserted = false;
    for cat in &quick_names {
        if !cat.eq_ignore_ascii_case("Skins") && audio_count > 0 && !sounds_inserted {
            out.push(QuickCategoryPill {
                key: "cat-Sounds".into(),
                label: Some(i18n::browse_cat_sounds().into()),
                filter: CategoryFilter::Sounds,
            });
            sounds_inserted = true;
        }
        out.push(QuickCategoryPill {
            key: format!("cat-{cat}").into_boxed_str(),
            label: Some(cat.as_str().into()),
            filter: CategoryFilter::Category(cat.clone()),
        });
        if cat.eq_ignore_ascii_case("Skins") && audio_count > 0 && !sounds_inserted {
            out.push(QuickCategoryPill {
                key: "cat-Sounds".into(),
                label: Some(i18n::browse_cat_sounds().into()),
                filter: CategoryFilter::Sounds,
            });
            sounds_inserted = true;
        }
    }
    if audio_count > 0 && !sounds_inserted {
        out.push(QuickCategoryPill {
            key: "cat-Sounds".into(),
            label: Some(i18n::browse_cat_sounds().into()),
            filter: CategoryFilter::Sounds,
        });
    }
    out
}

/// Complete Browse & Mod Detail state.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct BrowseState {
    pub(crate) bundle: CatalogBundle,
    pub(crate) registry_listings: BTreeMap<String, (AddedSource, NativeListing)>,
    pub(crate) unavailable_reasons: BTreeMap<String, String>,
    pub(crate) active_source: SourceKey,
    pub(crate) gamebanana_enabled: bool,
    pub(crate) cached_source_options: source_filter::Options,
    pub(crate) cached_source_total: usize,
    pub(crate) cached_quick_categories: Vec<QuickCategoryPill>,
    pub(crate) filtered: Vec<usize>,
    pub(crate) list_version: u64,
    pub(crate) search: TextEdit,
    pub(crate) sort: SortKey,
    pub(crate) category: CategoryFilter,
    pub(crate) categories: Vec<(String, usize)>,
    pub(crate) audio_count: usize,
    pub(crate) category_menu_open: bool,
    pub(crate) heroes: Vec<String>,
    pub(crate) selected_heroes: BTreeSet<String>,
    pub(crate) hero_menu_open: bool,
    pub(crate) author_filter: Option<String>,
    pub(crate) show_nsfw: bool,
    pub(crate) status: LoadStatus,
    pub(crate) selected_id: Option<String>,
    pub(crate) detail: Option<DetailSession>,
    pub(crate) detail_tabs: DetailTabsState,
    pub(crate) installed_ids: BTreeSet<String>,
    pub(crate) installed_files_by_id: BTreeMap<String, BTreeSet<String>>,
    pub(crate) active_installs: BTreeMap<String, ActiveInstall>,
    pub(crate) download_picker: Option<DownloadPickerModal>,
    pub(crate) registries_modal_open: bool,
    pub(crate) banner: Option<(Tone, String)>,
    pub(crate) thumbs: ThumbPool,
    pub(crate) thumb_pixels: ThumbPixels,
    pub(crate) gallery_thumbs: ThumbPool,
    pub(crate) gallery_pixels: ThumbPixels,
    pub(crate) max_scroll_bits: Arc<AtomicU32>,
    pub(crate) scroll_epoch: Instant,
    pub(crate) last_scroll_ms: Arc<AtomicU64>,
    pub(crate) deferred_thumb_fetch: Arc<AtomicBool>,
}

impl BrowseState {
    pub(crate) fn new() -> Self {
        Self {
            bundle: CatalogBundle::default(),
            registry_listings: BTreeMap::new(),
            unavailable_reasons: BTreeMap::new(),
            active_source: SourceKey::All,
            gamebanana_enabled: true,
            cached_source_options: source_filter::Options::new(0, &[], &SourceKey::All, true),
            cached_source_total: 0,
            cached_quick_categories: build_quick_category_pills(&[], 0),
            filtered: Vec::new(),
            list_version: 0,
            search: TextEdit::new(""),
            sort: SortKey::Newest,
            category: CategoryFilter::All,
            categories: Vec::new(),
            audio_count: 0,
            category_menu_open: false,
            heroes: Vec::new(),
            selected_heroes: BTreeSet::new(),
            hero_menu_open: false,
            author_filter: None,
            show_nsfw: false,
            status: LoadStatus::Loading,
            selected_id: None,
            detail: None,
            detail_tabs: DetailTabsState::new(),
            installed_ids: BTreeSet::new(),
            installed_files_by_id: BTreeMap::new(),
            active_installs: BTreeMap::new(),
            download_picker: None,
            registries_modal_open: false,
            banner: None,
            thumbs: ThumbPool::new(),
            thumb_pixels: ThumbPixels::new(PIXEL_CACHE_CAP),
            gallery_thumbs: ThumbPool::with_shape(
                "shiv-rune-gallery",
                8 * 1024 * 1024,
                2,
                Shape::Fit(960, 540),
            ),
            gallery_pixels: ThumbPixels::new(8),
            max_scroll_bits: Arc::new(AtomicU32::new(0.0_f32.to_bits())),
            scroll_epoch: Instant::now(),
            last_scroll_ms: Arc::new(AtomicU64::new(u64::MAX)),
            deferred_thumb_fetch: Arc::new(AtomicBool::new(false)),
        }
    }

    pub(crate) fn is_scroll_settled(&self) -> bool {
        let last = self.last_scroll_ms.load(Ordering::Relaxed);
        if last == u64::MAX {
            return true;
        }
        let now_ms = u64::try_from(self.scroll_epoch.elapsed().as_millis()).unwrap_or(u64::MAX);
        now_ms.saturating_sub(last) >= SCROLL_SETTLE_MS
    }

    fn index_visible(&self, idx: usize) -> bool {
        if idx < self.bundle.catalog_len {
            return self.gamebanana_enabled && self.active_source.shows_catalog();
        }
        self.bundle.source_spans.iter().any(|span| {
            span.range.contains(&idx)
                && span.source.enabled
                && self.active_source.shows_source(&span.source)
        })
    }

    pub(crate) fn refresh_active_sources(&mut self) {
        if !self.gamebanana_enabled && matches!(self.active_source, SourceKey::Catalog) {
            self.active_source = SourceKey::All;
        }
        let show_gb = self.gamebanana_enabled && self.active_source.shows_catalog();
        let mods = &self.bundle.mods;
        let visible_mods = || {
            let gb_iter = if show_gb {
                mods.get(..self.bundle.catalog_len).unwrap_or(&[]).iter()
            } else {
                [].iter()
            };
            let src_iter = self
                .bundle
                .source_spans
                .iter()
                .filter(|span| span.source.enabled && self.active_source.shows_source(&span.source))
                .flat_map(|span| mods.get(span.range.clone()).unwrap_or(&[]).iter());
            gb_iter.chain(src_iter)
        };

        let mut hero_set = BTreeSet::new();
        for m in visible_mods() {
            if let Some(h) = m.hero.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                hero_set.insert(h.to_owned());
            }
        }
        self.heroes = hero_set.into_iter().collect();
        let (cats, audio_count) = summarize_categories_iter(visible_mods());
        self.categories = cats;
        self.audio_count = audio_count;
        match &self.category {
            CategoryFilter::Sounds if self.audio_count == 0 => {
                self.category = CategoryFilter::All;
            }
            CategoryFilter::Category(active)
                if !self
                    .categories
                    .iter()
                    .any(|(c, _)| c.eq_ignore_ascii_case(active)) =>
            {
                self.category = CategoryFilter::All;
            }
            CategoryFilter::All | CategoryFilter::Sounds | CategoryFilter::Category(_) => {}
        }
        self.rebuild_cached_header_bars();
        self.apply_filter();
    }

    fn rebuild_cached_header_bars(&mut self) {
        let counts: Vec<(AddedSource, usize)> = self
            .bundle
            .source_spans
            .iter()
            .filter(|span| span.source.enabled)
            .map(|span| (span.source.clone(), span.range.len()))
            .collect();
        let shown_catalog = if self.gamebanana_enabled {
            self.bundle.catalog_len
        } else {
            0
        };
        self.cached_source_total = shown_catalog + counts.iter().map(|(_, n)| n).sum::<usize>();
        self.cached_source_options = source_filter::Options::new(
            self.bundle.catalog_len,
            &counts,
            &self.active_source,
            self.gamebanana_enabled,
        );
        self.cached_quick_categories =
            build_quick_category_pills(&self.categories, self.audio_count);
    }

    pub(crate) fn apply_loaded_bundle(
        &mut self,
        bundle: CatalogBundle,
        listings: Vec<(AddedSource, NativeListing)>,
    ) {
        self.bundle = bundle;
        self.status = LoadStatus::Ready;
        self.set_listings(listings);
        self.refresh_active_sources();
    }

    pub(crate) fn apply_source_bundle(
        &mut self,
        bundle: CatalogBundle,
        listings: Vec<(AddedSource, NativeListing)>,
    ) {
        self.bundle = bundle;
        self.set_listings(listings);
        self.refresh_active_sources();
    }

    fn set_listings(&mut self, listings: Vec<(AddedSource, NativeListing)>) {
        self.registry_listings.clear();
        self.unavailable_reasons.clear();
        for (src, listing) in listings {
            let id = src.mod_id_of(&listing.id);
            if !listing.installable() {
                let reason = listing
                    .problem
                    .clone()
                    .unwrap_or_else(|| i18n::browse_unavailable_short().to_owned());
                self.unavailable_reasons.insert(id.clone(), reason);
            }
            self.registry_listings.insert(id, (src, listing));
        }
    }

    pub(crate) fn apply_filter(&mut self) {
        let cat_query = match &self.category {
            CategoryFilter::All | CategoryFilter::Sounds => None,
            CategoryFilter::Category(c) => Some(c.as_str()),
        };
        let heroes: Vec<String> = if self.selected_heroes.is_empty() {
            Vec::new()
        } else {
            self.selected_heroes.iter().cloned().collect()
        };
        let search = self.search.text.trim();
        let query = ModQueryRef {
            search: (!search.is_empty()).then_some(search),
            sort: self.sort,
            category: cat_query,
            heroes: &heroes,
            author_id: None,
        };
        let mut hits = self.bundle.index.query_ref(&self.bundle.mods, &query);
        let all_gb_and_sources = self.gamebanana_enabled
            && matches!(self.active_source, SourceKey::All)
            && self.bundle.source_spans.iter().all(|s| s.source.enabled);
        if !all_gb_and_sources {
            hits.retain(|&idx| self.index_visible(idx));
        }
        if self.category == CategoryFilter::Sounds {
            hits.retain(|&idx| self.bundle.mods.get(idx).is_some_and(is_audio_mod));
        }
        if let Some(author) = self.author_filter.as_deref() {
            hits.retain(|&idx| {
                self.bundle
                    .mods
                    .get(idx)
                    .and_then(|m| m.author.as_deref())
                    .is_some_and(|a| a.eq_ignore_ascii_case(author))
            });
        }
        self.filtered = hits;
        self.list_version = self.list_version.wrapping_add(1);
    }

    pub(crate) fn set_sort(&mut self, sort: SortKey) {
        if self.sort != sort {
            self.sort = sort;
            self.apply_filter();
        }
    }

    pub(crate) fn set_category(&mut self, category: CategoryFilter) {
        if self.category != category {
            self.category = category;
            self.apply_filter();
        }
    }

    pub(crate) fn set_source(&mut self, key: SourceKey) {
        if self.active_source != key {
            self.active_source = key;
            self.refresh_active_sources();
        }
    }

    pub(crate) fn toggle_hero(&mut self, hero: &str) {
        if !self.selected_heroes.remove(hero) {
            self.selected_heroes.insert(hero.to_owned());
        }
        self.apply_filter();
    }

    pub(crate) fn clear_heroes(&mut self) {
        if !self.selected_heroes.is_empty() {
            self.selected_heroes.clear();
            self.apply_filter();
        }
    }

    pub(crate) fn set_show_nsfw(&mut self, on: bool) {
        self.show_nsfw = on;
        if !on {
            let mods = &self.bundle.mods;
            let meta = &self.bundle.row_meta;
            self.thumb_pixels.ensure_obscured_matching(|url| {
                mods.iter()
                    .zip(meta.iter())
                    .any(|(m, rm)| m.is_nsfw && rm.thumb_url.as_deref() == Some(url))
            });
            self.gallery_pixels.ensure_obscured_matching(|url| {
                mods.iter()
                    .any(|m| m.is_nsfw && m.images.iter().any(|img| img == url))
            });
        }
    }

    pub(crate) fn clear_filters(&mut self) {
        self.search.text.clear();
        self.category = CategoryFilter::All;
        self.category_menu_open = false;
        self.selected_heroes.clear();
        self.author_filter = None;
        self.active_source = SourceKey::All;
        self.hero_menu_open = false;
        self.refresh_active_sources();
    }

    /// Drains completed thumbnails **only** when settled (`scroll_settle`), returning `true` if visible state changed.
    pub(crate) fn drain_completed(&mut self) -> bool {
        let mut changed = false;
        if self.selected_id.is_none() && self.is_scroll_settled() {
            let items = self.thumbs.drain_completed();
            for (url, img, blurred) in items {
                let (w, h) = (img.width(), img.height());
                self.thumb_pixels
                    .insert_with_blur(url, w, h, img.into_rgba(), blurred);
                changed = true;
            }
        }
        if self.selected_id.is_some() {
            let g_items = self.gallery_thumbs.drain_completed();
            for (url, img, blurred) in g_items {
                let (w, h) = (img.width(), img.height());
                self.gallery_pixels
                    .insert_with_blur(url, w, h, img.into_rgba(), blurred);
                changed = true;
            }
        }
        changed
    }

    pub(crate) fn find_mod(&self, id: &str) -> Option<&ModDto> {
        self.bundle
            .id_to_index
            .get(id)
            .and_then(|&idx| self.bundle.mods.get(idx))
    }

    pub(crate) fn find_thumb_url(&self, id: &str) -> Option<&str> {
        self.bundle
            .id_to_index
            .get(id)
            .and_then(|&idx| self.bundle.row_meta.get(idx))
            .and_then(|rm| rm.thumb_url.as_deref())
    }

    pub(crate) fn mods_arc(&self) -> Arc<Vec<ModDto>> {
        Arc::clone(&self.bundle.mods)
    }

    pub(crate) fn open_catalog_detail(&mut self, id: &str) {
        self.selected_id = Some(id.to_owned());
        let fallback_thumb = self.find_thumb_url(id).map(ToOwned::to_owned);
        let Some(m) = self.find_mod(id).cloned() else {
            return;
        };
        let mut gallery = Vec::new();
        for raw in &m.images {
            if gallery.len() >= 24 {
                break;
            }
            if is_web_link(raw) && !gallery.iter().any(|g| g == raw) {
                gallery.push(raw.clone());
            }
        }
        if gallery.is_empty()
            && let Some(tu) = fallback_thumb
        {
            gallery.push(tu);
        }
        let target = if let Some((src, listing)) = self.registry_listings.get(&m.id) {
            TabTarget::Registry {
                source: Box::new(src.clone()),
                listing: Box::new(listing.clone()),
            }
        } else {
            let audio = m.category.as_deref().is_some_and(|c| {
                c.eq_ignore_ascii_case("audio") || c.eq_ignore_ascii_case("sounds")
            });
            TabTarget::GameBanana {
                remote_id: m.remote_id.clone(),
                audio,
            }
        };
        let installed_id = self.installed_ids.contains(&m.id).then(|| m.id.clone());
        self.detail_tabs.open_mod(
            target,
            installed_id,
            m.description.as_deref(),
            DetailTab::Description,
        );
        self.detail = Some(DetailSession {
            name: m.name,
            gallery,
            gallery_idx: 0,
            local_only: false,
        });
    }

    pub(crate) fn open_local_detail(
        &mut self,
        name: String,
        vpks: Vec<(PathBuf, bool)>,
        _version: Option<String>,
    ) {
        let synthetic_id = format!("local-detail:{name}");
        self.selected_id = Some(synthetic_id.clone());
        self.detail_tabs.open_mod(
            TabTarget::Local { vpks },
            Some(synthetic_id),
            None,
            DetailTab::PakContents,
        );
        self.detail = Some(DetailSession {
            name,
            gallery: Vec::new(),
            gallery_idx: 0,
            local_only: true,
        });
    }

    pub(crate) fn close_detail(&mut self) {
        self.selected_id = None;
        self.detail = None;
        self.detail_tabs.close();
        self.gallery_thumbs.clear();
        self.gallery_pixels.clear_and_trim();
        release_freed_memory();
    }

    pub(crate) fn step_gallery(&mut self, delta: isize) {
        let Some(sess) = &mut self.detail else {
            return;
        };
        if sess.gallery.len() <= 1 {
            return;
        }
        let n = sess.gallery.len();
        let next = if delta >= 0 {
            (sess.gallery_idx + delta.unsigned_abs()) % n
        } else {
            let shift = delta.unsigned_abs() % n;
            (sess.gallery_idx + n - shift) % n
        };
        sess.gallery_idx = next;
    }

    pub(crate) fn cancel_install(&mut self, id: &str) {
        if let Some(inst) = self.active_installs.get(id) {
            inst.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn row_key(&self, i: usize) -> Cow<'_, str> {
        self.filtered
            .get(i)
            .and_then(|&idx| self.bundle.mods.get(idx))
            .map_or(Cow::Borrowed("missing"), |m| Cow::Borrowed(m.id.as_str()))
    }

    pub(crate) fn build_row<S: 'static>(
        &self,
        row_idx: usize,
        p: &Palette,
        kit: &Kit,
        game_running: bool,
        hooks: Hooks<S>,
    ) -> El {
        let Some(&idx) = self.filtered.get(row_idx) else {
            return el().h(ROW_HEIGHT);
        };
        let Some(mod_dto) = self.bundle.mods.get(idx) else {
            return el().h(ROW_HEIGHT);
        };
        let meta = self.bundle.row_meta.get(idx);
        let id = mod_dto.id.clone();
        let obscure = mod_dto.is_nsfw && !self.show_nsfw;
        let write = hooks.write;

        let mut thumb = el()
            .key("thumb")
            .size(156.0, 88.0)
            .clip_rounded(radius::SM)
            .fill(p.sunken)
            .border(1.0, p.border);
        if let Some(url) = meta.and_then(|m| m.thumb_url.as_deref()) {
            if let Some(px) = self.thumb_pixels.get_display(url, obscure) {
                thumb = thumb.pixels_fit(px, SurfaceFit::Fill);
            } else if self.is_scroll_settled() {
                self.thumbs.request_with_blur(url, obscure);
            } else {
                self.deferred_thumb_fetch.store(true, Ordering::Relaxed);
            }
        }

        let install_ctrl = list_view::install_control(self, mod_dto, game_running, p, kit, hooks);

        row()
            .w_full()
            .h(ROW_HEIGHT - 8.0)
            .px(14.0)
            .py(8.0)
            .gap(14.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .radius(radius::MD)
            .fill(p.surface)
            .border(1.0, p.border)
            .hover_fill(p.surface_raised)
            .hover_border(p.border_strong)
            .press_scale(0.996)
            .child(thumb)
            .child(list_view::row_details(
                mod_dto,
                meta.and_then(|m| m.blurb.as_deref()),
                p,
            ))
            .child(list_view::row_stats(mod_dto, p))
            .child(install_ctrl)
            .child(icon(&icons::CHEVRON_RIGHT, 14.0).color(p.text_subtle))
            .on_press(move |s: &mut S| write(s).open_catalog_detail(&id))
    }
}

/// Typed host hooks for Browse, Detail, Downloads, and Conflict prompts.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) read: fn(&S) -> &BrowseState,
    pub(crate) write: fn(&mut S) -> &mut BrowseState,
    pub(crate) read_tabs: fn(&S) -> &DetailTabsState,
    pub(crate) write_tabs: fn(&mut S) -> &mut DetailTabsState,
    pub(crate) edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) api_url: fn(&S) -> String,
    pub(crate) retry: fn(&mut S),
    pub(crate) select_source: fn(&mut S, SourceKey),
    pub(crate) toggle_nsfw: fn(&mut S, bool),
    pub(crate) on_installed_changed: fn(&mut S),
}

impl<S: 'static> Clone for Hooks<S> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: 'static> Copy for Hooks<S> {}

/// Converts a native `dmm-source` listing into a [`ModDto`] for Browse & Detail views.
pub(crate) fn native_listing_to_mod_dto(source: &AddedSource, listing: &NativeListing) -> ModDto {
    ModDto {
        id: source.mod_id_of(&listing.id),
        remote_id: listing.id.clone(),
        name: if listing.title.is_empty() {
            listing.id.clone()
        } else {
            listing.title.clone()
        },
        description: listing
            .description
            .clone()
            .or_else(|| listing.release.as_ref().and_then(|r| r.changelog.clone())),
        author: listing.author.clone(),
        category: listing.content_type.clone(),
        hero: listing.hero.clone(),
        images: listing.images.clone(),
        remote_url: listing.homepage_url.clone(),
        is_nsfw: listing.nsfw.unwrap_or(false),
        remote_updated_at: listing.updated_at.clone().or_else(|| {
            listing
                .release
                .as_ref()
                .and_then(|r| r.published_at.clone())
        }),
        ..ModDto::default()
    }
}

/// Renders either Browse catalog or selected Mod Detail.
pub(crate) fn view<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    if state.selected_id.is_some() {
        return detail_view::detail_view(state, game_running, p, kit, hooks);
    }

    let write = hooks.write;
    let mut page = col()
        .key("root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(12.0)
        .child(list_view::catalog_header(state, p, kit, hooks));

    if let Some((tone, msg)) = &state.banner {
        page = page.child(ui_kit::banner(
            "browse-banner",
            *tone,
            msg.clone(),
            None,
            None,
            Some(Box::new(move |s: &mut S| write(s).banner = None)),
            p,
            kit,
        ));
    }
    if let Some(author) = state.author_filter.as_deref() {
        page = page.child(ui_kit::banner(
            "browse-author-banner",
            Tone::Info,
            i18n::browse_showing_by_author(author),
            None,
            Some((
                i18n::browse_show_all_mods(),
                Box::new(move |s: &mut S| {
                    let b = write(s);
                    b.author_filter = None;
                    b.apply_filter();
                }),
            )),
            None,
            p,
            kit,
        ));
    }

    page.child(list_view::catalog_body(state, game_running, p, kit, hooks))
}

pub(crate) use detail_view::{download_picker_modal, registries_modal};
pub(crate) use worker::{refresh_installed_ids, start_install};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeId;
    use crate::theme::palette;
    use shiv_core::registry::AddedSource;

    fn stub_hooks() -> Hooks<BrowseState> {
        Hooks {
            read: |s| s,
            write: |s| s,
            read_tabs: |s| &s.detail_tabs,
            write_tabs: |s| &mut s.detail_tabs,
            edit: |s| &mut s.search,
            write_activity: |_| unreachable!("not invoked"),
            write_conflict: |_| unreachable!("not invoked"),
            handle_of: |_| None,
            api_url: |_| String::new(),
            retry: |_| {},
            select_source: BrowseState::set_source,
            toggle_nsfw: |s, v| s.set_show_nsfw(v),
            on_installed_changed: |_| {},
        }
    }

    #[test]
    fn source_and_filter_toggles_preserve_catalog_arc_ptr() {
        let mut state = BrowseState::new();
        let base = vec![
            ModDto {
                id: "m1".into(),
                remote_id: "1".into(),
                name: "Alpha".into(),
                category: Some("Skins".into()),
                hero: Some("Haze".into()),
                ..ModDto::default()
            },
            ModDto {
                id: "m2".into(),
                remote_id: "2".into(),
                name: "Audio".into(),
                is_audio: true,
                ..ModDto::default()
            },
        ];
        let src = AddedSource {
            descriptor_url: "https://example.test/dmm-source.json".into(),
            origin: "https://example.test".into(),
            source_id: "custom".into(),
            name: "Custom".into(),
            api_origins: vec!["https://example.test".into()],
            download_origins: vec!["https://cdn.example.test".into()],
            enabled: true,
        };
        let extra = ModDto {
            id: src.mod_id_of("item-1"),
            remote_id: "item-1".into(),
            name: "Registry Item".into(),
            category: Some("HUD".into()),
            ..ModDto::default()
        };
        let bundle = build_catalog_bundle(base, vec![(src.clone(), vec![extra])]);
        state.gamebanana_enabled = true;
        state.active_source = SourceKey::All;
        state.apply_loaded_bundle(bundle, Vec::new());

        let initial_arc = state.mods_arc();
        state.set_source(SourceKey::Catalog);
        assert!(Arc::ptr_eq(&initial_arc, &state.mods_arc()));
        assert_eq!(state.filtered.len(), 2);

        state.set_source(SourceKey::of(&src));
        assert!(Arc::ptr_eq(&initial_arc, &state.mods_arc()));
        assert_eq!(state.filtered.len(), 1);

        state.gamebanana_enabled = false;
        state.refresh_active_sources();
        assert!(Arc::ptr_eq(&initial_arc, &state.mods_arc()));
        state.gamebanana_enabled = true;
        state.set_source(SourceKey::All);
        state.set_category(CategoryFilter::Category("Skins".into()));
        state.clear_filters();
        assert!(Arc::ptr_eq(&initial_arc, &state.mods_arc()));
        assert_eq!(state.filtered.len(), 3);
    }

    #[test]
    fn active_scroll_defers_thumbnail_requests_until_settled() {
        let mut state = BrowseState::new();
        let bundle = build_catalog_bundle(
            vec![ModDto {
                id: "m1".into(),
                remote_id: "1".into(),
                name: "Alpha".into(),
                thumbnail_url: Some("https://cdn.example.invalid/thumb.png".into()),
                ..ModDto::default()
            }],
            Vec::new(),
        );
        state.gamebanana_enabled = true;
        state.active_source = SourceKey::All;
        state.apply_loaded_bundle(bundle, Vec::new());

        let now_ms = u64::try_from(state.scroll_epoch.elapsed().as_millis()).unwrap_or(0);
        state
            .last_scroll_ms
            .store(now_ms + 1_000, Ordering::Relaxed);
        assert!(!state.is_scroll_settled());

        let pal = palette(ThemeId::BrassNoir, true);
        let kit = crate::theme::kit_for(&pal);
        let _row = state.build_row(0, &pal, &kit, false, stub_hooks());
        assert!(state.deferred_thumb_fetch.load(Ordering::Relaxed));
        assert_eq!(state.thumbs.pending_count(), 0);

        state.last_scroll_ms.store(u64::MAX, Ordering::Relaxed);
        assert!(state.is_scroll_settled());
    }

    #[test]
    fn bundle_precomputes_row_meta_index_and_cached_headers() {
        let bundle = build_catalog_bundle(
            vec![
                ModDto {
                    id: "dup".into(),
                    remote_id: "1".into(),
                    name: "First".into(),
                    description: Some("<p>First <b>blurb</b></p><script>x()</script>".into()),
                    thumbnail_url: Some("https://cdn.example.invalid/thumb.png".into()),
                    category: Some("Skins".into()),
                    ..ModDto::default()
                },
                ModDto {
                    id: "dup".into(),
                    remote_id: "2".into(),
                    name: "Second".into(),
                    category: Some("HUD".into()),
                    ..ModDto::default()
                },
            ],
            Vec::new(),
        );
        let mut state = BrowseState::new();
        state.apply_loaded_bundle(bundle, Vec::new());

        assert_eq!(
            state.find_mod("dup").map(|m| m.name.as_str()),
            Some("First")
        );
        assert_eq!(
            state.bundle.row_meta[0].blurb.as_deref(),
            Some("First blurb")
        );
        assert!(state.bundle.row_meta[0].thumb_url.is_some());
        assert_eq!(state.cached_source_total, 2);
        assert!(!state.cached_quick_categories.is_empty());
    }

    #[test]
    fn download_picker_modal_tracks_selection_totals_and_installed_files() {
        let entries = vec![
            DownloadPickerEntry {
                file: DownloadFile {
                    url: "https://example.test/1".into(),
                    name: "warden_remodel.zip".into(),
                    size: Some(1_000),
                    md5_checksum: None,
                },
                sha256: None,
                resolver: None,
            },
            DownloadPickerEntry {
                file: DownloadFile {
                    url: "https://example.test/2".into(),
                    name: "warden_portrait.zip".into(),
                    size: Some(250),
                    md5_checksum: None,
                },
                sha256: None,
                resolver: None,
            },
            DownloadPickerEntry {
                file: DownloadFile {
                    url: "https://example.test/3".into(),
                    name: "warden_poses.zip".into(),
                    size: None,
                    md5_checksum: None,
                },
                sha256: None,
                resolver: None,
            },
        ];
        let installed: BTreeSet<String> = ["warden_remodel.zip".to_owned()].into_iter().collect();

        let mut add_picker = DownloadPickerModal::new(
            "m1".into(),
            "Warden Remodel".into(),
            entries.clone(),
            installed.clone(),
            true,
            PickerInstallMode::Add,
            None,
        );
        assert!(add_picker.selected.is_empty());
        assert!(add_picker.is_entry_installed(0));
        assert!(!add_picker.is_entry_installed(1));

        add_picker.toggle(1);
        add_picker.toggle(2);
        assert_eq!(add_picker.selected_entries().len(), 2);
        assert_eq!(add_picker.selected_total_bytes(), 250);

        add_picker.toggle(1);
        assert_eq!(add_picker.selected_entries().len(), 1);
        add_picker.select_all();
        assert_eq!(add_picker.selected.len(), 3);
        assert_eq!(add_picker.selected_total_bytes(), 1_250);
        add_picker.clear_selection();
        assert!(add_picker.selected.is_empty());

        let replace_picker = DownloadPickerModal::new(
            "m1".into(),
            "Warden Remodel".into(),
            entries,
            installed,
            true,
            PickerInstallMode::Replace,
            None,
        );
        assert_eq!(
            replace_picker.selected.iter().copied().collect::<Vec<_>>(),
            vec![0]
        );
    }
}
