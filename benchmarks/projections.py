"""Measure JSON projections against separate 0.6 reads, with no network or checkout.

For each distinct public JSON blob per project, take the first two top-level
members in document order. For root arrays and top-level arrays of four or
more objects, take the first two keys common to every row. Charge canonical
long-form commands and check structure, member order and original numbers.
"""

from __future__ import annotations

import argparse
import collections
import hashlib
import json
import shlex
import tempfile
from pathlib import Path

from compiler_reports import Client, git, tokens


def number(text):
    return ("number", text)


def invalid(_):
    raise ValueError("Non-JSON constant")


def unique(pairs):
    obj = collections.OrderedDict(pairs)
    if len(pairs) != len(obj):
        raise ValueError("Duplicate field")
    return obj


def parse(text):
    return json.loads(
        text,
        parse_float=number,
        parse_int=number,
        parse_constant=invalid,
        object_pairs_hook=unique,
    )


def pointer(name):
    return "/" + name.replace("~", "~0").replace("/", "~1")


def tasks(obj):
    if isinstance(obj, dict) and len(obj) >= 2:
        yield None, obj, list(obj)[:2]
    choices = [(None, obj)] if not isinstance(obj, dict) else obj.items()
    for key, values in choices:
        if (
            isinstance(values, list)
            and len(values) >= 4
            and all(isinstance(v, dict) for v in values)
        ):
            common = set(values[0])
            for row in values[1:]:
                common.intersection_update(row)
            if len(common) >= 2:
                yield (
                    "" if key is None else pointer(key),
                    values,
                    [k for k in values[0] if k in common][:2],
                )


def blobs(repo, rev):
    seen = set()
    for line in git(repo, "ls-tree", "-r", "-z", rev).split(b"\0"):
        if not line.endswith(b".json"):
            continue
        meta, _ = line.split(b"\t", 1)
        mode, kind, oid = meta.split()
        if mode not in (b"100644", b"100755") or kind != b"blob" or oid in seen:
            continue
        seen.add(oid)
        yield git(repo, "cat-file", "blob", oid.decode("ascii"))


def read(client, key, *args):
    cmd = ("exactfold", "get", key, *args)
    result = client.invoke(*cmd[1:]).stdout.decode()
    return tokens(shlex.join(cmd)) + tokens(result), parse(result)


def compare(old, new, key, task, counts, cap):
    path, obj, keys = task
    names = [pointer(name) for name in keys]
    args = [x for name in names for x in ("--pointer", name)]
    if path is None:
        baseline = 0
        for p, k in zip(names, keys):
            fee, data = read(old, key, "--pointer", p)
            assert data == obj[k]
            baseline += fee
        cost, data = read(new, key, *args)
        assert data == collections.OrderedDict((p, obj[k]) for p, k in zip(names, keys))
        counts.update(
            objects=1, single=baseline, fields=cost, field_wins=int(cost < baseline)
        )
        return
    baseline, data = read(old, key, "--pointer", path)
    assert data == obj
    args = ["--each", path, *args]
    cost, data = read(new, key, *args)
    expected = [[row[k] for k in keys] for row in obj]
    assert (
        list(data) == ["columns", "rows"]
        and data["columns"] == names
        and data["rows"] == expected
    )
    counts.update(
        arrays=1,
        rows=len(obj),
        parent=baseline,
        projected=cost,
        array_wins=int(cost < baseline),
    )
    start = 0
    paged = 0
    while start < len(obj):
        cmd = ["exactfold", "get", key, *args, "-b", str(cap)]
        if start:
            cmd += ["--skip-rows", str(start)]
        response = new.invoke(*cmd[1:], status=None)
        paged += tokens(shlex.join(cmd))
        if response.returncode:
            assert (
                response.returncode == 2
                and not response.stdout
                and b"budget" in response.stderr
            )
            counts.update(oversize_row=1)
            paged += tokens(response.stderr.decode()) + cost
            break
        view = response.stdout.decode()
        assert tokens(view) <= cap
        paged += tokens(view)
        title, body = view.split("\n", 1) if view.startswith("[") else ("", view)
        page = parse(body)
        size = len(page["rows"])
        assert size > 0 and page["columns"] == names
        assert page["rows"] == expected[start : start + size]
        start += size
        if start < len(obj):
            assert f" · --skip-rows {start} · " in title and key in title
        else:
            assert title == "" and start == len(obj)
        counts.update(pages=1)
    counts.update(paged=paged)


def measure(repo, revision, old, new, cap):
    counts = collections.Counter()
    for raw in blobs(repo, revision):
        counts["blobs"] += 1
        if len(raw) > 4194304:
            counts["large"] += 1
            continue
        try:
            src = raw.decode()
            obj = parse(src)
            selections = list(tasks(obj))
            for path, _, keys in selections:
                (path or "").encode()
                for key in keys:
                    key.encode()
            if "\x00" in src or any(
                "\x00" in str(k) for path, _, keys in selections for k in [path, *keys]
            ):
                raise ValueError("Binary input or unusable command argument")
        except (UnicodeError, ValueError, RecursionError):
            counts["invalid"] += 1
            continue
        if not selections:
            counts["no_task"] += 1
            continue
        key = hashlib.sha256(raw).hexdigest()[:16]
        result = [c.invoke("save", data=raw, status=None) for c in (old, new)]
        if any(p.returncode for p in result):
            assert all(p.returncode == 2 and not p.stdout for p in result)
            counts["refused"] += 1
            continue
        counts["accepted"] += 1
        for client in (old, new):
            assert client.invoke("get", key).stdout == raw
        for task in selections:
            compare(old, new, key, task, counts, cap)
    return counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument("--cap", type=int, default=400)
    opts = parser.parse_args()
    if opts.cap < 80:
        parser.error("Use a preview cap of at least 80.")
    revisions = json.loads(Path(__file__).with_name("projects-0.6.json").read_text())[
        "projects"
    ]
    total = collections.Counter()
    projects = {}
    with tempfile.TemporaryDirectory() as a, tempfile.TemporaryDirectory() as b:
        old, new = Client(opts.old, Path(a)), Client(opts.new, Path(b))
        for name, meta in revisions.items():
            rev = meta["commit"]
            result = measure(opts.root / name, rev, old, new, opts.cap)
            projects[name] = {"revision": rev, "totals": result}
            total.update(result)
    print(
        json.dumps(
            {
                "old": old.version,
                "new": new.version,
                "cap": opts.cap,
                "projects": projects,
                "totals": total,
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
