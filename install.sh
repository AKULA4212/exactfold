#!/usr/bin/env bash
# Install from a downloaded and verified Linux release archive.
set -euo pipefail
umask 077
version=0.7.0
fail() { printf 'exactfold: %s\n' "$*" >&2; exit 1; }
usage() {
    printf '%s\n' 'Run bash install.sh in the extracted release to install for this user.' \
        'Run bash install.sh --rollback to restore the previous entry.' \
        'The installer never edits shell or agent configuration.'
}
case "$#" in
    0) mode=install ;;
    1) case "$1" in
        --rollback) mode=rollback ;;
        --help|-h) usage; exit 0 ;;
        *) usage >&2; exit 2 ;;
    esac ;;
    *) usage >&2; exit 2 ;;
esac
[[ "$HOME" == /* && "$HOME" != / ]] || fail 'Expected an absolute home directory.'
src=$(cd -- "$(dirname -- "$0")" && pwd -P)
root=$HOME/.local/share/exactfold
bin=$HOME/.local/bin
release=$root/releases/$version
entry=$bin/exactfold
target=$release/exactfold
# The optional skill is just a reference copy here. Nothing is installed
# into an agent discovery directory or a shell startup file.
docs=(install.sh tour.sh README.md README.ru.md MCP.md BUILD.md BENCHMARKS.md THIRD_PARTY.txt
    benchmarks/README.md skills/exactfold/SKILL.md skills/exactfold/agents/openai.yaml
    RUST-COPYRIGHT.html)
command -v flock >/dev/null || fail 'flock from util-linux is required.'
mkdir -p -- "$root/releases" "$bin"
exec 9>>"$root/install.lock"
flock -n 9 || fail 'Another installation is in progress.'
[[ ! -L "$release" ]] || fail 'Release directory must not be a symlink.'
active() { [[ -L "$entry" && "$(readlink -- "$entry")" == "$target" ]]; }
verified() {
    local file
    for file in exactfold SHA256SUMS "${docs[@]}"; do
        [[ -f "$1/$file" && ! -L "$1/$file" ]] || return 1
    done
    # Compare against a fixed inventory. A shortened checksum file must
    # never silently exclude the executable or an optional instruction.
    [[ -x "$1/exactfold" ]] &&
        (cd -- "$1" && sha256sum -- exactfold "${docs[@]}" | cmp -s -- SHA256SUMS -)
}
previous_matches() {
    if [[ -L "$release/.previous" ]]; then
        [[ -L "$entry" && "$(readlink -- "$entry")" == "$(readlink -- "$release/.previous")" ]]
    elif [[ -f "$release/.previous" ]]; then
        [[ -f "$entry" && ! -L "$entry" ]] && cmp -s -- "$entry" "$release/.previous"
    else
        [[ -f "$release/.first" && ! -e "$entry" && ! -L "$entry" ]]
    fi
}

tmp=$(mktemp -d -- "$bin/.exactfold.XXXXXXXX")
stage=
cleanup() {
    # These directories were created privately by this invocation.
    rm -f -- "$tmp/next"
    rmdir -- "$tmp"
    if [[ -n "$stage" && -d "$stage" ]]; then
        local item
        for item in .previous .first exactfold SHA256SUMS "${docs[@]}"; do
            rm -f -- "$stage/$item"
        done
        for item in skills/exactfold/agents skills/exactfold skills benchmarks; do
            if [[ -d "$stage/$item" ]]; then rmdir -- "$stage/$item"; fi
        done
        rmdir -- "$stage"
    fi
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP

if [[ "$mode" == rollback ]]; then
    active || fail 'The active command changed. Refusing to replace it.'
    if [[ -L "$release/.previous" || -f "$release/.previous" ]]; then
        cp -pP -- "$release/.previous" "$tmp/next"
        active || fail 'The active command changed during rollback.'
        mv -Tf -- "$tmp/next" "$entry"
        printf 'Restored the previous %s\n' "$entry"
    elif [[ -f "$release/.first" ]]; then
        active || fail 'The active command changed during rollback.'
        unlink -- "$entry"
        printf 'Removed the launcher. Files retained at %s\n' "$release"
    else
        fail 'Rollback record unavailable. No launcher changes.'
    fi
    exit 0
fi

verified "$src" || fail 'Extract and verify a release archive before installing.'
[[ "$("$src/exactfold" --version)" == "$version" ]] || fail 'Unexpected executable version or platform.'
"$src/exactfold" init >/dev/null
if [[ -e "$release" ]]; then
    if ! verified "$release" || ! cmp -s -- "$src/exactfold" "$target"; then
        fail 'A different installation already occupies the release directory.'
    fi
    if active; then
        printf 'ExactFold %s is already active.\n' "$version"
        exit 0
    fi
else
    [[ ! -d "$entry" && ( -L "$entry" || -f "$entry" || ! -e "$entry" ) ]] ||
        fail 'Refusing to replace a directory or special file.'
    active && fail 'Dangling launcher points to this release.'
    stage=$(mktemp -d -- "$root/releases/.exactfold.XXXXXXXX")
    install -m755 -- "$src/exactfold" "$stage/exactfold"
    for doc in SHA256SUMS "${docs[@]}"; do
        install -Dm644 -- "$src/$doc" "$stage/$doc"
    done
    verified "$stage" || fail 'Copied release could not be verified.'
    if [[ -f "$entry" || -L "$entry" ]]; then
        cp -pP -- "$entry" "$stage/.previous"
    else
        : >"$stage/.first"
    fi
    mv -Tn -- "$stage" "$release"
    [[ ! -d "$stage" ]] || fail 'Release directory appeared during installation.'
    stage=
fi
ln -s -- "$target" "$tmp/next"
previous_matches || fail 'The launcher differs from the saved predecessor. No launcher changes.'
mv -Tf -- "$tmp/next" "$entry"
printf 'Installed ExactFold %s at %s\n' "$version" "$entry"
printf 'Rollback with bash %q --rollback\n' "$release/install.sh"
