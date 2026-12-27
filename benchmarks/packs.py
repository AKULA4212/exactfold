"""Compare four-file refreshes across a public history without a checkout."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import statistics
import subprocess
import tempfile
import time
from collections import Counter
from pathlib import Path

import tiktoken
from changes import apply_inline, apply_unified

ENC = tiktoken.get_encoding("o200k_base")
PANELS = {
    "express": [
        "lib/express.js",
        "lib/application.js",
        "lib/request.js",
        "lib/utils.js",
    ],
    "requests": [
        "src/requests/models.py",
        "src/requests/utils.py",
        "src/requests/compat.py",
        "src/requests/status_codes.py",
    ],
    "ripgrep": [
        "crates/core/flags/defs.rs",
        "crates/core/flags/parse.rs",
        "crates/core/flags/mod.rs",
        "crates/core/logger.rs",
    ],
}
BUDGET = 800


def count(s: str):
    return len(ENC.encode_ordinary(s))


def git(repo, *args):
    return subprocess.run(
        ["git", "--no-pager", *args],
        cwd=repo,
        capture_output=True,
        env={
            "PATH": os.defpath,
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "LC_ALL": "C",
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_NO_LAZY_FETCH": "1",
        },
        check=True,
        timeout=30,
    ).stdout


class Client:
    def __init__(self, path, work, name):
        self.binary = path
        self.work = work
        runtime = work / name
        runtime.mkdir(mode=0o700)
        self.env = {
            "XDG_RUNTIME_DIR": str(runtime),
            "EXACTFOLD_SESSION": name,
            "CODEX_THREAD_ID": name,
        }

    def call(self, args):
        return subprocess.run(
            [self.binary, *args],
            cwd=self.work,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            env=self.env,
            check=True,
            timeout=30,
        ).stdout

    def execute(self, commands):
        start = time.perf_counter()
        replies = [self.call(cmd) for cmd in commands]
        elapsed = time.perf_counter() - start
        output = [s.decode("utf-8") for s in replies]
        cost = sum(count("exactfold " + " ".join(cmd)) for cmd in commands)
        size = sum(count(v) for v in output)
        assert size <= BUDGET
        return (
            "\n".join(output),
            Counter(text=size, command=cost, total=cost + size),
            elapsed,
        )


def compare(args, work: Path):
    files = PANELS[args.panel]
    clients = {
        "keys": (
            Client(args.old, work, "old"),
            [["-k", f"f{i}", "-b", "200", file] for i, file in enumerate(files)],
        ),
        "pack": (Client(args.new, work, "pack"), [["pack", "-b", "800", *files]]),
        "delta": (
            Client(args.new, work, "delta"),
            [["pack", "--delta", "-b", "800", *files]],
        ),
    }
    commits = (
        git(
            args.repo,
            "rev-list",
            "--first-parent",
            f"--max-count={args.commits + 1}",
            "HEAD",
        )
        .decode()
        .splitlines()[::-1]
    )
    assert len(commits) == args.commits + 1
    summary = Counter()
    first = {}
    totals = {k: Counter() for k in clients}
    times = {k: [] for k in clients}
    prior = {}
    sizes = {}
    for step, commit in enumerate(commits):
        data = {
            path: git(args.repo, "cat-file", "blob", f"{commit}:{path}")
            for path in files
        }
        changed = [path for path in files if data[path] != prior.get(path)]
        for path in changed:
            dest = work / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data[path])
            sizes[path] = count(data[path].decode())
        if step:
            summary["steps"] += 1
            summary["steps_with_edits"] += int(bool(changed))
            summary["file_changes"] += len(changed)
            summary["cat"] += sum(sizes.values()) + count("cat " + " ".join(files))
            patch = git(
                args.repo,
                "diff",
                "--no-color",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "-U2",
                commits[step - 1],
                commit,
                "--",
                *files,
            )
            summary["git"] += count(patch.decode()) + count(
                "git diff --no-color -U2 HEAD^ HEAD -- " + " ".join(files)
            )
        # Rotate the starting client to reduce systematic order effects.
        order = list(clients)
        offset = step % len(order)
        for label in order[offset:] + order[:offset]:
            client, commands = clients[label]
            reply, meter, elapsed = client.execute(commands)
            if step:
                totals[label].update(meter)
                times[label].append(1000 * elapsed)
                key = "edits" if changed else "no_edits"
                totals[label][key] += meter["total"]
                if label != "pack":
                    for path in changed:
                        before = prior[path].decode()
                        address = hashlib.sha256(data[path]).hexdigest()[:16]
                        for kind in ("diff", "inline diff", "inline edits"):
                            marker = f"[{kind} · exactfold get {address}]\n"
                            if marker not in reply:
                                continue
                            display = (
                                marker
                                + reply.split(marker, 1)[1]
                                .split("\n\n[", 1)[0]
                                .rstrip("\n")
                                + "\n"
                            )
                            if kind == "diff":
                                restored = apply_unified(before, display)
                            else:
                                restored, _ = apply_inline(before, display)
                            assert restored.encode() == data[path]
                            totals[label]["complete_diffs"] += 1
                            break
                    if label == "delta":
                        if changed:
                            assert reply.count(" · unchanged · exactfold get ") == len(
                                files
                            ) - len(changed)
                        else:
                            assert reply.startswith(
                                f"[{len(files)} unchanged · input order"
                            )
                            assert reply.splitlines()[1:] == [
                                hashlib.sha256(data[f]).hexdigest()[:16] for f in files
                            ]
                        assert "no baseline" not in reply
            else:
                first[label] = meter["total"]
            for name in files:
                address = hashlib.sha256(data[name]).hexdigest()[:16]
                assert address in reply
                if name in changed:
                    assert client.call(["get", address]) == data[name]
        prior = data
    for name in clients:
        totals[name]["p50_ms"] = round(statistics.median(times[name]), 3)
    return {
        "panel": args.panel,
        "revision": commits[-1],
        "setup": first,
        "workload": summary,
        "checks": totals,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("panel", choices=list(PANELS))
    parser.add_argument("repo", type=Path)
    parser.add_argument("--commits", type=int, default=80)
    args = parser.parse_args()
    args.old = args.old.resolve(strict=True)
    args.new = args.new.resolve(strict=True)
    with tempfile.TemporaryDirectory() as td:
        print(json.dumps(compare(args, Path(td)), sort_keys=True))


if __name__ == "__main__":
    main()
