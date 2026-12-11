# The Shiv proof plan

Every rule this repository follows exists because a bug happened here. This
plan does the same for performance: Shiv will not be "as fast as" the webview
managers — it will be measurably faster by a margin, and every performance,
memory, dependency, or architecture decision has a proof that it is the best
available one. (See `docs/engineering-core.md` for the reusable core rules.)

## The three laws of a decision

1. **A performance or architecture decision without a measurement is an
   opinion.** Before a design is accepted, the alternative candidates are named
   and the measurement or benchmark that picked the winner is committed beside
   the code. Obvious choices say so in one line.
2. **The proof lives in the repository.** A claim like "this avoids the
   allocation" is a comment away from being wrong; a `criterion` benchmark, a
   counting-allocator ceiling, a static guard, or an invariant test is not.
3. **The target is the gap, not the tie.** Each measured dimension names the
   competitor number and the margin Shiv holds over it (idle RSS, cold start,
   scroll frame budget, install wall clock), and a regression that closes the
   margin fails the build.

## What "best" means, measured

| Dimension | Metric | Instrument | The margin to hold |
| --- | --- | --- | --- |
| Memory (idle) | RSS after catalog load, 10 min idle | `/proc/<pid>/status` VmRSS, repeated runs | DMM idles in the gigabytes; Shiv holds **< 150 MB** loaded, **< 90 MB** on a cold Browse |
| Memory (work) | RSS after a 60 s full-list scroll, and after Repair | peak VmHWM and post-`malloc_trim` RSS | scrolling may not leak: post-scroll RSS within **10 %** of loaded; Repair releases back |
| Start-up | cold start -> first paint with catalog | probe in `docs/perf-results.md` | **< 1.5 s** cold, **< 600 ms** warm, DMM-class apps measured beside |
| Scroll | frame budget while flinging the list | `SHIV_FRAME_PROBE` + `SHIV_SCROLL_SECS` (recorded in `docs/perf-results.md`) | **no frame > 16 ms** on a mid-range laptop at 144 Hz |
| Install | wall clock for a 100 MB archive | `shiv-core/tests/install_probe.rs` | extraction at **> 60 %** of cold disk-read speed (warm copy ceiling is ~50 %); download & extraction cancel **< 50 ms** (`install_with_cancel`) |
| Search | keystroke -> list updated | `SHIV_SEARCH_PROBE` | **< 16 ms** per keystroke on 10k mods, no main-thread stall |
| Binary | release size, link time | `ls`, CI log | the AppImage stays **< 22 MB**; every heavy dependency added needs a justification below |
| Battery | idle CPU over 10 min | `utime+stime` ticks | **0 ticks in 10 min** idle; a poll is a bug, timers are for user-scale waits |

These numbers are not aspirations; they are gates. CI runs the container-safe
gates (criterion A/B bench diffs, allocation ceilings, static guards, unit and
integration suites), and the hardware-profile numbers are recorded on **lea**
in `docs/perf-results.md` before a release tag.

### Justified dependencies

- In-app CompLock builders (`rquickjs`, `symphonia` in `shiv-core`) were removed in #88 in favour of web-builder VPK detection and direct links to `deadlockconfig.com`, shrinking the release binary.
- Repair's compressed `vdata-history.bin.lzma2` (~5.4 MiB) is published to the rolling `repair-data` release, downloaded on demand, verified against `UPDATE_PUBLIC_KEY` (minisign), and cached under the user's cache directory instead of being embedded in the binary — allowing live updates without an app release.

## The proof obligations, by area

### UI thread (`shiv-rune`)

- **Nothing blocks the event loop.** Proof: `crates/shiv-rune/tests/guards.rs`
  scans `src/main.rs` and every controller module (and submodule directory)
  recursively, failing on raw I/O/dialog/network/sleep calls, blocking
  `shiv_core` wrappers, `CatalogIndex::build`, and unqualified `/// Worker body`
  calls outside `spawn_worker`/`spawn_save`/`spawn_open_link`/`spawn_conflict`
  closures or `/// Worker body` functions, and bans `thread_local!` `.with(`
  inside worker regions.
