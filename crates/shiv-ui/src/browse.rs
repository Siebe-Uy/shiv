//! Browse screen controller: catalog loading, query, thumbnails and installs.
//!
//! Threading: everything in this module except the worker closures runs on the
//! Slint event loop. Network, decode and install work runs on worker threads
//! and posts results back with `upgrade_in_event_loop`; nothing polls.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak as RcWeak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use shiv_api::{ApiError, CatalogIndex, Client, DownloadFile, ModDto, ModQuery, SortKey};
use shiv_core::game::{GameError, GamePaths};
use shiv_core::install::{self, InstallError, ModMeta};
use shiv_core::sidecar;
use slint::{
    ComponentHandle, Model, ModelNotify, ModelRc, ModelTracker, SharedString, Timer, TimerMode,
    VecModel, Weak,
};

use crate::{
    App, BrowseState, DownloadRow, GalleryThumb, HeroOption, ImageState, InstallState, LoadState,
    ModDetail, ModRow, Screen,
};
use crate::{source_filter, thumbs};

const SORTS: [(&str, SortKey); 5] = [
    ("Newest", SortKey::Newest),
    ("Last updated", SortKey::Updated),
    ("Most downloaded", SortKey::MostDownloaded),
    ("Most liked", SortKey::MostLiked),
    ("Name", SortKey::Name),
];
const ALL_CATEGORIES: &str = "All categories";
const ALL_HEROES: &str = "All heroes";
/// Decoded thumbnails kept in memory (about 190 at 240x135 RGBA).
const THUMB_BUDGET: usize = 24 * 1024 * 1024;
const THUMB_WORKERS: usize = 4;
/// Pending thumbnail requests; older ones (scrolled past) are dropped first.
const THUMB_QUEUE: usize = 48;
/// Blurred NSFW thumbnails kept (about 32 KB each).
const OBSCURED_KEEP: usize = 128;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);
const GAMEBANANA_SS: &str = "https://images.gamebanana.com/img/ss/mods/";
/// Gallery images are decoded to fit this box (aspect kept).
pub(crate) const GALLERY_BOX: (u32, u32) = (960, 540);
/// Decoded gallery images kept while a detail page is open: the image shown
/// and its two neighbours, plus one (about 2 MB each). Emptied on Back.
const GALLERY_BUDGET: usize = 4 * (GALLERY_BOX.0 * GALLERY_BOX.1 * 4) as usize;
const GALLERY_WORKERS: usize = 2;
/// Pending gallery requests; stepping quickly drops the ones passed.
const GALLERY_QUEUE: usize = 3;
/// Most images shown in one gallery.
const GALLERY_MAX: usize = 24;

thread_local! {
    /// The controller, reachable from closures posted by worker threads.
    static BROWSE: RefCell<Option<Rc<Browse>>> = const { RefCell::new(None) };
}

/// Show a mod's detail page from another screen (`from` is where Back goes).
pub(crate) fn show_detail_from(id: &str, from: Screen) -> bool {
    let mut shown = false;
    with_browse(|b| shown = b.show_detail_from(id, from));
    shown
}

/// Open a local, `CompLock`, unmanaged or offline installed mod's detail page
/// directly on its Pak contents tab; Back returns to `from`.
pub(crate) fn show_local_detail_from(
    info: ModDetail,
    vpks: Vec<(std::path::PathBuf, bool)>,
    from: Screen,
) {
    with_browse(|b| b.open_local_detail_from(info, vpks, from));
}

fn with_browse(f: impl FnOnce(&Rc<Browse>)) {
    if let Some(b) = BROWSE.with(|cell| cell.borrow().clone()) {
        f(&b);
    }
}

/// `1234567` -> `1,234,567`.
pub(crate) fn fmt_count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[allow(
    clippy::cast_precision_loss,
    reason = "one decimal of megabytes cannot distinguish past 2^53 bytes"
)]
pub(crate) fn fmt_mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// A download's size for the file picker; the API reports 0 when unknown.
pub(crate) fn fmt_size(bytes: Option<u64>) -> String {
    match bytes {
        None | Some(0) => "Size unknown".into(),
        Some(b) if b < 1_000_000 => format!("{} KB", b.div_ceil(1000)),
        Some(b) => fmt_mb(b),
    }
}

/// Rows for the download picker; a file without a name shows its URL's last segment.
fn download_rows(files: &[DownloadFile]) -> Vec<DownloadRow> {
    files
        .iter()
        .map(|f| {
            let name = if f.name.trim().is_empty() {
                f.url.rsplit('/').next().unwrap_or(&f.url)
            } else {
                f.name.as_str()
            };
            DownloadRow {
                name: name.into(),
                size: fmt_size(f.size).into(),
            }
        })
        .collect()
}

/// The `YYYY-MM-DD` part of an ISO-8601 timestamp (the UTC date, as the API
/// sends it); `None` for anything that does not start with a date.
pub(crate) fn short_date(iso: &str) -> Option<&str> {
    let date = iso.get(..10)?;
    let b = date.as_bytes();
    let ok = b.iter().enumerate().all(|(i, c)| match i {
        4 | 7 => *c == b'-',
        _ => c.is_ascii_digit(),
    });
    ok.then_some(date)
}

/// Seconds since the Unix epoch for an ISO-8601 UTC timestamp (`Z` and
/// fractional seconds optional; a bare date means midnight).
fn iso_to_epoch(iso: &str) -> Option<i64> {
    let date = short_date(iso)?;
    let num = |r: std::ops::Range<usize>| date.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let time = iso.get(11..).unwrap_or_default();
    let part = |r: std::ops::Range<usize>| {
        time.get(r)
            .and_then(|t| t.parse::<i64>().ok())
            .filter(|n| (0..60).contains(n))
    };
    let secs = if time.len() >= 8 {
        part(0..2)? * 3600 + part(3..5)? * 60 + part(6..8)?
    } else {
        0
    };
    // Days from civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + secs)
}

/// "5 days ago" style text for a timestamp, relative to `now` (epoch
/// seconds). Anything in the future reads as "just now".
pub(crate) fn relative_time(iso: &str, now: i64) -> Option<String> {
    Some(relative_secs(iso_to_epoch(iso)?, now))
}

/// [`relative_time`] for a Unix timestamp in seconds.
pub(crate) fn relative_secs(then: i64, now: i64) -> String {
    let secs = now - then;
    let (n, unit) = match secs {
        ..60 => return "just now".to_owned(),
        60..3600 => (secs / 60, "minute"),
        3600..86_400 => (secs / 3600, "hour"),
        86_400..2_592_000 => (secs / 86_400, "day"),
        2_592_000..31_536_000 => (secs / 2_592_000, "month"),
        _ => (secs / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

pub(crate) fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Thumbnail URL for a mod. `GameBanana` screenshots are rewritten to their
/// 530 px variant, which is a fraction of the full image's size.
fn thumb_url(m: &ModDto) -> Option<String> {
    let raw = m
        .thumbnail_url
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| m.images.first().map(String::as_str))
        .filter(|s| !s.is_empty())?;
    Some(small_variant(raw))
}

/// The 530 px variant of a `GameBanana` screenshot; other URLs unchanged.
fn small_variant(raw: &str) -> String {
    if let Some(file) = raw.strip_prefix(GAMEBANANA_SS)
        && !file.is_empty()
        && !file.contains('/')
        && !file.contains("-90_")
    {
        return format!("{GAMEBANANA_SS}530-90_{file}");
    }
    raw.to_owned()
}

/// One gallery image: the full picture for the large view and the small
/// variant for the strip (shared with the list's thumbnail cache).
#[derive(Debug, Clone, PartialEq)]
struct GalleryImage {
    full: String,
    small: String,
}

impl GalleryImage {
    /// The strip's source: the small variant, or the full image when the
    /// small one failed (`GameBanana` only generates it for some screenshots).
    fn strip_url(&self, cache: &thumbs::Cache) -> &str {
        if cache.has_failed(&self.small) {
            &self.full
        } else {
            &self.small
        }
    }
}

/// The gallery for a mod: its `images` (web URLs only, duplicates dropped, at
/// most `GALLERY_MAX`), else its thumbnail.
fn gallery_images(m: &ModDto) -> Vec<GalleryImage> {
    let web = |u: &&String| u.starts_with("https://") || u.starts_with("http://");
    let mut seen = HashSet::new();
    let mut out: Vec<GalleryImage> = m
        .images
        .iter()
        .filter(web)
        .filter(|u| seen.insert(u.as_str()))
        .take(GALLERY_MAX)
        .map(|u| GalleryImage {
            full: u.clone(),
            small: small_variant(u),
        })
        .collect();
    if out.is_empty()
        && let Some(t) = m.thumbnail_url.as_ref().filter(|u| web(u))
    {
        out.push(GalleryImage {
            full: t.clone(),
            small: small_variant(t),
        });
    }
    out
}

/// The detail page's text, from the catalog entry.
fn detail_info(m: &ModDto) -> ModDetail {
    detail_info_at(m, now_epoch())
}

fn detail_info_at(m: &ModDto, now: i64) -> ModDetail {
    fn non_empty(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|s| !s.is_empty())
    }
    let kind: Vec<&str> = [
        non_empty(m.category.as_deref()),
        non_empty(m.hero.as_deref()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let tags: Vec<&str> = m
        .tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let date = |s: Option<&str>| s.and_then(short_date).unwrap_or_default().into();
    ModDetail {
        id: m.id.as_str().into(),
        name: m.name.as_str().into(),
        author: non_empty(m.author.as_deref()).unwrap_or_default().into(),
        kind: kind.join(" \u{b7} ").into(),
        tags: tags.join(", ").into(),
        downloads: fmt_count(m.download_count).into(),
        likes: fmt_count(m.likes).into(),
        added: date(m.remote_added_at.as_deref()),
        updated: m
            .last_updated()
            .and_then(|u| relative_time(u, now))
            .unwrap_or_default()
            .into(),
        version: SharedString::default(),
        description: m
            .description
            .as_deref()
            .map(crate::describe::to_plain_text)
            .unwrap_or_default()
            .into(),
        has_link: m
            .remote_url
            .as_deref()
            .is_some_and(shiv_core::link::is_web_link),
        nsfw: m.is_nsfw,
        author_id: match (
            non_empty(m.author.as_deref()),
            non_empty(m.mod_author_id.as_deref()),
        ) {
            (Some(_), Some(id)) => id.into(),
            _ => SharedString::default(),
        },
        donation_label: m
            .donation_link()
            .map(|(platform, _)| support_label(platform).into())
            .unwrap_or_default(),
    }
}

/// Button text for a support page: "Support on Ko-fi".
fn support_label(platform: &str) -> String {
    match platform {
        "Support the author" => platform.to_owned(),
        p => format!("Support on {p}"),
    }
}

pub(crate) fn catalog_error_text(e: &ApiError) -> String {
    match e {
        ApiError::Http { status, .. } => {
            format!("The mod service answered with HTTP {status}. Try again in a moment.")
        }
        ApiError::Network(_) | ApiError::Io(_) => {
            "The mod service could not be reached. Check your connection and try again.".into()
        }
        ApiError::Parse(_) => "The mod service sent a response Shiv could not read.".into(),
        other => other.to_string(),
    }
}

pub(crate) fn install_error_text(e: &InstallError) -> String {
    match e {
        InstallError::GameRunning => "Close Deadlock before installing mods.".into(),
        InstallError::Cancelled => "Install cancelled.".into(),
        InstallError::AlreadyInstalling => "already installing in another shiv".into(),
        InstallError::AddonsFull => {
            "The addons folder is full (99 paks). Remove a mod, then try again.".into()
        }
        InstallError::NoVpk => "The download contains no .vpk file to install.".into(),
        InstallError::UnsupportedArchive => "The download is not a zip, rar or 7z archive.".into(),
        InstallError::TooLarge => "The archive is too large to extract safely.".into(),
        other => other.to_string(),
    }
}

pub(crate) fn game_error_text(e: &GameError) -> String {
    match e {
        GameError::NotFound => "Deadlock was not found in any Steam library.".into(),
        steam @ GameError::Steam(_) => steam.to_string(),
    }
}

/// Distinct categories, most common first (ties alphabetical).
/// Distinct heroes in the catalog, A to Z.
fn heroes(mods: &[ModDto]) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut list: Vec<String> = Vec::new();
    for m in mods {
        let Some(hero) = m.hero.as_deref().map(str::trim).filter(|h| !h.is_empty()) else {
            continue;
        };
        if seen.insert(hero.to_lowercase()) {
            list.push(hero.to_owned());
        }
    }
    list.sort_by_key(|h| h.to_lowercase());
    list
}

/// Text of the hero filter button.
fn heroes_label(selected: &[String]) -> String {
    match selected {
        [] => ALL_HEROES.to_owned(),
        [one] => one.clone(),
        many => format!("{} heroes", many.len()),
    }
}

fn categories(mods: &[ModDto]) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for m in mods {
        if let Some(c) = m.category.as_deref().filter(|c| !c.is_empty()) {
            *counts.entry(c).or_default() += 1;
        }
    }
    let mut list: Vec<(&str, usize)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    list.into_iter().map(|(c, _)| c.to_owned()).collect()
}

#[derive(Default)]
struct ThumbQueue {
    /// Newest request at the back; workers take from the back (LIFO) so the
    /// rows currently on screen load first.
    pending: VecDeque<String>,
    /// Pending or in flight.
    known: HashSet<String>,
    stopped: bool,
}

/// Called on the event loop when a request finished: the URL, and whether
/// the image is now in the cache.
type OnLoaded = fn(&Browse, &str, bool);

/// A pool of workers fetching and decoding images into one cache, newest
/// request first.
#[derive(Clone)]
struct ThumbLoader {
    shared: Arc<(Mutex<ThumbQueue>, Condvar)>,
    queue: usize,
}

impl ThumbLoader {
    fn start(
        cache: &Arc<thumbs::Cache>,
        weak: &Weak<App>,
        name: &str,
        workers: usize,
        queue: usize,
        on_loaded: OnLoaded,
    ) -> Self {
        let loader = ThumbLoader {
            shared: Arc::new((Mutex::new(ThumbQueue::default()), Condvar::new())),
            queue,
        };
        for n in 0..workers {
            let shared = loader.shared.clone();
            let cache = cache.clone();
            let weak = weak.clone();
            crate::spawn_worker(
                &format!("{name}-{n}"),
                move || thumb_worker(&shared, &cache, &weak, on_loaded),
                // Fetch and decode panics are caught per image in the cache;
                // anything else only costs this one worker.
                |result| {
                    if let Err(text) = result {
                        crate::log::line(format_args!("thumbnail worker stopped: {text}"));
                    }
                },
            );
        }
        loader
    }

    fn request(&self, url: &str) {
        let (lock, cvar) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        if q.stopped || q.known.contains(url) {
            return;
        }
        q.known.insert(url.to_owned());
        q.pending.push_back(url.to_owned());
        if q.pending.len() > self.queue
            && let Some(old) = q.pending.pop_front()
        {
            q.known.remove(&old);
        }
        cvar.notify_one();
    }

    /// Forget requests not yet started (those in flight finish).
    fn clear_pending(&self) {
        let (lock, _) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let ThumbQueue { pending, known, .. } = &mut *q;
        for url in pending.drain(..) {
            known.remove(&url);
        }
    }

    /// Wake parked workers and tell them to exit.
    fn shutdown(&self) {
        let (lock, cvar) = &*self.shared;
        let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
        q.stopped = true;
        q.pending.clear();
        q.known.clear();
        cvar.notify_all();
    }
}

fn thumb_worker(
    shared: &(Mutex<ThumbQueue>, Condvar),
    cache: &thumbs::Cache,
    weak: &Weak<App>,
    on_loaded: OnLoaded,
) {
    let (lock, cvar) = shared;
    loop {
        let url = {
            let mut q = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if q.stopped {
                    return;
                }
                if let Some(url) = q.pending.pop_back() {
                    break url;
                }
                q = cvar.wait(q).unwrap_or_else(PoisonError::into_inner);
            }
        };
        let ok = cache.get_or_fetch(&url).is_some();
        lock.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .known
            .remove(&url);
        let posted = weak.upgrade_in_event_loop(move |_| {
            with_browse(|b| on_loaded(b, &url, ok));
        });
        if posted.is_err() {
            return;
        }
    }
}

