import tempfile
import unittest
from pathlib import Path

import check_pak_occupancy as cpo


class CheckPakOccupancyTests(unittest.TestCase):
    def _seed_clean_repo(self, root: Path) -> Path:
        src = root / "crates" / "shiv-core" / "src"
        src.mkdir(parents=True, exist_ok=True)
        (src / "pak_slot.rs").write_text(
            "pub fn occupied() {}\nfn file_pak_numbers() {}\n", encoding="utf-8"
        )
        (src / "install.rs").write_text(
            "fn f() { let _ = pak_slot::free_slots(a); let _ = pak_slot::occupied(a); }\n",
            encoding="utf-8",
        )
        (src / "sidecar.rs").write_text(
            "fn g() { let _ = pak_slot::occupied(a); }\n",
            encoding="utf-8",
        )
        return src

    def test_clean_repo_passes(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            self._seed_clean_repo(root)
            old_argv = cpo.sys.argv
            try:
                cpo.sys.argv = ["check_pak_occupancy.py", str(root)]
                self.assertEqual(cpo.main(), 0)
            finally:
                cpo.sys.argv = old_argv

    def test_used_pak_numbers_fails(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            src = self._seed_clean_repo(root)
            (src / "addons.rs").write_text(
                "fn bad() { let _ = used_pak_numbers(x); }\n", encoding="utf-8"
            )
            old_argv = cpo.sys.argv
            try:
                cpo.sys.argv = ["check_pak_occupancy.py", str(root)]
                self.assertEqual(cpo.main(), 1)
            finally:
                cpo.sys.argv = old_argv

    def test_file_pak_numbers_outside_pak_slot_fails(self) -> None:
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            src = self._seed_clean_repo(root)
            (src / "other.rs").write_text(
                "fn bad() { let _ = file_pak_numbers(x); }\n", encoding="utf-8"
            )
            old_argv = cpo.sys.argv
            try:
                cpo.sys.argv = ["check_pak_occupancy.py", str(root)]
                self.assertEqual(cpo.main(), 1)
            finally:
                cpo.sys.argv = old_argv


if __name__ == "__main__":
    unittest.main()
