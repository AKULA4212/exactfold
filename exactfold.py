"""Local Codex text views. No shell evaluation, network, or transcript editing."""

import argparse
import ast
import collections
import difflib
import hashlib
import itertools
import json
import os
import re
import sqlite3
import stat
import sys
import time
import zlib
from functools import lru_cache
from pathlib import Path

VERSION = "0.1.0"
MAX = 4 * 1024 * 1024
TTL = 7200


class Problem(Exception):
    pass


def cache_dir():
    return (
        Path(os.getenv("XDG_CACHE_HOME") or Path.home() / ".cache")
        / "exactfold"
        / "encoding"
    )


def init():
    """Only this explicit command may download the public encoding."""
    import tiktoken

    os.environ["TIKTOKEN_CACHE_DIR"] = str(cache_dir())
    tiktoken.get_encoding("o200k_base")
    print("o200k_base ready")


@lru_cache(maxsize=1)
def encoder():
    from unittest.mock import patch

    import tiktoken
    import tiktoken.load

    def offline(*a, **k):
        raise Problem("Offline tokenizer file missing or damaged; run exactfold init")

    with (
        patch.dict(os.environ, TIKTOKEN_CACHE_DIR=str(cache_dir())),
        patch.object(tiktoken.load, "read_file", offline),
    ):
        return tiktoken.get_encoding("o200k_base")


def count(s):
    return len(encoder().encode_ordinary(s))


def digest(b):
    return hashlib.sha256(b).hexdigest()[:16]


def state_dir():
    d = Path(os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}")
    if not d.is_absolute():
        raise Problem("No private runtime directory")
    for p in (d, d / "exactfold-v1"):
        if p != d:
            p.mkdir(mode=0o700, exist_ok=True)
        s = p.lstat()
        if not stat.S_ISDIR(s.st_mode) or s.st_uid != os.getuid() or s.st_mode & 0o077:
            raise Problem("Unsafe runtime directory")
    return p


def namespace():
    return digest((os.getenv("CODEX_THREAD_ID") or "local").encode())


def connect():
    db = sqlite3.connect(state_dir() / "views.sqlite", timeout=3)
    db.execute("PRAGMA secure_delete=ON")
    db.executescript("""
    CREATE TABLE IF NOT EXISTS cache(ns TEXT,id TEXT,ts REAL,raw BLOB,PRIMARY KEY(ns,id));
    CREATE TABLE IF NOT EXISTS track(ns TEXT,k TEXT,id TEXT,ts REAL,PRIMARY KEY(ns,k));
    CREATE TABLE IF NOT EXISTS recent(ns TEXT,scope TEXT,ts REAL,hashes BLOB);
    CREATE TABLE IF NOT EXISTS metrics(ns TEXT,mode TEXT,calls INTEGER,src INTEGER,dst INTEGER,PRIMARY KEY(ns,mode));
    """)
    db.execute("BEGIN IMMEDIATE")
    for tbl in ("cache", "track"):
        db.execute(f"DELETE FROM {tbl} WHERE ts<?", (time.time() - TTL,))
    return db


def save(db, ns, ref, raw):
    db.execute(
        "REPLACE INTO cache VALUES(?,?,?,?)",
        (ns, ref, time.time(), zlib.compress(raw, 1)),
    )
    db.execute("""DELETE FROM cache WHERE rowid IN (SELECT rowid FROM
      (SELECT rowid,sum(length(raw)) OVER (ORDER BY ts DESC,rowid DESC) AS bytes,
       row_number() OVER (ORDER BY ts DESC,rowid DESC) AS n FROM cache)
       WHERE bytes>33554432 OR n>256)""")


def fetch(db, ns, ref):
    row = db.execute("SELECT raw FROM cache WHERE ns=? AND id=?", (ns, ref)).fetchone()
    if not row:
        raise Problem(
            "Snapshot not found in this session or expired. Re-read the source."
        )
    raw = zlib.decompress(row[0])
    if digest(raw) != ref:
        raise Problem("Snapshot integrity error")
    return raw


