"""Verify every signed edit in ExactFold's context-free Git review view."""

import argparse
import collections
import hashlib
import json
import re
import tempfile
from pathlib import Path

import tiktoken
from patches import Runner, history

ENC = tiktoken.get_encoding("o200k_base")
NO_LF = r"\ No newline at end of file"


def tokens(text):
    return len(ENC.encode_ordinary(text))


def reference(section):
    """Walk the original hunk coordinates without using the CLI parser."""
    pending = None
    editing = False
    points = {}
    for line in section:
        if line.startswith("@@ "):
            head = re.match(r"^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@", line)
            assert head
            points = {"-": int(head[1]), "+": int(head[2])}
            editing = True
            pending = None
        elif editing:
            if line == NO_LF:
                if pending:
                    yield pending, NO_LF
                continue
            if line.startswith(" "):
                points["-"] += 1
                points["+"] += 1
                pending = None
            else:
                op = line[0]
                pending = points[op]
                yield pending, line
                points[op] += 1


def shown(section):
    points = {}
    pending = None
    for line in section:
        if line.startswith("@@"):
            assert re.fullmatch(r"@@(?: -\d+)?(?: \+\d+)?", line)
            points = {p[0]: int(p[1:]) for p in line.split()[1:]}
            assert points
            pending = None
        elif line == NO_LF:
            assert pending
            yield pending, NO_LF
        else:
            op = line[0]
            pending = points[op]
            yield pending, line
            points[op] += 1


def check(source, view, ident):
    raw = source.split("\n")[:-1]
    result = view.split("\n")
    assert result.pop() == ""
    assert result.pop(0) == f"[git changes · no context · exactfold get {ident}]"
    starts = [i for i, row in enumerate(raw) if row.startswith("diff --git ")]
    blocks = [i for i, row in enumerate(result) if row.startswith("L")]
    assert len(starts) == len(blocks) and starts[0] == blocks[0] == 0
    count = 0
    for j, (lo, at) in enumerate(zip(starts, blocks, strict=True)):
        hi = starts[j + 1] if j + 1 < len(starts) else len(raw)
        stop = blocks[j + 1] if j + 1 < len(blocks) else len(result)
        title = result[at]
        lead = f"L{lo + 1}:{hi} "
        assert title.startswith(lead)
        name, end = json.JSONDecoder().raw_decode(title[len(lead) :])
        assert raw[lo] in (f"diff --git a/{name} b/{name}", f"diff --git {name}")
        expected = list(reference(raw[lo:hi]))
        assert expected == list(shown(result[at + 1 : stop]))
        edits = [row for _, row in expected if row != NO_LF]
        count += len(edits)
        removed = sum(x.startswith("-") for x in edits)
        details = f" -{removed} +{len(edits) - removed}"
        for row in raw[lo + 1 : hi]:
            if row.startswith(("--- ", "@@ ")):
                break
            if not row.startswith("index "):
                details += " · " + json.dumps(row, ensure_ascii=False)
        assert title[len(lead) + end :] == details
    return len(starts), count


def evaluate(case, tool, stats):
    source = case.raw.decode()
    ident = hashlib.sha256(case.raw).hexdigest()[:16]
    command = tool.call("--changes", raw=case.raw)
    if command.returncode == 2 and b"complete uncolored Git patch" in command.stderr:
        stats.update(unsupported=1)
        return
    command.check_returncode()
    assert tool.call("get", ident).stdout == case.raw
    assert tool.call("get", ident, "--changes").stdout == command.stdout
    view = command.stdout.decode()
    files, edits = check(source, view, ident)
    goals = len(case.targets)
    hits = case.score(view)[1]
    assert goals == hits
    pipe = tokens(" | exactfold --changes")
    first = tokens(view) + pipe
    stats.update(
        patches=1,
        files=files,
        edits=edits,
        hits=hits,
        source=tokens(source),
        zero=case.zero_context,
        shown=tokens(view),
        pipe=pipe,
        total=first,
        cheaper_than_source=int(first < tokens(source)),
        cheaper_than_zero=int(first < case.zero_context),
        under400=int(tokens(view) <= 400),
        under800=int(tokens(view) <= 800),
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("repositories", type=Path, nargs="+")
    parser.add_argument("--commits", type=int, default=100)
    args = parser.parse_args()
    if args.commits < 1:
        parser.error("Use a positive number of commits")
    with tempfile.TemporaryDirectory() as work:
        tool = Runner(args.binary, Path(work) / "test")
        stats = collections.Counter()
        for repo in args.repositories:
            for case in history(repo, args.commits, ENC, stats):
                if tool.preview(case, 400, ENC) is None:
                    stats.update(excluded_by_guard=1)
                    continue
                evaluate(case, tool, stats)
        if not stats["patches"]:
            parser.error("No verified patches")
        print(json.dumps(stats, sort_keys=True))


if __name__ == "__main__":
    main()
