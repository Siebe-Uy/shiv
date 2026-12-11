# Shiv Design System

Shiv draws calm, high-contrast native chrome around Deadlock mods, profiles, CompLock packs, and `gameinfo.gi` tools. Visual styling lives in `crates/shiv-rune/src/theme.rs`, shared primitives in `crates/shiv-rune/src/ui_kit.rs`, and the Settings layout kit in `crates/shiv-rune/src/settings/kit.rs`.

## Principles

- **Content comes first.** Mod grids, load orders, CompLock presets, and diff tables carry the visual weight; chrome frames them quietly without nested boxes-inside-boxes or decorative borders.
- **Calm, consistent rhythm.** Settings and configuration screens use one shared grammar (`settings/kit.rs`): grouped cards with automatic inset hairlines, uniform row heights, aligned trailing controls, and quiet footnotes.
- **Distinct interaction states.** Hover, active selection, and keyboard focus never share the same cue:
  - Hover lifts a surface gently (`tint(0.05..0.07)`).
  - Selection pairs an accent tint (`accent` at 14–16%) with a crisp `1 pt` `accent` outline and primary `text` ink — never fill alone.
  - Focus draws a `2 pt` `accent` ring outside the control.
- **Quiet when healthy, explicit when something needs attention.** Use rounded-rectangle state chips (`20 pt`, `6 pt` radius) with clear words (`Registered`, `Detected`, `Not found`, `Connected`) rather than ambiguous status dots.
- **Instant theme swaps.** Changing color mode, theme, or Omarchy palette takes effect on the next frame with no crossfade.
- **Honest platform boundaries.** Platform-specific controls (such as 1-click URI registration on Linux/Windows or directory-symlink Profiles) are omitted or clearly explained where unsupported.

## Color & Themes

Semantic tokens live in `Palette` (`crates/shiv-rune/src/theme.rs`) and are skinned onto `rune_kit::Kit` via `kit_for`:

| Token | Role |
|---|---|
| `bg` | Window canvas and page ground |
| `sidebar` | Primary navigation rail / top bar surface |
| `surface` | Grouped cards and primary panels |
| `surface_raised` | Elevated surfaces, popovers, dialogs, and active nav indicator |
| `sunken` | Recessed wells and text input fields (dark mode) |
| `pill`, `pill_hover` | Compact neutral buttons, tags, and hover fills |
| `border`, `border_strong` | Quiet structural hairlines and emphasized edges |
| `text`, `text_muted`, `text_subtle` | Primary ink, secondary labels/helpers, and quiet captions |
| `accent`, `accent_soft`, `accent_fg` | Focus rings, active selection, primary action fills, and ink on accent |
| `ok`, `warn`, `danger` (+ `*_soft`) | Semantic status chips, notices, validation errors, and destructive states |

Polarity-aware overlays (`kit::tint(p, alpha)`) layer translucent white on dark themes and translucent `text` ink on light themes, so hover lifts, hairlines, and glass rims stay balanced across all 53 palettes.

Shiv ships 6 curated themes (`System / OS` with live Omarchy support, `Brass Noir`, `CompLock`, `Deadchaps`, `Statlocker`, `Cursed Jade`) plus 47 bundled community palettes, each supporting `System`, `Dark`, and `Light` modes. Swatches render a crisp `32×16 pt` rounded strip (`4.5 pt` radius with a subtle outer rim) previewing the palette's ground, surface, primary accent, and secondary highlight.

## Typography

- **Configurable UI font stacks** (`FontChoice`): `System / Omarchy`, `Inter`, `System UI`, `IBM Plex Sans`, `Geist`, `JetBrains Mono`, and `Commit Mono`, with CJK fallbacks baked into every stack (`DEFAULT_SANS_FAMILY`, `DEFAULT_MONO_FAMILY`).
- **Scale & hierarchy in Settings:**
  - Section page header: `17 pt` strong (`weight 650`) in `text`
  - Group heading: `13 pt` medium (`weight 560`) in `text`, title case (avoid shouting ALL-CAPS kickers inside settings pages)
  - Row label: `13 pt` regular (`weight 450`) in `text`
  - Helper sentence & footnote: `11.5 pt` regular in `text_muted`
  - Popover group header: `10.5 pt` uppercase (`weight 650`, `0.6` tracking) in `text_subtle`
  - Monospace (`11–12 pt`): file paths, Steam IDs, launch commands, pak numbers, and version/runtime diagnostics

## Settings Architecture (`settings/kit.rs`)

