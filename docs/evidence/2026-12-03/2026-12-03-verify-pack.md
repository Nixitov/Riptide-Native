# Offline audit of pack hashes and DXIL stages

Refs #394. Run on 2026-12-03 with Rust 1.98.1. The packs use only the vertex
and compute DXBC test fixtures from `crates/riptide-dxbc/tests/fixtures` and
a short non-DXBC byte string. No GPU is needed.

```sh
cargo run -q -p riptide-verify --example verify_pack -- "$CARGO_TARGET_DIR/sample/sample.hsh"
```

Build the sample with `riptide-pack`'s `pack-build` binary. Use a vertex blob
for `VS` (source hash `11` repeated 32 times), the same vertex blob for `CS`
(`22` repeated 32 times), a compute blob for `CS` (`33` repeated 32 times),
and the literal `not a DXBC container` for `PS` (`44` repeated 32 times).
Use `-` for the flags in the census. After building the pack, flip the first
byte of the compute blob without changing the directory or its hashes.

```text
KEY                                                               EXPECTED  ACTUAL  HASH      RESULT
56c0128e528253cc5598e1b7a1cfe1f50c5a8310cd3163bd2f49868b3a667a76  VS        VS      ok        ok
9bcda752d75cb179ea22ce6c19f90c84ccd2eb21350fe82484cb9100567f4c28  CS        -       mismatch  blob hash does not match the bytes at entry 1
c7e90a8f9a6deb0279b6be8c793ce34146b3606cd1a05e0797ce671efae6fc8d  CS        VS      ok        stage mismatch
e29e271b635a413f1275ed92623acb71dcc20bba2189f12d359de601f6fcb879  PS        -       ok        decode failed: ContainerMagic: Invalid DXBC layout at byte 0x0.
```

The command exited with status 1 after all four rows. The same command on a
pack with only the correctly labelled vertex blob printed the header and the
matching `VS` row and exited with status 0.

`cargo test -q -p riptide-verify --example verify_pack` initially failed
because there was no table. It failed again after the table was added because
the correctly hashed stage mismatch did not fail the audit. The final run
passed all four example tests, including continuation after a hash failure
and a named decode diagnostic.
