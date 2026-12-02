command: cargo test -p riptide-texture --test swizzle_roundtrip
date: 2026-12-02
result: 448 generated layouts round-trip in both copy directions; no layout bug found

# Swizzle round-trip test evidence

- Generator seed: `0x2485eedcafef00d` (fixed xorshift64).
- Grid: 448 generated descriptions (8 modes × 7 element/block pairs × 8 iterations).
- Modes: linear, 256B S/D, 4KB S/D, 64KB S/D, and 64KB R_X with RB+ 16x8.
- Element/block pairs: 1/1, 2/1, 4/1, 8/1, 16/1, 8/4, and 16/4.
- Width and height: generated within 1..=257 and 1..=129; includes 1×1,
  257×129, and irregular 3×5 and 17×31 extents.
- Mips: 1..=4. Array slices: 1..=3.
- Checks: both copy directions with nonzero deterministic bytes; each active
  element has a unique, aligned byte range inside the layout.
- Negative control: `named_permutation_property_detects_a_perturbed_offset`
  aliases the second offset to the first; `element_offsets_are_unique` detects
  the duplicate.
- Measured runtime: 7.56 seconds for the generated property test; 10.04 seconds
  for the complete `cargo test -p riptide-texture` command.
