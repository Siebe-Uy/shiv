//! Complete Browse catalog, hero/category/NSFW/source/author filters, multi-file download picker,
//! and Mod Detail view with 24-image gallery & lazy tabs.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rune::tok::{TextStyle, radius, type_};
use rune::{
    AppHandle, Color, Cursor, El, GrowthSpec, ScrollPos, ScrollSpec, SurfaceFit, TextEdit, col, el,
    icon, row, spacer, text,
};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Progress, SegmentedControl, Switch};
use shiv_api::{
    CatalogIndex, Client, DownloadFile, ModDto, ModQueryRef, NativeListing, SortKey,
    from_json_bytes, origin_allowed,
};
use shiv_app::describe;
use shiv_app::format::{fmt_count, fmt_size};
use shiv_app::game_locator::locate_game;
use shiv_app::runtime::{open_system_link, release_freed_memory, spawn_open_link, spawn_worker};
use shiv_app::source_filter::{self, SourceKey};
use shiv_app::thumbs::{DISPLAY_H, DISPLAY_W, PixelBuffer, Shape, thumb_url};
use shiv_core::game;
use shiv_core::install::{InstallGuard, ModMeta, install_with_cancel};
use shiv_core::link::is_web_link;
use shiv_core::registry::{AddedSource, DownloadTrust, check_download};
use shiv_core::sidecar;

use crate::activity::{ActivityState, RetryTarget};
use crate::conflict::{ConflictOffer, ConflictState};
use crate::detail_tabs::{self, DetailTab, DetailTabsState, TabTarget};
use crate::i18n;
use crate::icons;
use crate::samples::render_mod_thumb;
use crate::settings::{self, SettingsUiState, SourcesHooks};
use crate::theme::Palette;
use crate::thumbs_pool::{PIXEL_CACHE_CAP, ThumbPixels, ThumbPool};
use crate::ui_kit::{self, KICKER, MICRO_MONO, PAGE_TITLE, Tone};

pub(crate) const ROW_HEIGHT: f32 = 116.0;
const SCROLL_SETTLE_MS: u64 = 140;
const DEFAULT_API_BASE: &str = "https://api.deadlockmods.app/api";

const CARD_TITLE: TextStyle = TextStyle::new(14.0, 650.0);
const DETAIL_TITLE: TextStyle = TextStyle::new(20.0, 700.0);
const METRIC: TextStyle = TextStyle::new(12.5, 650.0).mono();
const DETAIL_METRIC: TextStyle = TextStyle::new(18.0, 700.0).mono();

