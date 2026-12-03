//! Animated WebP preview player for CompLock HUD++ damage number choices.
//!
//! Clips are derived from
//! `https://deadlockconfig.com/docs/img/hudpp/damage-{vanilla,cumulative,hidden}.mp4`
//! via:
//! `ffmpeg -y -i <clip>.mp4 -vf "fps=15,scale=320:180:flags=lanczos" -vcodec libwebp -loop 0 -lossless 0 -q:v 55 -compression_level 6 -an <clip>.webp`

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use image::AnimationDecoder;
use image::codecs::webp::WebPDecoder;
use rune::Pixels;
use shiv_app::runtime::{release_freed_memory, spawn_worker};

const VANILLA_WEBP: &[u8] = include_bytes!("../../assets/complock/damage-vanilla.webp");
const CUMULATIVE_WEBP: &[u8] = include_bytes!("../../assets/complock/damage-cumulative.webp");
const HIDDEN_WEBP: &[u8] = include_bytes!("../../assets/complock/damage-hidden.webp");

const CLIPS: [&[u8]; 3] = [VANILLA_WEBP, CUMULATIVE_WEBP, HIDDEN_WEBP];
const MIN_FRAME_DELAY: Duration = Duration::from_millis(33);
const MAX_FRAME_DELAY: Duration = Duration::from_millis(250);
const DEFAULT_FRAME_DELAY: Duration = Duration::from_millis(67);

#[derive(Default)]
struct AnimState {
    active: bool,
    closed: bool,
}

/// Lazily spawned background decoder streaming looping RGBA frames into 3 Rune `Pixels` handles.
pub(crate) struct DamageAnimPlayer {
    pixels: Arc<[Pixels; 3]>,
    active_flag: Arc<AtomicBool>,
    shared: Arc<(Mutex<AnimState>, Condvar)>,
    spawned: OnceLock<()>,
}

impl DamageAnimPlayer {
    pub(crate) fn new() -> Self {
        Self {
            pixels: Arc::new([Pixels::new(), Pixels::new(), Pixels::new()]),
            active_flag: Arc::new(AtomicBool::new(false)),
            shared: Arc::new((Mutex::new(AnimState::default()), Condvar::new())),
            spawned: OnceLock::new(),
        }
    }

    fn slot_of(choice_id: &str) -> Option<usize> {
        match choice_id {
            "vanilla" => Some(0),
            "cumulative" => Some(1),
            "hidden" => Some(2),
            _ => None,
        }
    }

    /// Returns the live animated `Pixels` handle for `choice_id` while playback is active.
    pub(crate) fn pixels_for(&self, choice_id: &str) -> Option<&Pixels> {
        if !self.active_flag.load(Ordering::Relaxed) {
            return None;
        }
        let idx = Self::slot_of(choice_id)?;
        Some(&self.pixels[idx])
    }

    /// Starts or resumes decoding when `active` is true, or pauses and drops decoded frames.
    pub(crate) fn set_active(&self, active: bool) {
        self.active_flag.store(active, Ordering::Relaxed);
        if active {
            self.ensure_worker();
        } else if self.spawned.get().is_none() {
            return;
        }
        let mut guard = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard.active = active;
        drop(guard);
        self.shared.1.notify_all();
    }

    fn ensure_worker(&self) {
        self.spawned.get_or_init(|| {
            let pixels = Arc::clone(&self.pixels);
            let active_flag = Arc::clone(&self.active_flag);
            let shared = Arc::clone(&self.shared);
            spawn_worker(
                "shiv-rune-damage-anim",
                move || damage_anim_worker(&pixels, &active_flag, &shared),
                |_| {},
            );
        });
    }
}

impl Drop for DamageAnimPlayer {
    fn drop(&mut self) {
        self.active_flag.store(false, Ordering::Relaxed);
        let mut guard = self.shared.0.lock().unwrap_or_else(PoisonError::into_inner);
        guard.active = false;
        guard.closed = true;
        drop(guard);
        self.shared.1.notify_all();
    }
}

