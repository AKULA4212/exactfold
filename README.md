# ExactFold

**Give a coding agent the change, the failure or the function it needs. Keep the original one command away.**

[Install](#install) · [Try it](#try-it) · [Offline tour](#verify-the-cli-in-a-minute) · [Measurements](BENCHMARKS.md) · [MCP](MCP.md) · [Русский](README.ru.md)

ExactFold is a local Rust CLI for Linux x86-64 and ARM64. It counts text tokens, folds repeated output, compares snapshots and lets you put a hard limit on a preview. The static binary includes the tokenizer and parsers. It needs no API key, Python runtime or background service.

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

**Measure before adopting.** Download the [interactive offline demo](https://github.com/AKULA4212/exactfold/releases/download/v0.5.1/exactfold-0.5.1-demo.html) and open it locally, or run these after installation.

```bash
exactfold cost --demo
exactfold cost --demo --sweep --html > costs.html
```

Choose a cap in the report, then move the slider to see how often you can reopen originals before savings disappear. The demo uses 11 generated logs with `--sweep`, one without it. Try `exactfold cost --sweep -b 600 server.log` for one local file. A short input often costs more to pipe than to read directly. For your own data, try `exactfold cost -q timeout server.log`. You can also [measure a JSONL file](benchmarks/README.md#profile-local-outputs-without-writing-a-snapshot) with `cost --replay`.

## Install

Download a [0.5.1 release archive and checksums](https://github.com/AKULA4212/exactfold/releases/tag/v0.5.1). The following Bash commands select your Linux architecture, check the downloaded archive against the published SHA-256 list and run the [user installer](install.sh). Requires curl, GNU coreutils, tar, gzip and `flock`.

```bash
(
  set -eu
  case "$(uname -m)" in
    x86_64|aarch64) arch=$(uname -m) ;;
    *) echo "Use a source build on this architecture." >&2; exit 1 ;;
  esac
  cd "$(mktemp -d)"
  base=https://github.com/AKULA4212/exactfold/releases/download/v0.5.1
  name=exactfold-0.5.1-linux-$arch
  curl -fsSLO "$base/$name.tar.gz"
  curl -fsSLO "$base/SHA256SUMS"
  sha256sum --check --strict --ignore-missing SHA256SUMS
  tar -xzf "$name.tar.gz"
  bash "$name/install.sh"
  "$HOME/.local/bin/exactfold" doctor
)
```

Put `~/.local/bin` on your `PATH` if needed. The installer places the files under `~/.local/share/exactfold/releases/0.5.1`, saves the previous launcher and switches `~/.local/bin/exactfold`. It leaves shell and agent configuration untouched. To restore the previous command, run

```bash
bash "$HOME/.local/share/exactfold/releases/0.5.1/install.sh" --rollback
```

On a first install, rollback removes only the launcher. Versioned files remain. The executable also runs directly from the extracted archive.

To build **from source**, use `cargo build --release --locked` with current stable Rust and a C compiler, then run `target/release/exactfold doctor`. See [build instructions](BUILD.md) and [third-party notices](THIRD_PARTY.txt). `pip` and `uv tool install .` select the older Python 0.2.1 reference kept for tests.

## Verify the CLI in a minute

The archive includes [tour.sh](tour.sh). After installation run

```bash
bash "$HOME/.local/share/exactfold/releases/0.5.1/tour.sh"
```

To test the extracted binary without installing it, use `bash tour.sh ./exactfold` in the extracted directory. The tour needs Bash 4.4+, GNU coreutils, grep, sed and cmp. It works offline in a private temporary directory and creates its own examples. It leaves the active snapshot history alone.

| Example | Direct | With ExactFold | What the tour checks |
|---|---:|---:|---|
| Two versions of an 800-line sequence | 3,205 | 126 | Both originals and the new line |
| A failed check among 449 successes | 4,958 | 192 | Exit 17, one launch, the error at line 237 and a read of lines 224–225 and 248 |
| A small Git patch | 89 | 71 | All four edit rows and their positions |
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

For Rust compiler failures, 0.5.1 keeps secondary locations, distant `help:` messages and suggested edits when they fit. Try `exactfold run --issues -C 0 -- cargo check` for less surrounding text. A tight cap can omit suggestions. [Compare the saved compiler reports](BENCHMARKS.md#rust-compiler-reports).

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

On 6,212 local tool results, ordinary 0.5.1 returned **39,767 fewer tokens** than 0.4.1. Compared with reading everything directly, savings were **2.01%** after modeling pipeline commands and a full read of 10% of changed views. With `-b 400` the estimate rose to **52.15%**, with 2,808 partial previews. Reopening every changed view in full cost more than reading the inputs directly.

| Check on the same inputs | 0.4.1 | 0.5.1 |
|---|---:|---:|
| Ordinary tokens returned from 4,307,060 | 4,114,783 | 4,075,016 |
| Visible details across 42 failure logs at 240 tokens each | 248/260 | 260/260 |
| Same logs at 400, including command prefixes, using `--issues` in 0.5.1 | 15,102 | 11,647 |
| Several ranges per read, 710 tasks across six projects | 88,853 | 82,901 |

[Download the interactive comparison](https://github.com/AKULA4212/exactfold/releases/download/v0.5.1/exactfold-0.5.1-benchmarks.html) · [Methods and limitations](BENCHMARKS.md) · [Reproduce the public checks](benchmarks/README.md). Open the downloaded HTML locally to choose a cap, readback policy and language. These measurements count `o200k_base` text. They cannot predict subscription limits, prompt caching or how well a model will solve a task.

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
