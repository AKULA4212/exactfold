"""Compare static Linux packages on x86-64 with qemu-aarch64. Use trusted builds."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import random
import subprocess
import tempfile
from pathlib import Path


def exercise(home: Path, commands):
    envs = []
    calls = 0
    for i in range(len(commands)):
        folder = home / str(i)
        folder.mkdir(mode=0o700)
        envs.append(
            {
                "PATH": os.defpath,
                "LC_ALL": "C.UTF-8",
                "XDG_RUNTIME_DIR": str(folder),
                "EXACTFOLD_SESSION": "equivalence",
            }
        )

    def verify(*args, raw=b"", status=0):
        nonlocal calls
        trials = []
        for cmd, env in zip(commands, envs, strict=True):
            result = subprocess.run(
                [*cmd, *args],
                input=raw,
                env=env,
                cwd=home,
                capture_output=True,
                timeout=45,
                check=False,
            )
            assert result.returncode == status, (calls, args, result.returncode)
            trials.append((result.stdout, result.stderr))
        assert trials[0] == trials[1], (calls, args)
        calls += 1
        return trials[0][0]

    manifest = Path(__file__).resolve().parents[1] / "Cargo.toml"
    version = next(
        line.split('"')[1]
        for line in manifest.read_text().splitlines()
        if line.startswith('version = "')
    )
    assert verify("--version").strip() == version.encode()
    verify("cost", "--demo", "--sweep", "--json")
    verify("cost", "--demo", "--sweep", "--html")
    verify("cost", "--sweep", "-b", "521", "--json", raw=b"some text\n")
    verify("cost", "--sweep", "--replay", "-", raw=b'"small"\n"second"\n')
    verify("cost", "--sweep", "--replay", "-", "--html", raw=b'"small"\n"second"\n')
    assert verify("--count", raw=b"Hello, world!") == b"4\n"
    verify("init")
    verify("cost", "--demo", "--json")
    verify("cost", "--demo", "--issues", "--html")
    trace = (
        b"working\n" * 150
        + "ERROR: check учебный\nactual: 7\n".encode()
        + b"done\n" * 140
    )
    assert b"actual: 7" in verify("--issues", "-C", "0", raw=trace)
    key = hashlib.sha256(trace).hexdigest()[:16]
    assert verify("get", key) == trace
    assert b"actual: 7" in verify("get", key, "--issues", "-b", "140")
    windows = verify("get", key, "152,3:5,5:7")
    assert windows == b"[L3:7]\n" + b"working\n" * 5 + b"[L152]\nactual: 7\n"
    assert verify("-L", "3:7,152", raw=trace).endswith(windows)
    verify("get", key, "2,500", status=2)
    verify("get", key, "1,100:270", "-b", "80", status=2)
    verify("cost", "--lines", "3:7,152", "--json", raw=trace)
    failure = verify(
        "run", "--issues", "--", "/bin/sh", "-c", "cat; exit 17", raw=trace, status=17
    )
    assert b"exit 17" in failure and b"actual: 7" in failure
    rustc = (
        b"building lib\n" * 50
        + b"error[E0382]: moved input\n --> src/test.rs:34:2\n"
        + b"    | details\n" * 10
        + b"    = help: clone the input\nnote: defined here\n --> src/type.rs:12:8\n"
        + b"help: add a clone\n   |\n34 | print(input.clone())\n   |            ++++++++\n"
        + b"building lib\n" * 50
    )
    selected = verify("--issues", "-C", "0", raw=rustc)
    assert b"src/type.rs:12:8" in selected and b"print(input.clone())" in selected
    assert b"clone the input" in verify("-b", "180", raw=rustc)
    assert verify("get", hashlib.sha256(rustc).hexdigest()[:16]) == rustc
    (home / "build.log").write_bytes(trace)
    verify(
        "pack", "--issues", "-b", "320", "build.log", "-", raw=trace + b"fatal stop\n"
    )
    assert b"{{DATA}}" not in verify("cost", "--demo", "--html")
    verify("cost", "--replay", "-", "--json", raw=b'"test"\n"unrelated"\n')
    verify(
        "run", "-b", "100", "--", "/bin/sh", "-c", "echo failure >&2; exit 7", status=7
    )
    verify("run", "--delta", "--", "/usr/bin/printf", "hello")
    assert b"unchanged" in verify("run", "--delta", "--", "/usr/bin/printf", "hello")
    # Preview receipts are scoped to the mode, context, budget and ID.
    raw = "".join(
        f"{n} {n * n} {n * 27} {n * 3127:08X} λ{n}\n" for n in range(120)
    ).encode()
    sid = hashlib.sha256(raw).hexdigest()[:16]
    verify("save", raw=raw)
    verify("get", sid, "--after-preview", "400", status=2)
    assert verify("-b", "400", raw=raw).startswith(b"[preview ")
    assert verify("get", sid, "--after-preview", "400").startswith(b"[rest ")
    verify("get", "last", "--after-preview", "400", status=2)
    verify("get", sid, "--after-preview", "400", "-C", "0", status=2)
    verify("get", sid, "--after-preview", "399", status=2)
    verify("get", sid, "--issues", "--after-preview", "400", status=2)
    assert verify("get", sid) == raw
    verify("cost", "--sweep", "--json", raw=raw)
    errors = "".join(
        f"error: failed operation at step {n}\n" for n in range(92)
    ).encode()
    sid = hashlib.sha256(errors).hexdigest()[:16]
    err = verify(
        "run",
        "--issues",
        "-C",
        "0",
        "-b",
        "180",
        "--",
        "/bin/sh",
        "-c",
        "cat; exit 93",
        raw=errors,
        status=93,
    )
    assert err.startswith(b"[preview ") and b"exit 93" in err
    assert b"step 56" in verify(
        "get", sid, "--issues", "--after-preview", "180", "-C", "0"
    )
    verify("get", sid, "--issues", "--after-preview", "180", status=2)
    assert verify("get", sid) == errors
    src = (
        "def job():\n"
        + "".join(f"    result({i})\n" for i in range(130))
        + "    return 0\n"
    )
    sid = hashlib.sha256(src.encode()).hexdigest()[:16]
    first = verify("--at", "51:5", "-b", "170", raw=src.encode())
    title, body = first.split(b"\n", 1)
    assert b"result(49)" in body
    remaining = title.decode().split(" · rest ")[1].split()[0]
    verify("get", sid, remaining)
    assert verify("get", sid, "--at", "51:5", "-b", "170") == first
    verify("get", sid, "--at", "51:80", status=2)
    # Batch and row selection must be portable across processor architectures.
    batch = verify("get", sid, "--at", "51:5,77,91")
    assert batch.count(b"def job(") == 1 and batch.endswith(src.encode())
    limited = verify("get", sid, "--at", "51:5,77,91", "-b", "180")
    assert all(f"result({i})".encode() in limited for i in [49, 75, 89])
    assert b"rest " in limited
    verify("get", sid, "--at", "51:5,77,450", status=2)
    verify("cost", "--at", "51:5,77,91", "--json", raw=src.encode())
    data = (
        b'{"a":1.00,"b":-0,"rows":['
        + b",".join(
            ('{"name":"поле","value":' + str(i) + ".00}").encode() for i in range(40)
        )
        + b"]}"
    )
    assert verify("-p", "/b", "-p", "/a", raw=data).endswith(b'{"/b":-0,"/a":1.00}\n')
    doc = hashlib.sha256(data).hexdigest()[:16]
    args = ("get", doc, "--each", "/rows", "-p", "/value", "-p", "/name")
    whole = verify(*args)
    assert whole.count(b".00,") == 40
    verify("get", doc, "-p", "/rows", "-p", "/rows/2", status=2)
    verify("get", doc, "--each", "/rows", "-p", "/x", status=2)
    cursor = 0
    values = []
    while cursor < 40:
        page = verify(*args, "--skip-rows", str(cursor), "-b", "115")
        if page.startswith(b"["):
            heading, page = page.split(b"\n", 1)
        else:
            heading = b""
        chunk = json.loads(page)
        assert chunk["columns"] == ["/value", "/name"] and chunk["rows"]
        values.extend(chunk["rows"])
        cursor = len(values)
        if cursor < 40:
            assert f" --skip-rows {cursor} ".encode() in heading
        else:
            assert not heading
    assert values == json.loads(whole)["rows"]
    assert verify("get", doc) == data
    dirs = "".join(
        f"project/lib/dir-{i // 3}/handlers/{chr(97 + i % 26)}_{i:02}.rs"
        + ("" if i == 89 else "\n" if i % 2 == 0 else "\r\n")
        for i in range(90)
    ).encode()
    records = [
        "    match self.file_name().unwrap_or_default().to_string_lossy() {",
        "    return Value::from_object(entries).into_inner()",
        "    let response = client.get(url).header(tag).send().await?",
    ]
    hits = "".join(
        f"src/lib/entry-{i // 6}.rs:{i * i}:{records[i % 3]}\n" for i in range(1, 76)
    ).encode()
    for raw, mode in [(dirs, b"directories"), (hits, b"hits")]:
        out = verify("--independent", raw=raw)
        assert out.startswith(b"[" + mode + b" "), out[:40]
        assert verify("get", hashlib.sha256(raw).hexdigest()[:16]) == raw
    streaming = b"".join(
        (
            json.dumps(
                {
                    "event": "job",
                    "payload": {
                        "detail": "same path to a measured item",
                        "counter": i,
                        "amount": i * 2,
                    },
                }
            )
            + "\n"
        ).encode()
        for i in range(80)
    )
    hits = "".join(
        f"tools/feature-a/handlers/long_module_{n // 3}.rs:{n + 1}:sample {chr(65 + n % 26)}\n"
        for n in range(57)
    ).encode()
    numbers = "".join(
        f"device_{chr(65 + i % 26)}_{i} calibrated offset for analogue voltage during operation = −.{i}mV\n"
        for i in range(100, 145)
    ).encode()
    for prefix, data in [
        (b"[JSONL templates ", streaming),
        (b"[locations ", hits),
        (b"[aliases ", numbers),
    ]:
        folded = verify("--independent", raw=data)
        assert folded.startswith(prefix), folded[:100]
        assert verify("get", hashlib.sha256(data).hexdigest()[:16]) == data
    assert "−.123mV".encode() in folded
    verify("--count", raw=b"test\x00bad", status=2)
    verify("-b", "79", raw=b"", status=2)
    rng = random.Random(38907)
    alphabet = "ΔЖßβкофе中🍃𐐷𐀅😀e\u0301# \t\n/Ab_0123."
    for size in [1, 2, 7, 31, 128, 1024, 18055]:
        for _ in range(3):
            source = "".join(rng.choices(alphabet, k=size)).encode("utf-8")
            verify("--count", raw=source)
            verify("--independent", "-b", "130", raw=source)

    files = {
        "a.py": "def run():\n    return 'тест'\n",
        "a.rs": "fn run() -> u32 { 42 }\n",
        "a.ts": "export function run(): number { return 42 }\n",
        "a.tsx": "export function run() { return <div/> }\n",
        "a.js": "function run() { return 42 }\n",
        "a.go": "package main\nfunc run() int { return 42 }\n",
        "a.java": "class One { int run() {return 42;} }\n",
        "a.lua": "function run() return 42 end\n",
        "a.sh": "run() { printf ok; }\n",
        "a.cpp": "int run() { return 42; }\n",
        "a.c": "int run() { return 42; }\n",
        "a.md": "# run\n\nExample\n",
        "a.patch": "diff --git a/a.c b/a.c\n--- a/a.c\n+++ b/a.c\n@@ -1 +1 @@\n-old\n+new\n",
    }
    for file, text in files.items():
        path = home / file
        path.write_text(text, encoding="utf-8")
        identifier = hashlib.sha256(text.encode()).hexdigest()[:16]
        assert identifier.encode() in verify("--outline", file)
        needle = "a.c" if file.endswith(".patch") else "run"
        selected = verify("get", identifier, "-s", needle)
        assert needle.encode() in selected
        if not file.endswith(".patch"):
            line = "2:4" if file.endswith(".go") else "1:1"
            direct = verify("--at", line, file)
            assert needle.encode() in direct
            assert verify("get", identifier, "--at", line) == direct
        assert verify("get", identifier) == text.encode()
    changes = verify("--changes", "a.patch")
    assert b"@@ -1 +1" in changes and b"-old\n+new" in changes
    assert verify("get", "last", "--changes") == changes
    verify("cost", "--changes", "--json", "a.patch")
    verify("--changes", "a.py", status=2)
    verify("pack", "--outline", "-b", "1800", *files)
    watch = ["pack", "--delta", "-b", "400", "a.c", "a.py", "a.rs"]
    verify(*watch)
    assert b"unchanged" in verify(*watch)
    (home / "a.c").write_text("int run() { return 51; }\n", encoding="utf-8")
    assert b"51" in verify(*watch)
    before = json.dumps([{"item": i, "price": i * 7919} for i in range(1200)]).encode()
    records = json.loads(before)
    records[29]["price"] = 99117
    records[983]["price"] = 12345
    after = json.dumps(records).encode()
    verify("save", "-k", "a", raw=before)
    verify("save", "-k", "b", raw=after)
    assert b"99117" in verify("get", "@b", "--against", "@a")
    verify("get", "@b", "--against", "@a", "-b", "100")
    assert verify("get", "@b", "--pointer", "/29/price").strip() == b"99117"
    verify("find", "99117")
    verify("get", "last", "1:1", "--chars", "7:44")
    verify("stats", "--json")
    verify("purge")
    verify("get", "last", status=2)
    return calls


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("x86")
    parser.add_argument("arm")
    parser.add_argument("--qemu", default="qemu-aarch64-static")
    args = parser.parse_args()
    commands = [
        [str(Path(args.x86).resolve(strict=True))],
        [args.qemu, str(Path(args.arm).resolve(strict=True))],
    ]
    with tempfile.TemporaryDirectory() as work:
        calls = exercise(Path(work), commands)
    print(f"{calls} checks with identical stdout, stderr and expected exit status")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    main()
