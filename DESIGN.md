---
version: 0.21.0
name: Shiv — Brass Noir
description: Unified design system for the native Rune GPU desktop client (shiv-rune) and the static Astro + @ui-sdk/svelte website (site/).
---

# Shiv Design System

## Overview

Shiv takes its visual language from Deadlock's **Baxter Society** (founded after the 1899 Maelstrom to hunt supernatural threats with disciplined tools and zero ornament for ornament's sake) and translates it into **Brass Noir**: cast-iron ink surfaces, machined bone steel typography, brushed brass fittings (`#C9A44C`), and crisp hairline ledgers.

Two targets share one visual grammar while respecting their distinct runtimes:

1. **Part I — Native Desktop Client (`shiv-rune`)**: A GPU-accelerated Rust application rendered via `rune` (`wgpu`) and `rune-kit` across Linux (Wayland/X11) and Windows. Supports six theme presets (`Brass Noir`, `CompLock`, `Cursed Jade`, `Statlocker`, `Deadchaps`, and `System / OS / Omarchy`) in both dark and light modes, applied in a single frame without crossfade timers.
2. **Part II — Website & Documentation Portal (`site/`)**: A static Astro + Svelte 5 site built with `@ui-sdk/svelte` primitives and `@ui-sdk/core` CSS layers. Mirrors the desktop palette, lets visitors switch between the five static themes and dark/light/system modes live, and opens documentation directly as readable prose rather than behind marketing banners.

---

## Part I — Native Desktop App (`shiv-rune`)

### Principles

- **Quiet when healthy.** Installed mods, active profiles, and healthy `gameinfo.gi` mounts stay calm and unbadged. Brass (`warn`), patina (`ok`), and blood coral (`danger`) appear only for actionable states: pak collisions, truncated post-patch VPKs, active downloads, or pending `BuilderBridge` uploads.
- **Zero blocking on the event loop.** Catalog indexing, archive extraction, VPK parsing, and `ureq` transfers run off the UI thread (`spawn_worker` / `SerialWriter`), communicating back via `AppHandle::update` so 60/120 Hz scrolling hits `0` frames over `16 ms`.
- **Instant single-frame theme swaps.** `resolve_cached` caches the active `Palette` and `rune_kit::Kit` keyed on `(ThemeId, ColorMode, system_dark, os_accent)` and swaps palettes atomically on change.
- **Confirm before mutating game files.** Destructive or external triggers (post-patch VPK repair, pak conflict resolution, custom registry additions, and local `BuilderBridge` archive installs) stop in a dedicated modal preview before touching `addons` or `gameinfo.gi`.
- **Exit before match start.** *Launch & Close* hands Deadlock off to Steam and shuts down the Rune compositor so `0 MB` remains resident during gameplay.

### Color System

Every screen reads from the resolved linear-sRGB `Palette` struct in `crates/shiv-rune/src/theme.rs`:

| Token | Role |
|---|---|
| `bg` | Primary window canvas (`main-stage` ground) |
| `sidebar` | Left navigation rail and `TopBar` chrome ground |
| `surface` | Mod rows, settings panels, and secondary containers |
| `surface_raised` | Modals (`modal_backdrop` card), dropdowns, elevated toolbars |
| `sunken` | Text field wells (`InputSpec` fill in dark mode), progress tracks |
| `pill` / `pill_hover` | Compact action chips and hover feedback |
| `border` / `border_strong` | `1 px` structural dividers and focused/modal outlines |
| `text` / `text_muted` / `text_subtle` | Primary ink, secondary labels, quiet metadata |
| `accent` / `accent_soft` / `accent_fg` | Active nav rail bar, primary buttons, focus rings (`16%` dark / `13–18%` light tint) |
| `ok` / `ok_soft` | Verified checksums, clean repair passes, active healthy profile |
| `warn` / `warn_soft` | Post-patch warnings, pak overflow attention |
| `danger` / `danger_soft` | VPK conflicts, invalid inputs, uninstall/destructive prompts |
| `logo_blade` / `logo_bevel` / `logo_handle` | Dynamic three-part SVG/vector rendering of the Shiv blade mark |

