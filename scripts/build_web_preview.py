#!/usr/bin/env python3
"""Build Shiv's Rune UI as a WebAssembly live preview bundle for the Astro site."""

from __future__ import annotations

import argparse
import gzip
import shutil
import subprocess
import sys
from pathlib import Path


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--profile",
        default="release-quick",
        choices=("release-quick", "release", "dev"),
        help="Cargo profile for wasm32 build (default: release-quick)",
    )
    ap.add_argument(
        "--out",
        default="site/public/preview",
        help="Output directory for wasm-bindgen JS/WASM bundle",
    )
    ap.add_argument(
        "--skip-cargo",
        action="store_true",
        help="Reuse existing compiled .wasm without invoking cargo",
    )
    args = ap.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    out_dir = (repo_root / args.out).resolve()

    if not args.skip_cargo:
        cmd = [
            "cargo",
            "build",
            "--target",
            "wasm32-unknown-unknown",
            "--locked",
            "-p",
            "shiv-rune",
            "--bin",
            "shiv",
        ]
        if args.profile == "release":
            cmd.append("--release")
        elif args.profile != "dev":
            cmd.extend(["--profile", args.profile])
        subprocess.run(cmd, cwd=repo_root, check=True)

    target_subdir = "debug" if args.profile == "dev" else args.profile
    wasm_in = repo_root / "target" / "wasm32-unknown-unknown" / target_subdir / "shiv.wasm"
    if not wasm_in.is_file():
        print(f"error: expected compiled wasm at {wasm_in}", file=sys.stderr)
        return 1

    if out_dir.exists():
        shutil.rmtree(out_dir)
    out_dir.mkdir(parents=True, exist_ok=True)

    subprocess.run(
        [
            "wasm-bindgen",
            "--target",
            "web",
            "--no-typescript",
            "--out-dir",
            str(out_dir),
            "--out-name",
            "shiv",
            str(wasm_in),
        ],
        cwd=repo_root,
        check=True,
    )

    wasm_out = out_dir / "shiv_bg.wasm"
    wasm_opt = shutil.which("wasm-opt")
    if wasm_opt and args.profile != "dev":
        subprocess.run([wasm_opt, "-Oz", str(wasm_out), "-o", str(wasm_out)], check=True)

    raw_bytes = wasm_out.read_bytes()
    gz_bytes = gzip.compress(raw_bytes, compresslevel=9)
    print(
        f"built {wasm_out.relative_to(repo_root)}: "
        f"{len(raw_bytes) / (1024 * 1024):.2f} MiB raw, "
        f"{len(gz_bytes) / (1024 * 1024):.2f} MiB gzip"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
