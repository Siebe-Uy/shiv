#!/usr/bin/env python3
"""Fail-closed dependency budget gate for `shiv-rune`'s normal build graph.

Verifies via `cargo tree --locked -p shiv-rune --edges normal` that pruned codecs
and script engines (`symphonia`, `rquickjs`, `intel_tex_2`, `bcdec_rs`,
`zstd-sys`, `meshopt`, `texture2ddecoder`) stay out of the shipped binary and
that `image` only enables lightweight raster codecs.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

FORBIDDEN_CRATES = frozenset(
    {
        "symphonia",
        "symphonia-core",
        "rquickjs",
        "intel_tex_2",
        "bcdec_rs",
        "zstd-sys",
        "meshopt",
        "texture2ddecoder",
    }
)
ALLOWED_IMAGE_FEATURES = frozenset({"jpeg", "png", "webp", "bmp", "gif", "ico"})
ANSI_ESCAPE = re.compile(r"\x1b\[[0-9;]*[A-Za-z]")
PACKAGE_LINE = re.compile(r"^([^\s]+)\s+v[^\s]+(?:\s+\([^)]+\))?(?:\s+(.*))?$")


def check_tree_lines(lines: list[str]) -> list[str]:
    seen_packages = 0
    problems: list[str] = []
    for raw in lines:
        line = ANSI_ESCAPE.sub("", raw).strip()
        if line.endswith(" (*)"):
            line = line[:-4].strip()
        if not line:
            continue
        match = PACKAGE_LINE.match(line)
        if not match:
            continue
        seen_packages += 1
        name = match.group(1)
        features_raw = (match.group(2) or "").strip()
        if name in FORBIDDEN_CRATES:
            problems.append(f"forbidden crate in shiv-rune dependency graph: {name}")
        if name == "image":
            enabled = {f.strip() for f in features_raw.split(",") if f.strip()}
            disallowed = sorted(enabled - ALLOWED_IMAGE_FEATURES)
            if disallowed:
                problems.append(
                    f"disallowed `image` features in shiv-rune graph: {', '.join(disallowed)}"
                )
    if seen_packages == 0:
        raise ValueError("dep-budget check: cargo tree produced no packages")
    return problems


def run_cargo_tree(repo_root: Path) -> list[str]:
    proc = subprocess.run(
        [
            "cargo",
            "tree",
            "--locked",
            "--color",
            "never",
            "-p",
            "shiv-rune",
            "--edges",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p} {f}",
        ],
        cwd=repo_root,
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.strip() or "cargo tree failed")
    return proc.stdout.splitlines()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tree-file", help="Inspect a saved cargo-tree output file instead of running cargo")
    parser.add_argument("--repo", default=".", help="Repository root for cargo tree")
    args = parser.parse_args(argv)

    try:
        if args.tree_file:
            lines = Path(args.tree_file).read_text(encoding="utf-8").splitlines()
        else:
            lines = run_cargo_tree(Path(args.repo).resolve())
        problems = check_tree_lines(lines)
    except (OSError, RuntimeError, ValueError) as error:
        print(error, file=sys.stderr)
        return 2

    if problems:
        print("dependency budget check failed:", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    print("dependency budget check passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
