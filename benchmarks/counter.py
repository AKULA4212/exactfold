"""Check Rust text counts and inclusive token caps against o200k_base.

The full run visits every Unicode scalar in fifteen contexts and every ASCII
triple. It also checks UTF-8 vocabulary entries, combinations and long runs.
The parity example reads synthetic input only and stores no snapshots.
"""

import argparse
import itertools
import json
import random
import subprocess
from pathlib import Path

import tiktoken

e = tiktoken.get_encoding("o200k_base")


def points(a=0, b=0x110000):
    return (k for k in range(a, b) if not 0xD800 <= k < 0xE000)


def run(send):

    send(
        "ascii",
        enumerate(
            bytes(group).decode() for group in itertools.product(range(128), repeat=3)
        ),
    )
    for label, a, b in [
        ("sole", "", ""),
        ("lower", "row", "data"),
        ("upper", " AA", "Word"),
        ("number", "123", "456"),
        ("one_digit", "1", "23A"),
        ("two_digits", "12", "34"),
        ("apostrophe", "We'll make it'", "123"),
        ("indent", "\t", "Mix"),
        ("marks", "e\u0301", "€#! "),
        ("join", "it", "s\r\n"),
        ("spaces", ";\n ", " \r\n"),
        ("cjk", "漢字", "世界💬"),
        ("mixedcase", "xYZ", "üA"),
        ("punctuation", "\\[", "\n/"),
        ("token", "<|end", "oftext|>"),
    ]:
        send(label, ((i, a + chr(i) + b) for i in points()))
    valid = []
    for k in range(e.n_vocab):
        try:
            s = e.decode_single_token_bytes(k).decode()
        except (UnicodeDecodeError, KeyError):
            continue
        valid.append((k, s))
    send("dictionary", valid)
    for n, (a, b) in enumerate(
        [
            ("hello ", "."),
            ("A", "b/s"),
            ("0", "\n \r\n"),
            ("", "'RE"),
            ("query: ", " ✅"),
        ]
    ):
        send(f"entry{n}", ((i, a + s + b) for i, s in valid))
    for k in [1, 37, 983, 119921]:
        send(
            "neighbor" + str(k),
            ((i, s + valid[(j + k) % len(valid)][1]) for j, (i, s) in enumerate(valid)),
        )
    rng = random.Random(826612)
    units = [
        "\r",
        "\n",
        "\n\r",
        "'s",
        "'Sa",
        "'ve",
        "'ll",
        "'D",
        "'Re",
        "'re",
        "'t",
        "'m",
        "’t",
        "a",
        "A",
        "ABC",
        "def",
        "aB",
        "a\u0301",
        "\u3000",
        "👩‍💻",
        "🇷🇺",
        "⌘",
        "🎛️",
        "й",
        "ёж",
        "Яя",
        "भा",
        "한",
        "한국어",
        "🤝🏻",
        "東京",
        "世界",
        "中文",
        "क",
        "و",
        "السـلام",
        "עברית",
        "α\u0300",
        "✓",
        "\u200c",
        "\u200b",
        "\u00ad",
        "\u00a0",
        "±",
        "e-",
        "|",
        "--\n",
        "...",
        "/",
        "%%%",
        "\x1b[m",
        " ",
        "  ",
        "\t",
        "12",
        "9.42",
        "₽",
        "-1",
        "١",
        "٢٣٤",
        "१२",
        "３４",
        "v0.5.1",
        "!",
        "؟",
        "\x60\x60\x60",
        "###",
        "🌏",
        "©",
    ]
    send(
        "mixed",
        (
            (n, "".join(rng.choices(units, k=rng.randrange(1, 80))))
            for n in range(250000)
        ),
    )
    for k, u in enumerate(
        [
            "abc",
            "xyz123 ",
            "=",
            "a",
            " \t",
            "\n",
            "––",
            "Я",
            "漢",
            "🔩",
            "e\u0301",
            "️",
            "123",
            "endofprompt",
            "abc'de",
            ":=/#%++",
            "aAaAA",
        ]
    ):
        ns = [*range(1, 256), *range(256, 4097, 47), 8192]
        send("long" + str(k), ((n, (u * (n // len(u) + 1))[:n]) for n in ns))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("probe", type=Path, help="Path to the compiled parity example")
    parser.add_argument(
        "--limit",
        type=int,
        help="Restrict the number of cases per group for a smoke test",
    )
    args = parser.parse_args()
    if args.limit is not None and args.limit < 1:
        parser.error("--limit must be positive")
    groups = {}
    with subprocess.Popen(
        [str(args.probe.resolve(strict=True))],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    ) as proc:

        def send(name, source):
            cases = tokens = 0
            samples = itertools.islice(source, args.limit)
            for batch in iter(lambda: list(itertools.islice(samples, 1024)), []):
                texts = [s for _, s in batch]
                msg = json.dumps(
                    ["counts", texts], ensure_ascii=False, separators=(",", ":")
                )
                proc.stdin.write(msg.encode() + b"\n")
                proc.stdin.flush()
                line = proc.stdout.readline()
                if not line:
                    raise RuntimeError(f"Probe stopped in {name}")
                actual = json.loads(line)
                for (i, s), got in zip(batch, actual, strict=True):
                    expected = len(e.encode_ordinary(s))
                    if got != expected:
                        raise AssertionError(
                            f"{name} sample {i} expected {expected}, got {got}"
                        )
                    cases += 1
                    tokens += expected
            groups[name] = {"cases": cases, "tokens": tokens}

        run(send)
        proc.stdin.close()
        if proc.wait(timeout=30) != 0:
            raise RuntimeError("Probe failed")
    print(
        json.dumps(
            {
                "encoding": e.name,
                "tiktoken": tiktoken.__version__,
                "limit": args.limit,
                "groups": groups,
                "cases": sum(g["cases"] for g in groups.values()),
                "tokens": sum(g["tokens"] for g in groups.values()),
            },
            sort_keys=True,
        )
    )


if __name__ == "__main__":
    main()
