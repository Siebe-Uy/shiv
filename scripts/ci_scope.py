#!/usr/bin/env python3
"""Decide which CI jobs and crates must run for a push, PR, or manual dispatch.

Pull requests run the unified Linux check job (`check`), scoped to affected
crates (or skipping Rust builds entirely when no crate is affected), plus the
Windows job whenever Windows-sensitive files or `cfg(windows)`/`cfg(unix)` code
is touched (or via the `windows` PR label), and `perf` via the `perf` PR label.

Normal post-merge `push` runs to `main` are skipped once the PR checks already
passed, EXCEPT when a release version in `crates/shiv-rune/Cargo.toml` is ahead
of the latest `v*` tag (landing the release PR or follow-up fixes while waiting
for its tag) or on `workflow_dispatch`, where everything runs in full (`full=true`).
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path

import data_release

CRATES_DIR = "crates"
VERSION_FILE = "crates/shiv-rune/Cargo.toml"
NULL_SHA = "0" * 40
CRATE_NAME = re.compile(r"^[A-Za-z0-9_-]+$")
# Paths that cannot change what the cargo tests exercise. Anything else that
# is not inside a known crate (lockfile, toolchain, workflows, build config)
# is treated as affecting every crate.
INERT_PREFIXES = ("docs/", "scripts/", "packaging/", "style/")
INERT_FILES = {"LICENSE", "AGENTS.md", "README.md", "cliff.toml", "flake.lock", "flake.nix"}

WINDOWS_SENSITIVE_FILES = {
    "crates/shiv-core/tests/alloc_ceilings.rs",
    "crates/shiv-core/tests/interchange_import_peak.rs",
    "crates/shiv-core/src/interchange.rs",
}
WINDOWS_CODE_RE = re.compile(
    r'\b(?:windows|win32|winapi|windows_sys)\b|target_os\s*=\s*"windows"|cfg!?\s*\([^)]*(?:windows|unix)',
    re.IGNORECASE,
)


def crate_of(path: str) -> str | None:
    parts = path.split("/")
    if len(parts) > 2 and parts[0] == CRATES_DIR:
        return parts[1]
    return None


def affected_crates(paths: list[str], deps: dict[str, set[str]]) -> set[str] | None:
    """Changed crates plus their dependents; None when everything is affected."""
    changed: set[str] = set()
    for path in paths:
        crate = crate_of(path)
        if crate in deps:
            changed.add(crate)
        elif not (
            path in INERT_FILES
            or path.startswith(INERT_PREFIXES)
            or path.endswith(".md")
        ):
            return None
    affected = set(changed)
    grew = True
    while grew:
        grew = False
        for crate, needs in deps.items():
            if crate not in affected and needs & affected:
                affected.add(crate)
                grew = True
    return affected


def version_bumped(diff: str) -> bool:
    return re.search(r"^[+-]version\s*=", diff, re.MULTILINE) is not None


def workspace_deps(root: Path) -> dict[str, set[str]]:
    import tomllib  # Python 3.11+; only the scope job (ubuntu-latest) calls this

    manifests = {}
    for manifest in sorted((root / CRATES_DIR).glob("*/Cargo.toml")):
        manifests[manifest.parent.name] = tomllib.loads(manifest.read_text())
    names = {
        crate: data.get("package", {}).get("name", crate)
        for crate, data in manifests.items()
    }
    by_name = {name: crate for crate, name in names.items()}
    deps: dict[str, set[str]] = {}
    for crate, data in manifests.items():
        used: set[str] = set()
        for table in ("dependencies", "dev-dependencies", "build-dependencies"):
            for dep, spec in data.get(table, {}).items():
                package = spec.get("package", dep) if isinstance(spec, dict) else dep
                if package in by_name:
                    used.add(by_name[package])
        deps[crate] = used
    return deps


def release_pending(root: Path, *, latest_tag: str | None = None) -> bool:
    """True when `crates/shiv-rune/Cargo.toml` is ahead of the latest `v*` tag."""
    current = data_release.package_version((root / VERSION_FILE).read_text())
    if latest_tag is None:
        tags = git("tag", "--list", "v*", "--sort=-v:refname").splitlines()
        tag = tags[0] if tags else "v0.0.0"
    else:
        tag = latest_tag
    return data_release.cmp_version(current=current, tag=tag) == "ahead"


def needs_windows(
    paths: list[str],
    affected: set[str] | None,
    *,
    file_contents: Callable[[str], str],
    diff_text: Callable[[str], str],
) -> bool:
    """True when the change can break Windows builds or Windows-specific tests."""
    if affected is None:
        return True
    for path in paths:
        if path.startswith("packaging/windows/"):
            return True
        if path in WINDOWS_SENSITIVE_FILES:
            return True
        if path in ("Cargo.toml", "build.rs") or path.endswith(("/Cargo.toml", "/build.rs")):
            return True
        if path.endswith(".rs") and (
            WINDOWS_CODE_RE.search(file_contents(path))
            or WINDOWS_CODE_RE.search(diff_text(path))
        ):
            return True
    return False


def decide_scope(
    *,
    event: str,
    usable_base: bool,
    paths: list[str],
    deps: dict[str, set[str]],
    version_changed: bool,
    pending_release: bool,
    labels: set[str],
    file_contents: Callable[[str], str],
    diff_text: Callable[[str], str],
) -> dict[str, str]:
    full = (
        (event == "workflow_dispatch")
        or (not usable_base)
        or version_changed
        or (event == "push" and pending_release)
    )
    if event == "push" and not full:
        return {
            "full": "false",
            "run_check": "false",
            "run_rust": "false",
            "test_all": "false",
            "test_args": "",
            "run_windows": "false",
            "run_perf": "false",
        }

    affected = None if full else affected_crates(paths, deps)
    test_all = full or affected is None
    crates = [] if test_all else sorted(affected)
    for crate in crates:
        if not CRATE_NAME.fullmatch(crate):
            sys.exit(f"refusing crate name {crate!r}")
    run_check = True
    run_rust = test_all or bool(crates)
    run_windows = (
        full
        or ("windows" in labels)
        or needs_windows(paths, affected, file_contents=file_contents, diff_text=diff_text)
    )
    run_perf = full or ("perf" in labels)
    return {
        "full": str(full).lower(),
        "run_check": str(run_check).lower(),
        "run_rust": str(run_rust).lower(),
        "test_all": str(test_all).lower(),
        "test_args": " ".join(f"-p {c}" for c in crates),
        "run_windows": str(run_windows).lower(),
        "run_perf": str(run_perf).lower(),
    }


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True
    ).stdout


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--event", required=True)
    ap.add_argument("--base", default="", help="commit to diff against")
    ap.add_argument("--head", required=True)
    ap.add_argument("--labels", default="", help="comma-separated PR label names")
    args = ap.parse_args()

    root = Path(".")
    deps = workspace_deps(root)
    base = args.base
    usable_base = bool(base) and base != NULL_SHA
    if usable_base:
        try:
            git("cat-file", "-e", f"{base}^{{commit}}")
        except subprocess.CalledProcessError:
            usable_base = False

    paths: list[str] = []
    version_changed = False
    if usable_base:
        paths = git("diff", "--name-only", base, args.head).splitlines()
        version_changed = version_bumped(git("diff", base, args.head, "--", VERSION_FILE))

    pending_release = (args.event == "push") and release_pending(root)
    labels = {part.strip().lower() for part in args.labels.split(",") if part.strip()}

    def read_file_text(rel: str) -> str:
        target = root / rel
        return target.read_text(errors="ignore") if target.is_file() else ""

    def read_diff_text(rel: str) -> str:
        return git("diff", base, args.head, "--", rel) if usable_base else ""

    scope = decide_scope(
        event=args.event,
        usable_base=usable_base,
        paths=paths,
        deps=deps,
        version_changed=version_changed,
        pending_release=pending_release,
        labels=labels,
        file_contents=read_file_text,
        diff_text=read_diff_text,
    )
    for key, val in scope.items():
        print(f"{key}={val}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
