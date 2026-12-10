# FSPX root constants and the composite shaders in pack-new-11

Date: 2026-12-10. Branch: `research/483-pso-gap`.

Status: **confirmed offline** (translator and pack only; no game run).

## Why 4,403 captures were refused

`pack-new-10-merge.log` holds 6,506 failures in 30 reasons. The graph:

| n | reason |
|---:|---|
| 4,403 | `an FSPX resource of an unknown root type` |
| 660 | an image store of some channels is not supported |
| 198 | a structured buffer of unknown stride is not supported |
| 147 | the thread-group info SGPR is not supported |
| 144 | a descriptor outside the heaps is not supported |
| 141 | a descriptor's address or format read as data is not supported |
| 135 | a typed buffer store of some channels or at an offset is not supported |

The first record is `kind=2` (CBV), `root=0` (`RootType::Constants`), root slot
2, four descriptor dwords (`fff9e16722e709e4.bin`). [`fspx_program`] matched
`Table`, `Descriptor` and `ImmediateSampler` but not `Constants`, so it
returned `Malformed`. The graphics path already defines root type 0 as its
dword count in `slot57_sgprs`
(`crates/riptide-shader/src/native.rs:885`). The FSPX path now matches it
(`crates/riptide-shader/src/native.rs:534-541`) and accepts the two heaps as
one SGPR. The red test `a_root_constants_resource_is_a_real_root_type`
(`native.rs:2369`) builds a synthetic FSPX and fails with
`Malformed("an FSPX resource of an unknown root type")` without the arm.

Commit: `ab43835e` (fix). Gates: `cargo fmt --all -- --check`,
`cargo clippy -p riptide-shader --all-targets -- -D warnings`, 229 shader lib
tests, release `examples/run`, release `riptide-cmd`.

## pack-new-11

Built with the current `native_pack` from a one-entry seed plus
`pack-new-10-manifest.tsv` (packdump-1 + shader-capture-1 + pso86):

```
merged=10945 failed=6314 mismatch=0 duplicate=8504
entries=10946 pack=433884629 fingerprint=0d35e092... (880 bytes)
```

`merged` is above pack-new-10's 10,881, and `pack-new-10` is stale under the
FSPX build because the shader source hash moved the fingerprint.

## Composite VS and PS

The 4577/3321 in the earlier notes are the *pre-fix profile* DXIL lengths, not
a current search key. Matching the signature chunks (`ISG1`/`OSG1`) of
`pack-composite-vs.dxil` against packdump-1 recovers eight VS containers
(`0602c238…`, `43ae3b9e…`, `7c869c08…`, `80cb958c…`, `88eafdd2…`, `b3845afd…`,
`b7c6d01e…`, `f7d8a907…`); under the current profile they translate to DXIL
4481/4485 with `buffer_kinds` `slot 0, byte_offset 0, Raw`. The PS container
`a78d088fa55aa495` translates to DXIL 3237 (one sampler, one static sampler).
All are present in pack-new-11 under both node masks at the current
fingerprint (`pack_has`: `present=true`). The composite's V# is the first cell
of its table, so the kind is at table offset 0 while the console heap cell is
not 0; `mirror_table_range_typed` matches `cell * stride`
(`crates/riptide-loader/src/hle/d3d12_xs.rs:6721`), so offset 0 is the right
record.

[`fspx_program`]: ../../crates/riptide-shader/src/native.rs
