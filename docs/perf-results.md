# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines (including `v0.13.0` pre-refactor Rune and the prior Slint `v0.12.0` software-renderer baseline), experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-12-03 (`v0.15.2` full-workspace RAM/CPU/GPU/I/O refactor, commit `bef0627`)

Binary: local release build `target/release/shiv` (`45,723,192` bytes / `~43.60 MiB` stripped Linux ELF, `24,989,233` bytes gzipped with `lto = true`, `opt-level = 3`, `codegen-units = 1`, `strip = true`; `.text` = `29,296,130 B`, `.rodata` = `11,649,132 B`; `perf-diag` feature off by default; `v0.15.0`/`v0.15.1` landed CompLock build 6860 assets, animated previews, and Rust 1.100.1 updates between the archived `27b1090` doc baseline and `v0.15.1` `8668c65`; `AppImage` is built on release CI). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME` on Hyprland `wayland-1` (`FALLBACK` headless `1920x1080 @ 60 Hz` on NVIDIA GeForce RTX 4090 with physical connectors disconnected).

| Dimension | Measured | Prior `lea` Doc Baseline (`27b1090`) → After Delta | Reference / Gate |
|---|---|---|---|
| Warm idle (16 s) | **225.9 MB** `VmRSS` (`225,856 kB`) / **150.1 MB** `Pss` (`150,053 kB`) / **62.0 MB** `RssAnon` (`VmHWM 227.3 MB`) | `VmRSS` **-6.5 MB**, `Pss` **-7.9 MB**, `RssAnon` **-5.0 MB**, `VmHWM` **-8.2 MB**, startup CPU ticks **31 → 29** (**-6.5 %**) | Compact `ModDto`/`CatalogIndex` + shared HTTP pools + `M_ARENA_MAX=2` + lazy `PackStore` |
| Cold idle (16 s) | **265.9 MB** `VmRSS` (`265,920 kB`) / **190.2 MB** `Pss` (`190,160 kB`) / **79.6 MB** `RssAnon` (`VmHWM 276.7 MB`) | `VmRSS` **-6.5 MB**, `Pss` **-5.7 MB**, `RssAnon` **-5.0 MB**, `VmHWM` **-2.6 MB**, ticks **89 → 88** | Streaming `parse_catalog_reader` + `DESC_ASCII` + streaming RGBA8 thumb resampler |
| Idle RSS after 60 s more | **225.7 MB** (`225,672 kB`, **-184 kB**) warm / **265.6 MB** (`265,596 kB`, **-324 kB**) cold | Negative growth (memory reclaimed on idle worker exit) | leak gate: ±10 % |
| Idle threads & CPU over 60 s | `Threads` **14 → 10** warm & cold; **0 ticks** warm (`29 → 29`), **+1** retirement tick cold (`88 → 89`) | Retires 4 idle thumb workers (vs `14 → 13` before); 0 warm ticks | bounded idle thread exit |
| Mid-scroll RSS (50 s in 60 s scroll, warm cache) | Run 1: `VmRSS` **278.0 MB** / `VmHWM` **278.0 MB** / `Pss` **200.4 MB** / `RssAnon` **91.5 MB** (`Threads 10`); Run 2: `VmRSS` **275.2 MB** / `VmHWM` **275.2 MB** / `Pss` **197.6 MB** / `RssAnon` **88.6 MB** (`Threads 10`) | Run 2 `VmRSS` **-5.0 MB**, `Pss` **-6.3 MB**, `RssAnon` **-4.7 MB** | Shared true-LRU `ThumbPixels` + virtualized lists + `M_ARENA_MAX=2` |
| 60 s full-list scroll (60 Hz headless) | Clean verification pair (`3,601` frames each, `final_y=720,200`): Run 1 `cpu_total` p50 **1.47 ms**, p95 **2.34 ms**, p99 **2.66 ms**, max **9.89 ms**, **`over_16ms=0`** (`encode` p50 **204 µs**); Run 2 `cpu_total` p50 **1.51 ms**, p95 **2.39 ms**, p99 **2.70 ms**, max **10.37 ms**, **`over_16ms=0`** (`encode` p50 **199 µs**) | `over_16ms=0` across both 60 s runs (note: initial cold-start Run 1 saw 2 transient host spikes while Run 2 and both verification runs had `0` over budget) | `< 16 ms` budget; 0 frames over budget |
| Search keystroke → list rebuilt | **0.31–2.26 ms** per `SHIV_SEARCH_REFRESH` (`hazeskinmod`, 3 runs, 33 keystrokes); **`over_16ms=0`** (`cpu_total` p50 **378–447 µs**, p99/max **5.22–5.62 ms**) | Max frame **5.95–6.56 ms → 5.22–5.62 ms** (**-12 % to -14 %**, `over_16ms=0`); trades ~1 ms ASCII desc scan for ~5–8 MB RSS savings | `< 16 ms` per keystroke (>7× worst-case margin) |
| Stripped Linux ELF binary | **43.60 MiB** (`45,723,192` B ELF; `24,989,233` B gzipped; `.text` `29,296,130` B, `.rodata` `11,649,132` B) | Includes `v0.15.0`/`v0.15.1` CompLock data & UI additions; `check_dep_budget.py` green | `< 25 MB` AppImage CI |

### Notes on driver & GPU baseline observations

- **Vulkan ICD / Mesa lavapipe mapping:** `smaps` on `lea` (Nvidia primary GPU) shows Mesa `libLLVM.so.21.1` and `libvulkan_lvp.so` mapped during adapter enumeration because upstream `rune-gpu/src/pick.rs` enumerates `wgpu::Backends::all()`. Removing that mapping cleanly requires an upstream adapter-enumeration change in `anomalyco/rune` rather than workspace environment overrides.
- **GPU memory policy:** Head-to-head probe comparison on `lea` confirmed `GpuMemoryPolicy::Manual { block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024) }` outperforms `GpuMemoryPolicy::MemoryUsage` by `-33.0 MB` mid-scroll `VmRSS` (`291.6 MB` vs `324.7 MB` on 20–30 s scroll) and `-30.9 MB` `Pss` (`214.4 MB` vs `245.3 MB`), so `Manual` remains enabled in `crates/shiv-rune/src/main.rs`.
- **Opt-in `rune-perf` + `procwatch` diagnostics:** `SHIV_PERF_DIR=<dir>` activates bounded anomaly-only session recording (`rune_perf::Recorder` stays quiet on disk when zero `>= 16.6 ms` slow frames or `>= 8 MiB` allocations occur, verified with `--features perf-diag` on `hazeskinmod` search: 116 frames, `over_16ms=0`, p50 `466 µs`). Default builds keep `#[global_allocator]` untouched and compile `procwatch::Gauge` to zero-cost no-ops.