const SORTS: [SortKey; 5] = [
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

const PRIORITY_CATEGORIES: [&str; 5] = ["Skins", "HUD", "Model Replacement", "Models", "Maps"];

fn is_audio_category_name(name: &str) -> bool {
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
    pub(crate) cancel: Arc<AtomicBool>,
}

#[derive(Clone)]
pub(crate) struct DownloadPickerModal {
    pub(crate) mod_id: String,
    pub(crate) mod_name: String,
    pub(crate) files: Vec<DownloadFile>,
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

/// Shared catalog + custom-source backing vector and prebuilt index, built on a worker thread.
#[derive(Clone, Debug, Default)]
pub(crate) struct CatalogBundle {
    pub(crate) mods: Arc<Vec<ModDto>>,
    pub(crate) catalog_len: usize,
    pub(crate) source_spans: Vec<SourceSpan>,
    pub(crate) index: CatalogIndex,
}

impl CatalogBundle {
    /// Worker body: replaces custom-source mods on top of the existing base catalog off the UI thread.
    pub(crate) fn with_replaced_sources(
        base: &[ModDto],
        catalog_len: usize,
        sources: Vec<(AddedSource, Vec<ModDto>)>,
    ) -> Self {
        let head = base.get(..catalog_len).unwrap_or(base).to_vec();
        let bundle = build_catalog_bundle(head, sources);
        release_freed_memory();
        bundle
    }
}

/// Packs catalog and custom-source mods into one `Arc<Vec<ModDto>>` and builds [`CatalogIndex`].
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
    for m in &mut catalog {
        m.shrink_to_fit();
    }
    catalog.shrink_to_fit();
    let index = CatalogIndex::build(&catalog);
    CatalogBundle {
        mods: Arc::new(catalog),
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
        self.apply_filter();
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
                    .unwrap_or_else(|| "Unavailable".to_owned());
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
            self.thumb_pixels.ensure_obscured_matching(|url| {
                mods.iter()
                    .any(|m| m.is_nsfw && thumb_url(m).as_deref() == Some(url))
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
        self.bundle.mods.iter().find(|m| m.id == id)
    }

    pub(crate) fn mods_arc(&self) -> Arc<Vec<ModDto>> {
        Arc::clone(&self.bundle.mods)
    }

    pub(crate) fn open_catalog_detail(&mut self, id: &str) {
        self.selected_id = Some(id.to_owned());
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
            && let Some(tu) = thumb_url(&m)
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
        self.detail_tabs
            .open_mod(target, installed_id, DetailTab::Description);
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

    pub(crate) fn seed_sample_mods(&mut self) {
        self.status = LoadStatus::Ready;
        self.gamebanana_enabled = true;
        self.active_source = SourceKey::All;
        let catalog: Vec<ModDto> = (0..40)
            .map(|i| {
                let thumb = format!("sample://thumb/{i}");
                let rgba = render_mod_thumb(DISPLAY_W, DISPLAY_H, i);
                self.thumb_pixels
                    .insert_rgba(thumb.clone(), DISPLAY_W, DISPLAY_H, rgba);
                self.thumb_pixels.ensure_obscured(&thumb);
                sample_mod_dto(i, thumb)
            })
            .collect();
        let community_src = AddedSource {
            descriptor_url: "https://mods.example.com/dmm-source.json".into(),
            origin: "https://mods.example.com".into(),
            source_id: "community-pack".into(),
            name: "Community Pack".into(),
            api_origins: vec!["https://mods.example.com".into()],
            download_origins: vec!["https://cdn.example.com".into()],
            enabled: true,
        };
        let community_mods = (0..3)
            .map(|j| {
                let thumb = format!("sample://thumb/{}", j + 1);
                let mut dto = sample_mod_dto(40 + j, thumb);
                dto.id = format!("src-community-pack-item-{j}");
                dto.name = match j {
                    0 => "Clean Crosshair HUD Pack".into(),
                    1 => "Obsidian Healthbars".into(),
                    _ => "Brass Announcer Voiceover".into(),
                };
                dto.category = Some("HUD".into());
                dto.hero = None;
                dto.download_count = u64::try_from(8_400 - j * 900).unwrap_or(0);
                dto.likes = u64::try_from(410 - j * 45).unwrap_or(0);
                dto
            })
            .collect();
        self.installed_ids.insert("mod-0".into());
        self.bundle = build_catalog_bundle(catalog, vec![(community_src, community_mods)]);
        self.status = LoadStatus::Ready;
        self.refresh_active_sources();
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
        let Some(mod_dto) = self
            .filtered
            .get(row_idx)
            .and_then(|&idx| self.bundle.mods.get(idx))
        else {
            return el().h(ROW_HEIGHT);
        };
        let id = mod_dto.id.clone();
        let obscure = mod_dto.is_nsfw && !self.show_nsfw;
        let write = hooks.write;

        let mut thumb = el()
            .key("thumb")
            .size(156.0, 88.0)
            .clip_rounded(radius::SM)
            .fill(p.sunken)
            .border(1.0, p.border);
        if let Some(url) = thumb_url(mod_dto) {
            if let Some(px) = self.thumb_pixels.get_display(&url, obscure) {
                thumb = thumb.pixels_fit(px, SurfaceFit::Fill);
            } else if self.is_scroll_settled() {
                self.thumbs.request_with_blur(&url, obscure);
            } else {
                self.deferred_thumb_fetch.store(true, Ordering::Relaxed);
            }
        }

        let install_ctrl = install_control(self, mod_dto, game_running, p, kit, hooks);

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
            .child(row_details(mod_dto, p))
            .child(row_stats(mod_dto, p))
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

pub(crate) fn refresh_installed_ids<S: 'static>(s: &mut S, hooks: Hooks<S>) {
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let write = hooks.write;
    spawn_worker(
        "shiv-rune-browse-installed",
        || -> BTreeSet<String> {
            let Ok(paths) = locate_game() else {
                return BTreeSet::new();
            };
            sidecar::group(&paths.addons)
                .into_iter()
                .filter_map(|m| m.sidecar.map(|sc| sc.mod_id))
                .collect()
        },
        move |res| {
            let Ok(ids) = res else {
                return;
            };
            handle.update(move |app, _| {
                let b = write(app);
                b.installed_ids = ids;
                if let Some(id) = b.selected_id.clone()
                    && b.detail_tabs.installed_id.is_none()
                    && b.installed_ids.contains(&id)
                {
                    b.detail_tabs.installed_id = Some(id);
                }
            });
        },
    );
}

pub(crate) fn start_install<S: 'static>(s: &mut S, mod_id: String, hooks: Hooks<S>) {
    let read = hooks.read;
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };
    let Some(mod_dto) = read(s).bundle.mods.iter().find(|m| m.id == mod_id).cloned() else {
        return;
    };
    if read(s).active_installs.contains_key(&mod_id) {
        return;
    }

    if let Some((source, listing)) = read(s).registry_listings.get(&mod_id).cloned() {
        start_registry_install(s, mod_dto, &source, listing, hooks);
        return;
    }

    let api_base = (hooks.api_url)(s);
    let cancel = Arc::new(AtomicBool::new(false));
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: true,
            cancel: Arc::clone(&cancel),
        },
    );
    write(s).banner = None;
    let _ = write_act;

    let remote_id = mod_dto.remote_id.clone();
    let empty_name = mod_dto.name.clone();
    spawn_worker(
        "shiv-rune-mod-downloads",
        move || {
            let client = Client::new(&api_base);
            client.downloads(&remote_id).map_err(|e| e.to_string())
        },
        move |res| {
            handle.update(move |app, _| {
                write(app).active_installs.remove(&mod_id);
                match res {
                    Ok(Ok(files)) if files.is_empty() => {
                        write(app).banner = Some((
                            Tone::Warn,
                            format!("No downloads published for {empty_name}."),
                        ));
                    }
                    Ok(Ok(mut files)) if files.len() == 1 => {
                        if let Some(file) = files.pop() {
                            download_and_install_file(app, mod_dto, file, None, None, hooks);
                        }
                    }
                    Ok(Ok(files)) => {
                        write(app).download_picker = Some(DownloadPickerModal {
                            mod_id: mod_dto.id,
                            mod_name: mod_dto.name,
                            files,
                        });
                    }
                    Ok(Err(err)) | Err(err) => {
                        write(app).banner = Some((Tone::Danger, err));
                    }
                }
            });
        },
    );
}

fn start_registry_install<S: 'static>(
    s: &mut S,
    mod_dto: ModDto,
    source: &AddedSource,
    listing: NativeListing,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    if !listing.installable() {
        let msg = listing
            .problem
            .unwrap_or_else(|| "Unavailable from source.".to_owned());
        write(s).banner = Some((Tone::Warn, msg));
        return;
    }
    let Some(rel) = listing.release.clone() else {
        write(s).banner = Some((Tone::Warn, "Registry listing has no release.".into()));
        return;
    };
    let Some(art) = rel.artifacts.first().cloned() else {
        write(s).banner = Some((Tone::Warn, "Release has no downloadable artifacts.".into()));
        return;
    };
    let file = DownloadFile {
        url: art.download_url(),
        name: art.filename.clone(),
        size: art.size,
        md5_checksum: None,
    };
    let resolver = art
        .resolver_url
        .map(|r| (r, source.download_origins.clone()));
    download_and_install_file(s, mod_dto, file, art.sha256, resolver, hooks);
}

/// Worker body: downloads and installs a mod archive on a background thread.
#[allow(clippy::too_many_arguments)]
fn run_download_install_blocking<S: 'static>(
    api_base: &str,
    mod_dto: &ModDto,
    file: &DownloadFile,
    sha256: Option<&str>,
    resolver: Option<(String, Vec<String>)>,
    cancel: &Arc<AtomicBool>,
    handle: &AppHandle<S>,
    hooks: Hooks<S>,
) -> Result<(bool, Vec<(String, String)>), String> {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let paths = locate_game().map_err(|e| e.to_string())?;
    if game::running_at(&paths.root) {
        return Err("Close Deadlock before installing mods.".into());
    }
    let client = Client::new(api_base);
    let mut url = file.url.clone();
    if let Some((res_url, origins)) = resolver
        && let Ok(bytes) = client.fetch_json_bytes(&res_url)
        && let Ok(parsed) = from_json_bytes(&bytes)
        && let Some(fresh) = parsed.url
        && origin_allowed(&fresh, &origins)
    {
        url = fresh;
    }
    let tempdir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let safe_name = if file.name.is_empty() {
        "mod.zip"
    } else {
        &file.name
    };
    let dest = tempdir.path().join(safe_name);

    let h = handle.clone();
    let mid = mod_dto.id.clone();
    let known_total = file.size.filter(|&s| s > 0);
    client
        .fetch_cancellable(
            &url,
            &dest,
            cancel,
            move |done, total| {
                let tot = total.or(known_total);
                #[allow(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    clippy::cast_sign_loss
                )]
                let pct = tot.filter(|&t| t > 0).map_or(0, |t| {
                    ((done as f64 / t as f64) * 100.0).round().clamp(0.0, 100.0) as u8
                });
                let m2 = mid.clone();
                h.update(move |app, _| {
                    if let Some(inst) = write(app).active_installs.get_mut(&m2) {
                        inst.pct = pct;
                    }
                    write_act(app).update_progress(&m2, done, tot);
                });
            },
            None,
        )
        .map_err(|e| e.to_string())?;

    let trust =
        check_download(&dest, sha256, file.md5_checksum.as_deref()).map_err(|e| e.to_string())?;

    let h_inst = handle.clone();
    let m_inst = mod_dto.id.clone();
    h_inst.update(move |app, _| {
        if let Some(inst) = write(app).active_installs.get_mut(&m_inst) {
            inst.installing = true;
        }
        write_act(app).mark_installing(&m_inst);
    });

    let meta = ModMeta {
        mod_id: mod_dto.id.clone(),
        name: mod_dto.name.clone(),
        version: mod_dto.version().map(ToOwned::to_owned),
        version_label: mod_dto.version().map(ToOwned::to_owned),
        thumbnail_url: mod_dto.thumbnail_url.clone(),
        nsfw: mod_dto.is_nsfw,
        hero: mod_dto.hero.clone(),
        category: mod_dto.category.clone(),
    };
    let guard = InstallGuard::acquire(&paths.addons).map_err(|e| e.to_string())?;
    let sc = install_with_cancel(
        &dest,
        meta,
        &paths,
        || game::running_at(&paths.root),
        cancel,
        guard.permit(),
    )
    .map_err(|e| e.to_string())?;

    if trust == DownloadTrust::Unverified {
        let _ = sidecar::mark_unverified(&paths.addons, &sc.mod_id);
    }

    let conflicts = if mod_dto.hero.is_some() {
        let g = sidecar::group(&paths.addons);
        sidecar::conflicts_with(&g, &sc.mod_id, |_| None)
    } else {
        Vec::new()
    };
    Ok((trust == DownloadTrust::Unverified, conflicts))
}

