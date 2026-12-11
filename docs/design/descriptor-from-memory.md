# Descriptors the shader builds in registers: what a memory-backed view would take

- date: 2026-12-11
- status: proposal; no code. Blocks the two largest translation gaps.
- ours: `C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native` @ `research/483-pso-gap`
- reference: LARP @ `0f50bf7` (GPL-3.0; behaviour only, no code copied)
- evidence: `docs/evidence/2026-12-11/2026-12-11-image-store-some-channels.md`

## The gap

Two reasons in the NVIDIA merge are one gap: a descriptor operand whose dwords are not
one table/heap entry.

| containers | reason | what the code does |
|---:|---|---|
| 1012 | a descriptor changed after loading | 990: `s_mov_b32 s64, s60` / `s_and_b32 s65, s57, 0xc000ffff` / `s_mul_i32 s66, s58, s30` / `s_or_b32 s67, s31, 0x30000000`, then `tbuffer_load_format_xy v[24:25], v48, s[64:67], offen`; 22 more mix `s_xor_b32`/`s_xor_b64` with loaded dwords |
| 241 | a descriptor outside the heaps | `smem → handle → heap_index` with the load's `Address::param == resource::MEMORY` (`resource.rs:51`) |

`resource::classify` (`resource.rs:1212`) accepts a descriptor only as `Loaded` (dwords of
the scalar load at a table address), `Constant`, `Built` around a *root parameter*, or a
phi/select of those; a dword that a scalar ALU instruction rewrote is refused. LARP
refuses the same case (`crates/larp-shader/src/resource.rs:1211`) and its `heap_index`
also takes only `Table`/`ResourceHeap`/`SamplerHeap`, so nothing is lost against the
oracle — these shaders are simply not on the 30 fps path.

## Why a heap index cannot be synthesised

`heap_index` names a descriptor by *its position in a heap the host filled*. A rebuilt V#
has no position: its base, size and flags are SGPR numbers, and the host has one view per
heap slot, created at bind. The four dwords in the sample show which fields move — byte 1
is masked (`0xc000ffff` clears the swizzle bits), dword 2 is multiplied (records × a
count), dword 3 is OR-ed (`0x30000000`): the address is carried, the *policy* fields are
overridden. That is a real V# for a different range of the same title memory.

## Option A — the access walks the page table (no view at all)

`resource::MEMORY` addresses already lower this way for data: `lower::root_memory` adds
the byte offset to the 64-bit VA from the operands and reads through `SLOT_MEMORY`, the
page directory the loader fills. A buffer access at `base + index × element_size + off`
uses the same three numbers the console uses, so the walk is exact with no host
descriptor: `base` is dword 0/1 of the operand's SGPRs, `element_size` is the
instruction's format size (MTBUF) or the descriptor's stride field.

What it takes:

1. A descriptor kind "memory-backed buffer" in `resource::Source`: the SGPR pair (or a
   `Built` over `MEMORY`) plus the field to use as the stride.
2. In `lower::buffer`/`lower::image`, the walk for each access (read), and the same walk
   for stores — the memory model must accept writes at these pages (it does for the
   trade-UAV path; the page flags for streamed resources are the open question).
3. A census of what the 990 actually do with the flag fields: if any program depends on
   the OR-ed bits for the *host* view's format, the walk (which reads raw dwords) is
   still exact, because the console's format conversion then happens in the shader.

Cost: every access is a page lookup instead of a typed buffer op. These loads sit in
terrain/decal loops; measure before adopting for all of them.

## Option B — the cell records where its dwords live (exact, GPU speed)

The descriptor-records design (`docs/design/descriptor-records.md`) already resolves a
cell's host view at bind. Extend a record with "the console VA of this descriptor's
dwords"; at bind the host reads the dwords out of its copy of title memory, derives
base/size/stride, and creates the view over the same resource with that base offset and
length. The shader then keeps a heap handle and the walk never happens.

What it takes:

1. `resource::classify` to accept "rebuilt from a loaded descriptor": keep the load as
   the record's console VA and record which fields were overridden (a small set: swizzle
   clear, records multiply, flag OR).
2. A loader-side re-resolution: when the record's memory changes, the view is re-created
   (the release/retirement slice already re-resolves records by epoch).
3. A guard: a rebuilt descriptor whose base is not inside a resource we know (e.g. a real
   VA that belongs to no allocation) must fall back to option A or refuse.

Option B is the shape we want; option A is the smaller first step and needs no new
D3D12 view kind. Both are real-GPU work (a black screen or a device hang would end the
session) and neither can be validated on WARP, whose JIT faults on the first draw that
indexes `ResourceDescriptorHeap`.

## Not proposed

- Guessing a heap index from the rebuilt dwords (the same 32 bytes are a heap entry only
  by accident; a wrong hit renders another resource's memory).
- Skipping the access (a store dropped is a visibly wrong frame; the translator's rule is
  no approximated modules).
