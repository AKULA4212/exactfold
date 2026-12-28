# ExactFold 0.5.1 measurements

[Offline comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.5.1/exactfold-0.5.1-benchmarks.html) · [Aggregate data](https://github.com/AKULA4212/exactfold/blob/v0.5.1/measurements-0.5.1.json) · [Reproduce the public checks](benchmarks/README.md) · [Build guide](BUILD.md)

Download the HTML file and open it locally to vary the budget and the cost of follow-up reads. The figures below count `o200k_base` text. They exclude client protocol overhead unless stated, model replies, cached input pricing and subscription limits. A returned excerpt can miss the detail you need.

## Where the savings come from

### Rust compiler reports

**What changed since [0.5.0](https://github.com/AKULA4212/exactfold/blob/v0.5.0/BENCHMARKS.md).** Rust can print the compiler’s advice many lines after an error. When a report has the corresponding compiler layout, ExactFold now prioritizes secondary locations, `help:` messages, and the first proposed source line with its insertion marker. A note or blank lines before the first location no longer break that association.

We compared `exactfold run --issues -b 400` on the same saved `.stderr` files. A checked row only counts when its entire text appears at the original line number. An error is a matching error heading. Locations include secondary `-->` rows. Complete means every checked error, location and help line in one report was visible. It does not imply that every note, code fragment or fix was visible.

| Sample | Release | Errors | Locations | Help | Complete | First tokens | With a full read on a miss |
|---|---|---:|---:|---:|---:|---:|---:|
| Ten projects | 0.5.0 | 1,489/1,621 | 1,335/2,567 | 107/967 | 459/633 | 121,095 | 406,456 |
| Ten projects | 0.5.1 | 1,495/1,621 | 1,500/2,567 | 391/967 | 558/633 | 129,513 | 355,188 |
| Rust Clippy | 0.5.0 | 12,094/14,463 | 5,827/14,225 | 1,178/7,155 | 518/1,281 | 420,198 | 1,511,736 |
| Rust Clippy | 0.5.1 | 12,094/14,463 | 6,107/14,225 | 2,089/7,155 | 746/1,281 | 430,887 | 1,399,292 |
| Five new projects | 0.5.0 | 835/1,067 | 591/1,459 | 18/498 | 125/195 | 49,374 | 170,848 |
| Five new projects | 0.5.1 | 835/1,067 | 621/1,459 | 58/498 | 146/195 | 50,626 | 163,295 |

The 633 reports from ten projects helped develop the change. Two more repositories in that scan had no matching files. The Clippy check exposed a layout with advice and no location. Five of its 1,286 snapshots had no matching error and were excluded. We then ran the final code on 195 additional reports from five other projects. Those reports were kept separate during development.

At 400 tokens, at least one newly visible row appeared in 510 reports. At least one formerly visible row disappeared in 46. These groups can overlap. The new version retained every previously visible error heading and adjacent error/location pair in this test. Across the three samples, complete reports rose from **1,102 to 1,450 of 2,109**. On the five new projects the first replies were 2.5% larger. The modeled cost with full retrieval on each miss fell by 4.4%, but still exceeded reading those original files directly (142,781 tokens).

Without a cap, `--issues` retained the checked rows in all 2,109 reports in these samples. For shorter views, try `--issues -C 0`. Removing neighbors can omit useful details too. On the five new projects without a cap, the zero-context version retained all checked rows in 192 of 195 reports. At 400 tokens it is possible to miss even the whole proposed edit. In that sample the benchmark found 0 of 21 complete single-line insertion examples at the default context setting.

The benchmark replayed stored bytes with exit 17. It did not build the external projects or measure how often a model fixed a bug. Costs include the command prefix, output and any modeled `get` with its full response. The final column assumes an observer knows when a row is missing. This is a stress test of readback cost. [Reproduce the compiler check](benchmarks/README.md#rust-compiler-reports) or open the compiler tab in the [offline report](https://github.com/AKULA4212/exactfold/releases/download/v0.5.1/exactfold-0.5.1-benchmarks.html).

### Failures in long test logs

We captured output from deliberately failing commands once. Both static executables received the same 42 logs via a child that replayed each input and exited with status 17. The script checked that status, counted the text with Python `tiktoken`, then retrieved the original bytes by ID. The prices below include the `exactfold run … -- ` prefix and the reply, including the status and the recovery header. They exclude the common child command and verification reads.

| Per-log cap | 0.4.1 details | 0.5.1 details | 0.5.1 `--issues` details | 0.4.1 tokens | 0.5.1 tokens | 0.5.1 `--issues` tokens |
|---|---:|---:|---:|---:|---:|---:|
| 80 | 147 | 153 | 153 | 3,500 | 3,494 | 3,583 |
| 160 | 238 | 247 | 247 | 6,672 | 6,714 | 6,539 |
| 240 | 248 | 260 | 260 | 9,506 | 9,476 | 8,792 |
| 400 | 258 | 260 | 260 | 15,102 | 15,037 | 11,647 |
| Uncapped | 260 | 260 | 260 | 110,499 | 110,499 | 21,126 |

The expected details are 260 literal strings, including test names, file locations, values and assertions. A hit can occur anywhere in the body. The 30 development logs contributed 192 checks. The 12 additional cases contributed 68. The separate synthetic cases in the JSON are excluded. The source logs themselves cost 109,497 tokens. Temporary paths and compiler versions can affect counts.

At 400 tokens `--issues` used **22.9% less** than the capped 0.4.1 run. At 80 it cost slightly more. The ordinary preview also benefits from the new ranking. A perfect score on this list cannot establish that a model would find the cause. At 160, five `--issues` excerpts missed at least one detail. Retrieving the complete log and charging the `get` command for each miss brings that row from 6,539 to 17,622 tokens. This policy assumes you can tell when evidence is missing. Reopening *every* excerpt at 400 would cost 120,826.

### Mixed tool output in session order

Same 6,212 accepted inputs, 4,307,060 original tokens. Each changed response was checked by retrieving the exact bytes. An independent decoder also expanded the new phrase legends back into the original text. Since 0.5.0 the ordinary mode prices actual repeat references, uses shorter references for single lines and recognizes more repeated fragments. `--issues` was off throughout this comparison.

| Mode | Reply tokens | Reduction | Partial previews | Savings with commands and 10% full reads |
|---|---:|---:|---:|---:|
| 0.4.1 ordinary | 4,114,783 | 4.46% | 0 | 1.56% |
| 0.5.1 ordinary | 4,075,016 | 5.39% | 0 | 2.01% |
| 0.4.1 `-b 800` | 2,480,255 | 42.41% | 1,558 | 33.54% |
| 0.5.1 `-b 800` | 2,465,731 | 42.75% | 1,542 | 33.76% |
| 0.4.1 `-b 400` | 1,629,192 | 62.17% | 2,834 | 52.11% |
| 0.5.1 `-b 400` | 1,625,782 | 62.25% | 2,808 | 52.15% |

Each pipeline pays the token count of ` | exactfold` plus the flags, including on unchanged outputs. The final column charges another 10% of the total cost of `exactfold get ID` and the entire original for each changed reply. The 0.5.1 ordinary estimate is `1 − (4,075,016 + 18,636 + 0.1 × 1,267,431) / 4,307,060`. Full retrieval on every change would increase the cost by 24.47% over direct reading. Ordinary savings disappear at a modeled full-read rate of 16.8%.

The early group of 3,631 inputs informed development. On the later 2,581 alone, ordinary text reduction rose from 4.36% to 5.19%. Both groups came from one private installation. [Scope and exclusions](#scope-and-exclusions) apply to both releases. No historical commands were executed. Only aggregate counts are public. Use [local replay](benchmarks/README.md#profile-local-outputs-without-writing-a-snapshot) on your own distribution to test independent results without session history.

### Several source locations in one call

The public test reads already saved Python files. Each task includes a top-level function definition and direct calls with the same spelling, with one neighboring line on each side. Adjacent windows merge. The script compares the exact contents with Git blobs and charges command text plus replies. The old version receives the cheaper of separate reads and one enclosing read **for each task**. A new read labels each returned block.

| Project | Tasks | Blocks | Best old cost | 0.5.1 list |
|---|---:|---:|---:|---:|
| Requests | 21 | 50 | 1,934 | 1,793 |
| Flask | 15 | 35 | 1,469 | 1,395 |
| Click | 61 | 162 | 7,019 | 6,535 |
| pytest | 241 | 630 | 28,016 | 26,362 |
| Black | 159 | 451 | 21,554 | 19,927 |
| Pydantic | 213 | 590 | 28,861 | 26,889 |
| **Total** | **710** | **1,918** | **88,853** | **82,901** |

The lists cost **6.70% less** in total. They won 660 tasks, tied 18 and cost more on 32. Separate reads alone cost 89,126. Both versions declined the same seven files with 21 candidate tasks. We scanned 273 files and used 143 with eligible windows. Matching names may resolve to different objects. This test assumes you already know the line numbers and have a snapshot. A direct local range command may be cheaper when the file is available.

### Launch time on Linux x86-64

Median and 95th percentile in milliseconds, 180 measured fresh processes per task per binary after five warm-ups. Launch order varied within each round. The filesystem cache may be warm. Both binaries operated on the same 0.5.1 sources or generated 2,500-line log. Small differences can be noise.

| Task | 0.4.1 | 0.5.1 |
|---|---:|---:|
| Short text | 1.03 / 1.31 | 1.10 / 1.38 |
| Count Rust source | 1.12 / 1.41 | 1.27 / 1.55 |
| Ordinary Rust file view | 2.85 / 3.51 | 2.59 / 3.32 |
| Select Python function | 4.27 / 5.07 | 4.49 / 5.16 |
| Log at 400 tokens | 8.36 / 9.61 | 8.20 / 9.15 |
| Unchanged log | 2.45 / 2.95 | 2.54 / 3.08 |
| Retrieve entire log | 2.10 / 2.46 | 2.16 / 2.60 |

### Checks for 0.5.1

- 160 native Rust tests, 155 with optional grammars off, 94 Python reference tests and 58 paired CLI checks in the compatibility harness.
- 49,942 tokenizer comparisons with `tiktoken`, zero mismatches. Under QEMU, 48 ARM64 Rust tests and 129 matching CLI checks across architectures.
- Independent clean builds produced [identical executable hashes](BUILD.md) on both targets.
- With Python MCP SDK 1.30.0, 22 of 23 eligible source selections were verified and one file was refused. The serialized tool schema cost 232 tokens, down from 237. With the schema charged once, the new requests and replies cost 5,800 tokens, versus 49,251 for whole files and 4,730 for known line numbers with `sed`.

---

## Earlier measurements for ExactFold 0.4.1

[Reproduce the public checks](benchmarks/README.md) · [Aggregate data](https://github.com/AKULA4212/exactfold/blob/v0.4.1/measurements-0.4.1.json) · [Build guide](BUILD.md)

These measurements count `o200k_base` text. They include view headers. They cannot establish model accuracy, prompt-cache behavior or subscription usage.

## Review every edit

For `git diff --no-color | exactfold --changes` we checked each added and removed row, its sign, its line number and the exact recovery of the original patch. The totals include the pipe suffix. Git columns count patch text alone. The comparison omits the common producer command.

| Git history | Patches | File sections | Changed rows | Git -U3 | Git -U0 | All edits with `--changes` |
|---|---:|---:|---:|---:|---:|---:|
| Requests, ripgrep, Express | 252 | 569 | 6,519 | 179,169 | 140,028 | **114,636** |
| [Axios](https://github.com/axios/axios/commit/b2cb45d5a533a5465c99559b16987e4d5fc08cbc) | 68 | 117 | 2,401 | 53,936 | 46,039 | **40,656** |

In the first group the savings were 36.0% against Git with three context lines and 18.1% against zero context. This includes 1,260 tokens for invoking the filter. All 252 outputs cost less than `-U3` and 249 cost less than `-U0`. On Axios, all 68 cost less than either baseline.

This is a review view. It omits unchanged code, hunk headings and index hashes. For a patch to apply or for surrounding logic, read the original. These are selected text patches. From 300 revisions in the first group we excluded 1 binary or large patch, 21 without qualifying targets and 26 rejected by input checks. For Axios the corresponding exclusions from 100 revisions were 15, 9 and 8. See the [selection rule](benchmarks/README.md#historical-patches).

### Additional projects tested after release

The [ten-project check](benchmarks/README.md#check-ten-projects) includes the four histories above. The published executable retained all 38,624 edited rows in the 868 eligible patches from 1,000 comparisons. With the pipe suffix it cost 718,538 tokens versus 985,032 for Git with three context lines and 820,477 with zero. See the linked table for exclusions, exact commits and per-project results.

## What if a preview misses something?

The 252 patches contain 467 target files with a distinctive changed line. A hit means the view contains a path and at least one such full line. A single patch may miss several targets. All totals include the pipe. A full read adds both `exactfold get ID` and the entire patch once.

| Preview cap | Hits in 0.3.0 | Hits in 0.4.1 | Patches with a miss in 0.4.1 | First views in 0.4.1 | With a full read on each miss | With a full read after every partial preview |
|---:|---:|---:|---:|---:|---:|---:|
| 80 | 54 | 165 | 171 | 20,206 | 172,215 | 202,596 |
| 120 | 180 | 278 | 80 | 29,060 | 142,459 | 210,476 |
| 240 | 279 | 381 | 26 | 51,752 | 121,707 | 216,056 |
| 400 | 336 | 428 | 10 | 72,228 | 121,188 | 219,884 |
| 800 | 398 | 456 | 2 | 100,434 | 129,827 | 214,131 |
| 1,600 | 431 | 462 | 1 | 125,687 | 146,376 | 211,391 |
| 3,200 | 452 | 467 | 0 | 148,577 | 148,577 | 199,259 |

The miss column uses an answer key. A live agent cannot count on knowing what it missed. At 400 tokens, reopening all 106 partial previews would cost **more than reading Git directly**. When the task needs the edits alone, `--changes` supplied every changed line for fewer tokens here than even the lowest total with selective full reads.

## Measure a range of limits locally

`exactfold cost --replay --sweep --html approved-results.jsonl > results.html` estimates every policy in a single pass. Each input starts without recent history. These are the same 6,212 accepted local outputs used below, totaling 4,307,060 tokens. The estimate charges a pipe on every call and a full retrieval on 10% of changed views in expectation. It excludes the cost of the report itself.

| Per-result cap | Text emitted | Partial previews | Modeled reduction |
|---:|---:|---:|---:|
| Ordinary | 4,172,872 | 0 | 0.81% |
| 80 | 409,078 | 5,082 | 79.42% |
| 120 | 602,153 | 4,731 | 75.03% |
| 240 | 1,111,693 | 3,851 | 63.56% |
| 400 | 1,640,900 | 2,875 | 51.92% |
| 800 | 2,510,068 | 1,566 | 33.12% |
| 1,600 | 3,358,175 | 656 | 15.23% |
| 3,200 | 3,975,510 | 167 | 3.12% |

The aggregate counters matched 49,696 individual CLI views including independent token counts, with 21,928 byte-for-byte recovery checks. A low cap leaves more out. The session-aware 0.4.0 figures below answer a different question because they allow reuse of recent output.

## Fresh processes on the same x86-64 host

Values are median / 95th percentile in milliseconds across 180 launches per case per static Linux binary. Each round shuffled the order of the three versions. We excluded five warm-up launches per task. The filesystem cache may be warm. The source inputs are from 0.4.1. The log contains 2,500 generated lines.

| Task | 0.3.0 | 0.4.0 | 0.4.1 |
|---|---:|---:|---:|
| Short text | 0.97 / 1.20 | 1.11 / 1.33 | 0.80 / 0.98 |
| Count `src/render.rs` | 0.96 / 1.18 | 1.33 / 1.55 | 0.86 / 1.06 |
| Read `src/runner.rs` | 3.24 / 3.66 | 2.86 / 3.17 | 2.33 / 2.61 |
| Python definition | 11.84 / 12.82 | 4.43 / 5.09 | 3.70 / 4.16 |
| Log preview at 400 | 10.94 / 11.96 | 8.02 / 8.73 | 7.37 / 8.01 |
| Unchanged log | 2.30 / 2.59 | 2.59 / 2.94 | 2.07 / 2.30 |
| Full log recovery | 1.47 / 1.74 | 2.26 / 2.58 | 1.75 / 1.98 |

All seven medians improved against 0.4.0. Full recovery remained slower than in 0.3.0. These timings exclude model and network time.

The 0.4.1 release passed 129 native Rust tests, 124 without optional grammars and 94 Python reference tests. Under QEMU, 37 ARM64 Rust tests passed and 115 CLI comparisons matched stdout, stderr and expected status. No ARM hardware speeds are inferred. Two independent builds produced identical binaries on each target.

---

## Earlier measurements for ExactFold 0.4.0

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
