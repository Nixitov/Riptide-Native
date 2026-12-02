#!/usr/bin/env bash
set -euo pipefail
umask 077

version=v1.10.2611
archive=dxc_2026_11_26.zip
expected=c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113
url="https://github.com/microsoft/DirectXShaderCompiler/releases/download/$version/$archive"

fail() { printf 'dxil-validate: %s\n' "$*" >&2; exit 2; }

fetch=0
if [[ ${1-} == --fetch ]]; then
    fetch=1
    shift
fi
[[ $# == 1 && $1 != --* ]] || fail "Usage: dxil-validate.sh [--fetch] <blob>"
[[ -f $1 ]] || fail "Blob not found: $1"
blob=$1

cache=${RIPTIDE_DXC_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/riptide/dxc}
zip=$cache/$archive

verify() {
    local sum
    sum=$(sha256sum <"$1") || fail "Cannot hash $1"
    [[ ${sum%% *} == "$expected" ]] || fail "DXC archive SHA-256 mismatch: $archive"
}

cached=0
if [[ -f $zip ]]; then
    verify "$zip"
    cached=1
elif [[ $fetch == 0 ]]; then
    fail "DXC archive not found: $zip (use --fetch to download it)"
fi
mkdir -p -- "$cache" || fail "Cannot create cache: $cache"
stage=$(mktemp -d -- "$cache/.validate.XXXXXX") || fail "Cannot create a work directory"
trap 'rm -rf -- "$stage"' EXIT
if [[ $cached == 0 ]]; then
    curl --disable --fail --silent --show-error --location --output "$stage/$archive" "$url" ||
        fail "DXC download failed"
    verify "$stage/$archive"
    mv -f -- "$stage/$archive" "$zip" || fail "Cannot save DXC archive: $zip"
fi

# Only run files extracted from the verified archive, not cached executables.
for file in dxv.exe dxil.dll dxcompiler.dll; do
    unzip -p "$zip" "bin\\\\x64\\\\$file" >"$stage/$file" ||
        fail "Cannot extract $file from $archive"
done

# The validator can sign DXIL containers. Keep the original input unchanged.
cp -- "$blob" "$stage/input.dxil" || fail "Cannot copy blob: $blob"
export WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
input=$(winepath -w "$(realpath -- "$stage/input.dxil")") || fail "Wine cannot resolve the blob path"
printf 'DXIL validator: DXC %s (Windows x64)\n' "$version"
wine "$stage/dxv.exe" "$input"
