//! Background thumbnail/preview fetch pool and bounded Rune atlas LRU cache.

use std::cell::Cell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use rune::{Pixels, Waker};
use shiv_app::runtime::{release_freed_memory, spawn_worker};
use shiv_app::thumbs::{Cache, PixelBuffer, RgbaImage, Shape, obscured_rgba_any};

/// Transient worker-side decode budget (decoded entries are dropped once handed to the UI).
pub(crate) const THUMB_BUDGET: usize = 4 * 1024 * 1024;
const THUMB_WORKERS: usize = 3;
/// Idle timeout before a background thumbnail worker retires and frees its stack/allocator arena.
const WORKER_IDLE_TIMEOUT: Duration = Duration::from_secs(20);
/// Pending requests; older off-screen items are dropped first.
const THUMB_QUEUE: usize = 32;
/// Completed decoded buffers waiting for UI drain; capped so fast scrolling cannot accumulate RAM.
const MAX_COMPLETED: usize = 24;
/// Maximum `rune::Pixels` handles kept for Browse rows (~6 screens of 104px rows).
pub(crate) const PIXEL_CACHE_CAP: usize = 48;

#[derive(Default)]
struct ThumbQueue {
    pending: VecDeque<String>,
    need_blur: HashSet<String>,
    in_flight: Vec<String>,
    completed: VecDeque<(String, RgbaImage, Option<RgbaImage>)>,
    closed: bool,
    active_workers: usize,
    waker_signaled: bool,
    waker: Option<Waker>,
}

impl ThumbQueue {
    fn push_completed(&mut self, item: (String, RgbaImage, Option<RgbaImage>)) {
        while self.completed.len() >= MAX_COMPLETED {
            self.completed.pop_front();
        }
        self.completed.push_back(item);
    }
}

/// Bounded LIFO image worker pool backed by `shiv_app::thumbs::Cache`.
pub(crate) struct ThumbPool {
    cache: Arc<Cache<RgbaImage>>,
    shared: Arc<(Mutex<ThumbQueue>, Condvar)>,
    workers: usize,
    queue_cap: usize,
    next_worker_id: AtomicUsize,
    name_prefix: &'static str,
}

impl ThumbPool {
    /// Pool shaped for Browse card thumbnails (`240x135`).
    pub(crate) fn new() -> Self {
        Self::with_shape(
            "shiv-rune-thumb",
            THUMB_BUDGET,
            THUMB_WORKERS,
            Shape::Fill(shiv_app::thumbs::DISPLAY_W, shiv_app::thumbs::DISPLAY_H),
        )
    }

    /// Pool with a caller-chosen decode shape and worker count (workers start on demand).
    pub(crate) fn with_shape(
        name_prefix: &'static str,
        budget: usize,
        workers: usize,
        shape: Shape,
    ) -> Self {
        Self::with_shape_and_queue(name_prefix, budget, workers, THUMB_QUEUE, shape)
    }

    /// Pool with a caller-chosen decode shape, worker count, and pending queue cap.
    pub(crate) fn with_shape_and_queue(
        name_prefix: &'static str,
        budget: usize,
        workers: usize,
        queue_cap: usize,
        shape: Shape,
    ) -> Self {
        Self {
            cache: Arc::new(Cache::fetching(budget, shape)),
            shared: Arc::new((Mutex::new(ThumbQueue::default()), Condvar::new())),
            workers: workers.max(1),
            queue_cap: queue_cap.max(1),
            next_worker_id: AtomicUsize::new(0),
            name_prefix,
        }
    }

    fn spawn_worker_thread(&self) {
        let worker_cache = Arc::clone(&self.cache);
        let worker_shared = Arc::clone(&self.shared);
        let idx = self.next_worker_id.fetch_add(1, Ordering::Relaxed);
        if !spawn_worker(
            &format!("{}-{idx}", self.name_prefix),
            move || thumb_worker(&worker_cache, &worker_shared),
            |_| {},
        ) {
            let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            q.active_workers = q.active_workers.saturating_sub(1);
        }
    }

