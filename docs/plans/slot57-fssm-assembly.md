# Slot-57 six-packet records: offline FSSM assembly

Status: one record assembles and translates end to end (Run 492). Offline only:
the runtime keeps `E_NOTIMPL` for slot 57, no pack entry is built, and the
translator is not called at run time.

## Corpus (Run 492, recorded first)

25,208 unique six-packet records from a 120 s capture; **11,331 unique shaders**
(Vs 9,991, Ps 1,340; no Ms/Cs) and **10,277 distinct `(vs,ps)` pipeline
variants**. The set is flat after 60 s (10,277 variants at 60, 90 and 118 s),
100,332,416 bytes of unique console code. Running the *previous* four-packet
FSPX assembler over every record translated 0: the slot-67 form rejects the
slot-57 metadata (`FSPX code size disagrees`). None of the 11,331 shaders
appears in the 8,600 programs of the 24,891 existing stream containers.

## The six packets

The 0x68-byte descriptor (measured in Runs 427/435/436; the reference agrees):

| offset | packet | size observed | decoded |
|---|---|---|---|
| `+0x00` | root signature pointer | — | no (pointer) |
| `+0x08` | state blob | 380..464 B | no |
| `+0x18` | input layout (D3D12 input elements) | 80..224 B | no |
| `+0x28` | program A (VS code by pairing) | 256..1,600 B | **yes** (GFX10) |
| `+0x38` | stage blob A (kind-2 graphics) | 104..1,040 B | **yes** (v2 records) |
| `+0x48` | program B (PS code by pairing) | 0..1,600 B | **yes** (GFX10) |
| `+0x58` | stage blob B (kind-2 graphics) | 0..1,040 B | **yes** (v2 records) |

Program A pairs with stage blob A and program B with stage blob B. A record
with no program B is a depth-only pipeline (11,833 of 25,208); 1,317 have no
program A.

### Stage blob (version-2 graphics metadata)

| offset | field | known |
|---|---|---|
| `+0x00` | version (`2`) | yes |
| `+0x04` | size = `len - 0x0c` | yes |
| `+0x08` | varies: `0x36, 0x46, 0x66, 0x76, 0x86, ...` (low nibble 6) | **no**; ignored (Run 437 read `0x76` as a tag and refused the rest) |
| `+0x0c` | `0x40`, first user-data dword, `0x41`-record count, `0` | yes |
| `+0x10` | records, 32 B: `0x41` resource, `0x42` view, `0x43` hash | yes |

`0x41` resource: `+0x04` kind, `+0x05` root type, `+0x08` table offset
(dwords), `+0x0c` register, `+0x14` descriptor dwords, `+0x15` first user-data
dword, `+0x16` root slot.

`0x42` view: `+0x09` class, `+0x0a` resource kind, `+0x0c` register.

`0x43`: 16-byte shader hash at `+0x04`.

## The assembled container

`native::assemble_slot57(record, stage, options)` builds, offline only:

```text
DXBC
  DXIL  0x18-byte program header, XDAT (one kind-0x0d entry), XBCH
        XBCH = zlib( FSSM )
        FSSM = "FSSM" u32 0x101 u64 payload size, payload
        payload = u64 6, record offsets (LS HS ES GS VS PS at 0x08..0x30)
          record 0x54: code offset/size, flags (+0x14, bit 5 wave32),
                       root layout (+0x28) and used (+0x30) offsets,
                       counts (+0x38), VGPRs (+0x50)
          stage data (0x24 onward, PS-sized empty form with every export
                       patch absent), then the code
  HASH  the stage blob's 0x43 digest
  SP57  the stage blob verbatim (decoded by graphics_metadata_v2)
```

The root layout is filled from the stage blob's `0x41` records: one entry per
record, `root` = the record's root type, `sgprs` = the root type's width in
user SGPRs (`slot57_sgprs`), `user_data`/`slot`/`table_offset`/`base_register`
as decoded. The used table stays empty: the v2 fields after the table offset
are the register and the view dimension, not the FSSM lower bound and stride,
and writing them as used entries changed the translation (0 of 4,000 records,
Run 492). The raw metadata also rides in `SP57`, which the translator ignores.

An unknown root type (none in the corpus: only `0`, `1`, `3`, `4`) fails as
`Slot57Unknown`, naming the type, the packet at `+0x38`/`+0x58`, the in-packet
record offset and the record hash; no default is filled.

## What is known, guessed and unknown