pub(crate) fn to_slint(img: &thumbs::Image) -> slint::Image {
    img.to_slint()
}

/// One row of the current result set (no description: it is only needed for search).
#[derive(Clone)]
struct Entry {
    id: String,
    remote_id: String,
    name: String,
    byline: SharedString,
    stats: SharedString,
    /// "Updated 2 days ago", or empty when the catalog has no date.
    updated: SharedString,
    thumb_url: Option<String>,
    version: Option<String>,
    version_label: Option<String>,
    downloadable: bool,
    nsfw: bool,
    hero: Option<String>,
    category: Option<String>,
    /// The registry release this row installs, when the row is one.
    registry: Option<RegistryInstall>,
}

/// What a registry row needs to install: the artifact of the listing's
/// current release and the identity the sidecar records.
#[derive(Clone)]
struct RegistryInstall {
    source: shiv_core::registry::AddedSource,
    listing: shiv_api::NativeListing,
    release: shiv_api::NativeRelease,
    artifact: shiv_api::NativeArtifact,
}

fn format_byline(author: Option<&str>, category: Option<&str>) -> SharedString {
    match (author, category) {
        (Some(a), Some(c)) => format!("{a} \u{b7} {c}").into(),
        (Some(a), None) => a.into(),
        (None, Some(c)) => c.into(),
        (None, None) => SharedString::default(),
    }
}

fn format_stats(downloads: u64, likes: u64) -> SharedString {
    format!(
        "{} downloads \u{b7} {} likes",
        fmt_count(downloads),
        fmt_count(likes)
    )
    .into()
}

fn format_updated(last_updated: Option<&str>, now: i64) -> SharedString {
    last_updated
        .and_then(|u| relative_time(u, now))
        .map(|d| format!("Updated {d}"))
        .unwrap_or_default()
        .into()
}

impl Entry {
    fn from_dto(m: &ModDto) -> Self {
        Self::from_dto_at(m, now_epoch())
    }

    fn from_dto_at(m: &ModDto, now: i64) -> Self {
        Entry {
            thumb_url: thumb_url(m),
            version: m.version().map(str::to_owned),
            version_label: m.version().and_then(short_date).map(str::to_owned),
            downloadable: m.downloadable,
            nsfw: m.is_nsfw,
            hero: m
                .hero
                .as_deref()
                .filter(|h| !h.trim().is_empty())
                .map(str::to_owned),
            category: m
                .category
                .as_deref()
                .filter(|c| !c.trim().is_empty())
                .map(str::to_owned),
            byline: format_byline(m.author.as_deref(), m.category.as_deref()),
            stats: format_stats(m.download_count, m.likes),
            updated: format_updated(m.last_updated(), now),
            id: m.id.clone(),
            remote_id: m.remote_id.clone(),
            name: m.name.clone(),
            registry: None,
        }
    }
}

enum Phase {
    Downloading { progress: f32, text: String },
    Installing,
}

struct Job {
    generation: u64,
    /// The file being downloaded (read by the UI test).
    #[cfg(test)]
    url: String,
    cancel: Arc<AtomicBool>,
    phase: Phase,
}

#[derive(Clone, Copy)]
enum ListItem {
    Catalog(u32),
    Registry(u32),
}

struct ModList {
    catalog: RefCell<Arc<Vec<ModDto>>>,
    catalog_ids: RefCell<Arc<HashMap<String, usize>>>,
    catalog_row_of: RefCell<Vec<u32>>,
    registry_entries: RefCell<Vec<Entry>>,
    registry_by_id: RefCell<HashMap<String, usize>>,
    rows: RefCell<Vec<ListItem>>,
    now_epoch: Cell<i64>,
    pending_thumbs: RefCell<HashMap<String, Vec<usize>>>,
    jobs: RefCell<HashMap<String, Job>>,
    /// Mod id -> generation of the download-list request running for it.
    /// Cancel removes the entry, so its late answer is ignored.
    resolving: RefCell<HashMap<String, u64>>,
    /// Mod id -> generation of the worker still running for it. Survives
    /// Cancel and is cleared only by that worker's `Done`, so Install is
    /// refused until the previous worker has really stopped.
    in_flight: RefCell<HashMap<String, u64>>,
    installed: RefCell<HashSet<String>>,
    /// Installs finished since the last re-read of `installed` started, so a
    /// read that began before them does not drop their badge.
    installed_since: RefCell<HashSet<String>>,
    cache: Arc<thumbs::Cache>,
    loader: ThumbLoader,
    /// NSFW thumbnails are shown unblurred (unless enabled in settings).
    show_nsfw: Cell<bool>,
    /// Blurred copies of NSFW thumbnails, by URL.
    obscured: RefCell<HashMap<String, slint::Image>>,
    notify: ModelNotify,
    /// The mod whose detail page is open (it may be filtered out of the list).
    detail: RefCell<Option<Entry>>,
    detail_local: Cell<bool>,
    /// Change notifications for [`DetailRow`].
    detail_notify: ModelNotify,
}

impl ModList {
    fn set_catalog(&self, catalog: Arc<Vec<ModDto>>, ids: Arc<HashMap<String, usize>>) {
        let len = catalog.len();
        *self.catalog.borrow_mut() = catalog;
        *self.catalog_ids.borrow_mut() = ids;
        let mut map = self.catalog_row_of.borrow_mut();
        map.resize(len, u32::MAX);
        map.fill(u32::MAX);
    }

    fn set_items(&self, catalog_indices: &[usize], registry_entries: Vec<Entry>, now: i64) {
        self.now_epoch.set(now);
        self.pending_thumbs.borrow_mut().clear();
        let mut rows = Vec::with_capacity(catalog_indices.len() + registry_entries.len());
        let mut row_of = self.catalog_row_of.borrow_mut();
        row_of.fill(u32::MAX);
        for &idx in catalog_indices {
            if let (Ok(cidx), Ok(row_idx)) = (u32::try_from(idx), u32::try_from(rows.len()))
                && let Some(slot) = row_of.get_mut(idx)
            {
                *slot = row_idx;
                rows.push(ListItem::Catalog(cidx));
            }
        }
        drop(row_of);
        let mut reg_by_id = HashMap::with_capacity(registry_entries.len());
        for (idx, entry) in registry_entries.iter().enumerate() {
            if let Ok(ridx) = u32::try_from(idx) {
                reg_by_id.insert(entry.id.clone(), rows.len());
                rows.push(ListItem::Registry(ridx));
            }
        }
        *self.registry_entries.borrow_mut() = registry_entries;
        *self.registry_by_id.borrow_mut() = reg_by_id;
        *self.rows.borrow_mut() = rows;
        self.notify.reset();
    }

    fn row_index_of(&self, id: &str) -> Option<usize> {
        if let Some(&cidx) = self.catalog_ids.borrow().get(id)
            && let Some(&ridx) = self.catalog_row_of.borrow().get(cidx)
            && ridx != u32::MAX
        {
            return Some(ridx as usize);
        }
        self.registry_by_id.borrow().get(id).copied()
    }

    /// The list entry for `id`, else the open detail page's (installs keep
    /// working for a mod a new search filtered out).
    fn find(&self, id: &str) -> Option<Entry> {
        let listed = if let Some(&cidx) = self.catalog_ids.borrow().get(id)
            && self
                .catalog_row_of
                .borrow()
                .get(cidx)
                .is_some_and(|&r| r != u32::MAX)
        {
            self.catalog
                .borrow()
                .get(cidx)
                .map(|m| Entry::from_dto_at(m, self.now_epoch.get()))
        } else {
            let ridx = self
                .registry_by_id
                .borrow()
                .get(id)
                .copied()
                .and_then(|row| match self.rows.borrow().get(row).copied() {
                    Some(ListItem::Registry(idx)) => Some(idx as usize),
                    _ => None,
                });
            ridx.and_then(|idx| self.registry_entries.borrow().get(idx).cloned())
        };
        listed.or_else(|| {
            self.detail
                .borrow()
                .as_ref()
                .filter(|e| e.id == id)
                .cloned()
        })
    }

    fn changed(&self, id: &str) {
        if let Some(i) = self.row_index_of(id) {
            self.notify.row_changed(i);
        }
        if self.detail.borrow().as_ref().is_some_and(|e| e.id == id) {
            self.detail_notify.row_changed(0);
        }
    }

    /// The thumbnail as shown: NSFW ones blurred unless the viewer opted in.
    fn display_thumb(&self, url: &str, img: &thumbs::Image, nsfw: bool) -> Option<slint::Image> {
        if !nsfw || self.show_nsfw.get() {
            return Some(img.to_slint());
        }
        if let Some(done) = self.obscured.borrow().get(url) {
            return Some(done.clone());
        }
        // No blurred copy means no thumbnail, never the original.
        let blurred = to_slint(&thumbs::obscured(img)?);
        let mut kept = self.obscured.borrow_mut();
        if kept.len() >= OBSCURED_KEEP {
            kept.clear();
        }
        kept.insert(url.to_owned(), blurred.clone());
        Some(blurred)
    }

    fn set_show_nsfw(&self, show: bool) {
        self.show_nsfw.set(show);
        if show {
            self.obscured.borrow_mut().clear();
        }
        let rows: Vec<usize> = {
            let catalog = self.catalog.borrow();
            let reg = self.registry_entries.borrow();
            self.rows
                .borrow()
                .iter()
                .enumerate()
                .filter(|&(_, item)| match item {
                    ListItem::Catalog(idx) => catalog[*idx as usize].is_nsfw,
                    ListItem::Registry(idx) => reg[*idx as usize].nsfw,
                })
                .map(|(i, _)| i)
                .collect()
        };
        for i in rows {
            self.notify.row_changed(i);
        }
    }

    fn thumb_ready(&self, url: &str) {
        let Some(mut candidates) = self.pending_thumbs.borrow_mut().remove(url) else {
            return;
        };
        candidates.sort_unstable();
        candidates.dedup();
        let len = self.rows.borrow().len();
        for i in candidates {
            if i < len {
                self.notify.row_changed(i);
            }
        }
    }
}

impl ModList {
    fn finish_row(
        &self,
        mut out: ModRow,
        row_idx: Option<usize>,
        id: &str,
        thumb: Option<&str>,
        nsfw: bool,
        downloadable: bool,
    ) -> ModRow {
        if let Some(url) = thumb {
            match self.cache.get(url) {
                Some(img) => {
                    if let Some(img) = self.display_thumb(url, &img, nsfw) {
                        out.thumb = img;
                        out.has_thumb = true;
                    }
                }
                None if !self.cache.has_failed(url) => {
                    if let Some(row) = row_idx {
                        self.pending_thumbs
                            .borrow_mut()
                            .entry(url.to_owned())
                            .or_default()
                            .push(row);
                    }
                    self.loader.request(url);
                }
                None => {}
            }
        }
        if self.resolving.borrow().contains_key(id) {
            out.state = InstallState::Downloading;
            out.progress = -1.0;
            out.progress_text = "Checking files".into();
            return out;
        }
        out.state = match self.jobs.borrow().get(id) {
            Some(job) => match &job.phase {
                Phase::Downloading { progress, text } => {
                    out.progress = *progress;
                    out.progress_text = text.as_str().into();
                    InstallState::Downloading
                }
                Phase::Installing => InstallState::Installing,
            },
            None if self.in_flight.borrow().contains_key(id) => InstallState::Cancelling,
            None if self.installed.borrow().contains(id) => InstallState::Installed,
            None if !downloadable => InstallState::Unavailable,
            None => InstallState::Idle,
        };
        out
    }

    /// A row as shown, with its install state. `with_thumb` also resolves
    /// (or requests) the thumbnail.
    fn row_for(&self, e: &Entry, row_idx: Option<usize>, with_thumb: bool) -> ModRow {
        let out = ModRow {
            id: e.id.as_str().into(),
            name: e.name.as_str().into(),
            byline: e.byline.clone(),
            stats: e.stats.clone(),
            updated: e.updated.clone(),
            nsfw: e.nsfw,
            ..ModRow::default()
        };
        self.finish_row(
            out,
            row_idx,
            &e.id,
            with_thumb.then_some(e.thumb_url.as_deref()).flatten(),
            e.nsfw,
            e.downloadable,
        )
    }

    fn row_for_catalog(&self, row_idx: usize, m: &ModDto) -> ModRow {
        let out = ModRow {
            id: m.id.as_str().into(),
            name: m.name.as_str().into(),
            byline: format_byline(m.author.as_deref(), m.category.as_deref()),
            stats: format_stats(m.download_count, m.likes),
            updated: format_updated(m.last_updated(), self.now_epoch.get()),
            nsfw: m.is_nsfw,
            ..ModRow::default()
        };
        let url = thumb_url(m);
        self.finish_row(
            out,
            Some(row_idx),
            &m.id,
            url.as_deref(),
            m.is_nsfw,
            m.downloadable,
        )
    }
}

impl Model for ModList {
    type Data = ModRow;