fn download_and_install_file<S: 'static>(
    s: &mut S,
    mod_dto: ModDto,
    file: DownloadFile,
    sha256: Option<String>,
    resolver: Option<(String, Vec<String>)>,
    hooks: Hooks<S>,
) {
    let write = hooks.write;
    let write_act = hooks.write_activity;
    let write_conf = hooks.write_conflict;
    let Some(handle) = (hooks.handle_of)(s) else {
        return;
    };

    let cancel = Arc::new(AtomicBool::new(false));
    let mod_id = mod_dto.id.clone();
    write(s).active_installs.insert(
        mod_id.clone(),
        ActiveInstall {
            pct: 0,
            installing: false,
            cancel: Arc::clone(&cancel),
        },
    );
    write(s).download_picker = None;
    write_act(s).start_transfer(
        mod_id.clone(),
        mod_dto.name.clone(),
        "Installing",
        Some("Browse".into()),
        RetryTarget::Browse,
    );

    let mod_dto_work = mod_dto.clone();
    let mod_dto_done = mod_dto;
    let api_base = (hooks.api_url)(s);
    let ui_h = handle.clone();
    let on_changed = hooks.on_installed_changed;

    spawn_worker(
        "shiv-rune-mod-install",
        move || {
            run_download_install_blocking(
                &api_base,
                &mod_dto_work,
                &file,
                sha256.as_deref(),
                resolver,
                &cancel,
                &handle,
                hooks,
            )
        },
        move |res| {
            ui_h.update(move |app, _| {
                write(app).active_installs.remove(&mod_dto_done.id);
                match res {
                    Ok(Ok((unverified, conflicts))) => {
                        write(app).installed_ids.insert(mod_dto_done.id.clone());
                        write_act(app).finish_transfer_ok(
                            &mod_dto_done.id,
                            shiv_core::activity::ActivityKind::Installed,
                            if unverified {
                                "Installed (unverified checksum).".to_owned()
                            } else {
                                "Installed cleanly.".to_owned()
                            },
                            None,
                            mod_dto_done.version().map(ToOwned::to_owned),
                            Some(mod_dto_done.id.clone()),
                            None,
                        );
                        if !conflicts.is_empty() {
                            write_conf(app).queue_offer(ConflictOffer {
                                new_id: mod_dto_done.id,
                                new_name: mod_dto_done.name,
                                enable_id: None,
                                conflicts,
                            });
                        }
                        on_changed(app);
                    }
                    Ok(Err(err)) | Err(err) => {
                        let cancelled = err == "Cancelled";
                        write_act(app).finish_transfer_failed(
                            &mod_dto_done.id,
                            cancelled,
                            err.clone(),
                        );
                        if !cancelled {
                            write(app).banner = Some((Tone::Danger, err));
                        }
                    }
                }
            });
        },
    );
}

fn install_control<S: 'static>(
    state: &BrowseState,
    mod_dto: &ModDto,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    if let Some(inst) = state.active_installs.get(&mod_dto.id) {
        let cid = mod_dto.id.clone();
        return col()
            .w(118.0)
            .gap(4.0)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(
                        text(if inst.installing {
                            "Installing".to_owned()
                        } else {
                            format!("{}%", inst.pct)
                        })
                        .font(MICRO_MONO)
                        .color(p.accent),
                    )
                    .child(spacer())
                    .child(
                        el().key(format!("br-cancel-{cid}"))
                            .cursor(Cursor::Pointer)
                            .child(text("Cancel").font(type_::LABEL).color(p.text_muted))
                            .on_press(move |s: &mut S| write(s).cancel_install(&cid)),
                    ),
            )
            .child(
                Progress::new((!inst.installing).then_some(f32::from(inst.pct) / 100.0)).build(kit),
            );
    }

    if state.installed_ids.contains(&mod_dto.id) {
        return ui_kit::pill("Installed", p.ok_soft, p.ok.alpha(0.45), p.ok);
    }

    if let Some(reason) = state.unavailable_reasons.get(&mod_dto.id) {
        return el().help(reason.clone()).child(ui_kit::pill(
            "No download",
            p.pill,
            p.border,
            p.text_subtle,
        ));
    }

    let mid = mod_dto.id.clone();
    let mut btn = Button::new("Install")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| start_install(s, mid.clone(), hooks));
    if game_running {
        btn = btn.state(rune_kit::State::Disabled);
    }
    el().key(format!("br-install-{}", mod_dto.id))
        .child(btn.build(kit))
}

