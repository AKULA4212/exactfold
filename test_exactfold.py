"""Offline unit and process tests. All inputs are generated."""

import contextlib
import json
import os
import random
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import exactfold as ef


def data(n=60):
    return "".join(
        f"row {i}: station {i * 13}, scheduled item {i * 7}\n" for i in range(n)
    )


class Views(unittest.TestCase):
    def test_roundtrip(self):
        for s in ["обычный текст\r\n" * 100, data(), "b\n" * 200 + "end", ""]:
            with (
                tempfile.TemporaryDirectory() as d,
                patch.dict(os.environ, XDG_RUNTIME_DIR=d),
                contextlib.closing(ef.connect()) as db,
            ):
                raw = s.encode()
                ef.save(db, "ns", ef.digest(raw), raw)
                self.assertEqual(raw, ef.fetch(db, "ns", ef.digest(raw)))
                with self.assertRaises(ef.Problem):
                    ef.fetch(db, "another", ef.digest(raw))

    def test_runs(self):
        s = "ok\n" * 70 + "ERROR only failure\n" + "ok\n" * 60
        mode, v, a, b = ef.render(s, ef.digest(s.encode()))
        self.assertEqual(mode, "runs")
        self.assertIn("×70", v)
        self.assertIn("×60", v)
        self.assertIn("ERROR only failure", v)
        self.assertLess(b, a)

    def test_json(self):
        s = '[{"id":12345678901234567890,"v":-0.00},{"id":1,"v":1e-8},{"id":2,"v":"Привет"}]'
        v = ef.json_view(s)
        self.assertIn("12345678901234567890", v)
        self.assertIn("1e-8", v)
        self.assertIn("-0.00", v)
        keys, *rows = v.splitlines()
        self.assertEqual(
            json.loads(s),
            [dict(zip(json.loads(keys[8:]), json.loads(x))) for x in rows],
        )

    def test_reject_ambiguous_json(self):
        self.assertIsNone(ef.json_view('{"a":0,"a":1}'))
        self.assertIsNone(ef.json_view('{"a":NaN}'))
        self.assertIsNone(ef.json_view('{"key":"\\udc00"}'))
        self.assertEqual('{"b":2,"a":1}\n', ef.json_view('{"b": 2, "a":1}'))

    def test_select_context(self):
        self.assertIn("0 literal", ef.select(data(), ["Zzz"], 1))
        v = ef.select("а\nб\nв\nг\nд\n", ["Б", "в"], 1)
        self.assertEqual(v.count("2|б"), 1)
        self.assertIn("4|г", v)
        self.assertIn("1 lines omitted", v)

    def test_ast(self):
        s = "class A:\n    @classmethod\n    async def ф(cls):\n        return 42\nclass B:\n    def ф(self): return 43\n"
        part = ef.symbols(s, "A.ф")
        self.assertIn("@classmethod", part)
        self.assertIn("return 42", part)
        self.assertNotIn("43", part)
        self.assertIn("B.ф", ef.symbols(s, None))
        self.assertIn("43", ef.symbols(s, "ф"))
        with self.assertRaises(ef.Problem):
            ef.symbols("def ???", "foo")

    def test_never_grow_automatic(self):
        rng = random.Random(310)
        for _ in range(120):
            rows = [
                f"event {rng.randrange(10**5)}\n" for _ in range(rng.randrange(1, 70))
            ]
            s = "".join(rows * rng.randrange(1, 5))
            mode, v, a, b = ef.render(s, ef.digest(s.encode()))
            self.assertLessEqual(b, a)
            self.assertEqual(ef.count(v), b)
            if mode == "raw":
                self.assertEqual(v, s)

    def test_repeat_changed(self):
        s = data() + "ERROR urgent\n" + data()
        prior = ef.fingerprints(ef.lines_of(s), b"")
        for idx in (0, 1, 7, 30, 58, 59, 101, 119):
            changed = s.splitlines(True)
            changed[idx] = "new value -0.0031\n"
            x = "".join(changed)
            _mode, v, a, b = ef.render(x, ef.digest(x.encode()), previous=[prior])
            self.assertIn("new value -0.0031", v)
            self.assertIn("ERROR urgent", v)
            self.assertLess(b, a)
            for start, end in re.findall(r"\[L(\d+):(\d+) identical", v):
                self.assertIn("".join(changed[int(start) - 1 : int(end)]), s)

    def test_prefix(self):
        s = "".join(f"/very/long/shared/folder/file{i}.txt\n" for i in range(30))
        v = ef.prefixes(s)
        self.assertIn("prefix next 30 lines", v)
        self.assertTrue(all(f"file{i}.txt" in v for i in range(30)))

    def test_numbered(self):
        s = "".join(f"{i:3}\tline {i}\n" for i in range(6, 23))
        self.assertIn("L6:22", ef.numbered_runs(s))
        self.assertEqual("7:x\n9:y\n", ef.numbered_runs("7:x\n9:y\n"))

    def test_delta(self):
        s = data()
        self.assertIn("unchanged", ef.delta(s, s, "base"))
        d = ef.delta(s, s.replace("station 130,", "station 888,"), "base")
        self.assertIn("-row 10: station 130,", d)
        self.assertIn("+row 10: station 888,", d)
        self.assertIn("No newline", ef.delta("one", "two", "base"))

    def test_credentials_binary(self):
        for raw in [
            b"\xff",
            b"\x00",
            b'api_key = "dummy"',
            b"Authorization: Bearer dummy",
            b"-----BEGIN RSA PRIVATE KEY-----",
            b"a" * (ef.MAX + 1),
        ]:
            with self.assertRaises(ef.Problem):
                ef.validate(raw)

    def test_cache_integrity(self):
        with (
            tempfile.TemporaryDirectory() as d,
            patch.dict(os.environ, XDG_RUNTIME_DIR=d),
        ):
            with contextlib.closing(ef.connect()) as db:
                ef.save(db, "test", "wrong", b"contents")
                with self.assertRaises(ef.Problem):
                    ef.fetch(db, "test", "wrong")
                db.commit()
            with (
                patch.object(ef.time, "time", return_value=10**11),
                contextlib.closing(ef.connect()) as db,
            ):
                self.assertEqual(
                    db.execute("SELECT count(*) FROM cache").fetchone()[0], 0
                )

    def test_no_trust_in_shared_dir(self):
        with (
            tempfile.TemporaryDirectory() as d,
            patch.dict(os.environ, XDG_RUNTIME_DIR=d),
        ):
            Path(d).chmod(0o755)
            with self.assertRaises(ef.Problem):
                ef.state_dir()

    def test_outside_alerts(self):
        s = "ERROR missing\nonly other\nneedle\n"
        self.assertIn("omitted at L1", ef.select(s, ["needle"], 0))
        self.assertIn("omitted at L1", ef.select(s, ["not in file"], 0))
        self.assertNotIn("omitted at L1", ef.select(s, ["needle"], 2))

    def test_jsonl(self):
        s = "".join(
            json.dumps({"server_name": i, "run_state": "offline"}) + "\n"
            for i in range(50)
        )
        mode, v, _a, _b = ef.render(s, ef.digest(s.encode()))
        self.assertEqual(mode, "JSONL")
        self.assertIn('[49,"offline"]', v)
        self.assertIsNone(ef.json_view(s + '{"x":3}\n', True))

    def test_mixed_space_separated_rows(self):
        s = "".join(f"{i} enabled={i % 3} slot={i * 7}\n" for i in range(100))
        self.assertEqual(ef.numbered_runs(s), s)


