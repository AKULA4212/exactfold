"""Measure file and edit visibility at a fixed token budget with byte-exact recall.

With no --history, builds deterministic Git repos with known edits, including
wide lines and mass renaming. With --history, reads first-parent diffs from an
existing trusted checkout. It never checks out or runs the project being measured.
Requires Python 3.11+, Git and tiktoken. Reports aggregate numbers only.
"""

from __future__ import annotations

import argparse
import collections
import dataclasses
import hashlib
import itertools
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

import tiktoken


@dataclasses.dataclass
class Patch:
    raw: bytes
    targets: dict[str, tuple[str, ...]]
    zero_context: int | None = None
    zero_bytes: bytes | None = None
    revisions: tuple[str, str] | None = None

    def score(self, view: str):
        # Presence measures visible evidence, not understanding. An explicit
        # target has to include BOTH sides. Historical targets allow any one
        # distinctive changed line for each file.
        names = sum(k in view for k in self.targets)
        if self.zero_context is not None:
            rows = set()
            for line in view.split("\n"):
                match = re.match(r"^(?:[+-]\d+!?\||(?:\d+\|)?[+-])(.*)$", line)
                if match:
                    rows.add(match[1].strip())
        found = sum(
            k in view
            and (
                all(x in view for x in edits)
                if self.zero_context is None
                else any(x in rows for x in edits)
            )
            for k, edits in self.targets.items()
        )
        return names, found


def generated(root: Path, n: int, kind: str):
    env = {
        "PATH": os.defpath,
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "HOME": str(root),
        "LC_ALL": "C",
    }

    def git(*args):
        return subprocess.run(
            ["git", *args], cwd=root, env=env, capture_output=True, check=True
        ).stdout

    git("init", "-q")
    paths = []
    targets = {}
    for i in range(n):
        file = f"src/feature_{i:02d}.rs"
        paths.append(file)
        text = "".join(
            f"// documented behavior {i:02d}-{k:02d}\nlet value_{k} = Some({i * 1000 + k});\n"
            for k in range(220)
        )
        if kind == "wide":
            text += (
                'const MESSAGE: &str = "'
                + "swing " * 170
                + f"old_edge_{i}_flag"
                + " loop" * 170
                + '";\n'
            )
        (root / file).parent.mkdir(exist_ok=True)
        (root / file).write_text(text)
    git("add", "--", "src")
    for i, file in enumerate(paths):
        s = (root / file).read_text()
        k = (i * 17 + 106) % 180
        if kind == "wide":
            a, b = f"old_edge_{i}_flag", f"new_edge_{i}_flag"
            s = s.replace(a, b)
        else:
            a, b = f"Some({i * 1000 + k})", f"Err({i * 2000 + k + 11000})"
            s = s.replace(a, b)
        targets[file] = (a, b)
        if kind == "busy" and i == 0:
            s = s.replace("let value_", "let measurement_")
        if kind == "multi":
            for j in [7, 35, 102, 201]:
                s = s.replace(f"value_{j} =", f"threshold_{j} =")
        (root / file).write_text(s)
    return Patch(git("diff", "--no-ext-diff", "--no-textconv", "--no-color"), targets)


def targets(raw: str):
    """Match only unambiguous single paths and lines unique to the entire diff."""
    changed = collections.defaultdict(list)
    counts = collections.Counter()
    path = None
    editing = False
    for line in raw.split("\n"):
        if line.startswith("diff --git "):
            m = re.fullmatch(r"diff --git a/(.+) b/\1", line)
            path = m[1] if m else None
            editing = False
        elif line.startswith("@@ "):
            editing = True
        elif editing and line.startswith((" ", "-", "+")):
            key = line[1:].strip()
            if 12 <= len(key) <= 512:
                counts[key] += 1
                if path and not line.startswith(" "):
                    changed[path].append(key)
    return {
        p: tuple(x for x in lines if counts[x] == 1)
        for p, lines in changed.items()
        if any(counts[x] == 1 for x in lines)
    }


def history(repo, size, enc, stats):
    def git(*args):
        return subprocess.run(
            ["git", "-c", "core.quotePath=false", *args],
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
            timeout=60,
            check=True,
        ).stdout

    revisions = (
        git("rev-list", "--first-parent", f"--max-count={size + 1}", "HEAD")
        .decode()
        .splitlines()
    )

    def diff(a, b, n):
        return git(
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
            "--diff-algorithm=myers",
            f"-U{n}",
            a,
            b,
            "--",
        )

    for new, old in itertools.pairwise(revisions):
        stats["revisions"] += 1
        raw = diff(old, new, 3)
        if len(raw) > 1024 * 1024 or b"Binary files " in raw:
            stats["binary_or_large"] += 1
            continue
        try:
            expected = targets(raw.decode())
        except UnicodeDecodeError:
            stats["non_utf8"] += 1
            continue
        if not expected:
            stats["no_targets"] += 1
            continue
        zero = diff(old, new, 0)
        yield Patch(
            raw, expected, len(enc.encode_ordinary(zero.decode())), zero, (old, new)
        )


