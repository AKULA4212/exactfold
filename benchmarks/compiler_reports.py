"""Check exact diagnostic rows in committed Rust compiler output.

Use trusted ExactFold binaries and local Git repositories. The only replayed
child is a fixed shell command that copies stdin and exits with status 17.
Source trees are never built, imported or checked out by this script.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

import tiktoken

ENC = tiktoken.get_encoding("o200k_base")
ERROR = re.compile(r"^error(?:\[[A-Za-z0-9_]+\])?:\s*\S")
LOCATION = re.compile(r"^\s*-->\s+\S")
SUGGEST = re.compile(r"^\s*(?:=\s*)?help:\s*\S")
BLOCK = re.compile(r"\[L([1-9]\d*)(?::([1-9]\d*))?\]")


def tokens(text):
    return len(ENC.encode_ordinary(text))


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", repo, *args], timeout=30, stderr=subprocess.DEVNULL
    )


def reports(repo, revision):
    for entry in git(repo, "ls-tree", "-r", "-z", revision).split(b"\0"):
        if not entry:
            continue
        meta, name = entry.split(b"\t", 1)
        mode, kind, oid = meta.split()
        if (
            mode in (b"100644", b"100755")
            and kind == b"blob"
            and name.endswith(b".stderr")
        ):
            yield git(repo, "cat-file", "blob", oid.decode("ascii"))


def evidence(rows):
    errors = {i for i, row in enumerate(rows) if ERROR.match(row)}
    locations = {i for i, row in enumerate(rows) if LOCATION.match(row)}
    suggestions = {i for i, row in enumerate(rows) if SUGGEST.match(row)}
    pairs = [(i, i + 1) for i in sorted(errors) if i + 1 in locations]
    # Score the actual replacement and insertion marker as a unit.
    # This is deliberately separate from the "help:" line itself.
    edits = [
        (i - 1, i)
        for i in range(1, len(rows))
        if re.fullmatch(r"\s*\|\s*\++\s*", rows[i])
        and re.match(r"^\s*(?:LL|[0-9]+)\s*\|\s*\S", rows[i - 1])
        and any(k in suggestions for k in range(i - 6, i - 1))
    ]
    return errors, locations, suggestions, pairs, edits


def recovered(header, body, rows):
    """Require each full line at its original address, expanding local citations."""
    output = body.splitlines()
    if output == rows:
        return set(range(len(rows)))
    kept = set()
    if header.startswith("[preview "):
        for row in output:
            label, sep, text = row.partition("|")
            if not sep or not label.isascii() or not label.isdigit():
                raise AssertionError("Unexpected preview label, content withheld")
            i = int(label) - 1
            if not 0 <= i < len(rows):
                raise AssertionError("Unexpected preview coordinate")
            if rows[i] == text:
                kept.add(i)
        return kept
    if " · issues " not in header and " · summary " not in header:
        raise AssertionError("Unexpected excerpt mode")
    cursor = 0
    direct = set()
    previous = -1
    while cursor < len(output):
        if ref := re.fullmatch(r"L([0-9]+)=L([0-9]+)", output[cursor]):
            i, j = int(ref[1]) - 1, int(ref[2]) - 1
            if (
                "Lx=Ly identical lines" not in header
                or not previous < i < len(rows)
                or j not in direct
                or rows[i] != rows[j]
            ):
                raise AssertionError("Mismatching repeated line")
            previous = i
            kept.add(i)
            cursor += 1
            continue
        m = BLOCK.fullmatch(output[cursor])
        if m is None and (inline := re.fullmatch(r"([0-9]+)\|(.*)", output[cursor])):
            i = int(inline[1]) - 1
            if not previous < i < len(rows) or inline[2] != rows[i]:
                raise AssertionError("Mismatching numbered content")
            direct.add(i)
            previous = i
            kept.add(i)
            cursor += 1
            continue
        if m is None:
            raise AssertionError("Missing range label")
        start = int(m[1]) - 1
        end = int(m[2] or m[1])
        cursor += 1
        if not previous < start < end <= len(rows):
            raise AssertionError("Invalid range")
        previous = end - 1
        if output[cursor : cursor + end - start] != rows[start:end]:
            raise AssertionError("Mismatching range content")
        kept.update(range(start, end))
        cursor += end - start
    return kept


class Client:
    def __init__(self, path, work):
        self.binary = path.resolve(strict=True)
        self.work = work
        self.env = {
            "PATH": os.defpath,
            "LC_ALL": "C",
            "XDG_RUNTIME_DIR": str(work),
            "EXACTFOLD_SESSION": "compiler-reports",
        }
        self.version = self.invoke("--version").stdout.decode().strip()

    def invoke(self, *args, data=b"", status=0):
        proc = subprocess.run(
            [self.binary, *args],
            env=self.env,
            cwd=self.work,
            input=data,
            check=False,
            capture_output=True,
            timeout=30,
        )
        if status is not None and (proc.returncode != status or proc.stderr):
            raise RuntimeError("Unexpected status or stderr, content withheld")
        return proc

    def accepts(self, raw, expected):
        p = self.invoke("--count", data=raw, status=None)
        if p.returncode == 2 and b"Possible credential" in p.stderr:
            return False
        if p.returncode or p.stderr or p.stdout != f"{expected}\n".encode():
            raise AssertionError("Input validation or token count mismatch")
        return True

    def replay(self, raw, rows, facts, cap, selector, source):
        flags = ["run", *selector]
        if cap:
            flags.extend(("-b", str(cap)))
        prefix = tokens("exactfold " + " ".join(flags) + " -- ")
        key = hashlib.sha256(raw).hexdigest()[:16]
        view = self.invoke(
            *flags, "--", "/bin/sh", "-c", "cat; exit 17", data=raw, status=17
        ).stdout.decode()
        header, body = view.split("\n", 1)
        shown = tokens(view)
        if "exit 17" not in header or key not in header or (cap and shown > cap):
            raise AssertionError("Bad status, ID or cap")
        if self.invoke("get", key).stdout != raw:
            raise AssertionError("Recovery mismatch")
        errors, locations, suggestions, pairs, edits = facts
        kept = recovered(header, body, rows)
        complete = (errors | locations) <= kept
        price = shown + prefix
        read = tokens("exactfold get " + key) + source
        result = collections.Counter(
            cases=1,
            source=source,
            errors=len(errors),
            errors_seen=len(errors & kept),
            locations=len(locations),
            locations_seen=len(locations & kept),
            pairs=len(pairs),
            pairs_seen=sum(i in kept and j in kept for i, j in pairs),
            help=len(suggestions),
            help_seen=len(suggestions & kept),
            edits=len(edits),
            edits_seen=sum(i in kept and j in kept for i, j in edits),
            all_errors=int(errors <= kept),
            all_pairs=int(all(i in kept and j in kept for i, j in pairs)),
            all_diagnostics=int(complete),
            all_with_help=int(complete and suggestions <= kept),
            full=int(body.encode() == raw),
            previews=int(header.startswith("[preview ")),
            first=price,
            after_miss=price + (0 if complete else read),
            after_miss_or_help=price
            + (0 if complete and suggestions <= kept else read),
        )
        return result, kept


def compare(before, current, facts):
    errors, locations, suggestions, pairs, _ = facts
    lost = before - current
    gained = current - before
    checked = errors | locations | suggestions
    return collections.Counter(
        lost_rows=len(checked & lost),
        gained_rows=len(checked & gained),
        logs_with_loss=int(bool(checked & lost)),
        logs_with_gain=int(bool(checked & gained)),
        lost_errors=len(errors & lost),
        lost_pairs=sum(
            i in before and j in before and (i in lost or j in lost) for i, j in pairs
        ),
    )


def evaluate(repo, clients, caps):
    rev = git(repo, "rev-parse", "HEAD").decode("ascii").strip()
    counts = collections.Counter()
    results = collections.defaultdict(collections.Counter)
    modes = [
        ("old", clients[0], []),
        ("new", clients[1], []),
    ]
    if b"--issues" in clients[0].invoke("--help").stdout:
        modes.append(("old_issues", clients[0], ["--issues"]))
    modes.append(("issues", clients[1], ["--issues"]))
    modes.append(("issues_c0", clients[1], ["--issues", "-C", "0"]))
    for raw in reports(repo, rev):
        counts["files"] += 1
        try:
            text = raw.decode("utf-8")
        except UnicodeDecodeError:
            counts["non_utf8"] += 1
            continue
        rows = text.splitlines()
        facts = evidence(rows)
        if not facts[0]:
            counts["without_errors"] += 1
            continue
        source = tokens(text)
        accepted = {client.accepts(raw, source) for client in clients}
        if len(accepted) != 1:
            raise AssertionError("Validators disagree")
        if False in accepted:
            counts["refused"] += 1
            continue
        counts["included"] += 1
        for cap in caps:
            visible = {}
            for tag, client, selector in modes:
                if cap is None and not selector:
                    continue
                record, kept = client.replay(raw, rows, facts, cap, selector, source)
                visible[tag] = kept
                previous = "old" if tag == "new" else "old_issues"
                if tag in {"new", "issues", "issues_c0"} and previous in visible:
                    record.update(compare(visible[previous], kept, facts))
                group = str(cap or "unlimited") + "-" + tag
                results[group].update(record)
    return {"revision": rev, "counts": counts, "results": results}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("projects", nargs="+", type=Path)
    parser.add_argument("--caps", default="160,240,400")
    args = parser.parse_args()
    caps = sorted({int(x) for x in args.caps.split(",")})
    if not caps or min(caps) < 80:
        parser.error("Use positive limits of at least 80 tokens.")
    with tempfile.TemporaryDirectory() as left, tempfile.TemporaryDirectory() as right:
        clients = Client(args.old, Path(left)), Client(args.new, Path(right))
        projects = [evaluate(repo, clients, [*caps, None]) for repo in args.projects]
    total = collections.defaultdict(collections.Counter)
    counts = collections.Counter()
    for project in projects:
        counts.update(project["counts"])
        for group, values in project["results"].items():
            total[group].update(values)
    output = {
        "versions": [client.version for client in clients],
        "encoding": "o200k_base",
        "replay_exit": 17,
        "counts": counts,
        "projects": projects,
        "totals": total,
    }
    print(json.dumps(output, sort_keys=True))


if __name__ == "__main__":
    main()
