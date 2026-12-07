<p align="center">
  <img src="style/png/shiv-banner-dark.png" alt="Shiv: Deadlock mod manager. Lean, fast, no bloat. Built in Rust." width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: GPL-3.0" src="https://img.shields.io/badge/license-GPL--3.0-c9a84c?labelColor=121110"></a>
  <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-c9a84c?labelColor=121110">
  <img alt="UI: Rune" src="https://img.shields.io/badge/UI-Rune-c9a84c?labelColor=121110">
  <img alt="Platform: Linux and Windows" src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-c9a84c?labelColor=121110">
</p>

**Shiv** is a mod manager for
[Deadlock](https://store.steampowered.com/app/1422450/Deadlock/) — native,
GPU-accelerated, and fast. No Electron, no Chromium web engine: a compact
native binary that opens cleanly and stays responsive. Linux and Windows.

## What you get

- **Browse and search** the Deadlock Mods catalog — 10,000+ mods with
  thumbnails, hero and category filters, sorting, and a search that
  answers as you type.
- **Install** mods from the catalog, from a zip/rar/7z/VPK file, from a
  dropped file, or from a pasted link (GameBanana page, 1-click link,
  direct download). Each install shows progress, speed, cancel and
  retry, and lands in your **Activity** history.
- **Update everything** from Installed: one button checks every mod
  against its source and updates what changed, in place.
- **Shiv updates itself** where it can: the AppImage, portable `.exe`,
  and Windows installer fetch the new release, check its minisign signature,
  and apply it from the app. Flatpak, Nix, and distro/AUR packages (`/usr/bin/shiv`)
  point you to your package manager instead.
- **Mod pages** with an image gallery, description, files, changelog,
  comments, and the author's support links.
- **CompLock built in** ([deadlockconfig.com](https://deadlockconfig.com/)):
  stage CompLock engine settings (and restore your `gameinfo.gi` backup or
  remove CompLock any time), install their published HUD++/pak packages
  CRC-checked with live build links and HP Bars / Hitsound detection, and
  receive compatible pack updates automatically without waiting on an app release.
- **Crosshair editor** with a live preview, and **performance presets**
  (pretty, balanced, sweaty, potato) with per-setting tweaks, written to
  the game's config.
- **Themes, languages & tracker profile links**: switch themes live (including
  System / OS accent & live Omarchy sync, Brass Noir, CompLock, Deadchaps,
  Statlocker, Cursed Jade), Light/Dark mode, and 8 UI languages (`en`, `de`,
  `nl`, `fr`, `es`, `ru`, `zh-hans`, `ja`), hide unused sidebar sections, and
  auto-detect local Steam accounts for Deadlock tracker links.
- **Profiles** — separate mod sets with their own addons folders, switch
  any time.
- **Health check and repair**: finds truncated or broken mods and fixes
  them after game updates, with a preview before anything changes.
- **Move your library** between mod managers (Deadlock Mod Interchange
  bundles) — imports adopt files already in place.
- **Launch** the game through Steam with your mods, or without them.
- NSFW mods stay blurred until you turn them on; the choice resets every
  session.

## Why it feels fast

- **~158 MB PSS / ~232 MB RSS (`~67 MB` private heap)** warm idle on Linux
  with the full catalog and GPU compositor active (`0 kB` 60 s leak growth;
  `~92–93 MB` private heap during active full-list scroll) — not gigabytes of
  Chromium tabs.
- **GPU-accelerated UI** powered by Rune (`wgpu`) with virtualized mod
  rows (`0` frames over 16 ms across 60 s full-catalog scroll at 120 Hz; `1.31–1.32 ms`
  p50 / `2.15–2.18 ms` p99 / `8.63–8.71 ms` max CPU) and scroll-settled preview streaming (`MAX_COMPLETED = 24`).
- **Sub-millisecond search & sort** (`0.28–0.43 ms` median frame CPU per
  keystroke over the full catalog index with zero-copy borrowed filtering).
- **Single compact native binary** (`~43.1 MiB` stripped Linux ELF; no bundled
  Electron or web engine).

Regression gates for catalog indexing, `gameinfo`/pak allocation ceilings,
release dependency budgets, and Rune hardware baselines on `lea` live in
[docs/code-quality.md](docs/code-quality.md), [docs/proof-plan.md](docs/proof-plan.md),
and [docs/perf-results.md](docs/perf-results.md).

## Install

### Windows

Download from the [latest release](../../releases/latest):

- `Shiv-<version>-x64-setup.exe` — installer with a Start menu entry and
  an uninstaller (per user, no admin rights).
- `Shiv-<version>-x64-portable.exe` — one file, run it from anywhere.

The files are not code-signed yet, so SmartScreen may warn you: choose
**More info**, then **Run anyway**. Each file on the release page has a
`.minisig` (minisign signature) and a `.sha256` next to it if you want to verify it. See the
[Code signing policy](CODE-SIGNING-POLICY.md) for planned Authenticode signing.

### Linux: AppImage

```sh
chmod +x Shiv-*-x86_64.AppImage
./Shiv-*-x86_64.AppImage
```

### Linux: Flatpak

```sh
flatpak install --user Shiv-*-x86_64.flatpak
flatpak run io.github.baxter_society.shiv
```

Reaches the default Steam folders (native and Flatpak Steam). For a
Steam library on another drive:
`flatpak override --user --filesystem=/path/to/library io.github.baxter_society.shiv`.
Inside the sandbox Shiv cannot see whether Deadlock is already running.

### Nix

```sh
nix run github:baxter-society/shiv
```

In a flake config, add the input once:

```nix
inputs.shiv.url = "github:baxter-society/shiv";
```

### Arch Linux (AUR)

**Not published yet** (AUR registration is paused). Until then, use the
AppImage above, or build the draft from `packaging/aur/` yourself.

Shiv finds your Deadlock install through the Steam library on its own.

## For developers

```sh
git clone https://github.com/baxter-society/shiv.git
cd shiv
nix develop                # pinned toolchain + Wayland/fontconfig/Vulkan libs
cargo run --release -p shiv-rune
cargo test --workspace     # the full suite
```

Without Nix you need a recent stable Rust (edition 2024) and the usual
Wayland/X11, `libxkbcommon`, `fontconfig`, and Vulkan/Mesa libraries. On macOS
(dev only, not shipped) export `CC=/usr/bin/cc CXX=/usr/bin/cc` for the
unrar C++ build.

| Crate | Purpose |
|---|---|
| `shiv-rune` | Primary Rune GPU desktop frontend (`crates/shiv-rune`), themes, and i18n |
| `shiv-app` | UI-agnostic app logic: game locator, worker runtime, `PackStore`, thumbnail pool, CLI, link classification |
| `shiv-core` | Game detection, install, load order, profiles, health checks, launch, crosshair, performance, interchange, registries, CompLock |
| `shiv-api` | Clients for the Deadlock Mods API, GameBanana, and native `dmm-source` registries |
| `shiv-repair` | Content repair for VPKs broken by game updates |
| `vpkmanager`, `vpk-parser`, `kv-parser`, `source2-model` | VPK, KeyValues and Source 2 parsing, derived from the Deadlock Mod Manager |

The rules of the codebase are enforced by the build, not by review: no
panics on production paths, nothing blocks the UI thread, allocation
ceilings and invariant tests on the hot paths, and every push runs the
gates. Every rule traces to the bug that created it in
[docs/code-quality.md](docs/code-quality.md); the measurement law is
[docs/proof-plan.md](docs/proof-plan.md); how to work in this repo is
[AGENTS.md](AGENTS.md). Packaging lives in [`packaging/`](packaging/),
brand assets in [`style/`](style/README.md).

## License

Shiv is free software under the [GNU General Public License
v3.0](LICENSE) (`GPL-3.0`).

## Credits

[luxus](https://github.com/luxus) is a major contributor to Shiv, especially
its performance work and many of its features. Thanks also to the
[Deadlock Mod Manager](https://github.com/deadlock-mod-manager/deadlock-mod-manager)
developers for their work and API. Mod data comes from the
[Deadlock Mods](https://deadlockmods.app) API, which mirrors
[GameBanana](https://gamebanana.com). Not affiliated with Valve.
