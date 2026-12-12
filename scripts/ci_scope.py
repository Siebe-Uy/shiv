#!/usr/bin/env python3
"""Decide which CI jobs and crates must run for a push, PR, or manual dispatch.

Pull requests run the unified Linux check job (`check`), scoped to affected
crates (or skipping Rust builds entirely when no crate or only release metadata
is touched), plus the Windows job whenever Windows-sensitive files or
`cfg(windows)`/`cfg(unix)` code is touched (or via the `windows` PR label), and
`perf` via the `perf` PR label.

Normal post-merge `push` runs to `main` are skipped once the PR checks already
passed. Release pushes (a version-bump push or any push while
`crates/shiv-rune/Cargo.toml` is ahead of the latest `v*` tag) skip Windows
and Rust recompilation when only release metadata files changed, and run `perf`
against the latest `v*` tag only when `shiv-core` or `shiv-api` (or their
dependencies) changed since that tag.
"""

from __future__ import annotations

import argparse
import os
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
INERT_PREFIXES = ("docs/", "scripts/", "packaging/", "style/", "site/")
INERT_FILES = {
    "LICENSE",
    "AGENTS.md",
    "README.md",
    "cliff.toml",
    "release-plz.toml",
    "justfile",
    "flake.lock",
    "flake.nix",
    "devenv.nix",
    "devenv.yaml",
    "devenv.lock",
    ".envrc",
    ".gitignore",
    ".github/workflows/docs.yml",
    ".github/workflows/nix-cache.yml",
    ".github/workflows/site-check.yml",
}

RELEASE_METADATA_FILES = {
    VERSION_FILE,
    "Cargo.lock",
    "CHANGELOG.md",
    "packaging/flatpak/io.github.baxter_society.shiv.metainfo.xml",
}
PERF_CRATES = {"shiv-core", "shiv-api"}
VERSION_LINE_RE = re.compile(r'^[+-]version\s*=\s*"\d+\.\d+\.\d+"$')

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


def latest_version_tag() -> str | None:
    tags = git("tag", "--list", "v*", "--sort=-v:refname").splitlines()
    return tags[0] if tags else None


def release_pending(root: Path, *, latest_tag: str | None = None) -> bool:
    """True when `crates/shiv-rune/Cargo.toml` is ahead of the latest `v*` tag."""
    current = data_release.package_version((root / VERSION_FILE).read_text())
    tag = latest_version_tag() or "v0.0.0" if latest_tag is None else latest_tag
    return data_release.cmp_version(current=current, tag=tag) == "ahead"


def is_app_version_bump_diff(diff: str) -> bool:
    """True when `diff` only changes `shiv-rune`'s package version string."""
    lines = diff.splitlines()
    removed = [i for i, line in enumerate(lines) if line.startswith("-") and not line.startswith("---")]
    added = [i for i, line in enumerate(lines) if line.startswith("+") and not line.startswith("+++")]
    if not removed and not added:
        return True
    if len(removed) != 1 or len(added) != 1:
        return False
    r_idx, a_idx = removed[0], added[0]
    if a_idx != r_idx + 1:
        return False
    if not (VERSION_LINE_RE.fullmatch(lines[r_idx]) and VERSION_LINE_RE.fullmatch(lines[a_idx])):
        return False
    return r_idx > 0 and lines[r_idx - 1] == ' name = "shiv-rune"'


def is_release_metadata_only(
    paths: list[str], *, cargo_diff: str, lock_diff: str
) -> bool:
    """True when `paths` only touches release version/metainfo metadata."""
    if not paths or any(path not in RELEASE_METADATA_FILES for path in paths):
        return False
    if VERSION_FILE in paths and not is_app_version_bump_diff(cargo_diff):
        return False
    if "Cargo.lock" in paths and not is_app_version_bump_diff(lock_diff):
        return False
    return True


