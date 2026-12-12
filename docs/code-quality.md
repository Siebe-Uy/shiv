# How Shiv stays correct

This document is Shiv's project-specific bug-to-enforcer registry on top of
`docs/engineering-core.md` (`Exemplar` profile). The rules below each came out
of a real bug or review finding in this repository. Break one and the build or
the test suite fails — writing the bad version again should never be green.

Every rule names the mechanism that enforces it (a type, a `deny` lint, a
guard, or a test) so a future change that weakens the mechanism is visible in
review.

## No panics in the libraries or on the event loop

`shiv-core`, `shiv-api`, `shiv-repair`, `shiv-app`, and `shiv-rune` deny `clippy::unwrap_used`
and `clippy::expect_used` at the crate root. A library must not panic on the
user's disk, and a panic on the UI event loop takes the whole app down
(workers report a panic as a message instead — `spawn_worker`).

The few `expect`s that genuinely cannot fail carry a scoped
`#[allow(clippy::expect_used, reason = "…")]` on a small function that holds
nothing else, e.g. `sidecar::pak_of` (the filter that guarantees it sits two
lines above). Unit tests are exempt through `#![cfg_attr(test, allow(...))]`;
the integration tests in `tests/` are separate crates.

If you feel the need for `unwrap`, write the error path — a new error variant
beats a panic on someone's mods folder. Likewise, never index external data
unchecked (`slice[i]` on parsed configs or byte-index `String::truncate` on
UTF-8 text) on the event loop or in workers.

## Pedantic lints are denied at the crate root

`shiv-core`, `shiv-api`, `shiv-app`, and `shiv-rune` also deny `clippy::pedantic` in
production code (unit tests stay exempt via `#![cfg_attr(test, allow(...))]`). `clippy.toml`
records Shiv's proper domain nouns in `doc-valid-idents` so `clippy::doc_markdown`
keeps flagging un-backticked code and paths without noise on prose. Any rare
exception carries a tightly scoped `#[allow(..., reason = "…")]`.

## Every symbol earns its place

Visibility defaults to the narrowest scope (`private` -> `pub(crate)` -> `pub`).
Internal helpers and modules stay private so the compiler catches dead code;
never widen visibility to silence warnings. Avoid speculative abstractions and
magic integer indices (use typed enums such as `Screen`).

## No "what" comments; "why" only where code cannot carry it

Inline comments that restate what code does, section banners (`// ---`),
commented-out code, and untracked `TODO`s are forbidden. Keep inline comments
strictly to 1–2 lines explaining non-obvious **why** (OS/allocator/protocol
quirks, `SAFETY` invariants, ordering hazards). Doc comments (`///`) state
contracts on public items and on private items only when an automated guard
reads them (e.g., `/// Worker body` in `scripts/check_guards.py`).

## Error messages name the actual cause

`SidecarError::PakPush` exists because `BadPak(99)` once reported "99 is
outside 01..=99" for a number that was in range — the real cause was another
VPK being pushed past 99. Similarly, `ureq::Error::Io` (network socket errors)
maps to `ApiError::Network`, never `ApiError::Io` ("file error"). Before
reusing an error variant, ask whether its message could be literally false in
the user's eyes; if it could, add or pick the honest variant. Pinned by
`set_pak_refuses_numbers_that_do_not_fit_and_changes_nothing` and
`transport_errors_are_reported_as_network_not_file_io`.

## Validate before you compute, refuse before you touch

Range and capacity checks run *before* any arithmetic that could overflow
(`set_pak` checks `pak > 99` before `pak + take - 1`), and every refusal
happens *before* the first file is deleted or renamed, so a refused call leaves
every byte untouched. Pinned by
`set_pak_refuses_huge_numbers_without_overflowing` and
`set_pak_invariants_hold_across_random_configurations`.

## Guard every trust boundary

- **External paths & symlinks:** Profile IDs, interchange bundle entries,
  CompLock `part.name` values, and repair VPK
  localization paths must be validated against traversal (`..`), absolute/drive
  paths, and symlink escapes before any read, write, or `remove_dir_all`.
