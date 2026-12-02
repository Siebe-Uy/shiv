import unittest

import ci_scope as cs

DEPS = {
    "shiv-rune": {"shiv-app", "shiv-core", "shiv-api", "shiv-repair"},
    "shiv-app": {"shiv-core", "shiv-api"},
    "shiv-core": {"vpkmanager"},
    "shiv-api": set(),
    "shiv-repair": {"vpkmanager"},
    "vpkmanager": set(),
}


class CiScopeTests(unittest.TestCase):
    def test_leaf_change_pulls_in_its_dependents(self) -> None:
        got = cs.affected_crates(["crates/vpkmanager/src/lib.rs"], DEPS)
        self.assertEqual(got, set(DEPS) - {"shiv-api"})

    def test_top_crate_change_stays_alone(self) -> None:
        got = cs.affected_crates(["crates/shiv-rune/src/main.rs"], DEPS)
        self.assertEqual(got, {"shiv-rune"})

    def test_legacy_frontend_changes_do_not_trigger_root_workspace(self) -> None:
        self.assertEqual(cs.affected_crates(["frontends/slint/src/main.rs"], DEPS), set())

    def test_prose_and_scripts_affect_no_crate(self) -> None:
        self.assertEqual(cs.affected_crates(["README.md", "scripts/x.py"], DEPS), set())

    def test_lockfile_affects_everything(self) -> None:
        self.assertIsNone(cs.affected_crates(["Cargo.lock"], DEPS))

    def test_unknown_paths_fail_open_to_everything(self) -> None:
        for path in [".github/workflows/ci.yml", "build.rs", ".cargo/config.toml", "crates/new-crate/src/lib.rs"]:
            self.assertIsNone(cs.affected_crates([path], DEPS), path)

    def test_version_bump_detected(self) -> None:
        self.assertTrue(cs.version_bumped('-version = "0.1.0"\n+version = "0.2.0"\n'))
        self.assertFalse(cs.version_bumped('-serde = "1"\n+serde = "2"\n'))


if __name__ == "__main__":
    unittest.main()
