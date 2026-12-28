"""Replay actual ripgrep JSON Lines, including submatches, offsets and timing.

Use the same stdout bytes on both sides. A native heading drops structured
data and is measured separately in search.py. No checkout code is executed.
"""

from __future__ import annotations

import argparse
import collections
import json
import os
import subprocess
import tempfile
from pathlib import Path

from ordinary import TERMS, Client, manifests, tokens
from search import sample


def stream(root, paths, term):
    proc = subprocess.run(
        [
            "rg",
            "--json",
            "--no-config",
            "--fixed-strings",
            "--sort",
            "path",
            "-e",
            term,
            "--",
            *paths,
        ],
        stdin=subprocess.DEVNULL,
        cwd=root,
        capture_output=True,
        check=False,
        timeout=45,
        env={"PATH": os.environ.get("PATH", os.defpath), "LC_ALL": "C.UTF-8"},
    )
    if proc.stderr or proc.returncode not in (0, 1):
        raise AssertionError("Unexpected search status")
    if proc.returncode == 1:
        assert all(
            json.loads(row)["type"] == "summary" for row in proc.stdout.splitlines()
        )
        return None
    return proc.stdout


def measure(clients, raw, skipped):
    if not raw:
        skipped["no_hits"] += 1
        return None
    if len(raw) > 4194304:
        skipped["oversized"] += 1
        return None
    text = raw.decode()
    n = tokens(text)
    accept = [cli.accepts(raw, n) for cli in clients]
    if not all(accept):
        if any(accept):
            raise AssertionError("Inconsistent input checks")
        skipped["refused_both"] += 1
        return None
    stats = collections.Counter()
    stats.update(n=1, source=n, lines=raw.count(b"\n"))
    for label, cli in zip(("old", "new"), clients, strict=True):
        cli.invoke("purge")
        row = cli.measure([], raw, text, n)
        stats["pipe"] = row["pipe"]
        for field in (
            "shown",
            "full_get",
            "template_rows",
            "changes",
            "json_checked",
            "reordered",
        ):
            stats[f"{field}_{label}"] = row[field]
    a, b = stats["shown_old"], stats["shown_new"]
    stats.update(
        wins=int(b < a),
        losses=int(a < b),
        templates=int(stats["template_rows_new"] > 0),
    )
    return stats


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--manifest", type=Path, default=Path(__file__).with_name("ten-projects.json")
    )
    args = parser.parse_args()
    projects = {}
    total = collections.Counter()
    excluded = collections.Counter()
    with tempfile.TemporaryDirectory() as old, tempfile.TemporaryDirectory() as new:
        clients = (Client(args.old, Path(old)), Client(args.new, Path(new)))
        for name, rev in manifests(args.manifest):
            with tempfile.TemporaryDirectory() as work:
                root = Path(work)
                paths = sample(args.root / name, rev, root)
                counts = collections.Counter()
                if paths:
                    for term in TERMS:
                        data = measure(clients, stream(root, paths, term), excluded)
                        if data:
                            counts.update(data)
                else:
                    excluded["no_files"] += 1
                projects[name] = {"revision": rev, "totals": counts}
                total.update(counts)
    print(
        json.dumps(
            {
                "projects": projects,
                "total": total,
                "excluded": excluded,
                "versions": [c.version for c in clients],
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
