#!/usr/bin/env python3
"""Assemble the Starlight documentation content directory from single-source files.

Reads the live version from `crates/shiv-rune/Cargo.toml`, extracts the Install
guide from `README.md`, copies curated docs and screenshots into a clean
Starlight tree, and embeds generated `git-cliff` release notes when supplied.
"""

from __future__ import annotations

import argparse
import re
import shutil
import sys
from pathlib import Path

import data_release

DEFAULT_REPO = "baxter-society/shiv"
DEFAULT_BASE = "/shiv"
VERSION_FILE = "crates/shiv-rune/Cargo.toml"
BANNER_REL = Path("style/png/shiv-banner-dark.png")

LEADING_H1_RE = re.compile(r"^(?:[ \t]*\r?\n)*#\s+(.+?)\r?\n+")
INSTALL_HEADING_RE = re.compile(r"^##\s+Install\s*$", re.MULTILINE)
NEXT_H2_RE = re.compile(r"^##\s+", re.MULTILINE)


def strip_leading_h1(md: str) -> tuple[str | None, str]:
    """Remove a leading `# Title` heading so Starlight does not render H1 twice."""
    match = LEADING_H1_RE.match(md)
    if not match:
        return None, md.lstrip("\r\n")
    return match.group(1).strip(), md[match.end() :]


def with_frontmatter(title: str, description: str, body: str) -> str:
    safe_title = title.replace('"', '\\"')
    safe_desc = description.replace('"', '\\"')
    return (
        f'---\ntitle: "{safe_title}"\ndescription: "{safe_desc}"\n---\n\n'
        f'{body.lstrip()}\n'
    )


def extract_readme_install(readme_text: str, repo: str = DEFAULT_REPO) -> str:
    """Extract the `## Install` section from `README.md` with absolute GitHub links."""
    start = INSTALL_HEADING_RE.search(readme_text)
    if not start:
        raise ValueError("README.md has no `## Install` section")
    rest = readme_text[start.end() :]
    end = NEXT_H2_RE.search(rest)
    section = rest[: end.start()] if end else rest
    section = section.replace(
        "../../releases/latest", f"https://github.com/{repo}/releases/latest"
    )
    section = section.replace(
        "(CODE-SIGNING-POLICY.md)",
        f"(https://github.com/{repo}/blob/main/CODE-SIGNING-POLICY.md)",
    )
    return section.strip()


def normalize_base_prefix(base: str) -> str:
    stripped = base.strip("/")
    return f"/{stripped}" if stripped else ""


