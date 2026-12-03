# Reject malformed native pack key arguments (#442)

The parser accepts omitted key arguments as zero and accepts decimal and
`0x`/`0X` hexadecimal `u32` values. It rejects malformed, overflowing, or
extra key arguments before input is read.

## Unit tests

```sh
TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-npargs-target CARGO_NET_OFFLINE=true cargo test -q -p riptide-render
```

```text
25 passed; 0 failed
4 passed; 0 failed
14 passed; 0 failed
7 passed; 0 failed
2 passed; 0 failed
1 passed; 0 failed
13 passed; 0 failed
3 passed; 0 failed
17 passed; 0 failed
13 passed; 0 failed
```

## CLI rejection checks

```sh
/arboretum/riptide-npargs-target/debug/native_pack /does/not/exist /arboretum/no.hsh nope
```

```text
NATIVE-PACK invalid key argument
exit=2
```

```sh
/arboretum/riptide-npargs-target/debug/native_pack /does/not/exist /arboretum/no.hsh 1 2 3
```

```text
NATIVE-PACK too many key arguments
exit=2
```

Both calls use a nonexistent input. The parser rejects them before trying to
read it or create the output.

## Decimal/hex CLI attempt

The repository fixtures are host DXBC, not the native console container that
`native_pack` accepts. Both forms were parsed successfully, then rejected by
translation for the same fixture:

```text
native_pack crates/riptide-dxbc/tests/fixtures/ps_6_0.dxbc /arboretum/native-decimal.hsh 19
NATIVE-PACK translate ...: GFX10 code at 0x0: a container without a vertex, pixel, compute or mesh program is not supported
exit=1
native_pack crates/riptide-dxbc/tests/fixtures/ps_6_0.dxbc /arboretum/native-hex.hsh 0x13
NATIVE-PACK translate ...: GFX10 code at 0x0: a container without a vertex, pixel, compute or mesh program is not supported
exit=1
```

`decimal_and_hex_key_arguments_are_equal` verifies the parser returns `(19,
19)` for `19` and `0x13`. A successful CLI key comparison needs a native
container fixture, which is not present in the repository.