    fn row_count(&self) -> usize {
        self.rows.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<ModRow> {
        let item = self.rows.borrow().get(row).copied()?;
        match item {
            ListItem::Catalog(idx) => {
                let catalog = self.catalog.borrow();
                Some(self.row_for_catalog(row, catalog.get(idx as usize)?))
            }
            ListItem::Registry(idx) => {
                let entries = self.registry_entries.borrow();
                Some(self.row_for(entries.get(idx as usize)?, Some(row), true))
            }
        }
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

/// The open detail page's mod as one row, computed by the same code and
/// from the same install state as the list, so both always agree.
struct DetailRow(Rc<ModList>);

impl Model for DetailRow {
    type Data = ModRow;

    fn row_count(&self) -> usize {
        usize::from(self.0.detail.borrow().is_some())
    }

    fn row_data(&self, row: usize) -> Option<ModRow> {
        let detail = self.0.detail.borrow();
        let e = detail.as_ref().filter(|_| row == 0)?;
        let mut out = self.0.row_for(e, None, false);
        if self.0.detail_local.get() {
            out.state = InstallState::Installed;
        }
        Some(out)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.0.detail_notify
    }
}

struct InstallTask {
    mod_id: String,
    file: DownloadFile,
    name: String,
    source_name: String,
    version: Option<String>,
    version_label: Option<String>,
    thumbnail_url: Option<String>,
    nsfw: bool,
    hero: Option<String>,
    category: Option<String>,
    /// Catalog mods snapshot: consulted on the worker thread for installed
    /// mods missing sidecar `(hero, category)` during conflict checks.
    catalog: Option<Arc<Vec<ModDto>>>,
    /// A registry install records the artifact's published checksum, which
    /// the download must match before anything reaches the addons folder.
    published_sha256: Option<String>,
    /// A registry whose artifact URLs expire resolves a fresh one at
    /// download time from here, on the declared API origin.
    resolver: Option<String>,
    /// The registry's declared origins, for the resolver's answer.
    api_origins: Vec<String>,
    download_origins: Vec<String>,
}

impl InstallTask {
    fn catalog(
        mod_id: String,
        file: DownloadFile,
        entry: &Entry,
        catalog: Arc<Vec<ModDto>>,
    ) -> Self {
        InstallTask {
            mod_id,
            file,
            name: entry.name.clone(),
            source_name: "GameBanana".to_owned(),
            version: entry.version.clone(),
            version_label: entry.version_label.clone(),
            thumbnail_url: entry.thumb_url.clone(),
            nsfw: entry.nsfw,
            hero: entry.hero.clone(),
            category: entry.category.clone(),
            catalog: Some(catalog),
            published_sha256: None,
            resolver: None,
            api_origins: Vec::new(),
            download_origins: Vec::new(),
        }
    }

    fn registry(
        source: &shiv_core::registry::AddedSource,
        listing: &shiv_api::NativeListing,
        release: &shiv_api::NativeRelease,
        artifact: &shiv_api::NativeArtifact,
    ) -> Self {
        let file = DownloadFile {
            url: artifact.download_url(),
            name: artifact.filename.clone(),
            size: artifact.size,
            md5_checksum: None,
        };
        InstallTask {
            mod_id: source.mod_id_of(&listing.id),
            file,
            name: listing.title.clone(),
            source_name: source.name.clone(),
            version: Some(release.content_revision.clone()),
            version_label: registry_version_label(listing, release),
            thumbnail_url: listing.thumbnail_url().map(str::to_owned),
            nsfw: listing.nsfw.unwrap_or(false),
            hero: listing.hero.clone(),
            category: listing.content_type.clone(),
            catalog: None,
            published_sha256: artifact.sha256.clone(),
            resolver: artifact.resolver_url.clone(),
            api_origins: source.api_origins(),
            download_origins: source.download_origins(),
        }
    }
}

/// A registry whose artifact URLs expire resolves a fresh one at download
/// time: the resolver document must be a `{"url": ...}` on an API origin,
/// and the URL it names must be on a download origin. The artifact's
/// published checksum still gates the bytes, so a lying resolver cannot
/// smuggle different content in.
fn resolve_registry_download(
    client: &Client,
    resolver: &str,
    api_origins: &[String],
    download_origins: &[String],
) -> Result<String, String> {
    let resolver_url = shiv_api::resolve_url(resolver, resolver);
    if !shiv_api::origin_allowed(&resolver_url, api_origins) {
        return Err(format!(
            "the download resolver is outside the source's API origins: {resolver_url}"
        ));
    }
    let served: shiv_api::ResolvedDownload = shiv_api::from_json_bytes(
        &client
            .fetch_json_bytes(&resolver_url)
            .map_err(|e| e.to_string())?,
    )?;
    let fresh = served
        .url
        .filter(|u| !u.trim().is_empty())
        .ok_or("the download resolver served no URL")?;
    let download_url = shiv_api::resolve_url(&resolver_url, &fresh);
    if !shiv_api::origin_allowed(&download_url, download_origins) {
        return Err(format!(
            "the resolved download is outside the source's download origins: {download_url}"
        ));
    }
    Ok(download_url)
}

struct InstalledDone {
    trust: shiv_core::registry::DownloadTrust,
    updated: bool,
    from_version: Option<String>,
    to_version: Option<String>,
    source: String,
    addons_dir: PathBuf,
}

enum Update {
    Progress {
        progress: f32,
        text: String,
        done: u64,
        total: Option<u64>,
    },
    Installing,
    /// A fresh install replaces the same hero's thing as these enabled mods
    /// (`(mod id, name)`); the user is asked what to do about them.
    Conflicts {
        new_name: String,
        with: Vec<(String, String)>,
    },
    Done(Result<InstalledDone, Failure>),
}

enum Failure {
    Cancelled,
    Message(String),
}

/// Where the game is: injectable so tests never touch the real install.
pub(crate) type Locate = Arc<dyn Fn() -> Result<GamePaths, GameError> + Send + Sync>;

/// Worker body: download an archive/file and install it into `addons`.
#[allow(
    clippy::cast_precision_loss,
    reason = "the percent step is at most 100, exact in f32, for Slint's progress"
)]
fn run_install(
    client: &Client,
    locate: &Locate,
    mut task: InstallTask,
    cancel: &AtomicBool,
    mut post: impl FnMut(Update),
) -> Result<InstalledDone, Failure> {
    let msg = Failure::Message;
    let paths = locate().map_err(|e| msg(game_error_text(&e)))?;
    // Checked before downloading too, so a long download is not wasted.
    if crate::game_running() {
        return Err(msg(install_error_text(&InstallError::GameRunning)));
    }
    let file = task.file.clone();
    let dir = tempfile::Builder::new()
        .prefix("shiv-download-")
        .tempdir()
        .map_err(|e| msg(format!("Could not create a temporary folder: {e}")))?;
    let dest = dir.path().join("archive");
    let size_hint = file.size.filter(|s| *s > 0);
    let mut last_step = u64::MAX;
    let mut download_url = file.url.clone();
    if let Some(resolver) = task.resolver.take() {
        if cancel.load(Ordering::Relaxed) {
            return Err(Failure::Cancelled);
        }
        download_url =
            resolve_registry_download(client, &resolver, &task.api_origins, &task.download_origins)
                .map_err(msg)?;
        task.file.url.clone_from(&download_url);
    }
    let fetched = client.fetch_cancellable(
        &download_url,
        &dest,
        cancel,
        |done, total| {
            let total = total.or(size_hint).filter(|t| *t > 0);
            let step = match total {
                Some(t) => done.saturating_mul(100) / t,
                None => done / 1_000_000,
            };
            if step == last_step {
                return;
            }
            last_step = step;
            let (progress, text) = match total {
                Some(_) => (step.min(100) as f32 / 100.0, format!("{}%", step.min(100))),
                None => (-1.0, fmt_mb(done)),
            };
            post(Update::Progress {
                progress,
                text,
                done,
                total,
            });
        },
        None,
    );
    match fetched {
        Err(ApiError::Cancelled) => return Err(Failure::Cancelled),
        Err(e) => return Err(msg(format!("Download failed: {e}"))),
        Ok(()) => {}
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    let trust = shiv_core::registry::check_download(
        &dest,
        task.published_sha256.as_deref(),
        task.file.md5_checksum.as_deref(),
    )
    .map_err(|e| msg(e.to_string()))?;
    install_downloaded_archive(&dest, &paths, task, trust, cancel, post)
}

/// Worker body: install a downloaded archive under the install lock, check for
/// sidecar conflicts on fresh installs, and return Activity metadata.
fn install_downloaded_archive(
    dest: &Path,
    paths: &GamePaths,
    mut task: InstallTask,
    trust: shiv_core::registry::DownloadTrust,
    cancel: &AtomicBool,
    mut post: impl FnMut(Update),
) -> Result<InstalledDone, Failure> {
    let msg = Failure::Message;
    post(Update::Installing);
    let guard = install::InstallGuard::acquire(&paths.addons).map_err(|e| msg(e.to_string()))?;
    // Cancel may have been pressed while waiting for another install.
    if cancel.load(Ordering::Relaxed) {
        return Err(Failure::Cancelled);
    }
    // Only a first install asks about conflicts: an update of a mod the user
    // already chose to keep next to another must not ask again.
    let prior = sidecar::read(&paths.addons, &task.mod_id).ok().flatten();
    let updated = prior.is_some();
    let from_version = prior.and_then(|s| s.version_label.or(s.version));
    let to_version = task.version_label.clone().or_else(|| task.version.clone());
    let source = task.source_name;
    let fresh = !updated;
    let catalog = task.catalog.take();
    let (mod_id, name) = (task.mod_id.clone(), task.name.clone());
    let meta = ModMeta {
        mod_id: task.mod_id,
        name: task.name,
        version: task.version,
        version_label: task.version_label,
        thumbnail_url: task.thumbnail_url,
        nsfw: task.nsfw,
        hero: task.hero,
        category: task.category,
    };
    install::install_with_cancel(
        dest,
        meta,
        paths,
        crate::game_running,
        cancel,
        guard.permit(),
    )
    .map_err(|e| match e {
        InstallError::Cancelled => Failure::Cancelled,
        other => msg(install_error_text(&other)),
    })?;
    if trust == shiv_core::registry::DownloadTrust::Unverified {
        let _ = sidecar::mark_unverified(&paths.addons, &mod_id);
    }
    if fresh {
        let mods = sidecar::group(&paths.addons);
        let kinds = installed_catalog_kinds(&mods, catalog.as_deref());
        let with = sidecar::conflicts_with(&mods, &mod_id, |id| kinds.get(id).cloned());
        if !with.is_empty() {
            post(Update::Conflicts {
                new_name: name,
                with,
            });
        }
    }
    Ok(InstalledDone {
        trust,
        updated,
        from_version,
        to_version,
        source,
        addons_dir: paths.addons.clone(),
    })
}

/// Worker body: extract `(hero, category)` only for installed mods missing sidecar `hero`.
fn installed_catalog_kinds(
    mods: &[sidecar::InstalledMod],
    catalog: Option<&Vec<ModDto>>,
) -> HashMap<String, (Option<String>, Option<String>)> {
    let Some(catalog) = catalog else {
        return HashMap::new();
    };
    let needed: HashSet<&str> = mods
        .iter()
        .filter_map(|m| m.sidecar.as_ref())
        .filter(|s| s.hero.is_none())
        .map(|s| s.mod_id.as_str())
        .collect();
    if needed.is_empty() {
        return HashMap::new();
    }
    catalog
        .iter()
        .filter(|m| m.hero.is_some() && needed.contains(m.id.as_str()))
        .map(|m| (m.id.clone(), (m.hero.clone(), m.category.clone())))
        .collect()
}

/// Worker body: mod ids with a sidecar in `addons`; empty when the game is not found.
fn installed_ids(locate: &Locate) -> HashSet<String> {
    let Ok(paths) = locate() else {
        return HashSet::new();
    };
    sidecar::group(&paths.addons)
        .into_iter()
        .filter_map(|m| m.sidecar.map(|s| s.mod_id))
        .collect()
}

/// The registry rows Browse shows, per added source: one per listing its
/// catalog does not mark removed. A listing that cannot be installed (not
/// available yet, no release, or refused) is still a row, marked "No
/// download" with the reason, so a source never loses a mod silently. A
/// failed registry shows nothing here; its error is the Sources banner.
fn registry_entries() -> Vec<(shiv_core::registry::AddedSource, Vec<Entry>)> {
    crate::sources::catalogs()
        .into_iter()
        .map(|(source, listings)| {
            let entries = listings
                .into_iter()
                .filter(|l| !l.removed)
                .map(|l| registry_entry(&source, l))
                .collect();
            (source, entries)
        })
        .collect()
}

/// Why a listing Browse shows cannot be installed.
fn unavailable_reason(listing: &shiv_api::NativeListing) -> String {
    if let Some(problem) = &listing.problem {
        format!("Refused: {problem}")
    } else if !listing.available {
        "Not available yet".to_owned()
    } else {
        "No downloadable release".to_owned()
    }
}

/// A listing Browse shows but cannot install: its title and the reason.
fn unavailable_entry(
    source: &shiv_core::registry::AddedSource,
    listing: &shiv_api::NativeListing,
) -> Entry {
    let name = if listing.title.is_empty() {
        listing.id.clone()
    } else {
        listing.title.clone()
    };
    Entry {
        id: source.mod_id_of(&listing.id),
        remote_id: String::new(),
        name,
        byline: format!(
            "{} \u{b7} {}",
            source.name,
            listing.author.as_deref().unwrap_or("unknown author")
        )
        .into(),
        stats: unavailable_reason(listing).into(),
        updated: SharedString::default(),
        thumb_url: listing.thumbnail_url().map(str::to_owned),
        version: None,
        version_label: None,
        downloadable: false,
        nsfw: listing.nsfw.unwrap_or(false),
        hero: listing.hero.clone(),
        category: listing.content_type.clone(),
        registry: None,
    }
}

fn registry_version_label(
    listing: &shiv_api::NativeListing,
    release: &shiv_api::NativeRelease,
) -> Option<String> {
    release
        .version
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            release
                .published_at
                .as_deref()
                .or(listing.updated_at.as_deref())
                .and_then(short_date)
                .map(str::to_owned)
        })
}

fn registry_entry(
    source: &shiv_core::registry::AddedSource,
    listing: shiv_api::NativeListing,
) -> Entry {
    let installable = listing.installable();
    let (Some(release), true) = (listing.release.clone(), installable) else {
        return unavailable_entry(source, &listing);
    };
    let Some(artifact) = release.artifacts.first().cloned() else {
        return unavailable_entry(source, &listing);
    };
    let updated = listing
        .updated_at
        .as_deref()
        .and_then(|u| relative_time(u, now_epoch()))
        .map(|d| format!("Updated {d}"))
        .unwrap_or_default();
    let version = Some(release.content_revision.clone());
    let version_label = registry_version_label(&listing, &release);
    let nsfw = listing.nsfw.unwrap_or(false);
    let install = RegistryInstall {
        source: source.clone(),
        listing,
        release,
        artifact,
    };
    let (listing, install_release) = (&install.listing, &install.release);
    Entry {
        id: source.mod_id_of(&listing.id),
        remote_id: String::new(),
        name: listing.title.clone(),
        byline: format!(
            "{} \u{b7} {}",
            source.name,
            listing.author.as_deref().unwrap_or("unknown author")
        )
        .into(),
        stats: install_release
            .version
            .clone()
            .unwrap_or_else(|| install_release.id.clone())
            .into(),
        updated: updated.into(),
        thumb_url: listing.thumbnail_url().map(str::to_owned),
        version,
        version_label,
        downloadable: true,
        nsfw,
        hero: listing.hero.clone(),
        category: listing.content_type.clone(),
        registry: Some(install),
    }
}

/// Whether NSFW images are shown unblurred (the Browse switch; shared with
/// Installed). False before Browse is attached.
pub(crate) fn show_nsfw() -> bool {
    let mut out = false;
    with_browse(|b| out = b.list.show_nsfw.get());
    out
}

/// Set `Show NSFW` directly (startup preference or Settings switch).
pub(crate) fn set_show_nsfw(show: bool) {
    let mut changed = false;
    with_browse(|b| {
        if b.list.show_nsfw.get() != show {
            changed = true;
            b.list.set_show_nsfw(show);
            b.with_state(|s| s.set_show_nsfw(show));
            b.detail_images_changed();
        }
    });
    if changed {
        crate::installed::nsfw_changed();
    }
}

