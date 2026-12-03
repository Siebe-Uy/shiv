# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines (including `v0.13.0` pre-refactor Rune and the prior Slint `v0.12.0` software-renderer baseline), experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-12-03 (`shiv-rune` hot-path + build/CI pass, Rune `dev` `763a7ba7`)

Binary: local release build `target/release/shiv` (`45,205,240` bytes / `~43.11 MiB` stripped Linux ELF, `24,452,374` bytes gzipped with `lto = true`, `opt-level = 3`, `codegen-units = 1`, `strip = true`; `.text` = `29,289,474 B`, `.rodata` = `11,153,516 B`; `perf-diag` feature off by default; `AppImage` is built on release CI, last shipped at `20.70 MB` in `v0.9.1` under Slint). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME` on Hyprland `wayland-1`.

| Dimension | Measured | Before (`main` `910e3de`) → After Delta | Reference / Gate |
|---|---|---|---|
| Warm idle (16 s) | **232.4 MB** `VmRSS` (`232,384 kB`) / **157.9 MB** `Pss` (`157,924 kB`) / **67.0 MB** `RssAnon` (`VmHWM 235.5 MB`) | `VmHWM` **-3.3 MB**, startup CPU ticks **66 → 31** (**-53 %**), `bin_pss` `29,380 kB` | Precomputed blurbs/thumbs + $O(1)$ lookup + cached header filters |
| Cold idle (16 s) | **272.4 MB** `VmRSS` (`272,436 kB`) / **195.9 MB** `Pss` (`195,886 kB`) / **84.6 MB** `RssAnon` (`VmHWM 279.3 MB`) | `VmRSS` **-7.9 MB**, `Pss` **-7.7 MB**, `RssAnon` **-4.2 MB**, `VmHWM` **-16.5 MB**, ticks **142 → 89** (**-37 %**) | Zero-alloc ASCII HTML/BBCode blurb parser |
| Idle RSS after 60 s more | **232.4 MB** (`232,384 kB`) warm / **272.4 MB** (`272,436 kB`) cold (**0 kB growth**, `0.0 %`) | Stays **0 kB** growth | leak gate: ±10 % |
| Idle threads & CPU over 60 s | `Threads` **14 → 13** warm & cold; **+1** retirement tick (`31 → 32` warm, `89 → 90` cold) | Pool idle threads retired cleanly | bounded idle thread exit |
| Mid-scroll RSS (50 s in 60 s scroll) | Run 1: `VmRSS` **279.2 MB** / `VmHWM` **279.2 MB** / `Pss` **202.9 MB** / `RssAnon` **92.2 MB**; Run 2: `VmRSS` **280.2 MB** / `VmHWM` **280.2 MB** / `Pss` **203.9 MB** / `RssAnon` **93.3 MB** | Eliminated Run 1 `318.2 MB` spike (`-39.0 MB` `VmRSS`, `-36.9 MB` `Pss`) | Precomputed `RowMeta` (`Arc<[RowMeta]>`) eliminates per-frame HTML parse & URL clones |
| 60 s full-list scroll (120 Hz) | Run 1 (`7,174` frames): `cpu_total` p50 **1.32 ms**, p95 **1.91 ms**, p99 **2.18 ms**, max **8.63 ms**, **`over_16ms=0`** (`encode` p50 **111 µs**). Run 2 (`7,182` frames): `cpu_total` p50 **1.31 ms**, p95 **1.90 ms**, p99 **2.15 ms**, max **8.71 ms**, **`over_16ms=0`** (`encode` p50 **109 µs**) | Max frame **13.58–13.91 ms → 8.63–8.71 ms** (**-37 %**), p99 **2.73–2.76 ms → 2.15–2.18 ms** (**-21 %**), p95 **2.16–2.17 ms → 1.90–1.91 ms** (**-12 %**) | `< 16 ms` budget; 0 frames over budget |
| Search keystroke → list rebuilt | **0.37–1.00 ms** per `SHIV_SEARCH_REFRESH` (`hazeskinmod`, 3 runs, 33 keystrokes); **`over_16ms=0`** (`cpu_total` p50 **279–432 µs**, p99/max **5.95–6.56 ms**) | Max frame **6.57–7.05 ms → 5.95–6.56 ms** (`over_16ms=0`) | `< 16 ms` per keystroke (>35× median margin) |
| Stripped Linux ELF binary | **43.11 MiB** (`45,205,240` B ELF; `24,452,374` B gzipped) | `+3,712 B` (`+0.01 %`) ELF; `-2,074 B` gzipped | `< 25 MB` AppImage CI |
| Workspace tests & dev profile | `cargo test --locked --workspace` **8.07 s** warm; `shiv-repair` **29.61 s → 1.15 s** (`0.93 s` test exec); `install_permit` **0.09 s** (`0.02 s` test exec, no nested `target/install-permit-check` rebuild) | **~25.7× faster** `shiv-repair` tests; eliminates 393 MB/28.6 s cold `install_permit` rebuild on CI | Dev deps `debug = false`, first-party `line-tables-only`; direct `rustc` metadata proof |

### Notes on driver & GPU baseline observations

- **Vulkan ICD / Mesa lavapipe mapping:** `smaps` on `lea` (Nvidia primary GPU) shows Mesa `libLLVM.so.21.1` and `libvulkan_lvp.so` mapped during adapter enumeration because upstream `rune-gpu/src/pick.rs` enumerates `wgpu::Backends::all()`. Removing that mapping cleanly requires an upstream adapter-enumeration change in `anomalyco/rune` rather than workspace environment overrides.
- **GPU memory policy:** Head-to-head probe comparison on `lea` confirmed `GpuMemoryPolicy::Manual { block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024) }` outperforms `GpuMemoryPolicy::MemoryUsage` by `-33.0 MB` mid-scroll `VmRSS` (`291.6 MB` vs `324.7 MB` on 20–30 s scroll) and `-30.9 MB` `Pss` (`214.4 MB` vs `245.3 MB`), so `Manual` remains enabled in `crates/shiv-rune/src/main.rs`.
- **Opt-in `rune-perf` + `procwatch` diagnostics:** `SHIV_PERF_DIR=<dir>` activates bounded anomaly-only session recording (`rune_perf::Recorder` stays quiet on disk when zero `>= 16.6 ms` slow frames or `>= 8 MiB` allocations occur, verified with `--features perf-diag` on `hazeskinmod` search: 116 frames, `over_16ms=0`, p50 `466 µs`). Default builds keep `#[global_allocator]` untouched and compile `procwatch::Gauge` to zero-cost no-ops.

## Criterion & allocation gates — lea, 2026-12-03

- `alloc_ceilings`: 3/3 passed (`0.21 s`: `install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed (`0.83 s`).
- `reorder` Criterion (vs `before-final` on `main` `910e3de`): `move_mod/{25,50,99}` = `179.30 µs (-3.64 %) / 354.88 µs (-2.27 %) / 702.40 µs (-2.49 %)`; `set_pak/{25,50,99}` = `213.71 µs (-1.55 %) / 422.84 µs (-1.17 %) / 842.43 µs (-1.49 %)`; `group/{100,500,1000}` = `181.69 µs / 945.11 µs / 1.9108 ms` (within noise).
- `catalog` Criterion: `catalog/list_mods/10000` = `22.189 ms` (`335.16 MiB/s`); `query/query_indices_search/10000` = `639.82 µs`; `query/query_indices_sort_name/10000` = `2.5107 ms`; `query/catalog_index_search_nonascii/10000` = `596.23 µs`; `query/catalog_index_sort_name/10000` = `10.274 µs` (all within ±2 % noise).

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
