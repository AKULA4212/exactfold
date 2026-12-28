#!/usr/bin/env bash
# Package trusted static builds and run the native one to generate a demo.
set -euo pipefail
export LC_ALL=C
unset TAR_OPTIONS GZIP
umask 022
if [[ $# != 4 ]]; then
    echo 'Usage: bash dist.sh X86_64_BIN ARM64_BIN RUST_COPYRIGHT_HTML NEW_OUTPUT_DIRECTORY' >&2
    exit 2
fi
root=$(cd -- "$(dirname -- "$0")" && pwd -P)
amd=$(realpath -- "$1")
arm=$(realpath -- "$2")
notice=$(realpath -- "$3")
[[ -s $notice && -f $notice ]] || exit 1
mkdir -- "$4"
out=$(cd -- "$4" && pwd -P)
cd -- "$root"
version=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
grep -Fxq "version=$version" install.sh
for arch in x86_64 aarch64; do
    case "$arch" in
        x86_64) executable=$amd; expected='Advanced Micro Devices X86-64' ;;
        aarch64) executable=$arm; expected=AArch64 ;;
    esac
    headers=$(readelf -h -l -- "$executable")
    if [[ $headers != *Machine:*"$expected"* || $headers == *INTERP* ]]; then
        printf 'Expected a static %s executable.\n' "$arch" >&2
        exit 1
    fi
    name=exactfold-$version-linux-$arch
    dest=$out/$name
    mkdir -- "$dest"
    install -m755 -- "$executable" "$dest/exactfold"
    install -m644 -- "$notice" "$dest/RUST-COPYRIGHT.html"
    docs=(install.sh tour.sh README.md README.ru.md MCP.md BUILD.md BENCHMARKS.md THIRD_PARTY.txt
        benchmarks/README.md skills/exactfold/SKILL.md skills/exactfold/agents/openai.yaml)
    for file in "${docs[@]}"; do
        install -Dm644 -- "$file" "$dest/$file"
    done
    # The internal manifest covers every file copied by install.sh.
    (cd -- "$dest" && sha256sum -- exactfold "${docs[@]}" RUST-COPYRIGHT.html >SHA256SUMS)
    (cd -- "$out" && tar --sort=name --format=gnu --mtime=@0 --owner=0 --group=0 --numeric-owner -cf - "$name" | gzip -n -9 >"$name.tar.gz")
done
case "$(uname -m)" in
    x86_64) native=$amd ;;
    aarch64) native=$arm ;;
    *) echo 'Generate the offline demo on Linux x86-64 or aarch64.' >&2; exit 1 ;;
esac
[[ "$("$native" --version)" == "$version" ]]
"$native" cost --demo --sweep --html >"$out/exactfold-$version-demo.html"
# Only aggregate, versioned measurements go into the offline comparison.
# Never permit an embedded data file to close the inert JSON script tag.
reports=("exactfold-$version-demo.html")
data="measurements-$version.json"
if [[ -f "$data" ]]; then
    if grep -Fq '<' "$data"; then
        printf 'Unsafe character in measurement data.\n' >&2
        exit 1
    fi
    page="exactfold-$version-benchmarks.html"
    [[ $(grep -c '{{MEASUREMENTS}}' benchmarks/compare.html) == 1 ]]
    sed -e "/{{MEASUREMENTS}}/r $data" -e '/{{MEASUREMENTS}}/d' benchmarks/compare.html >"$out/$page"
    reports+=("$page")
fi
(cd -- "$out" && sha256sum exactfold-*.tar.gz "${reports[@]}" >SHA256SUMS && sha256sum --strict --check SHA256SUMS)
