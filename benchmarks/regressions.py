"""Compare pytest output after three small mutations to a temporary source copy."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import tiktoken
from failures import Case, check_binary, failed

ROOT = Path(__file__).resolve().parents[1]
# Immutable inputs. Never enumerate extra scripts in someone's checkout.
FILES = (
    "exactfold.py",
    "_exactfold_budget.py",
    "_exactfold_diff.py",
    "_exactfold_python.py",
    "_exactfold_formats.py",
    "test_exactfold.py",
    "test_budget.py",
    "test_formats.py",
)
FAULTS = [
    (
        "exactfold.py",
        "prefix next {j - i} lines",
        "prefix next {j - i + 1} lines",
        [
            "test_prefix",
            "test_exactfold.py:113",
            "prefix next 30 lines",
            "prefix next 31 lines",
        ],
    ),
    (
        "exactfold.py",
        "[L{a}:{a + j - i - 1} consecutive",
        "[L{a}:{a + j - i} consecutive",
        ["test_numbered", "test_exactfold.py:118", "L6:22", "L6:23"],
    ),
    (
        "_exactfold_diff.py",
        "No newline at end of file",
        "Missing LF at end of file",
        ["test_delta", "test_exactfold.py:127", "No newline", "Missing LF"],
    ),
]


def reports(root: Path):
    args = [
        sys.executable,
        "-B",
        "-m",
        "pytest",
        "--color=no",
        "-vv",
        "--tb=short",
        "test_exactfold.py::Views",
        "test_budget.py::Budgets",
        "test_formats.py::Tables",
    ]
    for name in FILES:
        shutil.copyfile(ROOT / name, root / name)
    baseline = subprocess.run(
        args, cwd=root, capture_output=True, timeout=90, check=False
    )
    if baseline.returncode:
        raise RuntimeError(
            "Baseline failed. Run the original tests and check the tokenizer cache."
        )
    for i, selected in enumerate([[0], [1], [2], [0, 1, 2]]):
        facts = {}
        for file in ("exactfold.py", "_exactfold_diff.py"):
            code = (ROOT / file).read_text(encoding="utf-8")
            for n in selected:
                target, original, mutated, required = FAULTS[n]
                if file != target:
                    continue
                assert code.count(original) == 1
                code = code.replace(original, mutated)
                for key, value in zip(
                    ("test", "location", "expected", "actual"), required, strict=True
                ):
                    facts[f"{n}-{key}"] = value
            (root / file).write_text(code, encoding="utf-8")
        facts["failures"] = f"{len(selected)} failed"
        text = failed(root, *args)
        case = Case(f"regression-{i}", text, facts)
        case.check()
        yield case


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binaries", nargs="+")
    parser.add_argument("--budgets", default="80,120,160,240,400")
    args = parser.parse_args()
    caps = [int(x) for x in args.budgets.split(",")]
    os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
    for name in ("PYTEST_ADDOPTS", "PYTEST_PLUGINS", "PYTHONPATH", "PYTHONHOME"):
        os.environ.pop(name, None)
    enc = tiktoken.get_encoding("o200k_base")
    with tempfile.TemporaryDirectory() as work:
        cases = list(reports(Path(work)))
        for binary in args.binaries:
            with tempfile.TemporaryDirectory() as home:
                report = check_binary(binary, cases, caps, Path(home), enc)
            print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
