"""Measure follow-up reads on already saved, real Python source files.

Inspect Git objects and Python syntax only. A matching name is a navigation
target, not proof of binding. No code from a measured checkout is imported.
The baseline gets the cheaper of one enclosing range and separate calls over
the merged windows. Prices include CLI commands and their returned text.
"""

from __future__ import annotations

import argparse
import ast
import collections
import hashlib
import json
import os
import subprocess
import tempfile
import warnings
from pathlib import Path

import tiktoken


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", repo, *args], timeout=30, stderr=subprocess.DEVNULL
    )


def sources(repo, revision):
    for entry in git(repo, "ls-tree", "-rz", "-r", revision).split(b"\0"):
        if not entry:
            continue
        meta, name = entry.split(b"\t", 1)
        mode, kind, oid = meta.split()
        if (
            kind == b"blob"
            and mode in (b"100644", b"100755")
            and name.endswith(b".py")
            and name.startswith((b"src/", b"pydantic/"))
        ):
            yield git(repo, "cat-file", "blob", oid.decode("ascii"))


def windows(tree, size):
    """One line on either side of a definition and each direct call by name."""
    definitions = collections.defaultdict(list)
    calls = collections.defaultdict(set)
    for node in tree.body:
        if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
            definitions[node.name].append(node)
    for node in ast.walk(tree):
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name):
            calls[node.func.id].add(node.func.lineno)
    for name, items in definitions.items():
        if len(items) != 1:
            continue
        node = items[0]
        positions = [node.lineno] + [
            n for n in calls[name] if n < node.lineno or n > node.end_lineno
        ]
        merged = []
        for n in sorted(positions):
            a, b = max(n - 1, 1), min(n + 1, size)
            if merged and a <= merged[-1][1] + 1:
                merged[-1] = merged[-1][0], max(merged[-1][1], b)
            else:
                merged.append((a, b))
        if len(merged) > 1:
            yield merged


class Client:
    def __init__(self, path, home):
        self.binary = path.resolve(strict=True)
        self.cwd = home
        self.env = {
            "PATH": os.defpath,
            "LC_ALL": "C",
            "XDG_RUNTIME_DIR": str(home),
            "EXACTFOLD_SESSION": "blocks",
        }

    def invoke(self, *args, data=b""):
        return subprocess.run(
            [self.binary, *args],
            input=data,
            cwd=self.cwd,
            env=self.env,
            capture_output=True,
            check=False,
            timeout=30,
        )

    def save(self, data, key):
        p = self.invoke("save", data=data)
        if p.returncode == 2 and b"Possible credential" in p.stderr:
            return False
        if p.returncode or key.encode() not in p.stdout:
            raise RuntimeError("Save failed, input and paths withheld")
        return True

    def price(self, count, key, spec, expected):
        p = self.invoke("get", key, spec)
        if p.returncode or p.stdout != expected.encode():
            raise AssertionError("Incorrect lines or line labels")
        return count(f"exactfold get {key} {spec}") + count(expected)


def measure(repo, clients, count):
    rev = git(repo, "rev-parse", "HEAD").decode("ascii").strip()
    old, new = clients
    stats = collections.Counter()
    for data in sources(repo, rev):
        stats["files"] += 1
        try:
            text = data.decode("utf-8")
            with warnings.catch_warnings():
                warnings.simplefilter("ignore", SyntaxWarning)
                tree = ast.parse(text)
        except (UnicodeError, SyntaxError):
            stats["unparsed"] += 1
            continue
        # ExactFold counts LF boundaries and retains the original CRLF bytes.
        rows = [part + "\n" for part in text.split("\n")[:-1]]
        if not text.endswith("\n"):
            rows.append(text.rsplit("\n", 1)[-1])
        tasks = list(windows(tree, len(rows)))
        if not tasks:
            continue
        key = hashlib.sha256(data).hexdigest()[:16]
        allowed = [tool.save(data, key) for tool in clients]
        if allowed[0] != allowed[1]:
            raise AssertionError("Guard decisions disagree")
        if not all(allowed):
            stats["excluded_files"] += 1
            stats["excluded_tasks"] += len(tasks)
            continue
        stats["used_files"] += 1
        for ranges in tasks:
            if len(ranges) > 64:
                stats["over_64"] += 1
                continue
            splits = 0
            labels, parts = [], []
            for a, b in ranges:
                raw = "".join(rows[a - 1 : b])
                splits += old.price(count, key, f"{a}:{b}", raw)
                label = str(a) if a == b else f"{a}:{b}"
                labels.append(label)
                parts.append(f"[L{label}]\n{raw}")
            a, b = ranges[0][0], ranges[-1][1]
            enclosing = old.price(count, key, f"{a}:{b}", "".join(rows[a - 1 : b]))
            combined = new.price(count, key, ",".join(labels), "".join(parts))
            floor = min(enclosing, splits)
            stats.update(
                tasks=1,
                blocks=len(ranges),
                separate=splits,
                enclosing=enclosing,
                cheaper_old=floor,
                combined=combined,
                saved=floor - combined,
                less=int(combined < floor),
                ties=int(combined == floor),
                more=int(combined > floor),
            )
    return {"revision": rev, "counts": dict(stats)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("projects", nargs="+", type=Path)
    args = parser.parse_args()
    enc = tiktoken.get_encoding("o200k_base")

    def count(s):
        return len(enc.encode_ordinary(s))

    with tempfile.TemporaryDirectory() as left, tempfile.TemporaryDirectory() as right:
        clients = Client(args.old, Path(left)), Client(args.new, Path(right))
        results = [measure(repo, clients, count) for repo in args.projects]
    total = collections.Counter()
    for result in results:
        total.update(result["counts"])
    print(json.dumps({"projects": results, "total": total}, sort_keys=True))


if __name__ == "__main__":
    main()
