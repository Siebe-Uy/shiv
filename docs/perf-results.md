# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines (including `v0.13.0` pre-refactor Rune and the prior Slint `v0.12.0` software-renderer baseline), experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-12-03 (`shiv-rune` post-refactor + Rune `dev` `763a7ba7`)

Binary: local release build `target/release/shiv` (`45,201,528` bytes / `~43.11 MiB` stripped Linux ELF with `lto = true`, `opt-level = 3`, `codegen-units = 1`, `strip = true`; `perf-diag` feature off by default; `AppImage` is built on release CI, last shipped at `20.70 MB` in `v0.9.1` under Slint). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME` on Hyprland `wayland-1`.

| Dimension | Measured | Before (`v0.13.0`) → After Delta | Reference / Gate |
|---|---|---|---|
| Warm idle (16 s) | **232.5 MB** `VmRSS` / **158.0 MB** `Pss` / **63.8 MB** `RssAnon` (`VmHWM 238.8 MB`) | `VmRSS` **-30.7 MB** (-11.7 %), `Pss` **-43.4 MB** (-21.5 %), `RssAnon` **-27.7 MB** (-30.3 %), `VmHWM` **-135.1 MB** (-36.1 %), startup CPU ticks **101 → 66** (-35 %) | Rune GPU tracks `Pss` + `RssAnon`; NVIDIA Vulkan pool shrink (`49e88231`) |
| Cold idle (16 s) | **280.3 MB** `VmRSS` / **203.6 MB** `Pss` / **88.8 MB** `RssAnon` (`VmHWM 295.8 MB`) | `VmRSS` **-26.9 MB**, `Pss` **-39.7 MB** (-16.3 %), `RssAnon` **-24.3 MB** (-21.5 %), ticks **161 → 142** | Rune GPU tracks `Pss` + `RssAnon` |
| Idle RSS after 60 s more | **232.5 MB** (`232,544 kB`) warm / **280.3 MB** (`280,280 kB`) cold (**0 kB growth**, `0.0 %`) | Stays **0 kB** growth | leak gate: ±10 % |
| Idle threads & CPU over 60 s | `Threads` **14 → 13** warm & cold (`task_pool_keep_threads(0)` retires idle worker once after 10 s); **+1** retirement tick (`66 → 67` warm, `142 → 143` cold) | Pool idle threads retired cleanly | bounded idle thread exit |
| Mid-scroll RSS (50 s in 60 s scroll) | Run 2: `VmRSS` **277.7 MB** / `VmHWM` **277.7 MB** / `Pss` **201.4 MB** / `RssAnon` **90.3 MB** (Run 1: `VmRSS 318.2 MB` / `Pss 239.8 MB` / `RssAnon 108.4 MB`) | `VmRSS` **-122.2 to -162.7 MB**, `VmHWM` **-124.7 to -165.2 MB**, `Pss` **-137.0 to -175.4 MB**, `RssAnon` **-146.3 to -164.4 MB** (-57 to -65 %) | Bounded scroll decode queue + deferred off-screen fetch + zero-clone `Arc<Vec<ModDto>>` + `Pixels::from_rgba` |
| 60 s full-list scroll (120 Hz) | Run 1 (`7,181` frames): `cpu_total` p50 **1.33 ms**, p95 `2.16 ms`, p99 **2.73 ms**, max **13.91 ms**, **`over_16ms=0`** (`encode` p50 **110 µs**, `over_16ms=0`). Run 2 (`7,186` frames): `cpu_total` p50 **1.35 ms**, p95 `2.17 ms`, p99 **2.76 ms**, max **13.58 ms**, **`over_16ms=0`** (`encode` p50 **111 µs**, `over_16ms=0`) | Run 1 `over_16ms` **4 → 0**, max frame **61.72 ms → 13.58–13.91 ms** (-77 to -78 %), `encode` p50 **189 µs → 110–111 µs**, p99 **3.43 ms → 2.73–2.76 ms** | `< 16 ms` budget; 0 frames over budget |
| Search keystroke → list rebuilt | **0.49–0.84 ms** per `SHIV_SEARCH_REFRESH` (`hazeskinmod`, 3 runs, 33 keystrokes; Run 1 `486–843 µs`, Run 2 `508–800 µs`, Run 3 `530–791 µs`); **`over_16ms=0`** (`cpu_total` p50 **345–412 µs**, p99/max **6.57–7.05 ms**) | Borrowed `CatalogIndex::query_ref` eliminates per-keystroke String clones; max frame steady at `6.57–7.05 ms` | `< 16 ms` per keystroke (>35× median margin) |
| Stripped Linux ELF binary | **43.11 MiB** (`45,201,528` B) | `+1,370,240` B (`+3.1 %`) vs `43,831,288` B | `< 25 MB` AppImage CI |

### Notes on driver & GPU baseline observations

- **Vulkan ICD / Mesa lavapipe mapping:** `smaps` on `lea` (Nvidia primary GPU) shows Mesa `libLLVM.so.21.1` and `libvulkan_lvp.so` mapped during adapter enumeration because upstream `rune-gpu/src/pick.rs` enumerates `wgpu::Backends::all()`. Removing that mapping cleanly requires an upstream adapter-enumeration change in `anomalyco/rune` rather than workspace environment overrides.
- **GPU memory policy:** Head-to-head probe comparison on `lea` confirmed `GpuMemoryPolicy::Manual { block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024) }` outperforms `GpuMemoryPolicy::MemoryUsage` by `-33.0 MB` mid-scroll `VmRSS` (`291.6 MB` vs `324.7 MB` on 20–30 s scroll) and `-30.9 MB` `Pss` (`214.4 MB` vs `245.3 MB`), so `Manual` remains enabled in `crates/shiv-rune/src/main.rs`.
- **Opt-in `rune-perf` + `procwatch` diagnostics:** `SHIV_PERF_DIR=<dir>` activates bounded anomaly-only session recording (`rune_perf::Recorder` stays quiet on disk when zero `>= 16.6 ms` slow frames or `>= 8 MiB` allocations occur, verified with `--features perf-diag` on `hazeskinmod` search: 116 frames, `over_16ms=0`, p50 `466 µs`). Default builds keep `#[global_allocator]` untouched and compile `procwatch::Gauge` to zero-cost no-ops.

