"""Run the original Python suite and cross-check comparable Rust operations.

No changes to the original assertions. The reference owns Python-only helpers
(replay, monkey-patched clocks and direct sqlite3 internals). See the Rust
integration tests for the database and CLI boundaries.
"""

import argparse
import collections
import functools
import json
import re
import subprocess
import sys
import unittest
from pathlib import Path

import _exactfold_budget as budget
import _exactfold_diff as diff
import _exactfold_formats as formats
import exactfold as ref

# 0.4 keeps test summaries visible but no longer labels an empty
# counter as an alert. Use the reference's injectable predicate to check
# every preview under the new rule. Also run the old rule and report how
# many results actually changed. The original Python CLI remains untouched.
_EMPTY_COUNTER = re.compile(
    r"(?<![\w.])(?:"
    r"(?:0|no)[ \t]+(?:errors?|failures?|failed|exceptions?|warnings?|timeouts?)"
    r"|(?:errors?|failures?|failed|exceptions?|warnings?|timeouts?)[ \t]*[:=][ \t]*0"
    r")(?!\w|\.\d)",
    re.IGNORECASE,
)


class NonemptyCounters:
    def __init__(self, base):
        self.base = base

    def search(self, text):
        line = _EMPTY_COUNTER.sub(lambda m: " " * len(m[0]), text)
        return self.base.search(line)


def priced_fold(s, previous, salt):
    """Use the Python interval matcher, author and price every new marker."""
    lines = ref.lines_of(s)
    if not 2 <= len(lines) <= ref.MAX_LINES:
        return None

    def label(a, b):
        return f"L{a + 1}" if b == a + 1 else f"L{a + 1}:{b}"

    def marker(a, b, source):
        if source is not None:
            return f"[{label(a, b)} = {label(source, source + b - a)}]\n"
        hint = ""
        if b - a <= 6:
            example = next((r.strip() for r in lines[a:b] if r.strip()), "")
            if example:
                hint = " · " + example[:22] + ("…" if len(example) > 22 else "")
        return f"[{label(a, b)} identical to recent output{hint}]\n"

    def worthwhile(a, b, source):
        original = "".join(lines[a:b])
        minimum = 52 if source is None else 38
        return (
            len(original.encode()) >= minimum
            and ref.count(original) >= ref.count(marker(a, b, source)) + 5
        )

    ids = ref.fingerprints(lines, salt)
    parts = []
    last = 0
    for a, b, source in ref._repeated_ranges(
        ids, previous, lines, worthwhile=worthwhile
    ):
        parts.extend(lines[last:a])
        parts.append(marker(a, b, source))
        last = b
    if not last:
        return None
    parts.extend(lines[last:])
    return "".join(parts)


