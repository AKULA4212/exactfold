"""Follow a known line to the complete Python definition containing it.

Use Git objects, Python's parser, and two local CLIs in separate temporary
stores. No source from a measured project is imported. Both sides start with
the same saved file. Charge the exact command and response text for each
read. The optional outline reuse figure assumes a perfect per-file cache.
"""

from __future__ import annotations

import argparse
import ast
import collections
import hashlib
import itertools
import json
import re
import tempfile
import warnings
from pathlib import Path

from compiler_reports import Client, git, tokens


def targets(repo, revision, *, depth):
    """First nonblank added line per modified hunk. Exclude new files and deletions."""
    history = (
        git(
            repo,
            "rev-list",
            "--first-parent",
            "--max-count=" + str(depth + 1),
            revision,
        )
        .decode("ascii")
        .splitlines()
    )
    assert len(history) == depth + 1 and history[0] == revision
    for new, old in itertools.pairwise(history):
        patch = git(
            repo,
            "diff",
            "--diff-filter=M",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--no-indent-heuristic",
            "--full-index",
            "--diff-algorithm=myers",
            "-U0",
            old,
            new,
            "--",
            "*.py",
        )
        oid = None
        at = None
        for line in patch.split(b"\n"):
            if line.startswith(b"diff --git "):
                oid = None
                at = None
            elif m := re.match(rb"^index [a-f0-9]{40}\.\.([a-f0-9]{40})(?: |$)", line):
                oid = m[1].decode("ascii")
            elif m := re.match(rb"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", line):
                at = int(m[1]) if m[2] != b"0" else None
            elif at and oid and line.startswith(b"+"):
                if line[1:].strip():
                    yield oid, at
                    at = None
                else:
                    at += 1


