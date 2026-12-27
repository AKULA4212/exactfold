"""Verify byte-exact follow-ups on long single lines from local public fixtures."""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

import tiktoken

ENC = tiktoken.get_encoding("o200k_base")


def count(text):
    return len(ENC.encode_ordinary(text))


def tasks(text):
    # Use distinct identifiers so the first literal match is unambiguous.
    lines = text.split("\n")
    line = max(lines, key=len)
    if len(line) < 4000 or len(text.encode()) > 4 * 1024**2:
        return
    words = list(re.finditer(r"[A-Za-z][A-Za-z_0-9]{6,}", line))
    lower = text.casefold()
    seen = set()
    for fraction in (0.15, 0.5, 0.85):
        target = len(line) * fraction
        for match in sorted(words, key=lambda x: abs(x.start() - target)):
            word = match.group()
            pos = match.start()
            if word in seen or pos < 48 or pos + 192 > len(line):
                continue
            if lower.count(word.lower()) != 1:
                continue
            seen.add(word)
            yield word, lines.index(line) + 1, line[pos - 48 : pos + 192]
            break


def sample(path):
    raw = path.read_bytes().decode()
    if path.suffix == ".json":
        return json.dumps(json.loads(raw), ensure_ascii=False, separators=(",", ":"))
    return raw


def measure(binary, path, numbers):
    text = sample(path)
    cases = list(tasks(text))
    if not cases:
        numbers["no_cases"] += 1
        return
    with tempfile.TemporaryDirectory() as root:
        env = {"XDG_RUNTIME_DIR": root, "EXACTFOLD_SESSION": "windows"}

        def run(*args, stdin=b""):
            return subprocess.run(
                [binary, *args],
                input=stdin,
                env=env,
                capture_output=True,
                timeout=20,
                check=True,
            ).stdout.decode()

        try:
            run("save", stdin=text.encode())
        except subprocess.CalledProcessError:
            numbers["rejected_before_search"] += 1
            return
        numbers["inputs"] += 1
        digest = hashlib.sha256(text.encode()).hexdigest()[:16]
        for word, line, wanted in cases:
            hint = run("find", word, "-b", "80")
            assert count(hint) <= 80
            args = hint.split("\n")[1].split()[:6]
            assert args[:5] == ["exactfold", "get", digest, f"{line}:{line}", "--chars"]
            assert re.fullmatch(r"[1-9]\d*:[1-9]\d*", args[5])
            exact = run(*args[1:])
            assert exact == wanted
            full = run(*args[1:4])
            assert exact in full
            clipped = run("get", digest, "-q", word, "-C", "0", "-b", "120")
            assert count(clipped) <= 120
            numbers.update(
                cases=1,
                full_line_tokens=count(full),
                find_tokens=count(hint),
                exact_tokens=count(exact),
                exact_command=count(" ".join(args)),
                full_command=count(" ".join(args[:4])),
                query_tokens=count(clipped),
                query_contains_word=int(word in clipped),
                query_contains_window=int(wanted in clipped),
            )


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path)
    cli.add_argument("files", nargs="+", type=Path)
    options = cli.parse_args()
    aggregate = Counter()
    for f in options.files:
        measure(options.binary.resolve(), f, aggregate)
    print(json.dumps(aggregate, sort_keys=True))
    assert aggregate["cases"]
