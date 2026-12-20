"""Model the filter on Codex JSONL. Emit counts, never commands or text."""

import argparse
import collections
import json
from datetime import datetime

from _exactfold_budget import MIN_BUDGET, preview
from exactfold import (
    CRITICAL,
    RECENT_TTL,
    WINDOW,
    Problem,
    count,
    digest,
    render,
    validate,
    visible_fingerprints,
)


def timestamp(value):
    """Parse UTC-aware ISO times consistently, including Python 3.10."""
    if not isinstance(value, str):
        raise TypeError("Expected an ISO timestamp")
    x = datetime.fromisoformat(
        value.removesuffix("Z") + "+00:00" if value.endswith("Z") else value
    )
    if x.tzinfo is None:
        raise ValueError("Timestamp must include UTC offset or Z")
    return x.timestamp()


def samples(f, until=None, since=None):
    """Yield only supported text output items in [since, until)."""
    with open(f, "rb") as lines:
        for line in lines:
            if b"tool_call_output" not in line and b"compacted" not in line:
                continue
            try:
                x = json.loads(line)
                if not isinstance(x, dict):
                    continue
                ts = timestamp(x.get("timestamp"))
            except (ValueError, TypeError, OverflowError, RecursionError):
                continue
            if (since is not None and ts < since) or (
                until is not None and ts >= until
            ):
                continue
            if x.get("type") == "compacted":
                yield ts, None
                continue
            p = x.get("payload")
            if (
                x.get("type") != "response_item"
                or not isinstance(p, dict)
                or p.get("type")
                not in ("custom_tool_call_output", "function_call_output")
            ):
                continue
            items = p.get("output")
            if isinstance(items, list):
                items = "\n".join(
                    i["text"]
                    for i in items
                    if isinstance(i, dict)
                    and i.get("type") in ("input_text", "text")
                    and isinstance(i.get("text"), str)
                )
            if isinstance(items, str) and items:
                yield ts, items


def restore_sensitivity(before: int, charges: list[int]):
    """Cost of the same number of reads when the chosen answers vary in size."""
    ordered = sorted(charges)
    all_reads = sum(ordered)
    selected = (len(ordered) + 9) // 10
    threshold = None
    if before > 0 and all_reads:
        threshold = round(before * 100 / all_reads, 3)
    return {
        "net_before_restores": before,
        "net_after_all_restores": before - all_reads,
        "break_even_restore_percent": threshold,
        "stress_read_count": selected,
        "net_if_cheapest_restored": before - sum(ordered[:selected]),
        "net_if_costliest_restored": before - sum(ordered[len(ordered) - selected :]),
    }


def replay(
    paths, until=None, min_tokens=0, independent=False, *, since=None, budget=None
):
    if min_tokens < 0 or (budget is not None and budget < MIN_BUDGET):
        raise ValueError("Invalid token threshold")
    if since is not None and until is not None and since >= until:
        raise ValueError("--since must precede --until")
    stats: dict[str, collections.Counter[str]] = collections.defaultdict(
        collections.Counter
    )
    restores = [0] * 10
    fetch_costs = [0] * 10
    charges: list[int] = []
    extra_preview = 0
    views = 0
    for path in paths:
        past: collections.deque[tuple[float, list[bytes]]] = collections.deque(
            maxlen=WINDOW
        )
        seen = set()
        for ts, s in samples(path, until, since):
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
            if min_tokens and (tokens := count(s)) < min_tokens:
                stats["bypassed"].update(calls=1, source=tokens, shown=tokens, saved=0)
                continue
            mode, v, a, b = render(s, ref, previous=[x[1] for x in past])
            if budget and b > budget:
                v = preview(s, ref, budget, count, CRITICAL)
                cost = count(v)
                extra_preview += b - cost
                mode, b = "preview", cost
            elif not independent:
                ids = visible_fingerprints(s, mode, v, b"")
                if ids:
                    past.appendleft((ts, ids))
            if ref in seen:
                stats["total"]["exact_repeats"] += 1
            seen.add(ref)
            for k in ("total", mode):
                stats[k].update(calls=1, source=a, shown=b, saved=a - b)
            if mode != "raw":
                restores[views % 10] += a
                command_cost = count(f"exactfold get {ref}")
                charges.append(a + command_cost)
                fetch_costs[views % 10] += command_cost
                views += 1
    total = stats["total"]
    for k in ("calls", "source", "shown", "saved", "exact_repeats"):
        total[k] += 0
    command = " | exactfold"
    if independent:
        command += " --independent"
    if budget:
        command += f" -b {budget}"
    pipe_cost = count(command) * total["calls"]
    gross = total["saved"]
    comparisons = [
        gross - pipe_cost - a - b for a, b in zip(restores, fetch_costs, strict=True)
    ]
    sensitivity = {
        **restore_sensitivity(gross - pipe_cost, charges),
        "views": views,
        "ordinary_savings_before_preview": gross - extra_preview,
        "additional_savings_from_partial_views": extra_preview,
        "example_pipe_overhead": pipe_cost,
        "extra_if_all_restored": sum(restores),
        "extra_if_one_in_ten_restored": restores[0],
        "mean_one_in_ten_restore_text": sum(restores) / 10,
        "mean_one_in_ten_get_command": sum(fetch_costs) / 10,
        "mean_net_one_in_ten": sum(comparisons) / 10,
        "min_net_one_in_ten": min(comparisons),
        "max_net_one_in_ten": max(comparisons),
    }
    return {**stats, "sensitivity": sensitivity}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paths", nargs="+")
    parser.add_argument("--since", help="inclusive ISO time with UTC offset")
    parser.add_argument("--until", help="exclusive ISO time with UTC offset")
    parser.add_argument("--min-tokens", type=int, default=0)
    parser.add_argument("--independent", action="store_true")
    parser.add_argument(
        "-b", "--budget", type=int, help="include opt-in partial previews"
    )
    args = parser.parse_args()
    try:
        until = timestamp(args.until) if args.until else None
        since = timestamp(args.since) if args.since else None
        result = replay(
            args.paths,
            until,
            args.min_tokens,
            args.independent,
            since=since,
            budget=args.budget,
        )
    except (ValueError, OSError, Problem) as e:
        parser.error(str(e))
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