class CLI(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.env = dict(
            os.environ, XDG_RUNTIME_DIR=directory.name, CODEX_THREAD_ID="unit-tests"
        )

    def call(self, *args, raw=b"", status=0, **changes):
        p = subprocess.run(
            [sys.executable, str(Path(ef.__file__)), *args],
            input=raw,
            capture_output=True,
            env={**self.env, **changes},
            timeout=15,
            check=False,
        )
        self.assertEqual(p.returncode, status, p.stderr[:180])
        if status:
            self.assertEqual(p.stdout, b"")
        return p.stdout

    def test_recall_stats_purge(self):
        raw = ("готово\r\n" * 300 + "Ошибка #18\n" + "done").encode()
        v = self.call(raw=raw)
        ref = ef.digest(raw)
        self.assertIn(ref.encode(), v)
        self.assertEqual(self.call("get", ref), raw)
        self.assertEqual(self.call("get", ref, "301:301"), "Ошибка #18\n".encode())
        self.call("get", ref, status=2, CODEX_THREAD_ID="other")
        self.assertIn(b"read 2", self.call("stats"))
        self.call("purge")
        self.call("get", ref, status=2)

    def test_auto_and_explicit(self):
        raw = data().encode()
        self.assertEqual(raw, self.call(raw=raw))
        self.assertIn(b"identical to recent", self.call(raw=raw))
        self.assertEqual(raw, self.call("--independent", raw=raw))
        v = self.call("-k", "test", raw=raw)
        self.assertIn(b"baseline", v)
        self.assertIn(b"unchanged", self.call("-k", "test", raw=raw))
        self.assertIn(
            b"+row 1:",
            self.call("-k", "test", raw=raw.replace(b"station 13,", b"station 16,")),
        )

    def test_baseline(self):
        raw = data(5000).encode()
        receipt = self.call("--baseline", "inventory", raw=raw)
        self.assertIn(b"5000 lines", receipt)
        self.assertNotIn(b"station", receipt)
        self.call("--baseline", "inventory", raw=b"", status=2)
        changed = raw.replace(b"station 13,", b"station 14,")
        v = self.call("-k", "inventory", raw=changed)
        self.assertIn(b"-row 1: station 13,", v)
        self.assertIn(b"+row 1: station 14,", v)
        self.assertEqual(self.call("get", ef.digest(raw)), raw)
        self.assertIn(b"changed vs", self.call("-k", "inventory", raw=b""))
        self.assertIn(b"unchanged", self.call("-k", "inventory", raw=b""))
        self.assertIn(
            b"baseline", self.call("stats", "--all", CODEX_THREAD_ID="another")
        )

    def test_offline(self):
        self.call(raw=b"ok", status=2, XDG_CACHE_HOME=self.env["XDG_RUNTIME_DIR"])
        self.call(status=2, raw=b"\0")
        self.call("get", "invalid", "4:2", status=2)


if __name__ == "__main__":
    unittest.main()
