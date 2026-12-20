"""Decode the displayed replacements without using the renderer's matcher."""

import json
import os
import random
import re
import subprocess
import sys
import tempfile
import unittest

import exactfold as ef
from _exactfold_diff import first_difference, inline_delta


def apply_replacements(before: str, display: str):
    """Minimal independent reader. Fail on off-by-one positions or omitted edits."""
    data = before.split("\n")
    lines = [line + "\n" for line in data[:-1]]
    if data[-1]:
        lines.append(data[-1])
    items = iter(display.splitlines())
    if not next(items).startswith("--- ") or next(items) != "+++ current":
        raise ValueError("missing IDs")
    if "JSON-quoted" not in next(items):
        raise ValueError("unclear encoding")
    seen = set()
    for item in items:
        m = re.fullmatch(r"L(\d+) C(\d+)", item)
        if not m:
            raise ValueError("missing coordinates")
        i, c = int(m[1]) - 1, int(m[2]) - 1
        if i in seen or i < 0 or c < 0:
            raise ValueError("overlapping edits")
        seen.add(i)
        old, new = next(items), next(items)
        if not old.startswith("- ") or not new.startswith("+ "):
            raise ValueError("missing fragments")
        x, y = json.loads(old[2:]), json.loads(new[2:])
        if not lines[i].startswith(x, c):
            raise ValueError("old content mismatch")
        lines[i] = lines[i][:c] + y + lines[i][c + len(x) :]
    return "".join(lines)


def trial(rng):
    symbols = [
        "猫",
        "e\u0301",
        "Å",
        "🚲",
        "Ж",
        '"\t\\',
        "\u2028",
        "\u2029",
        "\x85",
        "A",
        "2",
    ]
    a, b = [], []
    for _ in range(rng.randrange(1, 7)):
        prefix = rng.choice(symbols) * rng.randrange(180, 530)
        suffix = rng.choice(symbols) * rng.randrange(150, 480)
        middle = "".join(rng.choices(symbols, k=rng.randrange(6, 32)))
        a.append(
            prefix
            + rng.choice(["before", ""])
            + middle
            + "123"
            + suffix
            + rng.choice(["\n", "\r\n"])
        )
        b.append(
            prefix
            + rng.choice(["after", ""])
            + middle
            + "456"
            + suffix
            + rng.choice(["\n", "\r\n"])
        )
    if rng.random() < 0.5:
        b[-1] = b[-1].removesuffix("\n").removesuffix("\r")
    return "".join(a), "".join(b)


class InlineDiff(unittest.TestCase):
    def test_exact_replacement_from_display(self):
        rng = random.Random(7411)
        for _ in range(160):
            a, b = trial(rng)
            rendered = inline_delta(a, b, ef.digest(a.encode()))
            self.assertIsNotNone(rendered)
            self.assertEqual(apply_replacements(a, rendered), b)

    def test_common_prefix_does_not_consume_a_repeated_suffix(self):
        for x, y in [("", "v"), ("foo", ""), ("ž", "🎵"), ("123", "123123")]:
            a = "a" * 8600 + x + "a" * 1200
            b = "a" * 8600 + y + "a" * 1200
            v = inline_delta(a, b, "old")
            self.assertEqual(apply_replacements(a, v), b)
        self.assertEqual(first_difference("a" * 8192, "a" * 8192 + "b"), 8192)
        self.assertEqual(first_difference("123", "12"), 2)

    def test_line_count_or_extensive_edits_fall_back(self):
        x = "0123456789" * 80
        self.assertIsNone(inline_delta(x, x, "old"))
        self.assertIsNone(inline_delta(x, x + "\nnew\n", "old"))
        self.assertIsNone(inline_delta("one", "two", "old"))
        self.assertIsNone(inline_delta(x, "a" * 800, "old"))
        self.assertIsNone(inline_delta((x + "1\n") * 65, (x + "2\n") * 65, "old"))

    def test_multiple_changes_and_endings(self):
        prefix = "первая строка\r\n" + "node🎡" * 1000
        suffix = "Z" * 5000
        a = prefix + "old:1;keep=17;old:2" + suffix + "\r\nsame\n"
        b = prefix + "new:3;keep=17;new:4" + suffix + "\r\nsame"
        display = inline_delta(a, b, "old")
        self.assertIn("new:3;keep=17;new:4", display)
        self.assertEqual(apply_replacements(a, display), b)

    def test_very_large_scalar_change_can_use_unified_diff(self):
        a = "small\r\n" * 500 + "end\n"
        b = a.removesuffix("end\n") + "done\n"
        result = ef.render(b, ef.digest(b.encode()), old=(ef.digest(a.encode()), a))
        self.assertEqual(result[0], "diff")

    def test_minified_document_cli_and_receipts(self):
        before = json.dumps(
            [{"item": x, "status": "healthy"} for x in range(800)],
            separators=(",", ":"),
        )
        after = before.replace(
            '"item":500,"status":"healthy"', '"item":500,"status":"offline"'
        )
        with tempfile.TemporaryDirectory() as d:

            def cli(*args, s=""):
                return subprocess.run(
                    [sys.executable, ef.__file__, *args],
                    env={**os.environ, "XDG_RUNTIME_DIR": d},
                    input=s.encode(),
                    capture_output=True,
                    check=True,
                    timeout=20,
                ).stdout.decode()

            cli("--baseline", "test", s=before)
            result = cli("-k", "test", s=after)
            header, body = result.split("\n", 1)
            self.assertIn("inline diff", header)
            self.assertNotIn("no diff", header)
            self.assertIn(ef.digest(after.encode()), header)
            self.assertLess(ef.count(result), ef.count(after) // 10)
            self.assertEqual(apply_replacements(before, body), after)
            self.assertEqual(cli("get", ef.digest(after.encode())), after)
            self.assertIn(
                "watch/inline diff", json.loads(cli("stats", "--json"))["modes"]
            )


if __name__ == "__main__":
    unittest.main()
