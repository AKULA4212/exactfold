"""Time fresh Linux processes in random paired order. Use two trusted binaries."""

import argparse
import hashlib
import json
import math
import os
import random
import statistics
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
NULL = [(os.POSIX_SPAWN_OPEN, fd, os.devnull, os.O_RDWR, 0o600) for fd in (0, 1, 2)]


def launch(binary, args, env):
    command = [binary, *args]
    start = time.monotonic_ns()
    child = os.posix_spawn(binary, command, env, file_actions=NULL)
    _, status, usage = os.wait4(child, 0)
    elapsed = (time.monotonic_ns() - start) / 1e6
    if status:
        raise RuntimeError(f"Child failed with wait status {status}")
    return elapsed, 1000 * (usage.ru_utime + usage.ru_stime)


def summarize(pairs):
    times, cpu = zip(*pairs, strict=True)
    return {
        "n": len(times),
        "p50_ms": round(statistics.median(times), 4),
        "p95_ms": round(sorted(times)[math.ceil(len(times) * 0.95) - 1], 4),
        "mean_cpu_ms": round(statistics.mean(cpu), 4),
    }


def measure(binaries, repeats, root):
    rng = random.Random(104713)
    envs = []
    for i in range(len(binaries)):
        path = root / str(i)
        path.mkdir(mode=0o700)
        envs.append(
            {"XDG_RUNTIME_DIR": str(path), "PATH": os.defpath, "LC_ALL": "C.UTF-8"}
        )
    log = root / "report"
    log.write_text(
        "".join(
            f"{i:05d} pool={i % 4} task {i * 17} status=ok duration={i % 173}ms\n"
            if i != 1134
            else "FATAL disk missing\n"
            for i in range(2500)
        ),
        encoding="utf-8",
    )
    tiny = root / "short"
    tiny.write_text("Hello, world!\n", encoding="utf-8")
    report = {}
    tasks = {
        "version": ["--version"],
        "short": [str(tiny)],
        "count": ["--count", str(ROOT / "src/render.rs")],
        "rust_source": ["--independent", str(ROOT / "src/runner.rs")],
        "python_definition": ["-s", "count", str(ROOT / "exactfold.py")],
        "preview": ["--independent", "-b", "400", str(log)],
        "unchanged": ["-k", "monitor", str(log)],
        "full_get": ["get", hashlib.sha256(log.read_bytes()).hexdigest()[:16]],
    }
    for label, args in tasks.items():
        samples = [[] for _ in binaries]
        order = list(range(len(binaries)))
        for trial in range(5 + repeats):
            rng.shuffle(order)
            for i in order:
                x = launch(binaries[i], args, envs[i])
                if trial >= 5:
                    samples[i].append(x)
        report[label] = [summarize(group) for group in samples]
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "binaries", nargs=2, type=Path, help="old binary then new binary"
    )
    parser.add_argument("--repeats", type=int, default=80)
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    binaries = [str(x.resolve(strict=True)) for x in args.binaries]
    with tempfile.TemporaryDirectory() as work:
        result = measure(binaries, args.repeats, Path(work))
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
