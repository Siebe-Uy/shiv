# Comparison: DMM vs. Grimoire vs. Shiv

Side-by-side comparison of the three Deadlock mod managers based on current architecture and **Shiv (`v0.21.0`)**.

| Category / Feature | Deadlock Mod Manager (DMM) | Grimoire | Shiv (`v0.21.0`) |
| --- | --- | --- | --- |
| **Tech stack** | Tauri (Rust backend) + React/TypeScript (WebView2 / WebKitGTK) | Electron + Vite | **Native Rust GPU UI** (`rune`, no WebView) |
| **Memory & runtime** | Several hundred MB up to > 2 GB depending on WebView usage | Electron baseline overhead | Linux reference (`lea`): `~62 MB` `RssAnon` / `~150 MB` `Pss` warm idle; `0` frames > 16 ms during scroll; **`0 MB` in-match** via *Launch & Close* or CLI |
| **Catalog & offline resilience** | GameBanana via custom DMM API | GameBanana + offline full-text search | In-memory `CatalogIndex` (`< 1 ms` search across 10,000+ mods) + disk `ETag`/`304` cache + direct GameBanana fallback + custom `dmm-source` registries |
| **Downloader** | Standard downloader (community reports of `0%` stalls) | GameBanana downloads + collections | Native `ureq` downloader with HTTP `Range`/`If-Range` resume, 3x retry backoff, multi-file variant picker, and checksum verification |
| **99-pak limit** | Limited / manual workarounds | Yes (overflow folders + VPK merge) | **Yes**: automatic overflow shards `addons2..=addons10` (up to **990 paks**) with managed `gameinfo.gi` mounts |
| **Conflict detection** | Basic load-order listing | Yes (file conflicts incl. bulk-ignore & global mods) | **Yes**: directory-level VPK file conflict scanner with **Prioritize / Disable** resolution dialog |
| **Patch repair & Vanilla** | Experimental fixes | Targeted patchers (e.g. post-patch camera fixes) | **Yes**: deterministic patch repair scanner with diff preview, backup/undo, optional auto-fix on launch, and 1-click Vanilla mode |
| **Profiles & sharing** | Profiles + share codes + JSON Interchange | Profiles + `mp1:` codes + `.modprofile` | Instant switching via **symlinks** (Linux/macOS) & **NTFS junctions** (Windows); DMM share codes, Grimoire `mp1:` codes, `.modprofile` & Interchange |
| **1-click links & migration** | 1-click schemes + Grimoire import | 1-click schemes + DMM auto-import + GameBanana collections | `deadlock-mod-manager://`, `dlmm://`, `grimoire://`, `gb1click://` via single-instance IPC, auto-detect migration, collections & `.zip`/`.rar`/`.7z`/`.vpk` drops |
| **Headless CLI & auto-exit** | No | No | **Yes**: *Launch & Close* + CLI (`shiv launch`, `status`, `repair`, `update`, `profiles list\|switch`) |
| **Scope & extras** | All-in-one suite: server browser, server picker, match/hero stats, Discord RPC, Mod Foundry, crosshair/autoexec | Cosmetic power suite: Hero Locker, live 3D preview (particles/physics), ability VFX recoloring, skin shuffle | **Focused competitive toolkit**: live crosshair editor, FPS & CompLock presets with restorable backups; intentionally no 3D engine, stats tracker, or Discord RPC |
| **Platforms** | Windows-first; uneven Linux/WebKitGTK behavior | Windows + Linux (AUR, Flatpak, RPM) | **Linux-first** (native Wayland/X11, AppImage, Flatpak, Nix, Proton/Steam detection) + Windows (Inno setup + portable) + macOS |
| **Windows code signing** | **Yes** (SignPath.io) | Partial / community | Currently unsigned (SmartScreen prompt possible; SignPath.io policy documented in `CODE-SIGNING-POLICY.md`; releases carry `.minisig` signatures) |

## Choosing the right tool

- **Deadlock Mod Manager (DMM):** Fits players who want an all-in-one suite with a server browser, firewall server picker, match stats, Mod Foundry, and Discord Rich Presence, and are comfortable keeping a WebView app running.
- **Grimoire:** Fits cosmetic power users who want a per-slot Hero Locker, live 3D particle/physics previews, ability VFX recoloring, and skin shuffling.
- **Shiv:** Fits players (especially on Linux, Steam Deck, or competitive setups) who want instant startup, sub-millisecond catalog search, deterministic post-patch repair, CompLock and FPS presets, and zero memory overhead once Deadlock launches.
