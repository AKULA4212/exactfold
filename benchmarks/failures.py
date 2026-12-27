"""Measure evidence retained in previews of real, intentionally failed commands.

Run from a checkout. Only this file's own fixtures run, in a temporary directory.
A fact is a predeclared substring present verbatim in a tool's output. No LLM judge.
Python 3.11+, tiktoken, rustc, node and a C compiler are needed for all cases.
"""

from __future__ import annotations

import argparse
import dataclasses
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import tiktoken


@dataclasses.dataclass
class Case:
    name: str
    body: str
    facts: dict[str, str]

    def check(self) -> None:
        missing = [k for k, v in self.facts.items() if v not in self.body]
        if missing:
            raise RuntimeError(f"{self.name} fixture changed, missing {missing}")


def failed(work: Path, *cmd: str) -> str:
    env = {
        **os.environ,
        "LC_ALL": "C",
        "NO_COLOR": "1",
        "PYTHON_COLORS": "0",
        "RUST_BACKTRACE": "0",
        "TERM": "dumb",
    }
    for key in ["NODE_OPTIONS", "PYTHONPATH", "PYTHONHOME", "RUSTC_WRAPPER"]:
        env.pop(key, None)
    out = subprocess.run(
        cmd,
        cwd=work,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        stdin=subprocess.DEVNULL,
        timeout=90,
        env=env,
        check=False,
    )
    if out.returncode <= 0:
        raise RuntimeError(f"{Path(cmd[0]).name} fixture should fail normally")
    return out.stdout.decode("utf-8").replace(str(work), "<work>")


def commands(work: Path):
    # One failure among passing tests. Keep original tool formatting and ordering.
    good = "    def test_batch_{:03d}(self): self.assertTrue(True)\n"
    py = "import unittest\nclass QueueTests(unittest.TestCase):\n"
    py += "".join(good.format(i) for i in range(160))
    py += """    def test_batch_082_priority(self):
        value = 'low'
        self.assertEqual(value, 'high', 'priority mismatch')

if __name__ == '__main__':
    unittest.main(verbosity=2)
"""
    (work / "queue_test.py").write_text(py, encoding="utf-8")
    yield Case(
        "python-unittest",
        failed(work, sys.executable, "-I", "queue_test.py"),
        {
            "test": "test_batch_082_priority",
            "file": "queue_test.py",
            "actual": "'low'",
            "expected": "'high'",
            "message": "priority mismatch",
            "summary": "Ran 161 tests",
        },
    )
    chain = [f"def f{i}():\n    return f{i + 1}()" for i in range(72)]
    chain += ["def f72():\n    raise ValueError('bad account format')", "f0()"]
    (work / "chain.py").write_text("\n".join(chain), encoding="utf-8")
    yield Case(
        "python-trace",
        failed(work, sys.executable, "-I", "chain.py"),
        {
            "file": "chain.py",
            "frame": "in f72",
            "cause": "ValueError: bad account format",
            "entry": "in <module>",
        },
    )

    if shutil.which("rustc"):
        ok = "#[test] fn check_{:03}() {{ assert!(true); }}\n"
        source = "".join(ok.format(i) for i in range(170))
        source += """#[test] fn check_092_limit() {
    let n = 4103;
    assert_eq!(n, 8731, "boundary mismatch");
}
"""
        (work / "limits.rs").write_text(source, encoding="utf-8")
        subprocess.run(
            ["rustc", "--test", "limits.rs", "-o", "limits_tests"],
            check=True,
            cwd=work,
            timeout=90,
        )
        result = failed(work, "./limits_tests", "--test-threads=1")
        yield Case(
            "rust-panic",
            result,
            {
                "test": "check_092_limit",
                "location": "limits.rs:173",
                "message": "boundary mismatch",
                "left": "4103",
                "right": "8731",
                "summary": "170 passed",
            },
        )
        warn = "    let spare_{:03} = 123;\n"
        source = "fn main() {\n" + "".join(warn.format(i) for i in range(48))
        source += '    let channel: u32 = "experimental";\n}\n'
        (work / "channels.rs").write_text(source, encoding="utf-8")
        yield Case(
            "rust-compile",
            failed(work, "rustc", "channels.rs"),
            {
                "code": "E0308",
                "location": "channels.rs:50",
                "received": "experimental",
                "type": "u32",
            },
        )

    if shutil.which("node"):
        js = "import test from 'node:test';\nimport assert from 'node:assert/strict';\n"
        for i in range(150):
            if i == 79:
                js += "test('checkout total', () => assert.strictEqual(9187, 8102));\n"
            else:
                js += f"test('ok row {i}', () => {{}});\n"
        (work / "cart.mjs").write_text(js, encoding="utf-8")
        yield Case(
            "node-tap",
            failed(work, "node", "--test", "--test-reporter=tap", "cart.mjs"),
            {
                "test": "checkout total",
                "file": "cart.mjs:82",
                "code": "ERR_ASSERTION",
                "actual": "9187",
                "expected": "8102",
                "summary": "# fail 1",
            },
        )

    if shutil.which("cc"):
        source = "#include <stdio.h>\nint compute(void) {\n"
        source += "".join(f"    int sample_{i:03} = {i};\n" for i in range(100))
        source += "    return unknown_threshold + 2;\n}\n"
        (work / "math.c").write_text(source, encoding="utf-8")
        yield Case(
            "c-compile",
            failed(work, "cc", "-Wall", "-fsyntax-only", "math.c"),
            {
                "location": "math.c:103",
                "missing": "unknown_threshold",
                "diagnostic": "error:",
            },
        )


