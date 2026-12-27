# Can you still see the evidence?

These checks count text that a person or agent would actually receive, including the recovery header. Every shortened view must fit its requested budget when counted by independent Python `tiktoken`. Each one is read back by ID and compared byte for byte with the input. A missing fact is a miss even when the file can be recovered. An unchanged raw output needs no snapshot.

## Run locally

Use two absolute paths to compiled Linux binaries. Run these commands from the checkout root. The optional Python environment is only for the benchmarks. The first Python tokenizer call may download its vocabulary.

```sh
python3 -m venv .venv
.venv/bin/python -m pip install tiktoken==0.14.0
old=/path/to/exactfold-0.3.0
new=/path/to/exactfold-0.4.0
.venv/bin/python benchmarks/failures.py "$old" "$new" --budgets 80,120,240,400
.venv/bin/python benchmarks/patches.py "$old" "$new"
```

`failures.py` runs its own deliberately failing fixtures in a temporary directory. Install `rustc`, `cc` and `node` for all six command cases. It prints the actual number run. `--json` includes the missing fact names. `patches.py` needs Git and only reads the chosen history or creates temporary repositories. It does not execute programs from the measured checkout. Use a trusted local repository and avoid sensitive material.

## Failures among passing tests

Each fact is a literal substring declared before the CLI is called, such as a path, line number, expected value or actual value. The script first checks that the original output really contains it. A match can appear anywhere in the preview. Seeing all facts still leaves room to miss the cause.

| Cap per command | 0.3.0 | 0.4.0 |
|---:|---:|---:|
| 80 | 13/29 | 24/29 |
| 120 | 23/29 | 29/29 |
| 240 | 29/29 | 29/29 |
| 400 | 29/29 | 29/29 |

One Linux x86-64 run used Python 3.11.16, Rust 1.100.1, Node 26.10.0 and GCC 16.2.1. Test output, process IDs, order and timings vary. At 120 tokens the separate set of 30 synthetic diagnostics gave 37/48 and 48/48. Both sets were used in development.

## Historical patches

Use a repository at the indicated tag. These three commands only download public Git history.

```sh
git clone -q --no-checkout --depth=150 --branch v2.32.5 https://github.com/psf/requests.git requests
git clone -q --no-checkout --depth=150 --branch 14.1.1 https://github.com/BurntSushi/ripgrep.git ripgrep
git clone -q --no-checkout --depth=150 --branch v5.1.0 https://github.com/expressjs/express.git express
for project in requests ripgrep express
do
  .venv/bin/python benchmarks/patches.py "$old" "$new" --history "$project" --commits 100
done
```

Measured first-parent history with Git 2.56.0. Each diff uses the Myers algorithm, three lines of context and no rename detection, external diff, color or text conversion. The extraction script runs both binaries on identical input in independent mode. The same 252 of 300 patches were compared at all four caps. One binary or large patch, 21 without qualifying lines and 26 refused by one or both input guards were excluded. Guard matches can include innocent examples in source code.

A target is a **file in a patch** with a name the script can parse and a changed line of 12–512 characters after trimming. That line must occur only once among all edit and context rows in the patch. A hit requires both the path as a substring and any such complete edited line with an edit marker. It does not require the most important edit. A second check maps every displayed Git preview coordinate and fragment back to the original hunk and confirms file boundaries. A displayed `L12:34` addresses the **patch** for `exactfold get ID 12:34`. A prefix `-8|` or `+9|` addresses the old or new **file**.

| Repository and starting commit | Patches | Targets | 0.3.0 hits at 400 | 0.4.0 hits at 400 |
|---|---:|---:|---:|---:|
| [Requests](https://github.com/psf/requests/commit/b25c87d7cb8d6a18a37fa12442b5f883f9e41741) | 85 | 146 | 116 | 141 |
| [ripgrep](https://github.com/BurntSushi/ripgrep/commit/4649aa9700619f94cf9c66876e9549d83420e16c) | 92 | 158 | 122 | 148 |
| [Express](https://github.com/expressjs/express/commit/cd7d4397c398a3f3ecadeaf9ef6ac1377bd414c4) | 75 | 163 | 98 | 139 |

| Cap per patch | 0.3.0 hits | 0.4.0 hits | 0.3.0 tokens | 0.4.0 tokens |
|---:|---:|---:|---:|---:|
| 120 | 180/467 | 278/467 | 28,854 | 27,296 |
| 240 | 279/467 | 381/467 | 53,909 | 49,988 |
| 400 | 336/467 | 428/467 | 74,767 | 70,464 |
| 800 | 398/467 | 456/467 | 101,839 | 98,670 |

`git diff -U3` emitted 179,169 tokens and `git diff -U0` emitted 140,028 across these patches. Both include the full edit set. For a known file, `git diff -- path` can be cheaper and more useful. At 400 tokens the new previews still missed 39 target files. Use the original before approving a change.

The historical sample helped tune the preview. The separate generated set has 12 patches with 80 known changes. There a hit needs the filename and **both** target strings, even for long lines and mechanical renames. At 400 tokens results were 4/80 and 63/80 respectively. The two definitions of a hit are different.

All counts are `o200k_base` text estimates. Real sessions can include commands, additional reads, tool framing, cached input and replies. These measurements do not predict a bill, a subscription limit or whether an agent solves the task.

## Count the same text independently

```sh
cargo build --release --locked --example parity
.venv/bin/python benchmarks/tokens.py target/release/examples/parity --sweep --cases 40000
```

This compares ordinary text token counts with Python `tiktoken`. The generated inputs include all 1,110 one- to three-digit strings, mixed scripts, punctuation, special token spellings as ordinary text and runs near the short-piece threshold. `--sweep` adds batches covering every Unicode scalar in four contexts. There were zero mismatches across 49,942 checks. A batch checks the total for that sequence. It cannot prove the result for every possible string. The probe bypasses the CLI's input guards and is only for local tests on disposable data.

## Concurrent writers

```sh
.venv/bin/python benchmarks/concurrency.py "$old" "$new" --jobs 16
.venv/bin/python benchmarks/concurrency.py "$old" "$new" --jobs 32 --large
```

Every worker starts a separate process, sends a distinct log to `--independent -b 400`, and verifies the returned ID and token ceiling. The timer covers the whole group through view validation. Afterwards, a separate read checks the original bytes and another checks that an unrelated session cannot read them. The script also checks SQLite integrity, receipt counts and retained entry counts.

| Writers | Bytes before worker header | 0.3.0 group time | 0.4.0 group time |
|---:|---:|---:|---:|
| 16 | 120,188 | 0.866 s | 0.042 s |
| 32 | 120,188 | 2.476 s | 0.090 s |
| 32 | 1,553,502 | 3.240 s | 0.443 s |
| 64 | 120,188 | 5.594 s | 0.215 s |

One run on Linux x86-64 with 12 logical CPUs. These are simultaneous bursts using a fresh temporary store, not a typical single command. Wait times depend on scheduling, filesystem and CPU. Repeated checks of a shared `-k` label still serialize so the next process uses the committed predecessor. The separate `tests/parallel.rs` suite verifies that chain and rollback under a failed ledger write.
