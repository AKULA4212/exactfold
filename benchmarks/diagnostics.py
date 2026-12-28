"""Replay actual failing tool output through old and new ExactFold builds.

Run only from a trusted checkout. The cases generate and execute fixture code
in temporary directories, including mutations of this project's Python tests.
The replaying child prints those captured bytes, then always exits with 17.
No benchmark logs or paths are included in the resulting JSON.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

import tiktoken
from diagnostic_cases import checks
from failures import commands, synthetic
from pytest_logs import stdlib_trials, trials
from regressions import reports

ENC = tiktoken.get_encoding("o200k_base")


def count(text):
    return len(ENC.encode_ordinary(text))


def capture():
    os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
    for var in [
        "PYTEST_ADDOPTS",
        "PYTEST_PLUGINS",
        "PYTEST_CURRENT_TEST",
        "PYTHONPATH",
        "PYTHONHOME",
    ]:
        os.environ.pop(var, None)
    cases = []
    for factory in (commands, trials, reports, stdlib_trials):
        with tempfile.TemporaryDirectory() as work:
            cases.extend(factory(Path(work)))
    with tempfile.TemporaryDirectory() as work:
        extra = list(checks(Path(work)))
    return {"commands": cases, "additional": extra, "synthetic": list(synthetic())}


class Client:
    def __init__(self, path, work):
        self.binary = path.resolve(strict=True)
        self.work = work
        self.env = {
            "PATH": os.defpath,
            "LC_ALL": "C",
            "XDG_RUNTIME_DIR": work,
            "EXACTFOLD_SESSION": "triage",
        }
        self.version = self.invoke("--version").decode("ascii").strip()

    def invoke(self, *args, data=b"", status=0):
        proc = subprocess.run(
            [self.binary, *args],
            env=self.env,
            cwd=self.work,
            input=data,
            capture_output=True,
            timeout=30,
            check=False,
        )
        if proc.returncode != status or proc.stderr:
            raise RuntimeError("Unexpected status or stderr, content withheld")
        return proc.stdout

    def replay(self, cases, flags, cap):
        args = ["run", *flags]
        if cap:
            args.extend(["-b", str(cap)])
        prefix = count("exactfold " + " ".join(args) + " -- ")
        totals = collections.Counter()
        for case in cases:
            case.check()
            raw = case.body.encode()
            key = hashlib.sha256(raw).hexdigest()[:16]
            view = self.invoke(
                *args, "--", "/bin/sh", "-c", "cat; exit 17", data=raw, status=17
            ).decode()
            header, body = view.split("\n", 1)
            if (
                "exit 17" not in header
                or key not in header
                or (cap and count(view) > cap)
            ):
                raise AssertionError("Invalid status, recovery ID or token count")
            if self.invoke("get", key) != raw:
                raise AssertionError("Recovery changed the original bytes")
            hits = sum(text in body for text in case.facts.values())
            complete = hits == len(case.facts)
            full = count(case.body)
            read = count(f"exactfold get {key}") + full
            totals.update(
                cases=1,
                facts=len(case.facts),
                visible=hits,
                complete=int(complete),
                full_views=int(body == case.body),
                previews=int(header.startswith("[preview ")),
                source=full,
                shown=count(view),
                command_prefix=prefix,
                get_after_miss=0 if complete else read,
                get_after_every_excerpt=0 if body == case.body else read,
            )
        totals["first"] = totals["shown"] + totals["command_prefix"]
        totals["after_miss"] = totals["first"] + totals["get_after_miss"]
        totals["after_every_excerpt"] = (
            totals["first"] + totals["get_after_every_excerpt"]
        )
        return totals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("--budgets", default="80,120,160,240,400,800")
    parser.add_argument(
        "--both-issues",
        action="store_true",
        help="Also test --issues with two or zero context lines on both binaries (0.5+)",
    )
    args = parser.parse_args()
    caps = sorted({int(x) for x in args.budgets.split(",")})
    if not caps or min(caps) < 80:
        parser.error("Use positive budgets of 80 or more.")
    groups = capture()
    output = {"encoding": "o200k_base", "replay_exit": 17, "runs": []}
    variants = [(args.old, []), (args.new, []), (args.new, ["--issues"])]
    if args.both_issues:
        variants.append((args.old, ["--issues"]))
        variants.extend((exe, ["--issues", "-C", "0"]) for exe in (args.old, args.new))
    for path, flags in variants:
        with tempfile.TemporaryDirectory() as work:
            client = Client(path, work)
            results = {}
            for cap in [None, *caps]:
                results[str(cap or "unlimited")] = {
                    name: client.replay(cases, flags, cap)
                    for name, cases in groups.items()
                }
            output["runs"].append(
                {"version": client.version, "flags": flags, "budgets": results}
            )
    print(json.dumps(output, sort_keys=True))


if __name__ == "__main__":
    main()
