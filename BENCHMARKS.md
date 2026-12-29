# ExactFold 0.7.0 measurements

[Interactive comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.7.0/exactfold-0.7.0-benchmarks.html) · [Aggregate data](measurements-0.7.0.json) · [Reproduce the public checks](benchmarks/README.md#compare-060-with-070) · [Build guide](BUILD.md)

**When does it help?** If you have several line numbers in the same file, ask for them together. If you only need two fields from a long array, name those fields. For a known short range, read the range directly. For a broad search, try `rg --heading` first.

All costs here use `o200k_base`. Counts cover visible text. They cannot measure prompt caching, hidden messages, model replies, task success or subscription use. The workloads below overlap and have different baselines. Do not add the savings together.

## Reading several locations in one file

The test walks up to 120 first-parent steps in each of six public Python repositories. It groups targets by Git blob and requests at most 64 locations at a time. An independent Python syntax tree and a byte comparison check the required rows. Of 3,845 candidate edits, 12 were duplicates, 413 were singletons, 16 were excluded during parsing and 171 were refused. That leaves 3,233 locations in 524 groups, including 509 module-level line reads. The checks covered 67,422 distinct source rows across the groups.

| How the caller reads the same targets | Command and reply tokens |
|---|---:|
| 0.6.0, one `get ID --at` per location | 1,603,392 |
| 0.6.0, skip every call fully covered by previous rows | 660,731 |
| 0.7.0, one batch per group | 613,589 |
| 0.7.0, start at 400 tokens and finish the read | 648,648 |

All 524 batches beat separate calls (61.73% overall). Against a caller that tracks coverage perfectly, 450 won (7.13% overall). A snapshot already exists on both sides. With a 400-token cap, 229 groups fit, 262 used `rest`, 15 retried without a recovery hint and 18 retried after a refusal. The last row includes those responses and retries.

## Reading selected JSON fields

The public scan found 723 distinct eligible blobs across the projects. It skipped 11 invalid inputs, 50 without a task and two refused inputs. A file can contribute more than one task. Both sides start with a retained snapshot and pay for read commands and replies.

| Task | 0.6.0 | 0.7.0 | Cheaper cases |
|---|---:|---:|---:|
| First two object keys, separate calls vs one request | 153,368 | 150,094 | 647/660 |
| Array parent vs two common fields per row | 359,755 | 176,934 | 100/101 |

The 50.82% array reduction applies when the caller needs **only those fields**. Of 101 arrays, 100 came from `zerocopy` and one from `syn`. The validator checked 3,228 records. Paging at 400 tokens cost 202,124 tokens, including 392 pages and 11 oversized-row retries of the full selection. Use the original when you need every field.

## Ordinary reads, search and readback

| Output only | 0.6.0 | 0.7.0 | Shorter | Longer | Same |
|---|---:|---:|---:|---:|---:|
| 3,971 public inputs from 32 projects | 5,226,830 | 5,097,604 | 703 | 50 | 3,218 |
| Same inputs, 400-token cap | 1,061,938 | 1,060,992 | 44 | 2 | 3,925 |
| 6,212 local tool results | 4,051,187 | 4,011,097 | 582 | 36 | 5,594 |
| Same local results, 400-token cap | 1,627,651 | 1,625,554 | 87 | 10 | 6,115 |

Public inputs contained 5,882,456 tokens. On 535 ordinary reads the new view combined repeated blocks and aliases. The choice of view changes which earlier rows can be referenced later, so some later replies grew. Public previews fell from 1,981 to 1,976 and local previews from 2,794 to 2,782. A preview is partial even when its stored source is byte-exact.

Across 402 plain search results (63,160 lines), output fell from 1,108,874 to 1,078,466 tokens. Plain `rg --heading` on this sample cost just 920,918 tokens before filtering. The separate 398-input JSON Lines comparison showed no change in total displayed tokens.

The local set is a fixed private sample. Only aggregates are published. At a modeled 10% full reread rate among changed responses, charging pipeline commands and readbacks, savings against the original 4,307,060 tokens rose from 2.33% to 2.91%. At 400 tokens with missing rows fetched when possible, the corresponding figures were 53.71% and 53.74%. That scenario leaves other previews incomplete. The offline comparison lets you change the rate and inspect the range of possible readback costs.

## Compiler diagnostics

For 2,109 public Rust reports, `--issues -C 0 -b 400` retained 25,881 of 44,022 marked evidence rows on the first read, up from 25,708. Complete first reads rose from 1,546 to 1,554. The first responses cost slightly more (574,221 to 574,791 tokens). Following up with `--after-preview` covered all marked rows in both versions for a total of 956,526 and 956,347 tokens respectively. These are annotated rows, not a measure of how many bugs an agent could fix.

## Runtime and release checks

Each test ran both binaries on 4,369 public inputs including JSON Lines. Each binary ran three times per input after warm-up with recent history disabled. The order alternated. Values below are percentiles of per-input medians in milliseconds, including process startup. A separate ARM64 check overlapped part of the uncapped run. These figures describe a single machine under load.

| Mode | p50, 0.6.0 | p50, 0.7.0 | p95, 0.6.0 | p95, 0.7.0 |
|---|---:|---:|---:|---:|
| Ordinary | 1.976 | 2.114 | 7.158 | 7.861 |
| 400-token cap | 3.061 | 3.118 | 8.033 | 8.206 |

The x86-64 build passed 287 tests in release mode and 287 in debug mode, plus 263 without default features. A subset of 78 tests ran on emulated ARM64. The two Linux builds agreed on 195 targeted checks and 13,811 paired CLI checks across 4,369 public inputs, including 589,505 reconstructed rows. The Python suite passed 94 tests. An independent tokenizer check found zero mismatches in 49,942 cases. The MCP tool schema grew from 232 to 282 tokens, which matters for very short sessions.

## Earlier measurements for ExactFold 0.6.0

[Interactive comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.6.0/exactfold-0.6.0-benchmarks.html) · [Aggregate data](measurements-0.6.0.json) · [Reproduce the public checks](benchmarks/README.md#compare-051-with-060) · [Build guide](BUILD.md)

**What should I run?** Read a known small range directly. For a compiler location with unknown boundaries try `--at LINE`. If a failed command might print many pages, try `run --issues -C 0 -b 400`, check its exit status and follow up on any `preview`. For text you must consume in full, start with the original.

These measurements count `o200k_base` tokens in visible text. They say nothing about the cost of hidden messages, model replies, prompt caching or subscription limits. A byte-exact snapshot proves recoverability. It cannot prove a particular preview contained the clue you needed.

## Mixed outputs and the cost of coming back

Both releases processed the same **6,212** local tool results, totaling **4,307,060** tokens, in session order. The first 3,631 and later 2,581 results remain separate in the JSON. The inputs are private. The [earlier sampling notes](#scope-and-exclusions) explain the exclusions. Replaying 0.5.1 reproduced all 72 published counts across the two partitions, their totals and three modes. The later partition has been measured before, so this is a regression check.

| Release · cap | Reply tokens | Partial | With pipe | 10% full | 10% rest |
| --- | ---: | ---: | ---: | ---: | ---: |
| 0.5.1 · ordinary | 4,075,016 | 0 | 4.95% | 2.01% | 2.01% |
| 0.6.0 · ordinary | 4,051,187 | 0 | 5.51% | 2.33% | 2.33% |
| 0.5.1 · 400 | 1,625,782 | 2,808 | 61.24% | 52.15% | 52.15% |
| 0.6.0 · 400 | 1,627,651 | 2,794 | 61.20% | 52.10% | 53.71% |
| 0.5.1 · 800 | 2,465,731 | 1,542 | 41.74% | 33.76% | 33.76% |
| 0.6.0 · 800 | 2,460,819 | 1,524 | 41.86% | 33.81% | 35.75% |

`Reply tokens` includes headers. `With pipe` is the reduction after charging the pipe command on every call. The last two columns assume an independent 10% chance of rereading each changed answer. The first option charges a full `get ID`. The second uses `--after-preview N` for eligible 0.6.0 previews and a full read for everything else. The 10% rate is hypothetical. The offline comparison lets you change it.

The ordinary gain against 0.5.1 was **23,829** reply tokens, split into 9,032 and 14,797. At 400 the first replies grew by **1,869** tokens and 14 fewer were partial. Returning to every changed answer would cost more than reading all sources once, even with the new follow-up.

### Restore a numbered preview

Each row counts just the second request and reply, after an identical first preview. These totals include every eligible case, even when the new request cost more. The first response and the uncapped supplement reconstructed every eligible source byte for byte. The benchmark also checked a full `get ID` independently.

| Input · cap | Eligible | Cheaper | Costlier | Full fallback | Full read | Remainder | Saved |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Local · 400 | 2,793 | 2,611 | 178 | 174 | 3,749,845 | 3,055,128 | 18.53% |
| Local · 800 | 1,523 | 1,461 | 62 | 60 | 2,945,935 | 2,112,278 | 28.30% |
| Public · 400 | 1,967 | 1,958 | 9 | 9 | 5,572,217 | 5,130,282 | 7.93% |
| Public · 800 | 1,382 | 1,378 | 4 | 4 | 5,199,274 | 4,493,071 | 13.58% |

A labeled `[full]` includes both its own header and a longer command. A result can cost more even if its body is shorter. Structured previews such as a Git patch overview are outside this method. A capped second reply is another preview if it cannot fit. A diagnostic supplement has a different goal, described below.

## Public projects

The [32 fixed revisions](benchmarks/projects-0.6.json) provide a second, reproducible corpus. Both releases receive the same input for each pair. The tables here count **reply text**. The aggregate JSON separately charges pipes and readbacks. Counts across the different tables must not be added because they reuse input files.

| Category | Cases | Input | 0.5.1 | 0.6.0 | Cheaper | Costlier |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| code | 1,883 | 2,796,476 | 2,591,946 | 2,581,102 | 116 | 21 |
| config | 785 | 369,483 | 318,546 | 317,405 | 22 | 5 |
| docs | 853 | 992,110 | 930,563 | 929,155 | 37 | 15 |
| tree | 32 | 281,769 | 206,164 | 205,495 | 6 | 3 |
| search | 418 | 1,442,618 | 1,261,726 | 1,193,673 | 212 | 13 |
| all | 3,971 | 5,882,456 | 5,308,945 | 5,226,830 | 393 | 57 |

Of 3,971 ordinary replies, 3,521 tied. Both versions declined the same 97 other inputs. Repeated paths in search results accounted for 68,053 of the 82,115-token improvement. The capped run at 400 went from 1,058,457 to 1,061,938 reply tokens with 1,981 partial previews in the new release, down from 1,984. The first reply can grow when a more complete representation fits.

### Real searches and nested JSON Lines

| Command style | Cases | Input | 0.5.1 | 0.6.0 | Cheaper | Costlier |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| rg · line numbers | 402 | 1,359,780 | 1,161,258 | 1,108,874 | 183 | 6 |
| rg · columns | 402 | 1,486,100 | 1,281,781 | 1,231,788 | 178 | 10 |
| rg · ANSI | 402 | 4,055,034 | 3,537,719 | 3,407,254 | 208 | 5 |
| rg · headings | 402 | 920,918 | 899,551 | 894,464 | 44 | 6 |
| git grep | 402 | 1,480,787 | 1,225,561 | 1,164,529 | 187 | 10 |
| git grep · ANSI | 402 | 3,943,051 | 3,451,885 | 3,257,828 | 215 | 1 |
| rg · JSON Lines | 398 | 4,271,126 | 3,845,101 | 2,801,602 | 283 | 0 |

When human-readable matches are enough, native `rg --heading` frequently beats filtering a flat list. It changes what is printed. The JSON run keeps nested data, byte offsets and timing fields. Its 398 streams had 62,887 rows. In 213 streams a template shared repeated structure. The independent decoder checked 40,292 templated rows along with unmodified records. No paired JSON stream got longer.

Git 2.56.0 and ripgrep 15.2.0 were used. Fresh Git repositories at all 32 revisions reproduced the ordinary, capped, search and remainder totals exactly. A second JSON run saved 1,043,490 tokens against the first run's 1,043,499. Real search timings are part of the JSON, so input byte counts vary.

## Navigate from an edit to its enclosing code

The first nonblank added line from each modified Python hunk yielded 3,845 points in six projects. The standard library parser could not index 16. Input checks excluded 211. At 590 points outside a definition, the CLI returned the exact requested line. The remaining **3,028** locations in 752 file versions had enclosing functions or classes. Every returned definition matched the independent AST range and original text, including decorators. Both approaches start with a saved file and pay for the command and reply.

| Task | Tokens | Complete definitions |
|---|---:|---:|
| Read the whole file each time | 31,605,522 | 3,028 |
| Outline then the matching line range on every call | 4,162,275 | 3,028 |
| One outline per file version, then the matching ranges | 2,245,776 | 3,028 |
| Known range, no lookup charged | 1,683,937 | 3,028 |
| `--at LINE` | 1,774,477 | 3,028 |
| Twenty lines on either side | 1,036,903 | 1,460 |
| `--at LINE -b 400` | 838,464 | 2,074 |
| Above plus the missing ranges for 954 previews | 1,818,440 | 3,028 |
| Above plus a fresh full selection for 954 previews | 2,179,490 | 3,028 |

The line selector saved **57.37%** against looking up a fresh outline each time. If an outline is already in context and the exact range is known, the range is cheaper. In three cases a complete selection cost at least as much as the entire file. When both sides reuse definitions already returned in full, the totals become 828,529 with `--at` and 1,338,494 with one outline per file version plus ranges. This experiment measures Python. Other language parsers have different boundaries.

## Failure reports

### Rust compiler reports

Both releases received 2,109 archived `.stderr` reports at the same 18 revisions. Five other reports lacked a recognized heading. A child process replays each report with exit 17. The raw input totals 1,711,345 tokens. The scorer compares original line numbers and text for **44,022** error headings, locations and help messages, plus **304** pairs of proposed edits and insertion markers. Complete means every scored heading, location and help line in that report was recoverable from the displayed answers. Suggested edits are scored separately.

The capped strategies start with `exactfold run --issues -b 400 -- …`. Whenever the reply is marked `preview`, the fixed policy makes a second request. No policy looks ahead at the correct answers. The last two rows use a single uncapped diagnostic call. All totals include the commands and replies.

| Strategy | Retries | Rows | Edits | Complete | Repeated rows | Tokens |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.5.1 · first | 0 | 25,190 | 50 | 1,450 | 0 | 611,026 |
| 0.6.0 · first | 0 | 25,694 | 53 | 1,541 | 0 | 606,100 |
| 0.5.1 · retry with `--issues -C 0` | 776 | 44,022 | 300 | 2,109 | 17,000 | 1,393,984 |
| 0.6.0 · retry with `--issues -C 0` | 595 | 44,022 | 304 | 2,109 | 13,307 | 1,304,118 |
| 0.6.0 · full log on preview | 595 | 44,022 | 304 | 2,109 | 13,369 | 1,851,981 |
| 0.6.0 · supplement capped at 400 | 595 | 33,149 | 149 | 1,801 | 0 | 807,154 |
| 0.6.0 · supplement | 595 | 44,022 | 304 | 2,109 | 0 | 986,874 |
| 0.6.0 · `-C 0` on both reads | 587 | 44,022 | 304 | 2,109 | 0 | 956,526 |
| 0.5.1 · uncapped `-C 0` | 0 | 44,019 | 300 | 2,106 | 0 | 1,049,572 |
| 0.6.0 · uncapped `-C 0` | 0 | 44,022 | 304 | 2,109 | 0 | 1,049,952 |

The 0.6.0 supplement at 400 cost **986,874** tokens against **1,393,984** for the 0.5.1 diagnostic retry. The new response can refer to an identical line already present in the same reply. At 400, 37,623 of the 44,022 scored rows were available literally and 6,399 relied on a verified local reference. Using `-C 0` on **both** requests reduced the total to 956,526. A second cap left 312 further previews and 10,873 scored lines unread.

For this corpus, try `exactfold run --issues -C 0 -b 400 -- cargo check` and, on a preview, `exactfold get ID --issues -C 0 --after-preview 400`. This recovers recognized evidence. It does not reconstruct the full log. Use `get ID` to verify unrecognized failures, context or complete compiler output.

### Failing commands

One capture produced 42 failing command and test logs with 260 declared literal details. Both binaries saw the same capture. Scores below count visible details out of 260, before follow-up. Token totals include the wrapper command. The last column charges a full read when a log is missing a checked detail, an optimistic policy that assumes someone can detect misses.

| Run mode | At 80 | At 160 | At 240 | At 400 | Cost at 400 | With full reads on misses |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 0.5.1 · `plain` | 154 | 247 | 260 | 260 | 15,083 | 15,083 |
| 0.6.0 · `plain` | 172 | 249 | 260 | 260 | 15,164 | 15,164 |
| 0.5.1 · `--issues` | 154 | 247 | 260 | 260 | 11,635 | 11,635 |
| 0.6.0 · `--issues` | 172 | 249 | 260 | 260 | 11,617 | 11,617 |
| 0.5.1 · `--issues -C 0` | 154 | 245 | 258 | 258 | 9,843 | 11,171 |
| 0.6.0 · `--issues -C 0` | 172 | 249 | 260 | 260 | 9,721 | 9,721 |

These generated failures can vary with paths and tool versions. In a separate stress check, 315 distinct diagnostic inputs were replayed at every integer cap from 80 through 400. In 79,757 of 101,115 runs the initial reply contained every tracked detail. The follow-up rule used a supplement for every preview, then a full read in 321 cases where evidence could not be determined. All 1,027,521 tracked occurrences were then visible. The set includes repetitive fixtures and is a correctness exercise. A larger cap can change which lines are chosen. Never treat a preview as exhaustive.

## Launch time

Paired Linux x86-64 runs with the static musl builds. Values are **microseconds** per fresh process. For each of 4,369 inputs, the harness timed 13 calls per binary with alternating order, in addition to untimed verification. This makes 113,594 timed processes per mode. The table summarizes the median for each input. A negative change in the sum of those medians indicates less time. Results include data transfer, processing and snapshot work on this host. They do not measure model latency.

| Mode · input | Cases | Old p50 | New p50 | Old p95 | New p95 | Total time change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ordinary · all | 4,369 | 2,185 | 2,141 | 7,530 | 7,542 | -1.43% |
| ordinary · code | 1,883 | 2,032 | 1,983 | 5,954 | 5,758 | -2.29% |
| ordinary · config | 785 | 1,492 | 1,450 | 3,971 | 3,788 | -2.31% |
| ordinary · docs | 853 | 2,692 | 2,658 | 5,491 | 5,501 | +0.19% |
| ordinary · jsonl | 398 | 4,986 | 5,109 | 17,691 | 16,822 | -2.25% |
| ordinary · search | 418 | 4,277 | 4,254 | 7,946 | 8,313 | +0.98% |
| ordinary · tree | 32 | 3,760 | 3,783 | 17,348 | 15,243 | -4.46% |
| 400 · all | 4,369 | 3,395 | 3,484 | 8,245 | 8,745 | +3.25% |
| 400 · code | 1,883 | 3,213 | 3,278 | 6,715 | 7,022 | +2.11% |
| 400 · config | 785 | 1,775 | 1,733 | 5,752 | 5,803 | -0.24% |
| 400 · docs | 853 | 3,441 | 3,581 | 7,354 | 7,444 | +2.23% |
| 400 · jsonl | 398 | 6,112 | 6,554 | 15,655 | 17,463 | +7.39% |
| 400 · search | 418 | 5,989 | 6,426 | 8,992 | 9,649 | +5.63% |
| 400 · tree | 32 | 3,914 | 3,927 | 11,695 | 11,640 | +2.73% |

Two checks put the differences in perspective. A 400-token comparison of two byte-identical 0.6.0 builds differed by 0.85% in the sum of input medians. Reversing the binary arguments in another 400-token run gave a 4.98% increase for the new version, with medians of 3,314 and 3,468 microseconds. The additional runs also used 113,594 timed calls each. Order was alternated within every pair. No other benchmark ran during these measurements, but the desktop remained in use. The ordinary difference is small. A capped read consistently took longer in this test.

## Release checks

- The native release suite passed 259 tests. The build without optional grammars passed 238. The ARM64 suite under QEMU passed 72, with 177 additional cross-architecture comparisons of output and status.
- The Python reference passed 94 tests. The parity harness checked 58 paired CLI calls. Independent `tiktoken` runs checked 49,942 samples and another 21,018,238 counter cases, including exact budget boundaries.
- The dry-run cost sweep matched 39,321 first calls and 17,476 follow-ups over 4,369 public inputs. The offline calculator was checked across 1,572 browser states and 39,504 displayed figures.
- A separate location check used edit lines and the beginning, midpoint and end of definitions in six Rust, Go, JavaScript and TypeScript projects. Independent parsers supplied 96,014 matching scopes. At 422 other positions the result was a single source line. A complete block can omit a redundant title to fit a cap. The report checks both its range and its text.
- The bilingual comparison was tested in Chromium at nine widths from 320 to 1,330 pixels. It matched 90,674 figures across 5,868 states.
- The optional MCP client verified 22 Python definitions by name and location. One other input was refused. Charging the tool schema once, the name workflow cost 5,798 tokens on each release. Known line ranges via `sed` cost 4,730. A server schema can outweigh savings on small reads.
- A clean build in new source and target directories produced byte-identical [executables](BUILD.md#static-release-builds) on both architectures.

---

## Earlier measurements for ExactFold 0.5.1

[Offline comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.5.1/exactfold-0.5.1-benchmarks.html) · [Aggregate data](https://github.com/AKULA4212/exactfold/blob/v0.5.1/measurements-0.5.1.json) · [Reproduce the public checks](benchmarks/README.md) · [Build guide](BUILD.md)

Download the HTML file and open it locally to vary the budget and the cost of follow-up reads. The figures below count `o200k_base` text. They exclude client protocol overhead unless stated, model replies, cached input pricing and subscription limits. A returned excerpt can miss the detail you need.

## Where the savings come from

### Rust compiler reports in 0.5.1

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
