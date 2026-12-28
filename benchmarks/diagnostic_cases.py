"""Additional fixtures kept separate from the initial diagnostic experiments."""

from __future__ import annotations

import shutil
import subprocess
import sys
from pathlib import Path

from failures import Case, failed


def checks(work: Path):
    # Both exceptions originate in helpers. Locations in the test module
    # and user-visible messages matter more than the Python library frames.
    source = "def require_group(n):\n    raise ValueError(f'group G{n} closed')\n"
    source += "def require_file():\n    raise OSError('spool R-248 unavailable')\n"
    for i in range(125):
        source += f"def test_ok_{i:03d}(): assert {i} >= 0\n"
        if i == 38:
            source += "def test_red(): require_group(412)\n"
        elif i == 95:
            source += "def test_blue(): require_file()\n"
    (work / "test_jobs.py").write_text(source, encoding="utf-8")
    for mode, extra in [
        ("short", ["-rN", "--color=no"]),
        ("long", ["--color=no"]),
        ("native", ["--color=no"]),
        ("line", ["--color=no"]),
        ("short", ["--color=yes"]),
    ]:
        yield Case(
            "jobs-" + mode + "-" + extra[-1],
            failed(
                work,
                sys.executable,
                "-m",
                "pytest",
                "-v",
                f"--tb={mode}",
                *extra,
                "test_jobs.py",
            ),
            {
                "one": "test_red",
                "two": "test_blue",
                "file": "test_jobs.py",
                "cause1": "G412",
                "cause2": "R-248",
                "summary": "2 failed",
            },
        )

    suite = "import unittest\nclass Rows(unittest.TestCase):\n"
    suite += "".join(f"    def test_normal_{n:03} (self): pass\n" for n in range(65))
    suite += """    def test_required(self):
        raise KeyError('empty record VQ-97')
    def test_owner(self):
        self.assertEqual('sales', 'warehouse', 'owner mismatch')
unittest.main(verbosity=2)
"""
    (work / "rows.py").write_text(suite, encoding="utf-8")
    yield Case(
        "unittest-mixed",
        failed(work, sys.executable, "-I", "rows.py"),
        {
            "name1": "test_required",
            "message1": "VQ-97",
            "name2": "test_owner",
            "message2": "owner mismatch",
            "expected": "warehouse",
            "actual": "sales",
            "location": "rows.py",
            "summary": "Ran 67 tests",
        },
    )

    if shutil.which("rustc"):
        code = "".join(f"#[test] fn working_{i}() {{}}\n" for i in range(85))
        code += '#[test] fn state() {assert_eq!(129337, 881539, "capacity");}\n'
        code += '#[test] fn price() {assert_eq!(784105, 781124, "cost");}\n'
        (work / "two.rs").write_text(code, encoding="utf-8")
        subprocess.run(
            ["rustc", "--test", "two.rs", "-o", "two"], cwd=work, timeout=90, check=True
        )
        yield Case(
            "rust-two",
            failed(work, "./two", "--test-threads=1"),
            {
                "test1": "state",
                "test2": "price",
                "where1": "two.rs:86",
                "where2": "two.rs:87",
                "lhs1": "129337",
                "rhs1": "881539",
                "lhs2": "784105",
                "rhs2": "781124",
                "summary": "2 failed",
            },
        )

    if shutil.which("node"):
        code = (
            "import test from 'node:test';\nimport assert from 'node:assert/strict';\n"
        )
        for number in range(100):
            if number == 12:
                code += "test('net balance', () => assert.strictEqual(41892, 88171));\n"
            elif number == 75:
                code += "test('report code', () => assert.strictEqual(10855, 12788));\n"
            else:
                code += f"test('ok row {number}', () => {{}});\n"
        (work / "two.mjs").write_text(code, encoding="utf-8")
        yield Case(
            "node-two",
            failed(work, "node", "--test", "--test-reporter=tap", "two.mjs"),
            {
                "test1": "net balance",
                "test2": "report code",
                "file": "two.mjs",
                "a1": "41892",
                "b1": "88171",
                "a2": "10855",
                "b2": "12788",
                "summary": "# fail 2",
            },
        )

    if shutil.which("make"):
        prefix = "all: check deploy\ncheck:\n\t@seq 1 270\n\t@echo 'Missing manifest NR-87'\n\t@false\n"
        suffix = "deploy:\n\t@seq 270 630\n\t@echo 'Empty artifact WT-93'\n\t@false\n"
        (work / "Makefile").write_text(prefix + suffix, encoding="utf-8")
        yield Case(
            "make-keep-going",
            failed(work, "make", "-k", "all"),
            {
                "a": "NR-87",
                "b": "WT-93",
                "where1": "Makefile:5",
                "where2": "Makefile:9",
            },
        )

    for compiler in ("cc", "clang"):
        if not shutil.which(compiler):
            continue
        program = "".join(f"static int unused_{i} = {i};\n" for i in range(80))
        program += "int price(void){ return missing_price; }\nint count(void){ return missing_stock; }\n"
        (work / "products.c").write_text(program, encoding="utf-8")
        yield Case(
            "two-errors-" + compiler,
            failed(work, compiler, "-Wall", "-fsyntax-only", "products.c"),
            {
                "first": "missing_price",
                "second": "missing_stock",
                "loc1": "products.c:81",
                "loc2": "products.c:82",
            },
        )

    # No recognizable error marker. An uncapped failure must remain intact.
    yield Case(
        "unlabeled",
        failed(
            work,
            "/bin/sh",
            "-c",
            "seq 1 350; echo 'Batch JX-460 returned violet'; seq 351 700; exit 29",
        ),
        {"fact": "JX-460"},
    )
