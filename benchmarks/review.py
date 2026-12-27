"""Compare visible evidence on the same local Git histories and token ceilings."""

from __future__ import annotations

import argparse
import collections
import dataclasses
import json
import os
import subprocess
import tempfile
from pathlib import Path

import tiktoken
from patches import Runner, history

ENC = tiktoken.get_encoding("o200k_base")


def score(case, text):
    names, hits = case.score(text)
    return collections.Counter(
        shown=len(ENC.encode_ordinary(text)), names=names, complete=hits
    )


def prefix(case, raw, cap):
    # A hypothetical reader that simply stops at the token ceiling. Avoid
    # dangling bytes from splitting a code point in this comparison.
    tokens = ENC.encode_ordinary(raw.decode())
    text = ENC.decode_bytes(tokens[:cap]).decode("utf-8", errors="ignore")
    return score(case, text)


def git_proxy(binary, repo, home, revs, context):
    # Use only on trusted, local, non-sensitive history. The caller
    # explicitly supplies the optional executable.
    result = subprocess.run(
        [
            binary,
            "git",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--diff-algorithm=myers",
            f"-U{context}",
            *revs,
            "--",
        ],
        env={
            "PATH": os.defpath,
            "LC_ALL": "C",
            "HOME": str(home),
            "XDG_DATA_HOME": str(home),
            "XDG_CONFIG_HOME": str(home),
            "XDG_CACHE_HOME": str(home),
            "RTK_TELEMETRY_DISABLED": "1",
            "DO_NOT_TRACK": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_NO_LAZY_FETCH": "1",
        },
        cwd=repo,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=True,
        timeout=30,
    )
    return result.stdout


def evaluate(case, repo, home, tools, rtk, cap):
    sizes = {3: case.raw, 0: case.zero_bytes}
    rows = {}
    for context, raw in sizes.items():
        name = f"git -U{context}"
        rows[name] = score(case, raw.decode())
        rows[f"{name} prefix"] = prefix(case, raw, cap)
        for label, runner in tools.items():
            current = dataclasses.replace(case, raw=raw)
            for suffix, limit in (("", cap), (" ordinary", None)):
                measured = runner.preview(current, limit, ENC)
                if measured is None:
                    return None
                rows[f"{name} | {label}{suffix}"] = measured
        if rtk:
            output = git_proxy(rtk, repo, home, case.revisions, context)
            rows[f"rtk {name}"] = score(case, output.decode())
            rows[f"rtk {name} prefix"] = prefix(case, output, cap)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("folders", type=Path, nargs="+")
    parser.add_argument("--old", type=Path)
    parser.add_argument("--rtk", type=Path, help="Optional trusted RTK executable")
    parser.add_argument("--budget", type=int, default=400)
    parser.add_argument("--commits", type=int, default=100)
    args = parser.parse_args()
    if args.commits < 1 or args.budget < 80:
        parser.error("Use positive commit counts and a budget of at least 80")
    rtk = args.rtk.resolve(strict=True) if args.rtk else None
    stats = collections.Counter()
    results = collections.defaultdict(collections.Counter)
    over = collections.defaultdict(collections.Counter)
    with tempfile.TemporaryDirectory() as root:
        home = Path(root)
        tools = {"new": Runner(args.binary, home / "new")}
        if args.old:
            tools["old"] = Runner(args.old, home / "old")
        for repo in args.folders:
            for case in history(repo.resolve(), args.commits, ENC, stats):
                rows = evaluate(case, repo, home, tools, rtk, args.budget)
                if rows is None:
                    stats["excluded_by_any_binary"] += 1
                    continue
                stats.update(patches=1, targets=len(case.targets))
                large = rows["git -U3"]["shown"] > args.budget
                if large:
                    stats.update(large=1, large_targets=len(case.targets))
                for name, row in rows.items():
                    results[name].update(row)
                    if large:
                        over[name].update(row)
    if not results:
        parser.error("No comparable patches")
    print(
        json.dumps(
            {
                "budget": args.budget,
                "summary": stats,
                "all": results,
                "over_budget": over,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