def compact_diagnostic(source, key, limit, count, critical, context):
    """Price a plain numeric diagnostic preview with the Python ranker.

    This oracle applies to the historical tests. It reuses their independent
    ranking, clipping and tokenizer. The Rust-only toolchain evidence queue
    is tested separately on actual compiler and test output.
    """
    rows = budget._window(ref.lines_of(source))
    _, alerts, summaries, order = budget._rank(rows, (), context, critical, False, {})
    if not alerts:
        raise AssertionError("Compact diagnostic without an alert")

    def build(items):
        visible = sum(
            i in alerts
            and (not clipped or bool(critical.search(text.partition("|")[2])))
            for i, text, clipped in items
        )
        cuts = sum(clipped for _, _, clipped in items)
        label = f"[preview {len(items)}/{len(rows)} alerts {visible}/{len(alerts)}"
        if cuts:
            label += f" clipped {cuts}"
        return (
            label
            + f" · exactfold get {key}]\n"
            + "".join(text for _, text, _ in sorted(items))
        )

    room = limit - count(build([]))
    important = set(alerts).union(summaries)
    target = max(10, room // min(3, len(important)))
    selected = []
    first_clip = count(" clipped 1")
    spent = skipped = 0
    for i in order:
        label, line = rows[i]
        plain = line.removesuffix("\n").removesuffix("\r")
        cap = max(12, room - 4)
        if i in important and len(important) > 1:
            cap = min(cap, max(16, target))
        prefix = label + "|"
        text = prefix + plain + "\n"
        cut = len(plain) > cap * 8 or count(text) > cap
        if cut:
            part = budget._fragment(
                plain, alerts.get(i, 0), max(4, cap - count(prefix) - 2), count
            )
            if not part:
                continue
            text = prefix + part + "\n"
        cost = count(text) + (first_clip if cut else 0)
        if selected and spent + cost > room:
            skipped += 1
            if skipped >= 16 or room - spent < 5:
                break
            continue
        if cut:
            first_clip = 0
        selected.append((i, text, cut))
        spent += cost
        if spent > room + 8:
            break
    while selected and count(build(selected)) > limit:
        selected.pop()
    return build(selected)


def flat_template(source, key, prior):
    """Build the complete alternative for uniform flat JSONL from source."""
    rows = [json.loads(row) for row in source.splitlines()]
    names = list(rows[0])
    assert all(list(row) == names for row in rows)
    assert source == "".join(json.dumps(row) + "\n" for row in rows)
    fixed = {
        name: json.dumps(rows[0][name])
        for name in names
        if all(json.dumps(row[name]) == json.dumps(rows[0][name]) for row in rows)
    }
    changing = [name for name in names if name not in fixed]
    layout = ", ".join(json.dumps(name) + ": " + fixed.get(name, "?") for name in names)
    data = "".join(
        "A " + json.dumps([row[k] for k in changing], separators=(",", ":")) + "\n"
        for row in rows
    )
    text = (
        f"[JSONL templates · exactfold get {key}]\n"
        "Each bare ? takes the next value from the matching row\n"
        f"A {{{layout}}}\n--\n{data}"
    )
    cost = ref.count(text)
    return ["JSONL templates", text, prior[2], cost] if cost < prior[3] else prior


def as_json(obj):
    return json.loads(json.dumps(obj, default=list))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary")
    parser.add_argument("probe")
    args = parser.parse_args()
    binary = str(Path(args.binary).resolve(strict=True))
    counts = collections.Counter()
    probe = subprocess.Popen(
        [args.probe], stdin=subprocess.PIPE, stdout=subprocess.PIPE
    )

    def rust(*values):
        name = values[0]
        counts[name] += 1
        probe.stdin.write(json.dumps(values, default=list).encode() + b"\n")
        probe.stdin.flush()
        line = probe.stdout.readline()
        if not line:
            raise RuntimeError(f"probe closed during {name}")
        return json.loads(line)

    def same(python, native, operation):
        if as_json(python) != native:
            raise AssertionError(
                f"Rust mismatch in {operation} (inputs and outputs withheld)"
            )

    def instrument(module, name, candidate):
        original = getattr(module, name)

        @functools.wraps(original)
        def checked(*a, **kw):
            try:
                result = original(*a, **kw)
            except (ValueError, ref.Problem):
                if candidate(*a, **kw) is not None:
                    raise AssertionError(f"Rust accepted rejected input in {name}")
                raise
            if name == "json_candidates":
                result = list(result)
            native = candidate(*a, **kw)
            if name == "preview" and _EMPTY_COUNTER.search(a[0]):
                alternate = (*a[:4], NonemptyCounters(a[4]), *a[5:])
                expected = original(*alternate, **kw)
                if expected != result:
                    counts["new_zero_counter_policy"] += 1
                result = expected
            if name == "preview" and re.match(r"\[preview \d+/\d+ · alerts ", result):
                # Queries, pointers, changed rows and other selectors have
                # their own headers. This path is only for plain log rows.
                if kw.get("q") or kw.get("old"):
                    raise AssertionError("Unexpected diagnostic scope")
                result = compact_diagnostic(
                    *a[:4], NonemptyCounters(a[4]), kw.get("c", 2)
                )
                counts["compact_log_previews"] += 1
            if name == "render" and result[0] == "JSONL":
                # Check the alternative byte for byte while the unchanged
                # historical assertions still exercise the Python table.
                same(flat_template(a[0], a[1], result), native, name)
                counts["flat_jsonl"] += 1
                return result
            if name == "fold":
                expected = priced_fold(*a, **kw)
                if expected != result:
                    counts["priced_repeats"] += 1
                result = expected
            same(result, native, name)
            return iter(result) if name == "json_candidates" else result

        setattr(module, name, checked)

    def selected(s, name, related=False):
        names = [name] if isinstance(name, str) else name or []
        view = rust("python", s, names, related)
        if view is not None:
            return view[0] + view[2]

    def render(s, ref, *, previous=(), salt=b"", old=None, **kw):
        if kw:
            raise AssertionError("unhandled render options")
        return rust("render", s, ref, previous, salt, old)

    def checked_json(s, ndjson=False, strict=False):
        mode = "JSONL" if ndjson else "JSON"
        views = [body for label, body in rust("json", s) if label == mode]
        if strict:
            views = [
                v
                for v in views
                if not v.startswith(("Only arrays", "fixed per row", "restore rows"))
            ]
        return views

    def change_view(before, after):
        rows, mates = rust("changes", before, after)
        return [rows, {str(k): v for k, v in mates}]

    def preview(
        s,
        ref,
        limit,
        count,
        critical,
        *,
        q=(),
        c=2,
        old=None,
        structured=True,
        baseline_missing=False,
    ):
        return rust(
            "preview",
            s,
            ref,
            limit,
            [x.casefold() for x in q],
            c,
            old,
            structured,
            baseline_missing,
        )

    def validate(raw):
        try:
            s = raw.decode()
        except UnicodeDecodeError:
            # Exercise invalid bytes at the real stdin boundary.
            cmd = subprocess.run(
                [binary, "--count"], input=raw, capture_output=True, check=False
            )
            if (cmd.returncode, cmd.stdout) != (2, b""):
                raise AssertionError("invalid input reached stdout")
            return None
        return s if rust("validate", s) is None else None

    for module in (diff, ref):
        instrument(
            module,
            "delta",
            lambda a, b, old, context=2: rust("delta", a, b, old, context),
        )
    instrument(diff, "inline_delta", lambda a, b, old: rust("inline", a, b, old))
    instrument(diff, "first_difference", lambda a, b: rust("first", a, b))
    instrument(diff, "change_view", change_view)
    instrument(formats, "json_rows", lambda s: rust("rows", s))
    instrument(formats, "pointer_value", lambda s, p: rust("pointer", s, p))
    instrument(formats, "json_candidates", checked_json)
    instrument(formats, "numeric_rows", lambda s, critical: rust("numeric", s))
    instrument(budget, "preview", preview)
    instrument(ref, "symbols", selected)
    instrument(
        ref,
        "json_view",
        lambda s, ndjson=False: next(iter(checked_json(s, ndjson, True)), None),
    )
    instrument(
        ref, "select", lambda s, q, c: rust("select", s, [t.casefold() for t in q], c)
    )
    instrument(ref, "render", render)
    instrument(ref, "prefixes", lambda s: rust("prefix", s))
    instrument(ref, "exact_runs", lambda s: rust("runs", s))
    instrument(ref, "numbered_runs", lambda s: rust("numbered", s))
    instrument(
        ref, "fingerprints", lambda rows, salt: rust("hashes", "".join(rows), salt)
    )
    instrument(
        ref, "fold", lambda s, previous, salt: rust("fold", s, "", previous, salt)
    )
    instrument(
        ref,
        "visible_fingerprints",
        lambda s, mode, v, salt: rust("visible", s, mode, v, salt),
    )
    instrument(ref, "validate", validate)
    instrument(ref, "count", lambda s: rust("count", s))

    run = subprocess.run

    def expected_stats(raw):
        # Extend only the reference report. Derive the new fields from the
        # old CLI's per-mode input ledger and compare the entire byte string.
        if raw.startswith(b"{"):
            report = json.loads(raw)
            total = report["totals"]
            credit = sum(
                mode["source"]
                for name, mode in report["modes"].items()
                if name in {"save", "baseline"}
            )
            total["checkpoint_source"] = credit
            total["delta_without_checkpoint_credit"] = total["delta"] - credit
            return (json.dumps(report, sort_keys=True) + "\n").encode()
        credit = sum(
            int(v)
            for v in re.findall(
                rb"^(?:save|baseline) \d+ (\d+) \d+$", raw, re.MULTILINE
            )
        )
        line = re.search(
            rb"^Full input minus emitted text: (-?\d+) .*\n", raw, re.MULTILINE
        )
        if not line:
            raise AssertionError("Unexpected reference ledger")
        adjusted = int(line[1]) - credit
        extra = (
            f"Excluding save and baseline inputs, including their receipts: {adjusted} tokens.\n"
        ).encode()
        return raw[: line.end()] + extra + raw[line.end() :]

    def paired(cmd, *a, **kw):
        output = run(cmd, *a, **kw)
        if list(cmd[:2]) != [sys.executable, ref.__file__]:
            return output
        env = kw["env"]
        isolated = Path(env["XDG_RUNTIME_DIR"]) / "rust"
        isolated.mkdir(exist_ok=True, mode=0o700)
        options = {**kw, "env": {**env, "XDG_RUNTIME_DIR": str(isolated)}}
        # The reference selects a namespace with CODEX_THREAD_ID alone.
        # An inherited 0.4 session would override the cross-thread fixture.
        options["env"].pop("EXACTFOLD_SESSION", None)
        second = run([binary, *cmd[2:]], *a, **options)
        if (
            env.get("XDG_CACHE_HOME") == env["XDG_RUNTIME_DIR"]
            and kw.get("input") == b"ok"
        ):
            # 0.2.1 requires its downloaded vocabulary. The Rust executable
            # must work with an empty cache and the network disconnected.
            if output.returncode != 2 or (second.returncode, second.stdout) != (
                0,
                b"ok",
            ):
                raise AssertionError("offline behavior")
            counts["embedded_vocabulary"] += 1
        else:
            expected = output.stdout
            if cmd[2:3] == ["stats"] and output.returncode == 0:
                expected = expected_stats(expected)
                counts["checkpoint_reports"] += 1
            if "-s" in cmd and expected.startswith(b"[preview "):
                head, line, body = expected.partition(b"\n")
                if b"definition excerpt" in head and b"alerts " in head:
                    fields, marker, key = head.rpartition(" · exactfold get ".encode())
                    assert marker
                    expected = (
                        fields.replace(" · ".encode(), b" ")
                        + marker
                        + key
                        + line
                        + body
                    )
                    counts["compact_definition_header"] += 1
            if (output.returncode, expected) != (second.returncode, second.stdout):
                raise AssertionError("CLI output or status mismatch")
            counts["paired_cli"] += 1
        return output

    subprocess.run = paired
    try:
        cases = unittest.defaultTestLoader.discover(str(Path(__file__).parent))
        result = unittest.TextTestRunner().run(cases)
        print(json.dumps(counts, sort_keys=True))
    finally:
        subprocess.run = run
        probe.stdin.close()
        probe.stdout.close()
        if probe.wait(timeout=10) != 0:
            raise RuntimeError("comparison process failed")
    return not result.wasSuccessful()


if __name__ == "__main__":
    sys.exit(main())
