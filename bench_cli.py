"""Paired CLI timings. Only counters and fixed task names reach the report.

Run from a local checkout with the v0.2.0 and v0.2.1 tags and Git installed.
Uses local package inventory when pacman is available. No test command
is executed. Supply an existing verbose test log for those two trials.
"""

import argparse
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

import exactfold as ref


class Tool:
    def __init__(self, path, runtime):
        self.binary = str(Path(path).resolve(strict=True))
        self.env = {
            **os.environ,
            "XDG_RUNTIME_DIR": runtime,
            "CODEX_THREAD_ID": "paired-cli-benchmark",
        }
        self.env.pop("EXACTFOLD_SESSION", None)
        self.version = self.call(["--version"])[0].decode().strip()

    def call(self, args, data=b""):
        t = time.perf_counter_ns()
        process = subprocess.run(
            [self.binary, *args],
            input=data,
            capture_output=True,
            env=self.env,
            check=False,
            timeout=60,
        )
        elapsed = (time.perf_counter_ns() - t) / 1e6
        if process.returncode:
            raise RuntimeError(f"CLI exited {process.returncode}; output withheld")
        return process.stdout, elapsed


def git_source(tag):
    return subprocess.check_output(["git", "show", f"{tag}:exactfold.py"])


def digest(s):
    return hashlib.sha256(s).hexdigest()[:16]


def workloads(test_log):
    module = git_source("v0.2.1")
    previous = git_source("v0.2.0")
    yield "Python definition", ["-s", "validate"], module, None
    yield "Python outline", ["--outline"], module, None
    yield "Git revision comparison", ["--against", digest(previous)], module, previous
    if test_log:
        log = Path(test_log).read_bytes()
        yield "Test log preview", ["-b", "200", "--independent"], log, None
        yield "Test log query", ["-q", "test_baseline", "-C", "1"], log, None
    if shutil.which("pacman"):
        packages = subprocess.check_output(["pacman", "-Q"])
        yield "Package list", ["--independent"], packages, None
        yield "Package preview", ["-b", "400", "--independent"], packages, None
        yield "Unchanged packages", ["-k", "base"], packages, packages
        yield "Full package recall", ["get", digest(packages)], b"", packages
    if shutil.which("cargo"):
        data = subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--offline",
                "--locked",
                "--format-version",
                "1",
                "--no-deps",
            ]
        )
        yield "Cargo JSON pointer", ["--pointer", "/packages/0/name"], data, None
    # Controlled examples for comparison with the original benchmark.py.
    report = "".join(
        f"{i} state=ready type=worker amount={i * 13} partition=/cache/mock/ id=123\n"
        for i in range(12000)
    ).encode()
    changed = report.replace(b"amount=26 ", b"amount=-26 ").replace(
        b"amount=130000 ", b"amount=130001 "
    )
    yield "Synthetic unchanged 12k", ["-k", "base"], report, report
    yield "Synthetic changes 12k", ["--against", digest(report)], changed, report
    yield "Synthetic recall 12k", ["get", digest(report)], b"", report


def measure(old, new, n, test_log):
    results = []
    for name, args, data, base in workloads(test_log):
        ref.validate(data)
        receipt_cost = None
        if base:
            ref.validate(base)
            receipts = [t.call(["--baseline", "base"], base)[0] for t in (old, new)]
            if receipts[0] != receipts[1]:
                raise AssertionError(f"receipt mismatch ({name})")
            receipt_cost = ref.count(receipts[0].decode())
        times = {old: [], new: []}
        output = None
        for i in range(n + 1):
            order = (old, new) if i % 2 else (new, old)
            for tool in order:
                out, elapsed = tool.call(args, data)
                if output is None:
                    output = out
                if out != output:
                    raise AssertionError(f"output mismatch ({name})")
                if i:
                    times[tool].append(elapsed)
        if args[0] == "get" and output != base:
            raise AssertionError(f"recall mismatch ({name})")
        for tool in old, new:
            if (
                data
                and digest(data).encode() in output
                and tool.call(["get", digest(data)])[0] != data
            ):
                raise AssertionError(f"snapshot mismatch ({name})")
        a, b = (statistics.median(times[t]) for t in (old, new))
        results.append(
            {
                "task": name,
                "bytes": len(data or base),
                "source": ref.count(data.decode()),
                "shown": ref.count(output.decode()),
                "setup_receipt": receipt_cost,
                "old_ms": round(a, 3),
                "new_ms": round(b, 3),
                "ratio": round(a / b, 2),
            }
        )
    return {
        "reference": old.version,
        "candidate": new.version,
        "pairs": n,
        "tasks": results,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reference")
    parser.add_argument("candidate")
    parser.add_argument("--rounds", type=int, default=10)
    parser.add_argument(
        "--test-log", help="Optional local verbose log of this project's unittest run"
    )
    args = parser.parse_args()
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    root = os.environ.get("XDG_RUNTIME_DIR") or None
    with (
        tempfile.TemporaryDirectory(dir=root) as a,
        tempfile.TemporaryDirectory(dir=root) as b,
    ):
        result = measure(
            Tool(args.reference, a), Tool(args.candidate, b), args.rounds, args.test_log
        )
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