def synthetic():
    # Purpose-built stress cases, reported separately from the real commands.
    import random

    rng = random.Random(13)
    for i, (name, failure, facts) in enumerate(
        [
            (
                "ru",
                "Не удалось открыть журнал payments.log\\nПричина: нет места на диске",
                {"source": "payments.log", "cause": "нет места на диске"},
            ),
            (
                "shell",
                "sh: line 12: missing-helper: command not found",
                {"cause": "missing-helper"},
            ),
            (
                "link",
                "ld: backend.o: undefined reference to 'open_socket_v2'",
                {"symbol": "open_socket_v2"},
            ),
            (
                "build",
                "ninja: build stopped: subcommand failed.\\nsource/track.c:53: missing input",
                {"location": "source/track.c:53", "cause": "missing input"},
            ),
            (
                "storage",
                "cp: cannot create regular file 'backup.98': No space left on device",
                {"path": "backup.98", "cause": "No space left on device"},
            ),
            ("exit", "Process finished with exit code 137", {"code": "code 137"}),
            (
                "json",
                '{"job":178,"errors":["incompatible storage schema"],"ok":false}',
                {"cause": "incompatible storage schema"},
            ),
            (
                "python-chain",
                "ImportError: optional plugin missing\\nThe above exception was the direct cause of the following exception:\\nRuntimeError: missing converter",
                {"first": "optional plugin missing", "last": "missing converter"},
            ),
            (
                "ts",
                "src/forms.ts(381,4): error TS2345: Argument of type 'null' is not assignable",
                {"code": "TS2345", "location": "forms.ts(381,4)"},
            ),
            (
                "network",
                "curl: (6) Could not resolve host: example.invalid",
                {"host": "example.invalid", "cause": "Could not resolve host"},
            ),
        ]
    ):
        for noise in ("clean", "warnings", "empty-errors"):
            rows = []
            for j in range(320):
                if noise == "warnings" and j % 4 == 0:
                    rows.append(
                        f"warning: item {j} optional backend {rng.randrange(500)} is offline"
                    )
                elif noise == "empty-errors":
                    rows.append(
                        f"worker {j}: 0 errors, 0 failures, total {rng.randrange(500)}"
                    )
                else:
                    rows.append(f"worker {j}: queued item {rng.randrange(10000)}")
            rows[84 + (11 * i) % 147] = failure.replace("\\n", "\n")
            yield Case(f"{name}/{noise}", "\n".join(rows) + "\n", facts)


def check_binary(binary: str, cases: list[Case], budgets: list[int], folder: Path, enc):
    base = Path(binary).expanduser().resolve(strict=True)
    env = {
        "XDG_RUNTIME_DIR": str(folder),
        "EXACTFOLD_SESSION": "bench",
        "PATH": os.defpath,
        "LC_ALL": "C",
    }

    def run(*args, raw=b""):
        return subprocess.run(
            [base, *args],
            input=raw,
            cwd=folder,
            env=env,
            timeout=60,
            capture_output=True,
            check=True,
        ).stdout

    version = run("--version").decode().strip()
    measured = []
    for case in cases:
        raw = case.body.encode()
        id_ = hashlib.sha256(raw).hexdigest()[:16]
        for cap in budgets:
            view = run("--independent", "-b", str(cap), raw=raw)
            text = view.decode()
            shown = len(enc.encode_ordinary(text))
            if shown > cap:
                raise RuntimeError(f"{case.name} exceeded {cap}")
            if raw != view and (id_.encode() not in view or run("get", id_) != raw):
                raise RuntimeError(f"{case.name} failed exact recovery")
            missing = [name for name, value in case.facts.items() if value not in text]
            measured.append(
                {
                    "case": case.name,
                    "budget": cap,
                    "actual": shown,
                    "source": len(enc.encode_ordinary(case.body)),
                    "kept": len(case.facts) - len(missing),
                    "total": len(case.facts),
                    "missing": missing,
                }
            )
    return {"version": version, "results": measured}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "binaries", nargs="+", help="One or more compiled ExactFold executables"
    )
    parser.add_argument("--budgets", default="120,240,400")
    parser.add_argument(
        "--json", action="store_true", help="Include individual fixture results"
    )
    args = parser.parse_args()
    budgets = [int(x) for x in args.budgets.split(",")]
    enc = tiktoken.get_encoding("o200k_base")
    with tempfile.TemporaryDirectory() as root:
        work = Path(root)
        real = list(commands(work))
        cases = real + list(synthetic())
        for case in cases:
            case.check()
        reports = []
        for i, binary in enumerate(args.binaries):
            home = work / str(i)
            home.mkdir(mode=0o700)
            report = check_binary(binary, cases, budgets, home, enc)
            reports.append(report)
            if args.json:
                continue
            print(f"{Path(binary).name} {report['version']}")
            for group in [real, cases[len(real) :]]:
                names = {case.name for case in group}
                label = "command" if group is real else "synthetic"
                for cap in budgets:
                    data = [
                        x
                        for x in report["results"]
                        if x["budget"] == cap and x["case"] in names
                    ]
                    missing = sum(bool(x["missing"]) for x in data)
                    kept = sum(x["kept"] for x in data)
                    total = sum(x["total"] for x in data)
                    print(
                        f"  {label} {cap:4} tokens  {kept}/{total} facts  {missing}/{len(data)} incomplete"
                    )
        if args.json:
            print(json.dumps(reports, indent=2))


if __name__ == "__main__":
    main()