- **Rows are virtualized and O(1) to render.** Proof: `browse` and `installed`
  drive virtualized row lists directly from shared `Arc<Vec<ModDto>>` slices
  and borrowed `CatalogIndex::query_ref` queries rather than cloning the
  catalog per filter change. (`SHIV_FRAME_PROBE` + `SHIV_SCROLL_SECS` records
  per-frame encode, update, wall, and cadence times on `lea` in
  `docs/perf-results.md`.)
- **Scroll thumbnail backlog stays bounded.** Proof: `thumbs_pool::ThumbQueue`
  caps queued completed buffers (`MAX_COMPLETED = 24`) and evicts oldest entries,
  while `BrowseState::build_row` defers new fetches until scrolling settles.

### Worker threads

- **One allocation profile per flow.** Proof:
  `crates/shiv-core/tests/alloc_ceilings.rs` runs core user flows (install,
  `set_pak`, interchange export/import) under `CountingAlloc` with explicit
  ceilings; a regression above the ceiling fails `cargo test --locked --workspace`
  and the `perf` job in `.github/workflows/ci.yml`.
- **Threads sleep on a `Condvar`, never poll.** Proof:
  `crates/shiv-rune/tests/guards.rs` and `crates/shiv-app/tests/guards.rs` fail
  on any loop that re-checks locked shared state on a `sleep` timer instead of
  parking on `Condvar::wait` / `wait_timeout`.

### Core paths