/// Converts a native `dmm-source` listing into a [`ModDto`] for Browse & Detail views.
pub(crate) fn native_listing_to_mod_dto(source: &AddedSource, listing: &NativeListing) -> ModDto {
    let mut tags = listing.tags.clone();
    tags.insert(0, source.name.clone());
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
        tags,
        images: listing.images.clone(),
        thumbnail_url: listing.images.first().cloned(),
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

fn sample_mod_dto(i: usize, thumb: String) -> ModDto {
    let (category, is_audio) = match i % 8 {
        0 => ("Skins", false),
        1 => ("In-Game Music", true),
        2 => ("HUD", false),
        3 => ("Model Replacement", false),
        4 => ("VOs", true),
        5 => ("Maps", false),
        6 => ("Abilities", true),
        _ => ("Quality of Life/Fixes", false),
    };
    ModDto {
        id: format!("mod-{i}"),
        remote_id: format!("{}", 1000 + i),
        name: match i {
            0 => "Haze Crimson Coat".into(),
            1 => "Bebop Brass Overhaul".into(),
            2 => "Seven Storm FX".into(),
            3 => "Dynamo Chrono Visor".into(),
            4 => "Lash Ringmaster Audio".into(),
            _ => format!("Deadlock Mod #{i:02}"),
        },
        author: Some(format!("creator_{}", i % 7)),
        category: Some(category.into()),
        is_audio,
        hero: Some(
            match i % 4 {
                0 => "Haze",
                1 => "Bebop",
                2 => "Seven",
                _ => "Dynamo",
            }
            .into(),
        ),
        download_count: u64::try_from(40_usize.saturating_sub(i)).unwrap_or(0) * 1_250,
        likes: u64::try_from(40_usize.saturating_sub(i)).unwrap_or(0) * 85,
        description: Some(if i == 0 {
            "<h1>Haze Crimson Coat</h1><p>High-contrast crimson trenchcoat texture overhaul for <strong>Haze</strong>, calibrated for visual clarity during smoke and teamfights without sacrificing Source 2 material response.</p><ul><li>Clean single-VPK install via numbered pak slot allocation</li><li>Zero <code>gameinfo.gi</code> conflicts with CompLock engine packs</li><li>Custom silhouette rim contrast for medium and long sightlines</li></ul><p>Includes optional matte leather gloves and brass magazine trim matching Shiv's Brass Noir palette.</p>".into()
        } else {
            format!(
                "<h1>Mod #{i}</h1><p>Sample description with [b]BBCode[/b] and <a href=\"https://example.com\">links</a>.</p><ul><li>Clean VPK install</li><li>Zero gameinfo conflicts</li></ul>"
            )
        }),
        thumbnail_url: Some(thumb),
        remote_url: Some(format!("https://gamebanana.com/mods/{}", 500_000 + i)),
        is_nsfw: i == 5,
        remote_added_at: Some(format!(
            "2026-{:02}-{:02}T12:00:00Z",
            12 - (i / 28),
            28 - (i % 28)
        )),
        ..ModDto::default()
    }
}

fn compact_blurb(raw: Option<&str>) -> Option<String> {
    let text = raw?;
    let plain = describe::to_plain_text(text);
    let collapsed: String = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

fn row_details(mod_dto: &ModDto, p: &Palette) -> El {
    let author = mod_dto
        .author
        .as_deref()
        .unwrap_or_else(|| i18n::unknown_author());
    let mut pills = row().gap(6.0).center_y();
    if let Some(cat) = mod_dto.category.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(cat, p.pill, p.border, p.text_muted));
    }
    if let Some(hero) = mod_dto.hero.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(
            hero,
            p.accent_soft,
            p.accent.alpha(0.35),
            p.accent,
        ));
    }
    if mod_dto.is_nsfw {
        pills = pills.child(ui_kit::pill(
            "NSFW",
            p.danger_soft,
            p.danger.alpha(0.45),
            p.danger,
        ));
    }

    let mut stack = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(4.0)
        .child(
            text(mod_dto.name.clone())
                .font(CARD_TITLE)
                .color(p.text)
                .w_full()
                .truncate(),
        )
        .child(
            text(author.to_owned())
                .font(type_::LABEL)
                .color(p.text_muted)
                .w_full()
                .truncate(),
        );
    if let Some(blurb) = compact_blurb(mod_dto.description.as_deref()) {
        stack = stack.child(
            text(blurb)
                .font(type_::LABEL)
                .color(p.text_subtle)
                .w_full()
                .truncate(),
        );
    }
    stack.child(pills)
}

fn row_stats(mod_dto: &ModDto, p: &Palette) -> El {
    col()
        .w(140.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::DOWNLOAD, 13.0).color(p.accent))
                .child(
                    text(format!(
                        "{} {}",
                        fmt_count(mod_dto.download_count),
                        i18n::downloads_label()
                    ))
                    .font(METRIC)
                    .color(p.text)
                    .shrink()
                    .truncate(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::HEART, 13.0).color(p.ok))
                .child(
                    text(format!(
                        "{} {}",
                        fmt_count(mod_dto.likes),
                        i18n::likes_label()
                    ))
                    .font(MICRO_MONO)
                    .color(p.text_subtle)
                    .shrink()
                    .truncate(),
                ),
        )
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
        return detail_view(state, game_running, p, kit, hooks);
    }

    let write = hooks.write;
    let mut page = col()
        .key("root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(12.0)
        .child(catalog_header(state, p, kit, hooks));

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
            format!("Showing mods by {author}"),
            None,
            Some((
                "Show all mods",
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

    page.child(catalog_body(state, game_running, p, kit, hooks))
}

fn catalog_header<S: 'static>(state: &BrowseState, p: &Palette, kit: &Kit, hooks: Hooks<S>) -> El {
    let write = hooks.write;
    let count_label = match &state.status {
        LoadStatus::Loading => i18n::loading_catalog().to_owned(),
        LoadStatus::Ready => i18n::mod_count(state.filtered.len()),
        LoadStatus::Error(_) => i18n::catalog_unavailable().to_owned(),
    };

    let search_bar = ui_kit::InputSpec::new(
        "search",
        &state.search,
        i18n::search_placeholder(),
        hooks.edit,
    )
    .clear_button(true)
    .on_change(move |s: &mut S, tx| {
        write(s).apply_filter();
        tx.scroll_to_y("browse-scroll", 0.0);
    })
    .on_clear(move |s: &mut S, tx| {
        write(s).search.text.clear();
        write(s).apply_filter();
        tx.scroll_to_y("browse-scroll", 0.0);
    })
    .build(p, kit);

    let toggle_nsfw = hooks.toggle_nsfw;
    let nsfw_on = state.show_nsfw;
    let mut search_row = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(el().grow(1.0).min_w(0.0).child(search_bar))
        .child(hero_picker_trigger(state, p, kit, write))
        .child(
            el().key("browse-nsfw-sw").child(
                Switch::new(nsfw_on)
                    .label("Show NSFW")
                    .on_toggle(move |s: &mut S| toggle_nsfw(s, !nsfw_on))
                    .build(kit),
            ),
        );

    if !state.search.text.is_empty()
        || state.category != CategoryFilter::All
        || !state.selected_heroes.is_empty()
        || state.author_filter.is_some()
        || state.active_source != SourceKey::All
    {
        search_row = search_row.child(
            el().key("clear-filters").child(
                Button::new(i18n::clear())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press_tx(move |s: &mut S, tx| {
                        write(s).clear_filters();
                        tx.scroll_to_y("browse-scroll", 0.0);
                    })
                    .build(kit),
            ),
        );
    }

    let mut hdr = col()
        .w_full()
        .gap(10.0)
        .child(
            row()
                .w_full()
                .center_y()
                .child(text(i18n::browse_title()).font(PAGE_TITLE).color(p.text))
                .child(spacer())
                .child(
                    el().px(10.0)
                        .py(4.0)
                        .radius(4.0)
                        .fill(p.pill)
                        .border(1.0, p.border)
                        .child(text(count_label).font(MICRO_MONO).color(p.text_muted)),
                ),
        )
        .child(search_row);

    if state.hero_menu_open {
        hdr = hdr.child(hero_checklist_bar(state, p, kit, write));
    }

    hdr = hdr
        .child(source_row(state, p, kit, hooks.select_source, write))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(category_row(state, p, kit, write))
                .child(spacer())
                .child(sort_segmented(state.sort, kit, write)),
        );

    if state.category_menu_open {
        hdr = hdr.child(category_checklist_bar(state, p, kit, write));
    }

    hdr
}