    pub(crate) fn set_waker(&self, waker: Waker) {
        let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        q.waker = Some(waker);
    }

    pub(crate) fn request(&self, url: &str) {
        self.request_with_blur(url, false);
    }

    pub(crate) fn request_with_blur(&self, url: &str, blur: bool) {
        if url.is_empty() || self.cache.has_failed(url) {
            return;
        }
        let need_spawn = {
            let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            if q.closed {
                return;
            }
            if blur {
                q.need_blur.insert(url.to_owned());
            }
            if q.in_flight.iter().any(|u| u == url) {
                return;
            }
            if let Some(pos) = q.pending.iter().position(|u| u == url) {
                q.pending.remove(pos);
            } else if q.pending.len() >= self.queue_cap {
                q.pending.pop_front();
            }
            q.pending.push_back(url.to_owned());
            let spawn = q.active_workers < self.workers
                && (q.active_workers == 0
                    || q.pending.len() + q.in_flight.len() > q.active_workers);
            if spawn {
                q.active_workers += 1;
            }
            spawn
        };
        if need_spawn {
            self.spawn_worker_thread();
        }
        self.shared.1.notify_one();
    }

    pub(crate) fn has_completed(&self) -> bool {
        let q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        !q.completed.is_empty()
    }

    pub(crate) fn drain_completed(&self) -> VecDeque<(String, RgbaImage, Option<RgbaImage>)> {
        let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        q.waker_signaled = false;
        std::mem::take(&mut q.completed)
    }

    pub(crate) fn clear(&self) {
        self.cache.clear();
        let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        q.waker_signaled = false;
        q.pending.clear();
        q.need_blur.clear();
        q.completed.clear();
    }

    #[cfg(test)]
    pub(crate) fn pending_count(&self) -> usize {
        self.shared
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending
            .len()
    }
}

impl Drop for ThumbPool {
    fn drop(&mut self) {
        let mut q = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        q.closed = true;
        self.shared.1.notify_all();
    }
}

/// Worker body: drains pending thumbnail fetches until closed or idle timeout.
fn thumb_worker(cache: &Cache<RgbaImage>, shared: &(Mutex<ThumbQueue>, Condvar)) {
    loop {
        let (url, want_blur) = {
            let mut q = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if q.closed {
                    q.active_workers = q.active_workers.saturating_sub(1);
                    return;
                }
                if let Some(url) = q.pending.pop_back() {
                    let blur = q.need_blur.remove(&url);
                    q.in_flight.push(url.clone());
                    break (url, blur);
                }
                let (next_q, wait_res) = shared
                    .1
                    .wait_timeout(q, WORKER_IDLE_TIMEOUT)
                    .unwrap_or_else(PoisonError::into_inner);
                q = next_q;
                if q.closed || (wait_res.timed_out() && q.pending.is_empty()) {
                    q.active_workers = q.active_workers.saturating_sub(1);
                    drop(q);
                    release_freed_memory();
                    return;
                }
            }
        };

        let decoded = cache.fetch_uncached(&url);
        let blurred = decoded
            .as_ref()
            .filter(|_| want_blur)
            .and_then(|img| obscured_rgba_any(img.width(), img.height(), img.rgba()));
        let mut q = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        q.in_flight.retain(|u| u != &url);
        if let Some(img) = decoded {
            q.push_completed((url, img, blurred));
            if !q.waker_signaled
                && let Some(waker) = q.waker.clone()
            {
                q.waker_signaled = true;
                waker();
            }
        }
    }
}

/// UI-thread true-LRU of `rune::Pixels` handles so Rune's `ImageAtlas` reuses slots
/// across frames without re-uploading unchanged thumbnails.
static THUMB_PIXELS_GAUGE: procwatch::Gauge = procwatch::Gauge::new("shiv.thumb_pixels");

