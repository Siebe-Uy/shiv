# Legacy Slint Frontend (`shiv-ui`)

Isolated archive of the original Slint 1.18.1 (`winit-software`) frontend, moved out of the primary Cargo workspace (`crates/`) when Rune (`crates/shiv-rune`) became the first-party desktop frontend.

All Slint-specific unit, integration, and controller-guard tests (`tests/guards.rs`, `tests/cli.rs`) live in this directory so they can be run independently or removed cleanly (`rm -rf frontends/slint`):

```sh
cargo test --locked --manifest-path frontends/slint/Cargo.toml
cargo clippy --locked --manifest-path frontends/slint/Cargo.toml --all-targets -- -D warnings
```
