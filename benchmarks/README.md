# Can you still see the evidence?

These checks count text that a person or agent would actually receive, including the recovery header. Every shortened view must fit its requested budget when counted by independent Python `tiktoken`. Each one is read back by ID and compared byte for byte with the input. A missing fact is a miss even when the file can be recovered. An unchanged raw output needs no snapshot.

## Compare 0.6.0 with 0.7.0

Start in a trusted **v0.7.0** tree. Use the same [fixed public data](#set-up-the-fixed-public-data), Python environment and `root` as below. Keep the two binaries in separate, verified directories. For testing the earlier release, use its own tagged benchmark scripts.

```bash
old=/absolute/path/to/exactfold-0.6.0
new=/absolute/path/to/exactfold-0.7.0
pair=("$old" "$new" "$root")
all=(--manifest benchmarks/projects-0.6.json)
"$py" benchmarks/batches.py "${pair[@]}" > "$work/locations.json"
"$py" benchmarks/projections.py "${pair[@]}" > "$work/fields.json"
"$py" benchmarks/ordinary.py "${pair[@]}" "${all[@]}" > "$work/ordinary.json"
"$py" benchmarks/ordinary.py "${pair[@]}" "${all[@]}" --budget 400 > "$work/capped.json"
"$py" benchmarks/search.py "${pair[@]}" "${all[@]}" --git > "$work/search.json"
"$py" benchmarks/jsonl.py "${pair[@]}" "${all[@]}" > "$work/jsonl.json"
"$py" benchmarks/followup.py "$old" "$root" --caps 240 400 800 --zero-context > "$work/issues06.json"
"$py" benchmarks/followup.py "$new" "$root" --caps 240 400 800 --zero-context > "$work/issues07.json"
"$py" benchmarks/latency.py "${pair[@]}" "${all[@]}" --with-jsonl --rounds 3 > "$work/latency07.json"
"$py" benchmarks/latency.py "${pair[@]}" "${all[@]}" --with-jsonl --rounds 3 -b 400 > "$work/latency07-cap.json"
```

- `batches.py` groups locations by Git blob and verifies the selected rows against the Python AST. It charges commands and replies, including a retry after a refused capped request. Its reuse comparison skips a single-location call whenever a previous response already covered every required source row.
- `projections.py` enumerates distinct regular JSON blobs within each project. Object requests take the first two keys. Root or top-level arrays of at least four objects contribute the first two fields common to every row, in first-row order. Each comparison starts with a retained snapshot on both sides. An oversized page is charged a retry of the full projection. The validator checks object order, numbers and exact coverage.
- `ordinary.py` also checks path and hit legends, repeated blocks, and the original source bytes. Which previous output can be referenced depends on the earlier choices in each run. Each project starts with a purge of its disposable test store. The independent Python decoder keeps literal antecedents only in memory.

The [aggregate data](../measurements-0.7.0.json) and [method notes](../BENCHMARKS.md) describe exclusions and the modeled readback cost. The private aggregate is separate and cannot be reproduced from these Git repositories.

## Compare 0.5.1 with 0.6.0

Start in a trusted **v0.6.0** source tree on Linux. Use absolute paths to both executables. The [report](../BENCHMARKS.md) and [aggregate results](../measurements-0.6.0.json) describe this run. The public data contains no user transcripts.

### Set up the fixed public data

The commands below use Bash, Git, ripgrep and Python 3.11. The first tokenizer call may download its vocabulary. The optional `--fetch` step downloads Git objects from 32 public GitHub repositories. It creates only missing project directories, with no working-tree checkout, no submodules and no project builds. Run `corpus.py` without `--fetch` to check revisions in an existing local directory. Shallow repositories need sufficient first-parent history. The [manifest](projects-0.6.json) pins every revision.

```bash
python3 -m venv .venv
py="$PWD/.venv/bin/python"
"$py" -m pip install tiktoken==0.14.0 pytest==9.2.0
old=/absolute/path/to/exactfold-0.5.1
new=/absolute/path/to/exactfold-0.6.0
work=$(mktemp -d)
root="$work/projects"
manifest=benchmarks/projects-0.6.json
"$py" benchmarks/corpus.py "$root" --fetch
"$py" benchmarks/corpus.py "$root"
pair=("$old" "$new" "$root")
all=(--manifest "$manifest")
```

For the six Python projects alone, append `--only requests flask click pytest black pydantic` to the corpus commands. The coordinate test can run on that subset. For a smaller ordinary run, fetch the ten projects in [ten-projects.json](ten-projects.json) and omit `"${all[@]}"` from the command. Do not mix totals from different manifests.

### Ordinary output, search and JSON Lines

```bash
"$py" benchmarks/ordinary.py "${pair[@]}" "${all[@]}" > "$work/ordinary.json"
"$py" benchmarks/ordinary.py "${pair[@]}" "${all[@]}" --budget 400 > "$work/capped.json"
"$py" benchmarks/search.py "${pair[@]}" "${all[@]}" --git > "$work/search.json"
"$py" benchmarks/jsonl.py "${pair[@]}" "${all[@]}" > "$work/jsonl.json"
```

- `ordinary.py` reads a tree listing and a deterministic sample of distinct blobs per project, at most 64 per category and 64 KiB per file. It builds separate search tasks with up to 400 hits per literal term. The new locations and template formats have independent decoders. Unchanged outputs are included. Check the `excluded` field before comparing totals.
- `search.py` materializes regular code files in temporary directories, invokes ripgrep with and without headings, columns and color, and can run `git grep` in a temporary repository. Queries are independent. Compare the native heading form when a consumer does not need repeated paths.
- `jsonl.py` passes exactly the same bytes from one `rg --json` command to both executables. Real elapsed-time fields vary on reruns. The validator checks object order, numeric spelling and the complete row sequence.

### Follow up without repeating the first reply

```bash
"$py" benchmarks/remainder.py "$new" "$root" "${all[@]}" -b 400 --next-cap 120 > "$work/rest400.json"
"$py" benchmarks/remainder.py "$new" "$root" "${all[@]}" -b 800 --next-cap 400 > "$work/rest800.json"
"$py" benchmarks/coordinates.py "${pair[@]}" --depth 120 --cap 400 > "$work/at.json"
```

The first two runs reconstruct every eligible numbered preview from its first reply and its **uncapped** supplement. They compare the result and an independent `get ID` with the source bytes. `--next-cap` separately tests a bounded supplement, then retries uncapped. A labeled full fallback is counted at its actual cost. Structured previews are counted separately.

For Python, `coordinates.py` takes the first nonblank added line from each modified hunk in 120 consecutive first-parent diffs. The standard library AST determines the innermost class or function, including decorators. It checks the complete text, a capped view and any listed remaining ranges. The outline baseline uses the exact line range from the outline. Both sides start with a saved snapshot. Reuse scenarios charge one outline per file version or skip definitions already returned in full.

### Diagnostic evidence and second reads

```bash
"$py" benchmarks/followup.py "$old" "$root" --legacy > "$work/old-compiler.json"
"$py" benchmarks/followup.py "$new" "$root" > "$work/compiler.json"
"$py" benchmarks/followup.py "$new" "$root" --zero-context > "$work/zero.json"
"$py" benchmarks/diagnostics.py "$old" "$new" --both-issues > "$work/diagnostics.json"
```

`followup.py` reuses the 18 compiler report revisions from [0.5.1](../measurements-0.5.1.json). It scores the union of original line numbers returned by each policy. An identical line reference must point to a literal anchor in the same response, at most 32 rows and 4,096 bytes back. A retry is triggered solely by the first `preview` header. `second_cap` also caps the second reply, so evidence may remain missing.

`diagnostics.py` **runs generated test programs in temporary directories**, including mutations of this project's own tests. The full toolchain is listed below. Run this from a trusted checkout. `--both-issues` requires two executables with `--issues` support. It measures matched options in the same capture. Timestamps, paths, tool versions and timings can change counts. Synthetic cases and live command output are reported in separate groups.

### Runtime and independent verification

```bash
"$py" benchmarks/latency.py "${pair[@]}" "${all[@]}" --with-jsonl --rounds 13 > "$work/time.json"
"$py" benchmarks/latency.py "${pair[@]}" "${all[@]}" --with-jsonl --rounds 13 -b 400 > "$work/time400.json"
"$py" benchmarks/latency.py "$new" "$old" "$root" "${all[@]}" --with-jsonl --rounds 13 -b 400 > "$work/reversed400.json"
cp -- "$new" "$work/control"
"$py" benchmarks/latency.py "$work/control" "$new" "$root" "${all[@]}" --with-jsonl --rounds 13 -b 400 --same-output > "$work/control400.json"
cargo build --locked --release --example parity
"$py" benchmarks/counter.py target/release/examples/parity > "$work/counter.json"
"$py" -m pip install mcp==1.30.0
"$py" benchmarks/mcp_client.py "$new"
```

Run each timing comparison alone on an otherwise quiet host. The sampler validates the replies, then alternates launch order and takes the median for each input and version. Timing includes spawning a fresh process, input, output and its snapshot work. `total_ratio` divides the sums of per-input medians. `median_ratio` is the median of individual paired ratios. Lower is faster. For the control, use two byte-identical copies on the same filesystem with execute permission. The published control used a second clean build. A single host does not predict speed on another processor or filesystem.

## Compare 0.4.1 with 0.5.1

Run from the root of a trusted v0.5.1 checkout. Use absolute paths to the two static executables. Python is only needed for the benchmarks. The first tokenizer call may download the vocabulary. The [release tables](../BENCHMARKS.md) and [aggregate JSON](https://github.com/AKULA4212/exactfold/blob/v0.5.1/measurements-0.5.1.json) include both the wins and the cases where a shorter view cost more overall.

```sh
python3 -m venv .venv
.venv/bin/python -m pip install tiktoken==0.14.0 pytest==9.2.0
old=/path/to/exactfold-0.4.1
new=/path/to/exactfold-0.5.1
.venv/bin/python benchmarks/diagnostics.py "$old" "$new" > diagnostics.json
.venv/bin/python benchmarks/timing.py "$old" "$new" --repeats 180 > timing.json
```

`diagnostics.py` generates and executes small failing programs and tests in temporary directories, including controlled mutations of this repository’s Python tests. The full run used Linux, Python 3.11.16, rustc 1.100.1, GCC 16.2.1 as `cc`, Clang 23.1.4, GNU Make 4.4.1 and Node 26.10.0. Missing optional compilers or runners reduce coverage. Check the reported case counts. Tool versions, temporary paths and terminal settings can change costs.

For each cap and mode, add the `commands` and `additional` counters. The release used 30 + 12 captured failures and scored 192 + 68 predeclared literal details. `synthetic` is reported separately. Every replay uses the same captured bytes with exit 17. `first` charges the wrapper prefix and reply. `after_miss` also charges a full retrieval on each log that missed any checked detail. `after_every_excerpt` charges every shortened reply. The script checks real recoveries even when the cost model omits them. The JSON contains aggregates only.

### Rust compiler reports

The [results](../BENCHMARKS.md#rust-compiler-reports) compare the two `--issues` implementations. Use a third executable, `prior`, for 0.5.0 in this check. `compiler_reports.py` reads regular `.stderr` Git blobs at HEAD without executing code from the projects. It checks every error heading, primary or secondary `-->` location and `help:` row against its original line number and full text. It also checks adjacent error/location pairs and a narrow class of one-line edits with a plus marker. Repeated text on another line cannot compensate for a missing row.

Run in Bash with Git and the Python environment above. The input lists in [the JSON](https://github.com/AKULA4212/exactfold/blob/v0.5.1/measurements-0.5.1.json) also record the resolved commits. Each group can be run on its own.

```bash
prior=/path/to/exactfold-0.5.0
reports=$(mktemp -d)
fetch_report_tree() {
  git clone --quiet --depth 1 --no-checkout --branch "$2" "https://github.com/$1.git" "$reports/${1#*/}"
}
fetch_report_tree serde-rs/serde v1.0.230
fetch_report_tree dtolnay/thiserror 2.0.27
fetch_report_tree dtolnay/async-trait 0.1.95
fetch_report_tree dtolnay/trybuild 1.0.128
fetch_report_tree tokio-rs/axum axum-v0.8.9
fetch_report_tree tokio-rs/tokio tokio-1.55.1
fetch_report_tree rust-lang/futures-rs 0.3.34
fetch_report_tree clap-rs/clap v4.6.10
fetch_report_tree JelteF/derive_more v2.1.1
fetch_report_tree taiki-e/pin-project v1.2.0
fetch_report_tree dtolnay/syn 3.0.12
fetch_report_tree diesel-rs/diesel v2.4.1
.venv/bin/python benchmarks/compiler_reports.py "$prior" "$new" \
  "$reports"/{serde,thiserror,async-trait,trybuild,axum,tokio,futures-rs,clap,derive_more,pin-project,syn,diesel} > projects.json

git init -q "$reports/rust-clippy"
rev=e91efe6702c60319634a7b0537c716d10a53e178
git -C "$reports/rust-clippy" fetch -q --depth 1 https://github.com/rust-lang/rust-clippy.git "$rev"
git -C "$reports/rust-clippy" update-ref HEAD "$rev"
.venv/bin/python benchmarks/compiler_reports.py "$prior" "$new" "$reports/rust-clippy" > clippy.json

fetch_report_tree google/zerocopy v0.8.66
fetch_report_tree TedDriggs/darling v0.24.1
fetch_report_tree taiki-e/pin-project-lite v0.2.19
fetch_report_tree tokio-rs/tracing tracing-0.1.45
fetch_report_tree jonasbb/serde_with v3.25.0
.venv/bin/python benchmarks/compiler_reports.py "$prior" "$new" \
  "$reports"/{zerocopy,darling,pin-project-lite,tracing,serde_with} > fresh.json
```

`old` and `new` denote the ordinary capped wrappers. `old_issues` and `issues` add the diagnostic selector. `issues_c0` requests zero neighboring lines in the new version. `first` counts the prefix and returned text. `after_miss` also charges one complete retrieval on a missing error or location. `after_miss_or_help` does the same if any checked error, location or suggestion is missing. Both policies assume you can detect omissions. The scores exclude the constant replay command and verification reads. Every actual replay returned exit 17 and every original was checked by ID. The release JSON contains all group totals and the two 400-token diagnostic rows per project.

### Follow up on several source locations

These commands fetch the six reference revisions without checking out or executing their sources. In Bash, use an empty private directory for `repos`.

```bash
repos=$(mktemp -d)
git clone --no-checkout --depth 1 --branch v2.32.5 https://github.com/psf/requests.git "$repos/requests"
git clone --no-checkout --depth 1 --branch 3.1.1 https://github.com/pallets/flask.git "$repos/flask"
git clone --no-checkout --depth 1 --branch 8.2.1 https://github.com/pallets/click.git "$repos/click"
git clone --no-checkout --depth 1 --branch 8.4.1 https://github.com/pytest-dev/pytest.git "$repos/pytest"
git clone --no-checkout --depth 1 --branch 25.1.0 https://github.com/psf/black.git "$repos/black"
git clone --no-checkout --depth 1 --branch v2.11.7 https://github.com/pydantic/pydantic.git "$repos/pydantic"
.venv/bin/python benchmarks/blocks.py "$old" "$new" "$repos"/{requests,flask,click,pytest,black,pydantic} > blocks.json
```

`blocks.py` parses UTF-8 Python blobs under `src/` and `pydantic/`. It looks for a unique top-level function definition and calls by the same name elsewhere in the file. It takes one line on either side, merges touching ranges, then checks the exact bytes for each method. The price includes the whole `get` command with a 16-digit ID and the returned text. Saving the file and locating the lines are common prerequisites. `cheaper_old` is the sum of the cheaper old method per task. The source checkouts and any readable snapshots stay local. The output records revisions, counts and exclusions.

### Additional checks

Use two absolute paths to compiled Linux binaries. Run these commands from the checkout root. The optional Python environment is only for the benchmarks. The first Python tokenizer call may download its vocabulary.

```sh
python3 -m venv .venv
.venv/bin/python -m pip install tiktoken==0.14.0
old=/path/to/exactfold-0.4.1
new=/path/to/exactfold-0.5.1
.venv/bin/python benchmarks/failures.py "$old" "$new" --budgets 80,120,240,400
.venv/bin/python benchmarks/patches.py "$old" "$new"
```

`failures.py` runs its own deliberately failing fixtures in a temporary directory. Install `rustc`, `cc` and `node` for all six command cases. It prints the actual number run. `--json` includes the missing fact names. `patches.py` needs Git and only reads the chosen history or creates temporary repositories. It does not execute programs from the measured checkout. Use a trusted local repository and avoid sensitive material.

Most historical tables below compare 0.3.0 with 0.4.0. Use the tagged binaries in a matching checkout to repeat a specific release comparison. See [0.5.1 results](../BENCHMARKS.md) for updated measurements.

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

## Verify every changed line and price follow-up reads

After cloning the three repositories above, use the commands below. The Axios tag provides a separate sample. Each invocation walks up to 100 first-parent changes per repository.

```sh
.venv/bin/python benchmarks/git_edits.py "$new" requests ripgrep express
.venv/bin/python benchmarks/readback.py "$old" "$new" requests ripgrep express
git clone -q --no-checkout --depth=150 --branch v1.7.9 https://github.com/axios/axios.git axios
.venv/bin/python benchmarks/git_edits.py "$new" axios
.venv/bin/python benchmarks/readback.py "$old" "$new" axios
```

`git_edits.py` checks every signed row and old/new coordinate against the source hunks, plus file counts, patch ranges, metadata and missing-newline markers. It checks `get ID` against the exact bytes and `get ID --changes` against the first view. A file without a qualifying target is still checked in a retained patch. Totals include the pipe suffix. The Git baselines use the emitted text only. Look for exclusions and unsupported patches before comparing results.

`readback.py` reports both releases in argument order. `first` charges the output and pipe. `read_on_miss` also charges one complete retrieval on any patch missing a target. That scenario requires the answer key. `read_after_preview` instead charges one complete retrieval for every patch with a partial preview. The counts include the retrieval command. A hit checks just one distinctive change per eligible file. Seeing all targets does not imply a complete review.

## Check ten projects

After publishing 0.4.1 we repeated the signed edit check on the original four histories and six additional repositories. We used the released x86-64 executable without code changes. Each history contributed 100 first-parent comparisons before exclusions. The project links identify the exact starting commits. [Aggregate JSON](https://github.com/AKULA4212/exactfold/blob/main/benchmarks/ten-projects.json) includes the exclusion counts for each project.

| Project | Patches checked | Changed rows | Git -U3 | Git -U0 | `--changes` with pipe | Cheaper than -U0 |
|---|---:|---:|---:|---:|---:|---:|
| [requests](https://github.com/psf/requests/commit/b25c87d7cb8d6a18a37fa12442b5f883f9e41741) | 85 | 1,582 | 45,445 | 33,590 | 28,316 | 85 |
| [ripgrep](https://github.com/BurntSushi/ripgrep/commit/4649aa9700619f94cf9c66876e9549d83420e16c) | 92 | 1,594 | 54,759 | 43,939 | 35,438 | 92 |
| [express](https://github.com/expressjs/express/commit/cd7d4397c398a3f3ecadeaf9ef6ac1377bd414c4) | 75 | 3,343 | 78,965 | 62,499 | 50,882 | 72 |
| [axios](https://github.com/axios/axios/commit/b2cb45d5a533a5465c99559b16987e4d5fc08cbc) | 68 | 2,401 | 53,936 | 46,039 | 40,656 | 68 |
| [chi](https://github.com/go-chi/chi/commit/71307f9b7e4e9527638bc951c42b782cd1560331) | 95 | 2,474 | 47,434 | 38,328 | 31,774 | 95 |
| [hiredis](https://github.com/redis/hiredis/commit/ccad7ebaf99310957004661d1c5f82d2a33ebd10) | 92 | 2,960 | 68,313 | 53,880 | 47,296 | 91 |
| [flask](https://github.com/pallets/flask/commit/7fff56f5172c48b6f3aedf17ee14ef5c2533dfd1) | 83 | 6,984 | 239,709 | 209,548 | 189,579 | 83 |
| [bat](https://github.com/sharkdp/bat/commit/25f4f96ea3afb6fe44552f3b38ed8b1540ffa1b3) | 92 | 3,334 | 78,897 | 60,858 | 49,454 | 92 |
| [ky](https://github.com/sindresorhus/ky/commit/f9a9f3889752d033f06335868fc44877fca04953) | 97 | 2,788 | 67,856 | 50,057 | 39,502 | 68 |
| [jq](https://github.com/jqlang/jq/commit/71c2ab509a8628dbbad4bc7b3f98a64aa90d3297) | 89 | 11,164 | 249,718 | 221,739 | 205,641 | 89 |
| **All ten** | 868 | 38,624 | 985,032 | 820,477 | 718,538 | 835 |

The three token columns count text sent on the first read. All 38,624 changed rows in the 868 supported patches matched their signs and coordinates. Including 4,340 tokens for the filter, the output cost 27.1% less than `-U3` and 12.4% less than `-U0` overall. The filter cost less than `-U3` on all 868. On 33 patches `-U0` was as cheap or cheaper, including 29 in ky. The review view omits unchanged code. We did not score comprehension or charge for extra reads in this comparison.

Of the remaining 132 comparisons, 21 were binary or over 1 MiB, 72 lacked a qualifying target and 37 were refused by input checks. The bat commits [9f1c62b](https://github.com/sharkdp/bat/commit/9f1c62b013ba86c6093fb2d392d904d88243077f) and [3407bf4](https://github.com/sharkdp/bat/commit/3407bf4bf646de2bc2146b7a07811ed81138f66a) contained embedded terminal color sequences. `--no-color` controls Git's formatting. It cannot remove escape bytes in the file contents. `--changes` rejects these patches explicitly.

Use the four clones from the previous sections. The six additional commands only fetch Git history. No project programs are run.

```sh
git clone -q --no-checkout --depth=150 --branch v5.2.1 https://github.com/go-chi/chi.git chi
git clone -q --no-checkout --depth=150 --branch v1.3.0 https://github.com/redis/hiredis.git hiredis
git clone -q --no-checkout --depth=150 --branch 3.1.1 https://github.com/pallets/flask.git flask
git clone -q --no-checkout --depth=150 --branch v0.25.0 https://github.com/sharkdp/bat.git bat
git clone -q --no-checkout --depth=150 --branch v1.7.5 https://github.com/sindresorhus/ky.git ky
git clone -q --no-checkout --depth=150 --branch jq-1.7.1 https://github.com/jqlang/jq.git jq
.venv/bin/python benchmarks/git_edits.py "$new" requests ripgrep express axios chi hiredis flask bat ky jq
```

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

## Optional MCP client

Run this only in a clean checkout. The client starts a local stdio reader and inspects a fixed set of 23 Python files from this repository. It also checks CRLF and missing final newline preservation, line lists, diagnostic excerpts, a stale revision error, a fresh read and a rejected path in a temporary directory.

```sh
.venv/bin/python -m pip install 'mcp==1.30.0' 'tiktoken==0.14.0'
.venv/bin/python benchmarks/mcp_client.py "$new"
```

For each script the Python AST supplies an independent list of named functions and methods spanning 5–80 lines. The script selects the middle entry after sorting by span length. One file containing simulated credentials was refused. All 22 returned selections had the expected source range and full function text. The Python SDK negotiated protocol 2025-11-25. Separate Rust integration tests send 2026-07-28 requests.

| Workflow for 22 verified definitions in 0.5.1 | Text tokens |
|---|---:|
| `cat FILE` plus full source | 49,251 |
| `exactfold_read` with a known symbol, schema charged once | 5,800 |
| Same calls with the schema charged on every call | 10,672 |
| `sed -n 'A,Bp' FILE` with exact lines known in advance | 4,730 |

The tool description and schema cost 232 tokens in a compact JSON serialization of the SDK tool object. Each MCP read includes the compact name and arguments object and complete text returned. Shell baselines include command text. This comparison excludes transport envelopes, SDK initialization, failed or skipped cases, token caching and model reasoning. There is no charge here for discovering a symbol or line number. For known lines, direct range reads were cheaper. No estimate here measures an account limit.

## Multiple changes in one line

A compact JSON export can change in two distant places. A single replacement must include everything in between. The `inline edits` view keeps multiple disjoint replacements when the complete answer is cheaper. Each `Ln Cm` marks a 1-based line and Unicode scalar column in the **old** snapshot. Decode the two JSON strings after `-` and `+`. Check the old fragment and replace it with the new one. Work right to left within each line. The unchanged gaps are verified against the new bytes before the renderer offers the view. Previews have a different contract and are always incomplete.

Use the ripgrep and Express checkouts above and Python 3.11+.

```sh
git clone -q --no-checkout --depth=150 --branch v1.7.9 https://github.com/axios/axios.git axios
.venv/bin/python benchmarks/changes.py "$old" "$new" ripgrep Cargo.lock
.venv/bin/python benchmarks/changes.py "$old" "$new" axios package.json
.venv/bin/python benchmarks/changes.py "$old" "$new" express package.json
```

Each case compares two adjacent revisions of the same manifest from 100 first-parent transitions. The script runs `--baseline manifest` then `-k manifest`. It checks both original snapshots with `get` and **independently applies** all inline replacements to verify the resulting bytes. The table counts only the response to the second command. The first receipt is listed separately. It costs the same for both binaries. The JSON exports are generated by parsing each manifest, then serializing on one line with Python `json.dumps`, with and without spaces at separators. They are alternate representations of the same changes, so do not sum these rows.

| Input | Pairs | Full current text | First receipts | 0.3.0 replies | 0.4.0 replies | Smaller / larger |
|---|---:|---:|---:|---:|---:|---:|
| ripgrep original Cargo.lock | 29 | 136,483 | 654 | 20,326 | 19,292 | 1 / 0 |
| ripgrep compact JSON | 29 | 119,753 | 647 | 36,837 | 26,115 | 6 / 0 |
| ripgrep JSON with spaces | 29 | 137,202 | 647 | 36,397 | 26,018 | 6 / 0 |
| [Axios](https://github.com/axios/axios/commit/b2cb45d5a533a5465c99559b16987e4d5fc08cbc) original package.json | 19 | 46,065 | 422 | 3,435 | 3,435 | 0 / 0 |
| Axios JSON with spaces | 18 | 38,941 | 395 | 7,831 | 3,089 | 3 / 0 |

Six compact ripgrep pairs and three spaced Axios pairs used multiple edits. Other pairs still use a single replacement, a unified diff or a view of the current text. The latter is labeled when a complete comparison is unavailable. These are development samples. The inputs were known while testing the new renderer.

One Axios export pair became identical. The older guard refused the other 18 **compact** Axios pairs. A URL and an `@` in different JSON fields looked like a single connection string. For valid, unique-key JSON the new guard rechecks its rules with whitespace at [structural separators](https://www.rfc-editor.org/rfc/rfc8259.html#section-2). All 18 passed only on the new version, so they contribute no comparative savings. Both guards refused all 46 original Express pairs and all 44 parseable exports in each format, including dependency keys named `cookie`. Two Express pairs could not be parsed as JSON. Keep sensitive input away from the tool even if the guard accepts it.

## Refresh four files together

Use the three history checkouts above. The script selects a fixed set of four files per project and walks the most recent 80 first-parent transitions at each pinned revision, oldest first. It materializes only those files in a temporary directory. The lists are in [packs.py](packs.py). They were chosen during development from files accepted by both guards, including files with several edits.

```sh
for project in express ripgrep requests
do
  .venv/bin/python benchmarks/packs.py "$old" "$new" "$project" "$project"
done
```

The cap is 800 tokens of output across four files. The 0.3.0 baseline uses four `-k` calls with 200 tokens each. The 0.4.0 alternatives use `pack -b 800` or `pack --delta -b 800`. Each workflow has a separate store. The script checks IDs on every read, retrieves original bytes on initial and changed reads and independently applies every reported complete change. It also checks the ordering of IDs in unchanged receipts.

| 240 refreshes | Returned text plus commands | Checks with at least one edit only | Reconstructed file changes |
|---|---:|---:|---:|
| Four separate `-k` calls | 35,319 | 7,165 | 24/32 |
| `pack` fresh views | 193,773 | 21,023 | No comparison requested |
| `pack --delta` | 26,084 | 8,569 | 32/32 |

The first setup calls, excluded from the table, cost 2,539, 2,433 and 2,398 tokens respectively across the projects. The cost model counts command text and the full CLI replies independently. It excludes verification calls, model responses and tool framing. On just the 26 steps with edits, independent watches were cheaper but omitted some edits. **214 steps were unchanged** in the selected files. This workload favors fast unchanged receipts.

For files already in Git, a narrower operation was cheaper. The same 240 `git diff --no-color -U2 HEAD^ HEAD -- FILES` checks cost 14,021 tokens including commands and supplied full edits without a text cap. The script compares the actual adjacent revisions and charges the equivalent command above. Git has the old versions already. Use `pack --delta` for uncommitted iterations, generated reports and other files without a convenient reference.

## Recover a precise window in a long line

`find` now includes an exact `--chars` command for a long line. The following test starts with one saved file in an empty session. It looks up identifiers near 15%, 50% and 85% of the longest line and runs the command printed by `find -b 80`. The Python check requires exactly 48 Unicode scalars before the hit and 192 from its start. Identifiers must be unique in the case-folded file.

```bash
# After cargo build --locked. Point the two directories at your local packages.
npm_cli=$(readlink -f "$(command -v npm)")
mods="$(dirname "$(dirname "$npm_cli")")/node_modules"
registry="${CARGO_HOME:-$HOME/.cargo}/registry/src"
.venv/bin/python benchmarks/windows.py "$new" \
  "$mods"/{glob,tar}/dist/{commonjs,esm}/index.min.js \
  "$mods"/diff/dist/diff.min.js \
  "$registry"/*/tree-sitter-{bash,c,cpp,go,java,javascript,lua,rust}-*/src/{grammar,node-types}.json
```

The example locates npm through its executable because a custom global prefix may point elsewhere. If your distribution separates npm dependencies, point `mods` at the directory containing `glob`, `tar` and `diff`. One run used five minified JavaScript bundles from glob 13.0.6, tar 7.5.22 and diff 8.0.4, plus 16 grammar and node type files from the versions in Cargo.lock. The script reserializes JSON without indentation. A registry with several versions may produce different totals.

| Follow-up on a retained result | Complete 240-character windows | Output tokens |
|---|---:|---:|
| `get ID N:N` | 62/62 | 1,025,517 |
| `get ID -q WORD -C 0 -b 120` | 49/62 | 6,842 |
| `get ID N:N --chars A:B` | 62/62 | 4,153 |

The capped query contained **the word** 62/62 times. The exact window is useful when nearby characters matter. These are deliberately long lines. The table excludes the original save, command text and 4,539 tokens of `find` results. The range commands themselves cost 1,518 tokens versus 1,028 for the full-line commands. For a known file and offset, a direct slice in the original file usually needs fewer steps.

## Compare a patch preview with Git and RTK

```sh
# Use the three clones from Historical patches. Omit --rtk for Git only.
.venv/bin/python benchmarks/review.py "$new" requests ripgrep express \
  --old "$old" --budget 400 --rtk "$(command -v rtk)"
.venv/bin/python benchmarks/review.py "$new" axios \
  --old "$old" --budget 400 --rtk "$(command -v rtk)"
```

This uses the same target definition and the intersection of accepted inputs. Of 300 first-parent patch pairs, one was binary or too large, 21 had no target and 26 were excluded by at least one ExactFold binary. Each Git command specifies its hunk context explicitly. For each of the 252 remaining patches we count the actual output, including any ExactFold receipt. No model is asked to interpret the code. Command text, the cost of follow-ups and stderr are excluded. `prefix` is a simulated reader stopping at 400 tokens. It is **not** an RTK option.

| Visible text | Files with evidence out of 467 | Tokens |
|---|---:|---:|
| Git -U3 | 467 | 179,169 |
| Git -U0 | 467 | 140,028 |
| [RTK](https://github.com/rtk-ai/rtk) 1.4.0 git diff -U3 | 458 | 149,196 |
| RTK git diff -U0 | 464 | 118,623 |
| Git -U3 + ExactFold 0.4.0 ordinary | 467 | 175,402 |
| Git -U3 prefix | 345 | 75,305 |
| RTK git diff -U3 prefix | 343 | 72,654 |
| Git -U3 + ExactFold 0.3.0 -b 400 | 336 | 74,767 |
| Git -U3 + ExactFold 0.4.0 -b 400 | 428 | 70,464 |
| Git -U0 + ExactFold 0.4.0 -b 400 | 427 | 61,278 |

Ordinary filtering barely helps with full diffs. Git -U0 keeps all the changed lines for less text when surrounding lines are unnecessary. With a fixed ceiling, the 106 patches initially above 400 tokens account for the difference between 144 and 236 of 275 targets in the two ExactFold -U3 runs. A cap can still hide an entire file.

As an extra check on a fourth history, Axios v1.7.9 had 68 comparable patches with 108 targets. With -U3, exactfold -b 400 changed from 74/108 and 20,298 tokens to 102/108 and 19,269 tokens. RTK kept 107/108 in 45,051 tokens without a reader cap. The Axios manifest had previously been used in a separate JSON experiment.

## Return to a section after the checkout changes

```sh
# Use the four tagged clones in the preceding examples.
.venv/bin/python benchmarks/sections.py "$new" requests ripgrep express axios
```

The same history filter gave 400 pairs. The script skipped 16 binary or large patches, 30 without targets and 34 rejected by the input guard. It checked the remaining 320 patches and **all 686 sections**. Both `get ID A:B` and the body of `get ID -s PATH` matched the input sections byte for byte. Of those sections, 373 needed a partial preview at 180 tokens. The script validated 2,374 displayed edits against the old and new coordinates, keeping the patch's original line ranges.

For the 136 multi-file patches, choose the middle file in patch order using zero-based index `len // 2`. How much text does it take to see the list and the entire selected section?

| Workflow | Modeled tokens |
|---|---:|
| Read the whole patch | 140,409 |
| `--outline` then `get ID -s PATH` | 50,740 |
| `--outline` then `get ID A:B` | 47,858 |
| `git diff --numstat` then `git diff HEAD^ HEAD -- PATH` | 41,078 |

The totals include output, any extra suffix on the initial command and the follow-up command, using short revision names. They exclude the common initial Git command. Both Git calls can be cheaper if the same two revisions are still accessible. The stored section also works for a captured working-tree diff after further edits. IDs are local to the same retained session. In 4 of the 136 cases the named ExactFold workflow cost more than simply reading everything.

## Find a pytest failure before asking for the full log

```sh
.venv/bin/python -m pip install pytest==9.2.0
.venv/bin/python benchmarks/pytest_logs.py "$old" "$new"
.venv/bin/python exactfold.py init
.venv/bin/python benchmarks/regressions.py "$old" "$new"
.venv/bin/python benchmarks/pytest_logs.py --stdlib "$old" "$new"
```

In one run on Python 3.11.16 and pytest 9.2.0, the numbers below count visible, predeclared facts across each group. Each pair is **0.3.0 → 0.4.0**. The cap applies separately to every report. A lookup or a fact outside the cap gets no credit.

| Tokens | Eight output modes (63) | Four regressions (28) | Twelve stdlib cases (72) |
|---:|---:|---:|---:|
| 80 | 20 → 40 | 12 → 17 | 29 → 37 |
| 120 | 36 → 54 | 16 → 23 | 39 → 53 |
| 160 | 43 → 63 | 18 → 24 | 41 → 57 |
| 240 | 56 → 63 | 20 → 26 | 51 → 63 |
| 400 | 59 → 63 | 24 → 28 | 63 → 70 |

- `pytest_logs.py` runs the real test runner with constructed failures, including captured output, early stopping, a fixture error and disabled summary sections. Only facts present in the original report count.
- `regressions.py` copies eight files of the Python reference implementation to an isolated directory and requires its selected tests to pass first. It introduces two off-by-one errors and a changed newline diagnostic, individually and together. The 28 facts cover test names, source locations, expected and actual strings and the number of failures. The command above initializes the Python tokenizer first.
- Both groups informed the ranking. The separate `--stdlib` group was evaluated afterwards. It exercises JSON, CSV, dates, file opening and byte conversion with short and long tracebacks, singly and together. Two details still went missing with five simultaneous failures, even at 400 tokens. Inspect the snapshot before making a fix.

These are deliberately induced faults. Versions and console width can change the formatting. All three commands check the requested budgets and byte recovery using `failures.py` and print JSON Lines with any missed fact names.

## Compare two existing snapshots

When neither version is on disk, `exactfold get @b --against @a` can compare two previously saved results. The following check uses the four pinned checkouts above. 80 first-parent transitions keep all four paths available.

```sh
.venv/bin/python benchmarks/snapshots.py "$new" ripgrep Cargo.lock --commits 80
.venv/bin/python benchmarks/snapshots.py "$new" axios package.json --commits 80
.venv/bin/python benchmarks/snapshots.py "$new" requests src/requests/models.py --commits 80
.venv/bin/python benchmarks/snapshots.py "$new" express lib/application.js --commits 80
```

| Input | Changed pairs | Read both | Compare | Compare by ID with cap 400 | Complete under cap |
|---|---:|---:|---:|---:|---:|
| ripgrep | 23 | 216,276 | 19,791 | 5,595 | 15 |
| Axios | 11 | 53,513 | 1,532 | 1,760 | 11 |
| Requests | 2 | 29,789 | 301 | 341 | 2 |
| Express | 5 | 35,899 | 1,383 | 1,490 | 5 |
| Total | 41 | 335,477 | 23,007 | 9,186 | 33 |

All columns count command text and output. Saving each pair with `save -k a` and `save -k b` adds 2,591 tokens across the 41 trials, excluded from each column. Full reads and comparisons use those short labels. Capped comparisons also exercise 16-character content IDs, which can increase command costs. All 41 complete comparisons reconstructed the newer bytes. Eight capped replies were partial and received no reconstruction credit. If both files are in Git already, use `git diff` directly. This measures a way to ask a second question about an earlier result, and gives no credit for hypothetical full reads in `exactfold stats`.

## Profile local outputs without writing a snapshot

```sh
printf '%s\n' '"one small result"' '"second\nresult\n"' | "$new" cost --replay -
"$new" cost --replay --json -b 400 approved-results.jsonl
```

Supply **one JSON string per line**, with any line endings inside the text escaped. The other accepted input is a Codex JSONL file with `response_item` records of type `custom_tool_call_output` or `function_call_output`. Only text with a recognized completed script or process envelope is measured. Incomplete, mixed media, unfamiliar and marked truncated envelopes are skipped. A plain JSON string is taken as the complete output supplied by the caller. A standalone chat message encoded as a JSON string would also be counted. Pass only material you are authorized to process locally. Nothing is selected automatically.

- The stream is processed one physical line at a time, up to 8 MiB per line including its delimiter. Each decoded output must pass the usual 4 MiB limit and input checks. Malformed lines and rejected results are counted separately. Check `inputs` before interpreting totals.
- Each result starts with no recent history. No stored command is run, no snapshot or ledger is written, and the report contains only counters and assumptions. The comparison uses the same renderer as the CLI.
- `ordinary` and `capped` charge ` | exactfold` or ` | exactfold -b N` on every measured result. `large only` charges the second suffix only for results larger than N tokens. It counts every smaller result in full and assumes a caller already knows the size.
- `net` subtracts emitted text and the modeled suffixes. The last column also charges a full retrieval plus `exactfold get ID` on 10% of changed views in expectation. `partial` counts actual previews. A lower token count alone cannot show whether a task succeeded.

### See the cost of a full read

```sh
"$new" cost --demo --sweep --html > example.html
"$new" cost --replay --sweep --html approved-results.jsonl > results.html
"$new" cost --sweep -b 600 --json server.log
```

`--sweep` compares 80, 120, 240, 400, 800, 1,600 and 3,200 tokens in one pass. A custom `-b N` adds that limit and selects it on opening. In JSON, `views` describes the selected limit and `sweep` contains all limits. For a single search, symbol, JSON pointer, patch selection or custom context size, omit `--sweep`. The demo uses eleven generated log sizes with `--sweep` and one otherwise.

Open the generated file locally. Choose English or Russian and move the readback slider from 0% to 100%. The bars include modeled command costs and full readback. The break-even rate assumes the same chance of a full read for every changed view. The report embeds the same aggregate data as `--json`. It includes no links to the source file, no remote scripts, and no line contents. Treat counts as private if they describe sensitive work. Redirect HTML to a file to keep it out of an agent transcript.

## Upgrade and rollback checks

Unpack a trusted, verified release for your architecture. Give the script a previous executable and the directory that contains the new installer.

```sh
python3 tests/upgrade.py "$old" /path/to/exactfold-0.5.1-linux-x86_64
```

This creates temporary home and runtime directories, saves a multiline UTF-8 snapshot with CRLF and no trailing newline, upgrades, checks that both versions can read each other's snapshots after rollback and verifies session separation. The test does not change the active launcher.

## Process timings and architecture checks

On a Linux x86-64 machine with both static packages extracted, replace the binary paths in the examples with the appropriate trusted executables. These two scripts use the Python standard library. The second requires a working `qemu-aarch64-static`. Supply a full path with `--qemu` if needed.

```sh
python3 benchmarks/timing.py "$old" "$new" --repeats 100
python3 benchmarks/architectures.py "$new" /path/to/arm64/exactfold
```

`timing.py` launches a new process for each trial, redirects its standard streams to `/dev/null`, checks the exit code and reports elapsed time and CPU use. It randomizes order within a pair and omits the first five calls for each case. The filesystem cache may be warm. The `unchanged` case uses an existing label and `full_get` reads that same generated log. Each binary has a private runtime directory. The measurements exclude the cost of running an LLM.

`architectures.py` checks stdout, stderr and exit status, including multibyte counts, selections, rejected inputs, an offline report and repeated commands. The wrapper runs under emulation on ARM64. The host supplies the child commands. Hardware performance needs a native machine.

To repeat the earlier three-version timing run, use the v0.4.1 checkout, set `old` to 0.3.0 and `new` to 0.4.1, then supply the 0.4.0 executable as `mid`.

```sh
mid=/path/to/exactfold-0.4.0
PYTHONPATH=benchmarks python3 - "$old" "$mid" "$new" <<'PYTIMING'
import json, sys, tempfile
from pathlib import Path
from timing import measure
with tempfile.TemporaryDirectory() as work:
    print(json.dumps(measure(sys.argv[1:], 180, Path(work)), sort_keys=True))
PYTIMING
```
