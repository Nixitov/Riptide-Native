# DXIL 3.7 writer (#91, #77) — 2026-12-02

## Port and public interface

- Ported the 1,279-line baseline from the reference translator, commit
  `dc155d2fb9f0789ebd49245ed1979bf921153ce9`: `emit/bitcode.rs:1-551`
  (IR, builder and liveness), `:552-898` (`write`), `:900-963` (block
  codes and helpers), `:965-1044` (bit writer) and `:1046-1279` (tests).
  The port omits the census hooks, optimizer, and front end. The new crate
  uses only `std` at runtime and forbids unsafe code.
- The 1,632-line revision at `60d9b5c7f650dac84c008c530e5ac4e1bf6eecf5`
  adds a net 353 lines to the baseline: 130 lowering-test helpers
  (`emit/bitcode.rs:329-458`), 11 net lines for nested-array GEP construction
  (`:591-613`), 74 lines for an atomic-subtraction rewrite (`:636-709`),
  66 lowering-test inspection lines (`:767-832`), and 72 lines to test the
  atomic rewrite (`:1519-1590`). The baseline writer does not need these.
- Build a `Module` with its typed builder, then call `Module::write(target)`.
  `Target::host()` preserves the reference `dxil-ms-dx` triple and data layout
  (`emit/bitcode.rs:609-615`). For `dxil-ms-xb2`, pass the input module's
  strings with `Target::new(&triple, &data_layout)`. The reader's
  `e-m:e-p:32:32` is only a synthetic fixture
  (`crates/riptide-dxil/src/bitcode.rs:564-578`), not a console default.
- `Module::insert_value(block, aggregate, value, indices)` returns a value of
  the aggregate type. Record 27 stores the relative aggregate and inserted
  value IDs, then the literal index path, with no separate index count.
  LLVM 3.7.1 defines the code in
  [`LLVMBitCodes.h:325`](https://github.com/llvm/llvm-project/blob/llvmorg-3.7.1/llvm/include/llvm/Bitcode/LLVMBitCodes.h#L325)
  and the operand order in
  [`BitcodeWriter.cpp:1646-1665,1732-1738`](https://github.com/llvm/llvm-project/blob/llvmorg-3.7.1/llvm/lib/Bitcode/Writer/BitcodeWriter.cpp#L1732-L1738).
  Both operands precede the instruction in this writer, so they need no
  explicit type IDs.

## Bitstream and reader result

The regression checks `42 43 C0 DE 21 0C` (`BC C0 DE 21 0C`). Only the
first four bytes are magic. The reference translator writes those four
bytes, then enters `MODULE_BLOCK` (`emit/bitcode.rs:552-556,1014-1021`).
`ENTER_SUBBLOCK=1` in two bits, module ID 8 in VBR8, and width 3 in VBR4
give the first header word `1 | (8 << 2) | (3 << 10)` = `0x00000C21`.
The bytes `21 0C` are not a separate version record. The module itself
starts with `VERSION` = 1 for relative value IDs.

Upstream commit `71ecb60` fixed the reader so it resumes the parent at
the child's word-aligned end. The following 28-byte synthetic stream
checks the fix with an empty child and a triple record after it:

```text
42 43 c0 de 21 0c 00 00 04 00 00 00 51 18 00 00
01 00 00 00 00 00 00 00 13 02 7c 00
```

With those bytes in `nested-padding.bc`, the unmodified reader now prints
`triple="x"` and `module_block=8 records=1 children=1` with
`RIPTIDE_DXIL_TRACE=1 cargo run --quiet -p riptide-dxil --example read -- nested-padding.bc`
and resumes reading the parent at bit 192 after the child's `END_BLOCK`.

The integration tests pass the full writer output directly to the
unmodified reader. They check the module and its child blocks, the triple
and data layout for both targets, and the two `insertvalue` records in the
function block, including the nested index path and both live phi operands.

## Checks

- RED: `cargo test -p riptide-dxil-writer --test round_trip` failed on the
  missing bitcode prefix before the port. The reference tests failed to
  compile before the builder and writer were present. After the port,
  the direct reader check exposed the nested-block issue above.
- RED: `cargo test -p riptide-dxil-writer --test round_trip insertvalue`
  failed to compile because `insert_value` was missing.
- GREEN: `cargo test -p riptide-dxil-writer` passed all 8 tests; 1
  benchmark stayed ignored. Both reference host byte-count and hash
  pairs still match.
- `cargo clippy -p riptide-dxil-writer --all-targets -- -D warnings`,
  `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`,
  `cargo fmt --all -- --check`, and `cargo build --locked` passed.
- All three Linux CI commands passed locally:
  `cargo check --workspace --locked`,
  `cargo test --locked --workspace --exclude riptide-loader`, and
  `cargo clippy --locked --workspace --exclude riptide-loader --all-targets -- -D warnings`.
  The root workspace includes `crates/*`. The reader is a path dev-dependency;
  no CI change is needed.
- As a separate smoke check, `llvm-dis` 23.1.5 disassembled both inserts
  in the synthetic xb2 module and `opt -passes=verify -disable-output`
  passed with a warning that it had no xb2 target machine. That stock
  LLVM rejects the unchanged host layout with `i8 must be 8-bit aligned`.
  No DXIL host validation, converter integration, or title data was used.
