# Release performance results

Current reference baselines on **lea** (NixOS, Linux 7.3.0-rc6-cachyos, 8 cores, 60 GiB RAM, Wayland on Hyprland). Older baselines, experiments, and hardware probes live in [docs/perf-history.md](perf-history.md).

## Latest hardware baseline — lea, 2026-11-25 (`main @ b4f4a23`, before `0.6.0`)

Binary: Nix flake package (49 MB store path including `.symtab`; AppImage is the shipped Linux size gate at 21.15 MB in `v0.6.0`). Note: `dev-probe` binaries need `libxkbcommon` and `dbus.lib` on `LD_LIBRARY_PATH` (the app dlopens `libdbus-1` at runtime since `#71`).

| Dimension | Measured | Gate | Holds |
|---|---|---|---|
| Idle RSS, catalog loaded (15 s) | 103.1 MB | < 150 MB | yes |
| Idle RSS after 60 s more | 103.1 MB (no growth) | leak gate: ±10 % | yes |
| Idle CPU over 60 s | 0 ticks | 0 ticks | yes |
| Process start → first activity | warm 164–299 ms, cold 458–641 ms | < 1.5 s cold, < 600 ms warm | yes |
| 60 s full-list scroll (25,000 px/s) | VmRSS 141.2 MB → VmHWM 150.3 MB (+6.4 %) | post-scroll within 10 % | yes |
| Scroll frame / UI-turn budget | 0 frames or turns > 16 ms (21,821 frames, 3 runs) | < 16 ms | yes |
| Search keystroke → list rebuilt | 9.7 ms first, 5.1–5.4 ms steady (`hazeskinmod`) | < 16 ms per keystroke | yes |
| AppImage size | 21.15 MB (`v0.6.0`) | < 25 MB | yes |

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