/// Whether the loaded catalog marks `id` NSFW; `None` when no catalog has
/// loaded (or Browse is not attached).
pub(crate) fn catalog_nsfw(id: &str) -> Option<bool> {
    let mut out = None;
    with_browse(|b| out = b.nsfw_ids.borrow().as_ref().map(|ids| ids.contains(id)));
    out
}

/// The catalog's current file version of `id`; `None` when no catalog has
/// loaded or it does not list the mod.
pub(crate) fn catalog_version(id: &str) -> Option<String> {
    let mut out = None;
    with_browse(|b| {
        out = b
            .with_catalog_mod(id, |m| m.version().map(str::to_owned))
            .flatten();
    });
    out
}

/// Human-readable release date/version of a GameBanana catalog mod.
pub(crate) fn catalog_version_label(id: &str) -> Option<String> {
    let mut out = None;
    with_browse(|b| {
        out = b
            .with_catalog_mod(id, |m| m.version().and_then(short_date).map(str::to_owned))
            .flatten();
    });
    out
}

/// The catalog's `(author, description)` of `id`, for the Installed card.
pub(crate) fn catalog_about(id: &str) -> Option<(Option<String>, Option<String>)> {
    let mut out = None;
    with_browse(|b| {
        out = b.with_catalog_mod(id, |m| (m.author.clone(), m.description.clone()));
    });
    out
}

/// The catalog's `(hero, category)` of `id`.
pub(crate) fn catalog_kind(id: &str) -> Option<(Option<String>, Option<String>)> {
    let mut out = None;
    with_browse(|b| {
        out = b.with_catalog_mod(id, |m| (m.hero.clone(), m.category.clone()));
    });
    out
}

/// Snapshot of `mod_id -> (GameBanana submission id, is_audio)` for worker threads
/// (which cannot read the UI thread's `BROWSE` `thread_local!`).
pub(crate) fn catalog_remote_map() -> HashMap<String, (String, bool)> {
    let mut out = HashMap::new();
    with_browse(|b| {
        let catalog = b.catalog.borrow();
        out = catalog
            .iter()
            .filter(|m| !m.remote_id.is_empty() && m.remote_id.bytes().all(|b| b.is_ascii_digit()))
            .map(|m| (m.id.clone(), (m.remote_id.clone(), m.is_audio)))
            .collect();
    });
    out
}

/// Snapshot of `GameBanana submission id -> Shiv mod_id` for import workers.
pub(crate) fn catalog_submission_map() -> HashMap<String, String> {
    let mut out = HashMap::new();
    with_browse(|b| {
        let catalog = b.catalog.borrow();
        out = catalog
            .iter()
            .filter(|m| !m.remote_id.is_empty())
            .map(|m| (m.remote_id.clone(), m.id.clone()))
            .collect();
    });
    out
}

/// Open the catalog page of the `GameBanana` submission `(remote_id, audio)`
/// — what a pasted mod page link names — from screen `from`. False when the
/// catalog carries no such mod (not loaded, or removed).
pub(crate) fn show_detail_for_submission(remote_id: &str, audio: bool, from: Screen) -> bool {
    let mut shown = false;
    with_browse(|b| {
        if !b.gamebanana_enabled.get() {
            return;
        }
        let id = b
            .catalog
            .borrow()
            .iter()
            .find(|m| m.remote_id == remote_id && m.is_audio == audio)
            .map(|m| m.id.clone());
        // The catalog borrow ends with the statement above; opening the
        // page takes it again.
        if let Some(id) = id {
            shown = b.show_detail_from(&id, from);
        }
    });
    shown
}

/// Open the detail page of a loaded custom-registry mod whose published
/// artifact or release-history URL matches `url`, from screen `from`.
pub(crate) fn show_detail_for_registry_url(url: &str, from: Screen) -> bool {
    let target = url.trim();
    if target.is_empty() {
        return false;
    }
    let matched_id = registry_entries().into_iter().find_map(|(_, entries)| {
        entries.into_iter().find_map(|entry| {
            let install = entry.registry?;
            let listing = &install.listing;
            let matches_history = listing
                .release_history_url
                .as_deref()
                .is_some_and(|u| u == target);
            let matches_artifact = listing.release.as_ref().is_some_and(|rel| {
                rel.artifacts.iter().any(|a| {
                    a.url == target || a.resolver_url.as_deref().is_some_and(|u| u == target)
                })
            });
            (matches_history || matches_artifact).then_some(entry.id)
        })
    });
    let Some(id) = matched_id else {
        return false;
    };
    let mut shown = false;
    with_browse(|b| shown = b.show_detail_from(&id, from));
    shown
}

/// Whether a catalog has loaded: it is empty until then, so the install
/// dialog can say "still loading" instead of "not in the catalog".
pub(crate) fn catalog_loaded() -> bool {
    let mut loaded = false;
    with_browse(|b| loaded = !b.catalog.borrow().is_empty());
    loaded
}

/// Notify Browse that the built-in GameBanana source was toggled on or off.
pub(crate) fn set_gamebanana_enabled(enabled: bool) {
    with_browse(|b| b.set_gamebanana_enabled(enabled));
}

/// Whether the built-in GameBanana catalog is enabled.
pub(crate) fn gamebanana_enabled() -> bool {
    let mut enabled = true;
    with_browse(|b| enabled = b.gamebanana_enabled.get());
    enabled
}

/// Start an update of an installed mod (the Installed screen's Update button).
pub(crate) fn update_mod(id: &str) {
    with_browse(|b| b.install(id));
}

/// Whether `id` currently has a download lookup, picker, or install job open.
pub(crate) fn is_updating(id: &str) -> bool {
    let mut active = false;
    with_browse(|b| {
        active = b.busy(id) || b.picker.borrow().as_ref().is_some_and(|(p, _)| p == id);
    });
    active
}

/// Rebuild the list with the registries' current catalogs: the Sources
/// screen reloaded them.
pub(crate) fn refresh_sources() {
    with_browse(|b| b.refresh());
    crate::clipboard::on_catalog_loaded();
}

/// Cancel a running install (from the Downloads screen).
pub(crate) fn cancel_install(id: &str) {
    with_browse(|b| b.cancel(id));
}

/// Start an install again (from the Downloads screen).
pub(crate) fn retry_install(id: &str) {
    with_browse(|b| b.install(id));
}

/// Re-read which mods are installed, so Install comes back after an
/// uninstall elsewhere: called when Browse is shown and after Installed's
/// toggles and uninstalls.
pub(crate) fn refresh_installed() {
    with_browse(|b| b.refresh_installed());
}

pub struct Browse {
    weak: Weak<App>,
    locate: Locate,
    client: Arc<Client>,
    list: Rc<ModList>,
    catalog: RefCell<Arc<Vec<ModDto>>>,
    query_index: RefCell<Arc<CatalogIndex>>,
    /// `mod_id -> index in catalog` for O(1) lookups.
    catalog_index: RefCell<Arc<HashMap<String, usize>>>,
    /// Ids the loaded catalog marks NSFW; `None` until it has loaded.
    nsfw_ids: RefCell<Option<HashSet<String>>>,
    categories: RefCell<Vec<String>>,
    /// The source the list is narrowed to (remembered across restarts).
    source: RefCell<source_filter::SourceKey>,
    /// The user picked a source this run: the remembered one, read in the
    /// background, no longer applies.
    source_chosen: Cell<bool>,
    /// Whether the built-in GameBanana catalog is enabled.
    gamebanana_enabled: Cell<bool>,
    /// The user toggled GameBanana this session: startup read no longer applies.
    gamebanana_toggled: Cell<bool>,
    /// The source dropdown's keys, index-aligned with its labels.
    source_keys: RefCell<Vec<source_filter::SourceKey>>,
    source_writer: crate::SerialWriter,
    /// Heroes in the catalog, in the order of `hero_model`.
    heroes: RefCell<Vec<String>>,
    hero_model: Rc<VecModel<HeroOption>>,
    query: RefCell<ModQuery>,
    load_generation: Cell<u64>,
    installed_generation: Cell<u64>,
    next_job: Cell<u64>,
    /// The open download picker: the mod and its files.
    picker: RefCell<Option<(String, Vec<DownloadFile>)>>,
    search_timer: Timer,
    this: RefCell<RcWeak<Browse>>,
    /// The open detail page's gallery and link.
    detail: RefCell<Option<Detail>>,
    gallery_cache: Arc<thumbs::Cache>,
    gallery: RefCell<Option<ThumbLoader>>,
    /// Opens a web link (blocking, on a worker); replaced in tests.
    opener: RefCell<Opener>,
}

impl Drop for Browse {
    fn drop(&mut self) {
        self.list.loader.shutdown();
        if let Some(gallery) = self.gallery.get_mut().take() {
            gallery.shutdown();
        }
    }
}

type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// State of the open detail page beyond its text (which lives in Slint).
struct Detail {
    nsfw: bool,
    images: Vec<GalleryImage>,
    index: usize,
    /// The mod's page, when it is an https link.
    link: Option<String>,
    /// The author's support page, when it is on a known host.
    donation: Option<String>,
    /// Strip thumbnails, one per image.
    thumbs: Rc<VecModel<GalleryThumb>>,
    /// Blurred large images (NSFW with Show NSFW off), by URL.
    obscured: HashMap<String, slint::Image>,
}

/// Wire the Browse screen to `app` and start loading the catalog.
pub fn attach(app: &App, api_url: &str) -> Arc<thumbs::Cache> {
    let locate: Locate = Arc::new(crate::locate_game);
    attach_with(app, api_url, &locate)
}

/// [`attach`] with an injectable game location, so tests install into a
/// throwaway folder instead of the real one.
pub(crate) fn attach_with(app: &App, api_url: &str, locate: &Locate) -> Arc<thumbs::Cache> {
    let weak = app.as_weak();
    let cache = Arc::new(thumbs::Cache::new(THUMB_BUDGET));
    let list = Rc::new(ModList {
        catalog: RefCell::new(Arc::new(Vec::new())),
        catalog_ids: RefCell::new(Arc::new(HashMap::new())),
        catalog_row_of: RefCell::new(Vec::new()),
        registry_entries: RefCell::new(Vec::new()),
        registry_by_id: RefCell::new(HashMap::new()),
        rows: RefCell::new(Vec::new()),
        now_epoch: Cell::new(0),
        pending_thumbs: RefCell::new(HashMap::new()),
        jobs: RefCell::new(HashMap::new()),
        resolving: RefCell::new(HashMap::new()),
        in_flight: RefCell::new(HashMap::new()),
        installed: RefCell::new(HashSet::new()),
        installed_since: RefCell::new(HashSet::new()),
        loader: ThumbLoader::start(
            &cache,
            &weak,
            "shiv-thumb",
            THUMB_WORKERS,
            THUMB_QUEUE,
            |b, url, ok| {
                if ok {
                    b.list.thumb_ready(url);
                }
                // A failure matters to the strip too: it falls back from the
                // small variant to the full image, which needs a refresh.
                b.strip_ready(url);
            },
        ),
        cache: cache.clone(),
        show_nsfw: Cell::new(false),
        obscured: RefCell::new(HashMap::new()),
        notify: ModelNotify::default(),
        detail: RefCell::new(None),
        detail_local: Cell::new(false),
        detail_notify: ModelNotify::default(),
    });
    let gallery_cache = Arc::new(thumbs::Cache::fetching(
        GALLERY_BUDGET,
        thumbs::Shape::Fit(GALLERY_BOX.0, GALLERY_BOX.1),
    ));
    let browse = Rc::new(Browse {
        weak: weak.clone(),
        locate: locate.clone(),
        client: Arc::new(Client::new(api_url)),
        list: list.clone(),
        nsfw_ids: RefCell::new(None),
        catalog: RefCell::new(Arc::new(Vec::new())),
        query_index: RefCell::new(Arc::new(CatalogIndex::default())),
        catalog_index: RefCell::new(Arc::new(HashMap::new())),
        categories: RefCell::new(Vec::new()),
        heroes: RefCell::new(Vec::new()),
        hero_model: Rc::new(VecModel::default()),
        query: RefCell::new(ModQuery {
            page_size: usize::MAX,
            ..ModQuery::default()
        }),
        source: RefCell::new(source_filter::SourceKey::All),
        source_chosen: Cell::new(false),
        gamebanana_enabled: Cell::new(true),
        gamebanana_toggled: Cell::new(false),
        source_keys: RefCell::new(Vec::new()),
        source_writer: crate::SerialWriter::new(),
        load_generation: Cell::new(0),
        installed_generation: Cell::new(0),
        next_job: Cell::new(0),
        picker: RefCell::new(None),
        search_timer: Timer::default(),
        this: RefCell::new(RcWeak::new()),
        detail: RefCell::new(None),
        gallery: RefCell::new(None),
        gallery_cache,
        opener: RefCell::new(Arc::new(crate::open_system_link)),
    });
    *browse.this.borrow_mut() = Rc::downgrade(&browse);
    BROWSE.with(|cell| *cell.borrow_mut() = Some(browse.clone()));

    let state = app.global::<BrowseState>();
    let sorts: Vec<SharedString> = SORTS.iter().map(|(label, _)| (*label).into()).collect();
    state.set_sorts(ModelRc::new(VecModel::from(sorts)));
    state.set_categories(ModelRc::new(VecModel::from(vec![SharedString::from(
        ALL_CATEGORIES,
    )])));
    state.set_mods(ModelRc::from(list.clone()));
    state.set_heroes(ModelRc::from(browse.hero_model.clone()));
    crate::detail_tabs::attach(app);
    state.set_detail_row(ModelRc::new(DetailRow(list)));
    wire_callbacks(&state);

    spawn_source_load(weak);
    cache
}

fn spawn_source_load(weak: Weak<App>) {
    crate::spawn_worker(
        "shiv-load-source",
        || {
            (
                source_filter::load(),
                source_filter::load_gamebanana_enabled(),
            )
        },
        move |res| {
            let (key, gb_enabled) = res.unwrap_or((source_filter::SourceKey::All, true));
            let _ = weak.upgrade_in_event_loop(move |_| {
                with_browse(|b| b.source_loaded(key, gb_enabled));
            });
        },
    );
}

fn wire_callbacks(state: &BrowseState<'_>) {
    let handle = |f: fn(&Rc<Browse>)| move || with_browse(f);
    state.on_search_edited(|text| with_browse(|b| b.search_edited(text.as_str())));
    state.on_sort_selected(|i| with_browse(|b| b.sort_selected(i)));
    state.on_category_selected(|i| with_browse(|b| b.category_selected(i)));
    state.on_source_selected(|i| with_browse(|b| b.source_selected(i)));
    state.on_author_selected(|| with_browse(|b| b.author_selected()));
    state.on_author_filter_cleared(|| with_browse(|b| b.author_filter_cleared()));
    state.on_open_donation(|| with_browse(|b| b.open_donation()));
    state.on_hero_toggled(|i| with_browse(|b| b.hero_toggled(i)));
    state.on_heroes_cleared(|| with_browse(|b| b.heroes_cleared()));
    state.on_retry(handle(|b| {
        if b.gamebanana_enabled.get() {
            b.load();
        } else {
            b.refresh_installed();
            b.refresh();
        }
    }));
    state.on_install(|id| with_browse(|b| b.install(id.as_str())));
    state.on_cancel(|id| with_browse(|b| b.cancel(id.as_str())));
    state.on_pick_download(|i| with_browse(|b| b.pick_download(i)));
    state.on_cancel_pick(handle(|b| {
        if let Some((id, _)) = b.close_picker() {
            crate::installed::transfer_changed(&id);
        }
    }));
    state.on_dismiss_banner(handle(|b| b.set_banner("")));
    state.on_shown(refresh_installed);
    state.on_toggle_nsfw(|| {
        let mut next = false;
        with_browse(|b| next = !b.list.show_nsfw.get());
        set_show_nsfw(next);
    });
    state.on_open_detail(|id| with_browse(|b| b.open_detail(id.as_str())));
    state.on_close_detail(handle(|b| b.close_detail()));
    state.on_gallery_select(|i| {
        with_browse(|b| {
            if let Ok(i) = usize::try_from(i) {
                b.show_image(i);
            }
        });
    });
    state.on_gallery_step(|delta| with_browse(|b| b.gallery_step(delta)));
    state.on_open_link(handle(|b| b.open_link()));
}

