# ExactFold 0.3.0 performance and compatibility

**Same emitted bytes in 1,596 paired comparisons.** This release cuts local processing time. It does not change model billing, rewrite chats or increase the subscription limit.

[Source build](BUILD.md) · [Raw aggregate counters](measurements.json) · [Русский](README.ru.md#что-удалось-измерить)

## Replays of real tool output

Two private session windows provided 798 eligible text results. Each ran through both executables in two modes. Every row below includes startup. The Python tokenizer already had its dictionary on disk. A lower time is better.

| Window | Mode | Identical outputs | Input tokens | Emitted by either version | Python median | Rust median | Python p95 | Rust p95 |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| A | Ordinary | 556/556 | 256,290 | 249,397 | 268.96 ms | 3.33 ms | 312.93 ms | 4.85 ms |
| B | Ordinary | 242/242 | 135,251 | 127,398 | 262.08 ms | 3.37 ms | 315.26 ms | 6.76 ms |
| A | `-b 400` | 556/556 | 256,290 | 144,217 | 260.25 ms | 4.01 ms | 355.67 ms | 6.43 ms |
| B | `-b 400` | 242/242 | 135,251 | 55,903 | 266.22 ms | 4.20 ms | 296.00 ms | 8.27 ms |

* **Ordinary filtering.** Across both windows the sum of CLI times was 214.471 s for Python and 2.608 s for Rust (82.2×). The filter emitted 376,795 out of 391,541 text tokens, a gross reduction of 3.77% for both versions.
* **Explicit 400-token cap.** The corresponding times were 215.966 s and 3.263 s (66.2×). The views contained 200,120 tokens, a 48.89% reduction. Some information is deliberately omitted. The same 798 results were used again, so these rows are not additional independent samples.
* **Retrieval.** For every output different from its source, the test fetched the snapshot by ID and compared its bytes with the input. All 816 checks passed, 408 per implementation across the two modes. These extra verification reads were excluded from the timing and emitted-token columns.

These are time sums for a single CLI on one machine. They exclude command production, model inference, network latency and user decisions. Token counts cover emitted text and headers. Additional commands and reads can cost more than the filter saved. The results are not predictions of real subscription usage or answer quality.

### Method

[compare.py](compare.py) launches a new process per input. It alternates which version goes first, feeds the same UTF-8 bytes to both, captures stdout and checks each token ledger against Python tiktoken. The two isolated SQLite directories live on the same runtime filesystem. The harness ages recent matches using the source timestamps and resets them at each compaction. Each window has one working-directory scope. One input in window B failed the reference validation and was excluded in both modes. Raw session data is private. The measurements can be repeated on other local inputs, and their distribution will differ.

The host ran Linux x86-64 on a Ryzen 5 7500F. The reference was ExactFold 0.2.1, CPython 3.11.16, tiktoken 0.14.0. The comparison used the static Rust 0.3.0 release build with the same o200k_base vocabulary. Tests shared the machine with other activity. Exact timings fluctuate.

## Individual workflows

[bench_cli.py](bench_cli.py) performs one warmup, then ten timed pairs per workload. Each program is a fresh process. Times are medians, with stdout equality required. Where a previous snapshot is needed, setup is excluded from that operation's time. Its receipt and restored text are separate costs in [measurements.json](measurements.json).

| Task | Python | Rust | Ratio | Shown tokens |
|---|---:|---:|---:|---:|
| Python definition | 296.08 ms | 13.52 ms | 21.9× | 319 |
| Python outline | 289.73 ms | 12.87 ms | 22.5× | 288 |
| Git revision comparison | 282.88 ms | 12.79 ms | 22.1× | 569 |
| Test log preview | 277.52 ms | 6.25 ms | 44.4× | 196 |
| Test log query | 270.04 ms | 3.82 ms | 70.8× | 98 |
| Package list | 289.31 ms | 7.01 ms | 41.3× | 20,537 |
| Package preview | 293.51 ms | 9.08 ms | 32.3× | 396 |
| Unchanged packages | 36.98 ms | 3.48 ms | 10.6× | 18 |
| Full package recall | 30.44 ms | 1.71 ms | 17.9× | 20,537 |
| Cargo JSON pointer | 255.25 ms | 3.81 ms | 66.9× | 23 |
| Synthetic unchanged 12k | 113.42 ms | 7.21 ms | 15.7× | 18 |
| Synthetic changes 12k | 396.99 ms | 14.72 ms | 27.0× | 309 |
| Synthetic recall 12k | 35.86 ms | 3.44 ms | 10.4× | 250,923 |

Python tasks use the repository's 0.2.1 source, including the `validate` definition. The Git comparison uses that source in tags v0.2.0 and v0.2.1. Test logs are from the existing verbose unittest suite. Package inventory uses `pacman -Q`. The JSON Pointer targets the package name in local Cargo metadata. The final three rows use a generated 12,000-line report, not a private log. “Full recall” returns all original bytes.

A separate Linux `wait4` measurement recorded the median peak resident size of a single child over nine runs. The short log, Python definition, package preview and test preview used 102.8–104.2 MiB under Python and 8.1–9.9 MiB under Rust. The host editor and model are outside this measurement.

## Reproduce

Run the [reference environment setup](README.md#test-on-your-own-workload) first. Use a full checkout with both earlier tags. The two optional log tasks require an existing verbose test log.

```bash
.venv/bin/python -m unittest -v >tests.log 2>&1
.venv/bin/python bench_cli.py .venv/bin/exactfold target/release/exactfold --test-log tests.log
.venv/bin/python compare.py .venv/bin/exactfold target/release/exactfold /path/to/rollout.jsonl
.venv/bin/python compare.py .venv/bin/exactfold target/release/exactfold /path/to/rollout.jsonl --budget 400
```

Only run these commands on a trusted checkout and non-sensitive data you can process locally. Each executable receives the selected text, and temporary snapshots are unencrypted. Captured commands are never rerun.

## What was checked

* The original 94 Python tests passed. [parity.py](parity.py) re-runs those tests and compares the relevant functions with a Rust test process, including 58 command-line cases and over 10,000 token count comparisons. Python-specific mocks and replay internals still run in Python.
* The 19 native tests cover token fixtures, JSON number spellings and pointers, Python source selection, sparse comparisons, concurrent sessions, permissions, cache limits, corrupt snapshots and expiry. Run `cargo test --locked --release`.
* In a separate round-trip check, 5,000 randomized line diffs and 5,000 long-line replacements reconstructed the exact updated text. Both versions read each other's snapshots in temporary sessions, including a 4 MiB input and a 100,000-line input.
* A build-time digest covers the 199,998 ordered tokens. Additional checks compared ordinary token counts across mixed scripts, whitespace, code and constructed samples with each nonzero Unicode scalar. Finite tests cannot establish equivalence for all strings.
* A Linux sandbox with no network, system libraries, home directory or Python installation successfully ran `init`, `--count`, Python and JSON selection, comparison and full recall. With no tokenizer cache, Rust works immediately where Python requires initialization.

The parsers and Unicode libraries differ. Pathological Python input is bounded before parsing. JSON nesting beyond 256 levels falls back to text or returns an explicit selection error. Preview ranking is heuristic. Check the original before concluding that information is absent.
