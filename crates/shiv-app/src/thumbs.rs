//! Image cache: fetches, decodes to display size and keeps an LRU of decoded
//! RGBA pixels under a byte budget. One instance holds list thumbnails (cover
//! crop to a fixed size), another the detail page's gallery (fit inside a
//! box, aspect kept). Generic over [`PixelBuffer`] so frontends write decoded
//! pixels directly into their native buffer without an extra copy.

use std::collections::{HashMap, VecDeque};
use std::io::Cursor;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use shiv_api::ModDto;

/// Display size of a list thumbnail.
pub const DISPLAY_W: u32 = 240;
pub const DISPLAY_H: u32 = 135;

/// Largest encoded image accepted from the network.
const MAX_DOWNLOAD: u64 = 10 * 1024 * 1024;
/// Redirects followed per image (by hand, see [`http_get`]).
const MAX_REDIRECTS: usize = 3;
/// Cooldown before retrying a failed thumbnail URL.
const FAILED_COOLDOWN: Duration = Duration::from_secs(30);
/// Remembered failed URLs before the map is pruned.
const MAX_FAILED: usize = 4096;
/// Decode limits per image. High-res mod screenshots up to 8K are accepted cleanly.
const MAX_DIMENSION: u32 = 8192;
const MAX_DECODE_ALLOC: u64 = 128 * 1024 * 1024;
const GAMEBANANA_SS: &str = "https://images.gamebanana.com/img/ss/mods/";

/// How decoded images are sized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// Scaled and cropped to exactly this size (list thumbnails).
    Fill(u32, u32),
    /// Scaled down to fit inside this box, aspect kept; never scaled up.
    Fit(u32, u32),
}

/// Target pixel storage for [`Cache`], enabling zero-copy handoff to UI toolkits.
pub trait PixelBuffer: Clone + Send + Sync + 'static {
    /// Construct a pixel buffer from tightly packed `width * height * 4` RGBA8 bytes.
    fn from_rgba(width: u32, height: u32, raw: &[u8]) -> Self;
    /// Construct a pixel buffer taking ownership of `raw` when supported.
    #[must_use]
    fn from_rgba_vec(width: u32, height: u32, raw: Vec<u8>) -> Self {
        Self::from_rgba(width, height, &raw)
    }
    /// Image width in pixels.
    fn width(&self) -> u32;
    /// Image height in pixels.
    fn height(&self) -> u32;
    /// Tightly packed RGBA8 pixel slice.
    fn rgba(&self) -> &[u8];
}

/// Toolkit-agnostic RGBA8 pixel buffer backed by a single-allocation `Arc<[u8]>`.
#[derive(Clone)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    rgba: Arc<[u8]>,
}

impl RgbaImage {
    /// Returns the shared immutable pixel buffer without copying.
    #[must_use]
    pub fn into_shared(self) -> Arc<[u8]> {
        self.rgba
    }

    /// Copies the pixel slice into an owned `Vec<u8>`.
    #[must_use]
    pub fn into_rgba(self) -> Vec<u8> {
        self.rgba.to_vec()
    }
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RgbaImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl PixelBuffer for RgbaImage {
    fn from_rgba(width: u32, height: u32, raw: &[u8]) -> Self {
        Self {
            width,
            height,
            rgba: Arc::from(raw),
        }
    }

    fn from_rgba_vec(width: u32, height: u32, raw: Vec<u8>) -> Self {
        Self {
            width,
            height,
            rgba: Arc::from(raw.into_boxed_slice()),
        }
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn rgba(&self) -> &[u8] {
        &self.rgba
    }
}

/// True when `url`'s path does not point at a vector SVG file (Shiv decodes raster PNG/JPEG/WebP).
#[must_use]
pub fn is_raster_image_url(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    !path
        .get(path.len().saturating_sub(4)..)
        .is_some_and(|ext| ext.eq_ignore_ascii_case(".svg"))
}

/// Thumbnail URL for a mod. `GameBanana` screenshots are rewritten to their
/// 530 px variant, which is a fraction of the full image's size.
#[must_use]
pub fn thumb_url(m: &ModDto) -> Option<String> {
    let raw = m
        .effective_thumbnail_url()
        .filter(|s| is_raster_image_url(s))
        .or_else(|| {
            m.images
                .iter()
                .map(String::as_str)
                .find(|s| !s.is_empty() && is_raster_image_url(s))
        })?;
    Some(small_variant(raw))
}

/// The 530 px variant of a `GameBanana` screenshot; other URLs unchanged.
#[must_use]
pub fn small_variant(raw: &str) -> String {
    if let Some(file) = raw.strip_prefix(GAMEBANANA_SS)
        && !file.is_empty()
        && !file.contains('/')
        && !file.contains("-90_")
    {
        return format!("{GAMEBANANA_SS}530-90_{file}");
    }
    raw.to_owned()
}

/// Reverses [`small_variant`] back to the full `GameBanana` screenshot URL.
#[must_use]
pub fn original_gamebanana_url(raw: &str) -> Option<String> {
    let file = raw.strip_prefix(GAMEBANANA_SS)?;
    let orig = file.strip_prefix("530-90_")?;
    (!orig.is_empty() && !orig.contains('/')).then(|| format!("{GAMEBANANA_SS}{orig}"))
}

type Fetch = dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync;

struct Entry<P> {
    image: P,
    last_used: u64,
}

struct Inner<P> {
    entries: HashMap<String, Entry<P>>,
    used: usize,
    clock: u64,
    failed: HashMap<String, Instant>,
}

impl<P> Default for Inner<P> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            used: 0,
            clock: 0,
            failed: HashMap::new(),
        }
    }
}