| item | state | failure mode |
|---|---|---|
| packet map and code pairs | **known** (Runs 427/435/436) | — |
| v2 records and hash | **known** (Run 437, +0x08 relaxation Run 492) | named `Slot57Unknown` with descriptor offset, packet size and record hash |
| FSSM framing, record, stage data | **known** (`native.rs`) | the translator's own `Malformed` |
| code placement | **known** | code hash is asserted equal |
| metadata +0x08 word | **unknown meaning**; ignored | not read; a value outside the observed set changes nothing |
| wave32 per stage | **guessed** (`Slot57AssembleOptions`, default VS wave64, PS wave32) | wrong wave size changes lane masks; the translator still emits DXIL |
| VGPR count | **guessed** (default 28) | too low corrupts spills; the translator still emits DXIL |
| root layout from the `0x41` records | **known for the observed root types** (Run 494): the user-SGPR count is the root type's width — table/resource heap/sampler heap `1` (32-bit heap address), descriptor `2` (64-bit address), root constants `dwords`, immediate sampler `0` (fixed in the root signature). The 0x41 `user_data` is the first user SGPR, `slot` the root slot, `table_offset` the range offset, `register` the base register | an unknown root type (none in this corpus: only 0, 1, 3, 4) fails as `Slot57Unknown` naming the type, the packet and the in-packet offset, and the record hash |
| used table | **unknown**; left empty | the v2 fields after the table offset are the register and the view dimension, not the FSSM lower bound and stride; writing them as used entries changed the translation (0/4,000), so they stay out |
| root descriptors the `0x41` records omit | **unknown**: the Ps sample's top refusal, 70/86, is a 64-bit root descriptor in user SGPRs 0:1 that no `0x41` record names (e.g. record `008016ddcc47b045`: code reads `s[0:1]`, metadata names user 8 only) | `GFX10 code at 0x48: an address in an SGPR that is no root parameter is not supported` |
| addresses with two computed terms | **not a mapping field**: a lowering limit the layout exposes once the SGPR class is fixed | `GFX10 code at 0x3c: an address with two computed terms is not supported` (Vs top refusal, 36/247) |
| VS inputs/outputs, PS inputs | **unknown**; empty | a program reading an undeclared signature refuses (`a pixel ... input the signature lacks`) or loses the attribute |
| state blob, input layout | **not decoded**; unused | none in this path |
| v2 `0x42` views | **decoded, carriage only** | no FSSM view table exists |

### Bounded sample (Run 494)

The first 250 unique Vs and 100 unique Ps from the Run 492 dump, sorted by
record name, with a program and decodable metadata:

| stage | empty tables | root layout from 0x41 | rate |
|---|---|---|---|
| Vs | 3/250 (1.2 %) | **3/250 (1.2 %)** | unchanged; the freed shaders hit `two computed terms` |
| Ps | 6/100 (6.0 %) | **14/100 (14.0 %)** | 2.3×; 8 more translate |

Top refusals after the mapping: Vs — `0x3c two computed terms` (36),
`0x58 two computed terms` (10), `0x60 two computed terms` (10); Ps —
`0x48 no root parameter` (70, the omitted root descriptor), `0x1c8 a hardware
SGPR input` (4), `0xa8 two computed terms` (3).

## Two records, end to end

| stage | record | code hash | assembled | translator | validator |
|---|---|---|---|---|---|
| Vs | `0009cb617bc76511` | `2f316e1c2772b7d7` | 851 B | `Ok`, stage `Vs`, DXIL 1,456 B | DXC v1.10.2611: **succeeded** |
| Ps | `004192231dd73fd8` | `97b27b841290a0d5` | 876 B | `Ok`, stage `Ps`, DXIL 1,352 B | DXC v1.10.2611: **succeeded** |
| Ps, root-addressing | `001ec4d603bcb2f8` | `ff84fb3bcfe7aea9` | — | `Ok` **only with the layout** (`user_data` 12 dwords), DXIL 1,636 B; empty tables refuse at `0x34 no root parameter` | DXC v1.10.2611: **succeeded** |

The validator is `tools/dxil-validate.ps1` (pinned DXC, `dxv.exe`); it runs
without a GPU. Tests: `native::tests::assembling_a_slot57_record_preserves_its_code_and_metadata`,
`..._vs_translates_as_a_vertex_shader`, `..._ps_translates_as_a_pixel_shader`
(`#[ignore]`, read `RIPTIDE_SLOT57_VS_RECORD` / `_PS_RECORD`), plus the hermetic
error and metadata tests.

## Next (not this change)

The corpus is finite (11,331 unique shaders), so an AOT pack is size-feasible,
but only a few percent translate with empty tables. The next slice is the VS/PS
signature reconstruction: map the input layout (pair1) and the state blob
(pair0) to the FSSM stage tables, then re-measure the rate. Do not batch the
remaining shaders until the signature mapping is known.