def validate_coordinates(raw, view):
    """Check selected coordinates independently, including clipped fragments."""
    if not view.startswith("[preview git · "):
        return 0
    source = raw.split("\n")
    checked = 0
    mapping = {}
    for line in view.split("\n")[1:]:
        if not line:
            continue
        if line.startswith("L"):
            span, rest = line[1:].split(" ", 1)
            lo, hi = map(int, span.split(":"))
            section = source[lo - 1 : hi]
            title = json.JSONDecoder().raw_decode(rest)[0]
            if not (
                section[0] in (f"diff --git a/{title} b/{title}", f"diff --git {title}")
                and (hi == len(source) - 1 or source[hi].startswith("diff --git "))
            ):
                raise RuntimeError("Incorrect file range or path")
            mapping = {}
            old = new = None
            for row in section:
                if row.startswith("@@ "):
                    minus, plus = row.split()[1:3]
                    old = int(minus[1:].split(",")[0])
                    new = int(plus[1:].split(",")[0])
                elif old is not None:
                    if row.startswith("-"):
                        mapping["-", old] = row[1:]
                        old += 1
                    elif row.startswith("+"):
                        mapping["+", new] = row[1:]
                        new += 1
                    elif row.startswith(" "):
                        old += 1
                        new += 1
            continue
        label, text = line.split("|", 1)
        original = mapping[label[0], int(label[1:].rstrip("!"))]
        if text != original and ("…" not in text or text.strip("…") not in original):
            raise RuntimeError("Edit content does not match the indicated coordinates")
        checked += 1
    return checked


class Runner:
    def __init__(self, path, home):
        self.binary = str(Path(path).expanduser().resolve(strict=True))
        self.home = home
        home.mkdir(mode=0o700)
        self.stats = collections.Counter()

    def call(self, *args, raw=b""):
        return subprocess.run(
            [self.binary, *args],
            input=raw,
            env={"XDG_RUNTIME_DIR": str(self.home), "LC_ALL": "C", "PATH": os.defpath},
            cwd=self.home,
            check=False,
            capture_output=True,
            timeout=60,
        )

    def preview(self, case, cap, enc):
        limit = () if cap is None else ("-b", str(cap))
        p = self.call("--independent", *limit, raw=case.raw)
        if p.returncode == 2 and any(
            k in p.stderr
            for k in (
                b"Possible credential",
                b"terminal control",
                b"very long word",
                b"Pathological repeated",
            )
        ):
            self.stats["rejected"] += 1
            return None
        p.check_returncode()
        view = p.stdout.decode()
        shown = len(enc.encode_ordinary(view))
        if cap is not None and shown > cap:
            raise RuntimeError("Budget exceeded")
        if p.stdout != case.raw:
            id_ = hashlib.sha256(case.raw).hexdigest()[:16]
            r = self.call("get", id_)
            if id_ not in view or r.returncode or r.stdout != case.raw:
                raise RuntimeError("Failed exact recovery")
        checked = validate_coordinates(case.raw.decode(), view)
        names, kept = case.score(view)
        return collections.Counter(
            names=names,
            complete=kept,
            shown=shown,
            coordinates=checked,
            structured=int(view.startswith("[preview git · ")),
            partial=int(view.startswith("[preview ")),
        )


def fixtures(work):
    for kind in ["normal", "busy", "wide", "multi"]:
        for n in [2, 6, 12]:
            with tempfile.TemporaryDirectory(dir=work) as td:
                yield generated(Path(td), n, kind)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "binaries",
        nargs="+",
        help="ExactFold executables, compared on the common accepted set",
    )
    parser.add_argument("--budgets", default="120,240,400,800")
    parser.add_argument(
        "--history",
        type=Path,
        help="Use a trusted local Git repository instead of generated patches",
    )
    parser.add_argument("--commits", type=int, default=100)
    args = parser.parse_args()
    enc = tiktoken.get_encoding("o200k_base")
    caps = list(dict.fromkeys(int(k) for k in args.budgets.split(",")))
    if any(n < 80 for n in caps) or args.commits < 1:
        parser.error("Use positive commit counts and budgets of at least 80")
    with tempfile.TemporaryDirectory() as d:
        path = Path(d)
        programs = [
            Runner(binary, path / str(i)) for i, binary in enumerate(args.binaries)
        ]
        totals = {cap: [collections.Counter() for _ in programs] for cap in caps}
        stats = collections.Counter()
        cases = (
            history(args.history, args.commits, enc, stats)
            if args.history
            else fixtures(path)
        )
        for case in cases:
            by_cap = {}
            for cap in caps:
                rows = [p.preview(case, cap, enc) for p in programs]
                if None in rows:
                    stats["excluded_by_guard"] += 1
                    break
                by_cap[cap] = rows
            else:
                stats.update(
                    patches=1,
                    files=len(case.targets),
                    source=len(enc.encode_ordinary(case.raw.decode())),
                )
                if case.zero_context is not None:
                    stats["git_U0"] += case.zero_context
                for cap, rows in by_cap.items():
                    for total, row in zip(totals[cap], rows):
                        total.update(row)
        versions = [p.call("--version").stdout.decode().strip() for p in programs]
        print(
            json.dumps(
                {
                    "programs": versions,
                    "guards": [p.stats for p in programs],
                    "summary": stats,
                    "results": totals,
                },
                indent=2,
            )
        )


if __name__ == "__main__":
    main()