Settings uses a master-detail layout inspired by `rex-rune`:

- **Left section rail (`212 pt` wide, separated by a `1 pt` vertical hairline):**
  - Top **Search settings** input (`30 pt` tall, `8 pt` radius, `tint(0.055)` fill, leading magnifier). Typing replaces the section list with matching settings across all sections and jumps directly to the containing section on click.
  - Five sections in three gapped groups: **Appearance**, **Navigation**; **Game**, **Integrations**; **Updates**.
  - Each section row (`32 pt` tall, `8 pt` continuous corners) carries a `22×22 pt` rounded icon tile (`6 pt` radius) lit with the `SELECTION` accent tint when active.
  - Below `680 pt` stage width, the rail collapses into a compact horizontal section strip above the page.
- **Right content pane:**
  - `52 pt` header bar with the active section title aligned to the page inset.
  - Scrollable single-column page (`max_w 740 pt`, `16 pt` scroll edge fade) built exclusively from `settings/kit.rs`:
    - `page`: stacks `section`s `22 pt` apart.
    - `section`: `13 pt` medium title inset `12 pt`, followed by `card`s `8 pt` apart and optional `footnote`s (`11.5 pt`, inset `12 pt`).
    - `card`: `12 pt` continuous corners, `surface` fill with a quiet hairline rim, automatically drawing `1 pt` inset dividers (`px(12)`) between rows.
    - `setting_row`: `40 pt` min height (`48 pt` with one-sentence helper), `12 pt` horizontal inset, label/helper on the left, control aligned to the trailing edge.
    - `disclosure_row`: full-row clickable button with trailing value and right chevron (`>`).
- **Controls & Theme Selector:**
  - **Popup buttons** (`28 pt` pill, `14 pt` radius, subtle hover tint, `20×20` circular up/down chevron badge) are used for Theme, Font, Language, Startup screen, and Discord dropdown choices.
  - **Anchored popovers** open over the Settings page against their trigger control (trailing-edge aligned, `4 pt` gap below or flipping above near the bottom edge), rendered on a frosted `surface_raised` sheet (`12 pt` continuous corners, `backdrop_blur(18)`, top-lit `border_gradient`, soft layered shadow) with click-outside and `Escape` dismissal.
  - **Theme picker popover** (`308 pt` wide, explicit state machine in `settings/theme_picker.rs`): auto-focused search field with zero-alloc ASCII matching, `10 pt` scroll edge fade, grouped into `Curated` and `Community` (flat when filtered), aligned `14 pt` checkmark on the committed theme, `32×16 pt` palette swatches, and `SELECTION` highlight on the active row. Supports live theme preview across the whole app on keyboard navigation (`Up`/`Down`/`Home`/`End`, scrolling into view) and pointer hover (`180 ms` warmup, `35 ms` settle); `Enter` or click commits and saves, while `Escape` or outside click reverts cleanly.
- **Dialogs (`ui_kit::DialogSize`):** Every modal dialog uses a named `DialogSize` preset (`Normal` `500 pt`, `Large` `680 pt`, `XLarge` `860 pt`) on a `12 pt` continuous-corner elevated card rather than ad-hoc pixel widths.

## Radii, Elevation & Motion

- **Radii:** inputs and small controls `8 pt`; medium pills and dialogs `10 pt`; cards, modals, and floating popovers `12 pt` with `continuous_corners()`.
- **Elevation & blur:** the working canvas is flat; popovers, toasts, and modals float with a lit rim and polarity-scaled soft shadow. Restrict `.backdrop_blur()` strictly to transient overlays — never place persistent `backdrop_blur` on chrome, since on macOS Metal it flips `CAMetalLayer` to `framebufferOnly = false`, disables AFBC, and pins tens of MiB in blit slabs.
- **Motion:** interactive kit controls and sidebar indicator glide on short, calm springs (`0.08–0.12 s`, zero bounce). Palette switches and virtualized content rows settle immediately with no crossfade.

## Do and Don't

- **Do** route every color through `Palette` and `kit::tint` rather than hardcoding RGB values in views.
- **Do** route every user-visible string through `crates/shiv-rune/src/i18n.rs` and keep all 8 locale files in sync.
- **Do** compose Settings pages from `settings/kit.rs` so dividers, heights, and popovers stay uniform.
- **Don't** nest bordered cards inside bordered cards when a single hairline-divided card fits.
- **Don't** put blocking filesystem, process, or network work on the UI event loop.
- **Don't** document unimplemented controls or behaviors in this guide.