#### Built-in Desktop Palettes (Verified `crates/shiv-rune/src/theme.rs`)

| Token | Brass Noir (Dark / Light) | CompLock (Dark / Light) | Cursed Jade (Dark / Light) | Statlocker (Dark / Light) | Deadchaps (Dark / Light) |
|---|---|---|---|---|---|
| `bg` | `#121110` / `#F6F2E8` | `#0F1114` / `#F1F1EE` | `#0C1214` / `#EEF4F2` | `#0A0A0A` / `#F2F7F4` | `#0A0A0A` / `#F6F5FB` |
| `sidebar` | `#0B0A09` / `#ECE6D8` | `#0B0D10` / `#E7E7E2` | `#080D0E` / `#E2ECE9` | `#060707` / `#E5EEE8` | `#050506` / `#ECE9F6` |
| `surface` | `#1E1B17` / `#FFFFFF` | `#161A20` / `#FAFAF8` | `#131D20` / `#F9FCFB` | `#121212` / `#FFFFFF` | `#141415` / `#FFFFFF` |
| `surface_raised` | `#2A2620` / `#FFFFFF` | `#1D232B` / `#FFFFFF` | `#1B292D` / `#FFFFFF` | `#1C1C1C` / `#ECF4EF` | `#1E1E20` / `#F3F0FC` |
| `border` | `#3A352D` / `#D9D1BF` | `#272D36` / `#C9C9C2` | `#26393F` / `#B9CFC8` | `#2B302D` / `#C2D4C8` | `#302F36` / `#D3CBE8` |
| `text` | `#EDE6D6` / `#121110` | `#F2F4F7` / `#111210` | `#EBF4F3` / `#10201E` | `#F7FAFC` / `#101A14` | `#FFFFFF` / `#161321` |
| `text_muted` | `#A69F90` / `#5E584C` | `#A6B0BC` / `#4A4C47` | `#94AEA9` / `#47635E` | `#B8BEBA` / `#45584C` | `#C6C6CF` / `#4D4762` |
| `accent` | `#C9A44C` / `#9C7B2E` | `#38BDF8` / `#FF4D00` | `#2DD4BF` / `#0F766E` | `#69E799` / `#1D7A49` | `#8B5CF6` / `#7C3AED` |
| `accent_fg` | `#121110` / `#FFFFFF` | `#091116` / `#FFFFFF` | `#061513` / `#FFFFFF` | `#0A120D` / `#FFFFFF` | `#FFFFFF` / `#FFFFFF` |
| `ok` | `#6FBF9F` / `#2F7A5E` | `#34D399` / `#0A7038` | `#4ADE80` / `#15803D` | `#5CC97A` / `#15803D` | `#4ADE80` / `#15803D` |
| `warn` | `#C9A44C` / `#7A6128` | `#E5B969` / `#A85200` | `#F59E0B` / `#B45309` | `#D4A853` / `#A66F14` | `#FBBF24` / `#B45309` |
| `danger` | `#E5636B` / `#B3303A` | `#F87171` / `#B82424` | `#FB7185` / `#BE123C` | `#E0574F` / `#C23933` | `#EF4444` / `#DC2626` |

- **System (`ThemeId::System`)**: Reads live OS dark/light polarity (`cx.system_dark()`), desktop accent (`cx.accent()`), and live Omarchy theme state (`OmarchyTheme`), deriving `sidebar` (`28%` black mix dark / `22%` separator mix light), `sunken` (`36%` / `30%`), `surface_raised`, and `accent_fg` via Rec. 709 `luminance` (`> 0.34` switches ink to `#0D0E12`, else `#FCFCFE`).

### Typography & Scale (`ui_kit.rs` / `shell.rs`)