impl<P> Inner<P> {
    fn is_failed(&mut self, url: &str) -> bool {
        let Some(&failed_at) = self.failed.get(url) else {
            return false;
        };
        if failed_at.elapsed() < FAILED_COOLDOWN {
            true
        } else {
            self.failed.remove(url);
            false
        }
    }

    fn record_failure(&mut self, url: &str) {
        if self.failed.len() >= MAX_FAILED {
            let now = Instant::now();
            self.failed
                .retain(|_, ts| now.saturating_duration_since(*ts) < FAILED_COOLDOWN);
            if self.failed.len() >= MAX_FAILED {
                self.failed.clear();
            }
        }
        self.failed.insert(url.to_owned(), Instant::now());
    }
}

impl<P: PixelBuffer> Inner<P> {
    fn touch(&mut self, url: &str) -> Option<P> {
        self.clock += 1;
        let now = self.clock;
        let entry = self.entries.get_mut(url)?;
        entry.last_used = now;
        Some(entry.image.clone())
    }

    fn insert(&mut self, url: &str, image: P, max_bytes: usize) {
        let size = image.rgba().len();
        if size > max_bytes {
            return;
        }
        self.clock += 1;
        let entry = Entry {
            image,
            last_used: self.clock,
        };
        if let Some(old) = self.entries.insert(url.to_owned(), entry) {
            self.used -= old.image.rgba().len();
        }
        self.used += size;
        while self.used > max_bytes {
            let Some(lru) = self
                .entries
                .iter()
                .filter(|(k, _)| k.as_str() != url)
                .min_by_key(|(_, e)| e.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(e) = self.entries.remove(&lru) {
                self.used -= e.image.rgba().len();
            }
        }
    }
}

/// Thread-safe; `get_or_fetch` blocks on the network and belongs on a worker
/// thread, `get` only reads the cache and is safe on the UI thread.
pub struct Cache<P: PixelBuffer = RgbaImage> {
    max_bytes: usize,
    shape: Shape,
    fetch: Box<Fetch>,
    inner: Mutex<Inner<P>>,
}

impl<P: PixelBuffer> Cache<P> {
    /// List thumbnails, cover-cropped to `DISPLAY_W` x `DISPLAY_H`.
    #[must_use]
    pub fn new(max_bytes: usize) -> Self {
        Self::fetching(max_bytes, Shape::Fill(DISPLAY_W, DISPLAY_H))
    }

    /// Fetching over HTTP, decoding to `shape`.
    #[must_use]
    pub fn fetching(max_bytes: usize, shape: Shape) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            Self::with_fetcher(max_bytes, |_| None).shaped(shape)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let agent = shiv_api::shared_http_agent();
            Self::with_fetcher(max_bytes, move |url| http_get(&agent, url)).shaped(shape)
        }
    }

    /// Construct a cache backed by a custom byte fetcher.
    pub fn with_fetcher(
        max_bytes: usize,
        fetch: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            max_bytes,
            shape: Shape::Fill(DISPLAY_W, DISPLAY_H),
            fetch: Box::new(fetch),
            inner: Mutex::new(Inner::default()),
        }
    }

    /// The same cache decoding to `shape` instead.
    #[must_use]
    pub fn shaped(mut self, shape: Shape) -> Self {
        self.shape = shape;
        self
    }

    fn lock(&self) -> MutexGuard<'_, Inner<P>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Cached image only; never fetches. Counts as a use for LRU.
    #[must_use]
    pub fn get(&self, url: &str) -> Option<P> {
        self.lock().touch(url)
    }

    /// True when fetching or decoding `url` failed recently (within cooldown).
    #[must_use]
    pub fn has_failed(&self, url: &str) -> bool {
        self.lock().is_failed(url)
    }

    /// Forget past failures so they are fetched again (used on Retry).
    pub fn clear_failed(&self) {
        self.lock().failed.clear();
    }

    /// Drop one decoded image (a result nobody wants any more).
    pub fn remove(&self, url: &str) {
        let mut inner = self.lock();
        if let Some(e) = inner.entries.remove(url) {
            inner.used -= e.image.rgba().len();
        }
    }

    /// Drop every decoded image and remembered failure.
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.entries = HashMap::new();
        inner.used = 0;
        inner.failed = HashMap::new();
    }

    /// Bytes of decoded pixels held, and how many images.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn usage(&self) -> (usize, usize) {
        let inner = self.lock();
        (inner.used, inner.entries.len())
    }

    /// Cached image, or fetch and decode it (blocking). The lock is not held
    /// while fetching, so several workers can fetch at once.
    pub fn get_or_fetch(&self, url: &str) -> Option<P> {
        {
            let mut inner = self.lock();
            if let Some(img) = inner.touch(url) {
                return Some(img);
            }
            if inner.is_failed(url) {
                return None;
            }
        }
        // A panicking decoder (a malformed image) counts as a failed image.
        let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (self.fetch)(url).and_then(|bytes| decode::<P>(bytes, self.shape))
        }))
        .ok()
        .flatten();
        let mut inner = self.lock();
        if let Some(img) = decoded {
            inner.failed.remove(url);
            inner.insert(url, img.clone(), self.max_bytes);
            Some(img)
        } else {
            inner.record_failure(url);
            None
        }
    }

    /// Fetch and decode `url` directly without inserting into this cache's map.
    /// Cached hits are still returned if already present, and failures are remembered
    /// for a bounded cooldown window.
    pub fn fetch_uncached(&self, url: &str) -> Option<P> {
        {
            let mut inner = self.lock();
            if let Some(img) = inner.touch(url) {
                return Some(img);
            }
            if inner.is_failed(url) {
                return None;
            }
        }
        let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (self.fetch)(url).and_then(|bytes| decode::<P>(bytes, self.shape))
        }))
        .ok()
        .flatten();
        let mut inner = self.lock();
        if decoded.is_some() {
            inner.failed.remove(url);
        } else {
            inner.record_failure(url);
        }
        decoded
    }
}

