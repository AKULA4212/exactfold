"""Local Codex text views. No shell evaluation, network, or transcript editing."""

import argparse
import collections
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

from _exactfold_budget import MIN_BUDGET, preview, terminal_summaries
from _exactfold_diff import delta, inline_delta, lines_of
from _exactfold_formats import json_candidates, json_view, numeric_rows, pointer_value
from _exactfold_python import SourceError, source_view

__all__ = ["count", "delta", "digest", "entry", "json_view", "render"]

VERSION = "0.2.1"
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


def count(s: str) -> int:
    return len(encoder().encode_ordinary(s))


def digest(b: bytes) -> str:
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


class SnapshotUnavailable(Problem):
    """No matching, unexpired content in this namespace."""


def connect():
    path = state_dir() / "views.sqlite"
    # Set private permissions even when imported as a library under umask 022.
    try:
        fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY | os.O_NOFOLLOW, 0o600)
    except FileExistsError:
        pass
    else:
        os.close(fd)
    info = path.lstat()
    if (
        not stat.S_ISREG(info.st_mode)
        or info.st_uid != os.getuid()
        or info.st_mode & 0o077
    ):
        raise Problem("Unsafe snapshot database")
    db = sqlite3.connect(path, timeout=10)
    db.execute("PRAGMA secure_delete=ON")
    db.executescript("""
    CREATE TABLE IF NOT EXISTS cache(ns TEXT,id TEXT,ts REAL,raw BLOB,PRIMARY KEY(ns,id));
    CREATE TABLE IF NOT EXISTS token_counts(ns TEXT,id TEXT,source INTEGER,receipt INTEGER,PRIMARY KEY(ns,id));
    CREATE TRIGGER IF NOT EXISTS prune_costs AFTER DELETE ON cache
    BEGIN DELETE FROM token_counts WHERE ns=OLD.ns AND id=OLD.id; END;
    CREATE TABLE IF NOT EXISTS track(ns TEXT,k TEXT,id TEXT,ts REAL,PRIMARY KEY(ns,k));
    CREATE TABLE IF NOT EXISTS recent(ns TEXT,scope TEXT,ts REAL,hashes BLOB);
    CREATE TABLE IF NOT EXISTS metrics(ns TEXT,mode TEXT,calls INTEGER,src INTEGER,dst INTEGER,PRIMARY KEY(ns,mode));
    """)
    db.execute("BEGIN IMMEDIATE")
    for tbl in ("cache", "track"):
        db.execute(f"DELETE FROM {tbl} WHERE ts<?", (time.time() - TTL,))
    db.execute("DELETE FROM recent WHERE ts<?", (time.time() - RECENT_TTL,))
    db.commit()  # An expired read must not roll back expiry.
    db.execute("BEGIN IMMEDIATE")
    return db


def unchanged(ref):
    return f"[unchanged · exactfold get {ref}]\n"


def _costs(db, ns, ref, raw):
    """Called only after checking the stored blob against its content ID."""
    pair = db.execute(
        "SELECT source,receipt FROM token_counts WHERE ns=? AND id=?", (ns, ref)
    ).fetchone()
    if pair is None:
        pair = (count(raw.decode()), count(unchanged(ref)))
        db.execute("REPLACE INTO token_counts VALUES(?,?,?,?)", (ns, ref, *pair))
    return pair


def save(db, ns, ref, raw, source_cost=None):
    db.execute(
        "REPLACE INTO cache VALUES(?,?,?,?)",
        (ns, ref, time.time(), zlib.compress(raw, 1)),
    )
    db.execute("DELETE FROM token_counts WHERE ns=? AND id=?", (ns, ref))
    if source_cost is not None:
        db.execute(
            "INSERT INTO token_counts VALUES(?,?,?,?)",
            (ns, ref, source_cost, count(unchanged(ref))),
        )
    db.execute("""DELETE FROM cache WHERE rowid IN (SELECT rowid FROM
      (SELECT rowid,sum(length(raw)) OVER (ORDER BY ts DESC,rowid DESC) AS bytes,
       row_number() OVER (ORDER BY ts DESC,rowid DESC) AS n FROM cache)
       WHERE bytes>33554432 OR n>256)""")


