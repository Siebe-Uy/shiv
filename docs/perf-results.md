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

## Shiv `v0.28.0` update — lea, 2026-12-11

Follow-up Shiv-only measurement on the same `lea` reference host after upgrading `anomalyco/rune` to `7415d795`, adding `GpuMemoryPolicy::MemoryUsage`, idle blink pause (`pause_blink`), `.on_rest(...)` off-screen/heavy-cache eviction, zero-copy `Arc<[u8]>` thumbnail sharing via `Pixels::from_shared`/`set_shared`, and `Gauge::heap` accounting:

| Metric | Shiv (`0.21.0`, 2026-12-10) | **Shiv (`0.28.0`, 2026-12-11)** | Change |
| --- | --- | --- | --- |
| Startup to window mapped | `44.2 ms` (`25.5–44.3 ms`) | `45.4 ms` (`25.1–46.2 ms`) | Parity |
| Startup + 20 s FG CPU time | `0.90 s` | `1.45 s` | Warm catalog/thumb paint |
| Foreground RAM — PSS | `175.4 MB` | `189.7 MB` | `+14.3 MB` |
| Foreground RAM — RSS | `258.7 MB` | `285.4 MB` | `+26.7 MB` |
| Foreground private heap (`Anonymous`) | `90.9 MB` | `117.0 MB` | `+26.1 MB` |
| Background RAM — PSS (60 s) | `174.9 MB` (`-0.5 MB` vs FG) | **`156.1 MB`** (**`-33.6 MB`** vs FG) | **`-18.8 MB`** |
| Background RAM — RSS (60 s) | `258.2 MB` | **`251.4 MB`** (`-34.0 MB` vs FG) | **`-6.8 MB`** |
| Background private heap (60 s) | `90.3 MB` | **`83.3 MB`** (`-33.7 MB` vs FG) | **`-7.0 MB`** |
| Background CPU over 60 s | `0.005 s` (`0.008%`) | **`0.005 s`** (**`0.008%` of 1 core**) | Parity |
| GPU VRAM (FG / BG, RTX 4090) | `65 MiB` / `49 MiB` | `85 MiB` / `63 MiB` (`-22 MiB` on rest) | Active `MemoryUsage` release |
| Threads (FG / BG) | `15` / `11` | `15` / `11` | Retire 4 idle workers |
| Stripped Linux ELF / gzipped | `43.6 MiB` / `25.0 MB` | `45.66 MiB` (`47.9 MB`) / `25.08 MiB` (`26.3 MB`) | Pre-1.0 binary |

### Linux allocator & startup A/B checks (`lea`, 2026-12-11)

- **Tuned glibc vs `mimalloc v0.1.52`:** tested `mimalloc` against Shiv's default Linux allocator (`std::alloc::System` + `mallopt(64 KiB, M_ARENA_MAX=2)` + Rune `trim_c_heap_at_rest`). `mimalloc` tightened 60 s scroll latency (`1.68 ms` p50, `2.58 ms` p99, `0` frames > 16 ms), but increased FG PSS by **`+62.0 MB`** (`251.7 MB`), BG PSS by **`+67.3 MB`** (`223.4 MB`), BG private heap by **`+70.1 MB`** (`153.4 MB`), and stripped ELF size by **`+169 KiB`** (`+52 KiB` gzipped). Kept tuned glibc.
- **`CpuFirst::Auto` vs `CpuFirst::Gpu`:** verified in Rune that both behave identically on hardware Vulkan adapters (`RTX 4090`), differing only on software adapters (`llvmpipe`/`WARP`). Kept default `CpuFirst::Auto`.

## Shiv scroll, search, and CI baselines

Internal probes on `lea` (`v0.28.0`, 120 Hz Wayland output, isolated warm catalog, enforced by CI Criterion + allocation gates):

| Probe | Measured on `lea` | Gate |
| --- | --- | --- |
| 60 s full-catalog scroll (120 Hz, 7,167 frames) | `1.80 ms` p50, `2.33 ms` p95, `3.58 ms` p99 (`5` startup/sync frames > 16 ms) | `< 16 ms` steady-state budget |
| Search keystroke rebuild (`hazeskinmod`, 21 frames) | `0.42–4.13 ms` per refresh, `1.14 ms` frame p50, `10.99 ms` max, `0` frames > 16 ms | `< 16 ms` per keystroke |
| Criterion `reorder` (`move_mod/25`, `/99`, `group/1000`, `/dev/shm`) | `174.0 µs` / `680.3 µs` / `2.01 ms` | `> 25%` regression gate |
| Criterion `catalog` (`list_mods/10000`, `query_search/10000`, `sort_name/10000`) | `15.14 ms` (`491 MiB/s`) / `429.9 µs` / `775.5 ns` | `> 25%` regression gate |
| Allocation ceilings (`alloc_ceilings`, `interchange_import_peak`) | All 4 ceiling checks green | Hard ceiling assertions |
| Stripped Linux ELF binary | `45.66 MiB` (`47,878,264 B`, `26,295,946 B` gzipped) | Dependency budget checked in CI |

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
