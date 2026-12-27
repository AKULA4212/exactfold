"""Differential checks against Python tiktoken, using only generated text.

Usage: python benchmarks/tokens.py target/release/examples/parity --sweep
The parity executable exposes the pure counter without the CLI's input guards.
"""

from __future__ import annotations

import argparse
import collections
import itertools
import json
import random
import string
import subprocess
from pathlib import Path

import tiktoken


def cases(count):
    rng = random.Random(921745)
    ascii_text = string.printable + "\x00\v\f\x1e\x7f"
    words = [
        " HTTP",
        "Server",
        "XML",
        "x86",
        "_64",
        "--",
        "Test",
        "B",
        "C ",
        "'s",
        "'re",
        "'ll",
        "'D",
        "'T",
        "'Ve",
        "ß",
        "ſ",
        "K",
        "1e-3",
        " ',",
        "_foo",
        "//",
        "//\n",
        "\\",
        "\t",
        " \n",
        "\n\r",
        " °",
        "<|endoftext|>",
        "<|fim_suffix|>",
        "  ",
        "=",
        "005",
        "370",
        "1234",
        "42.000",
        "8a",
        "x++",
        "Выход",
        "Δ",
        "界",
        "हिंदी",
        "€",
        "פ",
        "ŋ",
        "한글",
        "😊",
        "👩‍🔬",
        "🇫🇮",
        "¾",
        "ă",
        "e\u0301",
        "\u00ad",
        "\u00a0",
        "\u200d",
        "\u2028",
        "\u200b",
        "\ufeff",
        "\u3000",
        "ᵐ",
        "ɽ",
        "𝓪",
        "Ⅷ",
        "⁹",
        "٢",
        "あ",
    ]
    for width in range(1, 4):
        for value in range(10**width):
            yield "decimal", str(value).zfill(width)
    for i in range(count):
        size = rng.randrange(1, 180)
        if i % 4 == 0:
            yield "ascii", "".join(rng.choices(ascii_text, k=size))
        elif i % 4 == 1:
            yield "mixed", "".join(rng.choices(words, k=size))
        elif i % 4 == 2:
            yield (
                "numbers",
                "".join(rng.choices(" :\t\r\n.0xXABef789/\\123+-áπ", k=size)),
            )
        else:
            pieces = []
            for _ in range(size):
                n = rng.randrange(0x110000 - 0x800)
                pieces.append(chr(n if n < 0xD800 else n + 0x800))
            yield "scalar", "".join(pieces)
    for chunk in (
        " ",
        "  \r\n",
        "\t",
        "z",
        "Ё",
        "食",
        "𐍈",
        "👨‍👨‍👧‍👦",
        "✓",
        "..",
        "!!?",
        "a'Z",
        "-/_",
        "999",
        "12.7\n",
        "\u0345",
    ):
        for n in (63, 64, 65, 127, 128, 129, 257, 1027, 4103):
            yield "long", chunk * n


def sweep():
    # Keep batches short. A successful batch proves the total for this
    # specific sequence, not each member in every possible context.
    for block in range(0, 0x110000, 512):
        if 0xD800 <= block < 0xE000:
            continue
        scalars = [chr(c) for c in range(block, block + 512)]
        for a, b in [("A", "b\n"), ("03", "7x "), (" _", "a!"), ("a", "'re\n")]:
            yield "batch", "".join(a + c + b for c in scalars)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path)
    parser.add_argument("--cases", type=int, default=20000)
    parser.add_argument(
        "--sweep",
        action="store_true",
        help="Include every Unicode scalar in four generated contexts",
    )
    args = parser.parse_args()
    enc = tiktoken.get_encoding("o200k_base")
    counts = collections.Counter()
    errors = collections.Counter()
    examples = []
    groups = [cases(args.cases)]
    if args.sweep:
        groups.append(sweep())
    with subprocess.Popen(
        [args.probe.resolve(strict=True)], stdin=subprocess.PIPE, stdout=subprocess.PIPE
    ) as probe:
        try:
            for typ, s in itertools.chain.from_iterable(groups):
                expected = len(enc.encode_ordinary(s))
                counts[typ] += 1
                probe.stdin.write(json.dumps(["count", s]).encode() + b"\n")
                probe.stdin.flush()
                row = probe.stdout.readline()
                if not row:
                    raise RuntimeError("Counter closed early")
                got = json.loads(row)
                if got != expected:
                    errors[typ] += 1
                    if len(examples) < 8:
                        examples.append([typ, counts[typ], got, expected])
        finally:
            probe.stdin.close()
        if probe.wait(timeout=10):
            raise RuntimeError("Counter process failed")
    print(
        json.dumps(
            {
                "cases": counts,
                "total": sum(counts.values()),
                "mismatches": errors,
                "first": examples,
            }
        )
    )
    if errors:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
