# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines (including `v0.13.0` pre-refactor Rune and the prior Slint `v0.12.0` software-renderer baseline), experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-12-02 (`shiv-rune` post-refactor on `refactor/rune-memory-perf-architecture`)

Binary: local release build `target/release/shiv` (`43,846,520` bytes / `~41.82 MiB` stripped Linux ELF with `lto = true`, `opt-level = 3`, `codegen-units = 1`, `strip = true`; `AppImage` is built on release CI, last shipped at `20.70 MB` in `v0.9.1` under Slint). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME` on Hyprland `wayland-1`.

| Dimension | Measured | Before (`v0.13.0`) → After Delta | Reference / Gate |
|---|---|---|---|
| Warm idle (16 s) | **264.1 MB** `VmRSS` / **186.6 MB** `Pss` / **79.7 MB** `RssAnon` (`VmHWM 274.9 MB`) | `Pss` **-14.8 MB**, `RssAnon` **-11.8 MB**, `VmHWM` **-99.0 MB** (-26.5 %), startup CPU ticks **101 → 70** (-31 %) | Rune GPU tracks `Pss` + `RssAnon` |
| Cold idle (16 s) | **275.8 MB** `VmRSS` / **198.3 MB** `Pss` / **89.3 MB** `RssAnon` (`VmHWM 290.8 MB`) | `VmRSS` **-31.4 MB**, `Pss` **-45.0 MB** (-18.5 %), `RssAnon` **-23.8 MB**, `VmHWM` **-125.6 MB** (-30.2 %), ticks **161 → 100** (-38 %) | Rune GPU tracks `Pss` + `RssAnon` |
| Idle RSS after 60 s more | **264.1 MB** (`264,112 kB`) warm / **275.8 MB** (`275,836 kB`) cold (**0 kB growth**, `0.0 %`) | Stays **0 kB** growth | leak gate: ±10 % |
| Idle CPU over 60 s | **0 ticks** warm (`70 → 70`) & cold (`100 → 100`, `delta_ticks=0`) | Stays **0 ticks** | 0 ticks |
| Mid-scroll RSS (50 s in 60 s scroll) | Run 2: `VmRSS` **296.6 MB** / `VmHWM` **296.6 MB** / `Pss` **219.4 MB** / `RssAnon` **108.8 MB** (Run 1: `VmRSS 329.0 MB` / `Pss 249.6 MB` / `RssAnon 123.2 MB`) | `VmRSS` **-111.4 to -143.8 MB**, `VmHWM` **-113.9 to -146.3 MB**, `Pss` **-127.2 to -157.4 MB**, `RssAnon` **-131.5 to -145.9 MB** (-52 to -57 %) | Bounded scroll decode queue + deferred off-screen fetch + zero-clone `Arc<Vec<ModDto>>` |
| 60 s full-list scroll (120 Hz) | Run 1 (`7,185` frames): `cpu_total` p50 **0.81 ms** (`808 µs`), p95 `3.47 ms`, p99 `4.27 ms`, max `25.95 ms`, `over_16ms=4` (`encode over_16ms=0`, p50 `189 µs`). Run 2 (`7,186` frames): `cpu_total` p50 **0.87 ms** (`872 µs`), p95 `3.49 ms`, p99 `4.32 ms`, max `26.54 ms`, `over_16ms=4` (`encode over_16ms=0`, p50 `189 µs`) | Median frame CPU **1.38 ms → 0.81–0.87 ms** (-37 to -41 %), max Run 1 spike **61.72 ms → 25.95 ms** (-58 %) | `< 16 ms` budget; 4 initial settle ticks per run |
| Search keystroke → list rebuilt | **0.42–1.04 ms** per `SHIV_SEARCH_REFRESH` (`hazeskinmod`, 3 runs, 33 keystrokes; Run 1 `444–1010 µs`, Run 2 `420–855 µs`, Run 3 `421–1044 µs`); **0 frames > 16 ms** (`cpu_total` p50 **315–361 µs**, p99/max `12.39–12.70 ms`) | Frame `cpu_total` p50 **389–457 µs → 315–361 µs** (-19 to -21 %); borrowed `CatalogIndex::query_ref` eliminates per-keystroke String clones | `< 16 ms` per keystroke (>30× median margin) |
| Stripped Linux ELF binary | **41.82 MiB** (`43,846,520` B) | `+15,232` B (`+0.03 %`) vs `43,831,288` B | `< 25 MB` AppImage CI |

### Notes on driver & GPU baseline observations

- **Vulkan ICD / Mesa lavapipe mapping:** `smaps` on `lea` (`PID 3529386`, Nvidia primary GPU) shows Mesa `libLLVM.so.21.1` (`26,016 kB` RSS / `4,653 kB` PSS) and `libvulkan_lvp.so` (`5,816 kB` RSS / `5,816 kB` PSS) mapped into the process (`~31.8 MB` RSS / `~10.5 MB` PSS) because upstream `rune-gpu/src/pick.rs` enumerates `wgpu::Backends::all()`. Removing that mapping cleanly requires an upstream adapter-enumeration change in `anomalyco/rune` rather than workspace environment overrides.
- **GPU memory policy:** Head-to-head probe comparison on `lea` confirmed `GpuMemoryPolicy::Manual { block_size: (4 * 1024 * 1024)..(8 * 1024 * 1024) }` outperforms `GpuMemoryPolicy::MemoryUsage` by `-33.0 MB` mid-scroll `VmRSS` (`291.6 MB` vs `324.7 MB` on 20–30 s scroll) and `-30.9 MB` `Pss` (`214.4 MB` vs `245.3 MB`), so `Manual` remains enabled in `crates/shiv-rune/src/main.rs`.

## Criterion & allocation gates — lea, 2026-12-02

- `alloc_ceilings`: 3/3 passed (`install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed.
- `reorder` Criterion: `move_mod/{25,50,99}` = `183.63 µs / 363.17 µs / 719.27 µs`; `set_pak/{25,50,99}` = `218.06 µs / 427.67 µs / 849.59 µs`; `group/{100,500,1000}` = `182.62 µs / 942.99 µs / 1.9019 ms` (`0` regressions vs `v0.13.0`, ~1.5–3.5 % faster).
- `catalog` Criterion: `catalog/list_mods/10000` = `22.108 ms` (`336.39 MiB/s`); `query/query_indices_search/10000` = `641.23 µs`; `query/query_indices_sort_name/10000` = `2.5131 ms`; `query/catalog_index_search_nonascii/10000` = `596.28 µs`; `query/catalog_index_sort_name/10000` = `10.261 µs`.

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
```
