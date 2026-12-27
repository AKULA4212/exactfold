"""Time simultaneous local writes, then verify every snapshot and session.

Python 3.11+, tiktoken, Linux. Runs in a private temporary directory. The
default 16 concurrent processes consume CPU and memory. Start with --jobs 4
on a small system. Use --large for a 1.55 MB rather than 120 kB test log.
"""

from __future__ import annotations

import argparse
import collections
import concurrent.futures
import hashlib
import json
import math
import os
import sqlite3
import subprocess
import tempfile
import threading
import time
from pathlib import Path

import tiktoken


def fixture(large: bool):
    if large:
        return "".join(
            f"2026-12-27T00:00:{i % 60:02d}.000 [INFO] worker:{i % 250} project=mytree code=running cache={i % 78} server=example.local task={i * 17}\n"
            for i in range(14_000)
        ).encode()
    return "".join(
        f"{i:05d} pool={i % 4} task {i * 17} status=ok duration={i % 173}ms\n"
        if i != 1134
        else "FATAL disk missing\n"
        for i in range(2500)
    ).encode()


def exercise(binary, jobs, log, enc):
    exe = Path(binary).expanduser().resolve(strict=True)
    with tempfile.TemporaryDirectory() as home:
        barrier = threading.Barrier(jobs)

        def run(i, *args, raw=b""):
            return subprocess.run(
                [exe, *args],
                input=raw,
                timeout=60,
                check=False,
                capture_output=True,
                cwd=home,
                env={
                    "CODEX_THREAD_ID": f"test{i % 4}",
                    "XDG_RUNTIME_DIR": home,
                    "PATH": os.defpath,
                    "LC_ALL": "C.UTF-8",
                },
            )

        def source(i):
            return f"worker {i} report\n".encode() + log

        def put(i):
            raw = source(i)
            digest = hashlib.sha256(raw).hexdigest()[:16]
            barrier.wait(timeout=45)
            start = time.monotonic()
            p = run(i, "--independent", "-b", "400", raw=raw)
            elapsed = 1000 * (time.monotonic() - start)
            if p.returncode:
                state = "locked" if b"locked" in p.stderr else "write error"
            elif (
                digest.encode() not in p.stdout
                or len(enc.encode_ordinary(p.stdout.decode())) > 400
            ):
                state = "bad view"
            else:
                state = "ok"
            return i, digest, elapsed, state

        def verify(row):
            i, ref, _, status = row
            if status != "ok":
                return status
            p = run(i, "get", ref)
            if p.returncode or p.stdout != source(i):
                return "bad recovery"
            p = run(i + 1, "get", ref)
            if p.returncode != 2 or p.stdout:
                return "bad isolation"
            return "ok"

        start = time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(jobs) as pool:
            writes = list(pool.map(put, range(jobs)))
        wall = time.monotonic() - start
        times = sorted(row[2] for row in writes)
        with concurrent.futures.ThreadPoolExecutor(min(jobs, 5)) as pool:
            checks = collections.Counter(pool.map(verify, writes))
        db = sqlite3.connect(Path(home) / "exactfold-v1" / "views.sqlite")
        try:
            if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                raise RuntimeError("Integrity check failed")
            retained = db.execute("SELECT COUNT(*) FROM cache").fetchone()[0]
            reads = db.execute(
                "SELECT coalesce(sum(calls),0) FROM metrics WHERE mode='read'"
            ).fetchone()[0]
            if retained != jobs or reads != jobs:
                raise RuntimeError(
                    f"Expected {jobs} retained entries and reads, saw {retained} and {reads}, checks {checks}"
                )
        finally:
            db.close()
        if checks["ok"] != jobs:
            raise RuntimeError(f"Incomplete run {checks}")
        return {
            "version": run(0, "--version").stdout.decode().strip(),
            "jobs": jobs,
            "body_bytes": len(log),
            "elapsed_s": round(wall, 4),
            "median_ms": round(times[math.ceil(jobs * 0.5) - 1], 2),
            "p95_ms": round(times[math.ceil(jobs * 0.95) - 1], 2),
            "verified": checks["ok"],
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--jobs", default=16, type=int)
    parser.add_argument("--large", action="store_true")
    args = parser.parse_args()
    if not 1 <= args.jobs <= 64:
        parser.error("Use 1 to 64 workers")
    enc = tiktoken.get_encoding("o200k_base")
    body = fixture(args.large)
    for path in args.binaries:
        print(json.dumps(exercise(path, args.jobs, body, enc)), flush=True)


if __name__ == "__main__":
    main()