fn hero_picker_trigger<S: 'static>(
    state: &BrowseState,
    _p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let label = match state.selected_heroes.len() {
        0 => i18n::all_heroes().to_owned(),
        1 => state
            .selected_heroes
            .iter()
            .next()
            .cloned()
            .unwrap_or_else(|| i18n::all_heroes().to_owned()),
        n => format!("{n} heroes"),
    };
    let active = !state.selected_heroes.is_empty();
    let mut b = Button::new(label)
        .variant(if active || state.hero_menu_open {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Regular)
        .on_press(move |s: &mut S| {
            let st = write(s);
            st.hero_menu_open = !st.hero_menu_open;
            if st.hero_menu_open {
                st.category_menu_open = false;
            }
        });
    if state.heroes.is_empty() {
        b = b.state(rune_kit::State::Disabled);
    }
    el().key("browse-hero-btn").child(b.build(kit))
}

fn hero_checklist_bar<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mut wrap = col()
        .key("hero-checklist")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text("FILTER BY HERO").font(KICKER).color(p.text_subtle))
                .child(spacer())
                .child(
                    Button::new("All heroes")
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press_tx(move |s: &mut S, tx| {
                            write(s).clear_heroes();
                            tx.scroll_to_y("browse-scroll", 0.0);
                        })
                        .build(kit),
                ),
        );

    for chunk in state.heroes.chunks(8) {
        let mut r = row().w_full().gap(6.0);
        for h in chunk {
            let selected = state.selected_heroes.contains(h);
            let hero_owned = h.clone();
            r = r.child(
                el().key(format!("hero-opt-{h}"))
                    .px(9.0)
                    .py(4.0)
                    .cursor(Cursor::Pointer)
                    .radius(4.0)
                    .fill(if selected { p.accent } else { p.pill })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(if selected { p.accent } else { p.pill_hover })
                    .child(text(h.clone()).font(MICRO_MONO).color(if selected {
                        p.accent_fg
                    } else {
                        p.text_muted
                    }))
                    .on_press_tx(move |s: &mut S, tx| {
                        write(s).toggle_hero(&hero_owned);
                        tx.scroll_to_y("browse-scroll", 0.0);
                    }),
            );
        }
        wrap = wrap.child(r);
    }
    wrap
}

fn source_row<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    select_source: fn(&mut S, SourceKey),
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let counts: Vec<(AddedSource, usize)> = state
        .bundle
        .source_spans
        .iter()
        .filter(|span| span.source.enabled)
        .map(|span| (span.source.clone(), span.range.len()))
        .collect();
    let opts = source_filter::Options::new(
        state.bundle.catalog_len,
        &counts,
        &state.active_source,
        state.gamebanana_enabled,
    );
    let shown_catalog = if state.gamebanana_enabled {
        state.bundle.catalog_len
    } else {
        0
    };
    let total = shown_catalog + counts.iter().map(|(_, n)| n).sum::<usize>();

    let mut r = row()
        .key("source-row")
        .w_full()
        .gap(6.0)
        .center_y()
        .child(icon(&icons::DATABASE, 13.0).color(p.text_subtle));
    for (i, (key, fallback_label)) in opts.keys.into_iter().zip(opts.labels).enumerate() {
        let active = state.active_source == key;
        let label = match &key {
            SourceKey::All => format!("{} ({})", i18n::source_all(), fmt_count(total as u64)),
            SourceKey::Catalog => format!(
                "{} ({})",
                i18n::source_gamebanana(),
                fmt_count(state.bundle.catalog_len as u64)
            ),
            SourceKey::Added { .. } => fallback_label,
        };
        let key_tag = match &key {
            SourceKey::All => "src-all".to_owned(),
            SourceKey::Catalog => "src-catalog".to_owned(),
            SourceKey::Added { source_id, .. } => format!("src-{i}-{source_id}"),
        };
        r = r.child(
            el().key(key_tag)
                .h(26.0)
                .px(10.0)
                .center()
                .cursor(Cursor::Pointer)
                .radius(radius::SM)
                .fill(if active { p.accent_soft } else { p.pill })
                .border(1.0, if active { p.accent } else { p.border })
                .hover_fill(if active { p.accent_soft } else { p.pill_hover })
                .child(text(label).font(MICRO_MONO).color(if active {
                    p.accent
                } else {
                    p.text_muted
                }))
                .on_press_tx(move |s: &mut S, tx| {
                    select_source(s, key.clone());
                    tx.scroll_to_y("browse-scroll", 0.0);
                }),
        );
    }
    r.child(spacer()).child(
        el().key("manage-registries").child(
            Button::new("Manage registries")
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .icon(&icons::SETTINGS)
                .on_press(move |s: &mut S| {
                    write(s).registries_modal_open = true;
                })
                .build(kit),
        ),
    )
}

fn quick_category_pills(state: &BrowseState) -> Vec<(String, String, CategoryFilter)> {
    let mut out = vec![(
        "All".to_owned(),
        i18n::all_categories().to_owned(),
        CategoryFilter::All,
    )];
    let find_cat = |target: &str| {
        state
            .categories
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
        for (cat, _) in &state.categories {
            if quick_names.len() >= 4 {
                break;
            }
            if state.audio_count > 0 && is_audio_category_name(cat) {
                continue;
            }
            if !quick_names.iter().any(|q| q.eq_ignore_ascii_case(cat)) {
                quick_names.push(cat.clone());
            }
        }
    }

    let mut sounds_inserted = false;
    for cat in &quick_names {
        if !cat.eq_ignore_ascii_case("Skins") && state.audio_count > 0 && !sounds_inserted {
            out.push((
                "Sounds".to_owned(),
                "Sounds".to_owned(),
                CategoryFilter::Sounds,
            ));
            sounds_inserted = true;
        }
        out.push((
            cat.clone(),
            cat.clone(),
            CategoryFilter::Category(cat.clone()),
        ));
        if cat.eq_ignore_ascii_case("Skins") && state.audio_count > 0 && !sounds_inserted {
            out.push((
                "Sounds".to_owned(),
                "Sounds".to_owned(),
                CategoryFilter::Sounds,
            ));
            sounds_inserted = true;
        }
    }
    if state.audio_count > 0 && !sounds_inserted {
        out.push((
            "Sounds".to_owned(),
            "Sounds".to_owned(),
            CategoryFilter::Sounds,
        ));
    }
    out
}

fn category_pill_el<S: 'static>(
    key: String,
    label: String,
    filter: CategoryFilter,
    active: bool,
    p: &Palette,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    el().key(key)
        .h(30.0)
        .px(11.0)
        .center()
        .cursor(Cursor::Pointer)
        .radius(radius::SM)
        .fill(if active { p.accent } else { p.pill })
        .border(1.0, if active { p.accent } else { p.border })
        .hover_fill(if active { p.accent } else { p.pill_hover })
        .child(text(label).font(type_::LABEL).color(if active {
            p.accent_fg
        } else {
            p.text_muted
        }))
        .on_press_tx(move |s: &mut S, tx| {
            let st = write(s);
            st.set_category(filter.clone());
            st.category_menu_open = false;
            tx.scroll_to_y("browse-scroll", 0.0);
        })
}

