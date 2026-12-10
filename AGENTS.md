# AGENTS.md — how to work in this repository

This file is the entry point for any LLM (or human) picking up work here.
Shiv follows **`docs/engineering-core.md` (Profile: `Exemplar`)** plus the
project-specific rules and gates below.

## Read these first, in order

1. **`docs/engineering-core.md`** — reusable rule core (visibility, comments, naming, trust boundaries, fail-closed enforcers, measurements).
2. **`docs/proof-plan.md`** — performance gates, proof obligations, and review protocol.
3. **`docs/code-quality.md`** — bug-to-enforcer registry.
4. **On demand (before perf work or releases):** **`docs/perf-results.md`** (and archived baselines in `docs/perf-history.md`).

## Workspace map and crate tiers

| Crate | Tier / Standard | Responsibility |
|---|---|---|
| `shiv-rune` | **First-Party** (`#![deny(clippy::unwrap_used, clippy::expect_used, clippy::pedantic)]`) | Primary Rune GPU desktop frontend (`crates/shiv-rune/src/**`) + i18n/theme/virtualized screens |
| `shiv-app` | **First-Party** (same strict lints + worker guards) | UI-agnostic app logic: CLI, logging, formatting, descriptions, link classification, source filter, `PackStore`, worker runtime, game locator, zero-copy generic `thumbs`, CompLock calc, Omarchy parser, update target detection |
| `shiv-core` | **First-Party** (same strict lints + trust boundaries) | Game discovery, VPK install (`InstallGuard`/`InstallPermit`), pak slots (`pak_slot`), sidecars, profiles, CompLock, repair overlays, settings, Steam accounts, interchange |
| `shiv-api` | **First-Party** (same strict lints + TLS/redirect/size bounds) | Deadlock Mods catalog + query filtering, GameBanana, native `dmm-source` registries, `ureq` download helpers |
| `shiv-repair` | **First-Party wrapper + upstream-synced port** (`#![deny(clippy::unwrap_used, clippy::expect_used)]`, `CacheScope` idle-released caches) | Shiv-owned: `lib.rs`, `api.rs`, `gameinfo.rs`, `repair_backup.rs`; upstream-synced (`docs/upstream.json`): `mod_health.rs`, `vdata_history.rs`, `localization_overlay/` (minimize gratuitous diffs here) |
| `kv-parser`, `vpk-parser`, `source2-model`, `vpkmanager` | **Ported support crates** | Workspace `clippy`/`test` green; upstream-tracked via `docs/upstream.json` |

## Code navigation (`ripwire`)

When `ripwire` is on `PATH`, prefer it over blind `rg`/whole-file reads to locate and navigate code (~0.3 s cold, ~0.1 s warm via `~/.cache/ripwire`; compact legend is the default):

- **Locate code for a task:** `ripwire . --for="<task or symbol>"` — ranked signatures and file ranges; include exact symbol or file names verbatim.
- **Read one symbol (not the whole file):** `ripwire . --expand=SYM` (body + callee signatures).
- **Trace callers / blast radius:** `ripwire . --callers=SYM`, `ripwire . --impact=SYM` (transitive), `ripwire . --uses=SYM` (call/import/extends sites).
- **Exact text or Rust type references:** `ripwire . --grep="<pattern>"` — groups matches by enclosing symbol. Use this for Rust type/struct references (`--uses` leaves Rust read/write/type roles unindexed; `counts_floor="1"` means counts are floors, so `0` means "none found", not "none exists").
- **Stack trace / compiler error:** `ripwire . --from-trace=-` (pipe error on stdin).
- **Search `docs/`:** `ripwire . --recall="<topic>"` (markdown bodies; do not pass `--legend`).
- **Before writing a new helper:** `ripwire . --exemplar="<role>"` to match existing patterns.

## Where the work is

Check live open issues instead of a static list (always pass `--repo baxter-society/shiv`):

```sh
gh issue list --repo baxter-society/shiv --state open
```

Pick one issue or one coherent concern per PR, with its own proof.

## Key rules and what enforces them

