"""Paired cold CLI trials on private Codex text outputs. Print aggregates only.

Run with the reference Python dependencies installed. No session data is
included in the repository. Use only a session you have permission to process
with both executables. No captured command is ever executed.
"""

import argparse
import collections
import json
import math
import os
import sqlite3
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

import exactfold as ref
from replay import samples, timestamp


class Runner:
    def __init__(self, path, directory):
        self.binary = str(Path(path).resolve(strict=True))
        self.env = {
            **os.environ,
            "XDG_RUNTIME_DIR": directory,
            "CODEX_THREAD_ID": "exactfold-comparison",
        }
        self.db = Path(directory) / "exactfold-v1" / "views.sqlite"
        self.last = None
        self.times = []
        self.env.pop("EXACTFOLD_SESSION", None)
        self.version = self.invoke(["--version"])[0].decode().strip()

    def invoke(self, args, data=b""):
        start = time.perf_counter_ns()
        process = subprocess.run(
            [self.binary, *args],
            env=self.env,
            input=data,
            capture_output=True,
            timeout=60,
            check=False,
        )
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if process.returncode:
            raise RuntimeError(f"CLI exited {process.returncode}; output withheld")
        return process.stdout, elapsed

    def advance(self, ts):
        # Both CLIs use the same schema. Age the short-lived line memory
        # on the source timeline and reset it at compaction boundaries.
        if self.db.exists():
            conn = sqlite3.connect(self.db)
            try:
                with conn:
                    if ts is None:
                        conn.execute("DELETE FROM recent")
                    elif self.last is not None:
                        # Each line memory insertion is stamped with wall time.
                        # Move that timestamp to the corresponding replay time.
                        now = time.time()
                        delta = ts - self.last[0] - (now - self.last[1])
                        conn.execute("UPDATE recent SET ts=ts-?", (delta,))
            finally:
                conn.close()
        self.last = (ts, time.time()) if ts is not None else None

    def summary(self):
        elapsed = self.times
        return {
            "version": self.version,
            "calls": len(elapsed),
            "median_ms": round(statistics.median(elapsed), 3),
            "p95_ms": round(sorted(elapsed)[math.ceil(0.95 * len(elapsed)) - 1], 3),
            "seconds": round(sum(elapsed) / 1000, 3),
        }


def compare(args):
    after = timestamp(args.since) if args.since else None
    before = timestamp(args.until) if args.until else None
    flags = [] if args.budget is None else ["-b", str(args.budget)]
    stats = collections.Counter()
    results = {}
    runtime = os.environ.get("XDG_RUNTIME_DIR") or None
    with (
        tempfile.TemporaryDirectory(dir=runtime) as d1,
        tempfile.TemporaryDirectory(dir=runtime) as d2,
    ):
        old, new = Runner(args.reference, d1), Runner(args.candidate, d2)
        for ts, text in samples(args.session, before, after):
            if text is None:
                for runner in old, new:
                    runner.advance(None)
                stats["compactions"] += 1
                continue
            try:
                data = text.encode()
                ref.validate(data)
            except (ValueError, UnicodeError, ref.Problem):
                stats["excluded"] += 1
                continue
            stats["calls"] += 1
            stats["source"] += ref.count(text)
            order = (old, new) if stats["calls"] % 2 else (new, old)
            for runner in order:
                runner.advance(ts)
                output, elapsed = runner.invoke(flags, data)
                runner.times.append(elapsed)
                results[runner] = output
                if output != data:
                    key = ref.digest(data)
                    if (
                        key.encode() not in output
                        or runner.invoke(["get", key])[0] != data
                    ):
                        raise AssertionError("Retrieval failed; input withheld")
                    stats["restores_verified"] += 1
            stats["identical"] += results[old] == results[new]
            for label, runner in (("reference", old), ("candidate", new)):
                n = ref.count(results[runner].decode())
                if args.budget and n > args.budget:
                    raise AssertionError("Budget exceeded; input withheld")
                stats[label + "_shown"] += n
        if not stats["calls"]:
            raise ValueError("No matching text samples")
        for label, runner in (("reference", old), ("candidate", new)):
            ledger = json.loads(runner.invoke(["stats", "--json"])[0])["totals"]
            if (
                ledger["source"] != stats["source"]
                or ledger["shown"] - ledger["read_tokens"] != stats[label + "_shown"]
            ):
                raise AssertionError(f"{label} ledger mismatch")
        return {
            "totals": stats,
            "budget": args.budget,
            "reference": old.summary(),
            "candidate": new.summary(),
            "elapsed_ratio": round(sum(old.times) / sum(new.times), 2),
            "median_ratio": round(
                statistics.median(old.times) / statistics.median(new.times), 2
            ),
        }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference")
    parser.add_argument("candidate")
    parser.add_argument("session")
    parser.add_argument("--since")
    parser.add_argument("--until")
    parser.add_argument("--budget", type=int)
    args = parser.parse_args()
    print(json.dumps(compare(args), indent=2))
