# DirectStorage BCPack: offline evidence

Date: 2026-12-02. Claim #48, slice 2 of #4. Base: `a4ac595`.
No game files or production tables were used in the tests.

## Configuration

Set `RIPTIDE_BCPACK_TABLES` to the absolute path of a compatible 77,982-byte
BCPack format table file before launch. Keep the file outside the repository.
For example, in PowerShell:

```powershell
$env:RIPTIDE_BCPACK_TABLES = 'C:\local\bcpack-tables.bin'
```

The tables are not included. The loader caches the result of the first load.
If the path is missing or the file cannot be read or parsed, it prints
`MISSING-DSTORAGE bcpack tables: <reason>` once and returns `E_NOTIMPL` for
BCPack requests. Restart the process after correcting the path or file. Raw
and zlib-only requests do not need the tables.

## Request behavior

Bits 1–4 select the BC format. If bit 0 is set, zlib output must match the
intermediate size before BCPack starts. See the reference translator's
`dstorage.rs:1240-1249, 1640-1675`. The platform-independent decoder supports
BC1 and BC3–BC7. It returns BC blocks, not pixels. BC2, unknown BC formats,
and page/GPU destinations remain named `E_NOTIMPL` failures.

The queue returns `INVALID_DATA` for a misaligned destination size or a
detectably corrupt stream, including an empty or truncated stream. It copies
the decoded bytes before it publishes success. BCPack has no embedded block
count or checksum; the decoder uses the request's block count, ignores
unused trailing input, and cannot detect all corruption.

## RED and GREEN

- `cargo test -p riptide-bcpack`: RED, `0 passed; 9 failed` against the
  decoder stub. GREEN, `9 passed; 0 failed`. Tests check exact bytes for all
  six formats, malformed tables, and named decode errors.
- `cargo test -p riptide-loader --target x86_64-pc-windows-gnu --lib bcpack_requests_and_table_errors -- --nocapture`:
  RED, `0 passed; 1 failed`, first valid BC4 request returned `E_NOTIMPL`
  instead of `S_OK`. GREEN, `1 passed; 0 failed`. The test uses files with
  synthetic tables and streams through the console vtable under Wine. It
  checks raw BC4, zlib then BC4, exact bytes and completion ordering, failed
  status without a destination write, and one diagnostic per table load failure.

## Final checks

Rust 1.98.1. The Windows GNU tests ran locally with Wine and `WINEDEBUG=-all`.

- `cargo test -p riptide-loader --target x86_64-pc-windows-gnu -- --skip resource_watch::tests::a_watched_page_counts_a_direct_write --skip resource_watch::tests::a_watched_page_counts_a_read_then_a_write`:
  117 loader tests and 1 example test passed; two Wine `PAGE_GUARD` tests skipped.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`:
  passed.
- `cargo fmt --all -- --check`: passed.
- `cargo build --locked` and `cargo build --locked --target x86_64-pc-windows-gnu`:
  passed.

**UNVERIFIED:** Native Windows CI and live title requests have not run on
this branch.