- **External URLs & redirects:** HTTP clients disable automatic redirects
  (`.max_redirects(0)`), enforce per-read timeouts (`.timeout_per_read(...)`),
  reject HTTPS->HTTP downgrades, and verify allowed origins on **every redirect
  hop**. `origin_of` / `is_https_or_loopback` reject userinfo (`@`) tricks and
  handle IPv6 `[::1]` authorities properly.
- **Streams & bounds:** Downloads and release/CompLock metadata enforce hard byte
  caps (`take(MAX + 1)`), retry `EINTR`, and bounded writers rather than reading
  unbounded streams into memory.
- **Untrusted local regular-file reads (`open_regular_untrusted`):** `migrate`,
  `sidecar`, `complock` pack cache, `perf`, and `shiv-app` catalog caches open
  via `fs_util::open_regular_untrusted` (`O_NOFOLLOW | O_NONBLOCK` on Unix,
  `FILE_FLAG_OPEN_REPARSE_POINT` + regular-file verification on Windows) with
  bounded readers (`read_regular_*_limited`), rejecting symlinks and FIFOs atomically.
- **Settings & external user inputs:** `settings::load_from` reads with an explicit
  byte cap, ignores malformed JSON cleanly without clobbering valid defaults,
  validates tracker accounts (`steam_user::parse_account_id` / `VALID` accounts
  only, `https://` URLs via `link::is_web_link`), and writes atomically via
  `fs_util::write_atomic`. Self-update checksum/asset verification pins
  GitHub release origins and require a valid minisign signature against the compiled-in `UPDATE_PUBLIC_KEY` (`updater.rs`, `shiv_api::verify_release_signature`).

## One lock for everything that touches pak numbers

Every function that allocates a pak number or renames a `pakNN` file takes
`install::InstallPermit` (including `complock::claim_reusable`,
`profiles::switch_with_permit`, and `profiles::materialize_active`).
`InstallGuard::acquire` holds the lock until drop, and `permit` is the only
constructor, so the call does not compile without it.
`forgotten_pak_change_does_not_compile` and `public_pak_entrypoints_require_install_permit`
in `crates/shiv-core/tests/install_permit.rs` pin those calls and verify that
`addons::next_pak` stays `pub(crate)`. The lock is not reentrant: a cancel
check stays after `acquire`, and the function receives the permit.

## Never combine a serde default with `skip_serializing_if` on a bool

The interchange reader defaults `selected` to `true`, so a writer that skips
the field when false makes every unselected variant come back selected for
another reader. Pinned by `a_false_selected_survives_serialization` in
`tests/interchange.rs`. For defaults that mean "the opposite of what I skip",
always write the field.

## Tests assert invariants, not hand-computed numbers

`set_pak_invariants_hold_across_random_configurations` generates 120 random
configurations and asserts the properties that must hold — uniqueness, the
target block, preserved relative order, sidecar integrity, byte-identical
refusals — instead of examples with numbers computed by hand. Derive expected
values from invariants rather than hand-computed examples.

## Never read UI state across threads or while a worker is changing it

Every Installed-screen action is asynchronous: in tests, `run_until` between
actions (`rows_are`); in production, never chain a read off an in-flight
action, and serialize rapid overlapping persistence writes through
`SerialWriter::spawn_save` so a slower older worker never overwrites a newer
snapshot. Never read or mutate UI-thread `thread_local!` state from worker
threads (`spawn_worker`'s `work` or `done` closures): snapshot needed data on
the UI thread before spawning and perform all UI-state mutations inside
`AppHandle::update` in Rune). `scripts/check_guards.py` and
`scripts/test_check_guards.py` enforce that
blocking calls (both raw I/O, `CatalogIndex::build`, and `shiv_core` disk/process wrappers) and
`/// Worker body` helpers do not run on the event loop, that workers never
access `UPPER_CASE.with(` `thread_local!` cells, and that workers park on a
`Condvar` instead of polling under a lock (zero unit tests live in `crates/shiv-rune/`).

## Pak numbers come from one occupied set

