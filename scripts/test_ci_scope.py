import tempfile
import unittest
from pathlib import Path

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

    def test_prose_and_scripts_affect_no_crate(self) -> None:
        self.assertEqual(cs.affected_crates(["README.md", "scripts/x.py"], DEPS), set())

    def test_lockfile_affects_everything(self) -> None:
        self.assertIsNone(cs.affected_crates(["Cargo.lock"], DEPS))

    def test_unknown_paths_fail_open_to_everything(self) -> None:
        for path in [
            ".github/workflows/ci.yml",
            "build.rs",
            ".cargo/config.toml",
            "crates/new-crate/src/lib.rs",
        ]:
            self.assertIsNone(cs.affected_crates([path], DEPS), path)

    def test_version_bump_detected(self) -> None:
        self.assertTrue(cs.version_bumped('-version = "0.1.0"\n+version = "0.2.0"\n'))
        self.assertFalse(cs.version_bumped('-serde = "1"\n+serde = "2"\n'))

    def test_needs_windows_skips_plain_rust_file(self) -> None:
        got = cs.needs_windows(
            ["crates/shiv-rune/src/screens/home.rs"],
            {"shiv-rune"},
            file_contents=lambda _: "pub fn render() {}\n",
            diff_text=lambda _: "+pub fn render() {}\n",
        )
        self.assertFalse(got)

    def test_needs_windows_detects_cfg_windows_and_unix(self) -> None:
        for snippet in ["#[cfg(windows)]\nfn f() {}", "#[cfg(unix)]\nfn f() {}"]:
            got = cs.needs_windows(
                ["crates/shiv-core/src/platform.rs"],
                {"shiv-core"},
                file_contents=lambda _, s=snippet: s,
                diff_text=lambda _: "",
            )
            self.assertTrue(got, snippet)

    def test_needs_windows_detects_diff_removing_cfg_windows(self) -> None:
        got = cs.needs_windows(
            ["crates/shiv-core/src/platform.rs"],
            {"shiv-core"},
            file_contents=lambda _: "fn f() {}",
            diff_text=lambda _: "-#[cfg(windows)]\n fn f() {}",
        )
        self.assertTrue(got)

    def test_needs_windows_detects_sensitive_files_and_manifests(self) -> None:
        for path in [
            "packaging/windows/shiv.iss",
            "crates/shiv-core/tests/alloc_ceilings.rs",
            "crates/shiv-core/src/interchange.rs",
            "crates/shiv-rune/Cargo.toml",
        ]:
            got = cs.needs_windows(
                [path],
                {"shiv-rune"},
                file_contents=lambda _: "",
                diff_text=lambda _: "",
            )
            self.assertTrue(got, path)

    def test_needs_windows_when_affected_is_none(self) -> None:
        got = cs.needs_windows(
            ["Cargo.lock"],
            None,
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertTrue(got)

    def test_decide_scope_skips_duplicate_non_release_push_to_main(self) -> None:
        got = cs.decide_scope(
            event="push",
            usable_base=True,
            paths=["crates/shiv-rune/src/main.rs"],
            deps=DEPS,
            version_changed=False,
            pending_release=False,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertEqual(
            got,
            {
                "full": "false",
                "run_check": "false",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "false",
            },
        )

    def test_decide_scope_runs_full_on_pending_release_push(self) -> None:
        got = cs.decide_scope(
            event="push",
            usable_base=True,
            paths=["crates/shiv-core/src/addons.rs"],
            deps=DEPS,
            version_changed=False,
            pending_release=True,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertEqual(
            got,
            {
                "full": "true",
                "run_check": "true",
                "run_rust": "true",
                "test_all": "true",
                "test_args": "",
                "run_windows": "true",
                "run_perf": "true",
            },
        )

    def test_decide_scope_script_only_pr_skips_rust_windows_and_perf(self) -> None:
        got = cs.decide_scope(
            event="pull_request",
            usable_base=True,
            paths=["scripts/check_dep_budget.py"],
            deps=DEPS,
            version_changed=False,
            pending_release=False,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertEqual(
            got,
            {
                "full": "false",
                "run_check": "true",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "false",
            },
        )

    def test_decide_scope_honors_pr_labels_and_workflow_dispatch(self) -> None:
        pr = cs.decide_scope(
            event="pull_request",
            usable_base=True,
            paths=["crates/shiv-api/src/lib.rs"],
            deps=DEPS,
            version_changed=False,
            pending_release=False,
            labels={"windows", "perf"},
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertEqual(
            pr,
            {
                "full": "false",
                "run_check": "true",
                "run_rust": "true",
                "test_all": "false",
                "test_args": "-p shiv-api -p shiv-app -p shiv-rune",
                "run_windows": "true",
                "run_perf": "true",
            },
        )

        dispatch = cs.decide_scope(
            event="workflow_dispatch",
            usable_base=False,
            paths=[],
            deps=DEPS,
            version_changed=False,
            pending_release=False,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
        )
        self.assertEqual(dispatch["full"], "true")
        self.assertEqual(dispatch["run_windows"], "true")
        self.assertEqual(dispatch["run_perf"], "true")

    def test_release_pending_compares_cargo_version_against_tag(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "crates" / "shiv-rune" / "Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text('[package]\nname = "shiv-rune"\nversion = "0.20.0"\n')
            self.assertTrue(cs.release_pending(root, latest_tag="v0.19.0"))
            self.assertFalse(cs.release_pending(root, latest_tag="v0.20.0"))


if __name__ == "__main__":
    unittest.main()
