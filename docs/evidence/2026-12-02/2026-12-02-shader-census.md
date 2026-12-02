# Bounded shader census (#90, claim #96)

## Run on one local module

Run this command from the checkout. Replace both paths with local paths.
Keep the input and output outside the checkout.

```sh
cargo run --offline --locked -p riptide-dxbc --bin shader-census -- \
  --max-file-bytes 536870912 --max-container-bytes 16777216 --timeout-secs 30 \
  "/path/to/your/module.dll" > "/path/to/output/module.census"
```

These options show the defaults: 512 MiB per file, 16 MiB per container,
and 30 seconds per scan. The command accepts one regular file and does not
scan directories. Keep the file unchanged during the scan. The scanner
searches in 64 KiB chunks and keeps the last three bytes for tags that
cross a chunk boundary. For each tag, it checks the declared size before
it reads the container. It checks the timeout before each chunk and
candidate. The timeout does not interrupt I/O or a parse in progress.

Check the comment lines before you use the census. `skip-file-cap` means no
scan took place. `timeout` means the census can be incomplete. Both are
successful exits. `skip-container-cap`, `skip-malformed` and `unknown-stage`
identify candidates that do not have a stage row. Malformed candidates include
the parser error and its offset relative to the candidate.

## Census format

The scanner looks for `DXBC`. `Container::parse` checks the DXIL part and its
optional XDAT prefix. The scanner gets the stage from the high 16 bits of the
little-endian `ProgramVersion` field, as specified by `GetVersionShaderType`
in Microsoft's [DXIL container header][header] and the `ShaderKind` enum
in [DXIL constants][kinds]. This field is the `program_version` value read
from the start of the DXIL part in `crates/riptide-dxbc/src/lib.rs`.

Each recognized container gives one single-stage pipeline. A scan cannot tell
which stages belong to the same pipeline. The ID is the module basename
followed by `+0x` and the hexadecimal file offset. The scanner percent-encodes
non-graphic ASCII or non-ASCII bytes, `%`, and `+` in the basename so the ID
stays one printable ASCII token. Rows are in numeric file-offset order.

The source hash is BLAKE3 over the exact declared DXBC bytes. It includes
all parts and the XDAT metadata, not just the DXIL part or bitcode. This
uses the algorithm in `crates/riptide-pack/src/cache.rs::source_hash`.
`pack-build` takes the hash from the census and finds the pretranslated
payload at `--blobs/<lowercase hash>` without an extension
(`crates/riptide-pack/src/report.rs::load_blob`). Name blobs with the hash of
their source container, not the hash of the translated payload. The scanner
does not extract or translate blobs. It emits `-` because it cannot recover
canonical pipeline flags.

[header]: https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DxilContainer/DxilContainer.h
[kinds]: https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/DXIL/DxilConstants.h

## Synthetic evidence

`cargo test -p riptide-dxbc --test shader_census -- --nocapture` prints:

```text
# skip-malformed module=shader%20module%25.dll offset=0x10 error=ContainerSize at byte 0x18
pipeline shader%20module%25.dll+0x100 graphics
stage PS 45a5aeab78b924eab99072273e9135f41655c9ae139a6975475a8c692ac4b2a1 -
# unknown-stage module=shader%20module%25.dll offset=0x800 kind=0x1234
pipeline shader%20module%25.dll+0xfffe mesh
stage MS 8ad96b4efbd34df29cbe03dbcb04dc9ba468b568dd5221481675e4a072e7bd08 -
```

The mesh container's magic crosses a chunk boundary. The test sends the
actual `shader-census` stdout through `Census::parse` and `build_pack`, the
same functions `pack-build` uses. Both translated synthetic blobs are hits.
The limit test checks named file and container skips, a timeout at zero
seconds, acceptance at the exact byte limit, and directory rejection.

- RED: Both `shader_census` tests failed against the no-op binary because
  stdout was empty.
- GREEN: `cargo test -p riptide-dxbc` passed nine integration tests.
- `cargo clippy -p riptide-dxbc --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --target x86_64-pc-windows-gnu --all-targets -- -D warnings` passed.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.

All checks used Rust 1.98.1 and offline Cargo. No title files were scanned.