struct PreparedCatalog {
    mods: Arc<Vec<ModDto>>,
    query_index: Arc<CatalogIndex>,
    categories: Vec<String>,
    heroes: Vec<String>,
    nsfw_ids: HashSet<String>,
    id_map: Arc<HashMap<String, usize>>,
}

/// Worker body: precompute search corpus, sort orders, facets, and id maps off
/// the Slint event loop.
fn prepare_catalog(mods: Vec<ModDto>) -> PreparedCatalog {
    let query_index = Arc::new(CatalogIndex::build(&mods));
    let cats = categories(&mods);
    let hero_list = heroes(&mods);
    let nsfw_ids = mods
        .iter()
        .filter(|m| m.is_nsfw)
        .map(|m| m.id.clone())
        .collect();
    let id_map = Arc::new(
        mods.iter()
            .enumerate()
            .map(|(i, m)| (m.id.clone(), i))
            .collect(),
    );
    PreparedCatalog {
        mods: Arc::new(mods),
        query_index,
        categories: cats,
        heroes: hero_list,
        nsfw_ids,
        id_map,
    }
}

impl Browse {
    fn with_state(&self, f: impl FnOnce(&BrowseState<'_>)) {
        if let Some(app) = self.weak.upgrade() {
            f(&app.global::<BrowseState>());
        }
    }

    fn set_banner(&self, text: &str) {
        self.with_state(|s| s.set_banner_text(text.into()));
    }

    fn load(&self) {
        // Retry also retries thumbnails that failed while offline.
        self.list.cache.clear_failed();
        let generation = self.load_generation.get() + 1;
        self.load_generation.set(generation);
        self.with_state(|s| {
            s.set_load_state(LoadState::Loading);
            s.set_summary("".into());
        });
        let client = self.client.clone();
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let started = crate::spawn_worker(
            "shiv-catalog",
            move || {
                let result = client
                    .list_mods()
                    .map(prepare_catalog)
                    .map_err(|e| catalog_error_text(&e));
                (result, installed_ids(&locate))
            },
            move |result| {
                let (result, installed) = result.unwrap_or_else(|text| (Err(text), HashSet::new()));
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_browse(|b| b.loaded(generation, result, installed));
                });
            },
        );
        if !started {
            self.fail_load("Could not start a background thread.".into());
        }
    }

    fn refresh_installed(&self) {
        if self.weak.upgrade().is_none() {
            return;
        }
        let generation = self.installed_generation.get() + 1;
        self.installed_generation.set(generation);
        self.list.installed_since.borrow_mut().clear();
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        crate::spawn_worker(
            "shiv-installed-ids",
            move || installed_ids(&locate),
            move |result| {
                // A failed read keeps the badges as they are.
                if let Ok(ids) = result {
                    let _ = weak.upgrade_in_event_loop(move |_| {
                        with_browse(|b| b.installed_read(generation, ids));
                    });
                }
            },
        );
    }

    fn installed_read(&self, generation: u64, mut ids: HashSet<String>) {
        if generation != self.installed_generation.get() {
            return;
        }
        ids.extend(self.list.installed_since.borrow_mut().drain());
        let old = std::mem::replace(&mut *self.list.installed.borrow_mut(), ids);
        let changed: Vec<usize> = {
            let now = self.list.installed.borrow();
            let catalog = self.list.catalog.borrow();
            let reg = self.list.registry_entries.borrow();
            self.list
                .rows
                .borrow()
                .iter()
                .enumerate()
                .filter(|&(_, item)| {
                    let id = match item {
                        ListItem::Catalog(idx) => catalog[*idx as usize].id.as_str(),
                        ListItem::Registry(idx) => reg[*idx as usize].id.as_str(),
                    };
                    old.contains(id) != now.contains(id)
                })
                .map(|(i, _)| i)
                .collect()
        };
        for i in changed {
            self.list.notify.row_changed(i);
        }
        if let Some(detail) = self.list.detail.borrow().as_ref() {
            self.list.detail_notify.row_changed(0);
            if !self.list.detail_local.get() {
                let installed = self.list.installed.borrow().contains(&detail.id);
                crate::detail_tabs::set_installed_state(&detail.id, installed);
            }
        }
    }

    fn fail_load(&self, text: String) {
        crate::log::line(format_args!("catalog load failed: {text}"));
        self.with_state(|s| {
            s.set_error_text(text.into());
            s.set_load_state(LoadState::Failed);
        });
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for the category index"
    )]
    fn loaded(
        &self,
        generation: u64,
        result: Result<PreparedCatalog, String>,
        installed: HashSet<String>,
    ) {
        if generation != self.load_generation.get() || !self.gamebanana_enabled.get() {
            return;
        }
        let prepared = match result {
            Ok(prepared) => prepared,
            Err(text) => return self.fail_load(text),
        };
        if prepared.mods.is_empty() {
            return self.fail_load(
                "The mod service returned an empty catalog. Try again in a moment.".into(),
            );
        }
        let cats = prepared.categories;
        let previous = self.query.borrow().category.clone();
        let index = previous
            .as_ref()
            .and_then(|p| cats.iter().position(|c| c == p))
            .map_or(0, |i| i + 1);
        if index == 0 {
            self.query.borrow_mut().category = None;
        }
        let mut labels: Vec<SharedString> = vec![ALL_CATEGORIES.into()];
        labels.extend(cats.iter().map(|c| SharedString::from(c.as_str())));
        *self.categories.borrow_mut() = cats;
        let hero_list = prepared.heroes;
        self.query
            .borrow_mut()
            .heroes
            .retain(|s| hero_list.iter().any(|h| h.eq_ignore_ascii_case(s)));
        *self.heroes.borrow_mut() = hero_list;
        self.sync_heroes();
        *self.nsfw_ids.borrow_mut() = Some(prepared.nsfw_ids);
        *self.catalog_index.borrow_mut() = prepared.id_map.clone();
        *self.query_index.borrow_mut() = prepared.query_index;
        *self.catalog.borrow_mut() = prepared.mods.clone();
        self.list.set_catalog(prepared.mods, prepared.id_map);
        let mut merged_installed = installed;
        merged_installed.extend(self.list.installed_since.borrow().iter().cloned());
        *self.list.installed.borrow_mut() = merged_installed;
        // Update Installed rows that predate per-sidecar NSFW flags.
        crate::installed::nsfw_changed();
        self.with_state(|s| {
            s.set_categories(ModelRc::new(VecModel::from(labels)));
            s.set_category_index(index as i32);
            s.set_load_state(LoadState::Ready);
        });
        self.refresh();
        crate::clipboard::on_catalog_loaded();
        #[cfg(any(debug_assertions, feature = "dev-probe"))]
        dev_probe::catalog_loaded();
    }

    fn with_catalog_mod<R>(&self, id: &str, f: impl FnOnce(&ModDto) -> R) -> Option<R> {
        let idx = *self.catalog_index.borrow().get(id)?;
        let catalog = self.catalog.borrow();
        catalog.get(idx).map(f)
    }

    /// Re-run the query over the catalog and replace the list.
    fn refresh(&self) {
        let gb_enabled = self.gamebanana_enabled.get();
        let catalog = self.catalog.borrow();
        let mut key = self.source.borrow().clone();
        if !gb_enabled && key == source_filter::SourceKey::Catalog {
            key = source_filter::SourceKey::All;
        }
        if let source_filter::SourceKey::Added { origin, source_id } = &key
            && crate::sources::is_source_disabled(origin, source_id)
        {
            *self.source.borrow_mut() = source_filter::SourceKey::All;
            key = source_filter::SourceKey::All;
        }
        let registry = registry_entries();
        let options = source_filter::Options::new(
            catalog.len(),
            &registry
                .iter()
                .map(|(s, e)| (s.clone(), e.len()))
                .collect::<Vec<_>>(),
            &key,
            gb_enabled,
        );
        let now = now_epoch();
        let mut total = if gb_enabled { catalog.len() } else { 0 };
        let catalog_indices = if gb_enabled && key.shows_catalog() {
            self.query_index
                .borrow()
                .query(&catalog, &self.query.borrow())
        } else {
            Vec::new()
        };
        drop(catalog);
        let mut reg_entries = Vec::new();
        let search = self.query.borrow().search.as_deref().map(str::to_lowercase);
        for (source, mods) in registry {
            total += mods.len();
            if key.shows_source(&source) {
                reg_entries.extend(mods.into_iter().filter(|e| {
                    search.as_deref().is_none_or(|q| {
                        e.name.to_lowercase().contains(q.trim())
                            || e.byline.to_lowercase().contains(q.trim())
                    })
                }));
            }
        }
        let shown = catalog_indices.len() + reg_entries.len();
        self.list.set_items(&catalog_indices, reg_entries, now);
        let index = options.index_of(&key);
        let labels: Vec<SharedString> = options.labels.iter().map(|l| l.as_str().into()).collect();
        *self.source_keys.borrow_mut() = options.keys;
        self.with_state(|s| {
            s.set_sources(ModelRc::new(VecModel::from(labels)));
            s.set_source_index(i32::try_from(index).unwrap_or(0));
            s.set_catalog_shown(gb_enabled && key.shows_catalog());
            s.set_gamebanana_enabled(gb_enabled);
        });
        let summary = if shown == total {
            format!(
                "{} {}",
                fmt_count(total as u64),
                if total == 1 { "mod" } else { "mods" }
            )
        } else {
            format!(
                "{} of {} mods",
                fmt_count(shown as u64),
                fmt_count(total as u64)
            )
        };
        self.with_state(|s| {
            s.set_summary(summary.into());
            s.set_list_scroll(0.0);
        });
    }

    fn search_edited(&self, text: &str) {
        let search = Some(text.to_owned()).filter(|t| !t.trim().is_empty());
        let empty = search.is_none();
        self.query.borrow_mut().search = search;
        if empty {
            self.search_timer.stop();
            self.refresh();
            return;
        }
        let this = self.this.borrow().clone();
        self.search_timer
            .start(TimerMode::SingleShot, SEARCH_DEBOUNCE, move || {
                if let Some(b) = this.upgrade() {
                    b.refresh();
                }
            });
    }

    fn sort_selected(&self, index: i32) {
        let sort = usize::try_from(index)
            .ok()
            .and_then(|i| SORTS.get(i))
            .map_or(SortKey::default(), |(_, k)| *k);
        self.query.borrow_mut().sort = sort;
        self.refresh();
    }

    /// Push the hero list and the selection to the UI.
    fn sync_heroes(&self) {
        let list = self.heroes.borrow();
        let query = self.query.borrow();
        let rows: Vec<HeroOption> = list
            .iter()
            .map(|h| HeroOption {
                name: h.as_str().into(),
                selected: query.heroes.iter().any(|s| s.eq_ignore_ascii_case(h)),
            })
            .collect();
        self.hero_model.set_vec(rows);
        let label = heroes_label(&query.heroes);
        drop(query);
        drop(list);
        self.with_state(|s| s.set_heroes_label(label.as_str().into()));
    }

    fn hero_toggled(&self, index: i32) {
        let Some(hero) = usize::try_from(index)
            .ok()
            .and_then(|i| self.heroes.borrow().get(i).cloned())
        else {
            return;
        };
        {
            let mut q = self.query.borrow_mut();
            match q.heroes.iter().position(|s| s.eq_ignore_ascii_case(&hero)) {
                Some(p) => {
                    q.heroes.remove(p);
                }
                None => q.heroes.push(hero),
            }
        }
        self.sync_heroes();
        self.refresh();
    }

    fn heroes_cleared(&self) {
        self.query.borrow_mut().heroes.clear();
        self.sync_heroes();
        self.refresh();
    }

    fn source_selected(&self, index: i32) {
        let key = usize::try_from(index)
            .ok()
            .and_then(|i| self.source_keys.borrow().get(i).cloned())
            .unwrap_or_default();
        let saved = key.clone();
        let _ = self.source_writer.spawn_save(
            "shiv-save-source",
            move || {
                source_filter::save(&saved);
                Ok(())
            },
            |_| {},
        );
        self.source_chosen.set(true);
        *self.source.borrow_mut() = key;
        self.refresh();
    }

    fn set_gamebanana_enabled(&self, enabled: bool) {
        self.gamebanana_toggled.set(true);
        if self.gamebanana_enabled.get() == enabled {
            return;
        }
        self.gamebanana_enabled.set(enabled);
        self.with_state(|s| s.set_gamebanana_enabled(enabled));
        if enabled {
            self.load();
            return;
        }
        self.load_generation.set(self.load_generation.get() + 1);
        let empty_catalog = Arc::new(Vec::new());
        let empty_ids = Arc::new(HashMap::new());
        *self.catalog.borrow_mut() = empty_catalog.clone();
        *self.query_index.borrow_mut() = Arc::new(CatalogIndex::default());
        *self.catalog_index.borrow_mut() = empty_ids.clone();
        self.list.set_catalog(empty_catalog, empty_ids);
        self.categories.borrow_mut().clear();
        self.heroes.borrow_mut().clear();
        self.sync_heroes();
        *self.nsfw_ids.borrow_mut() = Some(HashSet::new());
        if *self.source.borrow() == source_filter::SourceKey::Catalog {
            *self.source.borrow_mut() = source_filter::SourceKey::All;
        }
        crate::installed::nsfw_changed();
        self.with_state(|s| {
            s.set_categories(ModelRc::new(VecModel::from(vec![SharedString::from(
                ALL_CATEGORIES,
            )])));
            s.set_category_index(0);
            s.set_error_text("".into());
            s.set_load_state(LoadState::Ready);
        });
        self.refresh_installed();
        self.refresh();
    }

    /// The remembered source filter and GameBanana toggle, read at start.
    fn source_loaded(&self, key: source_filter::SourceKey, gb_enabled: bool) {
        let already_toggled = self.gamebanana_toggled.get();
        if !already_toggled {
            self.gamebanana_enabled.set(gb_enabled);
            self.with_state(|s| s.set_gamebanana_enabled(gb_enabled));
        }
        if !self.source_chosen.get() && *self.source.borrow() != key {
            *self.source.borrow_mut() = key;
        }
        if already_toggled {
            self.refresh();
            return;
        }
        if gb_enabled {
            self.load();
        } else {
            *self.nsfw_ids.borrow_mut() = Some(HashSet::new());
            self.with_state(|s| {
                s.set_error_text("".into());
                s.set_load_state(LoadState::Ready);
            });
            self.refresh_installed();
            self.refresh();
        }
    }

    fn category_selected(&self, index: i32) {
        let category = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| self.categories.borrow().get(i).cloned());
        self.query.borrow_mut().category = category;
        self.refresh();
    }

    /// The mod's entry from the list or detail page, else from the catalog or
    /// loaded registries: the filtered list may not hold it (an update started
    /// from Installed).
    fn entry_for(&self, id: &str) -> Option<Entry> {
        self.list
            .find(id)
            .or_else(|| self.with_catalog_mod(id, Entry::from_dto))
            .or_else(|| {
                registry_entries()
                    .into_iter()
                    .flat_map(|(_, entries)| entries)
                    .find(|e| e.id == id)
            })
    }

    fn busy(&self, id: &str) -> bool {
        self.list.jobs.borrow().contains_key(id)
            || self.list.in_flight.borrow().contains_key(id)
            || self.list.resolving.borrow().contains_key(id)
    }

    /// Install: fetch the mod's download list first. One file installs at
    /// once; several open the picker. Nothing is marked in flight until a
    /// file is chosen. A registry row installs its current release's
    /// artifact directly: the registry already says which file.
    fn install(&self, id: &str) {
        if self.busy(id) || self.picker.borrow().is_some() {
            return;
        }
        let Some(entry) = self.entry_for(id) else {
            return;
        };
        if let Some(registry) = entry.registry.clone() {
            let generation = self.next_job.get() + 1;
            self.next_job.set(generation);
            self.start_registry_job(id, &entry, &registry, generation);
            return;
        }
        let generation = self.next_job.get() + 1;
        self.next_job.set(generation);
        self.list
            .resolving
            .borrow_mut()
            .insert(id.to_owned(), generation);
        self.list.changed(id);
        let client = self.client.clone();
        let weak = self.weak.clone();
        let mod_id = id.to_owned();
        let remote_id = entry.remote_id;
        let started = crate::spawn_worker(
            "shiv-downloads",
            move || {
                client
                    .downloads(&remote_id)
                    .map_err(|e| format!("Could not get the download list: {e}"))
            },
            move |result| {
                let result = result.and_then(|r| r);
                let _ = weak.upgrade_in_event_loop(move |_| {
                    with_browse(|b| b.resolved(&mod_id, generation, result));
                });
            },
        );
        if !started {
            self.resolved(
                id,
                generation,
                Err("Could not start a background thread.".into()),
            );
        }
    }

    fn resolved(&self, id: &str, generation: u64, result: Result<Vec<DownloadFile>, String>) {
        {
            let mut resolving = self.list.resolving.borrow_mut();
            if resolving.get(id) != Some(&generation) {
                return; // cancelled, or superseded
            }
            resolving.remove(id);
        }
        self.list.changed(id);
        let name = self.entry_for(id).map_or_else(|| id.to_owned(), |e| e.name);
        let mut files = match result {
            Ok(files) => files,
            Err(text) => {
                crate::downloads::failed_to_start(id, &name, &text);
                return self.set_banner(&format!("Could not install {name}. {text}"));
            }
        };
        match files.len() {
            0 => {
                let text = "This mod has no downloadable files.";
                crate::downloads::failed_to_start(id, &name, text);
                self.set_banner(&format!("Could not install {name}. {text}"));
            }
            1 => {
                let file = files.remove(0);
                self.start_job(id, file);
            }
            _ => {
                let rows = download_rows(&files);
                *self.picker.borrow_mut() = Some((id.to_owned(), files));
                self.with_state(|s| {
                    s.set_picker_title(format!("Install {name}").into());
                    s.set_picker_files(ModelRc::new(VecModel::from(rows)));
                    s.set_picker_open(true);
                });
            }
        }
    }

    fn close_picker(&self) -> Option<(String, Vec<DownloadFile>)> {
        let open = self.picker.borrow_mut().take();
        self.with_state(|s| {
            s.set_picker_open(false);
            s.set_picker_files(ModelRc::default());
        });
        open
    }

    fn pick_download(&self, index: i32) {
        let Some((id, mut files)) = self.close_picker() else {
            return;
        };
        let Some(i) = usize::try_from(index).ok().filter(|i| *i < files.len()) else {
            return;
        };
        let file = files.swap_remove(i);
        self.start_job(&id, file);
    }

    /// A registry row's install: the same job machinery as a catalog
    /// install, minus the download-list request.
    fn start_registry_job(
        &self,
        id: &str,
        entry: &Entry,
        registry: &RegistryInstall,
        generation: u64,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.list.jobs.borrow_mut().insert(
            id.to_owned(),
            Job {
                generation,
                #[cfg(test)]
                url: registry.artifact.url.clone(),
                cancel: cancel.clone(),
                phase: Phase::Downloading {
                    progress: -1.0,
                    text: "Starting".into(),
                },
            },
        );
        self.list
            .in_flight
            .borrow_mut()
            .insert(id.to_owned(), generation);
        self.list.changed(id);
        crate::downloads::started(id, &entry.name);
        let task = InstallTask::registry(
            &registry.source,
            &registry.listing,
            &registry.release,
            &registry.artifact,
        );
        self.spawn_install_worker(id, task, generation, cancel);
    }

    /// Download and install `file`: the in-flight marker is set here.
    fn start_job(&self, id: &str, file: DownloadFile) {
        if self.busy(id) {
            return;
        }
        let Some(entry) = self.entry_for(id) else {
            // The catalog was reloaded meanwhile.
            self.set_banner(
                "Could not install: that mod is no longer in the list. Find it again and retry.",
            );
            return;
        };
        let generation = self.next_job.get() + 1;
        self.next_job.set(generation);
        let cancel = Arc::new(AtomicBool::new(false));
        self.list.jobs.borrow_mut().insert(
            id.to_owned(),
            Job {
                generation,
                #[cfg(test)]
                url: file.url.clone(),
                cancel: cancel.clone(),
                phase: Phase::Downloading {
                    progress: -1.0,
                    text: "Starting".into(),
                },
            },
        );
        self.list
            .in_flight
            .borrow_mut()
            .insert(id.to_owned(), generation);
        self.list.changed(id);
        crate::downloads::started(id, &entry.name);

        let task = InstallTask::catalog(
            entry.id.clone(),
            file,
            &entry,
            Arc::clone(&self.catalog.borrow()),
        );
        self.spawn_install_worker(id, task, generation, cancel);
    }

    /// The worker behind every install: download, checksum, install, and
    /// the job bookkeeping the Downloads screen reads.
    fn spawn_install_worker(
        &self,
        id: &str,
        task: InstallTask,
        generation: u64,
        cancel: Arc<AtomicBool>,
    ) {
        let client = self.client.clone();
        let locate = self.locate.clone();
        let weak = self.weak.clone();
        let job_id = id.to_owned();
        let poster = move |update: Update| {
            let id = job_id.clone();
            let _ = weak.upgrade_in_event_loop(move |_| {
                with_browse(|b| b.job_update(&id, generation, update));
            });
        };
        let post = poster.clone();
        let started = crate::spawn_worker(
            "shiv-install",
            move || run_install(&client, &locate, task, &cancel, post),
            // `Done` clears the in-flight marker, even after a panic.
            move |result| {
                poster(Update::Done(
                    result.unwrap_or_else(|text| Err(Failure::Message(text))),
                ));
            },
        );
        if !started {
            self.job_update(
                id,
                generation,
                Update::Done(Err(Failure::Message(
                    "Could not start a background thread.".into(),
                ))),
            );
        }
    }

    fn cancel(&self, id: &str) {
        // Still fetching the download list: forget it; its answer is ignored.
        if self.list.resolving.borrow_mut().remove(id).is_some() {
            self.list.changed(id);
            return;
        }
        let removed = self.list.jobs.borrow_mut().remove(id);
        if let Some(job) = removed {
            // The worker notices at its next chunk (or right after taking the
            // install lock) and deletes the partial file. Its progress updates
            // are ignored from now on; its `Done` clears `in_flight`.
            job.cancel.store(true, Ordering::Relaxed);
            crate::downloads::finished(id, crate::downloads::Outcome::Cancelled);
            self.list.changed(id);
        }
    }

    fn job_update(&self, id: &str, generation: u64, update: Update) {
        if let Update::Conflicts { new_name, with } = update {
            // The mod is on disk whether or not the job is still current.
            crate::conflict::offer(&self.weak, id.to_owned(), new_name, with, None);
            return;
        }
        if let Update::Done(result) = &update {
            // The disk may have changed: keep the Launch sidebar count current.
            crate::launch::refresh();
            let mut in_flight = self.list.in_flight.borrow_mut();
            if in_flight.get(id) == Some(&generation) {
                in_flight.remove(id);
            }
            // A finished install is a fact about the disk even if the job was cancelled late.
            if result.is_ok() {
                // An update replaces files under the Installed screen.
                crate::installed::reload();
                self.list.installed.borrow_mut().insert(id.to_owned());
                self.list.installed_since.borrow_mut().insert(id.to_owned());
                crate::detail_tabs::set_installed_state(id, true);
            }
        }
        let current = self
            .list
            .jobs
            .borrow()
            .get(id)
            .is_some_and(|j| j.generation == generation);
        if !current {
            self.list.changed(id);
            return;
        }
        match update {
            Update::Progress {
                progress,
                text,
                done,
                total,
            } => {
                if let Some(job) = self.list.jobs.borrow_mut().get_mut(id) {
                    job.phase = Phase::Downloading { progress, text };
                    crate::downloads::progress(id, done, total);
                }
            }
            Update::Conflicts { .. } => {}
            Update::Installing => {
                if let Some(job) = self.list.jobs.borrow_mut().get_mut(id) {
                    job.phase = Phase::Installing;
                    crate::downloads::installing(id);
                }
            }
            Update::Done(result) => {
                self.list.jobs.borrow_mut().remove(id);
                match result {
                    Ok(done) => {
                        let outcome = match done.trust {
                            shiv_core::registry::DownloadTrust::Verified => {
                                crate::downloads::Outcome::Done
                            }
                            shiv_core::registry::DownloadTrust::Unverified => {
                                crate::downloads::Outcome::DoneUnverified
                            }
                        };
                        let kind = Some(if done.updated {
                            shiv_core::activity::ActivityKind::Updated
                        } else {
                            shiv_core::activity::ActivityKind::Installed
                        });
                        crate::downloads::finished_with(
                            id,
                            outcome,
                            kind,
                            crate::downloads::ActivityMeta {
                                from_version: done.from_version.as_deref(),
                                to_version: done.to_version.as_deref(),
                                source: Some(&done.source),
                                target: Some(id),
                                folder: Some(&done.addons_dir),
                            },
                        );
                    }
                    Err(Failure::Cancelled) => {
                        crate::downloads::finished(id, crate::downloads::Outcome::Cancelled);
                    }
                    Err(Failure::Message(text)) => {
                        crate::downloads::finished(
                            id,
                            crate::downloads::Outcome::Failed(text.clone()),
                        );
                        let name = self.list.find(id).map_or_else(|| id.to_owned(), |e| e.name);
                        self.set_banner(&format!("Could not install {name}. {text}"));
                    }
                }
            }
        }
        self.list.changed(id);
    }

    /// Open the detail page for `id` (from the loaded catalog; no network
    /// needed for the text). The list stays as it is underneath.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for the gallery's image count"
    )]
    fn open_detail(&self, id: &str) {
        let registry_row = self.entry_for(id).and_then(|e| e.registry);
        if let Some(install) = registry_row {
            self.open_registry_detail(&install);
            return;
        }
        let catalog = self.catalog.borrow();
        let Some(&idx) = self.catalog_index.borrow().get(id) else {
            return;
        };
        let Some(m) = catalog.get(idx) else {
            return;
        };
        self.drop_gallery();
        let entry = self.list.find(id).unwrap_or_else(|| Entry::from_dto(m));
        self.list.detail_local.set(false);
        *self.list.detail.borrow_mut() = Some(entry);
        self.list.detail_notify.reset();
        let images = gallery_images(m);
        let thumbs = Rc::new(VecModel::from(vec![GalleryThumb::default(); images.len()]));
        let count = images.len() as i32;
        *self.detail.borrow_mut() = Some(Detail {
            nsfw: m.is_nsfw,
            images,
            index: 0,
            link: m
                .remote_url
                .clone()
                .filter(|u| shiv_core::link::is_web_link(u)),
            donation: m.donation_link().map(|(_, url)| url.to_owned()),
            thumbs: thumbs.clone(),
            obscured: HashMap::new(),
        });
        let installed = self.list.installed.borrow().contains(id);
        crate::detail_tabs::open(id, &m.remote_id, m.is_audio, installed);
        let info = detail_info(m);
        self.with_state(|s| {
            s.set_detail(info);
            s.set_gallery_count(count);
            s.set_gallery_thumbs(ModelRc::from(thumbs));
            s.set_detail_open(true);
        });
        self.refresh_strip();
        self.show_image(0);
    }

    /// A registry mod's page: the listing its registry published, with its
    /// screenshots as the gallery and the release history as the Changelog
    /// tab. No `GameBanana` extras exist for it.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for the gallery's image count"
    )]
    fn open_registry_detail(&self, install: &RegistryInstall) {
        self.drop_gallery();
        let entry = self
            .list
            .find(&install.source.mod_id_of(&install.listing.id))
            .unwrap_or_else(|| registry_entry(&install.source, install.listing.clone()));
        let listing = install.listing.clone();
        let images: Vec<GalleryImage> = listing
            .images
            .iter()
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .map(|url| GalleryImage {
                full: url.clone(),
                small: url.clone(),
            })
            .collect();
        let thumbs = Rc::new(VecModel::from(vec![GalleryThumb::default(); images.len()]));
        let count = images.len() as i32;
        self.list.detail_local.set(false);
        *self.list.detail.borrow_mut() = Some(entry.clone());
        self.list.detail_notify.reset();
        *self.detail.borrow_mut() = Some(Detail {
            nsfw: listing.nsfw.unwrap_or(false),
            images,
            index: 0,
            link: None,
            donation: None,
            thumbs: thumbs.clone(),
            obscured: HashMap::new(),
        });
        let installed = self.list.installed.borrow().contains(&entry.id);
        crate::detail_tabs::open_registry(
            &entry.id,
            install.source.clone(),
            listing.clone(),
            installed,
        );
        let kind: Vec<&str> = [
            Some(install.source.name.as_str()),
            listing
                .author
                .as_deref()
                .map(str::trim)
                .filter(|a| !a.is_empty()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let info = ModDetail {
            id: entry.id.as_str().into(),
            name: entry.name.as_str().into(),
            author: listing.author.as_deref().unwrap_or_default().into(),
            kind: kind.join(" \u{b7} ").into(),
            tags: listing.tags.join(", ").into(),
            downloads: entry.stats.clone(),
            likes: SharedString::new(),
            added: SharedString::new(),
            updated: entry.updated.clone(),
            version: listing
                .release
                .as_ref()
                .and_then(|r| r.version.as_deref())
                .unwrap_or_default()
                .into(),
            description: listing
                .description
                .as_deref()
                .map(crate::describe::to_plain_text)
                .unwrap_or_default()
                .into(),
            has_link: false,
            nsfw: listing.nsfw.unwrap_or(false),
            author_id: SharedString::new(),
            donation_label: SharedString::new(),
        };
        self.with_state(|s| {
            s.set_detail(info);
            s.set_gallery_count(count);
            s.set_gallery_thumbs(ModelRc::from(thumbs));
            s.set_detail_open(true);
        });
        self.refresh_strip();
        self.show_image(0);
    }

    /// Open a local, `CompLock`, unmanaged or offline installed mod's detail
    /// page directly on its Pak contents tab; Back returns to `from`.
    fn open_local_detail_from(
        &self,
        info: ModDetail,
        vpks: Vec<(std::path::PathBuf, bool)>,
        from: Screen,
    ) {
        self.drop_gallery();
        let has_description = !info.description.trim().is_empty();
        let mod_id = info.id.to_string();
        let entry = Entry {
            id: mod_id.clone(),
            remote_id: String::new(),
            name: info.name.to_string(),
            byline: info.kind.clone(),
            stats: SharedString::new(),
            updated: info.updated.clone(),
            thumb_url: None,
            version: None,
            version_label: None,
            downloadable: false,
            nsfw: info.nsfw,
            hero: None,
            category: None,
            registry: None,
        };
        self.list.detail_local.set(true);
        *self.list.detail.borrow_mut() = Some(entry);
        self.list.detail_notify.reset();
        crate::detail_tabs::open_local(&mod_id, vpks, has_description);
        self.with_state(|s| {
            s.set_detail(info);
            s.set_gallery_count(0);
            s.set_gallery_thumbs(ModelRc::default());
            s.set_gallery_image(slint::Image::default());
            s.set_gallery_state(crate::ImageState::None);
            s.set_detail_open(true);
            s.set_return_screen(from);
            s.set_has_return_screen(true);
        });
        if let Some(app) = self.weak.upgrade() {
            app.set_screen(Screen::Browse);
        }
    }

    /// Open a mod's page from another screen; Back returns to `from`.
    /// False when the catalog has no such mod (not loaded, or removed).
    fn show_detail_from(&self, id: &str, from: Screen) -> bool {
        if self.entry_for(id).is_none() {
            return false;
        }
        let already_open = self.weak.upgrade().is_some_and(|app| {
            let state = app.global::<BrowseState>();
            state.get_detail_open() && state.get_detail().id.as_str() == id
        });
        if already_open {
            if let Some(app) = self.weak.upgrade() {
                app.set_screen(Screen::Browse);
            }
            return true;
        }
        let keep_return = self.weak.upgrade().is_some_and(|app| {
            let state = app.global::<BrowseState>();
            from == Screen::Browse && state.get_detail_open() && state.get_has_return_screen()
        });
        self.open_detail(id);
        if let Some(app) = self.weak.upgrade() {
            let state = app.global::<BrowseState>();
            if !keep_return {
                state.set_return_screen(from);
                state.set_has_return_screen(true);
            }
            app.set_screen(Screen::Browse);
        }
        true
    }

    /// Back to the list (or the screen that opened the page): the page and
    /// every image it decoded are dropped.
    fn close_detail(&self) {
        let mut back = None;
        self.with_state(|s| {
            s.set_detail_open(false);
            if s.get_has_return_screen() {
                back = Some(s.get_return_screen());
                s.set_has_return_screen(false);
            }
        });
        if let Some(target) = back
            && let Some(app) = self.weak.upgrade()
        {
            app.set_screen(target);
        }
        self.drop_gallery();
        crate::release_freed_memory();
    }

    fn with_gallery(&self, f: impl FnOnce(&ThumbLoader)) {
        let mut slot = self.gallery.borrow_mut();
        let loader = slot.get_or_insert_with(|| {
            ThumbLoader::start(
                &self.gallery_cache,
                &self.weak,
                "shiv-gallery",
                GALLERY_WORKERS,
                GALLERY_QUEUE,
                Browse::gallery_loaded,
            )
        });
        f(loader);
    }

    fn drop_gallery(&self) {
        self.list.detail_local.set(false);
        crate::detail_tabs::close();
        let open = self.detail.borrow_mut().take().is_some();
        *self.list.detail.borrow_mut() = None;
        self.list.detail_notify.reset();
        if let Some(loader) = self.gallery.borrow().as_ref() {
            loader.clear_pending();
        }
        self.gallery_cache.clear();
        if open {
            self.with_state(|s| {
                s.set_gallery_image(slint::Image::default());
                s.set_gallery_state(ImageState::None);
                s.set_gallery_thumbs(ModelRc::default());
                s.set_gallery_count(0);
                s.set_gallery_index(0);
                s.set_detail(ModDetail::default());
            });
        }
    }

    /// A large image as shown: blurred for an NSFW mod unless Show NSFW is
    /// on. `None` when the blurred copy could not be made (never the original).
    fn display_large(&self, url: &str, img: &thumbs::Image) -> Option<slint::Image> {
        let mut detail = self.detail.borrow_mut();
        let d = detail.as_mut()?;
        if !d.nsfw || self.list.show_nsfw.get() {
            return Some(to_slint(img));
        }
        if let Some(done) = d.obscured.get(url) {
            return Some(done.clone());
        }
        let blurred = to_slint(&thumbs::obscured_any(img)?);
        d.obscured.insert(url.to_owned(), blurred.clone());
        Some(blurred)
    }

    /// Show gallery image `index`: from the cache, else load it (and its
    /// neighbours) on the gallery workers.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint exposes i32 for the gallery's image count"
    )]
    fn show_image(&self, index: usize) {
        let (url, neighbours) = {
            let mut detail = self.detail.borrow_mut();
            let Some(d) = detail.as_mut() else { return };
            let n = d.images.len();
            if index >= n {
                return;
            }
            d.index = index;
            let near = [(index + 1) % n, (index + n - 1) % n]
                .into_iter()
                .filter(|i| *i != index)
                .map(|i| d.images[i].full.clone())
                .collect::<Vec<_>>();
            (d.images[index].full.clone(), near)
        };
        let shown = self
            .gallery_cache
            .get(&url)
            .map(|img| self.display_large(&url, &img));
        let (image, state) = match shown {
            Some(Some(image)) => (image, ImageState::Ready),
            Some(None) => (slint::Image::default(), ImageState::Failed),
            None if self.gallery_cache.has_failed(&url) => {
                (slint::Image::default(), ImageState::Failed)
            }
            None => (slint::Image::default(), ImageState::Loading),
        };
        // Newest request first: the neighbours, then the image itself.
        self.with_gallery(|loader| {
            loader.clear_pending();
            for near in neighbours.iter().chain([&url]) {
                if self.gallery_cache.get(near).is_none() && !self.gallery_cache.has_failed(near) {
                    loader.request(near);
                }
            }
        });
        self.with_state(|s| {
            s.set_gallery_index(index as i32);
            s.set_gallery_image(image);
            s.set_gallery_state(state);
        });
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "Slint's step is i32; the wrap-around needs signed math against the usize index"
    )]
    fn gallery_step(&self, delta: i32) {
        let next = {
            let detail = self.detail.borrow();
            let Some(d) = detail.as_ref().filter(|d| !d.images.is_empty()) else {
                return;
            };
            let n = d.images.len() as i64;
            (d.index as i64 + i64::from(delta)).rem_euclid(n) as usize
        };
        self.show_image(next);
    }

    /// A gallery worker finished `url`. Results for a closed page or another
    /// mod are dropped from the cache at once.
    fn gallery_loaded(&self, url: &str, ok: bool) {
        let current = {
            let detail = self.detail.borrow();
            let Some(d) = detail.as_ref() else {
                self.gallery_cache.remove(url);
                return;
            };
            if !d.images.iter().any(|g| g.full == url) {
                self.gallery_cache.remove(url);
                return;
            }
            d.images.get(d.index).is_some_and(|g| g.full == url)
        };
        if current {
            let index = self.detail.borrow().as_ref().map_or(0, |d| d.index);
            if ok {
                self.show_image(index);
            } else {
                self.with_state(|s| s.set_gallery_state(ImageState::Failed));
            }
        }
    }

    /// Fill the thumbnail strip from the list's thumbnail cache (blurred
    /// like the list for NSFW mods), requesting what is missing.
    fn refresh_strip(&self) {
        let detail = self.detail.borrow();
        let Some(d) = detail.as_ref() else { return };
        for (i, g) in d.images.iter().enumerate() {
            let url = g.strip_url(&self.list.cache);
            let shown = if let Some(img) = self.list.cache.get(url) {
                self.list.display_thumb(url, &img, d.nsfw)
            } else {
                if !self.list.cache.has_failed(url) {
                    self.list.loader.request(url);
                }
                None
            };
            let row = match shown {
                Some(image) => GalleryThumb {
                    image,
                    has_image: true,
                },
                None => GalleryThumb::default(),
            };
            d.thumbs.set_row_data(i, row);
        }
    }

    fn strip_ready(&self, url: &str) {
        let wanted = self
            .detail
            .borrow()
            .as_ref()
            .is_some_and(|d| d.images.iter().any(|g| g.small == url || g.full == url));
        if wanted {
            self.refresh_strip();
        }
    }

    /// Show NSFW changed: re-render the open page's images.
    fn detail_images_changed(&self) {
        let index = {
            let mut detail = self.detail.borrow_mut();
            let Some(d) = detail.as_mut() else { return };
            d.obscured.clear();
            d.index
        };
        self.refresh_strip();
        self.show_image(index);
    }

    /// Limit the list to the open mod's author and leave the detail page.
    fn author_selected(&self) {
        let (id, name) = {
            let detail = self.list.detail.borrow();
            let Some(entry) = detail.as_ref() else { return };
            let catalog = self.catalog.borrow();
            let Some(&idx) = self.catalog_index.borrow().get(&entry.id) else {
                return;
            };
            let Some(m) = catalog.get(idx) else {
                return;
            };
            let (Some(id), Some(name)) = (m.mod_author_id.clone(), m.author.clone()) else {
                return;
            };
            (id, name)
        };
        self.query.borrow_mut().author_id = Some(id);
        self.with_state(|s| {
            s.set_author_filter(name.as_str().into());
            s.set_has_return_screen(false);
        });
        self.close_detail();
        self.refresh();
    }

    fn author_filter_cleared(&self) {
        self.query.borrow_mut().author_id = None;
        self.with_state(|s| s.set_author_filter("".into()));
        self.refresh();
    }

    fn open_link(&self) {
        let url = self.detail.borrow().as_ref().and_then(|d| d.link.clone());
        self.open_external(url);
    }

    fn open_donation(&self) {
        let url = self
            .detail
            .borrow()
            .as_ref()
            .and_then(|d| d.donation.clone());
        self.open_external(url);
    }

    /// Open a vetted https link in the system browser, off the UI thread.
    fn open_external(&self, url: Option<String>) {
        let Some(url) = url else {
            return;
        };
        let opener = self.opener.borrow().clone();
        let weak = self.weak.clone();
        let started = crate::spawn_open_link("shiv-open-link", url, opener, move |text| {
            let _ = weak.upgrade_in_event_loop(move |_| {
                with_browse(|b| b.set_banner(&format!("Could not open the link. {text}")));
            });
        });
        if !started {
            self.set_banner("Could not open the link. Could not start a background thread.");
        }
    }
}

