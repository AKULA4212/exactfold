"""Replay a manifest's Git history as original files and compact JSON exports."""

from __future__ import annotations

import argparse
import hashlib
import itertools
import json
import os
import re
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

import tiktoken
import tomllib

ENC = tiktoken.get_encoding("o200k_base")


def count(text: str):
    return len(ENC.encode_ordinary(text))


def source_id(text: str):
    return hashlib.sha256(text.encode()).hexdigest()[:16]


def history(repo, file, size):
    def git(*args):
        return subprocess.run(
            ["git", "--no-pager", *args],
            env={
                "PATH": os.defpath,
                "LC_ALL": "C",
                "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_TERMINAL_PROMPT": "0",
                "GIT_NO_LAZY_FETCH": "1",
            },
            cwd=repo,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            timeout=30,
            check=True,
        ).stdout

    revisions = (
        git("rev-list", "--first-parent", f"--max-count={size + 1}", "HEAD")
        .decode()
        .splitlines()
    )
    assert len(revisions) == size + 1
    versions = (
        git("cat-file", "blob", f"{commit}:{file}").decode("utf-8")
        for commit in revisions
    )
    for new, old in itertools.pairwise(versions):
        if new != old:
            yield old, new


def compact(data, file):
    parsed = (json.loads if file.endswith(".json") else tomllib.loads)(data)
    return (
        json.dumps(parsed, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        + "\n"
    )


def apply_inline(old: str, display: str):
    """Independent decoder. Validate every old fragment before replacing."""
    body = display.split("\n")
    assert body[1] == f"--- {source_id(old)}" and body[2] == "+++ current"
    assert body[-1] == "" and len(body[4:-1]) % 3 == 0
    pieces = old.split("\n")
    lines = [x + "\n" for x in pieces[:-1]] + ([pieces[-1]] if pieces[-1] else [])
    replacements = []
    for i in range(4, len(body) - 1, 3):
        m = re.fullmatch(r"L([1-9]\d*) C([1-9]\d*)", body[i])
        assert m and body[i + 1].startswith("- ") and body[i + 2].startswith("+ ")
        line, col = int(m[1]) - 1, int(m[2]) - 1
        left, right = (json.loads(v[2:]) for v in body[i + 1 : i + 3])
        assert lines[line][col : col + len(left)] == left and col <= len(lines[line])
        if replacements:
            prev, start, before, _ = replacements[-1]
            assert prev < line or (prev == line and start + len(before) <= col)
        replacements.append((line, col, left, right))
    assert replacements
    for line, col, left, right in reversed(replacements):
        lines[line] = lines[line][:col] + right + lines[line][col + len(left) :]
    return "".join(lines), len(replacements)


def apply_unified(old: str, display: str):
    """Apply LF-delimited hunks with checked coordinates and exact old bytes."""
    lines = old.split("\n")
    lines = [x + "\n" for x in lines[:-1]] + ([lines[-1]] if lines[-1] else [])
    wire = display.split("\n")
    assert wire[1:3] == [f"--- {source_id(old)}", "+++ current"]
    cursor = 0
    i = 3
    result = []
    while i < len(wire) and wire[i].startswith("@@ "):
        match = re.fullmatch(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", wire[i])
        assert match
        start, n, after, m = (int(x or "1") for x in match.groups())
        a = start - int(n > 0)
        b = after - int(m > 0)
        assert cursor <= a <= len(lines)
        result.extend(lines[cursor:a])
        assert len(result) == b
        i += 1
        cursor = a
        while cursor < a + n or len(result) < b + m:
            row = wire[i]
            i += 1
            assert row and row[0] in " +-"
            piece = row[1:] + "\n"
            if i < len(wire) and wire[i] == r"\ No newline at end of file":
                piece = piece[:-1]
                i += 1
            if row[0] != "+":
                assert cursor < a + n and lines[cursor] == piece
                cursor += 1
            if row[0] != "-":
                assert len(result) < b + m
                result.append(piece)
        assert cursor == a + n and len(result) == b + m
    assert i > 3 and all(not row for row in wire[i:])
    return "".join(result + lines[cursor:])


def run(binary: Path, pairs):
    with tempfile.TemporaryDirectory() as td:

        def cli(args, data=""):
            proc = subprocess.run(
                [binary, *args],
                input=data.encode(),
                check=False,
                capture_output=True,
                timeout=10,
                env={
                    "XDG_RUNTIME_DIR": td,
                    "EXACTFOLD_SESSION": "measure",
                    "CODEX_THREAD_ID": "measure",
                },
            )
            if (
                proc.returncode == 2
                and b"Possible credential" in proc.stderr
                and not proc.stdout
            ):
                return None
            proc.check_returncode()
            return proc.stdout.decode()

        for before, after in pairs:
            ticket = cli(["--baseline", "manifest"], before)
            answer = cli(["-k", "manifest"], after) if ticket else None
            if ticket is None or answer is None:
                yield None
                continue
            assert source_id(before) in ticket
            for original in (before, after):
                assert cli(["get", source_id(original)]) == original
            assert source_id(after) in answer
            record = Counter(
                pairs=1,
                source=count(after),
                shown=count(answer),
                checkpoint=count(ticket),
            )
            if answer.startswith(("[inline diff ·", "[inline edits ·")):
                reconstructed, changes = apply_inline(before, answer)
                assert reconstructed == after
                record[
                    "edits" if answer.startswith("[inline edits ·") else "inline"
                ] += 1
                record["replacements"] += changes
            elif answer.startswith("[diff ·"):
                assert apply_unified(before, answer) == after
                record["unified"] += 1
            else:
                record["without_diff"] += 1
            yield record


def compare(binaries, pairs):
    a, b = Counter(), Counter()
    excluded = first_only = second_only = 0
    improved = unchanged = regressed = 0
    for r, s in zip(*(run(binary, pairs) for binary in binaries), strict=True):
        if r is None or s is None:
            excluded += 1
            first_only += int(r is not None)
            second_only += int(s is not None)
            continue
        a.update(r)
        b.update(s)
        improved += int(s["shown"] < r["shown"])
        unchanged += int(s["shown"] == r["shown"])
        regressed += int(s["shown"] > r["shown"])
    return {
        "first": a,
        "second": b,
        "excluded": excluded,
        "first_only": first_only,
        "second_only": second_only,
        "smaller": improved,
        "equal": unchanged,
        "larger": regressed,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", type=Path, nargs=2)
    parser.add_argument("history", type=Path)
    parser.add_argument("file", choices=["package.json", "Cargo.lock"])
    parser.add_argument("--commits", type=int, default=100)
    args = parser.parse_args()
    binaries = [p.resolve(strict=True) for p in args.binaries]
    files = list(history(args.history, args.file, args.commits))
    exports = []
    for a, b in files:
        try:
            exports.append((compact(a, args.file), compact(b, args.file)))
        except (json.JSONDecodeError, tomllib.TOMLDecodeError):
            continue
    out = {
        "raw": compare(binaries, files),
        "compact_json": compare(binaries, [(a, b) for a, b in exports if a != b]),
        "json_spaces": compare(
            binaries,
            [
                (
                    json.dumps(json.loads(a), ensure_ascii=False) + "\n",
                    json.dumps(json.loads(b), ensure_ascii=False) + "\n",
                )
                for a, b in exports
                if a != b
            ],
        ),
        "invalid_exports": len(files) - len(exports),
        "unchanged_exports": sum(a == b for a, b in exports),
    }
    print(json.dumps(out, sort_keys=True))


if __name__ == "__main__":
    main()