def record(db, ns, mode, a, b):
    db.execute(
        """INSERT INTO metrics VALUES(?,?,1,?,?) ON CONFLICT(ns,mode) DO UPDATE SET
                 calls=calls+1,src=src+excluded.src,dst=dst+excluded.dst""",
        (ns, mode, a, b),
    )


def lines_of(s):
    return s.splitlines(keepends=True)


def numbered(lines, a, b):
    return "".join(f"{i + 1}|{lines[i]}" for i in range(a, b))


def excerpt(lines, indices, c):
    out = []
    end = 0
    for i in indices:
        a = max(0, i - c)
        b = min(len(lines), i + c + 1)
        if a > end:
            out.append(f"… {a - end} lines omitted …\n")
        out.append(numbered(lines, max(a, end), b))
        end = b
    if end < len(lines):
        out.append(f"… {len(lines) - end} lines omitted …\n")
    return "".join(out)


def select(s, q, c):
    lines = lines_of(s)
    terms = [v.casefold() for v in q]
    indices = [
        i for i, line in enumerate(lines) if any(v in line.casefold() for v in terms)
    ]

    outside = []
    j = 0
    for i, line in enumerate(lines):
        while j < len(indices) and indices[j] + c < i:
            j += 1
        if (j == len(indices) or i < indices[j] - c) and CRITICAL.search(line):
            outside.append(i + 1)
    note = ""
    if outside:
        positions = ",".join(str(i) for i in outside[:8])
        note = f"; {len(outside)} possible diagnostics omitted at L{positions}" + (
            "…" if len(outside) > 8 else ""
        )
    return (
        f"{len(indices)} matching lines{note}\n" + excerpt(lines, indices, c)
        if indices
        else f"0 literal matches in {len(lines)} lines{note}\n"
    )


