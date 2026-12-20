"""Contract tests for the explicit preview mode and fixed-reference comparisons."""

import os
import random
import re
import subprocess
import sys
import tempfile
import unittest

import exactfold as ef
from _exactfold_budget import MIN_BUDGET, preview


def bounded(s, limit, **options):
    ref = ef.digest(s.encode())
    result = preview(s, ref, limit, ef.count, ef.CRITICAL, **options)
    if ef.count(result) > limit or "exactfold get " + ref not in result:
        raise AssertionError("invalid bounded result")
    return result


class Budgets(unittest.TestCase):
    def test_middle_error_beats_repeated_warnings(self):
        rows = [f"WARNING worker {i} sleeping\n" for i in range(1200)]
        rows[550] = "FATAL service could not start\n"
        rows[789] = "Traceback from a call\n"
        for n in (80, 100, 300, 450):
            text = bounded("".join(rows), n)
            self.assertIn("551|FATAL service could not start", text)
            self.assertIn("790|Traceback", text)
            self.assertIn("/1200", text)
            self.assertIn("alerts", text)

    def test_hit_and_context_only(self):
        s = "must stay outside\nWARNING unrelated\nmatch\nmore\nmatch\nlast\n"
        out = bounded(s, 120, q=["match"], c=0)
        self.assertIn("alerts 0/1", out)
        self.assertIn("hits 2/2", out)
        self.assertNotIn("unrelated", out)
        self.assertNotIn("more", out)
        extended = bounded(s, 200, q=["mAtCh"], c=1)
        self.assertNotIn("must stay outside", extended)
        self.assertEqual(extended.count("4|more"), 1)
        self.assertIn("alerts 1/1", extended)

    def test_long_line_center_and_casefold(self):
        s = "Straße " * 800 + "ЖЁЛТЫЙ" + " emoji🦋" * 1000
        out = bounded(s, 90, q=["жёлтый"])
        self.assertIn("ЖЁЛТЫЙ", out)
        self.assertIn("clipped 1", out)
        self.assertIn("hits 1/1", out)
        self.assertNotIn("\ufffd", out)

    def test_no_false_hit_if_long_literal_is_clipped(self):
        s = "a long phrase " * 300
        view = bounded(s, 80, q=[s])
        self.assertIn("hits 0/1", view)
        self.assertIn("clipped 1", view)

    def test_changed_lines_use_original_coordinates(self):
        rows = [f"value {i}\n" for i in range(600)]
        before = "".join(rows)
        rows.pop(100)
        rows[534] = "FATAL new status\n"
        changed = bounded("".join(rows), 125, old=(ef.digest(before.encode()), before))
        self.assertIn("changes -" + ef.digest(before.encode()), changed)
        self.assertIn("-101|value 100", changed)
        self.assertIn("-536|value 535", changed)
        self.assertIn("+535|FATAL", changed)

    def test_budget_random(self):
        rng = random.Random(3100)
        choices = [
            "WARN aviso",
            "ERROR: файл отсутствует",
            "👩‍🔬",
            "测量",
            "UserWarning",
            "ok",
            "  ",
            "trigger",
            "",
            "ß",
            "<|endoftext|>",
        ]
        for _ in range(160):
            rows = [
                f"{i}:" + rng.choice(choices) * rng.randrange(1, 12)
                for i in range(rng.randrange(1, 100))
            ]
            budget = rng.randrange(MIN_BUDGET, 550)
            q = rng.choice([(), ("trigger",), ("测量", "aviso"), ("SS",)])
            text = bounded("\n".join(rows), budget, q=q, c=rng.randrange(0, 5))
            ids = []
            for row in text.split("\n")[1:]:
                if not row:
                    continue
                index, _, body = row.partition("|")
                ids.append(int(index))
                if "…" not in body:
                    self.assertEqual(rows[int(index) - 1], body)
            self.assertEqual(ids, sorted(set(ids)))

    def test_single_unusual_value_and_preceding_explanation(self):
        rows = [f"queue {i} delay={2 + i % 8}ms online\n" for i in range(1600)]
        rows[176] = "queue 176 delay=55213ms online\n"
        rows[1154] = "cache file is read-only\n"
        rows[1155] = "FATAL cannot persist state\n"
        for i in range(9, 1100, 10):
            rows[i] = f"WARNING retry {i}\n"
        s = "".join(rows)
        out = bounded(s, 150)
        for expected in [rows[176], rows[1154], rows[1155]]:
            self.assertIn(expected, out)
        ordinary = next(row.strip() for row in rows if row.strip() not in out)
        self.assertIn(ordinary, bounded(s, 100, q=[ordinary], c=0))

    def test_long_line_chooses_stronger_alert(self):
        s = "warning: checking " + "work in progress " * 300 + " FATAL database offline"
        self.assertIn("FATAL database offline", bounded(s, 90))

    def test_too_small(self):
        with self.assertRaises(ValueError):
            bounded("hi", MIN_BUDGET - 1)


