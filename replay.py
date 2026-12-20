"""Replay a local Codex JSONL transcript. Print aggregate counts, never input text."""

import argparse
import collections
import json
from datetime import datetime

from exactfold import (
    MAX_LINES,
    RECENT_TTL,
    WINDOW,
    Problem,
    count,
    digest,
    fingerprints,
    lines_of,
    render,
    validate,
)


def samples(f, until):
    with open(f, "rb") as lines:
        for line in lines:
            if b"tool_call_output" not in line and b"compacted" not in line:
                continue
            try:
                x = json.loads(line)
                ts = datetime.fromisoformat(
                    x["timestamp"].replace("Z", "+00:00")
                ).timestamp()
            except (ValueError, KeyError, TypeError):
                continue
            if until and ts >= until:
                break
            if x.get("type") == "compacted":
                yield ts, None
                continue
            p = x.get("payload", {})
            if x.get("type") != "response_item" or p.get("type") not in (
                "custom_tool_call_output",
                "function_call_output",
            ):
                continue
            items = p.get("output")
            if isinstance(items, list):
                items = "\n".join(
                    i["text"]
                    for i in items
                    if i.get("type") in ("input_text", "text")
                    and isinstance(i.get("text"), str)
                )
            if isinstance(items, str) and items:
                yield ts, items


def replay(paths, until=None, min_tokens=0, independent=False):
    stats = collections.defaultdict(collections.Counter)
    seen = set()
    for path in paths:
        past = collections.deque(maxlen=WINDOW)
        for ts, s in samples(path, until):
            if s is None:
                past.clear()
                continue
            try:
                raw = s.encode()
                validate(raw)
            except (Problem, UnicodeError):
                stats["excluded"]["calls"] += 1
                continue
            while past and ts - past[-1][0] > RECENT_TTL:
                past.pop()
            ref = digest(raw)
            if min_tokens and count(s) < min_tokens:
                stats["bypassed"].update(calls=1, source=count(s))
                continue
            mode, _v, a, b = render(s, ref, previous=[x[1] for x in past])
            lines = lines_of(s)
            if (
                not independent
                and mode == "raw"
                and 5 <= len(lines) <= MAX_LINES
                and len(s) >= 160
            ):
                past.appendleft((ts, fingerprints(lines, b"")))
            if ref in seen:
                stats["total"]["exact_repeats"] += 1
            seen.add(ref)
            for k in ("total", mode):
                stats[k].update(calls=1, source=a, shown=b, saved=a - b)
            if mode != "raw":
                stats["sensitivity"]["extra_if_all_restored"] += a
                if stats["sensitivity"]["views"] % 10 == 0:
                    stats["sensitivity"]["extra_if_one_in_ten_restored"] += a
                stats["sensitivity"]["views"] += 1
    stats["sensitivity"]["example_pipe_overhead"] = (
        count(" | exactfold") * stats["total"]["calls"]
    )
    return dict(stats)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paths", nargs="+")
    parser.add_argument("--until", help="exclusive ISO timestamp with UTC offset")
    parser.add_argument("--min-tokens", type=int, default=0)
    parser.add_argument("--independent", action="store_true")
    args = parser.parse_args()
    until = datetime.fromisoformat(args.until).timestamp() if args.until else None
    print(
        json.dumps(
            replay(args.paths, until, args.min_tokens, args.independent), indent=2
        )
    )