def needs_perf_for_release(
    paths_since_tag: list[str] | None,
    deps: dict[str, set[str]],
    *,
    lock_diff_since_tag: str,
) -> bool:
    """True when `shiv-core` or `shiv-api` changed since the previous release tag."""
    if paths_since_tag is None:
        return True
    filtered = [
        path
        for path in paths_since_tag
        if not (path == "Cargo.lock" and is_app_version_bump_diff(lock_diff_since_tag))
    ]
    affected = affected_crates(filtered, deps)
    return affected is None or bool(affected & PERF_CRATES)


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
        if path.endswith(".rs") and WINDOWS_CODE_RE.search(diff_text(path)):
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
    release_metadata_only: bool = False,
    perf_needed_for_release: bool = False,
    latest_tag: str | None = None,
) -> dict[str, str]:
    if event == "workflow_dispatch" or not usable_base:
        return {
            "full": "true",
            "run_check": "true",
            "run_rust": "true",
            "test_all": "true",
            "test_args": "",
            "run_windows": "true",
            "run_perf": "true",
            "perf_base": "",
        }

    if event == "push":
        if not pending_release and not version_changed:
            return {
                "full": "false",
                "run_check": "false",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "false",
                "perf_base": "",
            }
        if release_metadata_only:
            return {
                "full": "false",
                "run_check": "true",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "false",
                "perf_base": "",
            }
        run_perf = perf_needed_for_release
        perf_base = (latest_tag or "") if run_perf else ""
        return {
            "full": "true",
            "run_check": "true",
            "run_rust": "true",
            "test_all": "true",
            "test_args": "",
            "run_windows": "true",
            "run_perf": str(run_perf).lower(),
            "perf_base": perf_base,
        }

    if release_metadata_only:
        run_perf = "perf" in labels
        return {
            "full": "false",
            "run_check": "true",
            "run_rust": "false",
            "test_all": "false",
            "test_args": "",
            "run_windows": str("windows" in labels).lower(),
            "run_perf": str(run_perf).lower(),
            "perf_base": (latest_tag or "") if run_perf else "",
        }

    affected = affected_crates(paths, deps)
    test_all = affected is None
    crates = [] if test_all else sorted(affected)
    for crate in crates:
        if not CRATE_NAME.fullmatch(crate):
            sys.exit(f"refusing crate name {crate!r}")
    run_check = True
    run_rust = test_all or bool(crates)
    run_windows = ("windows" in labels) or needs_windows(
        paths, affected, file_contents=file_contents, diff_text=diff_text
    )
    run_perf = "perf" in labels
    return {
        "full": "false",
        "run_check": str(run_check).lower(),
        "run_rust": str(run_rust).lower(),
        "test_all": str(test_all).lower(),
        "test_args": " ".join(f"-p {c}" for c in crates),
        "run_windows": str(run_windows).lower(),
        "run_perf": str(run_perf).lower(),
        "perf_base": "",
    }


def format_summary(scope: dict[str, str], *, event: str) -> str:
    if scope["run_rust"] != "true":
        rust_cell = "skipped"
    elif scope["test_all"] == "true" or not scope["test_args"]:
        rust_cell = "workspace"
    else:
        crates = scope["test_args"].replace("-p ", "").split()
        rust_cell = ", ".join(f"`{c}`" for c in crates)
    win_cell = "run" if scope["run_windows"] == "true" else "skipped"
    if scope["run_perf"] == "true":
        base = scope["perf_base"] or "base"
        perf_cell = f"run (vs `{base}`)"
    else:
        perf_cell = "skipped"
    check_cell = "run" if scope["run_check"] == "true" else "skipped"
    return (
        f"### CI scope (`{event}`)\n\n"
        "| Scripts/guards | Rust (`clippy` + tests) | Windows | Perf |\n"
        "|---|---|---|---|\n"
        f"| {check_cell} | {rust_cell} | {win_cell} | {perf_cell} |\n"
    )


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
    cargo_diff = ""
    lock_diff = ""
    if usable_base:
        paths = git("diff", "--name-only", base, args.head).splitlines()
        cargo_diff = git("diff", base, args.head, "--", VERSION_FILE)
        lock_diff = git("diff", base, args.head, "--", "Cargo.lock")
        version_changed = version_bumped(cargo_diff)

    tag = latest_version_tag()
    pending_release = (args.event == "push") and release_pending(
        root, latest_tag=tag or "v0.0.0"
    )
    metadata_only = usable_base and is_release_metadata_only(
        paths, cargo_diff=cargo_diff, lock_diff=lock_diff
    )

    perf_needed = False
    if pending_release or version_changed or metadata_only:
        if tag is not None:
            paths_since_tag = git("diff", "--name-only", tag, args.head).splitlines()
            lock_diff_since_tag = git("diff", tag, args.head, "--", "Cargo.lock")
        else:
            paths_since_tag = None
            lock_diff_since_tag = ""
        perf_needed = needs_perf_for_release(
            paths_since_tag, deps, lock_diff_since_tag=lock_diff_since_tag
        )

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
        release_metadata_only=metadata_only,
        perf_needed_for_release=perf_needed,
        latest_tag=tag,
    )
    for key, val in scope.items():
        print(f"{key}={val}")
    summary_path = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary_path:
        with Path(summary_path).open("a", encoding="utf-8") as fh:
            fh.write(format_summary(scope, event=args.event))
    return 0


if __name__ == "__main__":
    sys.exit(main())
