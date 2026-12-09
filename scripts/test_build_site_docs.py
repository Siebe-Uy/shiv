import json
import tempfile
import unittest
from pathlib import Path

import build_site_docs as bsd

REPO_ROOT = Path(__file__).resolve().parent.parent


class BuildSiteDocsTests(unittest.TestCase):
    def test_strip_frontmatter_removes_only_leading_yaml(self) -> None:
        doc = "---\nname: Shiv\nversion: 0.21.0\n---\n\n# Heading\n\nBody\n---\nRule stays\n"
        stripped = bsd.strip_frontmatter(doc)
        self.assertTrue(stripped.startswith("\n# Heading") or stripped.startswith("# Heading"))
        self.assertIn("Rule stays", stripped)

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

    def test_build_site_docs_stages_all_manifest_targets_and_assets(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            out = tmp_path / "docs"
            meta = tmp_path / "site-meta.json"
            public_dir = tmp_path / "assets"

            bsd.build_site_docs(
                REPO_ROOT,
                out,
                meta_path=meta,
                public_dir=public_dir,
                base="/shiv",
                repo="baxter-society/shiv",
                changelog_text="## v0.21.0 (2026-12-09)\n\n- fix(complock): builder confirm\n",
            )

            self.assertTrue((public_dir / "shiv-banner-dark.png").is_file())
            self.assertTrue((public_dir / "shiv-mark.svg").is_file())
            self.assertTrue((public_dir / "favicon.svg").is_file())

            self.assertIn("../history/", (out / "performance" / "results.md").read_text())
            self.assertIn("../results/", (out / "performance" / "history.md").read_text())
            self.assertIn("## v0.21.0", (out / "changelog.md").read_text())

            design_text = (out / "design.md").read_text(encoding="utf-8")
            self.assertTrue(design_text.startswith("---\ntitle: \"Shiv Design System\""))
            after_fm = bsd.strip_frontmatter(design_text).lstrip()
            self.assertFalse(after_fm.startswith("---"))
            self.assertNotIn("version: 0.21.0\nname: Shiv", design_text)

            meta_data = json.loads(meta.read_text(encoding="utf-8"))
            self.assertEqual(meta_data["base"], "/shiv")
            self.assertEqual(meta_data["repo"], "baxter-society/shiv")
            self.assertGreaterEqual(len(meta_data["docs"]), 10)

            for doc in meta_data["docs"]:
                slug = str(doc["slug"])
                self.assertTrue(
                    (out / f"{slug}.md").is_file(),
                    f"manifest entry {slug!r} missing staged markdown file",
                )
                self.assertTrue(str(doc["href"]).startswith("/shiv/docs/"))


if __name__ == "__main__":
    unittest.main()
