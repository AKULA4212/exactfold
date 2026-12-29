"""Measure multi-location reads against 0.6 one-location reads.

Use the same pinned Python history and independent AST as coordinates.py.
Group first edited lines by resulting blob. Verify every byte at its original
line. Include command text, receipts when needed and failures under the cap.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import re
import tempfile
import warnings
from pathlib import Path

from compiler_reports import Client, git, tokens
from coordinates import index, read, targets

PROJECTS = ("requests", "flask", "click", "pytest", "black", "pydantic")


def line_set(rows, text):
    """Parse only generated labels, advancing by the specified source length."""
    kept = set()
    last = 0
    while text:
        label, sep, body = text.partition("\n")
        m = re.fullmatch(r"\[L(\d+)(?::(\d+))?(?: line only)?\]", label)
        if not m and (single := re.match(r"^(\d+)\|", text)):
            i = int(single[1])
            assert last < i <= len(rows)
            marked = single[0] + rows[i - 1]
            assert text.startswith(marked)
            text = text[len(marked) :]
            kept.add(i)
            last = i
            continue
        assert sep and m
        a, b = int(m[1]), int(m[2] or m[1])
        assert last < a <= b <= len(rows)
        expected = "".join(rows[a - 1 : b])
        assert body.startswith(expected)
        text = body[len(expected) :]
        kept.update(range(a, b + 1))
        last = b
    return kept


def check_remaining(client, key, rows, hint):
    fee, answer = read(client, key, hint)
    if "," in hint:
        return fee, line_set(rows, answer)
    a, _, b = hint.partition(":")
    lo, hi = int(a), int(b or a)
    assert answer == "".join(rows[lo - 1 : hi])
    return fee, set(range(lo, hi + 1))


def measure_group(counts, old, new, key, rows, tree, where, cap):
    want = set()
    single = reused = 0
    for line in where:
        match = [node for node in tree if node[0] <= line <= node[1]]
        a, b = match[-1][:2] if match else (line, line)
        fee, answer = read(old, key, "--at", str(line))
        header, sep, body = answer.partition("\n")
        assert sep and key in header and body == "".join(rows[a - 1 : b])
        single += fee
        span = set(range(a, b + 1))
        if not span <= want:
            reused += fee
        want |= span
        counts["module_rows"] += int(not match)
    arg = ",".join(map(str, where))
    fee, answer = read(new, key, "--at", arg)
    header, sep, body = answer.partition("\n")
    assert sep and key in header and line_set(rows, body) == want
    counts.update(
        groups=1,
        points=len(where),
        source_rows=len(want),
        single=single,
        single_with_reuse=reused,
        batched=fee,
        smaller=int(fee < single),
        beats_reuse=int(fee < reused),
        raw=tokens("exactfold get " + key) + tokens("".join(rows)),
    )
    args = ("get", key, "--at", arg, "-b", str(cap))
    result = new.invoke(*args, status=None)
    initial = tokens("exactfold " + " ".join(args))
    if result.returncode:
        assert result.returncode == 2 and not result.stdout
        assert b"budget" in result.stderr.lower()
        counts.update(
            refused_cap=1, paged=initial + tokens(result.stderr.decode()) + fee
        )
        return
    answer = result.stdout.decode()
    assert tokens(answer) <= cap
    initial += tokens(answer)
    title, sep, body = answer.partition("\n")
    assert sep and key in title
    shown = line_set(rows, body)
    assert set(where) <= shown <= want
    if not title.startswith("[preview "):
        assert shown == want
        counts.update(complete=1, paged=initial)
    elif m := re.search(r" · rest ([0-9,:]+) · ", title):
        extra, rest = check_remaining(new, key, rows, m[1])
        assert not shown & rest and shown | rest == want
        counts.update(rest=1, paged=initial + extra)
    else:
        counts.update(repeated=1, paged=initial + fee)


def measure(repo, revision, depth, old, new, cap):
    jobs = collections.defaultdict(set)
    counts = collections.Counter()
    for oid, line in targets(repo, revision, depth=depth):
        jobs[oid].add(line)
        counts["edits"] += 1
    counts["duplicates"] = counts["edits"] - sum(map(len, jobs.values()))
    for oid, lines in jobs.items():
        if len(lines) < 2:
            counts["singleton"] += 1
            continue
        raw = git(repo, "cat-file", "blob", oid)
        if len(raw) > 4194304:
            counts["large"] += len(lines)
            continue
        try:
            src = raw.decode()
            with warnings.catch_warnings():
                warnings.simplefilter("ignore")
                tree = index(src)
        except (UnicodeError, ValueError, TypeError, SyntaxError, RecursionError):
            counts["parse"] += len(lines)
            continue
        if not old.accepts(raw, tokens(src)) or not new.accepts(raw, tokens(src)):
            counts["refused"] += len(lines)
            continue
        rows = [s + "\n" for s in src.split("\n")]
        rows[-1] = rows[-1][:-1]
        if not rows[-1]:
            rows.pop()
        key = hashlib.sha256(raw).hexdigest()[:16]
        for client in (old, new):
            assert key in client.invoke("save", data=raw).stdout.decode()
            assert client.invoke("get", key).stdout == raw
        points = sorted(lines)
        for offset in range(0, len(points), 64):
            group = points[offset : offset + 64]
            if len(group) == 1:
                counts["singleton"] += 1
                break
            measure_group(counts, old, new, key, rows, tree, group, cap)
    assert counts["edits"] == sum(
        counts[k]
        for k in ("duplicates", "singleton", "points", "refused", "parse", "large")
    )
    assert counts["groups"] == sum(
        counts[k] for k in ("refused_cap", "complete", "rest", "repeated")
    )
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--depth", type=int, default=120)
    parser.add_argument("--cap", type=int, default=400)
    opts = parser.parse_args()
    if opts.depth < 1 or opts.cap < 80:
        parser.error("Use positive history depth and a preview cap of at least 80.")
    revisions = json.loads(Path(__file__).with_name("projects-0.6.json").read_text())[
        "projects"
    ]
    total = collections.Counter()
    projects = {}
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        old, new = Client(opts.old, Path(a)), Client(opts.new, Path(b))
        for name in PROJECTS:
            rev = revisions[name]["commit"]
            result = measure(opts.root / name, rev, opts.depth, old, new, opts.cap)
            projects[name] = {"revision": rev, "totals": result}
            total.update(result)
    print(
        json.dumps(
            {
                "old": old.version,
                "new": new.version,
                "depth": opts.depth,
                "cap": opts.cap,
                "projects": projects,
                "totals": total,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
