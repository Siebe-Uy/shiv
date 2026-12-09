import json
import tempfile
import unittest
from pathlib import Path

import build_site_docs as bsd

REPO_ROOT = Path(__file__).resolve().parent.parent


class BuildSiteDocsTests(unittest.TestCase):
    def test_strip_leading_h1_removes_only_first_heading(self) -> None:
        title, body = bsd.strip_leading_h1("\n# My Title\n\nBody text\n## Sub\n")
        self.assertEqual(title, "My Title")
        self.assertTrue(body.startswith("Body text"))
        self.assertIn("## Sub", body)

        missing_title, untouched = bsd.strip_leading_h1("## Starts with H2\nText\n")
        self.assertIsNone(missing_title)
        self.assertTrue(untouched.startswith("## Starts with H2"))

    def test_extract_readme_install_rewrites_relative_links(self) -> None:
        sample = (
            "# Header\n\nIntro\n\n"
            "## Install\n\n"
            "Get it from [latest release](../../releases/latest) "
            "and see [signing](CODE-SIGNING-POLICY.md).\n\n"
            "## Development\n\ncargo test\n"
        )
        got = bsd.extract_readme_install(sample, repo="baxter-society/shiv")
        self.assertIn("https://github.com/baxter-society/shiv/releases/latest", got)
        self.assertIn(
            "https://github.com/baxter-society/shiv/blob/main/CODE-SIGNING-POLICY.md",
            got,
        )
        self.assertNotIn("Development", got)

    def test_render_landing_mdx_respects_base_and_version(self) -> None:
        subpath = bsd.render_landing_mdx("0.20.0", base="/shiv", repo="baxter-society/shiv")
        self.assertIn('text: "Download v0.20.0"', subpath)
        self.assertIn('link: "/shiv/features/"', subpath)
        self.assertIn('link: "/shiv/install/"', subpath)
        self.assertIn("./assets/shiv-banner-dark.png", subpath)

        root_base = bsd.render_landing_mdx("v0.21.0", base="/", repo="baxter-society/shiv")
        self.assertIn('text: "Download v0.21.0"', root_base)
        self.assertIn('link: "/features/"', root_base)
        self.assertNotIn("//features/", root_base)

    def test_build_site_docs_stages_all_sidebar_targets(self) -> None:
        config = json.loads(
            (REPO_ROOT / "docs" / "site" / "starlight.config.json").read_text(
                encoding="utf-8"
            )
        )

        sidebar_links: list[str] = []

        def collect(items: list[dict[str, object]]) -> None:
            for item in items:
                if "link" in item:
                    sidebar_links.append(str(item["link"]))
                if "items" in item:
                    collect(item["items"])  # type: ignore[arg-type]

        collect(config["sidebar"])
        self.assertGreater(len(sidebar_links), 5)

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "_site_docs"
            bsd.build_site_docs(
                REPO_ROOT,
                out,
                base="/shiv",
                repo="baxter-society/shiv",
                changelog_text="## v0.20.0 (2026-12-09)\n\n- feat: initial release log\n",
            )

            self.assertTrue((out / "assets" / "shiv-banner-dark.png").is_file())
            self.assertIn("../history/", (out / "performance" / "results.md").read_text())
            self.assertIn("../results/", (out / "performance" / "history.md").read_text())
            self.assertIn("## v0.20.0", (out / "changelog.md").read_text())

            for link in sidebar_links:
                trimmed = link.strip("/")
                candidates = (
                    [out / "index.md", out / "index.mdx"]
                    if not trimmed
                    else [
                        out / f"{trimmed}.md",
                        out / f"{trimmed}.mdx",
                        out / trimmed / "index.md",
                        out / trimmed / "index.mdx",
                    ]
                )
                self.assertTrue(
                    any(p.is_file() for p in candidates),
                    f"sidebar link {link!r} did not resolve to any staged file in {candidates}",
                )


if __name__ == "__main__":
    unittest.main()
