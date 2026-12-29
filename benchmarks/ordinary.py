"""Paired ordinary reads of public project files, lists and search output.

Only Git objects are read. No checkout content is executed. Project revisions
are fixed before comparing the binaries. Output is numeric aggregates plus
public project IDs. Validation failures on either side are counted separately.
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
MAX_FILE = 64 * 1024
MAX_PER_GROUP = 64
TERM_LIMIT = 400
TERMS = (
    "return",
    "error",
    "warning",
    "config",
    "TODO",
    "FIXME",
    "import",
    "test",
    "version",
    "path",
    "assert",
    "timeout",
    "status",
    "install",
    "default",
    "src",
)
CODE = frozenset(
    (
        ".py",
        ".rs",
        ".go",
        ".c",
        ".h",
        ".cpp",
        ".hpp",
        ".js",
        ".jsx",
        ".ts",
        ".mjs",
        ".tsx",
        ".java",
        ".sh",
        ".rb",
        ".lua",
        ".swift",
        ".cs",
    )
)
DOC = frozenset((".md", ".rst", ".adoc", ".txt", ".1", ".html"))
CONFIG = frozenset((".toml", ".json", ".yml", ".yaml", ".ini", ".cfg", ".xml"))


def tokens(s):
    return len(ENC.encode_ordinary(s))


def git(repo, *args):
    return subprocess.check_output(
        ["git", "-C", repo, *args],
        stdin=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
        timeout=60,
    )


def manifests(path):
    data = json.loads(path.read_text())
    for name, row in data["projects"].items():
        if not re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9_.-]*", name):
            raise ValueError("Invalid directory name")
        sha = row["commit"]
        if not re.fullmatch(r"[0-9a-f]{40,64}", sha):
            raise ValueError("Expected fixed revision")
        yield name, sha


def candidates(repo, rev):
    paths = []
    groups = collections.defaultdict(list)
    for entry in git(repo, "ls-tree", "-rlz", rev).split(b"\0"):
        if not entry:
            continue
        meta, name = entry.split(b"\t", 1)
        mode, kind, oid, size = meta.split()
        if kind != b"blob" or mode not in (b"100644", b"100755"):
            continue
        try:
            path = name.decode()
        except UnicodeDecodeError:
            continue
        if not path or not path.isprintable():
            continue
        paths.append(path)
        if not 0 < int(size) <= MAX_FILE:
            continue
        ext = Path(path).suffix.lower()
        for label, extensions in (("code", CODE), ("docs", DOC), ("config", CONFIG)):
            if ext in extensions:
                groups[label].append(
                    (hashlib.sha256(name).digest(), path, oid.decode())
                )
                break
    return paths, groups


def payloads(repo, rev, excluded):
    paths, groups = candidates(repo, rev)
    # This task presents one complete list of all printable file names.
    if paths:
        yield "tree", "".join(name + "\n" for name in paths)
    seen = set()
    available = []
    for group in ("code", "docs", "config"):
        accepted = 0
        for _, name, oid in sorted(groups[group]):
            if accepted >= MAX_PER_GROUP:
                break
            if oid in seen:
                excluded["duplicate_blob"] += 1
                continue
            seen.add(oid)
            try:
                content = git(repo, "cat-file", "blob", oid).decode()
            except UnicodeDecodeError:
                excluded["non_utf8"] += 1
                continue
            if not content.strip() or "\0" in content:
                excluded["blank_or_nul"] += 1
                continue
            accepted += 1
            yield group, content
            available.append((name, content))
    # Deterministic literal search over the same files, in filename order.
    # A query is a separate task, bounded before either binary sees its input.
    buckets = {t: [] for t in TERMS}
    for name, text in sorted(available):
        for i, line in enumerate(text.split("\n"), 1):
            if len(line) > 2048:
                continue
            lower = line.lower()
            for term in TERMS:
                if len(buckets[term]) < TERM_LIMIT and term in lower:
                    buckets[term].append(f"{name}:{i}:{line}\n")
    for lines in buckets.values():
        if lines:
            yield "search", "".join(lines)
        else:
            excluded["term_not_found"] += 1


_SGR = r"(?:\x1b\[[0-9;:]*m)*"
_NUMBER = _SGR + r"[0-9]+" + _SGR + ":"
_BARE = re.compile(_NUMBER)
_PATH = re.compile(
    r"^(" + _SGR + r"(?:HEAD:)?(?:[a-zA-Z]:[\\/])?[^:\x1b]+" + _SGR + ":)" + _NUMBER
)


def expand_locations(body):
    """Expand a displayed body without consulting the search output."""
    path = None
    depth = 0
    restored = []
    for row in body.split("\n"):
        if _BARE.match(row):
            if not path or depth >= 16:
                raise AssertionError("Invalid path reference")
            row = path + row
            depth += 1
        else:
            hit = _PATH.match(row)
            path = hit.group(1) if hit else None
            depth = 1
        restored.append(row)
    return "\n".join(restored)


def decode_locations(view, source):
    _, body = view.split("\n", 1)
    if expand_locations(body) != source:
        raise AssertionError("Location expansion differs from original")


def decode_hits(view, source):
    """Expand whole hit texts and then the path prefixes on the display."""
    legend, body = view.split("\n", 1)[1].split("\n--\n", 1)
    names = {}
    seen = collections.Counter()
    for entry in legend.split("\n"):
        name, encoded = entry.split(" = ", 1)
        if not re.fullmatch("@[A-Z]", name) or name in names:
            raise AssertionError("Invalid hit label")
        value = json.loads(encoded)
        if not isinstance(value, str) or "\n" in value or "\r" in value:
            raise AssertionError("Expected one literal hit")
        names[name] = value

    def replace(match):
        name = match[0]
        if name in names:
            seen[name] += 1
            return names[name]
        return name

    expanded = re.sub(r"(?m)(?<=:)@[A-Z](?=\r?$)", replace, body)
    if not 1 <= len(names) <= 16 or any(
        name in source or seen[name] < 2 for name in names
    ):
        raise AssertionError("Ambiguous or unused hit legend")
    if expand_locations(expanded) != source:
        raise AssertionError("Hit expansion differs from original")


def decode_directories(view, source):
    _, body = view.split("\n", 1)
    directory = ""
    depth = 0
    restored = []
    for row in body.split("\n"):
        if row.startswith("=/"):
            if not directory or depth >= 16 or "/" in row[2:]:
                raise AssertionError("Invalid directory reference")
            row = directory + row[2:]
            depth += 1
        else:
            directory = row[: row.rfind("/") + 1]
            depth = 1
        restored.append(row)
    if "\n".join(restored) != source:
        raise AssertionError("Directory expansion differs from original")


def decode_table(view, source):
    """Check JSON/JSONL values, number spellings and the order of object members."""

    def object_pairs(items):
        obj = dict(items)
        if len(obj) != len(items):
            raise AssertionError("Duplicate JSON member")
        return obj

    def load(text):
        # A JSON number cannot collide with a string, bool or list.
        return json.loads(
            text, parse_int=number, parse_float=number, object_pairs_hook=object_pairs
        )

    def number(token):
        return ("numeric", token)

    def ordered(value):
        if isinstance(value, dict):
            return [(key, ordered(v)) for key, v in value.items()]
        if isinstance(value, list):
            return [ordered(v) for v in value]
        return value

    header, body = view.split("\n", 1)
    if header.startswith("[JSONL "):
        expected = [load(row) for row in source.strip(" \t\r\n").split("\n")]
    else:
        expected = load(source)

    parts = iter(body.removesuffix("\n").split("\n"))
    title = next(parts)
    outer = None
    if title.startswith("restore rows at key path "):
        path = json.loads(title.removeprefix("restore rows at key path "))
        outer = load(next(parts))
        title = next(parts)
    fixed = {}
    if title.startswith("fixed per row "):
        fixed = load(title.removeprefix("fixed per row "))
        title = next(parts)
    positions = list(range(1, len(fixed) + 1))
    if title.startswith("fixed positions (1-based) "):
        positions = json.loads(title.removeprefix("fixed positions (1-based) "))
        assert positions == sorted(set(positions)) and len(positions) == len(fixed)
        title = next(parts)
    if title.startswith("Only arrays "):
        title = next(parts)
    if title.startswith("columns "):
        columns = json.loads(title.removeprefix("columns "))
        assert len(columns) == len(set(columns)) and not set(columns).intersection(
            fixed
        )
        rows = []
        for line in parts:
            row = load(line)
            if isinstance(row, dict):
                assert not fixed
                rows.append(row)
                continue
            assert isinstance(row, list)
            items = list(zip(columns, row, strict=True))
            for pos, entry in zip(positions, fixed.items(), strict=True):
                assert 1 <= pos <= len(items) + 1
                items.insert(pos - 1, entry)
            rows.append(dict(items))
        actual = rows
    else:
        assert outer is None and not fixed and not list(parts)
        actual = load(title)
    if outer is not None:
        obj = outer
        for key in path[:-1]:
            obj = obj[key]
        assert obj[path[-1]] == []
        obj[path[-1]] = actual
        actual = outer
    if actual != expected:
        raise AssertionError("Reconstructed JSON values or numeric spellings differ")
    return ordered(actual) == ordered(expected)


def decode_templates(view, source):
    """Expand lexical values without normalizing escapes, signs or newlines."""
    legend, body = view.split("\n", 1)[1].split("\n--\n", 1)
    intro, *lines = legend.split("\n")
    assert "bare ?" in intro and 1 <= len(lines) <= 6
    forms = {}
    for line in lines:
        label, template = line.split(" ", 1)
        assert label in "ABCDEF" and len(label) == 1 and label not in forms
        forms[label] = template
    decoder = json.JSONDecoder(parse_int=str, parse_float=str)
    parts = re.compile(r'"(?:[^"\\]|\\.)*"|\?')
    changed = 0
    restored = []
    for row in body.split("\n"):
        label, sep, values = row.partition(" ")
        if label not in forms or not sep:
            restored.append(row)
            continue
        changed += 1
        assert values.startswith("[")
        offset = 1

        def slot(match, values=values):
            nonlocal offset
            if match[0] != "?":
                return match[0]
            if offset > 1:
                assert values[offset] == ","
                offset += 1
            start = offset
            _, offset = decoder.raw_decode(values, offset)
            return values[start:offset]

        text = parts.sub(slot, forms[label])
        assert values[offset:] in ("]", "]\r")
        restored.append(text + values[offset + 1 :])
    if changed == 0 or "\n".join(restored) != source:
        raise AssertionError("Template expansion differs from the original")
    return changed


def expand_legend(view, source):
    legend, body = view.split("\n", 1)[1].split("--\n", 1)
    names = {}
    for row in legend.split("\n")[:-1]:
        name, encoded = row.split(" = ", 1)
        if len(name) != 1 or name in names or name in source or body.count(name) < 2:
            raise AssertionError("Invalid alias key")
        value = json.loads(encoded)
        if not isinstance(value, str) or "\n" in value or value not in source:
            raise AssertionError("Invalid alias value")
        names[name] = value
    if not 1 <= len(names) <= 6:
        raise AssertionError("Invalid legend length")
    return body.translate(str.maketrans(names))


def decode_aliases(view, source):
    if expand_legend(view, source) != source:
        raise AssertionError("Failed to expand the legend")


class History:
    """Independent literal antecedents. Keep only the last 24 eligible views."""

    def __init__(self):
        self.outputs = collections.deque(maxlen=24)

    def remember(self, text, display):
        if (
            len(text) < 160
            or not 2 <= text.count("\n") + int(not text.endswith("\n")) <= 2400
        ):
            return
        if display == text:
            lines = text.split("\n")
        else:
            if display.startswith("[preview "):
                return
            body = display.partition("\n")[2]
            original = set(re.findall(r"[^\n]*\n|[^\n]+$", text))
            shown = re.findall(r"[^\n]*\n|[^\n]+$", body)
            if len(shown) > 2400:
                return
            lines = [row if row in original else None for row in shown]
            if sum(len(s) for s in lines if s is not None) < 160:
                return
            self.outputs.append(lines)
            return
        self.outputs.append(
            [s + "\n" for s in lines[:-1]] + ([lines[-1]] if lines[-1] else [])
        )

    def verify(self, view, text):
        """Check each repeated span against literal earlier text and its address."""
        folded = expand_legend(view, text)
        source = re.findall(r"[^\n]*\n|[^\n]+$", text)
        direct = set()
        pos = 0
        repeat = 0
        for row in re.findall(r"[^\n]*\n|[^\n]+$", folded):
            mark = re.fullmatch(
                r"\[L(\d+)(?::(\d+))?(?: = L(\d+)(?::(\d+))?| identical to recent output(?: · [^\n]*)?)\]\n",
                row,
            )
            if not mark:
                assert row == source[pos]
                direct.add(pos)
                pos += 1
                continue
            i = int(mark[1]) - 1
            j = int(mark[2] or mark[1])
            assert i == pos and i < j <= len(source)
            block = source[i:j]
            if mark[3]:
                a = int(mark[3]) - 1
                b = int(mark[4] or mark[3])
                assert 0 <= a < b <= i and all(k in direct for k in range(a, b))
                assert source[a:b] == block
            else:
                assert any(
                    earlier[k : k + len(block)] == block
                    for earlier in self.outputs
                    for k, r in enumerate(earlier)
                    if r == block[0]
                )
            repeat += 1
            pos = j
        assert pos == len(source) and repeat > 0
        return repeat


class Client:
    def __init__(self, path, work):
        self.binary = str(path.resolve(strict=True))
        self.work = str(work)
        self.history = History()
        self.env = {
            "PATH": os.defpath,
            "LC_ALL": "C.UTF-8",
            "XDG_RUNTIME_DIR": self.work,
            "EXACTFOLD_SESSION": "ordinary",
        }
        self.version = self.invoke("--version").decode().strip()

    def invoke(self, *args, data=b"", refusal=False):
        if args == ("purge",):
            self.history = History()
        result = subprocess.run(
            [self.binary, *args],
            input=data,
            capture_output=True,
            env=self.env,
            cwd=self.work,
            check=False,
            timeout=45,
        )
        if refusal and result.returncode == 2 and result.stderr and not result.stdout:
            return None
        if result.returncode or result.stderr:
            raise AssertionError("Unexpected CLI status, content withheld")
        return result.stdout

    def accepts(self, raw, cost):
        reply = self.invoke("--count", data=raw, refusal=True)
        if reply is None:
            return False
        if reply != f"{cost}\n".encode():
            raise AssertionError("Independent source count mismatch")
        return True

    def measure(self, flags, raw, text, cost):
        out = self.invoke(*flags, data=raw)
        display = out.decode()
        n = tokens(display)
        if "-b" not in flags and n > cost:
            raise AssertionError("Ordinary display grew")
        if "-b" in flags and n > int(flags[flags.index("-b") + 1]):
            raise AssertionError("Budget exceeded")
        locations = alias = preview = full_get = short_get = templates = 0
        checked = reordered = hits = directories = combined = 0
        if out != raw:
            key = hashlib.sha256(raw).hexdigest()[:16]
            if key not in display.partition("\n")[0]:
                raise AssertionError("Missing recovery ID")
            if self.invoke("get", key) != raw:
                raise AssertionError("Byte recovery failed")
            full_get = tokens(f"exactfold get {key}") + cost
            rows = raw.split(b"\n")
            if rows[-1] == b"":
                rows.pop()
            first = max(1, (len(rows) - 5) // 2 + 1)
            last = min(len(rows), first + 4)
            selection = f"{first}:{last}"
            selected = self.invoke("get", key, selection)
            expected = b"\n".join(rows[first - 1 : last])
            if last < len(rows) or raw.endswith(b"\n"):
                expected += b"\n"
            if selected != expected:
                raise AssertionError("Range recovery failed")
            short_get = tokens(f"exactfold get {key} {selection}") + tokens(
                selected.decode()
            )
            if display.startswith("[JSONL templates "):
                templates = decode_templates(display, text)
            elif display.startswith(("[JSON ", "[JSONL ")):
                checked = 1
                reordered = int(not decode_table(display, text))
                if reordered and not self.version.startswith(("0.3.", "0.4.", "0.5.")):
                    raise AssertionError("JSON column positions are ambiguous")
            if display.startswith("[locations "):
                locations = 1
                decode_locations(display, text)
            if display.startswith("[hits "):
                hits = 1
                decode_hits(display, text)
            if display.startswith("[directories "):
                directories = 1
                decode_directories(display, text)
            if display.startswith("[aliases "):
                alias = 1
                decode_aliases(display, text)
            if display.startswith("[repeat+aliases "):
                self.history.verify(display, text)
                combined = 1
            preview = int(display.startswith("[preview "))
        self.history.remember(text, display)
        return {
            "n": 1,
            "source": cost,
            "shown": n,
            "pipe": tokens(" | exactfold" + "".join(" " + f for f in flags)),
            "full_get": full_get,
            "short_get": short_get,
            "changes": int(out != raw),
            "alias": alias,
            "locations": locations,
            "hits": hits,
            "directories": directories,
            "combined": combined,
            "template_rows": templates,
            "json_checked": checked,
            "reordered": reordered,
            "preview": preview,
        }


def compare(repo, rev, clients, flags):
    excluded = collections.Counter()
    groups = collections.defaultdict(collections.Counter)
    for cli in clients:
        cli.invoke("purge")
    for group, text in payloads(repo, rev, excluded):
        raw = text.encode()
        cost = tokens(text)
        approvals = [c.accepts(raw, cost) for c in clients]
        if not all(approvals):
            excluded[
                "refused_both"
                if not any(approvals)
                else "refused_new"
                if approvals[0]
                else "refused_old"
            ] += 1
            continue
        old, new = [cli.measure(flags, raw, text, cost) for cli in clients]
        result = groups[group]
        for k in ("n", "source", "pipe"):
            result[k] += old[k]
        for k in (
            "shown",
            "full_get",
            "short_get",
            "changes",
            "alias",
            "locations",
            "hits",
            "directories",
            "combined",
            "template_rows",
            "json_checked",
            "reordered",
            "preview",
        ):
            result[k + "_old"] += old[k]
            result[k + "_new"] += new[k]
        if new["shown"] < old["shown"]:
            result["wins"] += 1
        elif new["shown"] > old["shown"]:
            result["losses"] += 1
        else:
            result["equal"] += 1
    return {"commit": rev, "categories": groups, "excluded": excluded}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("new", type=Path)
    parser.add_argument("root", type=Path)
    parser.add_argument(
        "--manifest", type=Path, default=Path(__file__).with_name("ten-projects.json")
    )
    parser.add_argument("--budget", type=int)
    args = parser.parse_args()
    if args.budget is not None and args.budget < 80:
        parser.error("Budget must be at least 80")
    flags = ["-b", str(args.budget)] if args.budget else []
    by_group = collections.defaultdict(collections.Counter)
    excluded = collections.Counter()
    projects = {}
    with tempfile.TemporaryDirectory() as old, tempfile.TemporaryDirectory() as new:
        clients = (Client(args.old, Path(old)), Client(args.new, Path(new)))
        for name, rev in manifests(args.manifest):
            row = compare(args.root / name, rev, clients, flags)
            projects[name] = row
            excluded.update(row["excluded"])
            for group, data in row["categories"].items():
                by_group[group].update(data)
    print(
        json.dumps(
            {
                "versions": [cli.version for cli in clients],
                "flags": flags,
                "encoding": "o200k_base",
                "projects": projects,
                "categories": dict(by_group),
                "excluded": excluded,
                "total": sum(by_group.values(), collections.Counter()),
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