fn open_frames(bytes: &'static [u8]) -> Option<image::Frames<'static>> {
    WebPDecoder::new(Cursor::new(bytes))
        .ok()
        .map(AnimationDecoder::into_frames)
}

fn clear_handles(pixels: &[Pixels; 3]) {
    for px in pixels {
        px.set(0, 0, Vec::new());
    }
}

/// Worker body: decodes looping animated WebP damage previews while CompLock HUD++ is visible.
fn damage_anim_worker(
    pixels: &[Pixels; 3],
    active_flag: &AtomicBool,
    shared: &(Mutex<AnimState>, Condvar),
) {
    let mut slots: [Option<image::Frames<'static>>; 3] = [None, None, None];
    let mut due = [Instant::now(); 3];

    loop {
        {
            let mut state = shared.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.closed {
                drop(state);
                drop(slots);
                clear_handles(pixels);
                return;
            }
            if !state.active {
                let had_active_frames = slots.iter().any(Option::is_some);
                if had_active_frames {
                    let dropped = std::mem::take(&mut slots);
                    drop(state);
                    drop(dropped);
                    clear_handles(pixels);
                    release_freed_memory();
                    due = [Instant::now(); 3];
                    continue;
                }
                while !state.active && !state.closed {
                    state = shared.1.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                if state.closed {
                    drop(state);
                    clear_handles(pixels);
                    return;
                }
                due = [Instant::now(); 3];
                continue;
            }
            let now = Instant::now();
            let next_wakeup = due.into_iter().min().unwrap_or(now);
            if let Some(wait) = next_wakeup.checked_duration_since(now)
                && !wait.is_zero()
            {
                let _ = shared
                    .1
                    .wait_timeout(state, wait)
                    .unwrap_or_else(PoisonError::into_inner);
                continue;
            }
        }

        let tick = Instant::now();
        for (idx, &bytes) in CLIPS.iter().enumerate() {
            if !active_flag.load(Ordering::Relaxed) {
                break;
            }
            if due[idx] > tick {
                continue;
            }
            if slots[idx].is_none() {
                slots[idx] = open_frames(bytes);
            }
            let mut next_frame = slots[idx].as_mut().and_then(Iterator::next);
            if next_frame.is_none() {
                // End of clip: rewind to frame 0 for seamless looping.
                slots[idx] = open_frames(bytes);
                next_frame = slots[idx].as_mut().and_then(Iterator::next);
            }
            if let Some(Ok(frame)) = next_frame {
                let (numer, denom) = frame.delay().numer_denom_ms();
                let raw_ms = u64::from(numer / denom.max(1));
                let delay = if raw_ms == 0 {
                    DEFAULT_FRAME_DELAY
                } else {
                    Duration::from_millis(raw_ms).clamp(MIN_FRAME_DELAY, MAX_FRAME_DELAY)
                };
                let buf = frame.into_buffer();
                let (w, h) = (buf.width(), buf.height());
                let _ = pixels[idx].replace(w, h, buf.into_raw());
                due[idx] = tick + delay;
            } else {
                slots[idx] = None;
                due[idx] = tick + Duration::from_secs(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_damage_webp_clips_decode_all_frames() {
        for (idx, &bytes) in CLIPS.iter().enumerate() {
            let frames = open_frames(bytes).expect("open animated webp");
            let mut count = 0_usize;
            for frame in frames {
                let frame = frame.expect("decode webp frame");
                assert_eq!(frame.buffer().dimensions(), (320, 180), "clip {idx}");
                let (numer, denom) = frame.delay().numer_denom_ms();
                assert!(numer / denom.max(1) > 0, "clip {idx} frame {count}");
                count += 1;
            }
            assert!(count >= 45, "clip {idx} expected >= 45 frames, got {count}");
        }
    }

    #[test]
    fn damage_anim_player_starts_inactive_streams_and_clears() {
        let player = DamageAnimPlayer::new();
        assert!(player.pixels_for("vanilla").is_none());

        player.set_active(true);
        let px = player.pixels_for("vanilla").expect("active handle").clone();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if px.size() == (320, 180) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(px.size(), (320, 180));

        player.set_active(false);
        assert!(player.pixels_for("vanilla").is_none());
        let clear_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < clear_deadline {
            if px.size() == (0, 0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(px.size(), (0, 0));
    }
}