def render_landing_mdx(version: str, *, base: str, repo: str) -> str:
    ver = version.lstrip("v")
    prefix = normalize_base_prefix(base)
    release_url = f"https://github.com/{repo}/releases/latest"
    return f"""---
title: "Shiv"
description: "Lean, fast, GPU-accelerated Deadlock mod manager built in Rust — zero Electron, zero bloat."
template: splash
hero:
  tagline: "Native Rust Deadlock mod manager. Sub-millisecond catalog search, 990-pak overflow shards, 1-click patch repair, and 0 MB in-match overhead."
  image:
    file: ./assets/shiv-banner-dark.png
    alt: "Shiv — Deadlock mod manager. Lean, fast, no bloat. Built in Rust."
  actions:
    - text: "Download v{ver}"
      link: "{release_url}"
      icon: external
      variant: primary
    - text: "Explore Features"
      link: "{prefix}/features/"
      icon: right-arrow
      variant: secondary
    - text: "Install"
      link: "{prefix}/install/"
      variant: minimal
---

import {{ Card, CardGrid }} from '@astrojs/starlight/components';

<CardGrid stagger>
  <Card title="Native Rust & Zero Bloat" icon="rocket">
    GPU-accelerated UI powered by Rune (`wgpu`) — no Electron, no Chromium tabs, `~62 MB` private heap idle on Linux, and `0` frames over 16 ms during full-catalog scroll.
  </Card>
  <Card title="Instant Search & Offline Cache" icon="magnifier">
    Browse and filter 10,000+ mods in `&lt; 1 ms` with an in-memory `CatalogIndex`, `ETag`/`304` local caching, direct GameBanana fallback, and custom `dmm-source` registries.
  </Card>
  <Card title="990-Pak Overflow & Conflict Scanner" icon="warning">
    Automatically spills past Source 2's 99-pak cap across `addons2..=addons10` and detects cross-mod VPK file overlaps with a Prioritize / Disable dialog before launch.
  </Card>
  <Card title="Patch Repair & 1-Click Vanilla" icon="setting">
    Deterministic post-patch repair scanner with diff preview, backups, undo, optional auto-fix on launch, and instant Vanilla switching.
  </Card>
  <Card title="Instant Profiles & Migration" icon="random">
    Switch profiles via symlinks (Linux/macOS) or NTFS junctions (Windows) in milliseconds, and import directly from DMM, Grimoire (`mp1:`), GameBanana collections, or `.zip`/`.rar`/`.7z`/`.vpk`.
  </Card>
  <Card title="Competitive Toolkit & Headless CLI" icon="laptop">
    Built-in CompLock presets, live crosshair editor, *Launch &amp; Close* (`0 MB` in-match RAM), and headless CLI (`shiv launch`, `status`, `repair`, `update`, `profiles`).
  </Card>
</CardGrid>

## Dive Deeper

- [Feature Breakdown]({prefix}/features/) — everything Shiv ships today, without feature bloat.
- [Comparison: DMM vs. Grimoire vs. Shiv]({prefix}/comparison/) — side-by-side matrix of stack, RAM, features, and positioning.
- [Hardware Performance Results]({prefix}/performance/results/) — measured `lea` Linux baselines, Criterion A/B diffs, and allocation ceilings.
- [Changelog]({prefix}/changelog/) — release history generated directly from Conventional Commits via `git-cliff`.
"""


def render_changelog(changelog_text: str | None, *, repo: str) -> str:
    body = (changelog_text or "").strip()
    if not body:
        body = (
            f"Release notes are published on "
            f"[GitHub Releases](https://github.com/{repo}/releases) and generated "
            f"automatically on CI from Conventional Commits via `git-cliff`."
        )
    return with_frontmatter(
        "Changelog",
        "Release history generated directly from Conventional Commits via git-cliff.",
        body,
    )


def _stage_doc(
    src: Path,
    dest: Path,
    *,
    fallback_title: str,
    description: str,
    rewrites: dict[str, str] | None = None,
) -> None:
    text = src.read_text(encoding="utf-8")
    for old, new in (rewrites or {}).items():
        text = text.replace(old, new)
    heading, body = strip_leading_h1(text)
    title = heading or fallback_title
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(with_frontmatter(title, description, body), encoding="utf-8")