## Criterion & allocation gates — lea, 2026-12-03 (A/B `v0.15.1` `8668c65` → `bef0627`)

- `alloc_ceilings`: 3/3 passed (`0.21 s`: `install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed (`0.78 s`).
- Same-runner Criterion A/B (`--baseline v0151`, verified by `scripts/bench_diff_summary.py`, **14/14 improved, 0 regressions**):
  - `catalog/list_mods/10000`: `22.502 ms` (`330.51 MiB/s`) → **`15.421 ms`** (`482.25 MiB/s`, **-31.47 %**)
  - `query/query_indices_search/10000`: `630.62 µs` → **`433.27 µs`** (**-30.99 %**)
  - `query/query_indices_sort_name/10000`: `2.5873 ms` → **`2.4633 ms`** (**-4.79 %**)
  - `query/catalog_index_search_nonascii/10000`: `614.12 µs` → **`502.30 µs`** (**-17.95 %**)
  - `query/catalog_index_sort_name/10000`: `10.233 µs` → **`757.28 ns`** (**-92.58 %**)
  - `reorder/move_mod/{25,50,99}`: `186.59 / 367.51 / 737.08 µs` → **`166.42 (-10.60 %) / 329.27 (-10.40 %) / 650.20 µs (-11.79 %)`**
  - `reorder/set_pak/{25,50,99}`: `222.42 / 442.96 / 877.72 µs` → **`203.80 (-8.63 %) / 405.45 (-8.47 %) / 803.55 µs (-8.45 %)`**
  - `reorder/group/{100,500,1000}`: `188.04 / 975.71 / 1915.5 µs` → **`159.01 (-15.12 %) / 815.21 (-16.45 %) / 1683.0 µs (-12.14 %)`**

## CI regression policy

- `.github/workflows/ci.yml` (`perf` job) runs same-runner A/B criterion benches (`reorder` and `catalog`, both with `TMPDIR=/dev/shm`) plus `cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak`.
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
