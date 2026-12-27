# ExactFold 0.4.0 measurements

[Public checks and reproduction commands](benchmarks/README.md) · [Aggregate data](https://github.com/AKULA4212/exactfold/blob/v0.4.0/measurements-0.4.json) · [Previous 0.3.0 measurements](https://github.com/AKULA4212/exactfold/blob/v0.3.0/BENCHMARKS.md)

**What improves most depends on the task.** Repeated reports favor a stored baseline. A hard cap helps keep large output out of an agent transcript and can omit evidence. On short, unrelated commands, even the pipe can cost more than it saves. The figures below count `o200k_base` text including headers. They do not measure a subscription, prompt caching, retrieval by a model or task success.

## Same 6,212 tool outputs, two releases

This local comparison included **4,307,060 original text tokens**. Both Linux x86-64 CLIs received the same results in order and in separate temporary stores. Python `tiktoken` independently counted the original and emitted text. For every changed view, the harness required its recovery ID and used `get ID` to compare the original bytes. The verification reads are excluded from the output totals and modeled separately below.

| Mode | Output | Reduction | Changed views | Partial previews |
|---|---:|---:|---:|---:|
| 0.3.0 ordinary | 4,197,233 | 2.55% | 709 | 0 |
| 0.4.0 ordinary | 4,114,783 | 4.46% | 1,191 | 0 |
| 0.3.0 with `-b 400` | 1,635,542 | 62.03% | 3,128 | 2,872 |
| 0.4.0 with `-b 400` | 1,629,192 | 62.17% | 3,208 | 2,834 |

The cap itself accounts for most of the reduction. A more interesting difference at a fixed budget is **which facts remain visible** in the [patch and diagnostic checks](benchmarks/README.md).

### Charge the commands and the follow-up reads

The ordinary suffix ` | exactfold` cost three tokens per call. ` | exactfold -b 400` cost seven. Each scenario pays the suffix on all 6,212 calls. The last two columns assume a 10% chance of rereading each changed view, charging the retrieval command and the returned text. The five-line scenario reads up to five lines near the middle of the result. It assumes their location is known.

| Mode | Net tokens before reads | With full reads | With five-line reads |
|---|---:|---:|---:|
| 0.3.0 ordinary | 91,191 | 0.79% | 1.87% |
| 0.4.0 ordinary | 173,641 | 1.56% | 3.48% |
| 0.3.0 capped | 2,628,034 | 52.02% | 59.12% |
| 0.4.0 capped | 2,634,384 | 52.11% | 59.24% |

For example, the new ordinary filter saves 192,277 output tokens. Subtract 18,636 for the pipes and 10% of the 1,065,992 tokens needed to reopen every changed result. The estimate is 67,041.8 tokens, or 1.56% of the original. If the largest results are reopened most often, costs can be higher. Command envelopes, model replies, caching and the price of reading this report are excluded.

### Scope and exclusions

The private sample consists of tool results recorded before this release work. It includes code, diagnostics, listings, patches and other mixed text. Recognized script envelopes were stripped. Empty output, unfamiliar envelopes, known truncations and inputs rejected by the reference validator were excluded. The new guard refused one further result containing terminal controls. It was excluded from both sides. The tokenizer matched on all 6,212 common inputs. No recorded command was executed.

Each source session was treated as one working directory. Recent-line history was aged on the source timeline and reset at compaction. The early group contained 3,631 results and informed development. On the later 2,581 results alone, ordinary reduction was 2.17% in 0.3.0 and 4.36% in 0.4.0. These are local observations from one installation. Inputs remain private. The public scripts below let others evaluate separate workloads.

### Check your own distribution

```bash
exactfold cost --demo
exactfold cost --replay --json approved-results.jsonl
exactfold cost --replay --html approved-results.jsonl > results.html
```

`cost --replay` starts each result independently, so it cannot reuse a recent block. On the same accepted inputs using this policy, 0.4.0 emitted **4,172,872** ordinary tokens and **1,640,900** capped tokens. The aggregate report matched 12,424 separate CLI invocations with `--independent` across the two policies. A third scenario charges the capped suffix only on the 2,935 inputs over 400 tokens. It assumes sizes are known in advance. See [input formats and exclusions](benchmarks/README.md#profile-local-outputs-without-writing-a-snapshot).

## Evidence and comparisons

| Task | Result | Limitation |
|---|---|---|
| 252 historical Git patches | At 400 tokens, 428 of 467 file targets were visible, up from 336 | A path and one whole distinctive change score a hit. Review the full patch before approval. |
| 12 pytest reports with standard-library failures | At 120 tokens, 53 of 72 facts were visible, up from 39 | Multiple simultaneous errors can crowd out locations. Even at 400, two facts were missing. |
| 240 checks of four files | `pack --delta` used 26,084 tokens including commands and showed 32/32 changes. Four 0.3.0 watches used 35,319 and showed 24/32. | 214 refreshes had no edit. Native Git used 14,021 tokens when both versions were in history. |
| 41 pairs of retained snapshots | All 41 complete comparisons reconstructed the current bytes. The comparisons and commands used 23,007 tokens against 335,477 to read both versions. | The two snapshots already existed. At 400 tokens, eight comparisons became partial. |
| 21 Python definitions through MCP | 5,392 tokens including a single tool schema, compared with 46,371 for the files | With exact line ranges known, `sed` needed only 4,349 tokens. Client framing is separate. |

[Run the public checks](benchmarks/README.md) for fixed project revisions, exclusions, independent decoders and measurements against Git and RTK. Use trusted tools and fixtures. The failure checks run deliberate failures, including tests against mutated temporary copies of the Python reference. The Git history checks read patches and blobs without running code from those projects.

## Fresh-process speed

One Linux x86-64 run of [timing.py](https://github.com/AKULA4212/exactfold/blob/v0.4.0/benchmarks/timing.py) used 100 measured launches per case per binary, in paired randomized order after five warm-ups. Values are median / 95th percentile in milliseconds. The source files are those in this release. The log has 2,500 generated rows. Standard output goes to `/dev/null`.

| Task | 0.3.0 | 0.4.0 |
|---|---:|---:|
| Print version | 0.30 / 0.42 | 0.38 / 0.53 |
| Short text | 0.94 / 1.17 | 1.03 / 1.29 |
| Count `src/render.rs` | 0.84 / 1.11 | 1.30 / 1.56 |
| View `src/runner.rs` | 3.01 / 3.39 | 2.71 / 2.99 |
| Select one Python definition | 11.28 / 11.91 | 4.10 / 4.57 |
| Log preview, cap 400 | 10.56 / 11.12 | 7.83 / 8.51 |
| Check an unchanged log | 2.24 / 2.50 | 2.54 / 2.85 |
| Read the full log back | 1.38 / 1.63 | 2.16 / 2.49 |

The new release was faster on the definition, preview and Rust file view. Short calls, counting and retrieving the entire log took longer. Results vary with CPU load, filesystem cache and storage. The new static binaries include extra language parsers. ARM64 performance has not been measured on native hardware.

## Release verification

The release passed 121 native Rust tests and 116 tests with optional grammars disabled. The Python compatibility harness ran 94 reference tests with explicit checks for changed counter behavior and new accounting fields. It included 10,408 token counts. The Python 0.2.1 implementation remains a test oracle for the original feature set. [Build instructions](BUILD.md) cover the native checks.

On Linux x86-64 with QEMU 11.1.3, 35 ARM64 Rust tests passed. The [cross-architecture check](https://github.com/AKULA4212/exactfold/blob/v0.4.0/benchmarks/architectures.py) ran 106 CLI comparisons with identical standard output, errors and expected exit status. Two separate builds produced matching executable bytes for each target.

For the optional compatibility suite, use Python 3.11 or later with `tiktoken`. Initializing the Python reference can download its vocabulary. The Rust executable is self-contained.

```bash
python3 -m venv .venv
.venv/bin/python -m pip install tiktoken==0.14.0
.venv/bin/python exactfold.py init
cargo build --release --locked --bin exactfold --example parity
.venv/bin/python parity.py target/release/exactfold target/release/examples/parity
```

[measurements.json](https://github.com/AKULA4212/exactfold/blob/v0.4.0/measurements.json) contains the historical 0.3.0 comparison with Python. Use [measurements-0.4.json](https://github.com/AKULA4212/exactfold/blob/v0.4.0/measurements-0.4.json) for the two native releases.
