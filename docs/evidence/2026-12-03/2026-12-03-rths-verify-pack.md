command: cargo test -q -p riptide-verify

# Offline audit of RTHS shader pack entries

Refs #441. Run with Rust 1.98.1 on Linux. The verifier uses the same
`riptide_shader::emit::decode_host_shader` decoder as the loader. The
`riptide-verify` development dependencies and its `Cargo.lock` entry each add
one `riptide-shader` line. The loader already depends on the verifier on Windows.
No game data or GPU is necessary.

```sh
export TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-rths-target CARGO_NET_OFFLINE=true
```

## Regression tests

```sh
cargo test -q -p riptide-verify --example verify_pack reports_the_same_result_for_raw_and_wrapped_shaders
cargo test -q -p riptide-verify --example verify_pack names_the_key_when_the_wrapper_disagrees_with_the_inner_stage
```

Before the first fix, the raw entry passed but the wrapped entry failed with
`decode failed: ContainerSize: ...; ContainerMagic: Invalid DXBC layout at byte 0x0.`
Before the stage comparison, the second test failed with `assertion failed: !passed`.
Each failing test exited with status 101. Both tests passed in the final run.

## Offline gates

```console
$ cargo test -q -p riptide-verify

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 19 tests
.....i.............
test result: ok. 18 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s


running 7 tests
.......
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 7 tests
.......
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s


running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

The following four commands produced no output and exited with status 0.

```sh
cargo clippy -q -p riptide-verify --all-targets -- -D warnings
cargo clippy -q --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked -q
```

```console
$ /arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
wrote docs/evidence/INDEX.md (187 entries; 0 missing dates)
$ /arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
docs/evidence/INDEX.md is up to date
```

## CLI check

Build two synthetic packs from the checked-in vertex fixture.

```sh
smoke="$CARGO_TARGET_DIR/rths-smoke"
mkdir -p "$smoke/blobs"
python3 - "$smoke" <<'PY'
from pathlib import Path
from struct import pack
import sys

root = Path(sys.argv[1])
vs = Path('crates/riptide-dxbc/tests/fixtures/vs_6_0.dxbc').read_bytes()

def wrap(version, stage):
    return b'RTHS' + pack('<IBI', version, stage, len(vs)) + vs + bytes(28)

for name, rows in [('valid', [(0x11, vs), (0x22, wrap(1, 0))]),
                   ('invalid', [(0x33, wrap(2, 0)), (0x44, wrap(1, 2))])]:
    census = ''
    for code, blob in rows:
        digest = f'{code:02x}' * 32
        (root / 'blobs' / digest).write_bytes(blob)
        census += f'pipeline p{code:02x} graphics\nstage VS {digest} -\n'
    (root / f'{name}.census').write_text(census)
PY
for name in valid invalid; do
    "$CARGO_TARGET_DIR/debug/pack-build" --census "$smoke/$name.census" --blobs "$smoke/blobs" --out "$smoke/$name.hsh" --report "$smoke/$name.txt"
done
```

```console
$ cargo run -q -p riptide-verify --example verify_pack -- "$smoke/valid.hsh"
KEY                                                               EXPECTED  ACTUAL  HASH      RESULT
56c0128e528253cc5598e1b7a1cfe1f50c5a8310cd3163bd2f49868b3a667a76  VS        VS      ok        ok
f5bbe8776314ad2b76a85e434d791b35a8c41ef8f5bcee4c9e963cf0d3b2e67a  VS        VS      ok        ok
```

The valid pack exited with status 0.

```console
$ cargo run -q -p riptide-verify --example verify_pack -- "$smoke/invalid.hsh"
KEY                                                               EXPECTED  ACTUAL  HASH      RESULT
81d5b643724c9a8db7c1419caece7c1ab6d5e0f77a5c541aa598f0d5f7062b9d  VS        -       ok        decode failed: unsupported RTHS version 2
c28b133c3028eca3e825e789924c5c2b6eed3d75f25cd02b0daa429b0ca229ee  VS        -       ok        decode failed: RTHS stage CS does not match inner stage VS
```

The invalid pack exited with status 1 after it reported both keys.
