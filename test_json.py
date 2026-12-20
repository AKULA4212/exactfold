"""Pointer paths are exact addresses into the original saved JSON document."""

import json
import os
import subprocess
import sys
import tempfile
import unittest

import exactfold as ef
from _exactfold_formats import json_rows, pointer_value
from test_budget import bounded


class JsonNavigation(unittest.TestCase):
    def test_tokens_are_decoded_once(self):
        s = r'{"a/b":{"~1":[-0.00e+3,"☃",0.00000]},"":{"~":true},"01":9}'
        self.assertEqual(pointer_value(s, "/a~1b/~01/0"), "-0.00e+3\n")
        self.assertEqual(pointer_value(s, "/a~1b/~01/1"), '"☃"\n')
        self.assertEqual(pointer_value(s, "//~0"), "true\n")
        self.assertEqual(pointer_value(s, "/01"), "9\n")
        self.assertEqual(pointer_value(s, ""), s + "\n")
        for pointer in (
            "a",
            "/",
            "/a~1b/~01/01",
            "/a~1b/~01/-",
            "/a~1b/~01/-1",
            "/a~1b/~01/3",
            "/bad~",
            "/~3",
            "#/01",
            "/a~1b/~01/0/0",
        ):
            if pointer == "/":
                self.assertEqual(pointer_value(s, pointer), '{"~":true}\n')
            else:
                with self.assertRaises(ValueError):
                    pointer_value(s, pointer)

    def test_reject_ambiguous_documents(self):
        for s in ('{"x":0,"x":1}', '{"x":NaN}', r'{"x":"\ud800"}', "not JSON"):
            with self.assertRaisesRegex(ValueError, "UTF-8 JSON"):
                pointer_value(s, "/x")
            self.assertIsNone(json_rows(s))

    def test_all_labels_address_real_values(self):
        arr = [{"n": i} for i in range(10)]
        obj = {"message": "ok", "a/b": {"~": arr, "n": 10}, "": 42}
        s = json.dumps(obj)
        rows = json_rows(s)
        self.assertEqual(len(rows), len(arr) + 3)
        for label, item in rows:
            self.assertEqual(pointer_value(s, label).strip(), item)
        self.assertIn(("/a~1b/~0/5", '{"n":5}'), rows)
        for key in ("bad|key", "n\nk", "x" * 50):
            self.assertIsNone(json_rows(json.dumps({key: arr})))

    def test_mid_list_failure_and_metadata(self):
        items = [{"id": i, "error": None, "failed": False} for i in range(1500)]
        items[713]["error"] = "disk full"
        s = json.dumps({"results": items, "warning": "low capacity"})
        for value in (s, json.dumps(json.loads(s), indent=2)):
            out = bounded(value, 160)
            self.assertIn("JSON --pointer", out)
            self.assertIn("/results/713|", out)
            self.assertIn("disk full", out)
            self.assertIn('/warning|"low capacity"', out)
            self.assertIn("alerts 2/2", out)
            view = bounded(value, 95, q=["disk full"])
            self.assertIn("disk full", view)
            self.assertNotIn("--pointer", view)

    def test_expensive_pointer_never_displaces_the_only_error(self):
        obj = {
            "🐈" * 21: [{"name": "ok"}, {"name": "FATAL " + "☺️ " * 300}, {"name": "ok"}]
        }
        s = json.dumps(obj, ensure_ascii=False)
        for limit in (80, 85, 100):
            out = bounded(s, limit)
            self.assertIn("FATAL", out)
            self.assertNotIn("preview 0/", out)

    def test_subprocess_readback_and_invalid_combinations(self):
        s = json.dumps([{"i": i, "cost": i * 3} for i in range(250)], indent=1).encode()
        with tempfile.TemporaryDirectory() as d:

            def cli(*args, raw=b"", rc=0):
                result = subprocess.run(
                    [sys.executable, ef.__file__, *args],
                    input=raw,
                    check=False,
                    capture_output=True,
                    env={**os.environ, "XDG_RUNTIME_DIR": d},
                    timeout=15,
                )
                self.assertEqual(result.returncode, rc, result.stderr[:200])
                return result.stdout

            ref = ef.digest(s)
            output = cli("--pointer", "/52/cost", raw=s)
            self.assertIn(ref.encode(), output)
            self.assertTrue(output.endswith(b"156\n"))
            self.assertEqual(
                cli("get", ref, "--pointer", "/249"), b'{"i":249,"cost":747}\n'
            )
            self.assertEqual(cli("get", ref), s)
            self.assertLessEqual(
                ef.count(cli("get", ref, "--pointer", "", "-b", "80").decode()), 80
            )
            for args in (
                ["stats", "--pointer", ""],
                ["get", ref, "1:2", "--pointer", "/1"],
                ["--pointer", "/-1"],
                ["--pointer", "/1", "-q", "total"],
            ):
                self.assertEqual(cli(*args, rc=2, raw=s), b"")
            self.assertEqual(
                json.loads(cli("stats", "--json"))["totals"]["ordinary_filter_delta"], 0
            )


if __name__ == "__main__":
    unittest.main()
