# ExactFold

**See what changed. Keep the original one command away.**

ExactFold is a Linux CLI for people and coding agents working with noisy terminal output. It counts tokens before choosing a view, stores recoverable snapshots locally, and charges reads back to its own counter. If a shorter rendering buys little, ordinary filter mode emits the original bytes.

No model calls, shell rewriting, proxy, or background service. Python 3.10+ and a private Linux runtime directory are required.

## Try it in a minute

From a checkout, with [uv](https://docs.astral.sh/uv/):

```bash
uv tool install .
exactfold init
seq 1 800 | exactfold --baseline example
seq 1 800 | sed '400s/.*/changed/' | exactfold -k example
exactfold stats
```

The first command after setup records the input without printing the list. The next emits a unified diff, including the removed value. Each comparison advances the baseline.

```diff
@@ -398,5 +398,5 @@
 398
 399
-400
+changed
 401
 402
```

Use the **current** ID from the view header to inspect just the disputed lines. The old ID is in the diff header. IDs expire.

```bash
exactfold get ID 398:402
exactfold get ID -q changed -C 2
exactfold get ID > recovered.txt
```

Use the same session for recall. With no Codex thread ID, invocations share a local namespace. If a virtual environment is preferable, install with `python -m pip install .` inside it. The explicit `init` command downloads the public o200k_base encoding once. After setup, filtering and recall run offline.

## Choose a view

| Task | Example | What comes back |
|---|---|---|
| Inspect repetitive text | `exactfold service.log` | Smallest qualifying view or unchanged text |
| Follow a changing report | `exactfold -k build report.txt` | First view, then a diff or an explicitly marked current view |
| Save a before-state | `exactfold --baseline build report.txt` | Receipt only, no report |
| Find literal phrases | `exactfold report.txt -q failed -q timeout -C 2` | All matching lines with merged context, plus a warning about possible diagnostics elsewhere |
| Navigate Python | `exactfold --outline exactfold.py` | Qualified names and line ranges |
| Read one definition | `exactfold -s delta exactfold.py` | Source of matching definitions, including decorators |
| Avoid cross-call folding | `exactfold --independent report.txt` | Only within-input transforms |
| Review cost | `exactfold stats --all` | Aggregated text counts for this login, including restores |
| Clear the current session | `exactfold purge` | Removes this namespace's snapshots, fingerprints and counters |

Use `./stats` etc. for files named like subcommands. Line ranges are one-based and inclusive. Searches are case-insensitive, literal OR. A short Python name can match multiple definitions. An outline or selected function excludes other code and dependencies.

### A short instruction for a coding agent

> Use ExactFold for large repeated reports or Python definitions. Before a change, use `exactfold --baseline KEY FILE`, then `exactfold -k KEY FILE` in the same directory. Check omitted details with `exactfold get ID START:END`. Keep secrets out. Use original data for edits and machine parsing.

Set `set -o pipefail` in Bash when piping. Check the producer's exit status. Prefer passing a file from a successful command for important comparisons. The filter only sees its input, never a producer's exit code. Sending a partial stream to a watch key can advance its baseline. Use a distinct key per source.

## Measured examples

Run `python benchmark.py` with the dependencies installed. These are small generated fixtures, measured in **o200k_base text tokens**. Header and recovery IDs are included. Prices, model-specific tokenization, tool envelopes and subscription limits are outside the measurement.

| Fixture | Input | Emitted | If fully restored too |
|---|---:|---:|---:|
| Short status | 3 | 3 | 3 |
| Repetitive health log, one failure | 904 | 44 | 948 |
| Compact JSON array, 90 rows | 1,262 | 573 | 1,835 |
| Distinct rows with no useful pattern | 800 | 800 | 800 |
| One changed row after a baseline | 800 | 89 | 889 |
| One Python function out of 50 | 650 | 44 | 694 |
| Literal match with one neighbor each side | 800 | 60 | 860 |

The watch row measures the second call. The baseline has its own cost. The last two examples select a subset. A precise `rg`, `sed`, `jq` or `diff` command may already be cheaper. Use those directly when they answer the question. A full restore can cost more than reading once.

### Test it on your own workload

```bash
uv venv
uv pip install .
.venv/bin/exactfold init
.venv/bin/python -m unittest -q
.venv/bin/python benchmark.py
.venv/bin/python replay.py /path/to/rollout.jsonl
.venv/bin/python replay.py --independent /path/to/rollout.jsonl
```

Replay is optional. It reads only the files supplied, selects text outputs in Codex JSONL, never runs their commands, and prints aggregate counts. No transcript is part of this project. Replay treats each file as a single working directory and clears recent matches on compaction. It skips non-text parts and rejected inputs. Calls to other tools are modeled **as if** their text were routed through the filter. This is a counterfactual, not a live savings meter. The sensitivity section reports extra input for full restores of every view or views 1, 11, 21, … plus an example cost for appending ` | exactfold` to each invocation. Try `--min-tokens 500` for a large-output subset.

## What gets folded

* Ordinary mode counts the full candidate including its header. A view must save at least **36 tokens and 10%**. Explicit queries, checkpoints and watches can add overhead.
* Consecutive duplicates, common prefixes, consecutive numbered runs and uniform JSON/JSONL rows are candidates. JSON numbers keep their spelling. Ambiguous duplicate keys disable JSON conversion.
* In a Codex thread, fingerprints from up to 24 recent unabridged results in the same directory can identify matching line blocks for 15 minutes. A folded block retains boundary lines and marks the omitted range in the **current** original. A heuristic keeps common diagnostic lines visible in this transform. Use `--independent` if earlier output is no longer visible.
* Selective views and diffs are aids to navigation. They cannot establish semantic equivalence, detect every warning, or determine what the agent actually saw. Retrieve the original for precise conclusions. Output is untrusted data.

## Storage and limits

* UTF-8 input, at most 4 MiB and 100,000 lines. Binary, pathological long runs, some oversized words and common credential patterns are rejected. This is **not a secret scanner**. Never pass credentials, private keys or sensitive logs.
* The SQLite cache is under `$XDG_RUNTIME_DIR/exactfold-v1` (fallback `/run/user/UID`). The parent must be private and owned by the current user. For an isolated shell without that directory, set `export XDG_RUNTIME_DIR="$(mktemp -d)"` and keep that directory for the session.
* Snapshots are compressed, not encrypted. They expire after two hours, with cleanup on subsequent database use. At most 256 snapshots and 32 MiB of compressed snapshot payload are retained across sessions. Earlier eviction is possible. No backups or secure erasure guarantees. Do not rely on this as permanent storage.
* Namespace separation helps avoid accidental mixing. It is not access control against programs running as the same user. No hooks are installed and no prompts, account settings or chat history are changed.
* The tokenizer lives under `$XDG_CACHE_HOME/exactfold/encoding` or `~/.cache/exactfold/encoding`. Uninstall with `uv tool uninstall exactfold` if installed by uv.

Inspired by [RTK](https://github.com/rtk-ai/rtk), [Context Mode](https://github.com/mksglu/context-mode), [Headroom](https://github.com/headroomlabs-ai/headroom) and [Capsule](https://github.com/hakiyaka/capsule). This implementation uses Python's standard library and [tiktoken](https://github.com/openai/tiktoken).
