"""Run deterministic public examples. Does not read your files or use a model."""

import argparse
import json
import random
from collections import Counter

from _exactfold_budget import preview
from exactfold import CRITICAL, count, digest, lines_of, render


def examples():
    yield "short", "service ready\n", {}, "ready"
    yield (
        "log",
        "OK health\n" * 150 + "ERROR E104\n" + "OK health\n" * 150,
        {},
        "ERROR E104",
    )
    obj = [
        {"sensor_id": i, "temperature_c": 18 + i % 7, "online": i != 24}
        for i in range(90)
    ]
    yield "json", json.dumps(obj, separators=(",", ":")), {}, "[24,21,false]"
    rows = "".join(f"{i} enabled={i % 3} slot={i * 7}\n" for i in range(100))
    yield "numeric", rows, {}, "98 2 686"
    varied = "".join(
        f"{chr(65 + i % 26)} {line}" for i, line in enumerate(rows.splitlines(True))
    )
    yield "mixed", varied, {}, "98 enabled=2 slot=686"
    ref = digest(rows.encode())
    yield (
        "watch",
        rows.replace("slot=686", "slot=-41"),
        {"old": (ref, rows)},
        "+98 enabled=2 slot=-41",
    )
    large = "".join(
        f"{i} state=ready type=worker amount={i * 13} partition=/cache/mock/ id=123\n"
        for i in range(12000)
    )
    updated = large.replace("amount=26 ", "amount=-26 ").replace(
        "amount=130000 ", "amount=130001 "
    )
    yield "sparse", updated, {"old": (digest(large.encode()), large)}, "amount=130001 "
    packed = json.dumps(
        [{"worker_id": n, "active": True, "region": "EU"} for n in range(12000)],
        separators=(",", ":"),
    )
    changed = packed.replace(
        '"worker_id":7321,"active":true', '"worker_id":7321,"active":false'
    )
    yield "single-line", changed, {"old": (digest(packed.encode()), packed)}, "false"
    code = "".join(f"def calc_{i}(x):\n    return x * {i}\n\n" for i in range(50))
    yield "symbol", code, {"symbol": "calc_29"}, "return x * 29"
    yield "search", rows, {"q": ["slot=686"], "c": 1}, "slot=686"


def run():
    print("case         mode               input   shown   delta  restore-all")
    for name, s, opts, needle in examples():
        ref = digest(s.encode())
        mode, out, a, b = render(s, ref, **opts)
        if needle not in out or b != count(out):
            raise ValueError(f"{name} example lost its check value")
        if name == "sparse" and "amount=-26 " not in out:
            raise ValueError("first sparse edit missing")
        if name == "single-line" and (
            mode != "inline diff" or "true" not in out or "7321" not in out
        ):
            raise ValueError("one side of the change is missing")
        extra = a if mode != "raw" else 0
        print(f"{name:12} {mode:17} {a:6} {b:7} {a - b:7} {b + extra:12}")


def logs(n):
    """Four ground-truth facts, including one invisible to a pattern matcher."""
    rows = []
    rng = random.Random(137 + n)
    size = rng.randint(150, 310)
    for i in range(size):
        if i % 7 == 0:
            rows.append(f"worker {i % 9} WARNING queue contention, retry {i}\n")
        else:
            rows.append(
                f"client {i % 19} request {rng.randrange(10000)} stage {rng.choice(['start', 'plan', 'read', 'write', 'close'])} elapsed={rng.randrange(900)}ms\n"
            )
    k = rng.randrange(1, size)
    j = rng.choice([z for z in range(size) if abs(z - k) > 3])
    markers = [
        "FATAL volume could not mount",
        "dependency=storage-unit-915",
        "ticket=QA-7294",
        "elapsed=99999ms",
    ]
    rows[k] = f"job-{n} {markers[0]}\n"
    rows[k - 1] = f"job-{n} {markers[1]} pending\n"
    rows[j] = f"request {j} completed {markers[2]}\n"
    q = rng.choice(
        [i for i in range(size) if i not in (k, k - 1, j) and "elapsed=" in rows[i]]
    )
    rows[q] = rows[q].split("elapsed=")[0] + markers[3] + "\n"
    # Negative control: a randomly chosen ordinary line. Its shape and
    # numeric values give the filter no special reason to show it.
    choice = rng.choice(
        [z for z in range(size) if z not in (k, k - 1, j, q) and "elapsed=" in rows[z]]
    )
    markers.append(rows[choice].rstrip("\n"))
    return "".join(rows), markers


def edges(text, limit):
    """First and last complete lines, splitting the token allowance in half."""
    lines = lines_of(text)
    sides = []
    for group in (lines, reversed(lines)):
        part = []
        size = 0
        for line in group:
            size += count(line)
            if size > limit // 2:
                break
            part.append(line)
        sides.append(part)
    out = "".join(sides[0] + sides[1][::-1])
    if count(out) > limit:
        raise ValueError("unexpected edge cost")
    return out


def evaluate(n, limit, seed=0):
    """Count exact strings present, not whether an LLM answers correctly."""
    scores: Counter[tuple[str, str]] = Counter()
    for i in range(seed, seed + n):
        s, markers = logs(i)
        ref = digest(s.encode())
        _, v, _, b = render(s, ref)
        normal = v if b <= limit else preview(s, ref, limit, count, CRITICAL)
        # A query has privileged information. This measures a follow-up when
        # the caller already knows four search terms, not anomaly detection.
        q = [markers[0], markers[2], markers[3], markers[4]]
        result = render(s, ref, q=q, c=1)
        query = (
            result[1]
            if result[-1] <= limit
            else preview(s, ref, limit, count, CRITICAL, q=q, c=1)
        )
        for k, view in [
            ("edges", edges(s, limit)),
            ("preview", normal),
            ("known query", query),
        ]:
            if count(view) > limit:
                raise ValueError("unexpected preview cost")
            scores[k, "shown"] += count(view)
            for label, needle in zip(
                ("fatal", "preceding", "ticket", "number", "ordinary"),
                markers,
                strict=True,
            ):
                scores[k, label] += int(needle in view)
    return {
        k: [
            scores[k, arg]
            for arg in ("fatal", "preceding", "ticket", "number", "ordinary", "shown")
        ]
        for k in ("edges", "preview", "known query")
    }


def quality(limit, seed):
    trials = 40
    print(f"Literal visibility across {trials} generated reports, cap {limit} tokens")
    print(
        "method         failure  preceding  rare row  numeric-only  ordinary  mean tokens"
    )
    for name, (fails, adjacent, rare, spike, ordinary, total) in evaluate(
        trials, limit, seed
    ).items():
        print(
            f"{name:14} {fails:7} {adjacent:10} {rare:9} {spike:13} {ordinary:9} {total / trials:12.1f}"
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--quality",
        action="store_true",
        help="measure literal retention on generated reports",
    )
    parser.add_argument(
        "--budget", type=int, default=200, help="text tokens per quality sample"
    )
    parser.add_argument(
        "--seed", type=int, default=0, help="starting offset for generated reports"
    )
    args = parser.parse_args()
    if args.budget < 80:
        parser.error("--budget must be at least 80")
    if args.quality:
        quality(args.budget, args.seed)
    else:
        run()