def build_site_docs(
    root: Path,
    out: Path,
    *,
    base: str = DEFAULT_BASE,
    repo: str = DEFAULT_REPO,
    changelog_text: str | None = None,
) -> list[Path]:
    """Assemble Starlight markdown/mdx files and assets in `out`."""
    if out.exists():
        shutil.rmtree(out)
    assets_out = out / "assets"
    assets_out.mkdir(parents=True, exist_ok=True)

    banner = root / BANNER_REL
    if not banner.is_file():
        raise FileNotFoundError(f"missing site banner asset: {banner}")
    shutil.copy2(banner, assets_out / banner.name)

    extra_assets = root / "docs" / "assets"
    if extra_assets.is_dir():
        for item in sorted(extra_assets.iterdir()):
            if item.is_file():
                shutil.copy2(item, assets_out / item.name)

    version = data_release.package_version(
        (root / VERSION_FILE).read_text(encoding="utf-8")
    )

    written: list[Path] = []

    def write(rel: str, content: str) -> None:
        target = out / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
        written.append(target)

    write("index.mdx", render_landing_mdx(version, base=base, repo=repo))

    readme_install = extract_readme_install(
        (root / "README.md").read_text(encoding="utf-8"), repo=repo
    )
    write(
        "install.md",
        with_frontmatter(
            "Install",
            "Install Shiv on Windows, Linux (AppImage, Flatpak, Nix), or build from source.",
            readme_install,
        ),
    )

    write("changelog.md", render_changelog(changelog_text, repo=repo))

    docs_dir = root / "docs"
    pages: list[tuple[str, str, str, str, dict[str, str] | None]] = [
        (
            "features.md",
            "features.md",
            "Features",
            "Overview of Shiv's catalog search, overflow shards, conflict scanner, patch repair, profiles, and CLI.",
            None,
        ),
        (
            "comparison.md",
            "comparison.md",
            "Comparison: DMM vs. Grimoire vs. Shiv",
            "Side-by-side comparison of Deadlock Mod Manager, Grimoire, and Shiv.",
            None,
        ),
        (
            "screenshots.md",
            "screenshots.md",
            "Screenshots",
            "Visual tour of Shiv's Brass Noir UI, catalog search, conflict scanner, CompLock, and repair tools.",
            None,
        ),
        (
            "perf-results.md",
            "performance/results.md",
            "Release performance results",
            "Measured hardware baselines on lea, Criterion A/B bench results, and CI regression gates.",
            {"(perf-history.md)": "(../history/)"},
        ),
        (
            "proof-plan.md",
            "performance/proof-plan.md",
            "The Shiv proof plan",
            "Performance gates, allocation ceilings, review protocol, and proof obligations.",
            None,
        ),
        (
            "perf-history.md",
            "performance/history.md",
            "Release performance history",
            "Archived hardware baselines and performance experiments prior to the current summary.",
            {
                "(perf-results.md)": "(../results/)",
                "(proof-plan.md)": "(../proof-plan/)",
            },
        ),
        (
            "code-quality.md",
            "engineering/code-quality.md",
            "How Shiv stays correct",
            "Bug-to-enforcer registry and compile-time/CI invariants across Shiv crates.",
            None,
        ),
        (
            "engineering-core.md",
            "engineering/engineering-core.md",
            "Reusable Engineering Core (v1)",
            "Project-agnostic engineering rules covering visibility, boundaries, fail-closed checks, and proofs.",
            None,
        ),
        (
            "repair-port.md",
            "engineering/repair-port.md",
            "Repair engine port",
            "How shiv-repair and source2-model track upstream Deadlock Mod Manager fixes.",
            None,
        ),
        (
            "toolkit.md",
            "engineering/toolkit.md",
            "Toolkit decision",
            "Historical Task 0 toolkit spike documenting the early UI renderer decision.",
            None,
        ),
    ]

    for src_name, dest_rel, fallback_title, desc, rewrites in pages:
        dest = out / dest_rel
        _stage_doc(
            docs_dir / src_name,
            dest,
            fallback_title=fallback_title,
            description=desc,
            rewrites=rewrites,
        )
        written.append(dest)

    return written


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", default="_site_docs", help="Output directory for Starlight docs")
    ap.add_argument("--base", default=DEFAULT_BASE, help="Site base path (e.g. /shiv or /)")
    ap.add_argument("--repo", default=DEFAULT_REPO, help="GitHub repository slug")
    ap.add_argument(
        "--changelog-file",
        default="",
        help="Optional Markdown file generated by git-cliff",
    )
    args = ap.parse_args()

    changelog_text: str | None = None
    if args.changelog_file:
        changelog_text = Path(args.changelog_file).read_text(encoding="utf-8")

    written = build_site_docs(
        Path("."),
        Path(args.out),
        base=args.base,
        repo=args.repo,
        changelog_text=changelog_text,
    )
    print(f"staged {len(written)} Starlight pages in {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
