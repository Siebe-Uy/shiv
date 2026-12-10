set shell := ["bash", "-euo", "pipefail", "-c"]
set positional-arguments := true

# Run all local CI checks
ci: scripts fmt clippy test

# Run Python script unit tests and repository guards
scripts:
    python3 -m unittest discover -s scripts -p 'test_*.py'
    python3 scripts/check_dep_budget.py
    python3 scripts/check_pak_occupancy.py
    python3 scripts/check_guards.py

# Check formatting
fmt:
    cargo fmt --all --check

# Apply formatting
fmt-fix:
    cargo fmt --all

# Lint with Clippy (defaults to --workspace; pass e.g. `-p shiv-core` to scope)
clippy *args:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$#" -eq 0 ]; then
        cargo clippy --locked --workspace --all-targets -- -D warnings
    else
        cargo clippy --locked "$@" --all-targets -- -D warnings
    fi

# Run tests (uses cargo-nextest when installed; defaults to --workspace)
test *args:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ "$#" -eq 0 ]; then
        if command -v cargo-nextest >/dev/null 2>&1; then
            cargo nextest run --locked --workspace --no-tests=pass
            cargo test --locked --workspace --doc
        else
            cargo test --locked --workspace
        fi
    else
        if command -v cargo-nextest >/dev/null 2>&1; then
            cargo nextest run --locked --no-tests=pass "$@"
        else
            cargo test --locked "$@"
        fi
    fi

# Run the desktop app in release mode
run *args:
    cargo run --release -p shiv-rune -- {{args}}
