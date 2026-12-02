#!/usr/bin/env bash
# Exercise the archive gate without networking, Wine, or DXC.
set -euo pipefail

validator=$(dirname -- "${BASH_SOURCE[0]}")/dxil-validate.sh
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
export RIPTIDE_DXC_DIR="$stage/cache" UNEXPECTED_CALL="$stage/unexpected"
mkdir -p -- "$stage/bin" "$RIPTIDE_DXC_DIR"
for command in curl unzip winepath wine; do
    printf '#!/bin/sh\nprintf "%%s\\n" "$0" >>"$UNEXPECTED_CALL"\nexit 99\n' >"$stage/bin/$command"
    chmod +x "$stage/bin/$command"
done
export PATH="$stage/bin:$PATH"
blob="$stage/control input.bc"
touch -- "$blob"

expect_error() {
    local expected=$1 code=0
    shift
    bash "$validator" "$@" >"$stage/output" 2>&1 || code=$?
    if [[ $code != 2 ]] || ! grep -F -- "$expected" "$stage/output"; then
        cat -- "$stage/output"
        printf 'Expected exit 2 and %s, got exit %s\n' "$expected" "$code" >&2
        exit 1
    fi
    if [[ -e $UNEXPECTED_CALL ]]; then
        cat -- "$UNEXPECTED_CALL" >&2
        exit 1
    fi
}

expect_error 'DXC archive not found:' "$blob"
printf 'not a DXC archive\n' >"$RIPTIDE_DXC_DIR/dxc_2026_11_26.zip"
expect_error 'DXC archive SHA-256 mismatch:' --fetch "$blob"
printf 'DXIL validator archive gate passed.\n'