| Style Constant | Size / Weight | Family & Tracking | Role |
|---|---|---|---|
| `BRAND_TITLE` | `19.0 px` / `800` | Display, `+1.6` tracking | `"SHIV"` shell wordmark |
| `PAGE_TITLE` | `22.0 px` / `700` | UI sans | Screen header (`page_header`) |
| `CARD_TITLE` | `14.5 px` / `650` | UI sans | Mod titles, section cards |
| `type_::BODY` / `type_::LABEL` | `rune::tok` defaults | UI sans | Body prose, active nav labels, inputs |
| `KICKER` | `10.5 px` / `700` | Mono, `+0.8` tracking | Section micro-labels |
| `MICRO_MONO` | `10.5 px` / `600` | Mono | Version tags, pak numbers (`pak01`), pills |
| `BADGE_FONT` | `10.0 px` / `700` | Mono | Sidebar counts (repairable mods, active downloads) |

### Shell, Layout & Shape

- **Dual navigation layouts (`NavLayout`)**:
  - `Sidebar` (default): `224 px` expanded / `64 px` collapsed (`SIDEBAR_EXPANDED_W` / `SIDEBAR_COLLAPSED_W`), `36 px` logo mark, `34 px` nav rows on a `37 px` vertical pitch (`NAV_ROW_H` / `NAV_PITCH`), `3×16 px` `accent` rail bar on the active item (`press_scale(0.985)`).
  - `TopBar`: `52 px` single-row strip (`12 px` horizontal padding, `32 px` tabs with a `2 px` bottom `accent` border on active screen, `28 px` logo mark, profile picker, tracker links, launch controls, and `32×32 px` settings button).
- **Typed `Screen` routes**: `Browse`, `Installed`, `Crosshair`, `CompLock`, `Performance`, `Repair`, `Profiles`, `Activity`, `Settings`. Users can hide unused toolkit sections (`crosshair`, `complock`, `performance`, `repair`, `profiles`, `activity`) in Settings.
- **Controls & Inputs (`ui_kit.rs`)**: `InputSpec` renders `36 px` (`h = 38 px` container) `radius::SM` (`4 px`) fields on `sunken` (dark) or `surface_raised` (light) with `1 px` `border_strong` shifting to `accent` on focus or `danger` when invalid. Notification banners use `radius::MD` (`8 px`), `14×10 px` padding, and tone-matched `0.45–0.50` alpha borders.
- **Overlay Stack (`active_overlay`)**: Strictly prioritized single-overlay slot above `main-stage`:
  1. `complock::builder_confirm_dialog` (`pending_builder_upload`)
  2. `installed::overlay_view`
  3. `profiles::modal_view`
  4. `profiles::topbar_picker_overlay` (`NavLayout::TopBar` only)
  5. `conflict::modal_view`
  6. `launch::dialog_view`
  7. `repair::dialog_view`
  8. `browse::registries_modal`
  9. `browse::download_picker_modal`
- **Floating Toast (`updater::toast_card`)**: Anchored at `top: 14 px` in Sidebar mode or `top: 62 px` in TopBar mode so it never collides with `TopBar` actions.
- **Window Drop Zone**: `window-root` accepts dropped `.zip`, `.rar`, `.7z`, and `.vpk` files across the entire viewport and routes immediately to `Screen::Installed`.

### Motion & Performance Budgets

- Scroll-settled preview streaming (`MAX_COMPLETED = 24` decoded thumbnails per frame) and `GpuMemoryPolicy::Manual { block_size: 4..8 MiB }`.
- Hardware ceilings enforced on `lea`: `<= 16 ms` frame budget (`0` frames over budget across 60 s full-catalog scroll), `< 1 ms` `CatalogIndex` query rebuilds, and `< 25 MB` AppImage release target.

---

## Part II — Website & Documentation Portal (`site/`)

### Overview

The website serves two distinct jobs without mixing them:

- **Landing page (`/`)**: Opens at `y = 0` on a full-bleed atmospheric Brass Noir canvas with a centered architectural `<h1>` (`clamp(3.1rem, 6.4vw, 5.75rem)`), concise factual copy (`<= 25` words), a single primary release download button, and an interactive **Shiv Workbench** built from `@ui-sdk/svelte` primitives so visitors can test catalog filtering, 990-pak overflow & conflict resolution, patch-day repair diffs, and all five app color themes directly above the fold.
- **Documentation portal (`/docs/...`)**: Opens directly into readable structured documentation (`Features`, `Install`, `Comparison`, `Changelog`, `Design System`, `Performance`, `Engineering`) with zero hero banner, a `248 px` sticky sidebar on desktop, a `@ui-sdk/svelte/dialog` sheet drawer on mobile, and `<= 65ch` prose width.

