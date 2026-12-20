"""Navigation within the same snapshot and private replay counters."""

import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

import exactfold as ef
from replay import replay, samples, timestamp

SOURCE = """import math as m
BASE = 12

def scale(x):
    return x * BASE

class Container:
    def get(self):
        return 2

    @staticmethod
    def add(x):
        return scale(x)+1

    def result(self):
        return m.ceil(self.add(self.get()))

def outer(x):
    def inner():
        return x
    return inner()
"""


class Navigation(unittest.TestCase):
    def test_multiple_names_and_missing(self):
        out = ef.symbols(SOURCE, ["scale", "Container.add", "absent"])
        self.assertIn("@staticmethod", out)
        self.assertIn("return x * BASE", out)
        self.assertIn("Not found: absent", out)
        self.assertNotIn("def get", out)

    def test_nested_selection_has_no_duplicate_body(self):
        body = ef.symbols(SOURCE, ["outer", "outer.inner", "inner"])
        self.assertEqual(body.count("def inner()"), 1)
        self.assertEqual(body.count("return x"), 1)

    def test_hints_for_functions_methods_and_imports(self):
        out = ef.symbols(SOURCE, "Container.result", True)
        for key in ["Container.get", "Container.add", "L1:1 m", "static names only"]:
            self.assertIn(key, out)
        self.assertNotIn("def outer", out)
        self.assertIn("L2:2 BASE", ef.symbols(SOURCE, "scale", True))

    def test_references_are_not_executed(self):
        src = "raise SystemExit(99)\n\ndef answer(): return 42\n"
        self.assertIn("return 42", ef.symbols(src, "answer", True))
        self.assertIn("No matching", ef.symbols(src, "does_not_exist"))

    def test_python_line_boundaries(self):
        src = 'value = "A\u2028B"\r\n\r\ndef here():\r\n    return 32\r\n'
        part = ef.symbols(src, "here")
        self.assertIn("3-4 here", part)
        self.assertIn("    return 32\r\n", part)
        with self.assertRaises(ef.Problem):
            ef.symbols("def here():\r    return 3\r", "here")

    def test_recall_after_file_change(self):
        with tempfile.TemporaryDirectory() as d:
            env = {**os.environ, "XDG_RUNTIME_DIR": d, "CODEX_THREAD_ID": "navigation"}

            def call(*args):
                return subprocess.run(
                    [sys.executable, ef.__file__, *args],
                    capture_output=True,
                    env=env,
                    check=True,
                    timeout=20,
                ).stdout.decode()

            p = Path(d) / "app.py"
            p.write_text(SOURCE, encoding="utf-8")
            ref = ef.digest(p.read_bytes())
            self.assertIn(ref, call("--outline", str(p)))
            p.write_text("def changed(): pass", encoding="utf-8")
            v = call("get", ref, "-s", "scale", "-s", "Container.result", "--related")
            self.assertIn("m.ceil", v)
            self.assertIn("BASE", v)
            self.assertNotIn("changed", v)
            self.assertIn("outer.inner", call("get", ref, "--outline"))
            self.assertEqual(call("get", ref), SOURCE)


class Replay(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        self.path = Path(d.name) / "test.jsonl"

    def write(self, items):
        with self.path.open("w", encoding="utf-8") as f:
            for n, item in enumerate(items):
                data = {
                    "timestamp": f"2026-01-05T00:00:{n:02d}Z",
                    "type": "response_item",
                    "payload": {"type": "custom_tool_call_output", "output": item},
                }
                if item is None:
                    data["type"] = "compacted"
                print(json.dumps(data), file=f)

    def test_time_bounds_and_non_text(self):
        self.write(
            [
                "earlier",
                [
                    {"type": "input_image", "image_url": "unavailable"},
                    {"type": "input_text", "text": "signal"},
                    None,
                ],
                "later",
            ]
        )
        start = timestamp("2026-01-05T00:00:01Z")
        self.assertEqual(
            list(samples(self.path, until=start + 1, since=start)), [(start, "signal")]
        )
        self.assertEqual(timestamp("2026-01-05T03:00:01+03:00"), start)
        with self.assertRaises(ValueError):
            timestamp("2026-01-05T00:00:00")

    def test_replay_never_prints_payload(self):
        self.write(["DO_NOT_ECHO\n" * 120, "a" + "pi_key=dummy", "hello"])
        stream = io.StringIO()
        with redirect_stdout(stream):
            r = replay([self.path], min_tokens=10)
        self.assertEqual(stream.getvalue(), "")
        self.assertNotIn("DO_NOT_ECHO", json.dumps(r))
        self.assertEqual(r["total"]["calls"], 1)
        self.assertEqual(r["excluded"]["calls"], 1)
        self.assertEqual(r["bypassed"]["calls"], 1)
        self.assertEqual(
            r["sensitivity"]["extra_if_all_restored"], r["total"]["source"]
        )

    def test_reset_on_compaction(self):
        text = "".join(
            f"{chr(65 + i % 26)} result {i} on station {i * 7}\n" for i in range(80)
        )
        self.write([text, text, None, text])
        r = replay([self.path])
        self.assertEqual(r["repeat"]["calls"], 1)
        self.assertEqual(r["raw"]["calls"], 2)
        direct = replay([self.path], independent=True)
        self.assertEqual(direct["raw"]["calls"], 3)

    def test_budget_and_sensitivity(self):
        text = "".join(f"{chr(65 + i % 26)} request {i}\n" for i in range(180))
        self.write([text] * 12)
        r = replay([self.path], budget=140, independent=True)
        cost = r["sensitivity"]
        self.assertEqual(r["preview"]["calls"], 12)
        self.assertEqual(cost["ordinary_savings_before_preview"], 0)
        self.assertLessEqual(r["total"]["shown"], 140 * 12)
        self.assertLessEqual(cost["min_net_one_in_ten"], cost["mean_net_one_in_ten"])
        self.assertLessEqual(cost["mean_net_one_in_ten"], cost["max_net_one_in_ten"])

    def test_invalid_records_and_empty_input(self):
        self.path.write_bytes(b'{"type":"tool_call_output"\n[]\nnull\n')
        self.assertEqual(replay([self.path])["total"]["calls"], 0)
        with self.assertRaises(ValueError):
            replay([self.path], since=100, until=99)
        with self.assertRaises(ValueError):
            replay([self.path], budget=0)


if __name__ == "__main__":
    unittest.main()
