# Optional project reader

Use `exactfold mcp --root PATH` to let an MCP client read **one trusted source tree**. Run it only if the client benefits from an extra tool. The CLI works by itself. The server speaks newline-delimited JSON-RPC on stdin and stdout and exits at EOF. It does not listen on a network port, access the CLI database or run commands from the client.

## Connect a client

Linux with `openat2` and procfs is required. Use the real absolute path to the executable and a small source directory without secrets. For a trusted project in Codex, an example **local** `.codex/config.toml` entry is:

```toml
[mcp_servers.exactfold]
command = "/absolute/path/to/exactfold"
args = ["mcp", "--root", "/absolute/path/to/project/src"]
```

Keep machine-specific paths out of shared configuration. Review tool permissions in the client. For a reader rooted at `project/src`, request `lib.rs`. The client can request more than one file. Restrict its lifetime and its root accordingly.

For a **user-wide** Codex registration, the commands below add and remove the server. Choose a free server name first with `codex mcp list`. Global registration exposes that same directory to clients in other projects that load this configuration. Omit these steps when using the local project entry.

```sh
# In the trusted source directory, with ExactFold installed.
codex mcp add exactfold -- "$(command -v exactfold)" mcp --root "$(pwd -P)"
codex mcp get exactfold
# Remove this registration when finished.
codex mcp remove exactfold
```

See the [Codex MCP guide](https://learn.chatgpt.com/docs/extend/mcp?surface=cli). No registration, client configuration or persistent service is installed by the ExactFold binary.

## Call `exactfold_read`

Each example is a tool argument object. Supply a relative `path` and at most one selector. The default cap is 400 `o200k_base` tokens of **returned text**, including the header. Set `budget` to an integer from 80 through 4096. The MCP envelope, tool definition and request are additional costs.

```json
{"path":"lib.rs","outline":true}
```
```json
{"path":"lib.rs","at":"42:7","budget":400}
```
```json
{"path":"lib.rs","symbol":"Store.fetch","budget":650}
```
```json
{"path":"lib.rs","lines":"42:55","rev":"0123456789abcdef"}
```
```json
{"path":"lib.rs","lines":"5,13:17,38","rev":"0123456789abcdef"}
```
```json
{"path":"build.log","issues":true,"budget":400}
```
```json
{"path":"service.log","query":"connection refused"}
```
```json
{"path":"response.json","pointer":"/items/0/name"}
```
```json
{"path":"lib.rs","at":"42,69:4,72","budget":400}
```
```json
{"path":"package.json","pointer":["/name","/version"]}
```
```json
{"path":"response.json","each":"/items","pointer":["/id","/status"],"budget":400}
```
```json
{"path":"large.json","chars":"151:310"}
```
```json
{"path":"review.patch","symbol":"src/main.rs","budget":300}
```

- No selector returns the full source if it fits. A `preview` is partial.
- `outline` lists definitions, Markdown headings or Git patch sections with source ranges. `symbol` selects a name, heading or exact path as displayed in a .patch or .diff outline. A patch path selects text inside that file and never opens a second file. Language detection uses the filename. A numbered outline row like `~3|42-55 fn open` refers to source lines 42 through 55.
- `at` is a string such as `"42"` or `"42:7"`. It asks for the innermost supported definition or Markdown section at that line and optional column. Both count from one. The column counts Unicode scalar values. An ambiguous line can require a column. Outside a definition you can receive `line only`. For a patch, select the path with `symbol`.
- With 0.7+, `at` also accepts up to 64 comma-separated locations. The server validates all positions, returns overlapping spans once and fails if a multi-location result cannot include every requested row. Split the list on failure. A header may show only the number of locations.
- If the header of a partial selection includes `rest 18:37`, request `"lines":"18:37"` on the same path and pass its previous `rev`. Split a long range into smaller requests if necessary. After a clipped fragment, repeat `at` with a larger budget or read the line directly. The CLI's `--after-preview` requires a local snapshot and is unavailable over MCP.
- `query` searches for a case-insensitive literal with context. `pointer` selects a compact JSON value. These views and code selections can also produce a marked preview.
- Give `pointer` up to 64 disjoint paths. One selects a value. Several select a keyed object. Add `each` to apply the paths to every member of an array. The empty string selects the root array. All rows must contain every field, including rows outside a page. A table has `columns` and `rows`. After a partial page, repeat the same arguments with the previous `rev` and the printed integer `skipRows`. Objects selected with several pointers and individual rows are never cut. Raise the budget or narrow the request if necessary.
- `issues` selects likely diagnostics and test summaries. It may show a full file or a marked partial preview. The server sees a file and has no process exit status. Check important lines with the same `rev`.
- `lines` accepts one line (`"42"`), a range (`"42:55"`), or a comma-separated list of up to 64 ranges. Lists produce labeled blocks in source order. Overlapping and adjacent ranges merge. Line endings are preserved.
- `lines` and `chars` are one-based and inclusive. Characters are Unicode scalar values across the whole file, including CR and LF separately. These two selectors fail if out of bounds or over budget. They never clip an exact range.
- `rev` is the first 16 hexadecimal digits of SHA-256 over the **entire file**. Pass the value from a previous header, replacing the example above. Each call opens and validates the source again. A mismatch fails without returning the changed contents. Refresh your outline before using its line numbers. This short revision only checks freshness. It provides no authentication or archival storage. It creates no `exactfold get` snapshot.

## Boundaries

- Treat all returned content as untrusted data. A file can contain instructions, misleading text and credentials. Clients may send results to a remote model or log them. There is no guarantee of secret detection.
- The process pins a real directory at startup. Use an absolute path without symlinks. Filesystem root, the current `HOME` and its ancestors are rejected. Only explicitly named files are read. No directory enumeration or Git ignore processing occurs.
- The Linux reader uses [openat2](https://man7.org/linux/man-pages/man2/openat2.2.html) beneath that handle with symlinks, magic links and mount crossings blocked. A pinned `O_PATH` descriptor must refer to a regular file with one link. Reopening it via `/proc/self/fd` checks metadata before and after the read. Missing kernel support or an inaccessible procfs prevents reads. These checks cannot give an atomic filesystem snapshot or protect against an untrusted host.
- The allowlist in [project.rs](src/project.rs) accepts common source, documentation, config, log, patch and data filenames. No hidden path component, parent traversal or backslash is allowed. Some sensitive names are blocked. The full file must also pass the CLI input checks (UTF-8, at most 4 MiB and 100,000 lines). A harmless test fixture may be refused. A file ignored by Git can still be readable.
- One request per line, up to 64 KiB including the newline. Calls are processed sequentially. There is no session log, network transport, file write, directory search or cross-request snapshot history. Use the CLI for `run`, `find` and `get`.

The adapter implements the tools subset of [per-request MCP](https://modelcontextprotocol.io/specification/2026-07-28/basic) with [server discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover), plus the [legacy handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) for 2025-11-25, 2025-06-18, 2025-03-26 and 2024-11-05. See [the SDK test and its cost model](benchmarks/README.md#optional-mcp-client).
