# Features

Shiv is a native Rust mod manager for Deadlock (`v0.30.0`) for Linux and Windows (best tested on Linux).

## Installing and managing mods

- **Catalog search:** Browse and search 13,000+ Deadlock mods with local caching, a direct GameBanana fallback when the catalog API is slow or unavailable, and hero head icons in the hero filter popover and on hero-specific mod cards.
- **Install from anywhere:** Install from the catalog, drag and drop local `.zip`, `.rar`, `.7z`, or `.vpk` files, or paste links (GameBanana pages, 1-click manager links, or direct download URLs).
- **In-place updates and load order:** Check installed mods for updates in place, spot file conflicts between mods, and go past Source 2's 99-pak directory limit (`addons2..10`).
- **Custom registries:** Add community `dmm-source` mod registries alongside the main catalog.

## CompLock built in

[CompLock](https://deadlockconfig.com/) is Deadlock's competitive performance config — tuned engine settings, HUD++, and visual pruning that typically deliver around **50% higher FPS** over vanilla settings.

- **In-place config and mod updates:** Shiv detects when CompLock updates its config or mods and updates your `gameinfo.gi` settings and installed CompLock packs directly in place — without replacing your whole `gameinfo.gi` file or making you manually swap `.vpk` pak files.
- **Reversible setup:** Stage CompLock's settings and restore your original `gameinfo.gi` backup or remove CompLock whenever you want.
- **Custom builders load straight into Shiv:** Customize your own HP Bars or Hitsounds on deadlockconfig.com and load the generated package directly into your mod list.

## Fast and lightweight

- **Much faster than the competition:** Built as a native Rust GPU application (`rune` / `wgpu`) instead of Electron or a WebView, Shiv beats both Deadlock Mod Manager and Grimoire by a wide margin on startup speed (`45 ms` vs `203 ms` / `529 ms`), idle memory (`156 MB` PSS vs `752 MB` / `594 MB`), and background CPU (`0.008%` vs `6.04%` / `1.96%`). See [Benchmarks](perf-results.md) for the full results.
- **Low background footprint:** Leaving Shiv open in the background uses near-zero CPU and minimal RAM. Once your mods are installed, you can also just launch Deadlock directly from Steam.

## Extra tools

- **Discord Rich Presence (opt-in):** Zero-dependency native gameplay RPC with 0 background threads or idle CPU when off or out of game. Reads Deadlock's `-condebug` log for live hero portraits (5 styles), game phase, match mode, party size, optional match timer, and a configurable tracker profile button (`Deadlock Labs`, `Deadchaps`, `Statlocker`, or `Deadlock API`). Supports both in-app tracking and headless Steam Launch Options (`shiv --launch-with-command -- %command%`).
- **Unified Config editor (`gameinfo.gi`, `autoexec.cfg`, Launch Options) and FPS presets:** Don't want CompLock? Search and edit `gameinfo.gi` ConVars directly, apply built-in presets (`Pretty`, `Balanced`, `Sweaty`, `Potato`), or manage `autoexec.cfg` and Steam Launch Options in one place.
- **Themes and languages:** Switch between Brass Noir, CompLock, Cursed Jade, Statlocker, Deadchaps, or live System/Omarchy colors in dark or light mode across 8 languages (`en`, `de`, `nl`, `fr`, `es`, `ru`, `zh-hans`, `ja`).
- **Post-patch repair and Vanilla launch:** Scan installed mods after game updates, preview and apply fixes (with undo), or launch Deadlock without mods in one click.
- **Crosshair editor:** Live-preview crosshair builder with selectable zoom levels (`1×`–`6×`), backdrop modes, and direct config writeback.
- **Profiles:** Content-addressed Vault with reflink/hardlink/copy deduplication (plain `citadel/addons/` directory, no symlinks required), portable `.modprofile.json` and `mp1:` share codes (GUI & CLI), DMM share IDs, and cross-manager imports, backed by integration tests.