/// Developer probe, for screenshots and memory measurements without pointer
/// automation. Debug builds, or release builds made with `--features
/// dev-probe`; a normal release ignores these variables. Once the catalog has
/// loaded: `SHIV_OPEN_MOD=<id>` opens that mod's detail page (after
/// `SHIV_OPEN_AFTER_SECS`, default 0), `SHIV_GALLERY_STEPS=<n>` then shows the
/// next image n times (one per second), and `SHIV_CLOSE_DETAIL_SECS=<s>` goes
/// Back s seconds after opening. `SHIV_DETAIL_TAB=<n>` picks a detail tab a
/// second after opening.
#[cfg(any(debug_assertions, feature = "dev-probe"))]
mod dev_probe {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::time::Duration;

    use slint::Timer;

    use super::{Browse, TimerMode, with_browse};

    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
        static TIMERS: RefCell<Vec<Rc<Timer>>> = const { RefCell::new(Vec::new()) };
    }

    fn after(secs: u64, f: impl FnOnce(&Browse) + 'static) {
        let timer = Timer::default();
        let mut f = Some(f);
        timer.start(
            TimerMode::SingleShot,
            Duration::from_secs(secs),
            move || {
                if let Some(f) = f.take() {
                    with_browse(|b| f(b));
                }
            },
        );
        TIMERS.with(|t| t.borrow_mut().push(Rc::new(timer)));
    }

    pub(super) fn catalog_loaded() {
        if DONE.with(|d| d.replace(true)) {
            return;
        }
        scroll_probe();
        search_probe();
        let Some(id) = std::env::var("SHIV_OPEN_MOD")
            .ok()
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        let num = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
        let open = num("SHIV_OPEN_AFTER_SECS").unwrap_or(0);
        let steps = num("SHIV_GALLERY_STEPS").unwrap_or(0);
        let close = num("SHIV_CLOSE_DETAIL_SECS");
        after(open, move |b| b.open_detail(&id));
        if let Some(tab) = num("SHIV_DETAIL_TAB") {
            after(open + 1, move |_| {
                crate::detail_tabs::select_for_probe(i32::try_from(tab).unwrap_or(0));
            });
        }
        for n in 1..=steps {
            after(open + n, |b| b.gallery_step(1));
        }
        if let Some(secs) = close {
            after(open + secs, Browse::close_detail);
        }
    }

    /// `SHIV_SCROLL_SECS=<s>` scrolls the Browse list for s seconds: an
    /// 8 ms timer injects `PointerScrolled` over the window, 200 logical
    /// px per event (~25,000 px/s), then quits the loop so a harness can
    /// read peak and settled memory around the run.
    fn scroll_probe() {
        use slint::ComponentHandle;
        let Some(secs) = std::env::var("SHIV_SCROLL_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        else {
            return;
        };
        let secs_as_ticks = secs * 125;
        let ticks = std::cell::Cell::new(0u64);
        let timer = Timer::default();
        let scroll = std::rc::Rc::new(timer);
        let handle = scroll.clone();
        scroll.start(TimerMode::Repeated, Duration::from_millis(8), move || {
            let tick = ticks.replace(ticks.get() + 1);
            if tick >= secs_as_ticks {
                crate::frame_probe::stop_window();
                handle.stop();
                let _ = slint::quit_event_loop();
                return;
            }
            if tick == 0 {
                crate::frame_probe::start_window();
            }
            with_browse(|b| {
                let Some(app) = b.weak.upgrade() else {
                    crate::frame_probe::stop_window();
                    handle.stop();
                    let _ = slint::quit_event_loop();
                    return;
                };
                let position = slint::LogicalPosition::new(400.0, 400.0);
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::PointerScrolled {
                        position,
                        delta_x: 0.0,
                        delta_y: -200.0,
                    });
            });
        });
        TIMERS.with(|t| t.borrow_mut().push(scroll));
    }

    /// `SHIV_SEARCH_PROBE=<query>` types the query into Browse's search
    /// one letter every 60 ms once the catalog has loaded, and measures
    /// the list rebuild the search's debounce triggers: a timer at the
    /// debounce deadline calls the same refresh the debounce would and
    /// times it. The `SHIV_SEARCH_REFRESH <micros>` lines on stderr carry
    /// each letter's rebuild time; the probe quits when the last letter
    /// is measured. Gate: < 16 ms on the 10k catalog.
    fn search_probe() {
        let Some(query) = std::env::var("SHIV_SEARCH_PROBE")
            .ok()
            .filter(|v| !v.is_empty())
        else {
            return;
        };
        let letters: Vec<char> = query.chars().collect();
        let index = std::cell::Cell::new(0usize);
        let measured = std::cell::Cell::new(0usize);
        let total = letters.len();
        let timer = Timer::default();
        let search = std::rc::Rc::new(timer);
        let counter = std::rc::Rc::new((measured, search.clone()));
        search.start(TimerMode::Repeated, Duration::from_millis(60), move || {
            let at = index.replace(index.get() + 1);
            if at >= total {
                return;
            }
            let typed: String = letters[..=at].iter().collect();
            with_browse(|b| {
                b.search_edited(&typed);
                let after = Timer::default();
                let at_end = counter.clone();
                after.start(TimerMode::SingleShot, super::SEARCH_DEBOUNCE, move || {
                    let (measured, handle) = (&at_end.0, &at_end.1);
                    with_browse(|b| {
                        let started = std::time::Instant::now();
                        b.refresh();
                        eprintln!("SHIV_SEARCH_REFRESH {}", started.elapsed().as_micros());
                        let done = measured.replace(measured.get() + 1);
                        if done + 1 >= total {
                            handle.stop();
                            let _ = slint::quit_event_loop();
                        }
                    });
                });
                TIMERS.with(|t| t.borrow_mut().push(std::rc::Rc::new(after)));
            });
        });
        TIMERS.with(|t| t.borrow_mut().push(search));
    }
}

