"""Regression cases for evidence near line interiors and process results."""

import json
import os
import random
import subprocess
import sys
import tempfile
import unittest

import exactfold as ef
from _exactfold_diff import change_view
from test_budget import bounded


def pair(before, after, cap):
    return bounded(after, cap, old=(ef.digest(before.encode()), before))


class PairFocus(unittest.TestCase):
    def test_middle_of_minified_json(self):
        before = json.dumps(
            {
                "items": [
                    {"id": i, "code": "old-flag" if i == 675 else "ok"}
                    for i in range(1200)
                ]
            },
            separators=(",", ":"),
        )
        after = before.replace("old-flag", "new-flag")
        for cap in (80, 120, 400):
            view = pair(before, after, cap)
            self.assertIn("clipped 2", view)
            self.assertIn("old-flag", view.splitlines()[1])
            self.assertIn("new-flag", view.splitlines()[2])
            self.assertIn("2/2", view)

    def test_random_pairs_with_unicode(self):
        rng = random.Random(6031)
        alphabet = ["∂÷½", "🪵", "on ", "中文", "Ёж", ":", "42-"]
        for _ in range(100):
            prefix = rng.choice(alphabet) * rng.randrange(100, 750) + " "
            suffix = " " + rng.choice(alphabet) * rng.randrange(100, 750)
            before = prefix + "OLD" + suffix + "\r\n"
            after = prefix + "NEW" + suffix + "\r\n"
            view = pair(before, after, rng.randrange(80, 220))
            self.assertIn("-1|", view)
            self.assertIn("+1|", view)
            self.assertIn("OLD", view)
            self.assertIn("NEW", view)

    def test_one_side_is_shorter_and_tail_is_relevant(self):
        part = "1234567890 x " * 4000
        for before, after in [(part + "A", part), (part, part + "B")]:
            view = pair(before, after, 120)
            self.assertIn("2/2", view)
            self.assertIn(" x A" if len(before) > len(after) else " x B", view)

    def test_mark_line_terminator_changes(self):
        part = "λ » " * 800
        for before, after, ending in [("\n", "\r\n", "CRLF"), ("\n", "", "no LF")]:
            out = pair(part + before, part + after, 100)
            self.assertIn("-1 [LF]|", out)
            self.assertIn(f"+1 [{ending}]|", out)

    def test_correspondence_stops_at_unequal_gaps(self):
        old = "keep\nremove\nsame\nbefore\nend\n"
        new = "keep\nsame\nafter\nend\nadd\n"
        rows, mates = change_view(old, new)
        self.assertEqual([x[0] for x in rows], ["-2", "-4", "+3", "+5"])
        self.assertEqual(mates, {1: 2, 2: 1})
        self.assertEqual(change_view("one\n", "a\nb\n")[1], {})

    def test_cli_watch_preserves_both_originals(self):
        s = ("value " * 4000 + "OLD" + " and more" * 1000 + "\r\n").encode()
        t = s.replace(b"OLD", b"NEW")
        with tempfile.TemporaryDirectory() as d:

            def cli(*args, body=b""):
                p = subprocess.run(
                    [sys.executable, ef.__file__, *args],
                    check=True,
                    input=body,
                    capture_output=True,
                    timeout=10,
                    env={**os.environ, "XDG_RUNTIME_DIR": d},
                )
                return p.stdout

            cli("--baseline", "pair", body=s)
            ref = ef.digest(s)
            for args in (["--against", ref], ["-k", "pair"]):
                v = cli(*args, "-b", "90", body=t)
                self.assertIn(b"OLD", v)
                self.assertIn(b"NEW", v)
                self.assertLessEqual(ef.count(v.decode()), 90)
            self.assertIn(b"unchanged", cli("-k", "pair", "-b", "80", body=t))
            self.assertEqual(cli("get", ref), s)
            self.assertEqual(cli("get", ef.digest(t)), t)