| Rule | Enforcer |
|---|---|
| New pak numbers come from `pak_slot::occupied` / `pak_slot::free_slots`, never from files alone | Private `file_pak_numbers` in `pak_slot.rs` + `scripts/check_pak_occupancy.py` (`cargo test -p shiv-core --test pak_occupancy`) |
| Every pak rename or slot allocation takes `InstallPermit`, minted only by `InstallGuard`; `addons::next_pak` is `pub(crate)` | Type system + `const fn` signature pins & compile-fail check in `crates/shiv-core/tests/install_permit.rs` |
| No blocking I/O or `Worker body` helper calls on the UI event loop; workers never touch `thread_local!` handles and park on `Condvar` instead of polling; complete locale catalogs and no hardcoded UI strings; zero UI tests in `shiv-rune` | `scripts/check_guards.py` |
| No `unwrap`/`expect` in production code of `shiv-core`, `shiv-api`, `shiv-repair`, `shiv-app`, `shiv-rune` | `#![deny(clippy::unwrap_used, clippy::expect_used)]` at each crate root |
| First-party crates stay clean under Clippy's pedantic group | `#![deny(clippy::pedantic)]` + `clippy.toml` (`doc-valid-idents`) |
| CI bench diffs fail closed on empty/missing logs or >25% significant regressions | `.github/workflows/ci.yml` (`perf` job) + `scripts/bench_diff_summary.py` |
| Release dependency budget forbids heavy codecs (`symphonia`, `intel_tex_2`, `bcdec_rs`, `meshopt`, `zstd-sys`, `texture2ddecoder`, extra `image` features) | `scripts/check_dep_budget.py` in `.github/workflows/ci.yml` |

Full details and bug provenance are in `docs/code-quality.md`.

## Implementation guardrails

- **Event-loop discipline:** Keep controllers clean: put blocking `shiv_core`/`fs`/`ureq`/`rfd` calls and `CatalogIndex::build` inside `spawn_worker`, `SerialWriter::spawn_save`, `spawn_open_link`, or a helper documented with `/// Worker body`. Never access `thread_local!` cells from workers; snapshot inputs before spawning and mutate UI state via `AppHandle::update`.
- **Serialized persistence:** Coalesce rapid disk writes with `SerialWriter` (`shiv_app::runtime::SerialWriter`) and write atomically via `shiv_core::fs_util::write_atomic` (temp sibling + replace + `0o644` permissions).
- **UI navigation & state:** Screen routing uses the typed `Screen` enum (`crates/shiv-rune/src/main.rs`), never raw integers. Persist user-entered inputs and `TextEdit` state on `State` structs when switching active views.
- **External boundaries & serde:** Reject path traversal/symlinks/userinfo/downgrade redirects on untrusted inputs; bound external responses and manifests with explicit byte limits (`take(... + 1)`). Never combine `#[serde(default)]` with `skip_serializing_if` on `bool`.
- **Testing policy (hybrid):** Keep automated tests focused on trust boundaries, filesystem/parser/format correctness, and bug regressions in `shiv-core`, `shiv-api`, `shiv-repair`, `shiv-app`, `kv-parser`, `vpkmanager`, `vpk-parser`, and `source2-model`. **No UI tests in `shiv-rune`** (`scripts/check_guards.py` enforces zero `#[test]` / `#[cfg(test)]` / `tests/` in `crates/shiv-rune/`); verify UI changes by building and running the app live.
- **GitHub CLI:** pass `--repo baxter-society/shiv` to all `gh` commands.

## The non-negotiables

- Green checks after edits: run `just ci` (which runs `cargo fmt --all --check`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, `python3 scripts/check_dep_budget.py`, `python3 scripts/check_pak_occupancy.py`, `python3 -m unittest discover -s scripts -p 'test_*.py'`, and workspace tests). Locally, use `nix develop -c just ci` on Linux or `export CC=/usr/bin/cc CXX=/usr/bin/cc` on macOS.
- **lea** (`ssh lea.local`) is the Linux reference machine for hardware measurements recorded in `docs/perf-results.md`.
- No "what" inline comments; inline comments only for non-obvious **why** (1–2 lines). Doc comments state contracts on public items (and private `/// Worker body` helpers read by `guards.rs`).
- Keep PR and verification summaries concise and signal-only: state what changed and what checks ran in 1–2 lines. Include speed, memory, or binary-size measurements **only** when the change touches hot paths, dependencies, memory, or build profiles — omit those sections when not relevant.