/// Hooks for the UI test in `main.rs` (the Slint platform can only be
/// initialised once per process, so that test drives the controller).
#[cfg(test)]
pub(crate) mod test_hooks {
    use super::*;

    pub fn job_generation(id: &str) -> Option<u64> {
        let mut out = None;
        with_browse(|b| out = b.list.jobs.borrow().get(id).map(|j| j.generation));
        out
    }

    pub fn in_flight(id: &str) -> Option<u64> {
        let mut out = None;
        with_browse(|b| out = b.list.in_flight.borrow().get(id).copied());
        out
    }

    pub fn resolving(id: &str) -> bool {
        let mut out = false;
        with_browse(|b| out = b.list.resolving.borrow().contains_key(id));
        out
    }

    /// What the download-list request delivers for the current request of `id`.
    /// What a catalog load does for NSFW: record the NSFW ids, tell Installed.
    pub fn catalog_loaded_with_nsfw(ids: &[&str]) {
        with_browse(|b| {
            *b.nsfw_ids.borrow_mut() = Some(ids.iter().map(|s| (*s).to_owned()).collect());
        });
        crate::installed::nsfw_changed();
    }

    /// The picker is open for a mod that has since left the list; pick a file.
    pub fn pick_for_vanished_mod() {
        with_browse(|b| {
            let file = DownloadFile {
                url: "http://127.0.0.1:9/x.zip".into(),
                name: "x.zip".into(),
                size: None,
                md5_checksum: None,
            };
            *b.picker.borrow_mut() = Some(("vanished".into(), vec![file]));
            b.pick_download(0);
        });
    }

