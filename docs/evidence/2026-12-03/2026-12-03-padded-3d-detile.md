date: 2026-12-03
result: The padded 3D detile integration test checks active bytes against the checked-in Mesa offsets for all four mips and verifies row and depth padding sentinels.

# Padded 3D detile against Mesa golden offsets (#485)

`crates/riptide-texture/tests/reference_volume.rs` seeds tiled bytes at the
golden offsets from the reference translator, then checks each active byte after
detiling all four mips of an SW_4KB_S volume. The linear destination uses
non-tight row and depth pitches. Its sentinel bytes verify that detile leaves
row and depth padding unchanged.

## Verification

- `cargo test --offline -p riptide-texture --test reference_volume`
- `cargo test --offline -p riptide-texture`
- `cargo clippy -q -p riptide-texture --all-targets -- -D warnings`
- `cargo fmt --all -- --check`
- `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check`