`pak_slot::occupied` is the set of pak numbers that are not free: a file in
`addons` carries the number, or a sidecar names it. `pak_slot::free_slots` is
how a new mod takes one. While a CompLock pak is installed it keeps
`1..=complock::last_slot()` for the pack, and uses a free pack slot only when
nothing above is left. `set_pak` and `renumber` refuse invalid, duplicate, or
stale slots with `SidecarError::BadPak`, `DuplicatePak`, or `StalePak`.

`file_pak_numbers` is private inside `pak_slot.rs` (compile-time boundary),
backed by `scripts/check_pak_occupancy.py`
(`cargo test -p shiv-core --test pak_occupancy`).

## Dependency budget keeps the shipped binary lean

`scripts/check_dep_budget.py` (enforced in `.github/workflows/ci.yml`) runs
`cargo tree --locked -p shiv-rune --edges normal` and fails closed if pruned
codecs or script engines (`symphonia`, `symphonia-core`, `rquickjs`,
`intel_tex_2`, `bcdec_rs`, `zstd-sys`, `meshopt`, `texture2ddecoder`) or
unneeded `image` features enter `shiv-rune`'s runtime dependency graph.

## Global caches release when idle

Process-lifetime `OnceLock` caches must either stay within an explicit budget
in `docs/proof-plan.md` or release back to the OS when a batch finishes (`Weak`
or scope-bound). `VdataHistoryIndex::embedded()` loads the minisign-verified on-demand disk cache into a `Weak`, and
`shiv-repair`'s `compiled_resource`, `observed_data`, and
`animation_contract::cache` caches are released by `CacheScope` when the last
active `analyze` or `apply` call finishes.

## CompLock data never bumps the app

Shiv fetches live CompLock pack data and Enhanced HUD++ from the `baxter-society/complock`
GitHub Pages mirror (`https://baxter-society.github.io/complock`, pinned via
`COMPLOCK_MIRROR_ORIGIN`, capped at `MAX_META_BYTES` / `MAX_PACK_BYTES` /
`MAX_ENHANCED_BYTES`) on a 5-minute event-driven cadence (startup, screen entry,
and window focus with a 30 s failure backoff via `PackStore`), falls back to
`baxter-society/complock` GitHub Releases (`meta.json`, `pack-data.json`,
`enhanced.json`, pinned via `ASSET_ORIGINS` with a no-downgrade guard against
newer cached data), and downloads `.z` binaries from `baxter-society/complock`
GitHub Releases rather than cutting a Shiv patch release. Schema/model changes bump `model`
(`app_min <= PACK_APP_VERSION = 3`) in `meta.json` and resolve `requires_shiv`
dynamically by scanning `v*` release tags for `MODEL_LEVEL`; Shiv adopts only
when `model <= MODEL_LEVEL` and `schema` matches, and `.github/workflows/complock-watch.yml`
validates `baxter-society/complock`'s latest release and opens a PR updating
`crates/shiv-core/assets/` as a `chore(complock)` seed without bumping
`shiv-rune`'s version, tagging `v*`, or dispatching `release.yml`. Enforced by
`the_watch_consumes_mirror_and_opens_pr_without_releasing_shiv`
(`crates/shiv-core/tests/data_release.rs`), `scripts/test_complock_artifact.py`,
`scripts/test_data_release.py`, and the `.github/workflows/complock-watch.yml`
`simulate` (`needs-shiv`, `bad-crc`, `missing-pak`) workflow dispatch paths.

## CompLock `gameinfo.gi` rendering overrides are explicitly mapped and watch-guarded

`complock::entries_of` shares `is_mapped_entry` with `complock::check_gameinfo_unmapped_changes`
so CompLock's `ConVars` block plus its explicit `SceneSystem` fog overrides
(`NonTexturedGradientFog`, `CubemapFog`, `VolumetricFog`) are staged, matched
by `gameinfo_matches_pack` across full paths, and preserved in `PerfState`
without stomping unrelated build-specific `SceneSystem` keys. If upstream
CompLock adds or changes any unmapped key inside monitored rendering/engine
sections (`SceneSystem`, `WorldRenderer`, `Particles`, `RenderSystem`,
`Engine2`), `complock_watch` fails closed with
`PackProblem::UnmappedGameinfoChange` so the update cannot ship silently
(issue `#23`). Pinned by `complock_entries_disable_scene_system_fog_in_stock_gameinfo`
and `check_gameinfo_unmapped_changes_flags_unmapped_rendering_edits`
(`crates/shiv-core/tests/complock.rs`), plus
`stage_complock_profile_stages_and_deduplicates_scene_system_fog_entries`
(`crates/shiv-rune/src/performance/mod.rs`).