### Colors (YAML Token Contract)

```yaml
colors:
  # Brass Noir (Dark Default)
  bg: '#121110'
  bg-sunken: '#0B0A09'
  surface: '#1E1B17'
  surface-raised: '#2A2620'
  border: '#3A352D'
  border-strong: '#4E483D'
  text: '#EDE6D6'
  text-muted: '#A69F90'
  text-subtle: '#857D6F'
  accent: '#C9A44C'
  accent-hover: '#D9B862'
  accent-text: '#C9A44C'
  accent-soft: 'rgba(201, 164, 76, 0.16)'
  on-accent: '#121110'
  ok: '#6FBF9F'
  warn: '#C9A44C'
  danger: '#E5636B'

  # Brass Noir (Light)
  light-bg: '#F6F2E8'
  light-bg-sunken: '#ECE6D8'
  light-surface: '#FFFFFF'
  light-surface-raised: '#FFFFFF'
  light-border: '#D9D1BF'
  light-border-strong: '#BDB3A0'
  light-text: '#121110'
  light-text-muted: '#5E584C'
  light-text-subtle: '#787163'
  light-accent: '#9C7B2E'
  light-accent-hover: '#7A6128'
  light-accent-text: '#7A6128'
  light-accent-soft: 'rgba(156, 123, 46, 0.14)'
  light-on-accent: '#FFFFFF'
  light-ok: '#2F7A5E'
  light-warn: '#7A6128'
  light-danger: '#B3303A'
```

All four additional app themes (`complock`, `cursed-jade`, `statlocker`, `deadchaps`) are mirrored in `site/src/styles/global.css` for both dark and light modes, maintaining `>= 4.5:1` contrast for all body/muted text and `>= 3:1` contrast for interactive borders, focus rings (`2 px solid var(--accent)` with `2 px` offset), and selected state indicators.

### Typography

The website uses two primary font families (`Chakra Petch` for architectural display/headings matching `shiv-wordmark.svg`, and `Inter` for body prose and UI labels with `font-variant-numeric: tabular-nums`), reserving `JetBrains Mono` strictly for `<code>` and `<pre>` technical blocks.

Below the exempt above-the-fold hero `<h1>` and navbar brand wordmark, every screen locks strictly to **3 body font sizes**:

```yaml
typography:
  hero-display:
    fontFamily: 'Chakra Petch'
    fontSize: 'clamp(3.1rem, 6.4vw, 5.75rem)'
    fontWeight: 700
    lineHeight: 0.94
    letterSpacing: '-0.03em'
  heading:
    fontFamily: 'Chakra Petch'
    fontSize: 'clamp(2rem, 3.2vw, 2.75rem)'
    fontWeight: 600
    lineHeight: 1.08
    letterSpacing: '-0.025em'
  body:
    fontFamily: 'Inter'
    fontSize: '1rem'        # 16px — paragraphs, lists, h3 subheadings (600 weight), primary buttons
    fontWeight: 400
    lineHeight: 1.6
    letterSpacing: '0em'
  small:
    fontFamily: 'Inter'
    fontSize: '0.875rem'    # 14px — navigation links, segmented tabs, table cells, metadata (>= 13px everywhere above fold)
    fontWeight: 500
    lineHeight: 1.45
    letterSpacing: '0em'
```

### Layout, Elevation & Shapes

```yaml
spacing:
  container-max: 1280px
  prose-max: 65ch
  header-height: 64px
  gutter-mobile: 16px
  gutter-desktop: 24px
  section-y-mobile: 64px
  section-y-desktop: 96px

rounded:
  none: 0px
  sm: 4px
  md: 8px
```