def fetch(db: sqlite3.Connection, ns: str, ref: str) -> bytes:
    row = db.execute("SELECT raw FROM cache WHERE ns=? AND id=?", (ns, ref)).fetchone()
    if not row:
        raise SnapshotUnavailable(
            "Snapshot not found in this session or expired. Re-read the source."
        )
    decoder = zlib.decompressobj()
    raw = decoder.decompress(row[0], MAX + 1)
    if len(raw) > MAX or not decoder.eof or decoder.unused_data or digest(raw) != ref:
        raise Problem("Snapshot integrity error")
    return raw


def record(db, ns, mode, a, b):
    db.execute(
        """INSERT INTO metrics VALUES(?,?,1,?,?) ON CONFLICT(ns,mode) DO UPDATE SET
                 calls=calls+1,src=src+excluded.src,dst=dst+excluded.dst""",
        (ns, mode, a, b),
    )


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
    folded_lines = (line.casefold() for line in lines)
    indices = [
        i for i, line in enumerate(folded_lines) if any(v in line for v in terms)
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


def _source(s, name, related=False):
    try:
        return source_view(s, name, related)
    except SourceError as e:
        raise Problem(str(e)) from e


def symbols(s, name, related=False):
    data = _source(s, name, related)
    return data.body + data.hints


def python_selection(s, ref, names, related, budget):
    data = _source(s, names, related)
    mode = "python subset" if names else "python outline"
    complete = f"[{mode} · exactfold get {ref}]\n" + data.body + data.hints
    if not budget or count(complete) <= budget:
        return mode, complete
    if data.hints:
        core = f"[{mode} · hints omitted · exactfold get {ref}]\n" + data.body
        if count(core) <= budget:
            return mode, core
    note = ""
    if data.hints:
        note = " · hints omitted"
    if data.missing:
        note += f" · {len(data.missing)} missing"
    return "preview", preview(
        s,
        ref,
        budget,
        count,
        CRITICAL,
        outline=None if names else data.body,
        symbol_ranges=data.spans if names else None,
        note=note,
    )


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


# Fingerprints of verbatim source lines only. Omitted lines never become evidence.
# The expanded CURRENT snapshot is available, independent of older cache entries.
WINDOW = 24
MAX_LINES = 2400
RECENT_TTL = 900
CRITICAL = re.compile(
    r"(?i)\b(?:error\w*|fail\w*|warn\w*|fatal|panic|exception|denied|critical|traceback|timeout|assert\w*|\w+(?:Error|Exception)|segfault|aborted|timed out|unreachable|unauthorized|forbidden|не удалось|ошиб\w*|отказ\w*|предупрежд\w*)\b"
)


def fingerprints(lines: list[str], salt: bytes) -> list[bytes]:
    return [
        hashlib.blake2b(x.encode(), key=salt, digest_size=16).digest() for x in lines
    ]


def _repeated_ranges(ids, previous, lines, *, worthwhile=None):
    """Match only complete original lines. No invisible local antecedents."""
    n = len(ids)
    wanted = set(ids)
    seen: dict[bytes, list[tuple[list[bytes], int]]] = collections.defaultdict(list)
    for past in [ids, *previous]:
        for offset, key in enumerate(past):
            if key in wanted and len(seen[key]) < 12:
                seen[key].append((past, offset))
    hidden = bytearray(n)
    protected = bytearray(bool(CRITICAL.search(s)) for s in lines)
    # A repeated transcript must still tell the reader how the run ended.
    start = max(0, len(lines) - 32)
    for position in terminal_summaries([("1", row) for row in lines[start:]]):
        protected[start + position] = 1
    i = 0
    while i < n:
        if protected[i]:
            i += 1
            continue
        length = 0
        source = None
        for other, j in seen[ids[i]]:
            limit = min(n - i, len(other) - j, i - j if other is ids else n)
            if limit <= length:
                continue
            k = 0
            while (
                k < limit
                and not protected[i + k]
                and not (other is ids and hidden[j + k])
                and ids[i + k] == other[j + k]
            ):
                k += 1
            if k > length:
                length = k
                source = j if other is ids else None
        if not length:
            i += 1
            continue
        stop = i + length
        # The boundaries of a large recalled block help orient the reader.
        start = i
        end = stop
        if source is None and (length >= 8 or (i == 0 and stop == n)):
            start += 1
            end -= 1
        # Keep the original CLI policy. The compatibility harness injects
        # the priced rule for newer Rust displays before hiding an interval.
        if worthwhile is None:
            span = sum(len(lines[j]) for j in range(start, end))
            accept = span >= (105 if source is None else 76)
        else:
            accept = start < end and worthwhile(start, end, source)
        if accept and start < end:
            hidden[start:end] = b"\1" * (end - start)
            yield start, end, source
            i = stop
        else:
            i += 1


def fold(s, previous, salt):
    lines = lines_of(s)
    if not 2 <= len(lines) <= MAX_LINES:
        return None
    ids = fingerprints(lines, salt)
    parts = []
    last = 0
    for start, end, source in _repeated_ranges(ids, previous, lines):
        parts.extend(lines[last:start])
        label = f"L{start + 1}:{end}"
        if source is not None:
            marker = f"[{label} = L{source + 1}:{source + end - start}]"
        else:
            snippet = ""
            if end - start <= 6:
                anchor = next((x.strip() for x in lines[start:end] if x.strip()), "")
                if anchor:
                    snippet = " · " + anchor[:22] + ("…" if len(anchor) > 22 else "")
            marker = f"[{label} identical to recent output{snippet}]"
        parts.append(marker + "\n")
        last = end
    if not last:
        return None
    parts.extend(lines[last:])
    return "".join(parts)


def visible_fingerprints(s: str, mode: str, v: str, salt: bytes) -> list[bytes]:
    """Keep only lines actually present verbatim. Boundaries break matches."""
    if len(s) < 160 or not 2 <= s.count("\n") + int(not s.endswith("\n")) <= MAX_LINES:
        return []
    lines = lines_of(s)
    if mode == "raw":
        return fingerprints(lines, salt)
    # A missing line gets a reserved non-match so two separated runs cannot join.
    # Record only exact, contiguous source subsequences rendered in the same order.
    original = set(lines)
    shown = lines_of(v)[1:]
    if len(shown) > MAX_LINES:
        return []
    hashes = fingerprints(shown, salt)
    result = []
    matched = 0
    for i, ln in enumerate(shown):
        if ln in original:
            result.append(hashes[i])
            matched += len(ln)
        elif result and result[-1] != b"\0" * 16:
            result.append(b"\0" * 16)
    return result if matched >= 160 else []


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
    items = db.execute(
        "SELECT hashes FROM recent WHERE ns=? AND scope=? ORDER BY rowid DESC LIMIT ?",
        (ns, scope, WINDOW),
    ).fetchall()
    return [[buf[i : i + 16] for i in range(0, len(buf), 16)] for (buf,) in items]


def remember(db, ns, scope, s, mode, v, salt):
    ids = visible_fingerprints(s, mode, v, salt)
    if ids:
        hashes = b"".join(ids)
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
        return f"[{mode} · exactfold get {ref}]\n" + body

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
        consider("inline diff", inline_delta(old[1], s, old[0]))
        # A unified diff of two single lines would repeat both entire inputs.
        if best[0] == "inline diff" and "\n" not in s.removesuffix("\n"):
            return best
        consider("diff", delta(old[1], s, old[0]))
        if best[0] in ("diff", "inline diff"):
            return best
    if s.lstrip().startswith(("[", "{")):
        got_json = False
        for candidate in json_candidates(s):
            got_json = True
            consider("JSON", candidate)
        if not got_json:
            for candidate in json_candidates(s, True):
                got_json = True
                consider("JSONL", candidate)
        if got_json:
            return best
    if 3 <= s.count("\n") <= 100000:
        r = exact_runs(s)
        consider("runs", r)
        consider("prefix", prefixes(r))
        if r == s or len(r) > len(s) * 0.5:
            consider("numeric", numeric_rows(s, CRITICAL))
        if len(s) < 500000 and s.count("\n") < 10000:
            consider("numbered", numbered_runs(s))
            consider("repeat", fold(s, previous, salt))
    return best


CREDENTIAL_PATTERN = re.compile(
    r"(?i)-----BE[G]IN [^\n]*PRIVATE KEY-----"
    r"|\b(?:sk-[a-zA-Z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})"
    r"|\bbearer[ \t]+[A-Za-z0-9._~+/-]{16,}"
    r"|\b(?:https?|postgres(?:ql)?|mysql|redis|mongodb(?:\+srv)?)://[^/\s:@]+:[^/\s@]+@"
    r'|\b(?:authorization|password|api[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret|secret|cookie)["\x27]?\s*[:=]\s*\S+'
)


# Match a potential oversized word only at its left boundary. Consume
# repeated runs once, even when many of them narrowly miss the limit.
_LONG_WORD = re.compile(r"(?<![^\W\d])[^\W\d]{32768}")
_RUN = re.compile(r"(.)\1{63,}")


def validate(raw: bytes) -> str:
    if len(raw) > MAX:
        raise Problem("Over 4 MiB. Narrow the source first.")
    if b"\x00" in raw:
        raise Problem("Expected UTF-8 text, got binary data")
    try:
        s = raw.decode()
    except UnicodeError:
        raise Problem("Expected UTF-8 text")
    if s.count("\n") + int(not s.endswith("\n")) > 100000 or _LONG_WORD.search(s):
        raise Problem("Too many lines or a very long word. Narrow the source first.")
    if any(m.end() - m.start() > 8192 for m in _RUN.finditer(s)):
        raise Problem("Pathological repeated characters. Narrow the source first.")
    if CREDENTIAL_PATTERN.search(s):
        raise Problem("Possible credential: no output or snapshot. Redact at source.")
    if "\\u" in s:
        # The JSON view decodes escapes. Check an ASCII-decoded copy for
        # credential markers which would become visible only after rendering.
        decoded = re.sub(r"\\u00([0-7][0-9a-fA-F])", lambda m: chr(int(m[1], 16)), s)
        if CREDENTIAL_PATTERN.search(decoded):
            raise Problem(
                "Possible credential: no output or snapshot. Redact at source."
            )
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


def report(rows, as_json=False):
    """Report emitted text separately from the hypothetical full-input baseline."""
    by_mode = {k: {"calls": n, "source": a, "shown": b} for k, n, a, b in rows}
    totals = {
        k: sum(item[k] for item in by_mode.values())
        for k in ("calls", "source", "shown")
    }
    source = totals["source"]
    shown = totals["shown"]
    reads = by_mode.get("read", {}).get("shown", 0)
    # A receipt is not evidence that the whole file would otherwise have
    # been sent. Keep explicit checkpoints outside the filter-only number.
    direct = sum(
        a - b
        for mode, _, a, b in rows
        if mode
        not in {
            "read",
            "baseline",
            "matches",
            "preview",
            "python subset",
            "python outline",
            "JSON selection",
        }
        and not mode.startswith("watch/")
    )
    totals.update(read_tokens=reads, delta=source - shown, ordinary_filter_delta=direct)
    if as_json:
        return (
            json.dumps(
                {"encoding": "o200k_base", "totals": totals, "modes": by_mode},
                sort_keys=True,
            )
            + "\n"
        )
    return (
        "o200k_base | calls | source | shown (incl. reads)\n"
        + "".join("{} {} {} {}\n".format(*r) for r in rows)
        + f"Full input minus emitted text: {source - shown} tokens (includes {reads} restored).\n"
        + f"Ordinary filter alone, before restores: {direct} tokens.\n"
        + "Text estimates only. Excludes command cost, caching and model replies.\n"
    )


def json_selection(s, ref, pointer, budget, *, header):
    value = pointer_value(s, pointer)
    mode = "JSON selection"
    result = (f"[{mode} · exactfold get {ref}]\n" if header else "") + value
    if budget and count(result) > budget:
        # A pointer relative to a subtree would not address the snapshot.
        return "preview", preview(
            value,
            ref,
            budget,
            count,
            CRITICAL,
            structured=False,
            note="JSON selection",
        )
    return mode, result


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
        return report(rows, args.json).encode()
    if args.cmd == "get":
        raw = fetch(db, ns, args.id)
        if args.pointer is not None:
            _, out = json_selection(
                raw.decode(), args.id, args.pointer, args.budget, header=False
            )
            record(db, ns, "read", 0, count(out))
            return out.encode()
        if args.outline or args.symbol:
            _, out = python_selection(
                raw.decode(), args.id, args.symbol, args.related, args.budget
            )
            record(db, ns, "read", 0, count(out))
            return out.encode()
        if not args.range and not args.q:
            total, _ = _costs(db, ns, args.id, raw)
            if args.budget is None or total <= args.budget:
                record(db, ns, "read", 0, total)
                return raw
        s = raw.decode()
        first = 1
        if args.range:
            m = re.fullmatch(r"([1-9]\d*):([1-9]\d*)", args.range)
            if not m or int(m[1]) > int(m[2]):
                raise Problem("Use 1-based FIRST:LAST")
            lines = lines_of(s)
            if int(m[1]) > len(lines):
                raise Problem("Range outside snapshot")
            first = int(m[1])
            s = "".join(lines[first - 1 : int(m[2])])
        v = select(s, args.q, args.C) if args.q else s
        if args.budget and count(v) > args.budget:
            v = preview(
                s,
                args.id,
                args.budget,
                count,
                CRITICAL,
                q=args.q or (),
                c=args.C,
                first=first,
                structured=not args.range,
            )
        record(db, ns, "read", 0, count(v))
        return v.encode()
    raw = args.raw
    s = args.text
    ref = digest(raw)
    old = None
    if args.baseline:
        if not raw:
            raise Problem("Refusing to checkpoint an empty source")
        key = digest((os.getcwd() + "\0" + args.baseline).encode())
        source_cost = count(s)
        save(db, ns, ref, raw, source_cost)
        db.execute("REPLACE INTO track VALUES(?,?,?,?)", (ns, key, ref, time.time()))
        v = f"[baseline stored: {len(lines_of(s))} lines, exactfold get {ref}]\n"
        record(db, ns, "baseline", source_cost, count(v))
        return v.encode()
    if args.key:
        key = digest((os.getcwd() + "\0" + args.key).encode())
        prev = db.execute(
            "SELECT id FROM track WHERE ns=? AND k=?", (ns, key)
        ).fetchone()
        if prev:
            try:
                old = (prev[0], fetch(db, ns, prev[0]).decode())
            except SnapshotUnavailable:
                pass
    if args.against:
        old = (args.against, fetch(db, ns, args.against).decode())
    if args.pointer is not None or args.symbol or args.outline:
        if args.pointer is not None:
            mode, out = json_selection(s, ref, args.pointer, args.budget, header=True)
        else:
            mode, out = python_selection(s, ref, args.symbol, args.related, args.budget)
        a = count(s)
        save(db, ns, ref, raw, a)
        record(db, ns, mode, a, count(out))
        return out.encode()
    watch = bool(args.key or args.against)
    if old and old[1] == s:
        # The digest and the full text matched. No recompression or tokenizer startup.
        a, b = _costs(db, ns, ref, raw)
        if args.key:
            now = time.time()
            db.execute("UPDATE cache SET ts=? WHERE ns=? AND id=?", (now, ns, ref))
            db.execute("UPDATE track SET ts=? WHERE ns=? AND k=?", (now, ns, key))
        record(db, ns, "watch/unchanged", a, b)
        return unchanged(ref).encode()
    scope = digest(os.getcwd().encode())
    use_recent = not (args.q or watch or args.independent) and bool(
        os.getenv("CODEX_THREAD_ID")
    )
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
    )
    if watch:
        if not old:
            v = f"[no prior baseline; new baseline {ref}]\n" + v
        elif mode not in ("diff", "inline diff"):
            v = (
                f"[changed vs {old[0]}, {len(lines_of(old[1]))} → {len(lines_of(s))} lines; current view, no diff · exactfold get {ref}]\n"
                + v
            )
        b = count(v)
    if args.budget and b > args.budget:
        v = preview(
            s,
            ref,
            args.budget,
            count,
            CRITICAL,
            q=args.q or (),
            c=args.C,
            old=old,
            baseline_missing=watch and old is None,
        )
        mode = "preview"
        b = count(v)
    elif use_recent:
        remember(db, ns, scope, s, mode, v, salt)
    if mode != "raw" or watch:
        save(db, ns, ref, raw, a)
    if args.key:
        db.execute("REPLACE INTO track VALUES(?,?,?,?)", (ns, key, ref, time.time()))
    record(db, ns, ("watch/" + mode) if watch else mode, a, b)
    return v.encode()


