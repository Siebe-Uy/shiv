# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines (including the prior Slint `v0.12.0` software-renderer baseline), experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-12-02 (`shiv-rune` on `feat/shiv-app-rune-spike`)

Binary: local release build `target/release/shiv` (`43,831,288` bytes / `~41.80 MiB` stripped Linux ELF with `lto = true`, `opt-level = 3`, `codegen-units = 1`, `strip = true`; `AppImage` is built on release CI, last shipped at `20.70 MB` in `v0.9.1` under Slint). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME` on Hyprland `wayland-1` (60 Hz output cadence).

| Dimension | Measured | Reference / Gate | Notes |
|---|---|---|---|
| Idle RSS, catalog loaded (15 s) | **263.2 MB** `VmRSS` / **201.4 MB** `Pss` / **91.5 MB** `RssAnon` warm (`VmHWM 373.9 MB`); **307.2 MB** `VmRSS` / **243.3 MB** `Pss` / **113.1 MB** `RssAnon` cold cache | Slint CPU gate was `< 150 MB`; Rune GPU tracks `Pss` + `RssAnon` | Vulkan/`wgpu` compositor + driver libraries account for shared `RssFile`/`RssShmem`; private heap stays `91.5–113.1 MB` |
| Idle RSS after 60 s more | **263.2 MB** (`263,192 kB`) warm / **307.2 MB** (`307,236 kB`) cold (**0 kB growth**, `0.0 %`) | leak gate: ±10 % | holds |
| Idle CPU over 60 s | **0 ticks** warm (`101 → 101`) & cold (`161 → 161`, `delta_ticks=0`) | 0 ticks | holds |
| 60 s full-list scroll (`25,000 px/s`) | Run 2 (`3,601` frames, `final_y=720,200`): **0 frames > 16 ms** (`cpu_total` p50 `1.38 ms`, p99 `3.43 ms`, max `15.69 ms`; `update` p50 `1.19 ms`, max `15.54 ms`; `encode` p50 `180 µs`, max `3.82 ms`; `wall_present` p50 `1.42 ms`, max `15.73 ms`). Run 1 (`3,595` frames, initial warm stream): `over_16ms=4` (`p99=3.40 ms`, max `61.72 ms`) | `< 16 ms` | holds (0 over-budget frames in steady warm scroll; 4 initial startup/stream frames in Run 1) |
| Mid-scroll RSS (~50 s in 60 s scroll) | `VmRSS` **440.4 MB** (`440,356 kB`), `VmHWM` **442.9 MB** (`442,888 kB`), `Pss` **376.8 MB**, `RssAnon` **254.7 MB** | Slint CPU gate was `+10 %` over idle | Active `wgpu`/Vulkan staging + Rune atlas + continuous live thumbnail streaming across all 10k+ mods raises transient RSS above idle; `ThumbPixels` stays capped at 72 entries |
| Search keystroke → list rebuilt | **0.31–0.89 ms** per keystroke (`hazeskinmod`, 3 runs, 33 keystrokes; Run 1 `346–891 µs`, Run 2 `347–607 µs`, Run 3 `314–632 µs`); **0 frames > 16 ms** (`cpu_total` p50 `389–457 µs`, max `6.81–6.93 ms`) | `< 16 ms` per keystroke | holds (>18× margin) |
| Stripped Linux ELF binary | **41.80 MiB** (`43,831,288` B) | `< 25 MB` AppImage gate built on release CI | CI release workflow builds AppImage |

## Criterion & allocation gates — lea, 2026-12-02

- `alloc_ceilings`: 3/3 passed (`install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed.
- `reorder` Criterion: `move_mod/{25,50,99}` = `187.26 µs / 372.94 µs / 733.65 µs`; `set_pak/{25,50,99}` = `221.49 µs / 436.28 µs / 872.32 µs`; `group/{100,500,1000}` = `188.05 µs / 965.66 µs / 1.9308 ms`.
- `catalog` Criterion: `catalog/list_mods/10000` = `22.379 ms` (`332.31 MiB/s`); `query/query_indices_search/10000` = `630.64 µs`; `query/query_indices_sort_name/10000` = `2.5024 ms`; `query/catalog_index_search_nonascii/10000` = `591.80 µs`; `query/catalog_index_sort_name/10000` = `9.7329 µs`.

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
