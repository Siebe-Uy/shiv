# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines, experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-11-29 (`main @ c023b64`, after `#93`–`#100`)

Binary: local release build (`40,903,520` bytes unstripped; switching `vdata-history.bin` from gzip (`6,794,907` B) to LZMA2 (`5,678,224` B) saved **1,116,683 B / 1.12 MB** on the embedded asset, partially offsetting `#97`–`#100` UI/core feature additions; `AppImage` is built on release CI, last shipped at **20.70 MB** in `v0.9.1`). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` on Hyprland `wayland-1` (60 Hz output cadence; idle RSS/CPU verified warm at **70.9 MB**, cold-cache first launch at **74.2 MB**). Note: `dev-probe` binaries need `libxkbcommon`, `wayland`, and `dbus.lib` on `LD_LIBRARY_PATH` (the app dlopens `libdbus-1` at runtime since `#71`).

| Dimension | Measured | Gate | Holds |
|---|---|---|---|
| Idle RSS, catalog loaded (15 s) | **70.9 MB** warm (**74.2 MB** cold cache; down from 90.2 / 89.0 MB) | < 150 MB | yes |
| Idle RSS after 60 s more | **70.9 MB** warm / **74.2 MB** cold (0 kB growth) | leak gate: ±10 % | yes |
| Idle CPU over 60 s | **0 ticks** warm & cold (`delta_ticks=0`) | 0 ticks | yes |
| Process start → first activity | warm **351–405 ms** (`VmRSS > 50 MB`, UI mapped) / **551.6–744.9 ms** (`VmRSS > 60 MB`, catalog settled); cold **615.3–768.6 ms** (`VmRSS > 60 MB`, 3 runs each) | < 1.5 s cold, < 600 ms warm | yes (see note below) |
| 60 s full-list scroll (25,000 px/s) | VmRSS **108.4–111.4 MB → VmHWM 115.8–117.1 MB** (`+4.0–7.6 %`; peak down **-24.7 MB** from 140.5–140.9 MB) | post-scroll within 10 % | yes |
| Scroll frame / UI-turn budget | **0 CPU frames/turns > 16 ms** (`draw_cpu` p50 `448–449 µs`, max `3.84–3.94 ms`; `turn_cpu` p50 `205–206 µs`, max **3.89–5.50 ms** vs 13.54 ms before; 10,820 frames / 57,983 turns across 3 runs; run 1 had 4 wall-clock `wl_buffer.release` waits, runs 2–3 had 0 wall > 16 ms) | < 16 ms | yes |
| Search keystroke → list rebuilt | **0.84–1.24 ms** first, **0.41–0.59 ms** steady (`hazeskinmod`, 3 runs; ~10× faster vs 8.5–9.1 / 5.5–6.1 ms) | < 16 ms per keystroke | yes |
| AppImage size | CI-built on release (`20.70 MB` in `v0.9.1`) | < 25 MB | yes |

Note on `VmRSS > 60 MB`: because `#94` (lazy `ModList`) and `#95` (deferred startup + `M_MMAP_THRESHOLD=64 KiB`) reduced total warm idle RSS from `90.2 MB` to `70.9 MB`, the mapped window now starts at `37.5–43.6 MB` (`50–204 ms`), crosses `50 MB` at `351–405 ms`, and crosses `60 MB` only once the catalog + first viewport thumbnails reach `68.0–68.7 MB` (`550–603 ms` in 50 ms polling; `551.6, 744.9, 563.9 ms` at 2 ms polling).

## Criterion & allocation gates — lea, 2026-11-29 (`main @ c023b64`)

- `alloc_ceilings`: 3/3 passed (`install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed.
- `reorder` Criterion: `move_mod/{25,50,99}` = `182.2 µs / 360.9 µs / 715.4 µs`; `set_pak/{25,50,99}` = `220.3 µs / 427.2 µs / 852.5 µs`; `group/{100,500,1000}` = `185.5 µs / 959.7 µs / 1.93 ms`.
- `catalog` Criterion: `catalog/list_mods/10000` = **22.05 ms** (**337.2 MiB/s**, **-42.1%** vs `38.10 ms`); `query/query_indices_search/10000` = `712.4 µs`; `query/query_indices_sort_name/10000` = `2.49 ms`; `query/catalog_index_search_nonascii/10000` = **621.8 µs**; `query/catalog_index_sort_name/10000` = **10.84 µs** (**230×** faster sort).

## CI regression policy

- `.github/workflows/perf.yml` runs same-runner A/B criterion benches (`reorder` and `catalog`, both with `TMPDIR=/dev/shm`) plus `cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak`.
- `scripts/bench_diff_summary.py` fails closed when any log has 0 records, when a `base` bench disappears from `candidate`, or when Criterion flags `"Performance has regressed."` beyond **+25%**.

## Reproducing probes locally

```sh
cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak
cargo clippy --locked -p shiv-ui --features dev-probe --all-targets -- -D warnings
cargo bench --locked -p shiv-core --bench reorder -- --warm-up-time 2 --measurement-time 2
cargo bench --locked -p shiv-api --bench catalog -- --warm-up-time 2 --measurement-time 2
```