def main():
    os.umask(0o077)
    p = argparse.ArgumentParser(
        prog="exactfold",
        description="Fold repetitive text or view a recoverable, token-limited excerpt.",
        usage="%(prog)s [FILE|-] [-b N] [-q TEXT | -k KEY | --baseline KEY | --against ID | --outline | -s NAME | --pointer PATH]\n       %(prog)s get ID [A:B | -q TEXT | --outline | -s NAME | --pointer PATH] [-b N]\n       %(prog)s init | stats [--all] [--json] | purge",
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
    g.add_argument(
        "--against",
        metavar="ID",
        help="compare to a fixed snapshot without advancing a key",
    )
    p.add_argument(
        "-b",
        "--budget",
        metavar="N",
        type=int,
        help=f"opt into a bounded preview, minimum {MIN_BUDGET} text tokens",
    )
    g.add_argument(
        "--pointer", metavar="PATH", help="read a JSON value, e.g. /items/0/name"
    )
    g.add_argument("--outline", action="store_true", help="Python definitions")
    g.add_argument(
        "-s",
        "--symbol",
        action="append",
        help="Python definition and decorators, repeat to select multiple",
    )
    p.add_argument(
        "--related",
        action="store_true",
        help="include possible same-file references with -s",
    )
    p.add_argument(
        "--all",
        action="store_true",
        help="stats: aggregate across sessions on this login",
    )
    p.add_argument(
        "--independent", action="store_true", help="do not compare with recent output"
    )
    p.add_argument(
        "--json", action="store_true", help="stats: machine-readable token ledger"
    )
    p.add_argument("-C", type=int, default=2)
    p.add_argument("file", nargs="?", default="-")
    p.add_argument("id", nargs="?")
    p.add_argument("range", nargs="?")
    args = p.parse_intermixed_args()
    args.cmd = args.file if args.file in ("get", "stats", "purge", "init") else "view"
    if args.budget is not None and (
        args.budget < MIN_BUDGET or args.cmd not in ("view", "get")
    ):
        p.error(f"--budget is for text views and must be at least {MIN_BUDGET}")
    if args.against is not None and not re.fullmatch(r"[a-f0-9]{16}", args.against):
        p.error("--against requires a snapshot ID")
    if (args.all or args.json) and args.cmd != "stats":
        p.error("--all and --json require stats")
    if args.related and not args.symbol:
        p.error("--related requires -s")
    if args.independent and (args.key or args.baseline or args.against):
        p.error("use either --independent or -k")
    if (
        (args.q and "" in args.q)
        or args.baseline == ""
        or (
            args.symbol
            and any(
                not name or not all(part.isidentifier() for part in name.split("."))
                for name in args.symbol
            )
        )
        or args.key == ""
        or args.C < 0
        or (args.cmd == "get") != bool(args.id)
        or (
            args.range
            and (args.q or args.outline or args.symbol or args.pointer is not None)
        )
        or (args.cmd != "view" and (args.baseline or args.key or args.against))
        or (
            args.cmd in ("stats", "purge", "init")
            and (args.q or args.outline or args.symbol or args.pointer is not None)
        )
    ):
        p.error("invalid argument combination")
    if args.cmd == "init":
        return init()
    if args.cmd == "view":
        # Read stdin before acquiring a write lock, even on a slow pipeline.
        args.raw = read_source(args.file)
        args.text = validate(args.raw)
        if not (args.key or args.against):
            encoder()
    db = connect()
    try:
        with db:
            result = run(args, db, namespace())
    finally:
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
