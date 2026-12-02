# N3: report shader census scan notes

Refs #128 and #129. The report header gained one line. `coverage: complete`
means the census has no scan notes. It does not mean that all pipelines hit.
`coverage: INCOMPLETE` lists the note kinds that identify omitted scan input.
In particular, `unknown-stage` means the scanner found a container but did not
write a pipeline row for it.

A comment is a scan note only if its first whitespace-separated name after
`#` is `timeout`, `skip-file-cap`, `skip-container-cap`, `skip-malformed`, or
`unknown-stage`. Whitespace must follow `#`. Other comments, including comments
with unknown names, do not affect the report. A known name still counts if the
location is absent or invalid. The module stays percent-encoded. File-cap
notes have no offset. Each note includes any remaining detail from the census.

## Synthetic run

```sh
cargo test -p riptide-pack --test pack_build cli_reports_scanner_notes_without_changing_the_pack
```

The [fixture](../../../crates/riptide-pack/tests/fixtures/shader-census-notes.census)
uses the two pipeline rows and the note syntax from the
[scanner sample](2026-12-02-shader-census.md#synthetic-evidence).
The test runs `pack-build` with that fixture, then again without its notes.
Both declared pipelines hit. The pack bytes and the root hash are equal in
both runs. Excerpt from a run with notes:

```text
root hash: 5974721e2b730754a8df0dd220456dc25d1dd249cb2729b1463efaa06a1c62bd
pack size bytes: 220
coverage: INCOMPLETE (timeout, skip-file-cap, skip-container-cap, skip-malformed, unknown-stage)

scan notes
timeout: 1
skip-file-cap: 1
skip-container-cap: 1
skip-malformed: 2
unknown-stage: 1
  skip-malformed module=shader%20module%25.dll offset=0x10 error=ContainerSize at byte 0x18
  unknown-stage module=shader%20module%25.dll offset=0x800 kind=0x1234
  skip-container-cap module=capped.bin offset=0x40 size=512 limit=256
  skip-file-cap module=large.bin size=1024 limit=512
  timeout module=partial.bin offset=0x0
  skip-malformed module=another.bin offset=0x30 error=ContainerSize at byte 0x18
```

The run without notes had the same pack SHA-256:
`24cb5fb1c666e265433b0ccc980130ecbe6e274597a15b4560b726ed718eee6a`.

## Verification

- RED: The original report did not print the coverage status in the clean
  report snapshot or in the CLI test. The typed-note and incomplete-flag tests
  did not compile before the new fields and types were added.
- GREEN: `cargo test -p riptide-pack` passed 22 tests. The clean report snapshot
  is the legacy text plus `coverage: complete`.
- `cargo test -p riptide-dxbc --test shader_census -- --nocapture` passed both
  scanner tests and printed the lines used in the fixture.
- `cargo clippy -p riptide-pack --all-targets -- -D warnings` passed.
- `cargo clippy --workspace --target x86_64-pc-windows-gnu --all-targets -- -D warnings` passed.
- `cargo fmt --all -- --check` and `cargo build --locked` passed.

All checks used Rust 1.98.1 and offline Cargo. All inputs were synthetic.