- **`set_pak`/`move_mod` stay flat across the realizable domain (1..=99 paks).**
  Proof: `crates/shiv-core/benches/reorder.rs` benchmarks `move_mod` and
  `set_pak` at 25/50/99 movable mods (99 is the engine's `PAK_CAPACITY`) and
  `group` at 100/500/1000 rows, gated by the `perf` job in `ci.yml`.
- **Install staging never double-writes.** Proof:
  `install_writes_each_archive_byte_once` and
  `install_writes_are_counted_and_placement_renames` (`shiv-core/tests/install.rs`)
  pin `disk_bytes_written` to the archive's VPK bytes exactly.
- **Interchange import streams.** Proof:
  `crates/shiv-core/tests/interchange_import_peak.rs` imports and adopts a
  90-mod bundle (near the 99-pak engine limit) with a 12 MiB largest VPK and
  asserts total allocation stays <= 1.2x the largest VPK.

### Network

- **The catalog is parsed in one pass.** Proof: `crates/shiv-api/benches/catalog.rs`
  feeds a 10k-row catalog through `list_mods` using a streaming `SeqAccess`
  deserializer (`CatalogRows`, no intermediate `serde_json::Value` or
  `untagged` DOM buffering) and reports throughput, gated by the `perf` job in `ci.yml`.
- **Thumbnails are decoded once, at display size.** Proof:
  `a_large_source_lands_in_the_cache_at_display_bytes` (`crates/shiv-app/src/thumbs.rs`)
  asserts cached RGBA bytes equal `width * height * 4` at display dimensions.
- **Redirects are followed once and checked per hop.** Proof: stub tests in
  `crates/shiv-api/tests/{client,native}.rs` and `crates/shiv-app/src/thumbs.rs` pin
  exact request counts and refuse cross-origin redirects and HTTPS->HTTP
  downgrades.
- **CompLock live fetch & mirror artifacts are pinned, size-capped, SHA-256 verified, and model-gated.**
  Proof: `complock_mirror_text` and `release_asset_text` enforce `COMPLOCK_MIRROR_ORIGIN`
  (`https://baxter-society.github.io`) and `ASSET_ORIGINS` on every hop plus
  `MAX_META_BYTES` (16 KiB), `MAX_ENHANCED_BYTES` (64 KiB), and `MAX_PACK_BYTES`
  (2 MiB) caps (`release_asset_text_and_pinned_text_enforce_origins_redirects_and_size_caps`
  in `shiv-api`); `complock::load_pack` fetches from the `baxter-society/complock`
  GitHub Pages mirror (`MIRROR_META_URL` + `MIRROR_PACK_URL`) first (event-driven
  5-minute refresh on startup, screen entry, and focus with a 30 s failure backoff
  via `PackStore`), falls back to `baxter-society/complock` GitHub Releases
  (`ARTIFACT_META_URL` + `ARTIFACT_PACK_URL`, and `part_url_for_tag` / `part_url` for `.z`
  binaries), gates every source on `schema`, `model <= MODEL_LEVEL`, `source_sha256`,
  pak completeness, `app_min <= PACK_APP_VERSION` (`PACK_APP_VERSION = 3`), and a
  no-downgrade guard against newer cached data, leaving the disk cache untouched when
  refused or waiting (`live_pack_data_loads_from_mirror_worker_caches_and_skips_rewrite_when_unchanged`,
  `live_pack_data_uses_the_artifact_then_the_cache_then_the_baked_copy`,
  `app_min_above_the_pack_app_version_asks_for_an_update`,
  `newer_model_or_schema_refuses_without_clobbering_cache`,
  `malformed_or_oversized_artifacts_are_refused_without_touching_cache` in
  `crates/shiv-core/tests/complock.rs`); `shiv-rune` keeps non-semver tags out of
  self-updates and prompts update notices only once a supporting release tag exists.

### Native & release profile

- **Zero unproved panics in production paths.** `deny(clippy::unwrap_used,
  clippy::expect_used)` holds across `shiv-core`, `shiv-api`, `shiv-repair`,
  `shiv-app`, and `shiv-rune`.
- **Release profile decisions are measured (`docs/perf-results.md`, issue #8):**
  `panic = "unwind"` stays (abort saves 3.55 MB / 10.7 % with no cold-start
  win while turning any worker panic into a whole-app crash), `lto = true`
  stays (saves 2.04 MB over thin LTO), and `strip = true` stays (saves 4.15 MB).

## The review protocol

1. **Naming pass.** Queries and constructors name what they return; side-effecting
   functions carry a verb; types name the concept. A name that needs a comment
   to clarify is fixed instead of commented.
2. **Comment pass.** No "what" inline comments, section banners, or commented-out
   code. Inline comments are restricted to 1–2 lines of non-obvious **why**
   (`SAFETY`, OS/allocator/protocol quirks). Doc comments state contracts on
   public items (and private items only when read by a guard like
   `/// Worker body`).
3. **Outcome & purpose pass.** Every symbol earns its place with minimal
   visibility; every function reads cleanly toward one outcome with early
   returns for refusals and nesting <= 3 deep; no magic numbers.
4. **Proof & boundary pass.** Performance/architecture choices cite alternatives
   and measurements (or state in one line why they are obvious); trust
   boundaries (paths, symlinks, URLs/redirects, stream caps) have explicit
   tests.
5. **Rules pass.** `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo fmt --check`, allocation ceilings, static guards, and invariant tests
   all end green.

## Deliverables

- `.github/workflows/ci.yml` — unified `check` (scripts, dependency budget,
  pak occupancy, format, clippy, workspace/scoped tests including
  `guards.rs`, `pak_occupancy.rs`, `install_permit.rs`, `alloc_ceilings.rs`,
  `interchange_import_peak.rs`, and `bench_diff_summary.py` unit tests),
  Windows (`windows-2022`) on releases/Windows changes/labeled PRs, and
  `perf` (same-runner A/B criterion bench diffs failing closed on missing base
  logs or >25 % significant regressions plus allocation gates on releases,
  `workflow_dispatch`, and `perf`-labeled PRs).
- `docs/perf-results.md` — recorded baselines, experiments, and verdicts with
  date, machine, method, and commands.
- A release checklist item: refresh hardware-profile numbers in
  `docs/perf-results.md` on **lea** before tagging a release.

## Verification & PR notes

Keep PR notes concise and signal-only: list the concrete proof or checks that
ran (tests, guards, or measurements). Include speed, memory, or binary-size
numbers only when the change affects hot paths, dependencies, memory, or build
profiles — skip boilerplate when not applicable.
