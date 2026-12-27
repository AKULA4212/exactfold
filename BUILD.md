# Building ExactFold 0.4.1

## Local Linux build

Use a current stable Rust toolchain, a C compiler and a linker. The first build fetches the dependencies pinned in `Cargo.lock`. At runtime the binary needs neither network access nor an external vocabulary. These commands use Cargo's default target directory.

```bash
cargo build --locked --release
cargo test --locked --release
target/release/exactfold --version
printf 'Hello, world!' | target/release/exactfold --count
target/release/exactfold doctor
```

The first two CLI outputs are `0.4.1` and `4`. The diagnostic checks the snapshot store in a private runtime directory. The regular build uses the host C library.

To omit Tree-sitter and the extra language grammars, add `--no-default-features` to both Cargo commands. Python definitions, Markdown headings, Git patches, JSON, snapshots, comparisons and reports remain available. The released builds include the grammars.

## Inside the executable

- `build.rs` checks the pinned `o200k_base` vocabulary and creates a read-only lookup table. `src/tokens.rs` implements the text scanner and byte-pair merges. Special token spellings are ordinary text.
- `src/input.rs` screens text before storing it. A build-time Aho–Corasick table checks for required markers. The runtime keeps the Unicode checks and uses a fast path for short ASCII lines. The checks are heuristic. Keep sensitive data out.
- `src/render.rs` compares the eligible representations including their headers. `src/budget.rs` limits partial previews. `src/rank.rs` and `src/evidence.rs` choose original lines. `src/patch.rs` keeps patch and file coordinates separate.
- Python uses the Ruff parser, Markdown uses pulldown-cmark and the optional grammars use Tree-sitter. Source navigation never executes project code.
- `src/storage.rs` uses bundled SQLite and compressed snapshots. `src/runner.rs` runs one explicit child command. `src/replay.rs` computes independent totals without using a snapshot database.
- `src/report.html` is compiled into the binary. The generated page embeds only the aggregate JSON produced by `cost`. Editing the HTML template requires rebuilding the executable.
- The [MCP reader](MCP.md) uses Linux `openat2` and procfs to limit reads to one chosen root. It does not expose the runner.

## Static release builds

The reference host was x86-64 Linux. Both targets use the standard libraries and linker provided by Rust 1.100.1. The x86-64 build used GCC 16.2.1 with musl headers. The ARM64 build used Clang 23.1.4, LLVM ar and the Linux headers shipped with Zig 0.17.1. The paths in these commands assume directories without whitespace. Adjust the two include paths for your machine.

```bash
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl
export MUSL_INCLUDE=/usr/lib/musl/include
export ZHEAD=/usr/lib/zig/libc/include
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_TARGET_DIR="$PWD/target"
export CARGO_INCREMENTAL=0
export CARGO_BUILD_JOBS=2
export SOURCE_DATE_EPOCH=1798326000
export RUSTFLAGS="--remap-path-prefix=$CARGO_HOME=/cargo --remap-path-prefix=$RUSTUP_HOME=/rustup --remap-path-prefix=$CARGO_TARGET_DIR=/target --remap-path-prefix=$PWD=/source"
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CC_x86_64_unknown_linux_musl=gcc
export CFLAGS_x86_64_unknown_linux_musl="-nostdinc -isystem $MUSL_INCLUDE -isystem $(gcc -print-file-name=include) -march=x86-64 -mtune=generic -ffile-prefix-map=$CARGO_HOME=/cargo -ffile-prefix-map=$CARGO_TARGET_DIR=/target"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CC_aarch64_unknown_linux_musl=clang
export AR_aarch64_unknown_linux_musl=llvm-ar
export CFLAGS_aarch64_unknown_linux_musl="--target=aarch64-linux-musl -nostdinc -isystem $ZHEAD/aarch64-linux-musl -isystem $ZHEAD/generic-musl -isystem $ZHEAD/aarch64-linux-any -isystem $ZHEAD/any-linux-any -isystem $(clang -print-resource-dir)/include -march=armv8-a -fno-ident -ffile-prefix-map=$CARGO_HOME=/cargo -ffile-prefix-map=$CARGO_TARGET_DIR=/target -ffile-prefix-map=$ZHEAD=/sysroot"
cargo build --locked --release --target x86_64-unknown-linux-musl
cargo build --locked --release --target aarch64-unknown-linux-musl
amd="$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/exactfold"
arm="$CARGO_TARGET_DIR/aarch64-unknown-linux-musl/release/exactfold"
sha256sum "$amd" "$arm"
```

Two builds of each executable, including one in a fresh source and target directory, produced identical bytes on the reference host. Different compiler versions, headers and flags can change the result. These hashes are for the uncompressed executables. Use the separate release `SHA256SUMS` to check downloads.

| Target | Executable SHA-256 |
|---|---|
| x86_64 | `7fa7e20f777352da30d0839413deaf92fe964747019a87dee535716f1cafe034` |
| aarch64 | `46663832d514f2c5777047eea8f66e24c32261041e8d2b9217bacc431702bd5c` |

## Checks and packaging

```bash
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --release --locked --target x86_64-unknown-linux-musl
cargo test --locked --no-default-features
python3 benchmarks/architectures.py "$amd" "$arm" --qemu /path/to/qemu-aarch64-static
```

For the optional ARM library checks on an x86-64 host, set `CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_RUNNER` to the absolute path of `qemu-aarch64-static`. Run `cargo test --release --locked --target aarch64-unknown-linux-musl --lib --test evidence --test core --test aliases --test compact`. See [measurements](BENCHMARKS.md) for what the checks cover.

```bash
bash dist.sh "$amd" "$arm" /path/to/RUST-COPYRIGHT.html dist-0.4.1
python3 tests/release.py dist-0.4.1/exactfold-0.4.1-linux-x86_64.tar.gz
```

Use verified local builds. `dist.sh` checks the target headers with `readelf` and runs the native executable to generate the interactive demo. Supply the Rust standard-library copyright notices for the same toolchain as the third argument and a **new** output directory. The released copy appears as `RUST-COPYRIGHT.html`. [THIRD_PARTY.txt](THIRD_PARTY.txt) covers the other bundled notices.

The packaging script uses Bash, GNU coreutils, GNU tar and gzip. Archive metadata is normalized. The installer uses `flock` from util-linux. The native installer checks need Python with the `tarfile` data extraction filter. They use isolated homes, intentionally damage test copies, and exercise reinstall and rollback without changing the real launcher.
