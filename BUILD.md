# Building ExactFold 0.3.0

## Everyday Linux build

Use a recent stable Rust toolchain and a C compiler for bundled SQLite. The repository pins dependency versions with `Cargo.lock`. The first build fetches Cargo dependencies. The executable never downloads a tokenizer or starts a service.

```bash
cargo build --release --locked
cargo test --release --locked
target/release/exactfold --version
printf 'Hello, world!' | target/release/exactfold --count
```

The expected outputs are `0.3.0` and `4`. The normal Cargo build uses your host target. The prebuilt Linux x86-64 release uses musl and static linking.

## What runs where

* `build.rs` obtains ordinary o200k_base token bytes from the pinned tokenizer dependency. A SHA-256 check covers the ordered length-prefixed vocabulary, 199,998 entries. The build emits a lookup table and byte pool in Cargo's output directory.
* `src/tokens.rs` implements ordinary-text token counting for this vocabulary, using Unicode categories, byte-pair merges and a bounded per-call cache. It treats special-token spellings as ordinary text. No API credentials, model requests or runtime model files are involved.
* `src/input.rs` checks size and content before storage. This check is a heuristic. Avoid passing secrets.
* `src/render.rs` chooses the shortest eligible representation. `src/diff.rs`, `src/text.rs`, `src/json.rs` and `src/repeat.rs` implement the transformations. `src/python.rs` uses the Ruff parser, never an interpreter.
* `src/budget.rs` and `src/rank.rs` implement opt-in partial previews. `src/storage.rs` uses the same SQLite tables, zlib streams, session names and content IDs as 0.2.1.
* The Python implementation is retained as a development reference. The release executable contains no Python interpreter or Python subprocess fallback.

## Linux x86-64 release build

The reference build used Rust 1.100.1, GCC 16.2.1 and x86-64 musl headers from Arch Linux's `musl` 1.2.6 package. Rust supplies its target's self-contained libraries and linker. The build did not enable CPU-specific instruction set extensions beyond the generic target. The paths in these commands assume a checkout and toolchain directories without whitespace. Adjust `MUSL_INCLUDE` to your header directory.

```bash
rustup target add x86_64-unknown-linux-musl
export MUSL_INCLUDE=/usr/lib/musl/include
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_TARGET_DIR="$PWD/target"
export SOURCE_DATE_EPOCH=1797768000
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CC_x86_64_unknown_linux_musl=gcc
export CFLAGS_x86_64_unknown_linux_musl="-nostdinc -isystem $MUSL_INCLUDE -isystem $(gcc -print-file-name=include) -march=x86-64 -mtune=generic -ffile-prefix-map=$CARGO_HOME=/cargo -ffile-prefix-map=$CARGO_TARGET_DIR=/target"
export RUSTFLAGS="--remap-path-prefix=$CARGO_HOME=/cargo --remap-path-prefix=$RUSTUP_HOME=/rustup --remap-path-prefix=$CARGO_TARGET_DIR=/target --remap-path-prefix=$PWD=/source"
cargo build --locked --release --target x86_64-unknown-linux-musl
cargo test --locked --release --target x86_64-unknown-linux-musl
sha256sum target/x86_64-unknown-linux-musl/release/exactfold
```

Two clean builds in different directories with the same toolchain produced the same executable. Its SHA-256 is `8293a7305f9ecd3ddc57129f3e36b8c182a1ee50a2ee5ab944e5f76a87a550a3`. Different compilers, system headers or build flags can change it. The release asset `SHA256SUMS` verifies the compressed archive.

## Verification and notices

`cargo fmt --all -- --check` and `cargo clippy --locked --all-targets -- -D warnings` are the formatting and lint checks. [BENCHMARKS.md](BENCHMARKS.md) covers parity with 0.2.1 and local replays.

[THIRD_PARTY.txt](THIRD_PARTY.txt) includes third-party notices for the dependency set, the embedded vocabulary and musl. The release archive also includes the Rust distribution's `COPYRIGHT-library.html` as `RUST-COPYRIGHT.html`. The archive's executable is the only file needed at runtime.
