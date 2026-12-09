# Comparison: DMM vs. Grimoire vs. Shiv

Side-by-side comparison of the three Deadlock mod managers based on market analysis and the current state of **Shiv (`v0.20.0`)**.

| Category / Feature | Deadlock Mod Manager (DMM) | Grimoire | Shiv (`v0.20.0`) |
| --- | --- | --- | --- |
| **Tech Stack** | Tauri (Rust backend) + React/TypeScript (WebView2 / WebKitGTK) | Electron + Vite | **Native Rust GPU UI** (`rune`, no WebView) |
| **RAM Footprint & Runtime** | High (several hundred MB up to > 2 GB depending on WebView usage) | High (Electron overhead) | **Low & Zero Match Overhead**: Linux reference (`lea`): ~62 MB `RssAnon` / ~150 MB `Pss` warm idle, 0 frames > 16 ms at 60 Hz scroll; **0 MB in-match** via *Launch & Close* / Headless CLI |
| **Catalog, Search & Offline Resilience** | GameBanana via custom DMM API (dependent on API availability) | GameBanana + offline full-text search | In-memory `CatalogIndex` (< 1 ms search across 10,000 mods) + **disk catalog cache** (`ETag`/`304`) + **direct GameBanana fallback** + custom `dmm-source` registries |
| **Downloader** | Standard downloader (community reports of 0% stalls) | GameBanana downloads + collections | Native `ureq` downloader with **HTTP `Range`/`If-Range` resume**, **3× retry backoff**, multi-file variant picker & checksums |
| **99-Mod Limit Solution** | Limited / workarounds | Yes (overflow folders + VPK merge) | **Yes** — overflow shards (`addons2..=addons10` up to **990 paks**) with automatic `gameinfo.gi` mounts |
| **Conflict Detection** | Basic / load order | Yes (file conflicts incl. bulk-ignore & global mods) | **Yes** — directory-level cross-mod VPK file conflict scanner with **Prioritize / Disable** dialog |
| **Patch Repair & Vanilla Mode** | Experimental fixes | Targeted patchers (e.g., camera fix after patches) | **Yes** — deterministic patch repair scanner with preview/backup/undo, **auto-fix on launch** & **1-click Vanilla mode** |
| **Profiles & Fast Switching** | Profiles + share codes + JSON Interchange | Profiles + `mp1:` codes + `.modprofile` | Instant switching via **symlinks (Linux/macOS)** & **NTFS junctions (Windows)**; DMM share codes, Grimoire `mp1:` codes, `.modprofile` & Interchange (incl. profiles & crosshairs) |
| **1-Click Browser Links & Migration** | 1-click schemes + Grimoire import | 1-click schemes + DMM auto-import + GameBanana collections | `deadlock-mod-manager://`, `dlmm://`, `grimoire://`, `gb1click://` with **single-instance IPC**, **DMM/Grimoire auto-detection** (`Detect Managers`), GameBanana collections & local archives (`zip`/`rar`/`7z`/`vpk`) |
| **Headless / CLI & Auto-Exit** | No | No | **Yes** — *Launch & Close* + Headless CLI (`shiv launch`, `status`, `repair`, `update`, `profiles list\|switch`) |
| **Extras & Scope (Bloat vs. Focus)** | All-in-one suite: server browser, server picker (firewall rules), match/hero stats, Discord RPC, Mod Foundry, crosshair/autoexec editor | Cosmetic power suite: Hero Locker, live 3D preview (particles/physics), ability VFX recoloring, skin shuffle | **Competitive & Zero-Bloat**: crosshair editor, FPS / CompLock presets — intentionally **no** 3D engine, no stats tracker, no Discord RPC |
| **Platform Support** | Windows-first; shakier Linux/WebKitGTK experience | Windows + Linux (AUR, Flatpak, RPM) | **Linux-First** (native Wayland/X11, AppImage, Flatpak, Nix, Proton/Steam detection) + Windows (Inno installer) + macOS |
| **Windows Code Signing** | **Yes** (SignPath.io) | Partial / community | Currently unsigned (SmartScreen prompt possible; SignPath.io policy documented in `CODE-SIGNING-POLICY.md`) |

## Positioning at a Glance

- **DMM:** Best fit for players who want an *all-in-one community suite* including a server browser, match stats, Mod Foundry, and Discord Rich Presence, and do not mind WebView resource overhead.
- **Grimoire:** Best fit for *cosmetic power users* looking for per-slot Hero Locker customization, live 3D previews, and VFX recoloring.
- **Shiv:** Best fit for *competitive & minimalist players (especially on Linux / Steam Deck)* who prioritize instant responsiveness, FPS / CompLock presets, patch safety, 0 MB in-match overhead, and a lean native Rust client with zero bloat.
