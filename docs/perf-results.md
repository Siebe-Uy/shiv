# Benchmarks

Side-by-side measurements of **Shiv**, **Deadlock Mod Manager (DMM)**, and **Grimoire** on the same Linux reference machine (**lea**), plus Shiv's scroll, search, and CI regression baselines. Older historical baselines live in [docs/perf-history.md](perf-history.md).

## 3-way comparison — lea, 2026-12-10

- **Hardware & OS:** AMD Ryzen 7 9800X3D (8 cores), 60 GiB RAM, NVIDIA GeForce RTX 4090 (driver `620.73.04`), NixOS Linux `7.4.0-rc5-cachyos`, Hyprland on Wayland (`1920x1080 @ 60 Hz`).
- **Versions tested:**
  - `shiv 0.21.0` (`/nix/store/...-shiv-0.21.0`, native Rust + Rune `wgpu`)
  - `deadlock-mod-manager 2.4.0-unstable-2026-12-09` (Tauri + WebKitGTK)
  - `grimoire 1.35.1-unstable-2026-11-30` (Electron `44.11.5`)
- **Method (`scripts/bench_compare.py`):** 3 runs per app using isolated temporary copies of each app's warm catalog cache (`XDG_CONFIG_HOME` / `XDG_CACHE_HOME` / `XDG_DATA_HOME`). Every app stays open — Shiv is **not** closed during background checks.
  - **Startup:** time from `exec` to mapped Wayland window (`hyprctl clients -j`).
  - **Foreground (20 s):** full process tree across all systemd scopes (including Electron's `app-grimoire-<pid>.scope` main process) summed from `/proc/<pid>/smaps_rollup` and `nvidia-smi`. Landing screens: Shiv on **Browse** (`13,811` mods, thumbnails loaded, NSFW blurred), DMM on **Dashboard**, Grimoire on **Installed**.
  - **Background (60 s):** Hyprland switches to another workspace while the app stays open; after a 5 s settle window, cgroup `cpu.stat` (`usage_usec`), `smaps_rollup`, and `nvidia-smi` VRAM are sampled over 60 s.

### Median results (3 runs)

| Metric | Deadlock Mod Manager (`2.4.0`) | Grimoire (`1.35.1`) | **Shiv (`0.21.0`)** |
| --- | --- | --- | --- |
| Startup to window mapped | `203.4 ms` (`184.1–221.7 ms`) | `528.6 ms` (`467.4–531.9 ms`) | **`44.2 ms`** (`25.5–44.3 ms`) |
| Startup + 20 s FG CPU time | `22.30 s` | `2.44 s` | **`0.90 s`** |
| Foreground RAM — PSS | `836.2 MB` | `714.8 MB` | **`175.4 MB`** |
| Foreground RAM — RSS | `1,133.1 MB` | `1,217.7 MB` | **`258.7 MB`** |
| Foreground private heap (`Anonymous`) | `658.4 MB` | `385.3 MB` | **`90.9 MB`** |
| Background RAM — PSS (60 s) | `751.7 MB` | `593.9 MB` | **`174.9 MB`** |
| Background RAM — RSS (60 s) | `1,048.7 MB` | `1,099.0 MB` | **`258.2 MB`** |
| Background private heap (60 s) | `573.8 MB` | `278.3 MB` | **`90.3 MB`** |
| Background CPU over 60 s | `3.622 s` (`6.04%` of 1 core) | `1.174 s` (`1.96%` of 1 core) | **`0.005 s`** (**`0.008%` of 1 core**) |
| GPU VRAM (FG / BG, RTX 4090) | `6 MiB` / `6 MiB` | `103 MiB` / `103 MiB` | **`65 MiB` / `49 MiB`** |
| Processes / threads (BG) | `3` / `103` | `8` / `88` | **`1` / `11`** |
| Installed package / Nix runtime closure | `76 MB` / `1.2 GiB` | `163 MB` / `1.6 GiB` | **`48 MB` / `148 MiB`** |

**Notes:**
- DMM's low GPU VRAM (`6 MiB`) reflects WebKitGTK falling back mostly to CPU rasterization on Linux/NVIDIA, which also explains its higher foreground (`22.3 s`) and background (`6.04%`) CPU usage.
- Shiv releases `16 MiB` of VRAM (`65 -> 49 MiB`) and retires 4 idle worker threads (`15 -> 11`) automatically when sitting in the background. Reducing idle RAM and background GPU footprint further remains an active goal.

## Shiv scroll, search, and CI baselines

Internal probes on `lea` (`v0.15.2` refactor baseline, enforced by CI Criterion + allocation gates):

| Probe | Measured on `lea` | Gate |
| --- | --- | --- |
| 60 s full-catalog scroll (60 Hz, 3,601 frames) | `1.47–1.51 ms` p50, `2.66–2.70 ms` p99, `0` frames > 16 ms | `< 16 ms` frame budget, `0` drops |
| Search keystroke rebuild (10,000+ mods, 33 keystrokes) | `0.38–0.45 ms` p50, `5.22–5.62 ms` max, `0` frames > 16 ms | `< 16 ms` per keystroke |
| 60 s idle memory growth | `-184 kB` warm / `-324 kB` cold (`0` leak growth) | `±10%` leak ceiling |
| Stripped Linux ELF binary | `43.6 MiB` (`25.0 MB` gzipped) | `< 25 MB` AppImage CI |

CI (`.github/workflows/ci.yml`) runs same-runner Criterion A/B benchmarks (`reorder` and `catalog` on `tmpfs`), allocation ceiling tests (`alloc_ceilings`, `interchange_import_peak`), and dependency budget checks (`scripts/check_dep_budget.py`), failing closed on missing logs or `>25%` regressions.

## Reproducing locally

```sh
# 3-way Linux/Wayland comparison (requires shiv, deadlock-mod-manager, grimoire on PATH)
python3 scripts/bench_compare.py --mode warm --runs 3 --fg-secs 20 --bg-secs 60

# Shiv frame/search probes & CI benches
cargo test --locked -p shiv-core --test alloc_ceilings --test interchange_import_peak
TMPDIR=/dev/shm cargo bench --locked -p shiv-core --bench reorder -- --warm-up-time 2 --measurement-time 2
TMPDIR=/dev/shm cargo bench --locked -p shiv-api --bench catalog -- --warm-up-time 2 --measurement-time 2
SHIV_FRAME_PROBE=verbose SHIV_SCROLL_SECS=60 ./target/release/shiv
SHIV_FRAME_PROBE=1 SHIV_SEARCH_PROBE=hazeskinmod ./target/release/shiv
```
