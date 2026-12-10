//! Complete Browse catalog, DMM-aligned hero/category/secondary filters, grid & list views,
//! multi-file download picker, and Mod Detail view with 24-image gallery & lazy tabs.

mod cards;
mod detail_view;
mod list_view;
mod taxonomy;
mod worker;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

use rune::tok::TextStyle;
use rune::{AppHandle, El, Pixels, TextEdit, col};
use rune_kit::Kit;
use shiv_api::{
    CatalogIndex, DownloadFile, HeroIconEntry, ModDto, ModQueryRef, NativeListing, SortKey,
};
use shiv_app::runtime::release_freed_memory;
use shiv_app::source_filter::{self, SourceKey};
use shiv_app::thumbs::{PixelBuffer as _, Shape, is_raster_image_url, thumb_url};
use shiv_core::link::is_web_link;
use shiv_core::registry::AddedSource;

use crate::activity::ActivityState;
use crate::conflict::ConflictState;
use crate::detail_tabs::{DetailTab, DetailTabsState, TabTarget};
use crate::i18n;
use crate::theme::Palette;
use crate::thumbs_pool::{PIXEL_CACHE_CAP, ThumbPixels, ThumbPool};
use crate::ui_kit::{self, Tone};

#[cfg(test)]
pub(crate) use taxonomy::is_map_mod;
pub(crate) use taxonomy::{CanonicalCategory, DEADLOCK_HEROES, HERO_NONE, is_audio_mod};

pub(super) const SCROLL_SETTLE_MS: u64 = 140;

pub(super) const CARD_TITLE: TextStyle = TextStyle::new(13.5, 650.0);
pub(super) const DETAIL_TITLE: TextStyle = TextStyle::new(20.0, 700.0);
pub(super) const METRIC: TextStyle = TextStyle::new(12.0, 650.0).mono();
pub(super) const DETAIL_METRIC: TextStyle = TextStyle::new(18.0, 700.0).mono();

pub(super) const SORTS: [SortKey; 5] = [
    SortKey::MostDownloaded,
    SortKey::Updated,
    SortKey::MostLiked,
    SortKey::Newest,
    SortKey::Name,
];

/// Content-type tab in the Browse catalog header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BrowseContentTab {
    #[default]
    All,
    Mods,
    Sounds,
    Maps,
}

/// Grid vs. compact row presentation in Browse.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BrowseViewMode {
    #[default]
    Grid,
    List,
}

/// Include/exclude match semantics for active hero and category filters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FilterMode {
    #[default]
    Include,
    Exclude,
}

/// Which toolbar popover/select is currently expanded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BrowseMenu {
    Source,
    Hero,
    Category,
    Filters,
    Sort,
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

/// Precomputed per-mod display and normalized facet metadata so scroll frames allocate minimally.
#[derive(Clone, Debug, Default)]
pub(crate) struct RowMeta {
    pub(crate) thumb_url: Option<Box<str>>,
    pub(crate) canonical_hero: Option<&'static str>,
    pub(crate) canonical_category: CanonicalCategory,
    pub(crate) is_audio: bool,
    pub(crate) is_map: bool,
    pub(crate) is_outdated: bool,
    pub(crate) date_label: Option<Box<str>>,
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

/// Normalize a hero name or class name for fast case/punctuation-insensitive icon lookup.
pub(crate) fn normalize_hero_lookup(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_article = trimmed
        .get(..4)
        .filter(|p| p.eq_ignore_ascii_case("the "))
        .map_or(trimmed, |_| &trimmed[4..]);
    let mut out = String::with_capacity(without_article.len());
    for b in without_article.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(char::from(b.to_ascii_lowercase()));
        }
    }
    (!out.is_empty()).then_some(out)
}

