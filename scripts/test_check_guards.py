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


if __name__ == "__main__":
    unittest.main()
