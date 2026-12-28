"""Replay a diagnostic preview followed by a fixed second-read policy.

The public projects supply archived compiler output only. Each first read
replays a failing command that copies the input and exits with status 17.
A caller can see the word preview, never the expected answers. Only that
label triggers another request. All token totals include the CLI text.
"""

import argparse
import collections
import hashlib
import json
import re
import shlex
import tempfile
from pathlib import Path

from compiler_reports import Client, evidence, git, recovered, reports, tokens


def inspect(answer, rows, text):
    if answer == text:
        return set(range(len(rows)))
    label, sep, body = answer.partition("\n")
    if not sep or not label.startswith(("[issues ", "[summary ", "[preview ")):
        raise AssertionError("Unexpected second view")
    if not label.startswith("[preview "):
        label = label.replace("[", "[get · ", 1)
    return recovered(label, body, rows)


def references(answer):
    """Count indirections separately and verify both locality bounds."""
    header, _, body = answer.partition("\n")
    if not header.endswith(" · Lx=Ly identical lines]"):
        return set()
    anchors = {}
    refs = set()
    pos = 0
    for n, line in enumerate(body.splitlines(keepends=True)):
        if ref := re.fullmatch(r"L([0-9]+)=L([0-9]+)\n", line):
            i, j = int(ref[1]) - 1, int(ref[2]) - 1
            if j not in anchors:
                raise AssertionError("Missing or indirect anchor")
            start, at = anchors[j]
            if n - start > 32 or pos - at > 4096:
                raise AssertionError("Distant citation")
            refs.add(i)
        else:
            number, sep, _ = line.partition("|")
            if not sep or not number.isascii() or not number.isdigit():
                raise AssertionError("Missing literal line number")
            anchors[int(number) - 1] = (n, pos)
        pos += len(line.encode())
    if not refs:
        raise AssertionError("Empty citation legend")
    return refs


def evaluate(cli, raw, rows, facts, caps, legacy, zero):
    errors, locations, hints, _, edits = facts
    hits = errors | locations | hints
    key = hashlib.sha256(raw).hexdigest()[:16]
    text = raw.decode()
    price = tokens(text)
    result = collections.defaultdict(collections.Counter)

    def score(name, total, seen, first, refs, extra=0, repeat=0, preview=False):
        result[name].update(
            n=1,
            source=price,
            cost=total,
            second=extra,
            retries=int(extra > 0),
            repeated=repeat,
            complete=int(hits <= seen),
            headings=int(errors <= seen),
            known=len(hits),
            kept=len(hits & seen),
            literal=len((hits & seen) - refs),
            referenced=len(refs),
            uses_references=int(bool(refs)),
            fixes=len(edits),
            retained=sum(a in seen and b in seen for a, b in edits),
            first_pass=int(hits <= first),
            extra_preview=int(preview),
        )

    def run(flags, cap=None):
        answer = cli.invoke(
            *flags, "--", "/bin/sh", "-c", "cat; exit 17", data=raw, status=17
        ).stdout.decode()
        head, body = answer.split("\n", 1)
        count = tokens(answer)
        if key not in head or "exit 17" not in head or (cap and count > cap):
            raise AssertionError("Invalid first reply")
        if not cap and head.startswith("[preview "):
            raise AssertionError("Unexpected unbounded preview")
        price = count + tokens("exactfold " + " ".join(flags) + " -- ")
        return head, recovered(head, body, rows), price, references(answer)

    for mode, radius in [("default", []), ("zero", ["-C", "0"])]:
        _, kept, bill, refs = run(["run", "--issues", *radius])
        score("uncapped/" + mode, bill, kept, kept, refs)
    context = ["-C", "0"] if zero else []
    for cap in caps:
        amount = str(cap)
        label = amount + "/"
        head, shown, cost, initial_refs = run(
            ["run", "--issues", *context, "-b", amount], cap
        )
        score(label + "first", cost, shown, shown, initial_refs)
        strategies = [
            ("full", []),
            ("diagnostics", ["--issues", "-C", "0"]),
            ("remainder", ["--issues", *context, "--after-preview", amount]),
            (
                "second_cap",
                ["--issues", *context, "--after-preview", amount, "-b", amount],
            ),
        ]
        if legacy:
            strategies = strategies[:2]
        for mode, extra in strategies:
            repeat = price2 = 0
            preview = False
            union = shown
            refs = initial_refs
            if head.startswith("[preview "):
                command = ["get", key, *extra]
                answer = cli.invoke(*command).stdout.decode()
                if not extra and answer != text:
                    raise AssertionError("Failed to recover the full report")
                if mode == "second_cap" and tokens(answer) > cap:
                    raise AssertionError("Second budget exceeded")
                more = inspect(answer, rows, text)
                price2 = tokens(shlex.join(["exactfold", *command])) + tokens(answer)
                repeat = len(shown & more)
                union = shown | more
                # A line already given literally needs no indirection.
                refs = (references(answer) - shown) if answer != text else set()
                preview = answer.startswith("[preview ")
            score(
                label + mode, cost + price2, union, shown, refs, price2, repeat, preview
            )
    if cli.invoke("get", key).stdout != raw:
        raise AssertionError("Snapshot changed")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--caps", nargs="+", type=int, default=[240, 400, 800])
    parser.add_argument(
        "--legacy", action="store_true", help="Skip supplements on pre-0.6 builds"
    )
    parser.add_argument(
        "--zero-context",
        action="store_true",
        help="Also request -C 0 on the first capped read",
    )
    args = parser.parse_args()
    if min(args.caps) < 80 or len(set(args.caps)) != len(args.caps):
        parser.error("Use distinct budgets of at least 80")
    frozen = Path(__file__).resolve().parent.parent / "measurements-0.5.1.json"
    manifest = json.loads(frozen.read_text())
    aggregate = collections.defaultdict(collections.Counter)
    projects = {}
    skipped = collections.Counter()
    with tempfile.TemporaryDirectory() as work:
        cli = Client(args.binary, Path(work))
        for group, source in manifest["compiler"].items():
            for project in source["projects"]:
                name = project["repository"].split("/")[-1]
                rev = project["revision"]
                if not re.fullmatch(
                    r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", name
                ) or not re.fullmatch(r"[0-9a-f]{40,64}", rev):
                    raise ValueError("Invalid pinned project")
                repo = args.root / name
                if git(repo, "rev-parse", rev + "^{commit}").decode().strip() != rev:
                    raise ValueError("Missing pinned revision")
                results = collections.defaultdict(collections.Counter)
                for raw in reports(repo, rev):
                    try:
                        text = raw.decode()
                    except UnicodeDecodeError:
                        skipped["encoding"] += 1
                        continue
                    rows = text.splitlines()
                    facts = evidence(rows)
                    if not facts[0]:
                        skipped["no_heading"] += 1
                        continue
                    if not cli.accepts(raw, tokens(text)):
                        skipped["refused"] += 1
                        continue
                    scores = evaluate(
                        cli, raw, rows, facts, args.caps, args.legacy, args.zero_context
                    )
                    for key, data in scores.items():
                        results[key].update(data)
                        aggregate[key].update(data)
                projects[name] = {"group": group, "revision": rev, "measures": results}
    print(
        json.dumps(
            {
                "version": cli.version,
                "encoding": "o200k_base",
                "context": 0 if args.zero_context else 2,
                "legacy": args.legacy,
                "projects": projects,
                "measures": aggregate,
                "excluded": skipped,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
