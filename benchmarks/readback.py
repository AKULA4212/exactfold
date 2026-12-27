"""Price complete-patch follow-ups on real, local Git history.

One scenario charges a single full read only if a target was missed.
This uses the ground truth and is not an automatic detection strategy.
Another charges a full read after every explicit partial preview.
Only aggregate counters are printed. No commands from a checkout are run.
"""

import argparse
import collections
import hashlib
import json
import tempfile
from pathlib import Path

import tiktoken
from patches import Runner, history

ENC = tiktoken.get_encoding("o200k_base")
CAPS = (80, 120, 240, 400, 800, 1600, 3200)


def tokens(text):
    return len(ENC.encode_ordinary(text))


def evaluate(case, tools, caps):
    source = case.raw.decode()
    original = tokens(source)
    goal = len(case.targets)
    assert case.score(source) == (goal, goal)
    zero_hits = case.score(case.zero_bytes.decode())[1]
    ref = hashlib.sha256(case.raw).hexdigest()[:16]
    full = original + tokens("exactfold get " + ref)
    rows = {}
    for cap in caps:
        fee = tokens(f" | exactfold -b {cap}")
        rows[cap] = []
        for tool in tools:
            row = tool.preview(case, cap, ENC)
            if row is None:
                return None
            # Runner.preview checks that every changed result reopens by
            # this ID and that the reconstructed patch is byte-identical.
            miss = int(row["complete"] < goal)
            first = row["shown"] + fee
            rows[cap].append(
                collections.Counter(
                    hits=row["complete"],
                    misses=miss,
                    partial=row["partial"],
                    shown=row["shown"],
                    pipe=fee,
                    first=first,
                    read_on_miss=first + full * miss,
                    read_after_preview=first + full * row["partial"],
                )
            )
    return rows, collections.Counter(
        patches=1,
        targets=goal,
        original=original,
        zero_context=case.zero_context,
        zero_hits=zero_hits,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("repositories", nargs="+", type=Path)
    parser.add_argument("--commits", type=int, default=100)
    args = parser.parse_args()
    if args.commits < 1:
        parser.error("Use a positive number of commits")
    with tempfile.TemporaryDirectory() as work:
        programs = [
            Runner(p, Path(work) / str(i)) for i, p in enumerate((args.old, args.new))
        ]
        totals = {n: [collections.Counter() for _ in programs] for n in CAPS}
        stats = collections.Counter()
        for repo in args.repositories:
            for case in history(repo, args.commits, ENC, stats):
                result = evaluate(case, programs, CAPS)
                if result is None:
                    stats["excluded_by_guard"] += 1
                    continue
                rows, source = result
                stats.update(source)
                for cap, pair in rows.items():
                    for total, row in zip(totals[cap], pair, strict=True):
                        total.update(row)
    if not stats["patches"]:
        parser.error("No comparable patches")
    print(json.dumps({"summary": stats, "budgets": totals}, sort_keys=True))


if __name__ == "__main__":
    main()