fn category_row<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let pills = quick_category_pills(state);
    let mut r = row().key("cat-row").gap(6.0).center_y();
    let mut active_in_quick = false;
    for (suffix, label, filter) in pills {
        let active = state.category == filter;
        active_in_quick |= active;
        r = r.child(category_pill_el(
            format!("cat-{suffix}"),
            label,
            filter,
            active,
            p,
            write,
        ));
    }

    let extra_active = match &state.category {
        CategoryFilter::Category(c) if !active_in_quick => Some(c.as_str()),
        _ => None,
    };
    let has_extra = state.categories.len() > 4 || extra_active.is_some();
    if has_extra {
        let more_label = extra_active.unwrap_or("More");
        r = r.child(
            el().key("cat-more-btn").child(
                Button::new(more_label)
                    .variant(if extra_active.is_some() || state.category_menu_open {
                        ButtonVariant::Submit
                    } else {
                        ButtonVariant::Outline
                    })
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut S| {
                        let st = write(s);
                        st.category_menu_open = !st.category_menu_open;
                        if st.category_menu_open {
                            st.hero_menu_open = false;
                        }
                    })
                    .build(kit),
            ),
        );
    }
    r
}

fn category_checklist_bar<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let mut opts: Vec<(String, String, CategoryFilter)> = Vec::new();
    if state.audio_count > 0 {
        opts.push((
            "cat-opt-Sounds".to_owned(),
            format!("Sounds ({})", state.audio_count),
            CategoryFilter::Sounds,
        ));
    }
    for (cat, count) in &state.categories {
        opts.push((
            format!("cat-opt-{cat}"),
            format!("{cat} ({count})"),
            CategoryFilter::Category(cat.clone()),
        ));
    }

    let mut list = col().w_full().gap(6.0);
    for chunk in opts.chunks(5) {
        let mut r = row().w_full().gap(6.0);
        for (key, label, filter) in chunk {
            let selected = state.category == *filter;
            let filter_owned = filter.clone();
            r = r.child(
                el().key(key.clone())
                    .px(9.0)
                    .py(5.0)
                    .cursor(Cursor::Pointer)
                    .radius(4.0)
                    .fill(if selected { p.accent } else { p.pill })
                    .border(1.0, if selected { p.accent } else { p.border })
                    .hover_fill(if selected { p.accent } else { p.pill_hover })
                    .child(text(label.clone()).font(MICRO_MONO).color(if selected {
                        p.accent_fg
                    } else {
                        p.text_muted
                    }))
                    .on_press_tx(move |s: &mut S, tx| {
                        let st = write(s);
                        st.set_category(filter_owned.clone());
                        st.category_menu_open = false;
                        tx.scroll_to_y("browse-scroll", 0.0);
                    }),
            );
        }
        list = list.child(r);
    }

    col()
        .key("category-checklist")
        .w_full()
        .padding(10.0)
        .gap(8.0)
        .radius(radius::SM)
        .fill(p.surface)
        .border(1.0, p.border_strong)
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(text("CATEGORIES").font(KICKER).color(p.text_subtle))
                .child(spacer())
                .child(
                    Button::new(i18n::all_categories())
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Regular)
                        .on_press_tx(move |s: &mut S, tx| {
                            let st = write(s);
                            st.set_category(CategoryFilter::All);
                            st.category_menu_open = false;
                            tx.scroll_to_y("browse-scroll", 0.0);
                        })
                        .build(kit),
                ),
        )
        .child(
            el().w_full()
                .max_h(220.0)
                .scroll(ScrollSpec::default())
                .child(list),
        )
}

fn sort_segmented<S: 'static>(
    active_sort: SortKey,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
) -> El {
    let labels: Vec<&'static str> = SORTS.into_iter().map(i18n::sort_label).collect();
    let idx = SORTS.iter().position(|&k| k == active_sort).unwrap_or(0);
    el().key("sort-row").child(
        SegmentedControl::new(&labels, Some(idx))
            .fit()
            .on_pick(move |s: &mut S, i, tx| {
                if let Some(&key) = SORTS.get(i) {
                    write(s).set_sort(key);
                    tx.scroll_to_y("browse-scroll", 0.0);
                }
            })
            .build(kit),
    )
}

fn catalog_body<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    match &state.status {
        LoadStatus::Loading => el().w_full().grow(1.0).center().child(
            text(i18n::loading_catalog())
                .font(type_::BODY)
                .color(p.text_muted),
        ),
        LoadStatus::Error(err) => col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(
                text(i18n::catalog_error(err))
                    .font(type_::BODY)
                    .color(p.danger),
            )
            .child(
                el().key("retry").child(
                    Button::new(i18n::retry())
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Large)
                        .on_press(hooks.retry)
                        .build(kit),
                ),
            ),
        LoadStatus::Ready
            if !state.gamebanana_enabled && state.bundle.source_spans.is_empty() =>
        {
            col()
            .w_full()
            .grow(1.0)
            .center()
            .gap(12.0)
            .child(
                text("No mod sources enabled. Re-enable GameBanana or add a dmm-source registry.")
                    .font(type_::BODY)
                    .color(p.text_muted),
            )
            .child(
                Button::new("Manage registries")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .icon(&icons::SETTINGS)
                    .on_press(move |s: &mut S| {
                        (hooks.write)(s).registries_modal_open = true;
                    })
                    .build(kit),
            )
        }
        LoadStatus::Ready if state.filtered.is_empty() => {
            col().w_full().grow(1.0).center().gap(10.0).child(
                text(i18n::empty_search())
                    .font(type_::BODY)
                    .color(p.text_muted),
            )
        }
        LoadStatus::Ready => {
            let max_scroll = Arc::clone(&state.max_scroll_bits);
            let scroll_epoch = state.scroll_epoch;
            let last_ms = Arc::clone(&state.last_scroll_ms);
            let read = hooks.read;
            let pal = *p;
            let kit_cl = kit.clone();
            col()
                .key("browse-scroll")
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .on_scroll_offset(move |pos: ScrollPos| {
                    max_scroll.store(pos.max[1].to_bits(), Ordering::Relaxed);
                    let ms = u64::try_from(scroll_epoch.elapsed().as_millis()).unwrap_or(0);
                    last_ms.store(ms, Ordering::Relaxed);
                })
                .child(
                    col()
                        .key("browse-rows")
                        .w_full()
                        .growth(GrowthSpec::default())
                        .virtual_rows_version(state.list_version)
                        .virtual_rows(
                            state.filtered.len(),
                            ROW_HEIGHT,
                            move |s: &S, i| read(s).row_key(i),
                            move |s: &S, i| {
                                read(s).build_row(i, &pal, &kit_cl, game_running, hooks)
                            },
                        ),
                )
        }
    }
}

