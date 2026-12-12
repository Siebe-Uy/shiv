"""Unit tests for scripts/check_guards.py."""

from __future__ import annotations

import unittest

import check_guards as cg


class CheckGuardsTests(unittest.TestCase):
    def test_catches_blocking_io_on_event_loop_but_allows_spawn_worker(self) -> None:
        bad = "fn on_click() { let _ = fs::read_to_string(\"a\"); }\n"
        hits = cg.check_source_guards("src/test.rs", bad)
        self.assertEqual(len(hits), 1)
        self.assertIn("file read or write on the event loop", hits[0])

        ok = "fn on_click() { spawn_worker(|| { let _ = fs::read_to_string(\"a\"); }); }\n"
        self.assertEqual(cg.check_source_guards("src/test.rs", ok), [])

        bad_prof = (
            "fn on_click() {\n"
            "    let _ = profiles::sync_active(&p);\n"
            "    let _ = profiles::export_interchange_profile(&p, \"a\", &d, None, vec![], vec![], &|_| None);\n"
            "    let _ = modprofile::read_file(&f);\n"
            "}\n"
        )
        self.assertEqual(len(cg.check_source_guards("src/test.rs", bad_prof)), 3)

        ok_prof = (
            "fn on_click() { spawn_worker(|| {\n"
            "    let _ = profiles::sync_active(&p);\n"
            "    let _ = profiles::export_portable_selected(&p, \"a\", &|_| None, None, false, false);\n"
            "    let _ = profiles::commit_imported_profile(&p, &d, \"n\", None, &[], None);\n"
            "    let _ = profiles::discard_staged(&p, &d);\n"
            "    let _ = profiles::export_interchange_profile(&p, \"a\", &d, None, vec![], vec![], &|_| None);\n"
            "    let _ = modprofile::read_file(&f);\n"
            "}); }\n"
        )
        self.assertEqual(cg.check_source_guards("src/test.rs", ok_prof), [])

    def test_catches_blocking_io_inside_update_callback(self) -> None:
        bad = """
        fn on_click() {
            spawn_worker(|| {
                handle.update(|_| {
                    let _ = fs::read_to_string("a");
                });
            });
        }
        """
        hits = cg.check_source_guards("src/test.rs", bad)
        self.assertEqual(len(hits), 1)

    def test_catches_thread_local_in_worker(self) -> None:
        bad = """
        /// Worker body
        fn bg() {
            MY_CELL.with(|c| c.get());
        }
        """
        hits = cg.check_source_guards("src/test.rs", bad)
        self.assertEqual(len(hits), 1)
        self.assertIn("thread_local!", hits[0])

    def test_catches_sleep_poll_under_lock_without_condvar(self) -> None:
        bad = """
        /// Worker body
        fn bg(m: &Mutex<bool>) {
            loop {
                if *m.lock().unwrap() { break; }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        """
        hits = cg.check_source_guards("src/test.rs", bad)
        self.assertEqual(len(hits), 1)
        self.assertIn("Condvar", hits[0])

    def test_catches_hardcoded_ui_strings_and_allows_brand_or_i18n(self) -> None:
        bad = 'fn view(n: usize) { Button::new("Click me"); text(format!("Found {n} items")); }\n'
        hits = cg.hardcoded_ui_strings("src/view.rs", bad)
        self.assertEqual(len(hits), 2)

        ok = 'fn view(deg: u32) { Button::new(i18n::cancel()); text("SHIV"); text(format!("{deg}\\u{00b0} FOV")); }\n'
        self.assertEqual(cg.hardcoded_ui_strings("src/view.rs", ok), [])

    def test_catches_private_strings_and_allows_generic_placeholders(self) -> None:
        bad = (
            'let p = "/home/alex/Deadlock";\n'
            'let host = "box.my-tailnet.ts.net";\n'
            'let ip = "100.80.12.34";\n'
        )
        hits = cg.private_strings_in_text("src/demo.rs", bad)
        self.assertEqual(len(hits), 3)

        ok = (
            'let p = "/home/player/Deadlock";\n'
            'let host = "host.example.ts.net";\n'
            'let cidr = "100.64.0.0/10";\n'
        )
        self.assertEqual(cg.private_strings_in_text("src/demo.rs", ok), [])

    def test_rune_rev_pin_and_file_sizes_pass_on_workspace(self) -> None:
        self.assertEqual(cg.check_rune_rev_pin(cg.ROOT), [])
        self.assertEqual(cg.check_file_sizes(cg.ROOT), [])
        self.assertEqual(cg.check_ui_and_rust_hygiene(cg.ROOT), [])
        self.assertEqual(cg.check_folder_shapes(cg.ROOT), [])

    def test_catches_adhoc_dialog_size_backdrop_blur_and_lock_in_header(self) -> None:
        bad_dlg = 'fn dlg() { el().role("dialog").w(520.0); }\n'
        self.assertEqual(len(cg.dialog_size_in_text("crates/shiv-rune/src/x.rs", bad_dlg)), 1)
        ok_dlg = 'fn dlg() { modal_backdrop("d", DialogSize::Normal, p, card, None); }\n'
        self.assertEqual(cg.dialog_size_in_text("crates/shiv-rune/src/x.rs", ok_dlg), [])

        bad_blur = "fn card() { el().backdrop_blur(12.0); }\n"
        self.assertEqual(len(cg.backdrop_blur_in_text("crates/shiv-rune/src/shell.rs", bad_blur)), 1)
        self.assertEqual(cg.backdrop_blur_in_text("crates/shiv-rune/src/ui_kit.rs", bad_blur), [])

        bad_lock = "fn f() { if let Ok(g) = m.lock() { use_g(g); } }\n"
        self.assertEqual(len(cg.lock_in_header_in_text("crates/shiv-core/src/x.rs", bad_lock)), 1)
        bad_write = "fn f(s: &mut String) { let _ = write!(s, \"x\"); }\n"
        self.assertEqual(len(cg.lock_in_header_in_text("crates/shiv-core/src/x.rs", bad_write)), 1)
        ok_read = "fn f() { match reader.read(&mut buf) { Ok(n) => n, Err(e) => 0 }; }\n"
        self.assertEqual(cg.lock_in_header_in_text("crates/shiv-core/src/x.rs", ok_read), [])


if __name__ == "__main__":
    unittest.main()
