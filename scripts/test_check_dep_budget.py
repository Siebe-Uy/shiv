import tempfile
import unittest
from pathlib import Path

import check_dep_budget as cdb


CLEAN_TREE = """\
shiv-rune v0.12.0 (/repo/crates/shiv-rune)
image v0.25.10 bmp,gif,ico,jpeg,png,webp
shiv-repair v0.1.0 (/repo/crates/shiv-repair)
"""


class CheckDepBudgetTests(unittest.TestCase):
    def test_clean_tree_passes(self) -> None:
        self.assertEqual(cdb.check_tree_lines(CLEAN_TREE.splitlines()), [])

    def test_empty_tree_fails_closed(self) -> None:
        with self.assertRaises(ValueError):
            cdb.check_tree_lines([])

    def test_forbidden_crate_fails(self) -> None:
        problems = cdb.check_tree_lines((CLEAN_TREE + "intel_tex_2 v0.5.0\n").splitlines())
        self.assertTrue(any("intel_tex_2" in p for p in problems), problems)

    def test_dedup_star_suffix_is_ignored(self) -> None:
        lines = [
            "shiv-rune v0.12.0 (/repo/crates/shiv-rune)",
            "image v0.25.10 jpeg,png,webp (*)",
            "image v0.25.10 jpeg,png,webp \x1b[33m\x1b[2m(*)\x1b[39m\x1b[22m",
        ]
        self.assertEqual(cdb.check_tree_lines(lines), [])

    def test_extra_image_feature_fails(self) -> None:
        lines = [
            "shiv-rune v0.12.0 (/repo/crates/shiv-rune)",
            "image v0.25.10 jpeg,png,tiff,webp",
        ]
        problems = cdb.check_tree_lines(lines)
        self.assertTrue(any("tiff" in p for p in problems), problems)

    def test_cli_with_tree_file(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            p = Path(td) / "tree.txt"
            p.write_text(CLEAN_TREE, encoding="utf-8")
            self.assertEqual(cdb.main(["--tree-file", str(p)]), 0)


if __name__ == "__main__":
    unittest.main()