- **Header (`SiteHeader.astro`)**: Single compact line on desktop (`64 px` height). On the landing page (`transparentHeader={true}`), the header starts borderless over the `y = 0` hero canvas and transitions smoothly after `24 px` scroll to `92%` `--bg` with `backdrop-filter: blur(14px)` and a `1 px` `--border` bottom hairline. On docs pages (`transparentHeader={false}`), the header stays solid with its bottom hairline from `y = 0`.
- **Anti-cage discipline**: Sections separate via `1 px` `--border` horizontal rules and generous vertical rhythm (`64 px` mobile / `96 px` desktop) rather than stacked bordered card rows. The hero workbench uses crisp `1 px` internal ledger partitions and subtle brass corner registration marks (`L`-brackets echoing `style/png/shiv-banner-dark.png`) with zero nested card-in-card boxes.
- **Shape geometry**: Sharp `4 px` radius on interactive controls, inputs, and dialogs; `0 px` hairline table rows and dividers.

### Motion & Micro-Interaction

- Explicit CSS transitions only (`background-color`, `color`, `border-color`, `opacity`, `transform`) at `140ms–200ms` with `cubic-bezier(0.22, 1, 0.36, 1)`. Never `transition: all`.
- `@ui-sdk/svelte` popups (`Dialog`, `Command`) animate via `[data-starting-style]` and `[data-ending-style]` attributes.
- Zero idle bobbing loops or synthetic telemetry animations.
- Full `@media (prefers-reduced-motion: reduce)` rule disabling transitions and transforms cleanly.

### Voice & Content Strategy

- **Plain, verifiable language**: Describe what Shiv actually does on disk, over the network, and during a Deadlock match. Avoid generic marketing claims (`seamless`, `elevate`, `reimagined`, `blazingly fast`).
- **Typography & punctuation hygiene**: Zero em-dashes or spaced en-dashes in website UI copy. Sentence case for all headings, navigation items, buttons, and table headers.
- **No pre-heading clutter**: Sections begin directly with `<h1>` or `<h2>` — zero eyebrow kickers, zero decorative non-interactive pills/badges/tags, zero synthetic `01`/`02` prefixes, and zero hero bottom KPI strips.
- **Benefit-led headings**: Headings express user outcomes (`Find mods across ten thousand entries in one keystroke`, `Keep modded profiles intact across Deadlock patches`) rather than raw spec jargon.

### `@ui-sdk/svelte` Architecture & Agent Readiness

```yaml
components:
  workbench-tabs: '@ui-sdk/svelte/tabs'
  theme-preset-picker: '@ui-sdk/svelte/segmented-control'
  category-filter: '@ui-sdk/svelte/segmented-control'
  comparison-filter: '@ui-sdk/svelte/segmented-control'
  color-mode-toggle: '@ui-sdk/svelte/segmented-control'
  install-tabs: '@ui-sdk/svelte/tabs'
  catalog-search: '@ui-sdk/svelte/field + @ui-sdk/svelte/input'
  conflict-winner: '@ui-sdk/svelte/radio-group'
  repair-toggles: '@ui-sdk/svelte/switch'
  copy-actions: '@ui-sdk/svelte/button'
  faq-list: '@ui-sdk/svelte/accordion'
  command-palette: '@ui-sdk/svelte/dialog + @ui-sdk/svelte/command (mod+k)'
  mobile-nav: '@ui-sdk/svelte/dialog (presentation="sheet")'
```

- **Global CSS layer order**: `site/src/styles/global.css` starts on line 1 with `@import "@ui-sdk/core/layer.css";`.
- **Entry-point imports & styling**: Every primitive is imported from its component subpath (`@ui-sdk/svelte/tabs`, `@ui-sdk/svelte/dialog`, etc.) and styled in CSS Modules via `[data-slot="..."]` and state attributes (`[data-selected]`, `[data-open]`, `[data-checked]`, `[data-starting-style]`, `[data-ending-style]`).
- **Agent bridge**: `AgentBridge.svelte` initializes `createAgent()` and registers WebMCP tools (`registerTools`) on mount so every interactive control on the page has a unique, discoverable label and deterministic programmatic action path, verified in Vitest (`site/src/test/*.test.ts`).
