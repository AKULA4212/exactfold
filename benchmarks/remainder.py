"""Rebuild full files from a plain preview and the verified remainder.

Only the two displayed strings are available to the decoder. Compare the
result byte for byte with the input, then confirm ordinary snapshot recall.
Charge command text and the two responses. The extra verification reads
are excluded from the modeled totals. This is a deliberate full reread
after every eligible preview, not a prediction of user behavior.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import re
import tempfile
from pathlib import Path

from ordinary import Client, manifests, payloads, tokens


def rows(s):
    # Split on LF only. Retain CR, empty records, and a missing final LF.
    pieces = s.split("\n")
    return [v + "\n" for v in pieces[:-1]] + (pieces[-1:] if pieces[-1] else [])


def numbered(row):
    pos, sep, body = row.partition("|")
    if not sep or not pos.isascii() or not pos.isdigit():
        raise AssertionError("Expected a decimal line number")
    return int(pos), body


def restore(display, remaining, cap, context=2):
    """Reply 2 takes precedence where reply 1 contained only a fragment."""
    first = iter(rows(display))
    preview = re.match(r"^\[preview (\d+)/(\d+)\b", next(first))
    assert preview
    n, size = map(int, preview.groups())
    parts = {}
    for line in first:
        i, value = numbered(line)
        assert 1 <= i <= size and i not in parts
        parts[i] = value
    assert len(parts) == n
    second = iter(rows(remaining))
    label = next(second)
    if label == "[full]\n":
        literal = list(second)
        assert len(literal) == size
        return "".join(literal), size, size, n
    header = re.fullmatch(
        rf"\[rest (\d+)/{size}"
        r"( · retained rows use CRLF)?( · N\+\| replaces final … on line N)?\]\n",
        label,
    )
    assert header
    expected = int(header[1])
    retained = set(parts)
    joins = 0
    replaced = 0
    received = 0
    previous = 0
    for line in second:
        match = re.fullmatch(r"\[L(\d+):(\d+)\]\n", line)
        if match:
            start, end = map(int, match.groups())
            assert end - start >= 2
            # The payload may look just like a range label.
            block = [(i, next(second)) for i in range(start, end + 1)]
        elif join := re.match(r"^(\d+)\+\|", line):
            i = int(join[1])
            assert header[3] and parts[i].endswith("…\n")
            block = [(i, parts[i][:-2] + line[join.end() :])]
            joins += 1
        else:
            block = [numbered(line)]
        for i, value in block:
            retained.discard(i)
            assert previous < i <= size
            previous = i
            replaced += int(i in parts)
            received += 1
            parts[i] = value
    assert received == expected and len(parts) == size
    assert bool(joins) == bool(header[3])
    if header[2]:
        assert retained
        for i in retained:
            assert parts[i].endswith("\n")
            parts[i] = parts[i][:-1] + "\r\n"
    return "".join(parts[i] for i in range(1, size + 1)), size, received, replaced


def compare(call, data, cap, initial, next_cap=None):
    raw = data.encode()
    first = initial.decode()
    n = tokens(first)
    if n > cap:
        raise AssertionError("Preview exceeds budget")
    stats = collections.Counter(inputs=1)
    if initial == raw or not first.startswith("[preview "):
        stats["no_preview"] += 1
        return stats
    key = hashlib.sha256(raw).hexdigest()[:16]
    header = first.partition("\n")[0]
    assert key in header
    if first.startswith("[preview git ") or "JSON --pointer" in header:
        stats["structured"] += 1
        return stats
    flags = ["get", key, "--after-preview", str(cap)]
    rest = call(flags).decode()
    rebuilt, lines, shown, repeated = restore(first, rest, cap)
    if tokens(rest) > tokens("[full]\n" + data):
        raise AssertionError("Labeled full response is shorter")
    if rebuilt.encode() != raw:
        raise AssertionError("Two-response reconstruction failed")
    if call(["get", key]) != raw:
        raise AssertionError("Full recovery failed")
    if next_cap is not None:
        limited = call([*flags, "-b", str(next_cap)]).decode()
        if tokens(limited) > next_cap:
            raise AssertionError("Follow-up exceeds budget")
        if tokens(rest) <= next_cap:
            assert limited == rest
        else:
            assert limited.startswith("[preview ") and key in limited.partition("\n")[0]
        assert call(flags).decode() == rest
    cost = tokens(data)
    baseline = cost + tokens(f"exactfold get {key}")
    proposed = tokens(rest) + tokens("exactfold " + " ".join(flags))
    stats.update(
        eligible=1,
        full_fallback=int(rest.startswith("[full]\n")),
        source=cost,
        first=n + tokens(f" | exactfold -b {cap}"),
        full=baseline,
        remainder=proposed,
        smaller=int(proposed < baseline),
        larger=int(proposed > baseline),
        clipped=int("clipped " in header),
        lines=lines,
        sent_again_or_missing=shown,
        repeated=repeated,
        kept_from_first=lines - shown,
        continued=int("N+|" in rest.partition("\n")[0]),
        crlf=int("retained rows use CRLF" in rest.partition("\n")[0]),
    )
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--manifest", type=Path, default=Path(__file__).with_name("ten-projects.json")
    )
    parser.add_argument("-b", "--budget", type=int, default=400)
    parser.add_argument("--next-cap", type=int, help="Also verify a capped follow-up")
    args = parser.parse_args()
    if args.budget < 80 or (args.next_cap is not None and args.next_cap < 80):
        parser.error("Budget must be at least 80")
    total = collections.Counter()
    excluded = collections.Counter()
    groups = collections.defaultdict(collections.Counter)
    projects = {}
    with tempfile.TemporaryDirectory() as work:
        cli = Client(args.binary, Path(work))
        for name, revision in manifests(args.manifest):
            cli.invoke("purge")
            stats = collections.Counter()
            for group, text in payloads(args.root / name, revision, excluded):
                raw = text.encode()
                if not cli.accepts(raw, tokens(text)):
                    excluded["refused"] += 1
                    continue
                initial = cli.invoke("-b", str(args.budget), data=raw)
                result = compare(
                    lambda flags: cli.invoke(*flags),
                    text,
                    args.budget,
                    initial,
                    args.next_cap,
                )
                groups[group].update(result)
                stats.update(result)
                total.update(result)
            projects[name] = {"revision": revision, "totals": stats}
    print(
        json.dumps(
            {
                "version": cli.version,
                "budget": args.budget,
                "next_cap": args.next_cap,
                "totals": total,
                "categories": groups,
                "projects": projects,
                "excluded": excluded,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
