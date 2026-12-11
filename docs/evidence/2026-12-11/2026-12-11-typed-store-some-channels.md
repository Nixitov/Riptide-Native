# A typed store of some buffer channels reads the element back

## The construct

58 containers of the NVIDIA merge stopped with "a typed buffer store of some channels or
at an offset". Measured with a temporary trace at the site, every one is:

| rows | instruction | idxen | offen | offset | used entry |
|---:|---|---|---|---|---|
| 50 | `buffer_store_format_d16_x` | yes | no | 0 | `Uav, stride 0` |
| 4 | `buffer_store_format_d16_xy` | yes | no | 0 | `Uav, stride 0` |
| 3 | `buffer_store_format_d16_xyz` | yes | no | 0 | `Uav, stride 0` |
| 1 | `buffer_store_format_x` | yes | no | 0 | `Uav, stride 0` |

Stride 0 is what the metadata records for a *typed* view (raw records 1, structured
records N), so the descriptor is a typed UAV and the access is element-indexed.

## Why the mask cannot be the answer

DXIL (`docs/DXIL.rst`, BufferStore): "*The write mask indicates which components are
written … For RWTypedBuffer, the mask must cover all resource components.*" A typed store
of one channel of a four-channel view is therefore not expressible; the existing lowering
passed mask `0xF` and refused anything that names fewer than four channels.

The console's MTBUF store writes the channels *its format* names and leaves the rest of
the element as it is.

## Change

`lower::buffer`, typed store branch: where the instruction names fewer than four
channels, read the element through the same typed view (`bufferLoad.f32`, op 68, with
`TYPED_UAV_LOADS` declared as the typed buffer load path already does for a UAV) and
store its components where the format names none. The four-channel store is byte-for-byte
unchanged (no load, same operands).

Assumption, the same one the four-channel path already makes: the host view's element
size equals the instruction's format size. On the console an MTBUF access takes its
element size from the instruction's format, and the host view is built from the V#'s, so
the two agree whenever the game's accesses to one buffer agree — which they must, or its
own stores would land in different elements. Worth a look on a real GPU: a shader that
writes `_d16_x` into a view created wider would write the wrong element.

## Red-green

`a_typed_store_of_some_channels_keeps_the_rest_of_the_element` in
`crates/riptide-shader/src/emit/lower.rs`: `buffer_store_format_d16_x` (1 channel),
`buffer_store_format_xy` (2) and `buffer_store_format_d16_xyzw` (4). Before the change
the first failed with `Unsupported { offset: 16, what: "a typed buffer store of some
channels or at an offset" }`; after it, one `bufferLoad` and one `bufferStore` for the
first two and none of the load for the four-channel one.

## Counts

```text
survey reasons-nv16/06-58-... --list   before   translated=0  failed=58
survey reasons-nv16/06-58-... --list   after    translated=47 failed=11
```

The 11 still failing name their next reason: 4 `v_ldexp_f32`, 3 "a structured buffer of
unknown stride", 2 "a whole-wave section step", 1 "a descriptor's address or format read
as data", 1 "a first-lane read where not every lane runs".

## Gates

`cargo fmt`, `cargo clippy -p riptide-shader --all-targets -- -D warnings`,
`cargo test -p riptide-shader` (233 passed, 11 ignored).

## Packs

The translation fingerprint changes again (the pack key embeds it: the one-container seed
built before this change keys `738af742…`, after it `49dcb1a5…`), so both packs are
rebuilt from manifests: `pack-new-17.hsh` over the union of `pack-new-14-manifest.tsv`
and `pack-new-16-new.tsv` (68,319 distinct rows) and `pack-warp-4.hsh` over
`pack-warp-3-manifest.tsv` (106,001 rows), each from a one-container seed built in the
same tree.

```text
NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999
WAVE-HOST vendor=0x10de wave_max=32
NATIVE-PACK manifest merged=15365 failed=9258 mismatch=0 duplicate=43696 pack=497644049
```

```text
NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999
WAVE-HOST vendor=0x10de wave_max=32
NATIVE-PACK manifest merged=15365 failed=9258 mismatch=0 duplicate=43696 pack=497644049

NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=802815
NATIVE-PACK caps=warp profile vendor=0x1414 wave=0
NATIVE-PACK manifest merged=15390 failed=12850 mismatch=0 duplicate=77761 pack=495040633
```

15,366 entries (one seed entry and 15,365 merged rows) against pack-new-16's 15,113:
+253. The WARP pack has 15,391 entries against pack-warp-3's 15,136: +255, failures
14,635 → 12,850 rows.

The whole captured directory, both fixes in: 8,602 → 8,856 of 10,704 containers
translate (1,848 failures; "a typed buffer store of some channels or at an offset" no
longer appears).


