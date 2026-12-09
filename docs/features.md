# Features

Shiv is a native Rust mod manager for Valve's Deadlock built on the GPU-accelerated `rune` (`wgpu`) UI toolkit. There is no bundled Chromium runtime, no background telemetry daemon, and no 3D asset viewer inflating memory. Everything below ships in **Shiv (`v0.21.0`)**.

## Catalog, search, and offline resilience

- **Sub-millisecond search over 10,000+ mods:** An in-memory `CatalogIndex` filters by text, hero, and category on every keystroke in under `1 ms` using zero-copy borrowed indices and virtualized rows built for 60 Hz and 120 Hz displays.
- **Persistent disk cache with HTTP `ETag` / `304`:** Catalog responses are cached locally and revalidated conditionally so opening Shiv on a slow connection or offline still shows your catalog immediately.
- **Direct GameBanana fallback:** When the Deadlock Mods API is rate-limited or down, Shiv can query GameBanana directly instead of showing an empty screen.
- **Custom `dmm-source` registries:** Add community or private mod registries alongside the default catalog, inspect them before adding, and toggle or remove them any time.

## Downloads that finish and update in place

- **Resilient `ureq` transfer engine:** Uses HTTP `Range` and `If-Range` resume with 3x exponential backoff retries so unstable connections do not leave downloads stuck at `0%`.
- **Multi-variant and multi-file picker:** Mods with multiple variants or optional files present an explicit picker before download, verify checksums, and log speed, progress, cancel, and retry controls inside **Activity**.
- **In-place bulk updates:** One action on **Installed** checks every installed mod against its upstream source and updates only the mods whose files changed.
- **Drop-anywhere archive installs:** Drag `.zip`, `.rar`, `.7z`, or `.vpk` files onto the window (or paste a GameBanana or 1-click link) to inspect and install locally.

## Breaking Source 2's 99-pak limit

- **Automatic overflow shards (`addons2..=addons10`):** Source 2 ignores pak numbers past `pak99` inside a single `addons` folder. Once `addons` fills up, Shiv spills additional mods into sibling shard directories up to **990 paks** total.
- **Managed `gameinfo.gi` load order:** Shard search paths are updated deterministically across installs, manual reorders, profile switches, Vanilla launches, and uninstalls, governed by compile-time `InstallGuard` / `InstallPermit` invariants.

## VPK conflict scanner

- **Header-level directory inspection:** Reads VPK directory trees directly in Rust without loading game assets, flagging overlapping internal file paths between enabled mods before launch.
- **Prioritize or disable before launch:** Contested paths open an explicit resolution dialog so you choose which mod wins load order or disable conflicting mods instead of guessing why a HUD or model failed to load.

## Patch repair and 1-click Vanilla mode

- **Deterministic post-patch repair:** Game updates regularly break older VPKs. Shiv scans installed mods against current repair rules, shows a diff preview of every affected file, backs up originals, and supports undo.
- **Optional auto-fix on launch:** Repair known post-patch breakage automatically right before Deadlock starts.
- **1-click Vanilla launch:** Switch to an unmodded launch without deleting your library, then restore your exact modded `gameinfo.gi` and active shards afterwards.

## Zero-copy profiles and cross-manager migration

- **Symlinks and NTFS junctions:** Profiles switch mod sets in milliseconds using symlinks on Linux/macOS and NTFS junctions on Windows instead of copying gigabytes of VPK files.
- **Cross-manager sharing:** Import and export DMM share codes, Grimoire `mp1:` codes, `.modprofile` files, and **Deadlock Mod Interchange** bundles (carrying profiles and crosshairs).
- **1-click protocol links and auto-migration:** Handles `deadlock-mod-manager://`, `dlmm://`, `grimoire://`, and `gb1click://` links via single-instance IPC, auto-detects existing DMM or Grimoire libraries, and adopts files already on disk.

## Competitive toolkit and headless CLI

- **Launch & Close (`0 MB` in-match overhead):** Verify `gameinfo.gi`, hand Deadlock off to Steam, and exit Shiv immediately so nothing stays resident during your match.
- **Headless CLI:** Run `shiv launch`, `status`, `repair`, `update`, and `profiles list|switch` from terminal bindings or desktop shortcuts without opening a window.
- **CompLock integration ([deadlockconfig.com](https://deadlockconfig.com/)):** Stage CompLock engine configurations with restorable `gameinfo.gi` backups, install CRC-checked HUD++ / pak packs, pull compatible pack updates automatically, and confirm external `BuilderBridge` uploads explicitly before writing to disk.
- **Crosshair editor and engine presets:** Tune crosshairs with a live preview and apply engine presets (`pretty`, `balanced`, `sweaty`, `potato`) with per-setting overrides.

## Themes, localization, and verified updates

- **Six themes and eight languages:** Switch live between Brass Noir, System/OS accent (with live Omarchy sync), CompLock, Deadchaps, Statlocker, and Cursed Jade in light or dark mode, across `en`, `de`, `nl`, `fr`, `es`, `ru`, `zh-hans`, and `ja`.
- **Minisign-verified self-updater:** AppImage, portable `.exe`, and Windows installer builds verify SHA-256 and `.minisig` signatures before updating in place, while Flatpak, Nix, and AUR packages direct you to your system package manager.
