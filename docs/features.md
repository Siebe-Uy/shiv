# Features

Built in native Rust with a GPU-accelerated UI (`rune` / `wgpu`) — zero Electron, zero Chromium tabs, and zero unnecessary background weight. Here is everything **Shiv (`v0.20.0`)** ships out of the box.

## Catalog, Search & Offline Resilience

- **10,000+ mods, instant search:** In-memory `CatalogIndex` answers searches and sorts in `< 1 ms` as you type, with thumbnails, hero/category filters, sorting, and virtualized scrolling built for 60/120 Hz.
- **Disk catalog cache:** Persists catalog metadata locally with HTTP `ETag` / `304 Not Modified` conditional refreshes so startup stays snappy even offline or on spotty connections.
- **Direct GameBanana fallback:** Can fall back directly to the official GameBanana API when the DMM API is rate-limited or unreachable.
- **Custom `dmm-source` registries:** Add third-party registries alongside the built-in catalog.

## Reliable Downloads & Multi-Variant Installs

- **Resilient native `ureq` downloader:** Supports HTTP `Range` / `If-Range` resume and 3× exponential backoff retries so flaky connections don't trap installs at `0%`.
- **Multi-file & multi-variant installs:** Install multiple variants or files of a mod together, pick variants cleanly, verify checksums, and track progress, speed, cancel, and retry in **Activity**.
- **In-place bulk updates:** One click in **Installed** checks every installed mod against its source and updates only what changed.

## Breaking the 99-Mod Limit

- **Automatic overflow shards:** Source 2 caps a single addons folder at 99 paks (`pak01`..`pak99`). Shiv automatically spills beyond 99 mods into sibling shards `addons2`..`addons10` (up to **990 paks** total).
- **Managed `gameinfo.gi` mounts:** Automatically keeps shard search paths mounted in load order, across installs, updates, reorders, Vanilla mode, and uninstalls.

## VPK Conflict Scanner

- **Millisecond header inspection:** Parses installed VPK directory trees directly in Rust without loading a 3D engine.
- **Cross-mod conflict dialog:** Flags overlapping game paths between enabled mods before launch and lets you **Prioritize** a winner or **Disable** conflicting mods cleanly.

## Patch Repair & 1-Click Vanilla Mode

- **Deterministic patch repair:** Scans installed mods after game updates, previews exactly what will be repaired, backs up originals, and supports undo.
- **Optional auto-fix on launch:** Automatically repairs known post-patch breakage before Deadlock starts.
- **1-click Vanilla mode:** Cleanly switches to an unmodded launch and restores your exact modded state afterwards.

## Instant Profiles & Sharing

- **Zero-copy profile switching:** Switches mod sets via **symlinks** (Linux/macOS) and **NTFS junctions** (Windows) instead of copying gigabytes of VPK files.
- **Cross-manager sharing:** Supports DMM share codes, Grimoire `mp1:` codes, `.modprofile` files, and **Deadlock Mod Interchange** bundles (including profiles and crosshairs).

## 1-Click Browser Links & Migration

- **Universal 1-click links:** Registers `deadlock-mod-manager://`, `dlmm://`, `grimoire://`, and `gb1click://` links and forwards them via single-instance IPC into a running Shiv window.
- **Auto-detect migration (`Detect Managers`):** Imports existing mod libraries and profiles from DMM or Grimoire, supports GameBanana collections, and installs local `.zip`, `.rar`, `.7z`, and `.vpk` archives (including drag-and-drop).

## Competitive Zero-Bloat Toolkit & Headless CLI

- **Launch & Close (0 MB in-match overhead):** Optionally verifies `gameinfo.gi`, launches Deadlock via Steam, and closes Shiv immediately so **0 MB** sits in RAM during your match.
- **Headless CLI:** Manage mods from scripts or terminal shortcuts without opening the window (`shiv launch`, `status`, `repair`, `update`, `profiles list|switch`).
- **CompLock integration ([deadlockconfig.com](https://deadlockconfig.com/)):** Stage CompLock engine settings with backup/restore, install CRC-checked HUD++/pak packs, and receive compatible pack updates automatically without waiting on an app release.
- **Crosshair editor & FPS presets:** Live-preview crosshair editor and tuned engine presets (`pretty`, `balanced`, `sweaty`, `potato`) with per-setting overrides.

## Themes, Languages & Self-Updates

- **Themes & live customization:** Switch between Brass Noir, System/OS accent (with live Omarchy sync), CompLock, Deadchaps, Statlocker, and Cursed Jade — in Light or Dark mode — plus 8 UI languages (`en`, `de`, `nl`, `fr`, `es`, `ru`, `zh-hans`, `ja`).
- **Minisign-verified self-updater:** AppImage, portable `.exe`, and Windows installer builds verify SHA-256 + `.minisig` signatures before updating in place (Flatpak, Nix, and AUR builds point to their package manager).
