#!/usr/bin/env python3
"""Decide how much CI has to run for a push or pull request.

Full scope (every test, the Windows job, the perf gates) runs on a manual
dispatch and on the commit that bumps the shiv-rune version, which is a release.
Every other change tests only the crates it touched plus the crates that
depend on them.

Prints GitHub Actions outputs: `full`, `test_all` and `test_args`.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

CRATES_DIR = "crates"
VERSION_FILE = "crates/shiv-rune/Cargo.toml"
NULL_SHA = "0" * 40
CRATE_NAME = re.compile(r"^[A-Za-z0-9_-]+$")
# Paths that cannot change what the cargo tests exercise. Anything else that
# is not inside a known crate (lockfile, toolchain, workflows, build config)
# is treated as affecting every crate.
INERT_PREFIXES = ("docs/", "scripts/", "packaging/", "style/", "frontends/")
INERT_FILES = {"LICENSE", "AGENTS.md", "README.md", "cliff.toml", "flake.lock", "flake.nix"}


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


def git(*args: str) -> str:
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True
    ).stdout


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--event", required=True)
    ap.add_argument("--base", default="", help="commit to diff against")
    ap.add_argument("--head", required=True)
    args = ap.parse_args()

    deps = workspace_deps(Path("."))
    base = args.base
    usable = bool(base) and base != NULL_SHA
    if usable:
        try:
            git("cat-file", "-e", f"{base}^{{commit}}")
        except subprocess.CalledProcessError:
            usable = False

    full = args.event == "workflow_dispatch" or not usable
    paths: list[str] = []
    if usable:
        paths = git("diff", "--name-only", base, args.head).splitlines()
        if args.event == "push" and version_bumped(
            git("diff", base, args.head, "--", VERSION_FILE)
        ):
            full = True

    affected = None if full else affected_crates(paths, deps)
    test_all = full or affected is None
    crates = [] if test_all else sorted(affected)
    for crate in crates:
        if not CRATE_NAME.fullmatch(crate):
            sys.exit(f"refusing crate name {crate!r}")
    test_args = " ".join(f"-p {c}" for c in crates)
    print(f"full={str(full).lower()}")
    print(f"test_all={str(test_all).lower()}")
    print(f"test_args={test_args}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