class Commands(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.env = {
            **os.environ,
            "XDG_RUNTIME_DIR": directory.name,
            "CODEX_THREAD_ID": "test-budget",
        }

    def call(self, *args, raw=b"", rc=0):
        proc = subprocess.run(
            [sys.executable, ef.__file__, *args],
            input=raw,
            capture_output=True,
            env=self.env,
            check=False,
            timeout=20,
        )
        self.assertEqual(rc, proc.returncode, proc.stderr[:200])
        if rc:
            self.assertEqual(proc.stdout, b"")
        return proc.stdout

    def test_get_original_range_and_caps(self):
        data = "".join(
            f"{chr(65 + i % 26)} result value {i} at {i + 1}\r\n" for i in range(1000)
        ).encode()
        ref = ef.digest(data)
        out = self.call("-b", "130", raw=data)
        self.assertIn(b"preview", out)
        self.assertLessEqual(ef.count(out.decode()), 130)
        self.assertEqual(self.call("get", ref), data)
        view = self.call("get", ref, "505:720", "-b", "125").decode()
        self.assertLessEqual(ef.count(view), 125)
        self.assertIn("505|", view)
        for i in re.findall(r"(?m)^(\d+)\|", view):
            self.assertTrue(505 <= int(i) <= 720)
        self.call("-b", "1", raw=data, rc=2)

    def test_fixed_comparison_does_not_change_watch(self):
        before = b"".join(f"row {i} status normal\n".encode() for i in range(500))
        after = before.replace(b"row 201 status normal", b"row 201 status ERROR")
        ref = ef.digest(before)
        self.call("--baseline", "daily", raw=before)
        v = self.call("--against", ref, raw=after)
        self.assertIn(b"+row 201 status ERROR", v)
        v2 = self.call("-k", "daily", raw=after)
        self.assertEqual(v2, v)
        self.assertIn(b"unchanged", self.call("-k", "daily", raw=after))
        drastic = self.call(
            "--against",
            ref,
            "--budget",
            "120",
            raw=after.replace(b"normal", b"healthy"),
        )
        self.assertLessEqual(ef.count(drastic.decode()), 120)
        self.assertIn(b"+202|row 201 status ERROR", drastic)
        self.assertIn(ref.encode(), drastic)
        self.call("--against", "0" * 16, raw=after, rc=2)

    def test_outline_symbol_and_search_stay_bounded(self):
        source = b"".join(
            f"def foo_{i}():\n    return {i}\n".encode() for i in range(80)
        )
        source += (
            b"def test_func():\n"
            + b"    pass\n" * 120
            + b"    raise ValueError('end')\n"
        )
        for args in (["--outline"], ["-s", "test_func"], ["-q", "return"]):
            result = self.call("-b", "90", *args, raw=source).decode()
            self.assertLessEqual(ef.count(result), 90)
            self.assertIn("preview", result)
            if args[0] == "-s":
                self.assertIn("ValueError", result)
                self.assertNotIn("foo_", result)


if __name__ == "__main__":
    unittest.main()