fn compute_row_meta(m: &mut ModDto, is_native_source: bool) -> RowMeta {
    m.shrink_to_fit();
    RowMeta {
        thumb_url: thumb_url(m).map(String::into_boxed_str),
        canonical_hero: taxonomy::effective_hero(m),
        canonical_category: taxonomy::mod_canonical_category(m),
        is_audio: taxonomy::is_audio_mod(m),
        is_map: taxonomy::is_map_mod(m),
        is_outdated: taxonomy::is_outdated_mod(m, is_native_source),
        date_label: m
            .last_updated()
            .and_then(taxonomy::format_short_date)
            .map(String::into_boxed_str),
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
            row_meta.push(compute_row_meta(m, true));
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
        let is_native = idx >= catalog_len;
        row_meta.push(compute_row_meta(m, is_native));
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
    pub(crate) content_tab: BrowseContentTab,
    pub(crate) view_mode: BrowseViewMode,
    pub(crate) filter_mode: FilterMode,
    pub(crate) filtered: Vec<usize>,
    pub(crate) list_version: u64,
    pub(crate) search: TextEdit,
    pub(crate) hero_search: TextEdit,
    pub(crate) category_search: TextEdit,
    pub(crate) sort: SortKey,
    pub(crate) selected_categories: BTreeSet<CanonicalCategory>,
    pub(crate) category_counts: Vec<(CanonicalCategory, usize)>,
    pub(crate) selected_heroes: BTreeSet<String>,
    pub(crate) hero_counts: Vec<(String, usize)>,
    pub(crate) open_menu: Option<BrowseMenu>,
    pub(crate) favorites: BTreeSet<String>,
    pub(crate) favorites_only: bool,
    pub(crate) nsfw_only: bool,
    pub(crate) hide_outdated: bool,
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
    pub(crate) hero_icon_urls: HashMap<String, String>,
    pub(crate) hero_icons: ThumbPool,
    pub(crate) hero_icon_pixels: ThumbPixels,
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
            content_tab: BrowseContentTab::All,
            view_mode: BrowseViewMode::Grid,
            filter_mode: FilterMode::Include,
            filtered: Vec::new(),
            list_version: 0,
            search: TextEdit::new(""),
            hero_search: TextEdit::new(""),
            category_search: TextEdit::new(""),
            sort: SortKey::MostDownloaded,
            selected_categories: BTreeSet::new(),
            category_counts: Vec::new(),
            selected_heroes: BTreeSet::new(),
            hero_counts: Vec::new(),
            open_menu: None,
            favorites: BTreeSet::new(),
            favorites_only: false,
            nsfw_only: false,
            hide_outdated: false,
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
            hero_icon_urls: HashMap::new(),
            hero_icons: ThumbPool::with_shape_and_queue(
                "shiv-rune-hero",
                1024 * 1024,
                1,
                64,
                Shape::Fit(48, 48),
            ),
            hero_icon_pixels: ThumbPixels::new(64),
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

    pub(crate) fn grid_columns(stage_width: f32) -> usize {
        if stage_width >= 1480.0 {
            5
        } else if stage_width >= 1160.0 {
            4
        } else if stage_width >= 860.0 {
            3
        } else if stage_width >= 560.0 {
            2
        } else {
            1
        }
    }

    pub(crate) fn virtual_version(&self, cols: usize) -> u64 {
        let view_bit = match self.view_mode {
            BrowseViewMode::Grid => 0_u64,
            BrowseViewMode::List => 1_u64,
        };
        self.list_version
            ^ ((cols as u64) << 32)
            ^ (view_bit << 40)
            ^ (u64::from(self.show_nsfw) << 41)
            ^ ((self.favorites.len() as u64) << 42)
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

    const fn matches_tab(tab: BrowseContentTab, rm: &RowMeta) -> bool {
        match tab {
            BrowseContentTab::All => true,
            BrowseContentTab::Mods => !rm.is_audio,
            BrowseContentTab::Sounds => rm.is_audio,
            BrowseContentTab::Maps => rm.is_map,
        }
    }

    pub(crate) fn close_menus(&mut self) {
        self.open_menu = None;
        self.hero_search.text.clear();
        self.category_search.text.clear();
    }

    pub(crate) fn toggle_menu(&mut self, menu: BrowseMenu) {
        if self.open_menu == Some(menu) {
            self.close_menus();
        } else {
            self.hero_search.text.clear();
            self.category_search.text.clear();
            self.open_menu = Some(menu);
        }
    }

    fn rebuild_facet_counts(&mut self) {
        let show_gb = self.gamebanana_enabled && self.active_source.shows_catalog();
        let meta = &self.bundle.row_meta;

        let mut general_count = 0_usize;
        let mut per_hero: HashMap<&'static str, usize> = HashMap::new();
        let mut per_cat: BTreeMap<CanonicalCategory, usize> = BTreeMap::new();

        let mut tally = |range: std::ops::Range<usize>| {
            for idx in range {
                let Some(rm) = meta.get(idx) else {
                    continue;
                };
                if !Self::matches_tab(self.content_tab, rm) {
                    continue;
                }
                if let Some(hero) = rm.canonical_hero {
                    *per_hero.entry(hero).or_insert(0) += 1;
                } else {
                    general_count += 1;
                }
                *per_cat.entry(rm.canonical_category).or_insert(0) += 1;
            }
        };

        if show_gb {
            tally(0..self.bundle.catalog_len);
        }
        for span in &self.bundle.source_spans {
            if span.source.enabled && self.active_source.shows_source(&span.source) {
                tally(span.range.clone());
            }
        }

        let mut heroes_out = Vec::with_capacity(DEADLOCK_HEROES.len() + 1);
        if general_count > 0 || self.selected_heroes.contains(HERO_NONE) {
            heroes_out.push((HERO_NONE.to_owned(), general_count));
        }
        for &hero in DEADLOCK_HEROES {
            let n = per_hero.get(hero).copied().unwrap_or(0);
            if n > 0 || self.selected_heroes.contains(hero) {
                heroes_out.push((hero.to_owned(), n));
            }
        }
        self.hero_counts = heroes_out;

        self.category_counts = CanonicalCategory::ALL
            .into_iter()
            .filter_map(|cat| {
                let n = per_cat.get(&cat).copied().unwrap_or(0);
                (n > 0 || self.selected_categories.contains(&cat)).then_some((cat, n))
            })
            .collect();
    }

    pub(crate) fn refresh_active_sources(&mut self) {
        if !self.gamebanana_enabled && matches!(self.active_source, SourceKey::Catalog) {
            self.active_source = SourceKey::All;
        }
        self.rebuild_cached_header_bars();
        self.rebuild_facet_counts();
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
        let search = self.search.text.trim();
        let query = ModQueryRef {
            search: (!search.is_empty()).then_some(search),
            sort: self.sort,
            category: None,
            heroes: &[],
            author_id: None,
        };
        let mut hits = self.bundle.index.query_ref(&self.bundle.mods, &query);
        let all_gb_and_sources = self.gamebanana_enabled
            && matches!(self.active_source, SourceKey::All)
            && self.bundle.source_spans.iter().all(|s| s.source.enabled);
        let include = self.filter_mode == FilterMode::Include;
        let has_hero_filter = !self.selected_heroes.is_empty();
        let has_cat_filter = !self.selected_categories.is_empty();
        let filter_nsfw_only = self.show_nsfw && self.nsfw_only;

        hits.retain(|&idx| {
            if !all_gb_and_sources && !self.index_visible(idx) {
                return false;
            }
            let Some(m) = self.bundle.mods.get(idx) else {
                return false;
            };
            let Some(rm) = self.bundle.row_meta.get(idx) else {
                return false;
            };
            if !Self::matches_tab(self.content_tab, rm) {
                return false;
            }
            if has_hero_filter {
                let matched = rm.canonical_hero.map_or_else(
                    || self.selected_heroes.contains(HERO_NONE),
                    |h| self.selected_heroes.contains(h),
                );
                if matched != include {
                    return false;
                }
            }
            if has_cat_filter {
                let matched = self.selected_categories.contains(&rm.canonical_category);
                if matched != include {
                    return false;
                }
            }
            if self.favorites_only && !self.favorites.contains(&m.id) {
                return false;
            }
            if filter_nsfw_only && !m.is_nsfw {
                return false;
            }
            if self.hide_outdated && rm.is_outdated {
                return false;
            }
            if let Some(author) = self.author_filter.as_deref()
                && !m
                    .author
                    .as_deref()
                    .is_some_and(|a| a.eq_ignore_ascii_case(author))
            {
                return false;
            }
            true
        });
        self.filtered = hits;
        self.list_version = self.list_version.wrapping_add(1);
    }

    pub(crate) fn set_sort(&mut self, sort: SortKey) {
        if self.sort != sort {
            self.sort = sort;
            self.apply_filter();
        }
    }

    pub(crate) fn set_content_tab(&mut self, tab: BrowseContentTab) {
        if self.content_tab != tab {
            self.content_tab = tab;
            self.selected_categories.clear();
            self.close_menus();
            self.rebuild_facet_counts();
            self.apply_filter();
        }
    }

    pub(crate) fn set_view_mode(&mut self, mode: BrowseViewMode) {
        if self.view_mode != mode {
            self.view_mode = mode;
            self.list_version = self.list_version.wrapping_add(1);
        }
    }

    pub(crate) fn toggle_category(&mut self, cat: CanonicalCategory) {
        if !self.selected_categories.remove(&cat) {
            self.selected_categories.insert(cat);
        }
        self.apply_filter();
    }

    pub(crate) fn clear_categories(&mut self) {
        if !self.selected_categories.is_empty() {
            self.selected_categories.clear();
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

    pub(crate) fn set_filter_mode(&mut self, mode: FilterMode) {
        if self.filter_mode != mode {
            self.filter_mode = mode;
            self.apply_filter();
        }
    }

    pub(crate) fn set_favorites_only(&mut self, on: bool) {
        if self.favorites_only != on {
            self.favorites_only = on;
            self.apply_filter();
        }
    }

    pub(crate) fn set_nsfw_only(&mut self, on: bool) {
        if self.nsfw_only != on {
            self.nsfw_only = on;
            self.apply_filter();
        }
    }

    pub(crate) fn set_hide_outdated(&mut self, on: bool) {
        if self.hide_outdated != on {
            self.hide_outdated = on;
            self.apply_filter();
        }
    }

    pub(crate) fn reset_secondary_filters(&mut self) {
        self.filter_mode = FilterMode::Include;
        self.nsfw_only = false;
        self.hide_outdated = false;
        self.apply_filter();
    }

    pub(crate) fn secondary_filter_count(&self) -> usize {
        usize::from(self.show_nsfw && self.nsfw_only) + usize::from(self.hide_outdated)
    }

    pub(crate) fn has_active_chips(&self) -> bool {
        !self.selected_heroes.is_empty()
            || !self.selected_categories.is_empty()
            || self.favorites_only
            || (self.show_nsfw && self.nsfw_only)
            || self.hide_outdated
            || self.author_filter.is_some()
    }

    pub(crate) fn set_show_nsfw(&mut self, on: bool) {
        self.show_nsfw = on;
        if !on {
            self.nsfw_only = false;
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
        self.apply_filter();
    }

    pub(crate) fn clear_filters(&mut self) {
        self.search.text.clear();
        self.selected_categories.clear();
        self.selected_heroes.clear();
        self.filter_mode = FilterMode::Include;
        self.favorites_only = false;
        self.nsfw_only = false;
        self.hide_outdated = false;
        self.author_filter = None;
        self.active_source = SourceKey::All;
        self.close_menus();
        self.refresh_active_sources();
    }

    pub(crate) fn set_hero_icons(&mut self, entries: Vec<HeroIconEntry>) {
        self.hero_icon_urls.clear();
        for entry in entries {
            if let Some(key) = normalize_hero_lookup(&entry.name) {
                self.hero_icon_urls.insert(key, entry.icon_url.clone());
            }
            if !entry.class_name.is_empty() {
                if let Some(cls_key) = normalize_hero_lookup(&entry.class_name) {
                    self.hero_icon_urls
                        .entry(cls_key)
                        .or_insert_with(|| entry.icon_url.clone());
                }
                let stripped = entry
                    .class_name
                    .strip_prefix("hero_")
                    .unwrap_or(&entry.class_name);
                if let Some(short_key) = normalize_hero_lookup(stripped) {
                    self.hero_icon_urls
                        .entry(short_key)
                        .or_insert_with(|| entry.icon_url.clone());
                }
            }
        }
        self.list_version = self.list_version.wrapping_add(1);
    }

    /// Resolve a hero head icon for a hero name (used by hero filter popover and mod cards).
    pub(crate) fn hero_icon_for_name(&self, name: &str) -> Option<(Option<&Pixels>, &str)> {
        let key = normalize_hero_lookup(name)?;
        let url = self.hero_icon_urls.get(&key)?.as_str();
        let px = self.hero_icon_pixels.get_display(url, false);
        Some((px, url))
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
        let hero_items = self.hero_icons.drain_completed();
        for (url, img, _) in hero_items {
            let (w, h) = (img.width(), img.height());
            self.hero_icon_pixels
                .insert_with_blur(url, w, h, img.into_rgba(), None);
            changed = true;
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
        self.close_menus();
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
            if is_web_link(raw) && is_raster_image_url(raw) && !gallery.iter().any(|g| g == raw) {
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
            let audio = is_audio_mod(&m);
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
        self.close_menus();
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

    pub(crate) fn grid_row_key(&self, row_idx: usize, cols: usize) -> Cow<'_, str> {
        let start = row_idx.saturating_mul(cols);
        self.filtered
            .get(start)
            .and_then(|&idx| self.bundle.mods.get(idx))
            .map_or_else(
                || Cow::Owned(format!("grid-row-{row_idx}")),
                |m| Cow::Owned(format!("grid-{cols}-{}", m.id)),
            )
    }

    pub(crate) fn build_list_row<S: 'static>(
        &self,
        row_idx: usize,
        stage_width: f32,
        p: &Palette,
        kit: &Kit,
        game_running: bool,
        hooks: Hooks<S>,
    ) -> El {
        cards::build_list_row(self, row_idx, stage_width, p, kit, game_running, hooks)
    }

    pub(crate) fn build_grid_row<S: 'static>(
        &self,
        row_idx: usize,
        cols: usize,
        p: &Palette,
        kit: &Kit,
        game_running: bool,
        hooks: Hooks<S>,
    ) -> El {
        cards::build_grid_row(self, row_idx, cols, p, kit, game_running, hooks)
    }
}

/// Typed host hooks for Browse, Detail, Downloads, and Conflict prompts.
pub(crate) struct Hooks<S: 'static> {
    pub(crate) read: fn(&S) -> &BrowseState,
    pub(crate) write: fn(&mut S) -> &mut BrowseState,
    pub(crate) read_tabs: fn(&S) -> &DetailTabsState,
    pub(crate) write_tabs: fn(&mut S) -> &mut DetailTabsState,
    pub(crate) edit: fn(&mut S) -> &mut TextEdit,
    pub(crate) edit_hero_search: fn(&mut S) -> &mut TextEdit,
    pub(crate) edit_category_search: fn(&mut S) -> &mut TextEdit,
    pub(crate) write_activity: fn(&mut S) -> &mut ActivityState,
    pub(crate) write_conflict: fn(&mut S) -> &mut ConflictState,
    pub(crate) handle_of: fn(&S) -> Option<AppHandle<S>>,
    pub(crate) api_url: fn(&S) -> String,
    pub(crate) retry: fn(&mut S),
    pub(crate) select_source: fn(&mut S, SourceKey),
    pub(crate) toggle_nsfw: fn(&mut S, bool),
    pub(crate) toggle_favorite: fn(&mut S, String),
    pub(crate) set_view_mode: fn(&mut S, BrowseViewMode),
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
    stage_width: f32,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
    overlay_layer: &mut Vec<El>,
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
        .child(list_view::catalog_header(
            state,
            stage_width,
            p,
            kit,
            hooks,
            overlay_layer,
        ));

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

    page.child(list_view::catalog_body(
        state,
        game_running,
        stage_width,
        p,
        kit,
        hooks,
    ))
}

pub(crate) use detail_view::{download_picker_modal, registries_modal};
pub(crate) use worker::{refresh_installed_ids, start_install};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ThemeId, palette};
    use shiv_core::registry::AddedSource;

    fn stub_hooks() -> Hooks<BrowseState> {
        Hooks {
            read: |s| s,
            write: |s| s,
            read_tabs: |s| &s.detail_tabs,
            write_tabs: |s| &mut s.detail_tabs,
            edit: |s| &mut s.search,
            edit_hero_search: |s| &mut s.hero_search,
            edit_category_search: |s| &mut s.category_search,
            write_activity: |_| unreachable!("not invoked"),
            write_conflict: |_| unreachable!("not invoked"),
            handle_of: |_| None,
            api_url: |_| String::new(),
            retry: |_| {},
            select_source: BrowseState::set_source,
            toggle_nsfw: |s, v| s.set_show_nsfw(v),
            toggle_favorite: |s, id| {
                if !s.favorites.remove(&id) {
                    s.favorites.insert(id);
                }
            },
            set_view_mode: BrowseState::set_view_mode,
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
        state.toggle_category(CanonicalCategory::Skins);
        assert_eq!(state.filtered.len(), 1);
        state.clear_filters();
        assert!(Arc::ptr_eq(&initial_arc, &state.mods_arc()));
        assert_eq!(state.filtered.len(), 3);
    }

    #[test]
    fn canonical_filters_include_exclude_favorites_and_outdated_work() {
        let mut state = BrowseState::new();
        let mods = vec![
            ModDto {
                id: "m1".into(),
                remote_id: "1".into(),
                name: "Abrams Armstrong".into(),
                category: Some("Model Replacement".into()),
                hero: Some("Abrams".into()),
                remote_updated_at: Some("2026-11-01T00:00:00Z".into()),
                ..ModDto::default()
            },
            ModDto {
                id: "m2".into(),
                remote_id: "2".into(),
                name: "Pocket Misfiled".into(),
                category: Some("Pocket".into()),
                hero: None,
                remote_updated_at: Some("2026-09-01T00:00:00Z".into()),
                ..ModDto::default()
            },
            ModDto {
                id: "m3".into(),
                remote_id: "3".into(),
                name: "Sound Mod".into(),
                category: Some("In-Game Music".into()),
                is_audio: true,
                is_nsfw: true,
                remote_updated_at: Some("2026-11-02T00:00:00Z".into()),
                ..ModDto::default()
            },
        ];
        let bundle = build_catalog_bundle(mods, Vec::new());
        state.apply_loaded_bundle(bundle, Vec::new());

        // Hero names never appear as canonical categories.
        assert!(state.category_counts.iter().all(|(cat, _)| matches!(
            cat,
            CanonicalCategory::Models | CanonicalCategory::Music | CanonicalCategory::Other
        )));

        // Misfiled Pocket mod is recovered under Pocket hero filter.
        state.toggle_hero("Pocket");
        assert_eq!(state.filtered.len(), 1);
        assert_eq!(state.bundle.mods[state.filtered[0]].id, "m2");

        // Exclude mode hides Pocket and keeps the other two.
        state.set_filter_mode(FilterMode::Exclude);
        assert_eq!(state.filtered.len(), 2);

        state.clear_filters();
        state.set_hide_outdated(true);
        assert_eq!(state.filtered.len(), 2);

        state.set_hide_outdated(false);
        state.favorites.insert("m1".into());
        state.set_favorites_only(true);
        assert_eq!(state.filtered.len(), 1);
        assert_eq!(state.bundle.mods[state.filtered[0]].id, "m1");

        state.clear_filters();
        state.set_content_tab(BrowseContentTab::Sounds);
        assert_eq!(state.filtered.len(), 1);
        assert_eq!(state.bundle.mods[state.filtered[0]].id, "m3");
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
        let _row = state.build_grid_row(0, 3, &pal, &kit, false, stub_hooks());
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
                    category: Some("Haze".into()),
                    remote_updated_at: Some("2026-10-17T12:00:00Z".into()),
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
        assert_eq!(state.bundle.row_meta[0].canonical_hero, Some("Haze"));
        assert_eq!(
            state.bundle.row_meta[0].canonical_category,
            CanonicalCategory::Other
        );
        assert_eq!(
            state.bundle.row_meta[0].date_label.as_deref(),
            Some("Oct 17, 2026")
        );
        assert!(state.bundle.row_meta[0].thumb_url.is_some());
        assert_eq!(state.cached_source_total, 2);
        assert!(!state.category_counts.is_empty());
        assert_eq!(BrowseState::grid_columns(1600.0), 5);
        assert_eq!(BrowseState::grid_columns(1200.0), 4);
        assert_eq!(BrowseState::grid_columns(900.0), 3);
        assert_eq!(BrowseState::grid_columns(600.0), 2);
        assert_eq!(BrowseState::grid_columns(400.0), 1);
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
