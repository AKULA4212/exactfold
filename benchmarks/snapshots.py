"""Compare already captured, named inputs after the producer is gone."""

import argparse
import json
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

from changes import apply_inline, apply_unified, count, history, source_id


def compare(binary: str, folder: Path, pairs, cap: int):
    def call(*args, text=""):
        proc = subprocess.run(
            [binary, *args],
            input=text.encode(),
            capture_output=True,
            check=False,
            timeout=30,
            env={"XDG_RUNTIME_DIR": str(folder), "EXACTFOLD_SESSION": "snapshots"},
        )
        if (
            proc.returncode == 2
            and b"Possible credential" in proc.stderr
            and not proc.stdout
        ):
            return None
        proc.check_returncode()
        return proc.stdout.decode()

    def charge(command: str, output: str):
        return count("exactfold " + command) + count(output)

    def verify(original, current, view):
        assert source_id(original) in view and source_id(current) in view
        if view.startswith("[inline "):
            assert apply_inline(original, view)[0] == current
        else:
            assert view.startswith("[diff ")
            assert apply_unified(original, view) == current

    stats = Counter()
    for before, after in pairs:
        # Filesystem-free after capture. Only run our CLI, never project code.
        assert before != after
        first = call("save", "-k", "a", text=before)
        second = call("save", "-k", "b", text=after)
        if first is None or second is None:
            stats["excluded"] += 1
            continue
        stats["setup"] += charge("save -k a", first) + charge("save -k b", second)
        stats["pairs"] += 1
        stats["two_reads"] += charge("get @a", before) + charge("get @b", after)
        a = source_id(before)
        b = source_id(after)
        view = call("get", "@b", "--against", "@a")
        verify(before, after, view)
        stats["comparison"] += charge("get @b --against @a", view)
        stats["larger_than_both"] += int(count(view) > count(before) + count(after))
        short = call("get", b, "--against", a, "-b", str(cap))
        assert count(short) <= cap
        assert a in short and b in short
        stats["capped_ids"] += charge(f"get {b} --against {a} -b {cap}", short)
        if short.startswith("[preview "):
            stats["partial"] += 1
        else:
            verify(before, after, short)
            stats["full_under_cap"] += 1
        assert call("get", "@a") == before and call("get", "@b") == after
        assert call("get", "last") == after
    ledger = json.loads(call("stats", "--json"))
    if stats["pairs"]:
        assert ledger["modes"]["read/diff"]["calls"] == 2 * stats["pairs"]
        assert ledger["totals"]["ordinary_filter_delta"] == 0
    return dict(stats)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("repo", type=Path)
    parser.add_argument("file")
    parser.add_argument("--commits", type=int, default=100)
    parser.add_argument("--budget", type=int, default=400)
    args = parser.parse_args()
    pairs = history(args.repo, args.file, args.commits)
    with tempfile.TemporaryDirectory() as root:
        stats = compare(args.binary, Path(root), pairs, args.budget)
    print(json.dumps(stats, sort_keys=True))


if __name__ == "__main__":
    main()