class TerminalResults(unittest.TestCase):
    noisy = "".join(f"task {n} stage {n % 17} completed\n" for n in range(800))

    def test_successful_unittest_with_misleading_method_names(self):
        rows = "".join(
            f"test_{i}_error (fake.Group.test_{i}_error) ... ok\n" for i in range(150)
        )
        rows += "test_worker_error (fake.Group.test_worker_error) ... ok\n"
        log = rows + "-" * 70 + "\nRan 151 tests in 0.123s\n\nOK\n"
        view = bounded(log, 80)
        self.assertIn("Ran 151 tests in 0.123s", view)
        self.assertIn("|OK\n", view)
        self.assertNotIn("alerts", view)

    def test_failed_unittest_keeps_genuine_cause(self):
        log = self.noisy + (
            "FAIL: test_it (module.Case.test_it)\n"
            "Traceback (most recent call last):\n"
            "AssertionError: got 10 expected 5\n"
            "Ran 13 tests in 0.333s\n\nFAILED (failures=1)\n"
        )
        out = bounded(log, 180)
        for marker in (
            "AssertionError: got 10 expected 5",
            "Ran 13 tests",
            "FAILED (failures=1)",
        ):
            self.assertIn(marker, out)

    def test_repeated_full_log_still_contains_the_verdict(self):
        rows = "".join(
            f"test_{chr(97 + i % 26)}_{i} (suite.Group) ... ok\n" for i in range(90)
        )
        log = rows + "-" * 70 + "\nRan 90 tests in 0.123s\n\nOK\n"
        ref = ef.digest(log.encode())
        ids = ef.visible_fingerprints(log, "raw", log, b"")
        mode, view, _, _ = ef.render(log, ref, previous=[ids])
        self.assertEqual(mode, "repeat")
        self.assertIn("Ran 90 tests in 0.123s", view)
        self.assertIn("OK\n", view)

    def test_assertion_beats_a_long_path(self):
        s = self.noisy + (
            "test_login (example.Case.test_login) ... FAIL\n\n" + "=" * 70 + "\n"
            "FAIL: test_login (example.Case.test_login)\n" + "-" * 70 + "\n"
            "Traceback (most recent call last):\n"
            '  File "' + "folder/" * 140 + 'module.py", line 25, in test_login\n'
            '    self.assertEqual("red", "green", "status mismatch")\n'
            "AssertionError: 'red' != 'green'\n"
            "- red\n+ green\n" + "-" * 70 + "\n"
            "Ran 241 tests in 0.012s\n\nFAILED (failures=1)\n"
        )
        out = bounded(s, 200)
        for marker in [
            "status mismatch",
            "AssertionError",
            "Ran 241",
            "FAILED (failures=1)",
        ]:
            self.assertIn(marker, out)

    def test_summary_before_other_tail_noise(self):
        for summary in (
            "====================== 201 passed in 1.25s ======================",
            "1 failed, 12 passed, 1 skipped in 4.33s",
            "test result: ok. 21 passed; 0 failed; 1 ignored; finished in 0.03s",
            "Test Suites: 4 passed, 4 total",
            "Tests: 50 passed, 50 total",
            "Tests run: 102, Failures: 0, Errors: 0, Skipped: 0",
            "Test Files  14 passed (14)",
            "Tests  139 passed (139)",
            "Found 0 errors in 3 files.",
            "All checks passed!",
            "Process finished with exit code 0",
            "\x1b[32m42 passed in 0.42s\x1b[0m",
        ):
            with self.subTest(summary=summary):
                normal = self.noisy + summary + "\n" + "writing report\n" * 9
                self.assertIn(summary, bounded(normal, 145))

    def test_zero_query_context_never_imports_a_summary(self):
        s = self.noisy + "Ran 300 tests in 0.13s\n\nOK\n"
        view = bounded(s, 95, q=["stage 1 "], c=0)
        self.assertNotIn("Ran 300", view)
        self.assertNotIn("|OK", view)
        self.assertTrue(all("stage 1 " in row for row in view.splitlines()[1:]))


if __name__ == "__main__":
    unittest.main()