fn detail_view<S: 'static>(
    state: &BrowseState,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let back_btn = el().key("back").child(
        Button::new(i18n::back_to_browse())
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Large)
            .icon(&icons::ARROW_LEFT)
            .on_press(move |s: &mut S| write(s).close_detail())
            .build(kit),
    );

    if state.detail.as_ref().is_some_and(|d| d.local_only) {
        let name = state
            .detail
            .as_ref()
            .map_or_else(String::new, |d| d.name.clone());
        return col()
            .key("detail-root")
            .w_full()
            .h_full()
            .padding(22.0)
            .gap(16.0)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(back_btn)
                    .child(text(name).font(DETAIL_TITLE).color(p.text)),
            )
            .child(detail_tabs::tabs_panel(
                &state.detail_tabs,
                None,
                p,
                kit,
                hooks.read_tabs,
                hooks.write_tabs,
                hooks.handle_of,
            ));
    }

    let Some(id) = state.selected_id.as_deref() else {
        return el();
    };
    let Some(m) = state.find_mod(id) else {
        return col()
            .key("detail-root")
            .w_full()
            .h_full()
            .padding(22.0)
            .gap(14.0)
            .child(back_btn)
            .child(
                text(i18n::mod_not_found())
                    .font(type_::BODY)
                    .color(p.text_muted),
            );
    };

    let gallery_box = detail_gallery(state, m, p, kit, hooks);
    let side_col = detail_meta_card(state, m, game_running, p, kit, hooks);
    let top_bar = detail_top_bar::<S>(state, m, back_btn, p, kit, hooks);

    col()
        .key("detail-root")
        .w_full()
        .h_full()
        .padding(22.0)
        .gap(14.0)
        .child(top_bar)
        .child(row().w_full().gap(16.0).child(gallery_box).child(side_col))
        .child(detail_tabs::tabs_panel(
            &state.detail_tabs,
            Some(m),
            p,
            kit,
            hooks.read_tabs,
            hooks.write_tabs,
            hooks.handle_of,
        ))
}

fn detail_top_bar<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    back_btn: El,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let toggle_nsfw = hooks.toggle_nsfw;
    let nsfw_on = state.show_nsfw;

    let mut top_bar = row().w_full().gap(10.0).center_y().child(back_btn).child(
        text(m.name.clone())
            .font(DETAIL_TITLE)
            .color(p.text)
            .grow(1.0)
            .min_w(0.0)
            .shrink()
            .truncate(),
    );

    if m.is_nsfw {
        top_bar = top_bar
            .child(ui_kit::pill(
                "NSFW",
                p.danger_soft,
                p.danger.alpha(0.45),
                p.danger,
            ))
            .child(
                el().key("detail-nsfw-sw").child(
                    Switch::new(nsfw_on)
                        .label("Show NSFW")
                        .on_toggle(move |s: &mut S| toggle_nsfw(s, !nsfw_on))
                        .build(kit),
                ),
            );
    }

    if let Some((platform, don_url)) = m.donation_link() {
        let u = don_url.to_owned();
        top_bar = top_bar.child(
            el().key("detail-donate").child(
                Button::new(format!("Support on {platform}"))
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-donate",
                            u.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }

    if let Some(web_url) = m
        .remote_url
        .as_deref()
        .filter(|u| is_web_link(u))
        .map(ToOwned::to_owned)
    {
        top_bar = top_bar.child(
            el().key("detail-web-link").child(
                Button::new(i18n::detail_open_source())
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Large)
                    .icon(&icons::EXTERNAL)
                    .on_press(move |_: &mut S| {
                        spawn_open_link(
                            "shiv-rune-link",
                            web_url.clone(),
                            Arc::new(open_system_link),
                            |_| {},
                        );
                    })
                    .build(kit),
            ),
        );
    }

    top_bar
}

fn detail_gallery<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let obscure = m.is_nsfw && !state.show_nsfw;
    let (urls, active_idx) = state
        .detail
        .as_ref()
        .map_or((&[][..], 0), |d| (d.gallery.as_slice(), d.gallery_idx));

    let active_url = urls.get(active_idx).cloned().or_else(|| thumb_url(m));
    let mut main_img = el()
        .size(416.0, 234.0)
        .clip_rounded(radius::MD)
        .fill(p.sunken)
        .border(1.0, p.border_strong);

    if let Some(url) = active_url.as_deref() {
        if let Some(px) = state.gallery_pixels.get_display(url, obscure) {
            main_img = main_img.pixels_fit(px, SurfaceFit::Fit);
        } else {
            state.gallery_thumbs.request_with_blur(url, obscure);
            if let Some(px) = state.thumb_pixels.get_display(url, obscure) {
                main_img = main_img.pixels_fit(px, SurfaceFit::Fit);
            }
        }
    }
    if urls.len() > 1 {
        let prev = urls[(active_idx + urls.len() - 1) % urls.len()].as_str();
        let next = urls[(active_idx + 1) % urls.len()].as_str();
        if state.gallery_pixels.get_display(prev, obscure).is_none() {
            state.gallery_thumbs.request_with_blur(prev, obscure);
        }
        if state.gallery_pixels.get_display(next, obscure).is_none() {
            state.gallery_thumbs.request_with_blur(next, obscure);
        }
    }

    let mut box_col = col().w(416.0).gap(8.0).child(main_img);
    if urls.len() > 1 {
        let nav = row()
            .w_full()
            .gap(8.0)
            .center_y()
            .child(
                Button::new("Previous")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).step_gallery(-1))
                    .build(kit),
            )
            .child(spacer())
            .child(
                text(format!("{} / {}", active_idx + 1, urls.len()))
                    .font(MICRO_MONO)
                    .color(p.text_muted),
            )
            .child(spacer())
            .child(
                Button::new("Next")
                    .variant(ButtonVariant::Outline)
                    .control_size(ControlSize::Regular)
                    .on_press(move |s: &mut S| write(s).step_gallery(1))
                    .build(kit),
            );
        let mut strip = row().w_full().gap(6.0);
        for (i, u) in urls.iter().take(6).enumerate() {
            let sel = i == active_idx;
            let mut tile = el()
                .key(format!("gthumb-{i}"))
                .size(64.0, 36.0)
                .clip_rounded(4.0)
                .cursor(Cursor::Pointer)
                .fill(p.sunken)
                .border(
                    if sel { 2.0 } else { 1.0 },
                    if sel { p.accent } else { p.border },
                );
            if let Some(px) = state
                .gallery_pixels
                .get_display(u, obscure)
                .or_else(|| state.thumb_pixels.get_display(u, obscure))
            {
                tile = tile.pixels_fit(px, SurfaceFit::Fill);
            }
            strip = strip.child(tile.on_press(move |s: &mut S| {
                if let Some(d) = &mut write(s).detail {
                    d.gallery_idx = i;
                }
            }));
        }
        box_col = box_col.child(nav).child(strip);
    }
    box_col
}