def index(s):
    tree = ast.parse(s)
    items = []

    def visit(node, prefix):
        nested = prefix
        if isinstance(node, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            first = min([node.lineno] + [x.lineno for x in node.decorator_list])
            nested = (*prefix, node.name)
            items.append(
                (first, node.end_lineno, ".".join(nested), node.__class__.__name__)
            )
        for child in ast.iter_child_nodes(node):
            visit(child, nested)

    visit(tree, ())
    return items


def read(client, key, *args):
    command = ("get", key, *args)
    result = client.invoke(*command).stdout.decode()
    return tokens("exactfold " + " ".join(command)) + tokens(result), result


def remainder(client, key, rows, bounds, header, body):
    """Use only the printed hint. Verify disjointness and every returned byte."""
    first, point, last = bounds
    match = re.search(r" · L(\d+)-(\d+) at \d+ · rest ([0-9,:]+) · ", header)
    if not match:
        return None
    lo, hi = int(match[1]), int(match[2])
    assert first <= lo <= point <= hi <= last
    assert body == "".join(rows[lo - 1 : hi])
    cost, answer = read(client, key, match[3])
    spans = [(a, b) for a, b in [(first, lo - 1), (hi + 1, last)] if a <= b]
    assert len(spans) in {1, 2}
    expected = ""
    for a, b in spans:
        if len(spans) > 1:
            block = str(a) if a == b else f"{a}:{b}"
            expected += f"[L{block}]\n"
        expected += "".join(rows[a - 1 : b])
    assert answer == expected
    return cost


def measure(repo, revision, depth, old, new, cap):
    jobs = collections.defaultdict(list)
    totals = collections.Counter()
    for oid, line in targets(repo, revision, depth=depth):
        jobs[oid].append(line)
        totals["edits"] += 1
    for oid, where in jobs.items():
        raw = git(repo, "cat-file", "blob", oid)
        if len(raw) > 4194304:
            totals["large"] += len(where)
            continue
        try:
            src = raw.decode()
            with warnings.catch_warnings():
                warnings.simplefilter("ignore")
                items = index(src)
        except (UnicodeError, ValueError, TypeError, SyntaxError, RecursionError):
            totals["parse"] += len(where)
            continue
        if not old.accepts(raw, tokens(src)) or not new.accepts(raw, tokens(src)):
            totals["refused"] += len(where)
            continue
        key = hashlib.sha256(raw).hexdigest()[:16]
        rows = [s + "\n" for s in src.split("\n")]
        rows[-1] = rows[-1][:-1]
        if not rows[-1]:
            rows.pop()
        for client in (old, new):
            assert key in client.invoke("save", data=raw).stdout.decode()
            full, body = read(client, key)
            assert body == src
        cached = None
        seen = []
        for line in where:
            sections = [q for q in items if q[0] <= line <= q[1]]
            point = ("--at", str(line))
            cost, out = read(new, key, *point)
            title, separator, got = out.partition("\n")
            assert key in title and separator
            if not sections:
                assert "line only" in title and got == rows[line - 1]
                totals.update(module=1, module_cost=cost)
                continue
            if cached is None:
                cached, outline = read(old, key, "--outline")
                totals.update(files=1, once=cached)
            a, b, name, kind = sections[-1]
            word = "class" if kind == "ClassDef" else "def"
            assert f"{a}-{b} {word} {name}\n" in outline
            expected = "".join(rows[a - 1 : b])
            assert got == expected and f" L{a}-{b} {name} " in title
            direct, text = read(old, key, f"{a}:{b}")
            assert text == expected
            start = max(1, line - 20)
            end = min(len(rows), line + 20)
            window, context = read(old, key, f"{start}:{end}")
            assert context == "".join(rows[start - 1 : end])
            overview, partial = read(new, key, *point, "-b", str(cap))
            assert tokens(partial) <= cap
            header, sep, shown = partial.partition("\n")
            assert sep and key in header
            preview = header.startswith("[preview ")
            follow = 0
            if not preview:
                assert shown == expected
            else:
                extra = remainder(new, key, rows, (a, line, b), header, shown)
                if extra is None:
                    follow = cost
                    totals.update(repeated=1)
                else:
                    follow = extra
                    totals.update(disjoint=1)
                if "clipped at " not in header:
                    assert shown in expected and rows[line - 1] in shown
            if not any(start <= a and b <= end for start, end in seen):
                # Optimistic reuse on both sides. A full definition already
                # present in a previous response is not read again.
                seen.append((a, b))
                totals.update(
                    fresh=1,
                    reuse_at=cost,
                    reuse_ranges=direct,
                    reuse_capped=overview + follow,
                )
            totals.update(
                n=1,
                full=full,
                oracle=direct,
                outline=cached,
                two_calls=cached + direct,
                at=cost,
                smaller=int(cost < cached + direct),
                window=window,
                window_complete=int(start <= a and end >= b),
                bigger_than_raw=int(cost >= full),
                capped=overview,
                previews=int(preview),
                clipped=int("clipped at " in header),
                capped_then_rest=overview + follow,
                capped_then_full_selection=overview + cost * int(preview),
                capped_then_range=overview + direct * int(preview),
                nested=int(len(sections) > 1),
                reused_name=int(sum(n == name for _, _, n, _ in items) > 1),
            )
    assert totals["edits"] == sum(
        totals[k] for k in ("large", "parse", "refused", "module", "n")
    )
    totals["outline_once_plus_ranges"] = totals["once"] + totals["oracle"]
    totals["reuse_outline_plus_ranges"] = totals["once"] + totals["reuse_ranges"]
    return totals


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--depth", type=int, default=120)
    parser.add_argument("--cap", type=int, default=400)
    opts = parser.parse_args()
    if opts.depth < 1 or opts.cap < 80:
        parser.error("Use a positive history depth and a preview cap of at least 80.")
    commits = {}
    for file in ("ten-projects.json", "additional-projects.json"):
        commits.update(
            json.loads(Path(__file__).with_name(file).read_text())["projects"]
        )
    total = collections.Counter()
    projects = {}
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        old = Client(opts.old, Path(a))
        new = Client(opts.new, Path(b))
        for name in ("requests", "flask", "click", "pytest", "black", "pydantic"):
            rev = commits[name]["commit"]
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
