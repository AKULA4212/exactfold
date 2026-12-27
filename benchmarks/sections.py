"""Verify navigation through retained Git patches without a working tree."""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import os
import shlex
import subprocess
import tempfile
from pathlib import Path

import tiktoken
from patches import Runner, history, validate_coordinates

ENC = tiktoken.get_encoding("o200k_base")


def count(s):
    return len(ENC.encode_ordinary(s))


def baseline(repo, revs, label, expected):
    def git(*args):
        return subprocess.run(
            [
                "git",
                "-c",
                "core.quotePath=false",
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--diff-algorithm=myers",
                *args,
            ],
            cwd=repo,
            env={
                "PATH": os.defpath,
                "LC_ALL": "C",
                "GIT_CONFIG_GLOBAL": "/dev/null",
                "GIT_CONFIG_NOSYSTEM": "1",
                "GIT_NO_LAZY_FETCH": "1",
                "GIT_TERMINAL_PROMPT": "0",
            },
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=True,
            timeout=30,
        ).stdout.decode()

    stats = git("--numstat", *revs, "--")
    assert "\ndiff --git " not in stats
    targeted = git("-U3", *revs, "--", label)
    if targeted != expected:
        # A quoted or unconventional Git path can need extra decoding.
        return None
    return (
        count(stats)
        + count(" --numstat")
        + count(targeted)
        + count(shlex.join(["git", "diff", "HEAD^", "HEAD", "--", label]))
    )


def inspect_patch(tool, case, stats, budget, repo):
    result = tool.call("--outline", raw=case.raw)
    if result.returncode:
        if result.returncode == 2 and b"Expected a complete uncolored" in result.stderr:
            stats["unsupported"] += 1
            return
        if result.returncode == 2 and any(
            x in result.stderr
            for x in (
                b"credential",
                b"terminal control",
                b"very long word",
                b"repeated characters",
            )
        ):
            stats["input_guard"] += 1
            return
        result.check_returncode()
    index = result.stdout.decode()
    digest = hashlib.sha256(case.raw).hexdigest()[:16]
    assert index.startswith(f"[diff outline · exactfold get {digest}]\n")
    assert tool.call("get", digest).stdout == case.raw
    text = case.raw.decode()
    lines = text.split("\n")[:-1]
    starts = [i for i, t in enumerate(lines) if t.startswith("diff --git ")]
    limits = [*starts[1:], len(lines)]
    entries = index.rstrip("\n").split("\n")[1:]
    assert len(entries) == len(starts)
    followups = []
    for lo, hi, title in zip(starts, limits, entries, strict=True):
        span, detail = title.split(" ", 1)
        assert span == f"L{lo + 1}:{hi}"
        name, _ = json.JSONDecoder().raw_decode(detail)
        assert lines[lo] in (f"diff --git a/{name} b/{name}", f"diff --git {name}")
        section = "\n".join(lines[lo:hi]) + "\n"
        assert tool.call("get", digest, span[1:]).stdout == section.encode()
        args = ["get", digest, "-s", name]
        got = tool.call(*args)
        got.check_returncode()
        assert got.stdout.split(b"\n", 1)[1] == section.encode()
        shown = got.stdout.decode()
        bounded = tool.call(*args, "-b", str(budget))
        bounded.check_returncode()
        view = bounded.stdout.decode()
        assert count(view) <= budget
        if count(shown) > budget:
            assert view.startswith("[preview git") and title in view
            assert tool.call("get", digest, span[1:], "-b", str(budget)).stdout in (
                section.encode(),
                bounded.stdout,
            )
            stats.update(
                coordinates=validate_coordinates(text, view), section_previews=1
            )
        else:
            assert shown == view
        followups.append(
            (
                name,
                section,
                count(shown) + count(shlex.join(["exactfold", *args])),
                count(section) + count(f"exactfold get {digest} {span[1:]}"),
            )
        )
    stats.update(patches=1, sections=len(entries))
    if len(entries) > 1:
        # Fixed selection rule. No preference for short or long sections.
        label, section, item, by_range = followups[len(entries) // 2]
        native = baseline(repo, case.revisions, label, section)
        if native is not None:
            stats.update(native_count=1, native_tokens=native)
        cost = count(" | exactfold --outline") + count(index) + item
        full = count(text)
        stats.update(
            multi=1,
            whole_patch=full,
            outline_and_middle=cost,
            outline_and_range=cost - item + by_range,
            cheaper=int(cost < full),
            dearer=int(cost > full),
        )


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path)
    cli.add_argument("folders", type=Path, nargs="+")
    cli.add_argument("--commits", type=int, default=100)
    cli.add_argument("--budget", type=int, default=180)
    args = cli.parse_args()
    if args.commits < 1 or args.budget < 80:
        cli.error("Use positive commit counts and a budget of at least 80")
    stats = collections.Counter()
    with tempfile.TemporaryDirectory() as root:
        runner = Runner(args.binary, Path(root) / "runtime")
        for folder in args.folders:
            for case in history(folder, args.commits, ENC, stats):
                inspect_patch(runner, case, stats, args.budget, folder)
    print(json.dumps(stats, sort_keys=True))
    assert stats["sections"]


if __name__ == "__main__":
    main()
