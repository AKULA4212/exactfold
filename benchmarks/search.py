"""Measure real ripgrep and git grep outputs against two ExactFold builds.

The sample uses identical fixed Git objects for each pair. A file can have
any number of hits. Process each query independently so history cannot affect
which representation wins. A native ripgrep heading is a separate baseline.
"""

import argparse
import collections
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path

from ordinary import MAX_PER_GROUP, TERMS, Client, candidates, git, manifests, tokens


def sample(repo, rev, root):
    _, groups = candidates(repo, rev)
    paths = []
    visited = set()
    for _, name, oid in sorted(groups["code"]):
        if len(paths) == MAX_PER_GROUP:
            break
        if oid in visited:
            continue
        visited.add(oid)
        p = Path(name)
        if (
            p.is_absolute()
            or ".." in p.parts
            or p.as_posix() != name
            or ".git" in (piece.lower() for piece in p.parts)
            or ":" in name
        ):
            continue
        raw = git(repo, "cat-file", "blob", oid)
        try:
            if not raw.decode().strip() or b"\0" in raw:
                continue
        except UnicodeDecodeError:
            continue
        dst = root / p
        dst.parent.mkdir(parents=True, exist_ok=True)
        with dst.open("xb") as f:
            f.write(raw)
        paths.append(name)
    return sorted(paths)


def run(cwd, args):
    proc = subprocess.run(
        args,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        check=False,
        timeout=30,
        cwd=cwd,
        env={
            "PATH": os.environ.get("PATH", os.defpath),
            "LC_ALL": "C.UTF-8",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_LITERAL_PATHSPECS": "1",
            "GIT_OPTIONAL_LOCKS": "0",
        },
    )
    if (
        proc.stderr
        or proc.returncode not in (0, 1)
        or bool(proc.stdout) != (proc.returncode == 0)
    ):
        raise AssertionError("Search failed")
    return proc.stdout


def hits(root, paths, term, style):
    args = [
        "rg",
        "--no-config",
        "--no-ignore",
        "--hidden",
        "--fixed-strings",
        "--ignore-case",
        "--sort",
        "path",
        "--with-filename",
        "--line-number",
        "--heading" if style == "heading" else "--no-heading",
        "--color=always" if style == "color" else "--color=never",
    ]
    if style == "column":
        args.append("--column")
    return run(root, [*args, "-e", term, "--", *paths])


def expand_heading(raw, names):
    # Independently validate the native alternative against the plain scan.
    if not raw:
        return b""
    valid = {name.encode() for name in names}
    out = bytearray()
    for group in raw.removesuffix(b"\n").split(b"\n\n"):
        path, *lines = group.split(b"\n")
        if path not in valid or not lines:
            raise AssertionError("Unexpected heading")
        for line in lines:
            out.extend(path + b":" + line + b"\n")
    return bytes(out)


def measure(clients, raw, excluded):
    if not raw:
        excluded["no_hits"] += 1
        return None
    text = raw.decode()
    n = tokens(text)
    accept = [c.accepts(raw, n) for c in clients]
    if not all(accept):
        if any(accept):
            raise AssertionError("Inconsistent input checks")
        excluded["refused_both"] += 1
        return None
    summary = collections.Counter()
    summary.update(n=1, source=n, lines=raw.count(b"\n"))
    shown = []
    for label, cli in zip(["old", "new"], clients, strict=True):
        cli.invoke("purge")
        row = cli.measure([], raw, text, n)
        shown.append(row["shown"])
        summary["pipe"] = row["pipe"]
        for k in (
            "shown",
            "locations",
            "hits",
            "changes",
            "alias",
            "full_get",
            "short_get",
        ):
            summary[k + "_" + label] += row[k]
    old, new = shown
    summary["wins" if old > new else "losses" if old < new else "ties"] += 1
    return summary


def collect(clients, repo, rev, include_git):
    with tempfile.TemporaryDirectory() as work:
        root = Path(work)
        paths = sample(repo, rev, root)
        if not paths:
            raise ValueError("No matching files")
        if include_git and git(repo, "rev-parse", "HEAD").decode().strip() != rev:
            raise ValueError("git grep HEAD requires a clone at the pinned revision")
        total = collections.defaultdict(collections.Counter)
        skipped = collections.defaultdict(collections.Counter)
        for word in TERMS:
            plain = hits(root, paths, word, "plain")
            grouped = hits(root, paths, word, "heading")
            if expand_heading(grouped, paths) != plain:
                raise AssertionError("The native grouping changed the payload")
            for style in ["plain", "column", "color", "heading"] + (
                ["git", "git_color"] if include_git else []
            ):
                if style in ("git", "git_color"):
                    raw = run(
                        repo,
                        [
                            "git",
                            "--no-pager",
                            "grep",
                            "--no-color" if style == "git" else "--color=always",
                            "--no-heading",
                            "-nI",
                            "-F",
                            "-i",
                            "--no-textconv",
                            "-e",
                            word,
                            "HEAD",
                            "--",
                            *paths,
                        ],
                    )
                elif style == "plain":
                    raw = plain
                elif style == "heading":
                    raw = grouped
                else:
                    raw = hits(root, paths, word, style)
                stats = measure(clients, raw, skipped[style])
                if stats is not None:
                    if style == "plain":
                        buckets = collections.Counter(
                            line.partition(b":")[0]
                            for line in plain.split(b"\n")
                            if line
                        )
                        stats.update(
                            native_heading=tokens(grouped.decode()),
                            files=len(buckets),
                            hits_past_10=sum(max(0, n - 10) for n in buckets.values()),
                        )
                    total[style].update(stats)
        return {
            "commit": rev,
            "files": len(paths),
            "categories": total,
            "excluded": skipped,
        }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--git",
        action="store_true",
        help="Also measure git grep -n HEAD in clones at the pinned revision.",
    )
    parser.add_argument(
        "--manifest", type=Path, default=Path(__file__).with_name("ten-projects.json")
    )
    args = parser.parse_args()
    if not shutil.which("rg"):
        parser.error("ripgrep required")
    total = collections.defaultdict(collections.Counter)
    skipped = collections.defaultdict(collections.Counter)
    projects = {}
    with tempfile.TemporaryDirectory() as old, tempfile.TemporaryDirectory() as new:
        clients = (Client(args.old, Path(old)), Client(args.new, Path(new)))
        for name, rev in manifests(args.manifest):
            row = collect(clients, args.root / name, rev, args.git)
            projects[name] = row
            for k, data in row["categories"].items():
                total[k].update(data)
            for k, data in row["excluded"].items():
                skipped[k].update(data)
    print(
        json.dumps(
            {
                "tools": [
                    run(Path.cwd(), [tool, "--version"]).decode().splitlines()[0]
                    for tool in ("git", "rg")
                ],
                "versions": [cli.version for cli in clients],
                "encoding": "o200k_base",
                "projects": projects,
                "categories": dict(total),
                "excluded": dict(skipped),
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
