# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]
## [0.31.0](https://github.com/baxter-society/shiv/compare/v0.30.0...v0.31.0) - 2026-12-12

### Features
- *(ui)* add modal/popover springs and reorder drag handle ([#108](https://github.com/baxter-society/shiv/pull/108))
## [0.30.0](https://github.com/baxter-society/shiv/compare/v0.29.1...v0.30.0) - 2026-12-12

### Features
- *(ui,cli)* support mp1 share codes, .modprofile.json export/import, and vault stats

### Fixes
- *(ui)* key thumbnail placeholder and overlay elements in mod cards
## [0.29.1](https://github.com/baxter-society/shiv/compare/v0.29.0...v0.29.1) - 2026-12-11

### Fixes
- *(gameinfo)* align SearchPaths with Grimoire and DMM ([#94](https://github.com/baxter-society/shiv/pull/94))
## [0.29.0](https://github.com/baxter-society/shiv/compare/v0.28.0...v0.29.0) - 2026-12-11

### Features
- *(crosshair,repair)* port Grimoire studio, fix TopBar labels, and sign on-demand VData history ([#91](https://github.com/baxter-society/shiv/pull/91))
- *(config)* unify Config section with Gameinfo.gi, Autoexec.cfg, and Launch Options ([#93](https://github.com/baxter-society/shiv/pull/93))
## [0.28.0](https://github.com/baxter-society/shiv/compare/v0.27.1...v0.28.0) - 2026-12-11

### Features
- *(crosshair)* add selectable zoom levels and zoom backdrop with reticle
- *(ui)* add blinking Deadlock launch emblem, folder override hint, and macOS bundle
- upgrade Rune to 7415d795 and pre-1.0 codebase overhaul ([#88](https://github.com/baxter-society/shiv/pull/88))
## [0.27.1](https://github.com/baxter-society/shiv/compare/v0.27.0...v0.27.1) - 2026-12-11

### Fixes
- *(ui)* set minimum window size and add icon-only/responsive topbar
- *(ui)* polish sidebar width/height responsiveness and collapsed indicators
## [0.27.0](https://github.com/baxter-society/shiv/compare/v0.26.0...v0.27.0) - 2026-12-11

### Features
- *(updater,api,app)* add ETag checks, swap retries, cleanup, cancellation, and post-update notes

### Fixes
- *(crosshair)* pre-scale and WebP-compress embedded backdrops to stay under 25 MiB AppImage gate
## [0.26.0](https://github.com/baxter-society/shiv/compare/v0.25.0...v0.26.0) - 2026-12-11

### Features
- *(ui,core,app)* polish UI/settings, integrate changelog, persist CompLock previews, and improve profiles/IPC
## [0.25.0](https://github.com/baxter-society/shiv/compare/v0.24.1...v0.25.0) - 2026-12-11

### Features
- *(ui,core,api)* add design system, Settings kit, modal state machines, and workspace audit

### Fixes
- *(ui)* avoid unused ThemeId/FontChoice imports on non-Linux targets
## [0.24.1](https://github.com/baxter-society/shiv/compare/v0.24.0...v0.24.1) - 2026-12-10

### Fixes
- *(reorder)* keep relocated mods at their new position when locked
## [0.24.0](https://github.com/baxter-society/shiv/compare/v0.23.0...v0.24.0) - 2026-12-10

### Features
- *(complock)* use baxter-society/complock mirror with GitHub Releases fallback and PR-based watch
- *(complock)* point mirror endpoints to GitHub Pages and releases for .z downloads
## [0.23.0](https://github.com/baxter-society/shiv/compare/v0.22.0...v0.23.0) - 2026-12-10

### Features
- *(ui)* adopt 47 OpenCode themes, searchable theme picker, and font/Omarchy selector
- *(complock)* expand previews by default with prominent toggle bar and clearer wording
- *(installed)* unify store layout, drag-and-drop reorder dialog, position locks, filters, bulk actions, and GameBanana linking
- *(profiles,repair)* overhaul profiles and repair workflows with diffs, per-mod toggles, selective bulk actions, and conflict value previews
- *(sources)* sync safe descriptor updates and prompt user to review new origins

### Fixes
- *(main)* drop accidental unstaged sync_descriptor hunk from branch
## [0.22.0](https://github.com/baxter-society/shiv/compare/v0.21.0...v0.22.0) - 2026-12-10

### Features
- *(rpc,browse)* native Discord Rich Presence, Browse hero head icons, and screenshot fixes

### Fixes
- *(complock)* concurrent BuilderBridge, confirmation dialog, and restorable builder backups
