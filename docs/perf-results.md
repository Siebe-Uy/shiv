# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines, experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-11-29 (`main @ 37d78e7`, after `v0.9.1`)

Binary: local release build (`40,517,088` bytes unstripped; shipped Linux AppImage size gate is **20.70 MB** (`21,703,160` bytes) in `v0.9.1`, down from 21.15 MB in `v0.6.0` after `#88`). Probes ran under `nix develop` with isolated `XDG_CONFIG_HOME` / `XDG_CACHE_HOME` on Hyprland `wayland-1` (60 Hz output cadence; idle RSS/CPU verified warm at 90.2 MB, cold-cache first launch at 89.0 MB). Note: `dev-probe` binaries need `libxkbcommon`, `wayland`, and `dbus.lib` on `LD_LIBRARY_PATH` (the app dlopens `libdbus-1` at runtime since `#71`).

| Dimension | Measured | Gate | Holds |
|---|---|---|---|
| Idle RSS, catalog loaded (15 s) | 90.2 MB warm (89.0 MB cold cache) | < 150 MB | yes |
| Idle RSS after 60 s more | 90.2 MB (no growth; 89.0 MB cold cache) | leak gate: ±10 % | yes |
| Idle CPU over 60 s | 0 ticks warm (`time 00:00:00`; 1 tick cold cache settling) | 0 ticks | yes |
| Process start → first activity | warm 184–301 ms, cold 719–804 ms (3 runs each, `VmRSS > 60 MB`) | < 1.5 s cold, < 600 ms warm | yes |
| 60 s full-list scroll (25,000 px/s) | VmRSS 132.8–133.9 MB → VmHWM 140.5–140.9 MB (+5.2–6.1 %) | post-scroll within 10 % | yes |
| Scroll frame / UI-turn budget | 0 CPU frames/turns > 16 ms (`draw_cpu` p50 452–456 µs, max 4.08 ms; `turn_cpu` p50 204–206 µs, max 13.54 ms; 10,822 frames / 57,980 turns across 3 runs; run 1 had 5 wall-clock `wl_buffer.release` waits, runs 2–3 had 0 wall > 16 ms) | < 16 ms | yes |
| Search keystroke → list rebuilt | 8.5–9.1 ms first, 5.5–6.1 ms steady (`hazeskinmod`, 3 runs) | < 16 ms per keystroke | yes |
| AppImage size | 20.70 MB (`v0.9.1`) | < 25 MB | yes |

## Criterion & allocation gates — lea, 2026-11-29 (`main @ 37d78e7`)

- `alloc_ceilings`: 3/3 passed (`install_local_with`, `interchange`, `set_pak/25`); `interchange_import_peak`: 1/1 passed.
- `reorder` Criterion: `move_mod/{25,50,99}` = `188.8 µs / 388.2 µs / 738.2 µs`; `set_pak/{25,50,99}` = `224.8 µs / 440.0 µs / 870.5 µs`; `group/{100,500,1000}` = `188.8 µs / 977.1 µs / 2.13 ms`.
- `catalog` Criterion: `catalog/list_mods/10000` = `38.10 ms` (`195.2 MiB/s`); `query/query_indices_search/10000` = `647.8 µs`; `query/query_indices_sort_name/10000` = `2.44 ms`.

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