## A read-only `gameinfo.gi` is the attribute, not a failed open

`perf::edit_error` is the answer both the health check and the editor use,
and it does not write. `FILE_ATTRIBUTE_READONLY` (and a Unix mode with no
write bits) is a refusal: the Windows runner's `MoveFileEx` returns access
denied for that file, and the attribute is left set. A write open that fails
with `ERROR_SHARING_VIOLATION` (32) is not a refusal — another handle shared
delete but not write, and the editor's sibling rename still replaces the
file. Any other open error is returned unchanged, so a check does not rename
a file it was not allowed to write. `fix_addons_mount` resolves a symlink
before that replace, keeps the mode, and refreshes `gameinfo.gi.shiv-orig`
when the file is a reset. Pinned by
`the_readonly_attribute_is_reported_and_left_unchanged`,
`a_share_delete_handle_is_not_a_read_only_gameinfo`,
`apply_refuses_a_readonly_attribute_without_changing_the_file`,
`a_share_delete_handle_blocks_the_write_open_but_not_the_replace`,
`a_symlink_is_edited_at_its_target_and_keeps_its_mode`, and
`a_steam_reset_refreshes_the_original_backup`.

## Windows release binaries use the GUI subsystem

`crates/shiv-rune/src/main.rs` sets `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` so Windows release binaries launch directly into the GUI without spawning a persistent Command Prompt window whose closure terminates the app (issue `#8`), while debug builds keep console output. Enforced in `scripts/check_guards.py`.

## Locale catalogs and views stay fail-closed for i18n

All 8 locale files under `crates/shiv-rune/locales/app/` (`en`, `de`, `nl`, `fr`, `es`, `ru`, `zh-hans`, `ja`) must stay strictly aligned on singular keys, CLDR plural stems and forms (`.one`/`.other` for Western locales, `.one`/`.few`/`.many`/`.other` for `ru`, and `.other` for `zh-hans`/`ja`), placeholder variable sets, and non-empty values, while UI views must route visible strings through `crates/shiv-rune/src/i18n.rs` rather than hardcoding English literals in text/widget constructors (issue `#11`). Enforced by `scripts/check_guards.py` (which also enforces workspace lint invariants, `DialogSize` modal sizing, transient-only `.backdrop_blur()`, single `anomalyco/rune` `[patch.crates-io]` parity, no lock temporaries held across `if let` / `while let` / `match` headers, no discarded `write!` results, and per-directory `.rs` file caps).

## Compact layouts & explicit UI state machines

Hot error enums (`InstallError`, `ApiError`, `ProfileError`, `ModProfileError`, `InterchangeError`, `SidecarError`, `ResetError`, `RegistryError`, `PerfError`, `CrosshairError`, `LaunchError`, `AddonsError`, `MigrateError`) and dense catalog DTOs/sidecars (`ModDto`, `Sidecar`) carry compile-time 64-bit `size_of` assertions so large multi-field cold variants stay boxed and outlined with `#[cold] #[inline(never)]`. Stateful UI workflows use explicit mutually exclusive `enum` state machines (`RepairPhase`, `ProfilesAvailability`, `ShareFormat`, `CatalogPhase`, `ApplyPhase`, `ComplockDiskState`, `InstalledLoadPhase`, `BatchQueueState`, `GameActivity`, `LaunchOverlay`, `LaunchNotice`, `ThemePickerState`) rather than parallel boolean flags.

## A second pair of eyes for every feature

Every feature PR gets two review passes (core logic / trust boundaries, and
UI/worker races), each finding converted into a fix, a regression/invariant
test, or a compile-time/CI enforcer so the same class of mistake cannot ship a
second time.
