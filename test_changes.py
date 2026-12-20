"""Reapply generated patches independently of the comparison implementation."""

import random
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from _exactfold_diff import delta, lines_of


def unpack_delta(original, patch):
    """Small strict reader for unified diff output, used only in tests."""
    src = lines_of(original)
    out = []
    rows = lines_of(patch)
    if not rows[0].startswith("--- ") or rows[1] != "+++ current\n":
        raise ValueError("Unexpected patch header")
    idx = 2
    pos = 0
    while idx < len(rows):
        header = re.fullmatch(
            r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@\n", rows[idx]
        )
        if not header:
            raise ValueError("Invalid hunk")
        i, n, j, m = [int(x or "1") for x in header.groups()]
        start = i - int(n > 0)
        if start < pos or start > len(src):
            raise ValueError("Unordered hunks")
        out.extend(src[pos:start])
        pos = start
        new_start = len(out)
        if new_start != j - int(m > 0):
            raise ValueError("Bad new offset")
        idx += 1
        while idx < len(rows) and not rows[idx].startswith("@@ "):
            prefix = rows[idx][0]
            text = rows[idx][1:]
            idx += 1
            if idx < len(rows) and rows[idx] == "\\ No newline at end of file\n":
                text = text[:-1]
                idx += 1
            if prefix not in " +-":
                raise ValueError("Unknown marker")
            if prefix in " -":
                if src[pos] != text:
                    raise ValueError("Diff doesn't match original")
                pos += 1
            if prefix in " +":
                out.append(text)
        if pos - start != n or len(out) - new_start != m:
            raise ValueError("Incorrect hunk counts")
    out.extend(src[pos:])
    return "".join(out)


def random_pair(rng, size, edits):
    alphabet = [
        "линия",
        "PASS",
        "🧑‍💻",
        "\t",
        " ",
        "+++",
        "---",
        "\\ No newline at end of file",
        "\u2028",
        "区分",
        "ERROR",
        "1.25",
        "0",
        "",
    ]
    density = rng.choice([0, 0.1, 0.8, 1])
    before = [
        (f"row {i}" if rng.random() < density else rng.choice(alphabet))
        + rng.choice(["\n", "\r\n"])
        for i in range(size)
    ]
    after = before.copy()
    for _ in range(edits):
        at = rng.randrange(len(after) + 1)
        n = rng.randrange(0, 5)
        after[at : at + n] = [
            rng.choice(alphabet) + "\n" for _ in range(rng.randrange(5))
        ]
    a, b = "".join(before), "".join(after)
    return a[:-1] if rng.randrange(3) == 0 else a, b[:-1] if rng.randrange(
        3
    ) == 0 else b


class Differences(unittest.TestCase):
    def assert_rebuild(self, a, b, n=2):
        view = delta(a, b, "before", context=n)
        if a == b:
            self.assertIn("unchanged", view)
        else:
            self.assertEqual(unpack_delta(a, view), b)

    def test_sparse_edits(self):
        a = "".join(f"row {i} still operational\n" for i in range(12000))
        b = a.replace("row 1 ", "offline ").replace("row 11800 ", "restarting ")
        v = delta(a, b, "before")
        self.assertEqual(unpack_delta(a, v), b)
        self.assertIn("offline", v)
        self.assertIn("restarting", v)
        self.assertEqual(v.count("\n@@ -"), 2)
        self.assertLess(len(v), 600)

    def test_insertion_and_removal_across_large_file(self):
        rows = [f"event={i}\n" for i in range(20_000)]
        new = rows[:10] + ["new event\n"] + rows[10:19000] + rows[19003:] + ["done\n"]
        a, b = "".join(rows), "".join(new)
        self.assertLess(len(delta(a, b, "before")), 600)
        self.assert_rebuild(a, b)

    def test_repeated_values(self):
        a = "passed\n" * 12000
        b = "skipped\n" + "passed\n" * 11998 + "failed\n"
        self.assert_rebuild(a, b)
        self.assertLess(len(delta(a, b, "before")), 300)

    def test_line_endings_and_boundaries(self):
        for a, b in [
            ("", "a"),
            ("b", ""),
            ("one\r\n", "one\n"),
            ("A\n\n", "A\n"),
            ("x", "x\n"),
            ("x\r", "x"),
            ("a\u2028z\n", "a\u2028w\n"),
            ("A\n", "A\nB"),
            ("marker\n", "@@ -1 +1 @@\n"),
        ]:
            for n in (0, 1, 2, 20):
                with self.subTest(a=a, b=b, n=n):
                    self.assert_rebuild(a, b, n)

    def test_random_diffs(self):
        rng = random.Random(74104)
        for _ in range(250):
            a, b = random_pair(rng, rng.randint(0, 650), rng.randint(1, 35))
            self.assert_rebuild(a, b, rng.randrange(6))

    @unittest.skipUnless(shutil.which("patch"), "requires patch")
    def test_gnu_patch(self):
        with tempfile.TemporaryDirectory() as d:
            src = Path(d) / "before"
            for a, b in [
                ("one\ntwo\nthree\n", "four\none\ntwo\nthree\nfive\n"),
                ("zero\none", "zero\ntwo"),
                ("a\n" * 300 + "tail\n", "b\n" + "a\n" * 300 + "end\n"),
            ]:
                src.write_bytes(a.encode())
                proc = subprocess.run(
                    ["patch", "--batch", "--fuzz=0", "--binary", "before"],
                    input=delta(a, b, "before").encode(),
                    cwd=d,
                    capture_output=True,
                    check=False,
                    timeout=10,
                )
                self.assertEqual(proc.returncode, 0, proc.stdout)
                self.assertEqual(src.read_bytes(), b.encode())


if __name__ == "__main__":
    unittest.main()
