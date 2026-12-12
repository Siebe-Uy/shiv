# Comparison

Each Deadlock mod manager focuses on different priorities. Shiv is much newer than Deadlock Mod Manager (DMM) and Grimoire, so this page covers both where Shiv is strong today and where it is still rough or incomplete.

## Where Shiv is not good yet

- **New project (started November 2026):** Shiv is much younger than DMM and Grimoire, so you can still run into occasional bugs or rough edges. It is backed by a well-suited automated test suite and bugs get fixed quickly; Linux is the best-tested platform right now.
- **No 3D models or mature skin support:** There is no 3D model/particle preview, no Hero Locker, no skin shuffling, and no VFX recoloring. If cosmetics and skins are your focus, **Grimoire** is far ahead.
- **Profiles have less field mileage:** Vault-backed profile switching and cross-manager imports are covered by integration tests (`crates/shiv-core/tests/profiles.rs`), but have not had the years of real-world mileage that DMM and Grimoire have.
- **No community suite extras:** No server browser, server picker, or match stats. If you want an all-in-one community suite, **Deadlock Mod Manager** is the better fit.
- **Unsigned Windows builds:** Windows `.exe` downloads currently trigger SmartScreen (`.minisig` and `.sha256` verification files are provided; planned signing is in `CODE-SIGNING-POLICY.md`).

## Real benchmarks (all three apps running)

DMM and Grimoire were measured on `2026-12-10` and Shiv `0.28.0` on `2026-12-11` on the same Linux machine (NixOS, Linux `7.4.0-rc5-cachyos`, Ryzen 7 9800X3D, RTX 4090, 60 GiB RAM, Hyprland/Wayland), median of 3 runs via [`scripts/bench_compare.py`](../scripts/bench_compare.py). Every app stays open in the background during measurement — Shiv is **not** closed to game the numbers.

| Metric (median of 3 runs) | Deadlock Mod Manager (`2.4.0`, 2026-12-10) | Grimoire (`1.35.1`, 2026-12-10) | **Shiv (`0.28.0`, 2026-12-11)** |
| --- | --- | --- | --- |
| **Startup to window mapped** | `203 ms` | `529 ms` | **`45 ms`** |
| **Foreground RAM (PSS / RSS)** | `836 MB` / `1,133 MB` | `715 MB` / `1,218 MB` | **`190 MB` / `285 MB`** |
| **Background RAM (PSS / RSS, 60 s)** | `752 MB` / `1,049 MB` | `594 MB` / `1,099 MB` | **`156 MB` / `251 MB`** |
| **Background CPU (60 s idle)** | `3.62 s` (`6.04%` of 1 core) | `1.17 s` (`1.96%` of 1 core) | **`0.005 s` (`0.008%` of 1 core)** |
| **GPU VRAM (FG / BG, RTX 4090)** | `6 MiB` / `6 MiB` *(WebKitGTK mostly CPU-rasterized)* | `103 MiB` / `103 MiB` | **`85 MiB` / `63 MiB`** |
| **Processes / threads (BG)** | `3` procs / `103` threads | `8` procs / `88` threads | **`1` proc / `11` threads** |
| **Package / Nix runtime closure** | `76 MB` / `1.2 GiB` | `163 MB` / `1.6 GiB` | **`48 MB` / `148 MiB`** |

Full run-by-run logs, methodology, and Shiv's scroll/search probes are in [Benchmarks](perf-results.md).

## Feature comparison

| Area | Deadlock Mod Manager | Grimoire | Shiv (`v0.30.0`) |
| --- | --- | --- | --- |
| **UI stack** | Tauri + React (WebKitGTK / WebView2) | Electron + Chromium | Native Rust GPU UI (`rune`) |
| **Installing mods** | DMM store, 1-click links, local files, custom sources | GameBanana browse, collections, 1-click links, local files | Catalog + GameBanana fallback, drag-and-drop archives, pasted links, custom sources |
| **CompLock (`deadlockconfig.com`)** | Manual install & manual file swaps on update | Manual install & manual file swaps on update | **Built in:** detects CompLock config & mod updates and updates them in place without replacing `gameinfo.gi` or swapping pak files; direct HP Bar & Hitsound builder loading |
| **Config & FPS presets** | Performance / autoexec tools | Autoexec editor | Built-in FPS presets (`Pretty`, `Balanced`, `Sweaty`, `Potato`) as an alternative to CompLock + unified `gameinfo.gi` ConVar, `autoexec.cfg`, and Launch Options editor |
| **Skins & cosmetics** | Hero Skins tab, Mod Foundry | **Best in class:** Hero Locker, 3D previews, VFX recoloring, skin shuffle | Basic mod install only (no 3D viewer, no Hero Locker) |
| **99-pak limit & conflicts** | Basic load-order list | Overflow folders, VPK merge, overlap view | Overflow shards (`addons2..10`, up to 990 paks) + VPK file conflict dialog |
| **Patch repair & Vanilla** | Experimental fixes | Targeted patchers | Scanner with diff preview, backup/undo, and 1-click Vanilla launch |
| **Profiles** | Mature profiles, share codes, Interchange | Mature profiles, `mp1:` codes, `.modprofile` | Content-addressed Vault (reflink/hardlink/copy dedup, plain `addons/` dir), `mp1:` share codes, `.modprofile.json`, DMM shares, and Interchange bundles (`tests/profiles.rs` integration-tested; newer in the field) |
| **Discord Rich Presence** | Basic app / status presence | — | **Most advanced (opt-in, zero idle CPU):** native zero-dep IPC showing live hero portrait (5 styles), phase, match mode, party size, match timer, configurable tracker profile button (`Deadlock Labs`, `Deadchaps`, `Statlocker`, `Deadlock API`), plus headless Steam `--launch-with-command -- %command%` mode |
| **Community extras** | Server browser, server picker, match stats | Cosmetic tools | Focused on mods, CompLock, Discord RPC, and speed (no server browser or match stats) |
| **Maturity & platforms** | Established on Windows & Linux | Established on Windows & Linux | Started Nov 2026; can still have bugs, backed by a strong test suite & fast fixes; Linux best tested, Windows builds unsigned |

## Which one should you pick?

- **Deadlock Mod Manager:** Best if you want a mature, all-in-one community app with a server browser, server picker, match stats, and signed Windows releases.
- **Grimoire:** Best if you care about skins and cosmetics — Hero Locker, live 3D model/particle previews, VFX recoloring, and mature profiles.
- **Shiv:** Best if your priorities are installing mods fast, integrated CompLock (~50% higher FPS + in-place updates + custom builders), and a fast native client with first-class Linux support — knowing it is a newer project (started November 2026) that is actively maintained and improving fast.