    pub fn resolve(id: &str, urls: &[&str]) {
        with_browse(|b| {
            let Some(generation) = b.list.resolving.borrow().get(id).copied() else {
                return;
            };
            let files = urls
                .iter()
                .map(|u| DownloadFile {
                    url: (*u).to_owned(),
                    name: "f.zip".into(),
                    size: None,
                    md5_checksum: None,
                })
                .collect();
            b.resolved(id, generation, Ok(files));
        });
    }

    /// The file URL the running job for `id` downloads.
    pub fn job_url(id: &str) -> Option<String> {
        let mut out = None;
        with_browse(|b| out = b.list.jobs.borrow().get(id).map(|j| j.url.clone()));
        out
    }

    pub fn post_progress(id: &str, generation: u64) {
        with_browse(|b| {
            b.job_update(
                id,
                generation,
                Update::Progress {
                    progress: 0.5,
                    text: "50%".into(),
                    done: 500,
                    total: Some(1000),
                },
            );
        });
    }

    /// What a re-read of the installed mods delivers: `stale` is a read
    /// superseded by a newer one.
    pub fn installed_read(ids: &[&str], stale: bool) {
        with_browse(|b| {
            let generation = b.installed_generation.get() + 1;
            b.installed_generation.set(generation);
            let delivered = if stale { generation - 1 } else { generation };
            b.installed_read(delivered, ids.iter().map(|s| (*s).to_owned()).collect());
        });
    }

    /// Decoded gallery bytes and images held.
    pub fn gallery_usage() -> (usize, usize) {
        let mut out = (0, 0);
        with_browse(|b| out = b.gallery_cache.usage());
        out
    }

    /// The mod whose detail page is open.
    pub fn detail_id() -> Option<String> {
        let mut out = None;
        with_browse(|b| out = b.list.detail.borrow().as_ref().map(|e| e.id.clone()));
        out
    }

    /// Replace the link opener (tests must never start a browser).
    pub fn set_opener(f: impl Fn(&str) -> Result<(), String> + Send + Sync + 'static) {
        with_browse(|b| *b.opener.borrow_mut() = Arc::new(f));
    }

    /// A gallery worker delivering `url` late (after the page closed or
    /// moved on): fetched into the cache, then reported.
    pub fn late_gallery_result(url: &str) {
        with_browse(|b| {
            let ok = b.gallery_cache.get_or_fetch(url).is_some();
            b.gallery_loaded(url, ok);
        });
    }

    pub fn post_done_error(id: &str, generation: u64) {
        with_browse(|b| {
            b.job_update(
                id,
                generation,
                Update::Done(Err(Failure::Message("late failure".into()))),
            );
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_falls_back_to_the_full_image_when_the_small_variant_fails() {
        let cache = thumbs::Cache::with_fetcher(1 << 20, |_| None);
        let g = GalleryImage {
            full: "https://images.gamebanana.com/img/ss/mods/a.jpg".into(),
            small: "https://images.gamebanana.com/img/ss/mods/530-90_a.jpg".into(),
        };
        assert_eq!(g.strip_url(&cache), g.small);
        assert!(cache.get_or_fetch(&g.small).is_none());
        assert_eq!(g.strip_url(&cache), g.full);
    }

    #[test]
    fn relative_time_reads_like_a_person_would() {
        let now = iso_to_epoch("2026-11-11T12:00:00.000Z").unwrap();
        let r = |iso: &str| relative_time(iso, now).unwrap();
        assert_eq!(r("2026-11-11T11:59:30Z"), "just now");
        assert_eq!(r("2026-11-11T11:59:00Z"), "1 minute ago");
        assert_eq!(r("2026-11-11T09:00:00Z"), "3 hours ago");
        assert_eq!(r("2026-11-06T12:00:00Z"), "5 days ago");
        assert_eq!(r("2026-10-10"), "1 month ago");
        assert_eq!(r("2024-11-11"), "2 years ago");
        assert_eq!(r("2027-01-01"), "just now");
        assert_eq!(relative_time("soon", now), None);
        assert_eq!(iso_to_epoch("1970-01-02T00:00:01Z"), Some(86_401));
    }

    #[test]
    fn counts_are_grouped_by_thousands() {
        assert_eq!(fmt_count(0), "0");
        assert_eq!(fmt_count(999), "999");
        assert_eq!(fmt_count(1000), "1,000");
        assert_eq!(fmt_count(291_020), "291,020");
        assert_eq!(fmt_count(1_234_567), "1,234,567");
    }

    #[test]
    fn gamebanana_thumbnails_use_the_small_variant() {
        let m = |images: &[&str], thumb: Option<&str>| ModDto {
            images: images.iter().map(|s| (*s).to_owned()).collect(),
            thumbnail_url: thumb.map(str::to_owned),
            ..ModDto::default()
        };
        let gb = "https://images.gamebanana.com/img/ss/mods/6a0f.jpg";
        assert_eq!(
            thumb_url(&m(&[gb], None)).as_deref(),
            Some("https://images.gamebanana.com/img/ss/mods/530-90_6a0f.jpg")
        );
        let small = "https://images.gamebanana.com/img/ss/mods/530-90_6a0f.jpg";
        assert_eq!(thumb_url(&m(&[small], None)).as_deref(), Some(small));
        assert_eq!(
            thumb_url(&m(&[gb], Some("https://x.test/t.png"))).as_deref(),
            Some("https://x.test/t.png")
        );
        assert_eq!(thumb_url(&m(&[], Some(""))), None);
        assert_eq!(thumb_url(&m(&[], None)), None);
    }

    #[test]
    fn rows_show_the_last_updated_date() {
        assert_eq!(short_date("2026-11-08T12:30:00.000Z"), Some("2026-11-08"));
        assert_eq!(short_date("2026-11-08"), Some("2026-11-08"));
        assert_eq!(short_date("2026-1-08T00"), None);
        assert_eq!(short_date("soon"), None);
        assert_eq!(short_date(""), None);
        let m = |remote: Option<&str>, files: Option<&str>| ModDto {
            download_count: 1200,
            likes: 3,
            remote_updated_at: remote.map(str::to_owned),
            files_updated_at: files.map(str::to_owned),
            ..ModDto::default()
        };
        let now = iso_to_epoch("2026-11-10T12:00:00Z").unwrap();
        let updated = |d| Entry::from_dto_at(&d, now).updated.to_string();
        assert_eq!(
            updated(m(
                Some("2026-11-08T01:00:00Z"),
                Some("2025-01-01T00:00:00Z")
            )),
            "Updated 2 days ago"
        );
        assert_eq!(
            updated(m(None, Some("2025-01-01T00:00:00Z"))),
            "Updated 1 year ago"
        );
        assert_eq!(updated(m(None, None)), "");
        assert_eq!(
            Entry::from_dto(&m(None, None)).stats.as_str(),
            "1,200 downloads \u{b7} 3 likes"
        );
        assert_eq!(SORTS[1], ("Last updated", SortKey::Updated));
    }

    #[test]
    fn gallery_lists_web_images_once_and_falls_back_to_the_thumbnail() {
        let gb = "https://images.gamebanana.com/img/ss/mods/6a0f.jpg";
        let m = ModDto {
            images: vec![
                gb.into(),
                String::new(),
                "file:///etc/passwd".into(),
                gb.into(),
                "http://x.test/b.png".into(),
            ],
            thumbnail_url: Some("https://x.test/t.png".into()),
            ..ModDto::default()
        };
        let g = gallery_images(&m);
        assert_eq!(
            g,
            [
                GalleryImage {
                    full: gb.into(),
                    small: "https://images.gamebanana.com/img/ss/mods/530-90_6a0f.jpg".into(),
                },
                GalleryImage {
                    full: "http://x.test/b.png".into(),
                    small: "http://x.test/b.png".into(),
                },
            ]
        );
        let only_thumb = ModDto {
            thumbnail_url: Some("https://x.test/t.png".into()),
            ..ModDto::default()
        };
        assert_eq!(gallery_images(&only_thumb).len(), 1);
        assert_eq!(gallery_images(&ModDto::default()), [] as [GalleryImage; 0]);
        let many = ModDto {
            images: (0..100)
                .map(|i| format!("https://x.test/{i}.png"))
                .collect(),
            ..ModDto::default()
        };
        assert_eq!(gallery_images(&many).len(), GALLERY_MAX);
    }

    #[test]
    fn detail_text_comes_from_the_catalog_entry() {
        let m = ModDto {
            id: "m1".into(),
            name: "Mod".into(),
            author: Some(" ".into()),
            category: Some("Skins".into()),
            hero: Some("Haze".into()),
            tags: vec!["a".into(), String::new(), "b".into()],
            likes: 1500,
            remote_added_at: Some("2026-01-02T00:00:00Z".into()),
            files_updated_at: Some("2026-03-04T00:00:00Z".into()),
            description: Some("<p>Hi&nbsp;there</p>".into()),
            remote_url: Some("http://gamebanana.com/mods/1".into()),
            ..ModDto::default()
        };
        let now = iso_to_epoch("2026-03-10T00:00:00Z").unwrap();
        let d = detail_info_at(&m, now);
        assert_eq!(d.author.as_str(), "");
        assert_eq!(d.kind.as_str(), "Skins \u{b7} Haze");
        assert_eq!(d.tags.as_str(), "a, b");
        assert_eq!(d.likes.as_str(), "1,500");
        assert_eq!(d.added.as_str(), "2026-01-02");
        assert_eq!(d.updated.as_str(), "6 days ago");
        assert_eq!(d.description.as_str(), "Hi there");
        // Only https links are offered.
        assert!(!d.has_link);
    }

    #[test]
    fn heroes_are_distinct_and_sorted_and_labelled() {
        let m = |h: Option<&str>| ModDto {
            hero: h.map(str::to_owned),
            ..ModDto::default()
        };
        let mods = [
            m(Some("Viscous")),
            m(Some("haze")),
            m(Some("Haze")),
            m(None),
            m(Some(" ")),
        ];
        assert_eq!(heroes(&mods), ["haze", "Viscous"]);
        assert_eq!(heroes_label(&[]), "All heroes");
        assert_eq!(heroes_label(&["Haze".into()]), "Haze");
        assert_eq!(heroes_label(&["Haze".into(), "Seven".into()]), "2 heroes");
    }

    #[test]
    fn categories_most_common_first() {
        let m = |c: &str| ModDto {
            category: Some(c.to_owned()),
            ..ModDto::default()
        };
        let mods = [m("HUD"), m("Skins"), m("Skins"), m("Audio"), m("")];
        assert_eq!(categories(&mods), ["Skins", "Audio", "HUD"]);
    }

    #[test]
    fn download_picker_rows() {
        let f = |url: &str, name: &str, size: Option<u64>| DownloadFile {
            url: url.into(),
            name: name.into(),
            size,
            md5_checksum: None,
        };
        let rows = download_rows(&[
            f("https://x.test/a.zip", "Main.zip", Some(2_500_000)),
            f("https://x.test/files/alt.7z", " ", Some(0)),
            f("https://x.test/c.rar", "Tiny.rar", Some(1_500)),
            f("https://x.test/d.zip", "d.zip", None),
        ]);
        let got: Vec<(String, String)> = rows
            .iter()
            .map(|r| (r.name.to_string(), r.size.to_string()))
            .collect();
        assert_eq!(
            got,
            [
                ("Main.zip".into(), "2.5 MB".into()),
                ("alt.7z".into(), "Size unknown".into()),
                ("Tiny.rar".into(), "2 KB".into()),
                ("d.zip".into(), "Size unknown".into()),
            ]
        );
    }

    #[test]
    fn readable_install_errors() {
        assert_eq!(
            install_error_text(&InstallError::GameRunning),
            "Close Deadlock before installing mods."
        );
        assert!(install_error_text(&InstallError::AddonsFull).contains("full"));
    }
}
