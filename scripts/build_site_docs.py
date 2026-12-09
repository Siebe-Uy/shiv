#!/usr/bin/env python3
"""Assemble the Astro documentation content directory, site metadata, and brand assets.

Reads the live version from `crates/shiv-rune/Cargo.toml`, extracts the Install
guide from `README.md`, stages curated docs and `DESIGN.md` with clean Astro
Content Collection frontmatter, emits `site-meta.json` for navigation, and
copies brand SVGs/PNGs into the static public directory.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import sys
from dataclasses import dataclass
from pathlib import Path

import data_release

DEFAULT_REPO = "baxter-society/shiv"
DEFAULT_BASE = "/shiv"
VERSION_FILE = "crates/shiv-rune/Cargo.toml"

FRONTMATTER_RE = re.compile(r"^\ufeff?---[ \t]*\r?\n.*?\r?\n---[ \t]*(?:\r?\n|$)", re.DOTALL)
LEADING_H1_RE = re.compile(r"^(?:[ \t]*\r?\n)*#\s+(.+?)\r?\n+")
INSTALL_HEADING_RE = re.compile(r"^##\s+Install\s*$", re.MULTILINE)
NEXT_H2_RE = re.compile(r"^##\s+", re.MULTILINE)

BRAND_SVGS = (
    "favicon.svg",
    "shiv-icon.svg",
    "shiv-icon-small.svg",
    "shiv-mark.svg",
    "shiv-mark-light.svg",
    "shiv-mark-mono.svg",
    "shiv-wordmark.svg",
    "shiv-wordmark-light.svg",
    "shiv-wordmark-mono.svg",
)
BANNER_REL = Path("style/png/shiv-banner-dark.png")


@dataclass(frozen=True)
class DocSpec:
    src_rel: str
    dest_rel: str
    fallback_title: str
    description: str
    section: str
    order: int
    rewrites: dict[str, str] | None = None


def strip_frontmatter(md: str) -> str:
    """Remove any leading YAML frontmatter block before staging into Astro."""
    return FRONTMATTER_RE.sub("", md, count=1)


def strip_leading_h1(md: str) -> tuple[str | None, str]:
    """Remove a leading `# Title` heading so the layout renders H1 once."""
    match = LEADING_H1_RE.match(md)
    if not match:
        return None, md.lstrip("\r\n")
    return match.group(1).strip(), md[match.end() :]


def with_frontmatter(
    title: str,
    description: str,
    section: str,
    order: int,
    body: str,
) -> str:
    safe_title = title.replace('"', '\\"')
    safe_desc = description.replace('"', '\\"')
    safe_section = section.replace('"', '\\"')
    return (
        "---\n"
        f'title: "{safe_title}"\n'
        f'description: "{safe_desc}"\n'
        f'section: "{safe_section}"\n'
        f"order: {order}\n"
        "---\n\n"
        f"{body.lstrip()}\n"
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


def doc_slug(dest_rel: str) -> str:
    return dest_rel.removesuffix(".md").removesuffix(".mdx")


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
        "Overview",
        4,
        body,
    )


def _stage_doc(
    src: Path,
    dest: Path,
    *,
    fallback_title: str,
    description: str,
    section: str,
    order: int,
    rewrites: dict[str, str] | None = None,
) -> dict[str, object]:
    text = strip_frontmatter(src.read_text(encoding="utf-8"))
    for old, new in (rewrites or {}).items():
        text = text.replace(old, new)
    heading, body = strip_leading_h1(text)
    title = heading or fallback_title
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_text(
        with_frontmatter(title, description, section, order, body),
        encoding="utf-8",
    )
    return {
        "title": title,
        "description": description,
        "section": section,
        "order": order,
    }


def _copy_assets(root: Path, public_dir: Path) -> None:
    if public_dir.exists():
        shutil.rmtree(public_dir)
    public_dir.mkdir(parents=True, exist_ok=True)

    for svg_name in BRAND_SVGS:
        src = root / "style" / "svg" / svg_name
        if not src.is_file():
            raise FileNotFoundError(f"missing SVG brand asset: {src}")
        shutil.copy2(src, public_dir / svg_name)

    banner = root / BANNER_REL
    if not banner.is_file():
        raise FileNotFoundError(f"missing site banner asset: {banner}")
    shutil.copy2(banner, public_dir / banner.name)

    extra_assets = root / "docs" / "assets"
    if extra_assets.is_dir():
        for item in sorted(extra_assets.iterdir()):
            if item.is_file():
                shutil.copy2(item, public_dir / item.name)


def build_site_docs(
    root: Path,
    out: Path,
    *,
    meta_path: Path | None = None,
    public_dir: Path | None = None,
    base: str = DEFAULT_BASE,
    repo: str = DEFAULT_REPO,
    changelog_text: str | None = None,
) -> list[Path]:
    """Stage Astro markdown docs, brand assets, and `site-meta.json`."""
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True, exist_ok=True)

    if public_dir is not None:
        _copy_assets(root, public_dir)

    version = data_release.package_version(
        (root / VERSION_FILE).read_text(encoding="utf-8")
    )
    prefix = normalize_base_prefix(base)

    written: list[Path] = []
    manifest: list[dict[str, object]] = []

    def record_doc(dest_rel: str, meta_entry: dict[str, object]) -> None:
        slug = doc_slug(dest_rel)
        manifest.append(
            {
                **meta_entry,
                "slug": slug,
                "href": f"{prefix}/docs/{slug}/",
            }
        )

    def write(rel: str, content: str, *, title: str, description: str, section: str, order: int) -> None:
        target = out / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
        written.append(target)
        record_doc(
            rel,
            {
                "title": title,
                "description": description,
                "section": section,
                "order": order,
            },
        )

    specs: list[DocSpec] = [
        DocSpec(
            "docs/features.md",
            "features.md",
            "Features",
            "Catalog search, overflow shards, VPK conflict scanner, patch repair, profiles, CompLock, and CLI.",
            "Overview",
            1,
        ),
        DocSpec(
            "docs/comparison.md",
            "comparison.md",
            "Comparison: DMM vs. Grimoire vs. Shiv",
            "Side-by-side comparison of Deadlock Mod Manager, Grimoire, and Shiv.",
            "Overview",
            3,
            {
                "`CODE-SIGNING-POLICY.md`": f"[CODE-SIGNING-POLICY.md](https://github.com/{repo}/blob/main/CODE-SIGNING-POLICY.md)",
            },
        ),
        DocSpec(
            "DESIGN.md",
            "design.md",
            "Shiv Design System",
            "Unified Brass Noir design system for the native Rune desktop client and the website.",
            "Design",
            1,
        ),
        DocSpec(
            "docs/perf-results.md",
            "performance/results.md",
            "Release performance results",
            "Measured hardware baselines on lea, Criterion A/B bench results, and CI regression gates.",
            "Performance",
            1,
            {"(perf-history.md)": "(../history/)"},
        ),
        DocSpec(
            "docs/proof-plan.md",
            "performance/proof-plan.md",
            "The Shiv proof plan",
            "Performance gates, allocation ceilings, review protocol, and proof obligations.",
            "Performance",
            2,
        ),
        DocSpec(
            "docs/perf-history.md",
            "performance/history.md",
            "Release performance history",
            "Archived hardware baselines and performance experiments prior to the current summary.",
            "Performance",
            3,
            {
                "(perf-results.md)": "(../results/)",
                "(proof-plan.md)": "(../proof-plan/)",
            },
        ),
        DocSpec(
            "docs/code-quality.md",
            "engineering/code-quality.md",
            "How Shiv stays correct",
            "Bug-to-enforcer registry and compile-time/CI invariants across Shiv crates.",
            "Engineering",
            1,
        ),
        DocSpec(
            "docs/engineering-core.md",
            "engineering/engineering-core.md",
            "Reusable Engineering Core (v1)",
            "Project-agnostic engineering rules covering visibility, boundaries, fail-closed checks, and proofs.",
            "Engineering",
            2,
        ),
        DocSpec(
            "docs/repair-port.md",
            "engineering/repair-port.md",
            "Repair engine port",
            "How shiv-repair and source2-model track upstream Deadlock Mod Manager fixes.",
            "Engineering",
            3,
        ),
        DocSpec(
            "docs/toolkit.md",
            "engineering/toolkit.md",
            "Toolkit decision",
            "Historical Task 0 toolkit spike documenting the early UI renderer decision.",
            "Engineering",
            4,
        ),
    ]

    for spec in specs:
        dest = out / spec.dest_rel
        meta_entry = _stage_doc(
            root / spec.src_rel,
            dest,
            fallback_title=spec.fallback_title,
            description=spec.description,
            section=spec.section,
            order=spec.order,
            rewrites=spec.rewrites,
        )
        written.append(dest)
        record_doc(spec.dest_rel, meta_entry)

    readme_install = extract_readme_install(
        (root / "README.md").read_text(encoding="utf-8"), repo=repo
    )
    write(
        "install.md",
        with_frontmatter(
            "Install",
            "Install Shiv on Windows, Linux (AppImage, Flatpak, Nix), or build from source.",
            "Overview",
            2,
            readme_install,
        ),
        title="Install",
        description="Install Shiv on Windows, Linux (AppImage, Flatpak, Nix), or build from source.",
        section="Overview",
        order=2,
    )

    write(
        "changelog.md",
        render_changelog(changelog_text, repo=repo),
        title="Changelog",
        description="Release history generated directly from Conventional Commits via git-cliff.",
        section="Overview",
        order=4,
    )

    section_order = {"Overview": 0, "Design": 1, "Performance": 2, "Engineering": 3}
    manifest.sort(
        key=lambda item: (
            section_order.get(str(item["section"]), 99),
            int(item["order"]),  # type: ignore[arg-type]
        )
    )

    if meta_path is not None:
        meta_path.parent.mkdir(parents=True, exist_ok=True)
        meta_payload = {
            "version": version.lstrip("v"),
            "repo": repo,
            "base": prefix or "/",
            "releaseUrl": f"https://github.com/{repo}/releases/latest",
            "repoUrl": f"https://github.com/{repo}",
            "docs": manifest,
        }
        meta_path.write_text(json.dumps(meta_payload, indent=2) + "\n", encoding="utf-8")

    return written


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--out",
        default="site/src/content/docs",
        help="Output directory for Astro documentation markdown",
    )
    ap.add_argument(
        "--meta",
        default="site/src/generated/site-meta.json",
        help="Output path for generated site metadata JSON",
    )
    ap.add_argument(
        "--public",
        default="site/public/assets",
        help="Output directory for static brand SVGs and images",
    )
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
        meta_path=Path(args.meta) if args.meta else None,
        public_dir=Path(args.public) if args.public else None,
        base=args.base,
        repo=args.repo,
        changelog_text=changelog_text,
    )
    print(f"staged {len(written)} Astro docs pages in {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
