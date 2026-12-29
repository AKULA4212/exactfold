# ExactFold

**Give a coding agent the change, the failure or the function it needs. Keep the original one command away.**

[Install](#install) · [Try it](#try-it) · [Offline tour](#verify-the-cli-in-a-minute) · [Measurements](BENCHMARKS.md) · [MCP](MCP.md) · [Русский](README.ru.md)

ExactFold is a local Rust CLI for Linux x86-64 and ARM64. It counts text tokens, folds repeated output, compares snapshots and lets you put a hard limit on a preview. The static binary includes the tokenizer and parsers. It needs no API key, Python runtime or background service.

**Start with the clue you have.** When you know both endpoints, read the range directly. If you have only a line number, a failing test or an incomplete reply, try one of these.

| Starting point | Command |
|---|---|
| A compiler points to line 58 | `exactfold --at 58 src/runner.rs` |
| Three locations in one file | `exactfold --at 58,61,72 src/runner.rs` |
| Dependency names and versions | `exactfold --each /packages -p /name -p /version metadata.json` |
| A check might print thousands of lines | `exactfold run --issues -C 0 -b 400 -- cargo check` |
| A numbered log preview from `exactfold -b 400 build.log` | `exactfold get ID --after-preview 400` |
| A stream of nested records | `rg --json 'timeout' src \| exactfold` |

Replace `ID` with the printed snapshot ID. A diagnostic preview needs the same `--issues` and `-C` settings when you follow up. [How to read the rest](#read-the-rest-of-a-preview).

## Try it

One line changed in an 800-line report. A full second read costs **1,600 tokens**. Here the second command returns **63**, including both recovery IDs.

```bash
seq 1 800 | exactfold --baseline example
seq 1 800 | sed '400s/.*/changed/' | exactfold -k example
```

```diff
[diff · exactfold get 1a96b8c712c0a9ba]
--- 436ae9782c812a87
+++ current
@@ -398,5 +398,5 @@
 398
 399
-400
+changed
 401
 402
```

The first command saves the baseline and prints a short receipt. Its tokens are separate from the 63 above. The example uses generated data. Try `exactfold get @example 398:402` for the changed line and its neighbors or `exactfold get 436ae9782c812a87 400:400` for the old line. Plain `get ID` returns the exact bytes while the snapshot is retained.

**Measure before adopting.** Download the [interactive offline demo](https://github.com/AKULA4212/exactfold/releases/download/v0.7.0/exactfold-0.7.0-demo.html) and open it locally, or run these after installation.

```bash
exactfold cost --demo
exactfold cost --demo --sweep --html > costs.html
```

Choose a cap in the report, then move the slider to see how often you can reopen originals before savings disappear. The demo uses 11 generated logs with `--sweep`, one without it. Try `exactfold cost --sweep -b 600 server.log` for one local file. A short input often costs more to pipe than to read directly. For your own data, try `exactfold cost -q timeout server.log`. You can also [measure a JSONL file](benchmarks/README.md#profile-local-outputs-without-writing-a-snapshot) with `cost --replay`.

## Install

Download a [0.7.0 release archive and checksums](https://github.com/AKULA4212/exactfold/releases/tag/v0.7.0). The following Bash commands select your Linux architecture, check the downloaded archive against the published SHA-256 list and run the [user installer](install.sh). Requires curl, GNU coreutils, tar, gzip and `flock`.

```bash
(
  set -eu
  case "$(uname -m)" in
    x86_64|aarch64) arch=$(uname -m) ;;
    *) echo "Use a source build on this architecture." >&2; exit 1 ;;
  esac
  cd "$(mktemp -d)"
  base=https://github.com/AKULA4212/exactfold/releases/download/v0.7.0
  name=exactfold-0.7.0-linux-$arch
  curl -fsSLO "$base/$name.tar.gz"
  curl -fsSLO "$base/SHA256SUMS"
  sha256sum --check --strict --ignore-missing SHA256SUMS
  tar -xzf "$name.tar.gz"
  bash "$name/install.sh"
  "$HOME/.local/bin/exactfold" doctor
)
```

Put `~/.local/bin` on your `PATH` if needed. The installer places the files under `~/.local/share/exactfold/releases/0.7.0`, saves the previous launcher and switches `~/.local/bin/exactfold`. It leaves shell and agent configuration untouched. To restore the previous command, run

```bash
bash "$HOME/.local/share/exactfold/releases/0.7.0/install.sh" --rollback
```

On a first install, rollback removes only the launcher. Versioned files remain. The executable also runs directly from the extracted archive.

To build **from source**, use `cargo build --release --locked` with current stable Rust and a C compiler, then run `target/release/exactfold doctor`. See [build instructions](BUILD.md) and [third-party notices](THIRD_PARTY.txt). `pip` and `uv tool install .` select the older Python 0.2.1 reference kept for tests.

## Verify the CLI in a minute

The archive includes [tour.sh](tour.sh). After installation run

```bash
bash "$HOME/.local/share/exactfold/releases/0.7.0/tour.sh"
```

To test the extracted binary without installing it, use `bash tour.sh ./exactfold` in the extracted directory. The tour needs Bash 4.4+, GNU coreutils, grep, sed and cmp. It works offline in a private temporary directory and creates its own examples. It leaves the active snapshot history alone.

| Example | Direct | With ExactFold | What the tour checks |
|---|---:|---:|---|
| Two versions of an 800-line sequence | 3,205 | 126 | Both originals and the new line |
| A failed check among 449 successes | 4,958 | 192 | Exit 17, one launch, the error at line 237 and a read of lines 224–225 and 248 |
| A small Git patch | 89 | 71 | All four edit rows and their positions |
| The definition containing line 99 | 1,083 | 53 | The function against its original source lines |
| A long line after the same preview | 1,722 | 1,379 | Full reread versus the missing suffix, including the first reply |
| Two hits in one function | 123 | 63 | Two separate `--at` reads vs one on the same snapshot |
| Two fields for each of 12 builds | 237 | 85 | Every ID and status in the original order |
| A two-letter reply | **4** | 7 | Unchanged output and the extra command cost |

These generated examples include modeled command text and the replies. Extra verification reads are excluded. The failed check uses a partial preview. For real patch histories and mixed outputs see [measurements](BENCHMARKS.md).

## Everyday workflows

### Run tests once

```bash
exactfold run -b 400 -- cargo test
exactfold run --delta -b 400 -- git status --short
```

`run` launches the specified command once, combines stdout and stderr, and propagates the child status. It adds no shell. Choose noninteractive programs and give them only arguments you intend to run. A failed command bypasses `-q` and leaves the previous successful baseline in place. The budget and input checks still apply. A command can have side effects even if its output cannot be saved. Look up the ID before considering another run.

`--delta` keys a successful result by the working directory and exact argument list, within the session. Changes to environment variables or stdin do not select another key. Use `-k NAME` for distinct inputs. For a pipeline such as `git diff --no-color | exactfold -b 500`, check the producer's exit status separately. A pipe alone cannot tell ExactFold whether the producer failed.

### Find a failure and follow up on several lines

```bash
exactfold run --issues -b 400 -- cargo test
exactfold get last 5,22:28,55
```

The second command is an example follow-up. Substitute line numbers from your log. Use the printed ID instead of `last` if other commands may run in between.

`--issues` looks for diagnostics, file locations, expected and actual values, and test summaries. Excerpt headers show how many lines remain. `-C 2` asks for two neighboring lines. With a tight cap the filter may first reduce context, then fall back to a partial `preview`. Without a cap, `run` returns the complete accepted log for an unrecognized failure. The selector can miss a clue. Check the exit status and read the original before drawing conclusions.

For existing logs use `exactfold --issues -b 400 build.log` or `exactfold pack --issues -b 600 build.log tests.log` for one shared cap. Compare token costs without saving a snapshot with `exactfold cost --issues build.log`.

`exactfold -L 5,22:28,55 build.log` selects lines from a file. Lists take up to 64 one-based, inclusive ranges. They are sorted, labeled and merged where overlapping or adjacent. The entire list fails if any line is missing or the result exceeds the cap. A single `exactfold get ID 5` returns the raw line without a label.

For short reports try `exactfold run --issues -C 0 -- cargo check`. The filter can show `L31=L8` for an identical line already printed nearby in this answer. Suggested edits, locations and secondary messages can be omitted from a partial response. [See the trade-off on compiler output](BENCHMARKS.md#rust-compiler-reports).

### Read the rest of a preview

After `exactfold -b 400 build.log`, look for a header such as `[preview 12/80 …]` and numbered rows. If you still need the rest, keep that reply and use its ID.

```bash
exactfold get ID --after-preview 400
```

- `[rest …]` supplies the remaining rows. `[L8:14]` introduces seven literal lines. A new `8|` replaces row 8. `8+|` replaces its final ellipsis with the missing suffix. `[full]` means the following text is the whole input.
- For `exactfold run --issues -C 0 -b 400 -- cargo check` use `exactfold get ID --issues -C 0 --after-preview 400`. This requests remaining **recognized diagnostics**. Ordinary log lines may still be missing. A second `-b N` permits another partial reply.
- Use the explicit ID, original budget and original `-C`. ExactFold records up to eight preview settings per snapshot. If the receipt has expired, the format changed, the response was structured, or you no longer have the first reply, use `exactfold get ID` while the original is retained. A snapshot ID alone does not tell the program what you read.
- If you already need every byte, read the original once. For a known range, ask for that range. The extra command and labels can outweigh a small saving.

### Read the definition at a line

```bash
exactfold --at 58 src/runner.rs
exactfold get ID --at 58:4 -b 400
```

The first command in this checkout finds `command_key`. The optional column counts Unicode scalar values, starting at 1 like the line. Use a column when two definitions share a line. `--at` selects the innermost supported definition or Markdown section. Outside a definition you may get a single line marked `line only`. For a Git patch, choose the path with `-s` instead.

If a selected preview says `rest 18:37`, read `exactfold get ID 18:37` to complete that selection. After a clipped fragment you can repeat `--at` without the cap. Paths and IDs refer to the captured file, so check the working tree before changing it.

### Read several locations together

A test failure can point into the same function more than once. Give the CLI up to 64 comma-separated locations in a single file.

```bash
exactfold --at 58,61,72 src/runner.rs
exactfold get ID --at 58,61,72 -b 400
exactfold cost --at 58,61,72 src/runner.rs
```

This example returns `command_key` once and `read_output` once. The result follows file order. Overlapping spans share their common bytes. For two declarations on a line use columns, for example `--at 3:8,3:45`. An invalid or ambiguous position rejects the batch. A location outside a definition can return just its source line.

With a cap, a batch keeps the requested rows before adding context. Each block has a line range, or individual lines use `N|`. For a `rest` hint pass the printed list to `exactfold get ID LIST`. If every target cannot fit, split the list or raise the cap. A single location still supports clipping a long line.

### Select fields across a JSON array

```bash
exactfold -p /name -p /version package.json
exactfold --each /builds -p /id -p /ok -b 400 report.json
exactfold get ID --each /builds -p /id -p /ok --skip-rows 12 -b 400
```

A single `-p` (`--pointer`) selects a value. Repeat it for a JSON object keyed by the requested JSON Pointers. With `--each`, paths are relative to each element. Use `--each ''` for a root array. For example, two builds can produce the following table.

```json
{"columns":["/id","/ok"],"rows":[[101,true],[102,false]]}
```

The array order and spelling of numbers are preserved. Use up to 64 distinct paths without parent/child overlap. A missing field, including one on another page, fails the whole selection. An explicit JSON `null` is a value. Escape `/` as `~1` and `~` as `~0` in keys. Use the same flags and the exact offset after `--skip-rows` in a preview header to request the next page. The example uses 12. Pages contain only complete rows. Increase the cap if one row or a multi-field object cannot fit.

Use `exactfold get ID` for the unmodified document. For just the JSON table without a header, use `get ID --each …` without a budget. A full table still omits all unselected fields.

### Read search hits or a JSON stream

If you control the search and only need matching lines, try `rg --heading --line-number 'timeout' src` first. For existing `path:line:match` output, a `locations` header means a bare line number repeats the most recent path. ExactFold refreshes the path before a long run becomes hard to follow.

A `JSONL templates` view shares record shapes. Replace each unquoted `?` from left to right with the next value from that row’s array. This preserves the order of records and the spelling of numbers. Use `get ID` for machine input.

Ordinary reads in 0.7.0 also consider these three formats. The size check includes the header and legend.

- `hits` gives a whole repeated match a label such as `@A`. Expand the JSON-quoted values, then restore the last path before any bare line number.
- `directories` uses `=/` for the last explicit directory. This is display notation only.
- `repeat+aliases` combines line references and a phrase dictionary. Expand the legend symbols first, then read the line references. A recent-output reference is useful only while that output is in context. Use `--independent` for a fresh read.

### Navigate a source tree or a patch

```bash
exactfold pack --outline -b 900 src/main.rs src/runner.rs README.md
exactfold -s command_key src/runner.rs
exactfold pack --delta -b 800 src/main.rs src/runner.rs
```

`pack` shares one budget across up to 16 explicitly named inputs. Repeat `pack --delta` after editing to see the changes. Delta mode accepts only distinct named files. If the budget cannot cover every input, the command fails without advancing the baselines. When all are unchanged, IDs follow the original input order.

`--outline` and `-s NAME` support Python, Rust, JavaScript/JSX, TypeScript/TSX, Go, Bash, Lua, C, C++, Java, Markdown headings and Git patch paths. Use `--lang` for an ambiguous file or stdin. `--related` adds possible same-file references. Static matches can be ambiguous or incomplete.

```bash
git diff --no-color | exactfold --outline
exactfold get last -s src/main.rs
```

Use these commands with an actual change to that path. The path selects a section of the **saved patch**. In the preview, `L12:34` addresses patch lines for `get ID 12:34`. The prefixes `-8|` and `+9|` identify lines in the old and new **files**. If the path is already known, `git diff -- src/main.rs` can be cheaper.

### See every changed line

```bash
git diff --no-color | exactfold --changes
exactfold get last --changes
```

Run the first command on a nonempty text patch. The second reopens that view from the saved patch without touching the checkout. Use `get ID` with the printed ID to see the full patch. Keep that ID if other commands might change `last`.

`--changes` keeps every added and removed row of a supported patch, including blank edits and missing-newline markers. `@@ -16 +18` gives the first old and new line numbers of a block. A one-sided block shows only its own coordinate. Unchanged context, hunk headings and index hashes are omitted. Use this view for review only. A binary or unrecognized patch fails explicitly. Adding `-b N` permits a partial `[preview …]`.

Across ten projects, this kept **38,624 of 38,624 changed rows** in 868 eligible patches. With the pipe suffix it used **27.1% fewer tokens** than Git with three context lines and 12.4% fewer than Git with zero. We excluded 132 of the 1,000 comparisons. On 33 patches `git diff -U0` was as cheap or cheaper. [Check each project and the exclusions](benchmarks/README.md#check-ten-projects).

### Ask a follow-up without rerunning anything

| Goal | Example |
|---|---|
| Save an input and give it a name | `exactfold save -k before report.log` |
| Keep a fixed baseline for a new file | `exactfold --against @before updated.log` |
| Compare two saved versions | `exactfold get @after --against @before` |
| List IDs without printing contents | `exactfold recent --limit 6` |
| Search retained results in this session | `exactfold find "connection refused" -b 250` |
| Read exact lines or part of one long line | `exactfold get ID 20:32` or `exactfold get ID 8:8 --chars 51:110` |
| Select literal matches and neighbors | `exactfold get ID -q failed -q timeout -C 1` |
| Select a JSON value | `exactfold get ID --pointer /events/42/status` |
| Return to a definition | `exactfold get ID -s Client.send --related` |
| Count without storing | `exactfold --count FILE` |
| Check the session ledger | `exactfold stats --json` |

Replace `ID` with the printed ID and use names you saved earlier for `@before` and `@after`. `last` means the most recently retained snapshot. A short unchanged raw result may create no snapshot, and concurrent calls can change `last`. Prefer an explicit ID for important reads. Line and Unicode character ranges start at 1 and include both endpoints. Literal queries are case-insensitive OR. JSON Pointer array indices start at 0. Duplicate object keys block structured selection.

## What counts as a saving?

The comparison below counts `o200k_base` tokens. The location and JSON rows include the read commands and responses for already saved files. The ordinary and capped rows count output only. They are separate workloads.

| Same inputs | 0.6.0 | 0.7.0 |
|---|---:|---:|
| 3,233 locations in 524 groups, separate calls vs one per group | 1,603,392 | **613,589** |
| Same tasks if previous complete definitions are always reused | 660,731 | **613,589** |
| 101 arrays, parent values vs the first two common fields | 359,755 | **176,934** |
| Ordinary output from 3,971 public inputs | 5,226,830 | **5,097,604** |
| Ordinary output from 6,212 local tool results | 4,051,187 | **4,011,097** |
| Same local results with a 400-token cap | 1,627,651 | **1,625,554** |

**Readback matters.** On the local sample, ordinary replies shrank in 582 cases and grew in 36. Which lines are eligible for reuse changes with earlier answers. Counting pipeline commands and modeling full reads of 10% of changed replies, the reduction from the original 4,307,060 tokens went from **2.33% to 2.91%**. Under a 400-token cap, using the rest when available, it went from **53.71% to 53.74%**. The second scenario allows partial answers. A higher readback rate can erase the savings.

The array workload is concentrated in two repositories. The Python checks use an independent syntax tree and compare the selected bytes. A batch that exceeds its cap can fail. The [interactive comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.7.0/exactfold-0.7.0-benchmarks.html) lets you vary reuse and readback assumptions offline. See [methods and limitations](BENCHMARKS.md) and [public checks](benchmarks/README.md). Text counts cannot predict subscription limits, prompt caching or task success.

- Ordinary views must save at least 36 tokens and 10% including their header. Candidates include runs, numeric templates, shared paths, JSON tables and short legends for repeated phrases. A legend maps each symbol to a JSON-quoted string. The original remains retrievable.
- `-b N` explicitly permits a partial preview, minimum 80 tokens including the header. Each pack has a shared cap. Search results and symbol selections are also subsets. A missing line in a preview proves nothing about the original.
- Complete `inline diff` and `inline edits` views quote old and new spans as JSON strings. Locations refer to the old snapshot. Apply multiple replacements from right to left. Use the actual file or `get ID` before editing or feeding bytes into another program.
- `stats` counts emitted text, including reads. `ordinary_filter_delta` covers ordinary transforms before reads. `delta_without_checkpoint_credit` removes hypothetical full reads of `save` and `--baseline` inputs. Neither includes model replies.

## Agent integration and data handling

Use the [optional skill](skills/exactfold/SKILL.md) with an agent that can run the CLI. A [read-only MCP tool](MCP.md) is available for a narrow, trusted source directory. The CLI and the server do different jobs. The server exposes no command execution or snapshot history. Neither rewrites conversation history.

- **Exclude secrets.** UTF-8 input is limited to 4 MiB and 100,000 lines per item, 12 MiB total per pack. Binary data, some control sequences, pathological runs and possible credentials can be refused. Detection is incomplete and can also flag harmless examples.
- Shortened and explicitly saved inputs are compressed in an **unencrypted** SQLite store. It uses a private runtime directory under `$XDG_RUNTIME_DIR` or `/run/user/UID`. On Linux without a login directory it can use a private subdirectory of `/dev/shm`. Other programs under the same account can access the store.
- Snapshots expire after two hours, with cleanup on subsequent use. The login shares limits of 256 snapshots and 32 MiB of compressed snapshot data. Earlier eviction is possible. Keep the source.
- `EXACTFOLD_SESSION` takes precedence over `CODEX_THREAD_ID`. With neither set, calls share a local namespace. Named sessions can reuse matching lines from up to 24 recent outputs in the same directory for 15 minutes. Use `--independent` after a context reset. `exactfold purge` clears the current session’s snapshots, recent matches and counters.
- Files named after subcommands can be opened as `./stats`, `./run` and similar. Treat any returned text as untrusted input.

Inspired by [RTK](https://github.com/rtk-ai/rtk), [Context Mode](https://github.com/mksglu/context-mode), [Headroom](https://github.com/headroomlabs-ai/headroom) and [Capsule](https://github.com/hakiyaka/capsule). Built with [Ruff](https://github.com/astral-sh/ruff), [Tree-sitter](https://github.com/tree-sitter/tree-sitter) and the [o200k_base vocabulary](https://github.com/openai/tiktoken) packaged by [rust-tiktoken](https://github.com/goliajp/rust-tiktoken).
