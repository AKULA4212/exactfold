"""Paired end-to-end CLI latency on the pinned ordinary workloads.

Run independent subprocesses with recent history disabled. Each binary has
its own temporary store. Untimed calls prime each input and validate the
result. Alternate which binary goes first, and compare per-input medians.
No source, result text, or snapshot IDs are included in the report.
"""

import argparse
import collections
import json
import statistics
import tempfile
import time
from pathlib import Path

from ordinary import TERMS, Client, manifests, payloads, tokens


def percentile(values, p):
    ordered = sorted(values)
    return ordered[(len(ordered) - 1) * p // 100]


def summarize(pairs):
    def distribution(values):
        return {
            "sum_us": round(sum(values) / 1000),
            "p50_us": round(statistics.median(values) / 1000),
            "p95_us": round(percentile(values, 95) / 1000),
            "p99_us": round(percentile(values, 99) / 1000),
        }

    if not pairs:
        return {"cases": 0}
    left, right = zip(*pairs, strict=True)
    return {
        "cases": len(pairs),
        "old": distribution(left),
        "new": distribution(right),
        "median_ratio": round(statistics.median(b / a for a, b in pairs), 4),
        "total_ratio": round(sum(right) / sum(left), 4),
    }


def scenarios(repo, rev, excluded, with_jsonl):
    yield from payloads(repo, rev, excluded)
    if not with_jsonl:
        return
    from jsonl import stream
    from search import sample

    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        paths = sample(repo, rev, root)
        if not paths:
            excluded["no_files"] += 1
            return
        for term in TERMS:
            raw = stream(root, paths, term)
            if not raw:
                excluded["no_hits"] += 1
            elif len(raw) > 4194304:
                excluded["oversized"] += 1
            else:
                yield "jsonl", raw.decode()


def observations(clients, data, rounds, offset, flags, same):
    raw = data.encode()
    cost = tokens(data)
    valid = [cli.accepts(raw, cost) for cli in clients]
    if not all(valid):
        if any(valid):
            raise AssertionError("Different eligibility")
        return None
    expected = []
    for cli in clients:
        cli.measure(flags, raw, data, cost)
        expected.append(cli.invoke(*flags, data=raw))
    if same and expected[0] != expected[1]:
        raise AssertionError("This comparison requires matching displays")
    samples = [[], []]
    for n in range(rounds):
        first = (n + offset) % 2
        for i in [first, 1 - first]:
            begin = time.perf_counter_ns()
            shown = clients[i].invoke(*flags, data=raw)
            elapsed = time.perf_counter_ns() - begin
            if shown != expected[i]:
                raise AssertionError("Inconsistent display in independent mode")
            samples[i].append(elapsed)
    return tuple(statistics.median(row) for row in samples)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--manifest", type=Path, default=Path(__file__).with_name("ten-projects.json")
    )
    parser.add_argument(
        "--rounds", type=int, default=5, help="Timed calls per binary per input"
    )
    parser.add_argument(
        "--with-jsonl", action="store_true", help="Also measure actual rg --json output"
    )
    parser.add_argument(
        "--same-output",
        action="store_true",
        help="Require a byte match across versions",
    )
    parser.add_argument(
        "-b", "--budget", type=int, help="Measure the same preview cap on both sides"
    )
    args = parser.parse_args()
    flags = ["--independent"]
    if args.budget is not None:
        flags.extend(["-b", str(args.budget)])
    if args.rounds < 1:
        parser.error("--rounds must be positive")
    by_group = collections.defaultdict(list)
    by_repo = {}
    all_pairs = []
    excluded = collections.Counter()
    with tempfile.TemporaryDirectory() as old, tempfile.TemporaryDirectory() as new:
        clients = (Client(args.old, Path(old)), Client(args.new, Path(new)))
        for name, rev in manifests(args.manifest):
            for cli in clients:
                cli.invoke("purge")
            pairs = []
            for kind, data in scenarios(
                args.root / name, rev, excluded, args.with_jsonl
            ):
                pair = observations(
                    clients, data, args.rounds, len(all_pairs), flags, args.same_output
                )
                if pair is None:
                    excluded["refused_both"] += 1
                else:
                    pairs.append(pair)
                    by_group[kind].append(pair)
                    all_pairs.append(pair)
            by_repo[name] = {"commit": rev, **summarize(pairs)}
    print(
        json.dumps(
            {
                "flags": flags,
                "with_jsonl": args.with_jsonl,
                "same_output_required": args.same_output,
                "versions": [cli.version for cli in clients],
                "rounds": args.rounds,
                "timed_processes": len(all_pairs) * args.rounds * 2,
                "categories": {k: summarize(v) for k, v in by_group.items()},
                "projects": by_repo,
                "total": summarize(all_pairs),
                "excluded": excluded,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