fn rgba_byte_len(width: u32, height: u32) -> usize {
    (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4)
}

type ThumbPixelEntry = (Cell<u64>, Pixels, Option<Pixels>, usize, usize);

pub(crate) struct ThumbPixels {
    cap: usize,
    clock: Cell<u64>,
    entries: HashMap<String, ThumbPixelEntry>,
    tracked_bytes: usize,
}

impl ThumbPixels {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            clock: Cell::new(0),
            entries: HashMap::new(),
            tracked_bytes: 0,
        }
    }

    fn tick_clock(&self) -> u64 {
        let next = self.clock.get().wrapping_add(1);
        self.clock.set(next);
        next
    }

    fn touch(&self, used_at: &Cell<u64>) {
        used_at.set(self.tick_clock());
    }

    fn adjust_tracked(&mut self, old: usize, new: usize) {
        if new > old {
            let delta = new - old;
            self.tracked_bytes += delta;
            THUMB_PIXELS_GAUGE.add(delta);
        } else if old > new {
            let delta = old - new;
            self.tracked_bytes -= delta;
            THUMB_PIXELS_GAUGE.sub(delta);
        }
    }

    pub(crate) fn get(&self, url: &str) -> Option<&Pixels> {
        let (used_at, px, _, _, _) = self.entries.get(url)?;
        self.touch(used_at);
        Some(px)
    }

    /// Fail-closed thumbnail lookup: when `obscure` is true, never falls back to the raw image.
    pub(crate) fn get_display(&self, url: &str, obscure: bool) -> Option<&Pixels> {
        let (used_at, px, blurred, _, _) = self.entries.get(url)?;
        let result = if obscure { blurred.as_ref() } else { Some(px) }?;
        self.touch(used_at);
        Some(result)
    }

    pub(crate) fn ensure_obscured(&mut self, url: &str) {
        let added = {
            let Some((_, px, blurred, _, blur_bytes)) = self.entries.get_mut(url) else {
                return;
            };
            if blurred.is_some() {
                return;
            }
            let Some(Some(img)) = px.with_rgba(obscured_rgba_any::<RgbaImage>) else {
                return;
            };
            let (bw, bh) = (img.width(), img.height());
            let bytes = rgba_byte_len(bw, bh);
            *blurred = Some(Pixels::from_rgba(bw, bh, img.into_rgba()));
            *blur_bytes = bytes;
            bytes
        };
        self.adjust_tracked(0, added);
    }

    pub(crate) fn ensure_obscured_matching<F>(&mut self, mut is_nsfw: F)
    where
        F: FnMut(&str) -> bool,
    {
        if self.entries.is_empty() {
            return;
        }
        let keys: Vec<String> = self
            .entries
            .iter()
            .filter(|(url, (_, _, blurred, _, _))| blurred.is_none() && is_nsfw(url))
            .map(|(url, _)| url.clone())
            .collect();
        for url in keys {
            self.ensure_obscured(&url);
        }
    }

    pub(crate) fn insert_rgba(&mut self, url: String, width: u32, height: u32, rgba: Vec<u8>) {
        self.insert_with_blur(url, width, height, rgba, None);
    }

    pub(crate) fn insert_with_blur(
        &mut self,
        url: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
        blurred_img: Option<RgbaImage>,
    ) {
        let stamp = self.tick_clock();
        let px_bytes = rgba_byte_len(width, height);
        let mut blur_bytes = 0;
        let bpx = blurred_img.map(|img| {
            let (bw, bh) = (img.width(), img.height());
            blur_bytes = rgba_byte_len(bw, bh);
            Pixels::from_rgba(bw, bh, img.into_rgba())
        });
        if let Some((used_at, existing, existing_blur, old_px, old_blur)) =
            self.entries.get_mut(&url)
        {
            let mut old_total = *old_px;
            let mut new_total = px_bytes;
            used_at.set(stamp);
            existing.set(width, height, rgba);
            *old_px = px_bytes;
            if bpx.is_some() {
                old_total += *old_blur;
                new_total += blur_bytes;
                *existing_blur = bpx;
                *old_blur = blur_bytes;
            }
            self.adjust_tracked(old_total, new_total);
            return;
        }
        let px = Pixels::from_rgba(width, height, rgba);
        self.entries
            .insert(url, (Cell::new(stamp), px, bpx, px_bytes, blur_bytes));
        self.adjust_tracked(0, px_bytes + blur_bytes);
        while self.entries.len() > self.cap {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (used_at, _, _, _, _))| used_at.get())
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, _, _, evicted_px, evicted_blur)) = self.entries.remove(&oldest) {
                self.adjust_tracked(evicted_px + evicted_blur, 0);
            }
        }
    }

    pub(crate) fn clear_and_trim(&mut self) {
        if !self.entries.is_empty() {
            self.entries.clear();
            self.adjust_tracked(self.tracked_bytes, 0);
            release_freed_memory();
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn tracked_bytes(&self) -> usize {
        self.tracked_bytes
    }
}

impl Drop for ThumbPixels {
    fn drop(&mut self) {
        self.adjust_tracked(self.tracked_bytes, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_completed_caps_queue_at_max_completed_and_evicts_oldest() {
        let mut q = ThumbQueue::default();
        for i in 0..(MAX_COMPLETED + 10) {
            let img = RgbaImage::from_rgba_vec(1, 1, vec![0, 0, 0, 255]);
            q.push_completed((format!("https://example.test/{i}.png"), img, None));
        }
        assert_eq!(q.completed.len(), MAX_COMPLETED);
        let first = q.completed.front().map(|(u, _, _)| u.as_str());
        let last = q.completed.back().map(|(u, _, _)| u.as_str());
        assert_eq!(first, Some("https://example.test/10.png"));
        assert_eq!(
            last,
            Some(format!("https://example.test/{}.png", MAX_COMPLETED + 9).as_str())
        );
    }

    #[test]
    fn thumb_pixels_tracks_bytes_across_insert_blur_evict_and_clear() {
        let mut lru = ThumbPixels::new(2);
        assert_eq!(lru.tracked_bytes(), 0);

        lru.insert_rgba("a".into(), 4, 4, vec![0; 64]);
        assert_eq!(lru.tracked_bytes(), 64);

        lru.ensure_obscured("a");
        let with_blur = lru.tracked_bytes();
        assert!(with_blur > 64);

        // Re-inserting without blur preserves existing blurred texture bytes.
        lru.insert_rgba("a".into(), 4, 4, vec![1; 64]);
        assert_eq!(lru.tracked_bytes(), with_blur);

        lru.insert_rgba("b".into(), 2, 2, vec![0; 16]);
        assert_eq!(lru.tracked_bytes(), with_blur + 16);

        // Inserting `c` evicts `a` (oldest clock) together with its blur buffer.
        lru.insert_rgba("c".into(), 2, 2, vec![0; 16]);
        assert_eq!(lru.tracked_bytes(), 32);

        lru.clear_and_trim();
        assert_eq!(lru.tracked_bytes(), 0);
    }

    #[test]
    fn thumb_pixels_get_display_refreshes_lru_order() {
        let mut lru = ThumbPixels::new(2);
        lru.insert_rgba("a".into(), 2, 2, vec![0; 16]);
        lru.insert_rgba("b".into(), 2, 2, vec![0; 16]);
        // Reading `a` refreshes its recency, so inserting `c` evicts `b` instead of `a`.
        assert!(lru.get_display("a", false).is_some());
        lru.insert_rgba("c".into(), 2, 2, vec![0; 16]);
        assert!(lru.get("a").is_some());
        assert!(lru.get("b").is_none());
        assert!(lru.get("c").is_some());
    }
}