## Criterion & allocation gates — lea, 2026-12-03

- `alloc_ceilings`: 3/3 passed (`install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed.
- `reorder` Criterion: `move_mod/{25,50,99}` = `193.74 µs / 385.52 µs / 758.00 µs`; `set_pak/{25,50,99}` = `227.53 µs / 447.33 µs / 892.25 µs`; `group/{100,500,1000}` = `187.05 µs / 985.25 µs / 1.9255 ms`.
- `catalog` Criterion: `catalog/list_mods/10000` = `22.052 ms` (`337.25 MiB/s`); `query/query_indices_search/10000` = `636.17 µs`; `query/query_indices_sort_name/10000` = `2.5264 ms`; `query/catalog_index_search_nonascii/10000` = `595.96 µs`; `query/catalog_index_sort_name/10000` = `10.242 µs` (all within Criterion noise threshold).

## CI regression policy

- `.github/workflows/perf.yml` runs same-runner A/B criterion benches (`reorder` and `catalog`, both with `TMPDIR=/dev/shm`) plus `cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak`.
- `scripts/bench_diff_summary.py` fails closed when any log has 0 records, when a `base` bench disappears from `candidate`, or when Criterion flags `"Performance has regressed."` beyond **+25%**.

## Reproducing probes locally

```sh
cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak
TMPDIR=/dev/shm cargo bench --locked -p shiv-core --bench reorder -- --warm-up-time 2 --measurement-time 2
TMPDIR=/dev/shm cargo bench --locked -p shiv-api --bench catalog -- --warm-up-time 2 --measurement-time 2

cargo build --release --locked -p shiv-rune --bin shiv
SHIV_FRAME_PROBE=verbose SHIV_SCROLL_SECS=60 ./target/release/shiv
SHIV_FRAME_PROBE=1 SHIV_SEARCH_PROBE=hazeskinmod ./target/release/shiv

# Opt-in counting allocator + rune-perf anomaly session capture:
cargo run --release --locked -p shiv-rune --features perf-diag --bin shiv
# with SHIV_PERF_DIR=/tmp/shiv-perf
```
