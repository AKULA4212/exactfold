"""Private state, recovery charges, schema compatibility and concurrency."""

import contextlib
import json
import os
import sqlite3
import tempfile
import time
import unittest
import zlib
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch

import exactfold as ef


class Storage(unittest.TestCase):
    def setUp(self):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        env = patch.dict(os.environ, XDG_RUNTIME_DIR=d.name, CODEX_THREAD_ID="sample")
        env.start()
        self.addCleanup(env.stop)
        self.path = Path(d.name) / "exactfold-v1" / "views.sqlite"

    def test_refuse_symlink(self):
        self.path.parent.mkdir(mode=0o700)
        target = self.path.parent / "notes.txt"
        target.write_text("leave me alone")
        self.path.symlink_to(target)
        with self.assertRaises(ef.Problem):
            ef.connect()
        self.assertEqual(target.read_text(), "leave me alone")

    def test_private_modes(self):
        with contextlib.closing(ef.connect()):
            self.assertEqual(self.path.stat().st_mode & 0o777, 0o600)
            self.assertEqual(self.path.parent.stat().st_mode & 0o777, 0o700)

    def test_restore_legacy(self):
        self.path.parent.mkdir(mode=0o700)
        self.path.touch(mode=0o600)
        raw = "до обновления\r\n".encode()
        ref = ef.digest(raw)
        with contextlib.closing(sqlite3.connect(self.path)) as db, db:
            db.execute(
                "CREATE TABLE cache(ns TEXT,id TEXT,ts REAL,raw BLOB,PRIMARY KEY(ns,id))"
            )
            db.execute(
                "INSERT INTO cache VALUES(?,?,?,?)",
                ("a", ref, time.time(), zlib.compress(raw)),
            )
        with contextlib.closing(ef.connect()) as db, db:
            self.assertEqual(ef.fetch(db, "a", ref), raw)
            self.assertEqual(ef._costs(db, "a", ref, raw)[0], ef.count(raw.decode()))
            with patch.object(
                ef, "count", side_effect=AssertionError("unexpected cold start")
            ):
                self.assertGreater(ef._costs(db, "a", ref, raw)[0], 0)

    def test_expired_data_removed_after_failed_read(self):
        raw = b"past"
        ref = ef.digest(raw)
        with contextlib.closing(ef.connect()) as db, db:
            ef.save(db, "test", ref, raw, 1)
        with (
            patch.object(ef.time, "time", return_value=time.time() + ef.TTL + 10),
            self.assertRaises(ef.SnapshotUnavailable),
            contextlib.closing(ef.connect()) as db,
            db,
        ):
            ef.fetch(db, "test", ref)
        with contextlib.closing(sqlite3.connect(self.path)) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM cache").fetchone()[0], 0)
            self.assertEqual(
                db.execute("SELECT COUNT(*) FROM token_counts").fetchone()[0], 0
            )

    def test_tampered_snapshot_is_not_a_miss(self):
        raw = b"good"
        ref = ef.digest(raw)
        with contextlib.closing(ef.connect()) as db:
            ef.save(db, "test", ref, raw, 1)
            for blob in (
                zlib.compress(raw) + b"bad",
                zlib.compress(b"no"),
                zlib.compress(raw)[:-1],
            ):
                db.execute("UPDATE cache SET raw=?", (blob,))
                with self.assertRaisesRegex(ef.Problem, "integrity"):
                    ef.fetch(db, "test", ref)

    def test_concurrent_scopes(self):
        def worker(n):
            key = str(n % 4)
            raw = f"session-{n}".encode()
            ref = ef.digest(raw)
            with contextlib.closing(ef.connect()) as db, db:
                ef.save(db, key, ref, raw)
                ef.record(db, key, "raw", n, n)
            with contextlib.closing(ef.connect()) as db, db:
                self.assertEqual(ef.fetch(db, key, ref), raw)
                with self.assertRaises(ef.SnapshotUnavailable):
                    ef.fetch(db, str((n + 1) % 4), ref)

        with ThreadPoolExecutor(max_workers=5) as pool:
            list(pool.map(worker, range(40)))
        with contextlib.closing(ef.connect()) as db:
            self.assertEqual(
                db.execute("SELECT sum(calls) FROM metrics").fetchone()[0], 40
            )
            self.assertEqual(db.execute("PRAGMA integrity_check").fetchone(), ("ok",))

    def test_eviction_bound_and_counters(self):
        with contextlib.closing(ef.connect()) as db:
            for i in range(260):
                raw = str(i).encode()
                ef.save(db, "a", ef.digest(raw), raw, 1)
            self.assertEqual(
                db.execute("SELECT count(*) FROM cache").fetchone()[0], 256
            )
            self.assertEqual(
                db.execute("SELECT count(*) FROM token_counts").fetchone()[0], 256
            )
            self.assertEqual(ef.fetch(db, "a", ef.digest(b"259")), b"259")
            with self.assertRaises(ef.SnapshotUnavailable):
                ef.fetch(db, "a", ef.digest(b"0"))

    def test_ledger_keeps_explicit_modes_separate(self):
        totals = json.loads(
            ef.report(
                [
                    ("runs", 1, 500, 40),
                    ("read", 1, 0, 500),
                    ("watch/preview", 1, 900, 80),
                    ("baseline", 1, 2500, 30),
                ],
                True,
            )
        )["totals"]
        self.assertEqual(totals["read_tokens"], 500)
        self.assertEqual(totals["ordinary_filter_delta"], 460)
        self.assertEqual(totals["delta"], 3250)
        self.assertEqual(json.loads(ef.report([], True))["totals"]["delta"], 0)
        self.assertEqual(
            json.loads(ef.report([("read", 1, 0, 50)], True))["totals"]["delta"], -50
        )


if __name__ == "__main__":
    unittest.main()
