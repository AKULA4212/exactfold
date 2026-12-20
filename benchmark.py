"""Run deterministic public examples. Does not read your files or use a model."""

import json

from exactfold import count, digest, render


def examples():
    yield "short", "service ready\n", {}, "ready"
    yield (
        "log",
        "OK health\n" * 150 + "ERROR E104\n" + "OK health\n" * 150,
        {},
        "ERROR E104",
    )
    obj = [
        {"sensor_id": i, "temperature_c": 18 + i % 7, "online": i != 24}
        for i in range(90)
    ]
    yield "json", json.dumps(obj, separators=(",", ":")), {}, "[24,21,false]"
    rows = "".join(f"{i} enabled={i % 3} slot={i * 7}\n" for i in range(100))
    yield "varied", rows, {}, "98 enabled=2 slot=686"
    ref = digest(rows.encode())
    yield (
        "watch",
        rows.replace("slot=686", "slot=-41"),
        {"old": (ref, rows)},
        "+98 enabled=2 slot=-41",
    )
    code = "".join(f"def calc_{i}(x):\n    return x * {i}\n\n" for i in range(50))
    yield "symbol", code, {"symbol": "calc_29"}, "return x * 29"
    yield "search", rows, {"q": ["slot=686"], "c": 1}, "slot=686"


def run():
    print("case         mode               input   shown   delta  restore-all")
    for name, s, opts, needle in examples():
        ref = digest(s.encode())
        mode, out, a, b = render(s, ref, **opts)
        assert needle in out and b == count(out)
        extra = a if mode != "raw" else 0
        print(f"{name:12} {mode:17} {a:6} {b:7} {a - b:7} {b + extra:12}")


if __name__ == "__main__":
    run()