fn detail_meta_card<S: 'static>(
    state: &BrowseState,
    m: &ModDto,
    game_running: bool,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> El {
    let write = hooks.write;
    let author = m
        .author
        .as_deref()
        .unwrap_or_else(|| i18n::unknown_author());
    let category = m.category.as_deref().unwrap_or_else(|| i18n::none_label());
    let hero = m.hero.as_deref().unwrap_or_else(|| i18n::all_heroes());

    let mut pills = row().w_full().gap(6.0).center_y();
    if let Some(cat) = m.category.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(cat, p.pill, p.border, p.text_muted));
    }
    if let Some(h) = m.hero.as_deref().filter(|s| !s.is_empty()) {
        pills = pills.child(ui_kit::pill(
            h,
            p.accent_soft,
            p.accent.alpha(0.4),
            p.accent,
        ));
    }
    pills = pills
        .child(spacer())
        .child(install_control(state, m, game_running, p, kit, hooks));

    let author_el = if let Some(a) = m.author.clone() {
        el().cursor(Cursor::Pointer)
            .child(text(a.clone()).font(type_::BODY).color(p.accent))
            .on_press(move |s: &mut S| {
                let b = write(s);
                b.close_detail();
                b.author_filter = Some(a.clone());
                b.apply_filter();
            })
    } else {
        text(author.to_owned()).font(type_::BODY).color(p.text)
    };

    let mut card = col()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .padding(16.0)
        .gap(8.0)
        .radius(radius::MD)
        .fill(p.surface)
        .border(1.0, p.border)
        .child(pills)
        .child(
            row()
                .w_full()
                .center_y()
                .child(
                    text(i18n::detail_author())
                        .font(MICRO_MONO)
                        .color(p.text_subtle)
                        .w(96.0),
                )
                .child(author_el),
        )
        .child(meta_pair(i18n::detail_category(), category, p))
        .child(meta_pair(i18n::detail_hero(), hero, p));

    if let Some(date) = m
        .remote_added_at
        .as_deref()
        .map(|s| s.get(..10).unwrap_or(s))
    {
        card = card.child(meta_pair(i18n::detail_added(), date, p));
    }
    if let Some(ver) = m.version() {
        card = card.child(meta_pair("Version", ver, p));
    }

    card.child(
        row()
            .w_full()
            .gap(10.0)
            .pt(4.0)
            .child(detail_metric_tile(
                &icons::DOWNLOAD,
                fmt_count(m.download_count),
                i18n::downloads_label(),
                p.accent,
                p,
            ))
            .child(detail_metric_tile(
                &icons::HEART,
                fmt_count(m.likes),
                i18n::likes_label(),
                p.ok,
                p,
            )),
    )
}

fn detail_metric_tile(
    glyph: &'static rune::Icon,
    value: String,
    label: &str,
    tone: Color,
    p: &Palette,
) -> El {
    row()
        .grow(1.0)
        .min_w(0.0)
        .shrink()
        .gap(10.0)
        .center_y()
        .padding(12.0)
        .radius(radius::SM)
        .fill(p.sunken)
        .border(1.0, p.border)
        .child(icon(glyph, 16.0).color(tone))
        .child(
            col()
                .gap(2.0)
                .child(text(value).font(DETAIL_METRIC).color(p.text))
                .child(text(label.to_owned()).font(MICRO_MONO).color(p.text_subtle)),
        )
}

fn meta_pair(label: &str, value: &str, p: &Palette) -> El {
    row()
        .w_full()
        .center_y()
        .child(
            text(label.to_owned())
                .font(MICRO_MONO)
                .color(p.text_subtle)
                .w(96.0),
        )
        .child(text(value.to_owned()).font(type_::BODY).color(p.text))
}

/// Renders the multi-file `DownloadPicker` modal over the window if open.
pub(crate) fn download_picker_modal<S: 'static>(
    state: &BrowseState,
    p: &Palette,
    kit: &Kit,
    hooks: Hooks<S>,
) -> Option<El> {
    let picker = state.download_picker.as_ref()?;
    let write = hooks.write;
    let mod_dto = state.find_mod(&picker.mod_id).cloned()?;

    let mut list = col().w_full().gap(8.0).pr(6.0);
    for (idx, file) in picker.files.iter().enumerate() {
        let dto_cl = mod_dto.clone();
        let file_cl = file.clone();
        list = list.child(
            row()
                .key(format!("dl-file-{idx}"))
                .w_full()
                .padding(10.0)
                .gap(10.0)
                .center_y()
                .radius(radius::SM)
                .fill(p.sunken)
                .border(1.0, p.border)
                .child(
                    text(file.name.clone())
                        .font(type_::LABEL)
                        .color(p.text)
                        .grow(1.0)
                        .min_w(0.0)
                        .shrink()
                        .truncate(),
                )
                .child(
                    text(fmt_size(file.size))
                        .font(MICRO_MONO)
                        .color(p.text_muted),
                )
                .child(
                    Button::new("Install")
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Regular)
                        .on_press(move |s: &mut S| {
                            download_and_install_file(
                                s,
                                dto_cl.clone(),
                                file_cl.clone(),
                                None,
                                None,
                                hooks,
                            );
                        })
                        .build(kit),
                ),
        );
    }

    let card = col()
        .w_full()
        .gap(12.0)
        .child(
            text("CHOOSE DOWNLOAD FILE")
                .font(KICKER)
                .color(p.text_subtle),
        )
        .child(
            text(picker.mod_name.clone())
                .font(ui_kit::CARD_TITLE)
                .color(p.text),
        )
        .child(
            el().w_full()
                .max_h(320.0)
                .scroll(ScrollSpec::default())
                .child(list),
        )
        .child(ui_kit::modal_footer(vec![
            Button::new("Cancel")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Regular)
                .on_press(move |s: &mut S| write(s).download_picker = None)
                .build(kit),
        ]));

    Some(ui_kit::modal_backdrop(
        "download-picker-dlg",
        540.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| write(s).download_picker = None)),
    ))
}

/// Renders the Browse "Manage registries" modal dialog over the window when open.
pub(crate) fn registries_modal<S: 'static>(
    state: &BrowseState,
    ui: &SettingsUiState,
    p: &Palette,
    kit: &Kit,
    write: fn(&mut S) -> &mut BrowseState,
    sources_hooks: SourcesHooks<S>,
) -> Option<El> {
    if !state.registries_modal_open {
        return None;
    }

    let body = settings::registries_manager_body(
        ui,
        state.gamebanana_enabled,
        state.bundle.catalog_len,
        p,
        kit,
        sources_hooks,
    );

    let card = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text("MOD SOURCES & REGISTRIES")
                                .font(KICKER)
                                .color(p.text_subtle),
                        )
                        .child(
                            text("Manage registries")
                                .font(ui_kit::CARD_TITLE)
                                .color(p.text),
                        ),
                )
                .child(
                    el().key("registries-modal-close").child(
                        Button::new("Close")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Regular)
                            .icon(&icons::CLOSE)
                            .on_press(move |s: &mut S| write(s).registries_modal_open = false)
                            .build(kit),
                    ),
                ),
        )
        .child(
            el().w_full()
                .max_h(520.0)
                .scroll(ScrollSpec::default())
                .child(body),
        );

    Some(ui_kit::modal_backdrop(
        "browse-registries-dlg",
        720.0,
        p,
        card,
        Some(Box::new(move |s: &mut S| {
            write(s).registries_modal_open = false;
        })),
    ))
}

#[allow(dead_code)]
fn _keep_unused_ok() {
    let _ = Duration::ZERO;
    let _ = DEFAULT_API_BASE;
}
