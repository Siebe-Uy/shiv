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

SHIV_RUNE_CARGO_BUMP = """\
--- a/crates/shiv-rune/Cargo.toml
+++ b/crates/shiv-rune/Cargo.toml
@@ -1,6 +1,6 @@
 [package]
 name = "shiv-rune"
-version = "0.19.0"
+version = "0.20.0"
 edition = "2024"
"""

SHIV_RUNE_LOCK_BUMP = """\
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -4000,7 +4000,7 @@ dependencies = [
 [[package]]
 name = "shiv-rune"
-version = "0.19.0"
+version = "0.20.0"
 dependencies = [
"""


class CiScopeTests(unittest.TestCase):
    def test_leaf_change_pulls_in_its_dependents(self) -> None:
        got = cs.affected_crates(["crates/vpkmanager/src/lib.rs"], DEPS)
        self.assertEqual(got, set(DEPS) - {"shiv-api"})

    def test_top_crate_change_stays_alone(self) -> None:
        got = cs.affected_crates(["crates/shiv-rune/src/main.rs"], DEPS)
        self.assertEqual(got, {"shiv-rune"})

    def test_prose_and_scripts_affect_no_crate(self) -> None:
        self.assertEqual(
            cs.affected_crates(
                [
                    "README.md",
                    "scripts/x.py",
                    ".gitignore",
                    ".github/workflows/docs.yml",
                    ".github/workflows/nix-cache.yml",
                    ".github/workflows/site-check.yml",
                    ".github/PULL_REQUEST_TEMPLATE.md",
                    "release-plz.toml",
                    "justfile",
                    "devenv.nix",
                    "devenv.yaml",
                    "devenv.lock",
                    ".envrc",
                    "site/src/pages/index.astro",
                ],
                DEPS,
            ),
            set(),
        )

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

    def test_app_version_bump_diff_and_release_metadata_only(self) -> None:
        self.assertTrue(cs.is_app_version_bump_diff(SHIV_RUNE_CARGO_BUMP))
        self.assertTrue(cs.is_app_version_bump_diff(SHIV_RUNE_LOCK_BUMP))
        self.assertTrue(cs.is_app_version_bump_diff(""))

        dep_change = SHIV_RUNE_CARGO_BUMP + '+serde = "1.0"\n'
        self.assertFalse(cs.is_app_version_bump_diff(dep_change))

        other_pkg = SHIV_RUNE_LOCK_BUMP.replace('"shiv-rune"', '"serde"')
        self.assertFalse(cs.is_app_version_bump_diff(other_pkg))

        paths = [
            "Cargo.lock",
            "CHANGELOG.md",
            "crates/shiv-rune/Cargo.toml",
            "packaging/flatpak/io.github.baxter_society.shiv.metainfo.xml",
        ]
        self.assertTrue(
            cs.is_release_metadata_only(
                paths, cargo_diff=SHIV_RUNE_CARGO_BUMP, lock_diff=SHIV_RUNE_LOCK_BUMP
            )
        )
        self.assertFalse(
            cs.is_release_metadata_only(
                [*paths, "crates/shiv-rune/src/main.rs"],
                cargo_diff=SHIV_RUNE_CARGO_BUMP,
                lock_diff=SHIV_RUNE_LOCK_BUMP,
            )
        )
        self.assertFalse(
            cs.is_release_metadata_only(
                paths, cargo_diff=dep_change, lock_diff=SHIV_RUNE_LOCK_BUMP
            )
        )

    def test_needs_perf_for_release(self) -> None:
        self.assertFalse(
            cs.needs_perf_for_release(
                [
                    "Cargo.lock",
                    "crates/shiv-rune/Cargo.toml",
                    "crates/shiv-rune/src/main.rs",
                    "packaging/flatpak/io.github.baxter_society.shiv.metainfo.xml",
                ],
                DEPS,
                lock_diff_since_tag=SHIV_RUNE_LOCK_BUMP,
            )
        )
        for paths, lock_diff in [
            (["crates/shiv-core/src/addons.rs"], ""),
            (["crates/shiv-api/src/client.rs"], ""),
            (["crates/vpkmanager/src/lib.rs"], ""),
            (["Cargo.lock"], '-version = "1"\n+version = "2"\n'),
            (None, ""),
        ]:
            self.assertTrue(
                cs.needs_perf_for_release(paths, DEPS, lock_diff_since_tag=lock_diff),
                repr(paths),
            )

    def test_needs_windows_skips_plain_rust_file(self) -> None:
        got = cs.needs_windows(
            ["crates/shiv-rune/src/screens/home.rs"],
            {"shiv-rune"},
            file_contents=lambda _: "pub fn render() {}\n",
            diff_text=lambda _: "+pub fn render() {}\n",
        )
        self.assertFalse(got)

    def test_needs_windows_detects_cfg_windows_and_unix(self) -> None:
        for snippet in ["+#[cfg(windows)]\n fn f() {}", "+#[cfg(unix)]\n fn f() {}"]:
            got = cs.needs_windows(
                ["crates/shiv-core/src/platform.rs"],
                {"shiv-core"},
                file_contents=lambda _: "",
                diff_text=lambda _, s=snippet: s,
            )
            self.assertTrue(got, snippet)

        unrelated_edit = cs.needs_windows(
            ["crates/shiv-rune/src/main.rs"],
            {"shiv-rune"},
            file_contents=lambda _: "#[cfg(windows)]\nfn win_only() {}\nfn theme() {}\n",
            diff_text=lambda _: "+fn theme() {}\n",
        )
        self.assertFalse(unrelated_edit)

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
                "perf_base": "",
            },
        )

    def test_decide_scope_skips_rust_and_windows_on_release_metadata_only(self) -> None:
        paths = [
            "Cargo.lock",
            "CHANGELOG.md",
            "crates/shiv-rune/Cargo.toml",
            "packaging/flatpak/io.github.baxter_society.shiv.metainfo.xml",
        ]
        no_perf = cs.decide_scope(
            event="push",
            usable_base=True,
            paths=paths,
            deps=DEPS,
            version_changed=True,
            pending_release=True,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
            release_metadata_only=True,
            perf_needed_for_release=False,
            latest_tag="v0.20.0",
        )
        self.assertEqual(
            no_perf,
            {
                "full": "false",
                "run_check": "true",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "false",
                "perf_base": "",
            },
        )

        with_perf = cs.decide_scope(
            event="pull_request",
            usable_base=True,
            paths=paths,
            deps=DEPS,
            version_changed=True,
            pending_release=False,
            labels={"perf"},
            file_contents=lambda _: "",
            diff_text=lambda _: "",
            release_metadata_only=True,
            perf_needed_for_release=True,
            latest_tag="v0.20.0",
        )
        self.assertEqual(
            with_perf,
            {
                "full": "false",
                "run_check": "true",
                "run_rust": "false",
                "test_all": "false",
                "test_args": "",
                "run_windows": "false",
                "run_perf": "true",
                "perf_base": "v0.20.0",
            },
        )

        unlabeled_pr = cs.decide_scope(
            event="pull_request",
            usable_base=True,
            paths=paths,
            deps=DEPS,
            version_changed=True,
            pending_release=False,
            labels=set(),
            file_contents=lambda _: "",
            diff_text=lambda _: "",
            release_metadata_only=True,
            perf_needed_for_release=True,
            latest_tag="v0.20.0",
        )
        self.assertEqual(unlabeled_pr["run_perf"], "false")
        self.assertEqual(unlabeled_pr["perf_base"], "")

    def test_decide_scope_runs_full_on_pending_release_code_push(self) -> None:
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
            release_metadata_only=False,
            perf_needed_for_release=True,
            latest_tag="v0.20.0",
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
                "perf_base": "v0.20.0",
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
                "perf_base": "",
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
                "perf_base": "",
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
        self.assertEqual(dispatch["perf_base"], "")

    def test_release_pending_compares_cargo_version_against_tag(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "crates" / "shiv-rune" / "Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text('[package]\nname = "shiv-rune"\nversion = "0.20.0"\n')
            self.assertTrue(cs.release_pending(root, latest_tag="v0.19.0"))
            self.assertFalse(cs.release_pending(root, latest_tag="v0.20.0"))

    def test_format_summary_reports_scoped_and_skipped_jobs(self) -> None:
        summary = cs.format_summary(
            {
                "run_check": "true",
                "run_rust": "true",
                "test_all": "false",
                "test_args": "-p shiv-api -p shiv-app",
                "run_windows": "false",
                "run_perf": "false",
                "perf_base": "",
            },
            event="pull_request",
        )
        self.assertIn("`shiv-api`, `shiv-app`", summary)
        self.assertIn("| run | `shiv-api`, `shiv-app` | skipped | skipped |", summary)


if __name__ == "__main__":
    unittest.main()
