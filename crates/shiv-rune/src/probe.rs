//! Env-gated frame-budget, scroll, and search probes matching `shiv-ui`.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rune::{FrameEncoded, FrameOutcome};

const BUDGET_US: u64 = 16_000;
const FRAME_CAPACITY: usize = 16_384;
const TOP_SLOW: usize = 10;
pub(crate) const SCROLL_TICK: Duration = Duration::from_millis(8);
pub(crate) const SCROLL_STEP_PX: f32 = 200.0;
pub(crate) const SEARCH_STEP_INTERVAL: Duration = Duration::from_millis(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameProbeMode {
    Off,
    Summary,
    Verbose,
}

pub(crate) fn frame_probe_mode(value: Option<&OsStr>) -> FrameProbeMode {
    let Some(raw) = value else {
        return FrameProbeMode::Off;
    };
    let Some(text) = raw.to_str() else {
        return FrameProbeMode::Summary;
    };
    if text.is_empty() || text == "0" {
        FrameProbeMode::Off
    } else if text.eq_ignore_ascii_case("verbose") {
        FrameProbeMode::Verbose
    } else {
        FrameProbeMode::Summary
    }
}

#[derive(Clone, Copy)]
struct Sample {
    offset_ms: u64,
    cpu_us: u64,
    update_us: u64,
    encode_us: u64,
    wall_us: Option<u64>,
}

pub(crate) struct FrameRecorder {
    mode: FrameProbeMode,
    recording: bool,
    reported: bool,
    window_origin: Option<Instant>,
    last_started: Option<Instant>,
    samples: Vec<Sample>,
    cadence_us: Vec<u64>,
}

impl FrameRecorder {
    pub(crate) fn new(mode: FrameProbeMode, wait_for_scroll: bool) -> Rc<RefCell<Self>> {
        let (recording, window_origin) = if wait_for_scroll {
            (false, None)
        } else {
            (true, Some(Instant::now()))
        };
        Rc::new(RefCell::new(Self {
            mode,
            recording,
            reported: false,
            window_origin,
            last_started: None,
            samples: Vec::with_capacity(FRAME_CAPACITY),
            cadence_us: Vec::with_capacity(FRAME_CAPACITY),
        }))
    }

    pub(crate) fn start_window(&mut self) {
        self.recording = true;
        self.window_origin = Some(Instant::now());
        self.last_started = None;
    }

    pub(crate) fn stop_window(&mut self) {
        self.recording = false;
        self.last_started = None;
    }

    pub(crate) fn record(&mut self, frame: &FrameEncoded) {
        if !self.recording || frame.outcome() != FrameOutcome::Drawn {
            return;
        }
        let update_us = ms_to_us(frame.update_ms().unwrap_or(0.0));
        let encode_us = ms_to_us(frame.encode_ms().unwrap_or(0.0));
        let cpu_us = update_us.saturating_add(encode_us);
        let wall_us = frame
            .started()
            .zip(frame.present_returned())
            .map(|(s, p)| duration_us(p.saturating_duration_since(s)));
        if let Some(started) = frame.started() {
            if let Some(prev) = self.last_started {
                self.cadence_us
                    .push(duration_us(started.saturating_duration_since(prev)));
            }
            self.last_started = Some(started);
        }
        let offset_ms = self.window_origin.map_or(0, |origin| {
            let now = frame.at();
            u64::try_from(now.saturating_duration_since(origin).as_millis()).unwrap_or(u64::MAX)
        });
        self.samples.push(Sample {
            offset_ms,
            cpu_us,
            update_us,
            encode_us,
            wall_us,
        });
    }

    pub(crate) fn report(&mut self) {
        if self.mode == FrameProbeMode::Off || self.reported {
            return;
        }
        self.reported = true;
        let mut cpu: Vec<u64> = self.samples.iter().map(|s| s.cpu_us).collect();
        let mut update: Vec<u64> = self.samples.iter().map(|s| s.update_us).collect();
        let mut encode: Vec<u64> = self.samples.iter().map(|s| s.encode_us).collect();
        let mut wall: Vec<u64> = self.samples.iter().filter_map(|s| s.wall_us).collect();
        print_budget_line("cpu_total", &mut cpu);
        print_budget_line("update", &mut update);
        print_budget_line("encode", &mut encode);
        if !wall.is_empty() {
            print_budget_line("wall_present", &mut wall);
        }
        print_cadence_line(&mut self.cadence_us);
        if self.mode == FrameProbeMode::Verbose {
            self.samples.sort_by(|a, b| {
                b.cpu_us
                    .cmp(&a.cpu_us)
                    .then_with(|| a.offset_ms.cmp(&b.offset_ms))
            });
            for (rank, s) in self.samples.iter().take(TOP_SLOW).enumerate() {
                let wall_s = s
                    .wall_us
                    .map_or_else(|| "n/a".to_owned(), |us| format!("{us}us"));
                eprintln!(
                    "SHIV_FRAME_PROBE slow_frame #{} t=+{}ms cpu={}us update={}us encode={}us wall={}",
                    rank + 1,
                    s.offset_ms,
                    s.cpu_us,
                    s.update_us,
                    s.encode_us,
                    wall_s,
                );
            }
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "frame durations in milliseconds are small non-negative values"
)]
fn ms_to_us(ms: f64) -> u64 {
    if !ms.is_finite() || ms <= 0.0 {
        0
    } else {
        (ms * 1_000.0).round() as u64
    }
}

fn duration_us(d: Duration) -> u64 {
    u64::try_from(d.as_micros()).unwrap_or(u64::MAX)
}

#[derive(Debug, PartialEq, Eq)]
struct Stats {
    count: usize,
    min: u64,
    p50: u64,
    p95: u64,
    p99: u64,
    max: u64,
    over_budget: usize,
}

fn percentile(sorted: &[u64], pct: usize) -> u64 {
    let rank = (sorted.len() * pct).div_ceil(100);
    let idx = rank.saturating_sub(1).min(sorted.len().saturating_sub(1));
    sorted.get(idx).copied().unwrap_or(0)
}

impl Stats {
    fn compute(samples: &mut [u64]) -> Option<Self> {
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        let count = samples.len();
        let min = samples.first().copied().unwrap_or(0);
        let max = samples.last().copied().unwrap_or(0);
        let over_budget = samples.iter().filter(|&&us| us > BUDGET_US).count();
        Some(Self {
            count,
            min,
            p50: percentile(samples, 50),
            p95: percentile(samples, 95),
            p99: percentile(samples, 99),
            max,
            over_budget,
        })
    }
}

fn print_budget_line(label: &str, samples: &mut [u64]) {
    let Some(stats) = Stats::compute(samples) else {
        eprintln!("SHIV_FRAME_PROBE {label} count=0");
        return;
    };
    eprintln!(
        "SHIV_FRAME_PROBE {label} count={} min={}us p50={}us p95={}us p99={}us max={}us over_16ms={}",
        stats.count, stats.min, stats.p50, stats.p95, stats.p99, stats.max, stats.over_budget,
    );
}

fn print_cadence_line(samples: &mut [u64]) {
    let Some(stats) = Stats::compute(samples) else {
        eprintln!("SHIV_FRAME_PROBE cadence count=0");
        return;
    };
    eprintln!(
        "SHIV_FRAME_PROBE cadence count={} p50={}us p95={}us p99={}us max={}us",
        stats.count, stats.p50, stats.p95, stats.p99, stats.max,
    );
}

pub(crate) enum ActiveProbe {
    None,
    Scroll(ScrollProbe),
    Search(SearchProbe),
}

pub(crate) struct ScrollProbe {
    duration: Duration,
    started: Option<Instant>,
    next_due: Option<Instant>,
    ticks: u64,
    y: f32,
    recorder: Option<Rc<RefCell<FrameRecorder>>>,
}

impl ScrollProbe {
    pub(crate) fn from_env(recorder: Option<Rc<RefCell<FrameRecorder>>>) -> Option<Self> {
        let secs = std::env::var("SHIV_SCROLL_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())?;
        Some(Self {
            duration: Duration::from_secs(secs),
            started: None,
            next_due: None,
            ticks: 0,
            y: 0.0,
            recorder,
        })
    }
}

pub(crate) struct SearchProbe {
    letters: Vec<char>,
    step: usize,
    next_due: Option<Instant>,
    recorder: Option<Rc<RefCell<FrameRecorder>>>,
}

impl SearchProbe {
    pub(crate) fn from_env(recorder: Option<Rc<RefCell<FrameRecorder>>>) -> Option<Self> {
        let query = std::env::var("SHIV_SEARCH_PROBE")
            .ok()
            .filter(|v| !v.is_empty())?;
        Some(Self {
            letters: query.chars().collect(),
            step: 0,
            next_due: None,
            recorder,
        })
    }
}

impl ActiveProbe {
    pub(crate) fn start_scroll(&mut self, max_y: f32, tx: &mut rune::Tx) -> bool {
        let Self::Scroll(probe) = self else {
            return false;
        };
        let now = Instant::now();
        let started = *probe.started.get_or_insert_with(|| {
            if let Some(rec) = &probe.recorder {
                rec.borrow_mut().start_window();
            }
            now
        });
        if now.saturating_duration_since(started) >= probe.duration {
            if let Some(rec) = &probe.recorder {
                let mut rec = rec.borrow_mut();
                rec.stop_window();
                rec.report();
            }
            eprintln!(
                "SHIV_SCROLL_DONE ticks={} final_y={:.0}",
                probe.ticks, probe.y
            );
            return true;
        }
        if let Some(due) = probe.next_due
            && now < due
        {
            tx.wake_after(due.saturating_duration_since(now));
            return false;
        }
        probe.y += SCROLL_STEP_PX;
        if max_y > 0.0 && probe.y > max_y {
            probe.y = 0.0;
        }
        probe.ticks += 1;
        probe.next_due = Some(now + SCROLL_TICK);
        tx.scroll_to_instant("browse-scroll", 0.0, probe.y);
        tx.wake_after(SCROLL_TICK);
        false
    }

    pub(crate) fn step_search(
        &mut self,
        tx: &mut rune::Tx,
        mut apply_prefix: impl FnMut(&str),
    ) -> bool {
        let Self::Search(probe) = self else {
            return false;
        };
        let now = Instant::now();
        if let Some(due) = probe.next_due
            && now < due
        {
            tx.wake_after(due.saturating_duration_since(now));
            return false;
        }
        if probe.step >= probe.letters.len() {
            if let Some(rec) = &probe.recorder {
                let mut rec = rec.borrow_mut();
                rec.stop_window();
                rec.report();
            }
            return true;
        }
        let prefix: String = probe.letters[..=probe.step].iter().collect();
        let t0 = Instant::now();
        apply_prefix(&prefix);
        eprintln!("SHIV_SEARCH_REFRESH {}", t0.elapsed().as_micros());
        probe.step += 1;
        if probe.step >= probe.letters.len() {
            if let Some(rec) = &probe.recorder {
                let mut rec = rec.borrow_mut();
                rec.stop_window();
                rec.report();
            }
            return true;
        }
        probe.next_due = Some(now + SEARCH_STEP_INTERVAL);
        tx.wake_after(SEARCH_STEP_INTERVAL);
        false
    }
}

pub(crate) fn start_perf_recorder_from_env() -> Option<rune_perf::Recorder> {
    let dir = std::env::var_os("SHIV_PERF_DIR").filter(|v| !v.is_empty())?;
    let cfg = rune_perf::Config::new(dir, "Shiv").build(env!("CARGO_PKG_VERSION"));
    match rune_perf::Recorder::start(cfg) {
        Ok(rec) => Some(rec),
        Err(err) => {
            eprintln!("SHIV_PERF_DIR recorder error: {err}");
            None
        }
    }
}

pub(crate) fn to_perf_frame(frame: &FrameEncoded) -> rune_perf::Frame {
    let outcome = match frame.outcome() {
        FrameOutcome::Drawn => rune_perf::Outcome::Drawn,
        FrameOutcome::Unchanged => rune_perf::Outcome::Unchanged,
        _ => rune_perf::Outcome::Skipped,
    };
    rune_perf::Frame::new(0, frame.seq(), outcome)
        .update_ms(frame.update_ms())
        .render_ms(frame.encode_ms())
        .allocated_bytes(rune_perf::take_allocated_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_probe_mode_parses_env_values() {
        assert_eq!(frame_probe_mode(None), FrameProbeMode::Off);
        assert_eq!(frame_probe_mode(Some(OsStr::new(""))), FrameProbeMode::Off);
        assert_eq!(frame_probe_mode(Some(OsStr::new("0"))), FrameProbeMode::Off);
        assert_eq!(
            frame_probe_mode(Some(OsStr::new("1"))),
            FrameProbeMode::Summary
        );
        assert_eq!(
            frame_probe_mode(Some(OsStr::new("Verbose"))),
            FrameProbeMode::Verbose
        );
    }

    #[test]
    fn rune_perf_recorder_writes_session_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cfg = rune_perf::Config::new(dir.path(), "Shiv").build("test");
        let rec = rune_perf::Recorder::start(cfg).expect("start recorder");
        let sample = rune_perf::Frame::new(0, 1, rune_perf::Outcome::Drawn)
            .update_ms(Some(0.4))
            .render_ms(Some(0.2))
            .allocated_bytes(Some(1024));
        assert!(rec.record(sample));
        assert!(rec.shutdown().is_ok());
    }
}
