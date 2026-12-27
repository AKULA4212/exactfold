"""Replay actual pytest reports and check specific names, locations and values."""

from __future__ import annotations

import argparse
import json
import os
import sys
import tempfile
from pathlib import Path

import tiktoken
from failures import Case, check_binary, failed

TOTAL = """def test_compute_total():
    for i in range(400):
        print(f"job {i} handled 0 errors, 0 failures")
    actual = 874912
    expected = 876491
    assert actual == expected
"""
FLUSH = """def test_flush():
    import warnings
    warnings.warn("index problem", stacklevel=1)
    raise RuntimeError("customer group XR-693 is closed")
"""
RELEASE = """def test_compare_version():
    got = "r-57"
    want = "r-91"
    assert got == want
"""
SETUP = """import pytest
@pytest.fixture
def ledger():
    raise ValueError("unavailable channel RZ-407")
def test_lookup(ledger):
    assert ledger != 0
"""


def trials(work: Path):
    for mode, flags in [
        ("one", ["-vv"]),
        ("long", ["-vv", "--tb=long"]),
        ("short", ["-vv", "--tb=short"]),
        ("stop", ["-x", "-v"]),
        ("setup", ["-vv"]),
        ("no-short", ["-vv", "-rN"]),
        ("no-summary", ["-vv", "--no-summary"]),
        ("quiet", ["-q", "--tb=short"]),
    ]:
        functions = [f"def test_case_{i}(): assert {i} >= 0\n" for i in range(120)]
        functions[23] = TOTAL
        facts = {
            "test": "test_compute_total",
            "actual": "874912",
            "expected": "876491",
            "location": "test_invoice.py:29",
        }
        if mode in ("long", "short", "no-short", "no-summary"):
            functions[57] = FLUSH
            functions[98] = RELEASE
            facts.update(
                flush="test_flush",
                cause="XR-693",
                flush_line="test_invoice.py:66",
                version="test_compare_version",
                before="r-57",
                after="r-91",
                version_line="test_invoice.py:110",
                outcome="3 failed, 117 passed",
            )
        elif mode == "setup":
            functions[57] = SETUP
            facts.update(
                setup="test_lookup",
                reason="RZ-407",
                setup_line="test_invoice.py:66",
                outcome="1 failed, 118 passed, 1 error",
            )
        elif mode == "stop":
            facts["outcome"] = "1 failed, 23 passed"
        else:
            facts["outcome"] = "1 failed, 119 passed"
        (work / "test_invoice.py").write_text("".join(functions), encoding="utf-8")
        text = failed(
            work,
            sys.executable,
            "-m",
            "pytest",
            "--color=no",
            *flags,
            "test_invoice.py",
        )
        if mode == "no-summary":
            # pytest omits the original values and exception locations.
            facts = {k: facts[k] for k in ("test", "flush", "version", "outcome")}
        case = Case(mode, text, facts)
        case.check()
        yield case


def stdlib_trials(work: Path):
    # A separate set with multiple frames inside real standard-library code.
    examples = [
        (
            "catalogue",
            'import json; json.loads("nil")',
            "JSONDecodeError",
            "Expecting value",
        ),
        (
            "heading",
            'import csv; next(csv.reader([], dialect="lost"))',
            "Error",
            "unknown dialect",
        ),
        (
            "birthdate",
            "import datetime; datetime.date(2023, 2, 29)",
            "ValueError",
            "day is out of range",
        ),
        (
            "pcap",
            'open("read-missing-037.bin")',
            "FileNotFoundError",
            "read-missing-037.bin",
        ),
        ("encode", "bytes([512])", "ValueError", "bytes must be in range(0, 256)"),
    ]
    for flags in (["--tb=short", "-v"], ["--tb=long", "-q"]):
        for mixed in (False, True):
            for start in range(0, len(examples), len(examples) if mixed else 1):
                tests = [f"def test_ok_{i}(): assert {i} == {i}" for i in range(100)]
                facts = {}
                selected = examples if mixed else [examples[start]]
                for i, (name, body, kind, message) in enumerate(selected):
                    tests.extend([f"def test_{name}():", f"    {body}"])
                    facts[f"name{i}"] = f"test_{name}"
                    facts[f"where{i}"] = f"test_stdlib.py:{len(tests)}"
                    facts[f"cause{i}"] = (
                        f"{kind}: {message}" if name != "pcap" else message
                    )
                facts["count"] = f"{len(selected)} failed, 100 passed"
                (work / "test_stdlib.py").write_text(
                    "\n".join(tests) + "\n", encoding="utf-8"
                )
                text = failed(
                    work,
                    sys.executable,
                    "-m",
                    "pytest",
                    "--color=no",
                    *flags,
                    "test_stdlib.py",
                )
                case = Case(
                    f"{flags[0][5:]}-{name if not mixed else 'all'}", text, facts
                )
                case.check()
                yield case


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--budgets", default="80,120,160,240,400")
    parser.add_argument(
        "--stdlib", action="store_true", help="exercise multi-frame Python errors"
    )
    args = parser.parse_args()
    caps = [int(x) for x in args.budgets.split(",")]
    enc = tiktoken.get_encoding("o200k_base")
    os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
    for name in ("PYTEST_ADDOPTS", "PYTEST_PLUGINS", "PYTEST_CURRENT_TEST"):
        os.environ.pop(name, None)
    with tempfile.TemporaryDirectory() as home:
        cases = list((stdlib_trials if args.stdlib else trials)(Path(home)))
        for binary in args.binaries:
            with tempfile.TemporaryDirectory() as tmp:
                report = check_binary(binary, cases, caps, Path(tmp), enc)
            print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