def symbols(s, name):
    try:
        tree = ast.parse(s)
    except (SyntaxError, ValueError, RecursionError):
        raise Problem("Invalid Python source. Use -q or read the original.")
    ls = s.splitlines(keepends=True)
    rows = []

    def visit(node, prefix):
        for v in ast.iter_child_nodes(node):
            if isinstance(v, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
                key = prefix + v.name
                a = min([v.lineno] + [x.lineno for x in v.decorator_list])
                b = v.end_lineno
                if not name:
                    rows.append(
                        f"{a}-{b} {'class' if isinstance(v, ast.ClassDef) else 'def'} {key}\n"
                    )
                elif key == name or v.name == name:
                    rows.append(f"{a}-{b} {key}\n" + "".join(ls[a - 1 : b]) + "\n")
                visit(v, key + ".")
            else:
                visit(v, prefix)

    try:
        visit(tree, "")
    except RecursionError:
        raise Problem("Python nesting too deep")
    return "".join(rows) or "No matching Python definitions\n"


def exact_runs(s):
    out = []
    for line, group in itertools.groupby(lines_of(s)):
        n = sum(1 for _ in group)
        out.append(f"[×{n} identical lines] " + line if n >= 3 else line * n)
    return "".join(out)


def prefixes(s):
    # Consecutive repeated paths/timestamps/fields. Keep every suffix in order.
    lines = lines_of(s)
    i = 0
    out = []
    while i < len(lines):
        group = lines[i : i + 4]
        p = os.path.commonprefix(group) if len(group) == 4 else ""
        p = p[: max((p.rfind(c) for c in "/: \t=|]"), default=-1) + 1]
        if len(p.strip()) < 10:
            out.append(lines[i])
            i += 1
            continue
        j = i + 4
        while j < len(lines) and lines[j].startswith(p):
            j += 1
        out.append(
            f"[prefix next {j - i} lines: {json.dumps(p, ensure_ascii=False)}]\n"
        )
        out.extend(x[len(p) :] for x in lines[i:j])
        i = j
    return "".join(out)


class Num(str):
    pass


def unique(pairs):
    d = dict(pairs)
    if len(d) != len(pairs):
        raise ValueError("duplicate key")
    return d


def js(v):
    if type(v) is Num:
        return str(v)
    if type(v) is dict:
        return "{" + ",".join(js(k) + ":" + js(x) for k, x in v.items()) + "}"
    if type(v) is list:
        return "[" + ",".join(map(js, v)) + "]"
    return json.dumps(v, ensure_ascii=False, allow_nan=False)


def json_view(s, ndjson=False):
    try:

        def parse(text):
            return json.loads(
                text, object_pairs_hook=unique, parse_float=Num, parse_int=Num
            )

        if ndjson:
            rows = s.strip().split("\n")
            if len(rows) < 3 or not all(row.lstrip().startswith("{") for row in rows):
                return None
            v = [parse(x) for x in rows]
            if not all(isinstance(row, dict) and list(row) == list(v[0]) for row in v):
                return None
        else:
            v = parse(s)
        if not isinstance(v, (dict, list)):
            return None
        if (
            isinstance(v, list)
            and len(v) >= 3
            and type(v[0]) is dict
            and v[0]
            and all(type(x) is dict and list(x) == list(v[0]) for x in v)
        ):
            result = (
                "columns "
                + js(list(v[0]))
                + "\n"
                + "".join(js(list(x.values())) + "\n" for x in v)
            )
        else:
            result = js(v) + "\n"
        result.encode()
        return result
    except (ValueError, RecursionError, OverflowError):
        return None


def delta(before, after, old):
    if before == after:
        return f"unchanged vs {old}\n"
    a, b = lines_of(before), lines_of(after)
    if len(a) * len(b) > 12000000:
        # Keep the absolute offsets. Avoid quadratic work on large inventories.
        head = 0
        while head < min(len(a), len(b)) and a[head] == b[head]:
            head += 1
        tail = 0
        while tail < min(len(a), len(b)) - head and a[-tail - 1] == b[-tail - 1]:
            tail += 1
        left = a[head : len(a) - tail]
        right = b[head : len(b) - tail]
        if len(left) + len(right) > 2000:
            return None

        def chunk(prefix, lines):
            return "".join(
                prefix + x + ("" if x.endswith("\n") else "\n\\ No newline at EOF\n")
                for x in lines
            )

        return (
            f"--- {old}\n+++ current\n@@ -{head + bool(left)},{len(left)} +{head + bool(right)},{len(right)} @@\n"
            + chunk("-", left)
            + chunk("+", right)
        )
    diff = difflib.unified_diff(a, b, fromfile=old, tofile="current", n=2)
    return "".join(
        x if x.endswith("\n") else x + "\n\\ No newline at EOF\n" for x in diff
    )


# Fingerprints only for unfiltered, unabridged results. No chains of summaries.
# The expanded CURRENT snapshot is available, independent of older cache entries.
WINDOW = 24
MAX_LINES = 2400
RECENT_TTL = 900
CRITICAL = re.compile(
    r"(?i)\b(?:error\w*|fail\w*|warn\w*|fatal|panic|exception|denied|critical|traceback|timeout|assert\w*|не удалось|ошиб\w*|отказ\w*|предупрежд\w*)\b"
)


def fingerprints(lines, salt):
    return [
        hashlib.blake2b(x.encode(), key=salt, digest_size=16).digest() for x in lines
    ]


def fold(s, previous, salt):
    lines = lines_of(s)
    if not 6 <= len(lines) <= MAX_LINES:
        return None
    ids = fingerprints(lines, salt)
    # Index three complete lines; cap work on very repetitive data.
    index = collections.defaultdict(list)
    for past in [ids, *previous]:
        for i in range(len(past) - 2):
            key = (past[i], past[i + 1], past[i + 2])
            if len(index[key]) < 8:
                index[key].append((past, i))
    out = []
    i = 0
    n = len(lines)
    while i < n:
        size = 0
        loc = None
        for other, j in index.get(tuple(ids[i : i + 3]), ()):
            limit = min(n - i, len(other) - j, i - j if other is ids else n)
            if limit <= size:
                continue
            k = 0
            while k < limit and ids[i + k] == other[j + k]:
                k += 1
            if k > size:
                size = k
                loc = j if other is ids else None
        if size < 5:
            out.append(lines[i])
            i += 1
            continue
        end = i + size
        # Leave boundaries and diagnostic lines verbatim, including duplicates.
        start = i
        for edge in itertools.chain(
            (v for v in range(i + 1, end - 1) if CRITICAL.search(lines[v])), [end - 1]
        ):
            if (
                edge - start >= 4
                and sum(len(x) for x in lines[start + 1 : edge]) >= 105
            ):
                out.append(lines[start])
                where = (
                    "recent output"
                    if loc is None
                    else f"L{loc + start - i + 2}:{loc + edge - i}"
                )
                out.append(f"[L{start + 2}:{edge} identical to {where}]\n")
            else:
                out.extend(lines[start:edge])
            start = edge
        out.append(lines[end - 1])
        i = end
    return "".join(out)


def numbered_runs(s):
    # Only uniform, contiguous line numbers. Keep sparse rg hits as-is.
    lines = lines_of(s)
    i = 0
    out = []
    rx = re.compile(r"^( *)([1-9][0-9]{0,8})([:|\t])")
    while i < len(lines):
        m = rx.match(lines[i])
        if not m:
            out.append(lines[i])
            i += 1
            continue
        a = int(m[2])
        sep = m[3]
        width = len(m[1]) + len(m[2])
        j = i
        rows = []
        while j < len(lines):
            prefix = str(a + j - i).rjust(width) + sep
            if not lines[j].startswith(prefix):
                break
            rows.append(lines[j][len(prefix) :])
            j += 1
        if j - i >= 8:
            out.append(
                f"[L{a}:{a + j - i - 1} consecutive, separator {sep!r}, width {width}]\n"
            )
            out.extend(rows)
        else:
            out.extend(lines[i:j])
        i = j
    return "".join(out)


def recent(db, ns, scope):
    db.execute("DELETE FROM recent WHERE ts<?", (time.time() - RECENT_TTL,))
    items = db.execute(
        "SELECT hashes FROM recent WHERE ns=? AND scope=? ORDER BY rowid DESC LIMIT ?",
        (ns, scope, WINDOW),
    ).fetchall()
    return [[buf[i : i + 16] for i in range(0, len(buf), 16)] for (buf,) in items]


def remember(db, ns, scope, s, salt):
    lines = lines_of(s)
    if 5 <= len(lines) <= MAX_LINES and len(s) >= 160:
        hashes = b"".join(fingerprints(lines, salt))
        db.execute(
            "INSERT INTO recent VALUES(?,?,?,?)", (ns, scope, time.time(), hashes)
        )
        db.execute(
            "DELETE FROM recent WHERE rowid IN (SELECT rowid FROM recent ORDER BY rowid DESC LIMIT -1 OFFSET 128)"
        )


def render(
    s, ref, *, previous=(), salt=b"", old=None, q=(), c=2, outline=False, symbol=None
):
    a = count(s)

    def frame(mode, body):
        return f"[exactfold {mode} · original: exactfold get {ref}]\n" + body

    if q or outline or symbol:
        mode = "matches" if q else "python subset" if symbol else "python outline"
        body = select(s, q, c) if q else symbols(s, symbol)
        v = frame(mode, body)
        return mode, v, a, count(v)
    best = ("raw", s, a, a)
    if a < 100 and old is None:
        return best

    def consider(mode, body):
        nonlocal best
        if body is None or body == s:
            return
        v = frame(mode, body)
        b = count(v)
        if b < best[3] and a - b >= 36 and (a - b) * 10 >= a:
            best = (mode, v, a, b)

    if old:
        consider("diff", delta(old[1], s, old[0]))
        if best[0] == "diff":
            return best
    if s.lstrip().startswith(("[", "{")):
        candidate = json_view(s)
        consider("JSON", candidate)
        if candidate is None:
            consider("JSONL", json_view(s, True))
    if 3 <= s.count("\n") <= 100000:
        r = exact_runs(s)
        consider("runs", r)
        consider("prefix", prefixes(r))
        if len(s) < 500000 and s.count("\n") < 10000:
            consider("numbered", numbered_runs(s))
            consider("repeat", fold(s, previous, salt))
    return best


CREDENTIAL_PATTERN = re.compile(
    r'(?im)-----BE[G]IN [^\n]*PRIVATE KEY-----|\b(?:sk-[a-zA-Z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,})|\b(?:authorization|password|api[_-]?key|access[_-]?token|secret|cookie)["\x27]?\s*[:=]\s*\S+'
)


def validate(raw):
    if len(raw) > MAX:
        raise Problem("Over 4 MiB. Narrow the source first.")
    if b"\x00" in raw:
        raise Problem("Expected UTF-8 text, got binary data")
    try:
        s = raw.decode()
    except UnicodeError:
        raise Problem("Expected UTF-8 text")
    if (
        s.count("\n") > 100000
        or len(lines_of(s)) > 100000
        or re.search(r"[a-zA-Z_]{32768}", s)
    ):
        raise Problem("Too many lines or a very long word. Narrow the source first.")
    if re.search(r"(.)\1{8192}", s):
        raise Problem("Pathological repeated characters. Narrow the source first.")
    if CREDENTIAL_PATTERN.search(s):
        raise Problem("Possible credential: no output or snapshot. Redact at source.")
    return s


def read_source(source):
    if source == "-":
        if sys.stdin.isatty():
            raise Problem("Supply a file or pipe UTF-8 text")
        raw = sys.stdin.buffer.read(MAX + 1)
    else:
        p = Path(source)
        if not p.is_file():
            raise Problem("Expected a regular file")
        with p.open("rb") as f:
            raw = f.read(MAX + 1)
    return raw


def run(args, db, ns):
    if args.cmd == "purge":
        for t in ("track", "cache", "metrics", "recent"):
            db.execute(f"DELETE FROM {t} WHERE ns=?", (ns,))
        return b"Cleared this session.\n"
    if args.cmd == "stats":
        rows = db.execute(
            "SELECT mode,sum(calls),sum(src),sum(dst) FROM metrics WHERE ns=? OR ? GROUP BY mode ORDER BY mode",
            (ns, args.all),
        ).fetchall()
        a = sum(r[2] for r in rows)
        b = sum(r[3] for r in rows)
        return (
            "o200k_base | calls | source | shown (incl. reads)\n"
            + "".join("{} {} {} {}\n".format(*r) for r in rows)
            + f"Full input minus emitted text: {a - b} tokens. Excludes command cost, caching and model replies.\n"
        ).encode()
    if args.cmd == "get":
        raw = fetch(db, ns, args.id)
        s = raw.decode()
        if args.range:
            m = re.fullmatch(r"([1-9]\d*):([1-9]\d*)", args.range)
            if not m or int(m[1]) > int(m[2]):
                raise Problem("Use 1-based FIRST:LAST")
            lines = lines_of(s)
            if int(m[1]) > len(lines):
                raise Problem("Range outside snapshot")
            s = "".join(lines[int(m[1]) - 1 : int(m[2])])
        if args.q:
            s = select(s, args.q, args.C)
        record(db, ns, "read", 0, count(s))
        return s.encode()
    raw = args.raw
    s = args.text
    ref = digest(raw)
    old = None
    if args.baseline:
        if not raw:
            raise Problem("Refusing to checkpoint an empty source")
        key = digest((os.getcwd() + "\0" + args.baseline).encode())
        save(db, ns, ref, raw)
        db.execute("REPLACE INTO track VALUES(?,?,?,?)", (ns, key, ref, time.time()))
        v = f"[baseline stored: {len(lines_of(s))} lines, exactfold get {ref}]\n"
        record(db, ns, "baseline", count(s), count(v))
        return v.encode()
    if args.key:
        key = digest((os.getcwd() + "\0" + args.key).encode())
        prev = db.execute(
            "SELECT id FROM track WHERE ns=? AND k=?", (ns, key)
        ).fetchone()
        if prev:
            try:
                old = (prev[0], fetch(db, ns, prev[0]).decode())
            except Problem:
                pass
    scope = digest(os.getcwd().encode())
    use_recent = not (
        args.q or args.key or args.symbol or args.outline or args.independent
    ) and bool(os.getenv("CODEX_THREAD_ID"))
    past = recent(db, ns, scope) if use_recent else []
    salt = hashlib.sha256(os.getenv("CODEX_THREAD_ID", "").encode()).digest()
    mode, v, a, b = render(
        s,
        ref,
        previous=past,
        salt=salt,
        old=old,
        q=args.q,
        c=args.C,
        outline=args.outline,
        symbol=args.symbol,
    )
    if mode == "raw" and use_recent:
        remember(db, ns, scope, s, salt)
    if mode != "raw" or args.key:
        save(db, ns, ref, raw)
    if args.key:
        if not old:
            v = f"[no prior baseline; new baseline {ref}]\n" + v
        elif old[1] == s:
            v = f"[unchanged · exactfold get {ref}]\n"
            mode = "unchanged"
        elif mode != "diff":
            v = (
                f"[changed vs {old[0]}, {len(lines_of(old[1]))} → {len(lines_of(s))} lines; current view, no diff · exactfold get {ref}]\n"
                + v
            )
        b = count(v)
        db.execute("REPLACE INTO track VALUES(?,?,?,?)", (ns, key, ref, time.time()))
    record(db, ns, ("watch/" + mode) if args.key else mode, a, b)
    return v.encode()


def main():
    os.umask(0o077)
    p = argparse.ArgumentParser(
        description="exactfold [FILE|-] [-q TEXT [-C 2] | --baseline KEY | -k KEY | --outline | -s SYMBOL]  /  exactfold get ID [A:B | -q TEXT]  /  exactfold stats|purge|init"
    )
    p.add_argument("--version", action="version", version=VERSION)
    g = p.add_mutually_exclusive_group()
    g.add_argument(
        "-q", action="append", help="literal, case insensitive, repeat for OR"
    )
    g.add_argument(
        "--baseline", metavar="KEY", help="store original for -k, emit only a receipt"
    )
    g.add_argument("-k", "--key", help="diff against previous call with this label")
    g.add_argument("--outline", action="store_true", help="Python definitions")
    g.add_argument("-s", "--symbol", help="Python symbol, including decorators")
    p.add_argument(
        "--all",
        action="store_true",
        help="stats: aggregate across sessions on this login",
    )
    p.add_argument(
        "--independent", action="store_true", help="do not compare with recent output"
    )
    p.add_argument("-C", type=int, default=2)
    p.add_argument("file", nargs="?", default="-")
    p.add_argument("id", nargs="?")
    p.add_argument("range", nargs="?")
    args = p.parse_intermixed_args()
    args.cmd = args.file if args.file in ("get", "stats", "purge", "init") else "view"
    if args.all and args.cmd != "stats":
        p.error("--all requires stats")
    if args.independent and (args.key or args.baseline):
        p.error("use either --independent or -k")
    if (
        args.baseline == ""
        or args.symbol == ""
        or args.key == ""
        or args.C < 0
        or (args.cmd == "get") != bool(args.id)
        or (args.range and args.q)
        or (
            args.cmd != "view"
            and (args.baseline or args.key or args.outline or args.symbol)
        )
        or (args.cmd in ("stats", "purge", "init") and args.q)
    ):
        p.error("invalid argument combination")
    if args.cmd == "init":
        return init()
    if args.cmd not in ("purge", "stats"):
        encoder()
    if args.cmd == "view":
        # Read stdin before acquiring a write lock, even on a slow pipeline.
        args.raw = read_source(args.file)
        args.text = validate(args.raw)
    db = connect()
    with db:
        result = run(args, db, namespace())
    db.close()
    sys.stdout.buffer.write(result)


def entry():
    try:
        main()
    except BrokenPipeError:
        sys.exit(1)
    except (Problem, OSError, sqlite3.Error, zlib.error, ValueError, ImportError) as e:
        print("exactfold:", e, file=sys.stderr)
        sys.exit(2)


if __name__ == "__main__":
    entry()