#[cfg(not(target_arch = "wasm32"))]
enum FetchOutcome {
    Bytes(Vec<u8>),
    Retryable,
    Permanent,
}

/// GET with at most [`MAX_REDIRECTS`] redirects, single retry on transient errors,
/// and fallback from `530-90_` `GameBanana` thumbnail variants to the full URL.
#[cfg(not(target_arch = "wasm32"))]
fn http_get(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    if let Some(bytes) = http_get_with_retry(agent, url) {
        return Some(bytes);
    }
    if let Some(orig) = original_gamebanana_url(url) {
        return http_get_with_retry(agent, &orig);
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn http_get_with_retry(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    for attempt in 0..2 {
        match http_get_once(agent, url) {
            FetchOutcome::Bytes(bytes) => return Some(bytes),
            FetchOutcome::Retryable if attempt == 0 => {}
            FetchOutcome::Retryable | FetchOutcome::Permanent => return None,
        }
    }
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn http_get_once(agent: &ureq::Agent, url: &str) -> FetchOutcome {
    let mut url = url.to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let Ok(mut resp) = agent.get(&url).call() else {
            return FetchOutcome::Retryable;
        };
        if resp.status().is_redirection() {
            let Some(location) = resp.headers().get("location").and_then(|h| h.to_str().ok())
            else {
                return FetchOutcome::Permanent;
            };
            let Some(next) = redirect_target(&url, location) else {
                return FetchOutcome::Permanent;
            };
            url = next;
            continue;
        }
        let code = resp.status().as_u16();
        if !resp.status().is_success() {
            return if code == 408 || code == 429 || code >= 500 {
                FetchOutcome::Retryable
            } else {
                FetchOutcome::Permanent
            };
        }
        return resp
            .body_mut()
            .with_config()
            .limit(MAX_DOWNLOAD)
            .read_to_vec()
            .map_or(FetchOutcome::Retryable, FetchOutcome::Bytes);
    }
    FetchOutcome::Permanent
}

/// Where a redirect from `current` to `location` leads: absolute, scheme-
/// relative, root-relative or relative. `None` for other schemes and for a
/// downgrade from https to http.
fn redirect_target(current: &str, location: &str) -> Option<String> {
    let location = location.trim();
    let scheme_of = |u: &str| {
        let lower = u.get(..8).unwrap_or(u).to_ascii_lowercase();
        if lower.starts_with("https://") {
            Some("https")
        } else if lower.starts_with("http://") {
            Some("http")
        } else {
            None
        }
    };
    let from = scheme_of(current)?;
    let target = if scheme_of(location).is_some() {
        location.to_owned()
    } else if let Some(rest) = location.strip_prefix("//") {
        format!("{from}://{rest}")
    } else {
        let after = from.len() + 3;
        let authority_end = current[after..]
            .find(['/', '?', '#'])
            .map_or(current.len(), |i| after + i);
        let origin = &current[..authority_end];
        if location.starts_with('/') {
            format!("{origin}{location}")
        } else if location
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .contains(':')
        {
            return None; // another scheme (file:, ftp:, data:)
        } else {
            let path_end = current[authority_end..]
                .find(['?', '#'])
                .map_or(current.len(), |i| authority_end + i);
            let path = &current[authority_end..path_end];
            let dir = &path[..path.rfind('/').map_or(0, |i| i + 1)];
            let dir = if dir.is_empty() { "/" } else { dir };
            format!("{origin}{dir}{location}")
        }
    };
    let to = scheme_of(&target)?;
    (from == "http" || to == "https").then_some(target)
}

/// Grid the pixels are averaged down to for [`obscured`]: 16x9 cells of 15 px
/// each at display size, so no shape smaller than a sixth of the frame survives.
const OBSCURE_W: u32 = 16;
const OBSCURE_H: u32 = 9;
/// Size the averaged grid is smoothed back up to (half the display size; the
/// UI scales it the rest of the way).
pub const OBSCURED_W: u32 = DISPLAY_W / 2;
pub const OBSCURED_H: u32 = DISPLAY_H / 2;

/// A heavily blurred copy of `img` for content the viewer has not opted into
/// (NSFW). The detail is really gone: the pixels are averaged down to a 16x9
/// grid and smoothed back up, so nothing of the original survives beyond
/// broad colour fields. About 32 KB, a fraction of a millisecond to make.
#[must_use]
pub fn obscured<P: PixelBuffer>(img: &P) -> Option<P> {
    obscure_rgba(
        img.width(),
        img.height(),
        img.rgba(),
        (OBSCURE_W, OBSCURE_H),
        (OBSCURED_W, OBSCURED_H),
    )
}

/// [`obscured`] for an image of any size and aspect (the detail gallery):
/// the longer side is averaged down to 16 cells, the shorter one in
/// proportion, and the result is a quarter of the original size.
#[must_use]
pub fn obscured_any<P: PixelBuffer>(img: &P) -> Option<P> {
    obscured_rgba_any(img.width(), img.height(), img.rgba())
}

/// Zero-copy [`obscured_any`] operating directly on an RGBA8 slice.
#[must_use]
pub fn obscured_rgba_any<P: PixelBuffer>(width: u32, height: u32, rgba: &[u8]) -> Option<P> {
    let long = width.max(height).max(1);
    let cells = |side: u32| (side * OBSCURE_W).div_ceil(long).max(1);
    let grid = (cells(width), cells(height));
    let out = ((width / 4).max(1), (height / 4).max(1));
    obscure_rgba(width, height, rgba, grid, out)
}

fn obscure_rgba<P: PixelBuffer>(
    width: u32,
    height: u32,
    rgba: &[u8],
    grid: (u32, u32),
    out: (u32, u32),
) -> Option<P> {
    let needed = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)?;
    if rgba.len() < needed || width == 0 || height == 0 || grid.0 == 0 || grid.1 == 0 {
        return None;
    }
    let small = resize_rgba_region(rgba, width, (0, 0, width, height), grid);
    let big = resize_rgba_region(&small, grid.0, (0, 0, grid.0, grid.1), out);
    Some(P::from_rgba_vec(out.0, out.1, big))
}

struct AxisWeights {
    starts: Vec<u32>,
    counts: Vec<u32>,
    weights: Vec<f32>,
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "pixel coordinate and filter kernel math stay well below 2^24"
)]
fn build_triangle_weights(src_len: u32, dst_len: u32) -> AxisWeights {
    let scale = src_len as f32 / dst_len as f32;
    let radius = if scale > 1.0 { scale } else { 1.0 };
    let inv_radius = 1.0 / radius;
    let max_idx = src_len.saturating_sub(1);

    let mut starts = Vec::with_capacity(dst_len as usize);
    let mut counts = Vec::with_capacity(dst_len as usize);
    let est_taps = ((radius * 2.0).ceil() as usize + 2) * dst_len as usize;
    let mut weights = Vec::with_capacity(est_taps);

    for d in 0..dst_len {
        let center = (d as f32 + 0.5) * scale - 0.5;
        let left = ((center - radius).floor().max(0.0) as u32).min(max_idx);
        let right = ((center + radius).ceil().min(max_idx as f32).max(0.0) as u32).min(max_idx);
        let tap_start = weights.len();
        let mut sum = 0.0f32;
        for s in left..=right {
            let dist = (s as f32 - center).abs() * inv_radius;
            let w = (1.0 - dist).max(0.0);
            weights.push(w);
            sum += w;
        }
        if sum > 0.0 {
            let inv_sum = 1.0 / sum;
            for w in &mut weights[tap_start..] {
                *w *= inv_sum;
            }
        }
        starts.push(left);
        counts.push(right - left + 1);
    }
    AxisWeights {
        starts,
        counts,
        weights,
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped 0..=255 channel values safely convert to u8"
)]
fn resize_rgba_region(
    src: &[u8],
    src_stride_px: u32,
    crop: (u32, u32, u32, u32),
    dst: (u32, u32),
) -> Vec<u8> {
    let (crop_x, crop_y, crop_w, crop_h) = crop;
    let (dst_w, dst_h) = dst;
    let out_width = dst_w as usize;
    let out_height = dst_h as usize;
    let stride_bytes = src_stride_px as usize * 4;
    let crop_x_bytes = crop_x as usize * 4;

    let hx = build_triangle_weights(crop_w, dst_w);
    let vy = build_triangle_weights(crop_h, dst_h);

    let mut row_cache: VecDeque<(u32, Vec<[f32; 4]>)> = VecDeque::new();
    let mut recycled: Vec<Vec<[f32; 4]>> = Vec::new();
    let mut acc = vec![[0.0f32; 4]; out_width];
    let mut out = Vec::with_capacity(out_width * out_height * 4);

    let mut v_offset = 0usize;
    for dy in 0..out_height {
        let y_start = vy.starts[dy];
        let y_count = vy.counts[dy];
        let y_end = y_start + y_count;
        let v_weights = &vy.weights[v_offset..v_offset + y_count as usize];
        v_offset += y_count as usize;

        while let Some((cached_y, _)) = row_cache.front() {
            if *cached_y < y_start {
                if let Some((_, buf)) = row_cache.pop_front() {
                    recycled.push(buf);
                }
            } else {
                break;
            }
        }

        let next_needed = row_cache.back().map_or(y_start, |(last_y, _)| last_y + 1);
        for sy in next_needed..y_end {
            let mut hbuf = recycled
                .pop()
                .unwrap_or_else(|| vec![[0.0f32; 4]; out_width]);
            let row_base = (crop_y as usize + sy as usize) * stride_bytes + crop_x_bytes;
            let src_row = &src[row_base..row_base + crop_w as usize * 4];
            let mut h_offset = 0usize;
            for dx in 0..out_width {
                let xs = hx.starts[dx] as usize;
                let xc = hx.counts[dx] as usize;
                let ws = &hx.weights[h_offset..h_offset + xc];
                h_offset += xc;
                let mut sum = [0.0f32; 4];
                for (i, &w) in ws.iter().enumerate() {
                    let p = (xs + i) * 4;
                    sum[0] += f32::from(src_row[p]) * w;
                    sum[1] += f32::from(src_row[p + 1]) * w;
                    sum[2] += f32::from(src_row[p + 2]) * w;
                    sum[3] += f32::from(src_row[p + 3]) * w;
                }
                hbuf[dx] = sum;
            }
            row_cache.push_back((sy, hbuf));
        }

        acc.fill([0.0f32; 4]);
        let base_cached_y = row_cache.front().map_or(y_start, |(y, _)| *y);
        for (i, &vw) in v_weights.iter().enumerate() {
            let sy = y_start + u32::try_from(i).unwrap_or(0);
            let cache_idx = (sy - base_cached_y) as usize;
            let hrow = &row_cache[cache_idx].1;
            for dx in 0..out_width {
                acc[dx][0] += hrow[dx][0] * vw;
                acc[dx][1] += hrow[dx][1] * vw;
                acc[dx][2] += hrow[dx][2] * vw;
                acc[dx][3] += hrow[dx][3] * vw;
            }
        }
        for px in &acc {
            out.push((px[0] + 0.5).clamp(0.0, 255.0) as u8);
            out.push((px[1] + 0.5).clamp(0.0, 255.0) as u8);
            out.push((px[2] + 0.5).clamp(0.0, 255.0) as u8);
            out.push((px[3] + 0.5).clamp(0.0, 255.0) as u8);
        }
    }
    out
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "image dimensions <= MAX_DIMENSION fit comfortably in f64/u32"
)]
fn fit_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let wratio = f64::from(max_w) / f64::from(src_w);
    let hratio = f64::from(max_h) / f64::from(src_h);
    let ratio = wratio.min(hratio);
    let dst_w = ((f64::from(src_w) * ratio).round() as u32).clamp(1, max_w);
    let dst_h = ((f64::from(src_h) * ratio).round() as u32).clamp(1, max_h);
    (dst_w, dst_h)
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "crop dimensions bounded by MAX_DIMENSION fit in u32"
)]
fn fill_crop_rect(src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> (u32, u32, u32, u32) {
    if u64::from(src_w) * u64::from(dst_h) > u64::from(dst_w) * u64::from(src_h) {
        let crop_w = ((u64::from(src_h) * u64::from(dst_w)) / u64::from(dst_h)).max(1) as u32;
        let crop_x = (src_w - crop_w) / 2;
        (crop_x, 0, crop_w, src_h)
    } else {
        let crop_h = ((u64::from(src_w) * u64::from(dst_h)) / u64::from(dst_w)).max(1) as u32;
        let crop_y = (src_h - crop_h) / 2;
        (0, crop_y, src_w, crop_h)
    }
}

/// Decode and size to `shape`, dropping raw compressed bytes before resampling.
fn decode<P: PixelBuffer>(bytes: Vec<u8>, shape: Shape) -> Option<P> {
    let mut reader = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    drop(bytes);

    let rgba = img.into_rgba8();
    let (src_w, src_h) = rgba.dimensions();
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let raw = rgba.into_raw();
    match shape {
        Shape::Fill(dst_w, dst_h) if dst_w > 0 && dst_h > 0 => {
            if src_w == dst_w && src_h == dst_h {
                return Some(P::from_rgba_vec(dst_w, dst_h, raw));
            }
            let crop = fill_crop_rect(src_w, src_h, dst_w, dst_h);
            let out = resize_rgba_region(&raw, src_w, crop, (dst_w, dst_h));
            Some(P::from_rgba_vec(dst_w, dst_h, out))
        }
        Shape::Fit(max_w, max_h) if max_w > 0 && max_h > 0 && (src_w > max_w || src_h > max_h) => {
            let dst = fit_dimensions(src_w, src_h, max_w, max_h);
            let out = resize_rgba_region(&raw, src_w, (0, 0, src_w, src_h), dst);
            Some(P::from_rgba_vec(dst.0, dst.1, out))
        }
        Shape::Fill(..) | Shape::Fit(..) => Some(P::from_rgba_vec(src_w, src_h, raw)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type TestCache = Cache<RgbaImage>;

    fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .expect("encode png");
        out.into_inner()
    }

    const THUMB_BYTES: usize = (DISPLAY_W * DISPLAY_H * 4) as usize;

    #[test]
    fn cache_evicts_least_recently_used_over_budget() {
        let fetches = Arc::new(AtomicUsize::new(0));
        let counter = fetches.clone();
        let cache = TestCache::with_fetcher(2 * THUMB_BYTES, move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            Some(png(64, 36, [10, 20, 30]))
        });

        assert!(cache.get_or_fetch("a").is_some());
        assert!(cache.get_or_fetch("b").is_some());
        // Hit: no fetch, and `a` becomes the most recently used.
        assert!(cache.get_or_fetch("a").is_some());
        assert_eq!(fetches.load(Ordering::SeqCst), 2);

        // Third entry exceeds the budget: `b` (least recently used) goes.
        assert!(cache.get_or_fetch("c").is_some());
        assert_eq!(fetches.load(Ordering::SeqCst), 3);
        assert!(cache.get("a").is_some());
        assert!(cache.get("b").is_none());
        assert!(cache.get("c").is_some());

        assert!(cache.get_or_fetch("b").is_some());
        assert_eq!(fetches.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_panicking_fetch_or_decode_counts_as_a_failed_image() {
        let cache = TestCache::with_fetcher(10 * THUMB_BYTES, |_| panic!("decoder bug"));
        assert!(cache.get_or_fetch("https://x.test/bad.png").is_none());
        assert!(cache.has_failed("https://x.test/bad.png"));
    }

    #[test]
    fn cache_decodes_to_display_size() {
        // Wider than 16:9 so the cover crop is exercised.
        let cache =
            TestCache::with_fetcher(10 * THUMB_BYTES, |_| Some(png(1000, 400, [200, 100, 50])));
        let img = cache.get_or_fetch("x").expect("decoded image");
        assert_eq!((img.width(), img.height()), (DISPLAY_W, DISPLAY_H));
        assert_eq!(img.rgba().len(), THUMB_BYTES);
        assert_eq!(&img.rgba()[..4], &[200, 100, 50, 255]);
    }

    #[test]
    fn a_large_source_lands_in_the_cache_at_display_bytes() {
        let cache = TestCache::with_fetcher(THUMB_BYTES, |_| Some(png(2000, 1500, [60, 120, 200])));
        let thumb = cache.get_or_fetch("large").expect("decoded image");
        assert_eq!((thumb.width(), thumb.height()), (DISPLAY_W, DISPLAY_H));
        assert_eq!(thumb.rgba().len(), THUMB_BYTES);
        assert_eq!(cache.usage(), (THUMB_BYTES, 1));

        let fitted_bytes = (720 * 540 * 4) as usize;
        let gallery =
            TestCache::with_fetcher(fitted_bytes, |_| Some(png(2000, 1500, [60, 120, 200])))
                .shaped(Shape::Fit(960, 540));
        let fitted = gallery.get_or_fetch("large").expect("decoded image");
        assert_eq!((fitted.width(), fitted.height()), (720, 540));
        assert_eq!(fitted.rgba().len(), fitted_bytes);
        assert_eq!(gallery.usage(), (fitted_bytes, 1));
    }

    /// Two pictures with the same colours but different fine detail (a
    /// one-pixel checkerboard against its inverse, i.e. "text" vs. its
    /// negative) come out the same: the detail does not survive.
    #[test]
    fn obscured_removes_detail() {
        let make = |invert: bool| {
            let mut rgba = Vec::with_capacity(THUMB_BYTES);
            for y in 0..DISPLAY_H {
                for x in 0..DISPLAY_W {
                    let on = ((x + y) % 2 == 0) != invert;
                    let v = if on { 255 } else { 0 };
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
            }
            RgbaImage::from_rgba(DISPLAY_W, DISPLAY_H, &rgba)
        };
        let (a, b) = (
            obscured(&make(false)).unwrap(),
            obscured(&make(true)).unwrap(),
        );
        assert_eq!((a.width(), a.height()), (OBSCURED_W, OBSCURED_H));
        assert_eq!(a.rgba().len(), (OBSCURED_W * OBSCURED_H * 4) as usize);
        let max_diff = a
            .rgba()
            .iter()
            .zip(b.rgba())
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        assert!(max_diff <= 4, "detail leaked: {max_diff}");
        // Mid grey everywhere, not a dimmed copy of the pattern.
        assert!(a.rgba().chunks(4).all(|p| (120..=136).contains(&p[0])));
        // Coarse structure (left half black, right half white) survives as
        // broad fields, so the output is a real blur of this image, not a
        // fixed placeholder: dark on the left edge, light on the right.
        let mut split = Vec::with_capacity(THUMB_BYTES);
        for _y in 0..DISPLAY_H {
            for x in 0..DISPLAY_W {
                let v = if x < DISPLAY_W / 2 { 0 } else { 255 };
                split.extend_from_slice(&[v, v, v, 255]);
            }
        }
        let split = obscured(&RgbaImage::from_rgba(DISPLAY_W, DISPLAY_H, &split)).unwrap();
        let px = |x: u32, y: u32| split.rgba()[((y * OBSCURED_W + x) * 4) as usize];
        for y in [0, OBSCURED_H / 2, OBSCURED_H - 1] {
            assert!(px(0, y) < 30, "left {}", px(0, y));
            assert!(
                px(OBSCURED_W - 1, y) > 225,
                "right {}",
                px(OBSCURED_W - 1, y)
            );
            // The edge itself is soft, not a hard step.
            let mid = px(OBSCURED_W / 2, y);
            assert!((40..=215).contains(&mid), "edge {mid}");
        }
        // A malformed buffer is refused, not a panic.
        assert!(
            obscure_rgba::<RgbaImage>(
                10,
                10,
                &[0u8; 3],
                (OBSCURE_W, OBSCURE_H),
                (OBSCURED_W, OBSCURED_H)
            )
            .is_none()
        );
    }

    #[test]
    fn thumb_url_skips_svg_placeholders_for_raster_screenshots() {
        assert!(!is_raster_image_url(
            "https://luxus.github.io/deadlock-mods/images/commend.svg"
        ));
        assert!(!is_raster_image_url(
            "https://example.com/preview.SVG?v=2#top"
        ));
        assert!(is_raster_image_url(
            "https://luxus.github.io/deadlock-mods/images/commend.webp"
        ));

        let mixed = ModDto {
            thumbnail_url: Some("https://luxus.github.io/deadlock-mods/images/commend.svg".into()),
            images: vec![
                "https://luxus.github.io/deadlock-mods/images/commend.svg".into(),
                "https://luxus.github.io/deadlock-mods/images/commend.png".into(),
            ],
            ..ModDto::default()
        };
        assert_eq!(
            thumb_url(&mixed).as_deref(),
            Some("https://luxus.github.io/deadlock-mods/images/commend.png")
        );

        let svg_only = ModDto {
            thumbnail_url: Some("https://luxus.github.io/deadlock-mods/images/commend.svg".into()),
            images: vec!["https://luxus.github.io/deadlock-mods/images/commend.svg".into()],
            ..ModDto::default()
        };
        assert_eq!(thumb_url(&svg_only), None);
    }

    /// The gallery cache: images fit inside the box with their aspect kept
    /// (small ones stay small), the byte budget holds however many are
    /// fetched, and `remove`/`clear` give the memory back.
    #[test]
    fn fit_cache_keeps_aspect_and_stays_within_budget() {
        const BOX: (u32, u32) = (960, 540);
        let full = (BOX.0 * BOX.1 * 4) as usize;
        let small = png(300, 200, [1, 2, 3]);
        let tall = png(500, 1000, [1, 2, 3]);
        let wide = png(1920, 1080, [9, 9, 9]);
        let cache = TestCache::with_fetcher(3 * full, move |url| {
            Some(match url {
                "small" => small.clone(),
                "tall" => tall.clone(),
                _ => wide.clone(),
            })
        })
        .shaped(Shape::Fit(BOX.0, BOX.1));
        let size = |url: &str| {
            let img = cache.get_or_fetch(url).expect("decoded");
            (img.width(), img.height())
        };
        assert_eq!(size("wide-0"), BOX);
        assert_eq!(size("small"), (300, 200));
        assert_eq!(size("tall"), (270, 540));
        for i in 1..20 {
            size(&format!("wide-{i}"));
            let (used, count) = cache.usage();
            assert!(used <= 3 * full, "{used} over budget");
            assert!(count <= 5);
        }
        // The most recent images are the ones kept.
        assert!(cache.get("wide-19").is_some() && cache.get("wide-18").is_some());
        assert!(cache.get("wide-0").is_none());
        cache.remove("wide-19");
        assert!(cache.get("wide-19").is_none());
        assert!(cache.usage().0 <= 2 * full);
        cache.clear();
        assert_eq!(cache.usage(), (0, 0));
    }

    #[test]
    fn obscured_any_keeps_aspect_and_removes_detail() {
        let make = |w: u32, h: u32, invert: bool| {
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    let v = if ((x + y) % 2 == 0) == invert { 0 } else { 255 };
                    rgba.extend_from_slice(&[v, v, v, 255]);
                }
            }
            RgbaImage::from_rgba(w, h, &rgba)
        };
        for (w, h) in [(960, 540), (405, 540), (7, 3)] {
            let a = obscured_any(&make(w, h, false)).expect("blurred");
            let b = obscured_any(&make(w, h, true)).expect("blurred");
            assert_eq!((a.width(), a.height()), ((w / 4).max(1), (h / 4).max(1)));
            let max_diff = a
                .rgba()
                .iter()
                .zip(b.rgba())
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap();
            assert!(max_diff <= 4, "{w}x{h}: detail leaked ({max_diff})");
        }
    }

    #[test]
    fn redirect_targets() {
        let t = redirect_target;
        assert_eq!(
            t("https://a.test/x/y.png", "https://b.test/z.png").as_deref(),
            Some("https://b.test/z.png")
        );
        assert_eq!(
            t("http://a.test/y.png", "https://b.test/z.png").as_deref(),
            Some("https://b.test/z.png")
        );
        assert_eq!(
            t("http://a.test/y.png", "http://b.test/z.png").as_deref(),
            Some("http://b.test/z.png")
        );
        assert_eq!(
            t("https://a.test/x/y.png?q=1", "//c.test/z.png").as_deref(),
            Some("https://c.test/z.png")
        );
        assert_eq!(
            t("https://a.test/x/y.png?q=/1", "/z.png").as_deref(),
            Some("https://a.test/z.png")
        );
        assert_eq!(
            t("https://a.test/x/y.png?q=/1", "z.png").as_deref(),
            Some("https://a.test/x/z.png")
        );
        assert_eq!(
            t("https://a.test", "z.png").as_deref(),
            Some("https://a.test/z.png")
        );
        // Downgrades and other schemes are refused.
        assert_eq!(t("https://a.test/y.png", "http://a.test/y.png"), None);
        assert_eq!(t("https://a.test/y.png", "HTTP://a.test/y.png"), None);
        assert_eq!(t("http://a.test/y.png", "file:///etc/passwd"), None);
        assert_eq!(t("http://a.test/y.png", "data:image/png;base64,AA"), None);
        assert_eq!(t("http://a.test/y.png", "ftp://a.test/y.png"), None);
    }

    /// Real HTTP: up to three redirects are followed (relative and
    /// absolute), a fourth is refused.
    #[test]
    fn fetch_follows_at_most_three_redirects() {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("server");
        let base = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let img = png(32, 18, [5, 6, 7]);
        let abs = base.clone();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let url = req.url().to_owned();
                let redirect = |to: String| {
                    tiny_http::Response::from_string("")
                        .with_status_code(302)
                        .with_header(
                            tiny_http::Header::from_bytes("Location", to.as_bytes())
                                .expect("header"),
                        )
                };
                let resp = match url.as_str() {
                    "/img.png" => tiny_http::Response::from_data(img.clone()),
                    // r3 -> r2 -> r1 -> img: three redirects.
                    "/r1" => redirect("img.png".into()),
                    "/r2" => redirect(format!("{abs}/r1")),
                    "/r3" => redirect("/r2".into()),
                    "/r4" => redirect("/r3".into()),
                    _ => tiny_http::Response::from_string("no").with_status_code(404),
                };
                let _ = req.respond(resp);
            }
        });
        let cache = TestCache::fetching(10 * THUMB_BYTES, Shape::Fill(DISPLAY_W, DISPLAY_H));
        assert!(cache.get_or_fetch(&format!("{base}/img.png")).is_some());
        assert!(cache.get_or_fetch(&format!("{base}/r3")).is_some());
        assert!(cache.get_or_fetch(&format!("{base}/r4")).is_none());
        assert!(cache.get_or_fetch(&format!("{base}/missing")).is_none());
    }

    #[test]
    fn cache_rejects_images_over_decode_limits() {
        // Tiny when encoded, but wider than MAX_DIMENSION.
        let cache = TestCache::with_fetcher(10 * THUMB_BYTES, |_| {
            Some(png(MAX_DIMENSION + 1, 8, [1, 2, 3]))
        });
        assert!(cache.get_or_fetch("huge").is_none());
        assert!(cache.has_failed("huge"));
        cache.clear_failed();
        assert!(!cache.has_failed("huge"));
        // Garbage bytes are a failure too, not a panic.
        let junk =
            TestCache::with_fetcher(THUMB_BYTES, |_| Some(vec![0xFF, 0xD8, 0xFF, 0x00, 0x01]));
        assert!(junk.get_or_fetch("junk").is_none());
    }

    #[test]
    fn original_gamebanana_url_reverses_small_variant_only() {
        assert_eq!(
            original_gamebanana_url("https://images.gamebanana.com/img/ss/mods/530-90_abc.jpg")
                .as_deref(),
            Some("https://images.gamebanana.com/img/ss/mods/abc.jpg")
        );
        assert_eq!(
            original_gamebanana_url("https://images.gamebanana.com/img/ss/mods/abc.jpg"),
            None
        );
        assert_eq!(
            original_gamebanana_url("https://example.com/530-90_abc.jpg"),
            None
        );
    }

    #[test]
    fn http_get_retries_transient_500_once() {
        let server = tiny_http::Server::http("127.0.0.1:0").expect("server");
        let base = format!("http://{}", server.server_addr().to_ip().expect("ip"));
        let img = png(32, 18, [12, 34, 56]);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = Arc::clone(&hits);
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let n = hits_srv.fetch_add(1, Ordering::SeqCst);
                let resp = if n == 0 {
                    tiny_http::Response::from_string("busy").with_status_code(503)
                } else {
                    tiny_http::Response::from_data(img.clone())
                };
                let _ = req.respond(resp);
            }
        });
        let cache = TestCache::fetching(10 * THUMB_BYTES, Shape::Fill(DISPLAY_W, DISPLAY_H));
        assert!(cache.get_or_fetch(&format!("{base}/flaky.png")).is_some());
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn into_shared_and_into_rgba_preserve_backing_and_dimensions() {
        let img = RgbaImage::from_rgba_vec(2, 2, vec![10_u8; 16]);
        let ptr = img.rgba.as_ptr();
        let shared = img.into_shared();
        assert_eq!(shared.len(), 16);
        assert_eq!(shared.as_ptr(), ptr);

        let img2 = RgbaImage::from_rgba(2, 2, &shared);
        let owned = img2.into_rgba();
        assert_eq!(owned, vec![10_u8; 16]);
    }
}
