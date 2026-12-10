# Stream PSO key mismatch: mask 0 lookup vs mask 1 pack

command: `native_pack --keys`; `native_pack --merge-manifest` (VICTORY_VIEW_HEAP_LIMIT=999999); `run-bounded.ps1` parity to 1300
date: 2026-12-10
host: Windows 11 Pro 10.0.26200; AMD Ryzen 7 7800X3D; NVIDIIA GeForce RTX 5080; Rust 1.98.1
result: the stream path keyed containers at node mask 0 while the dump/merge used 1; fixing it covers the 479 Ms + 553 Vs (distinct misses 8,555 -> 7,523)

## Five missing Ms keys

Sample: `D3D12-PSO graphics Ms ... native container fdf363... (Ms) is not in the pack (requested_mask=0 keyed_mask=0 flags=0x0)`.

The dumped file `capture-parity-1300-shaders/88ef2a8d4a5bf185.bin` gives:

```text
Ms mask 0 key fdf363eff4449875b513f93eeab0cd9c162088455c0d0bfae4013e9525ae104e  <- runtime miss
Ms mask 1 key bde8f5fcb0a1534d849ec3093e3f716e0d5e11c21fcb2c9a693ccc942ec18cd9  <- pack-new-15 entry
```

Dump name = `blake3(container)[..16]` (`dump_shader_container`, `d3d12_xs.rs:5575`);
the pack key = `blake3(stage, container, native_pack_flags(mask, flags))`
(`riptide-pack/src/lib.rs:136-148`). The runtime stream path called
`prepare_with_state(container, 0, 0)` (`d3d12_xs.rs:4918`), so it hashed mask 0;
slot 67 calls `translated(container, 1, 0)` (`:4294`). The dump/merge used mask 1.

## Fix

`PACK_LOOKUP_NODE_MASK = 1` used by both paths; red test
`the_stream_and_slot_67_pack_lookups_use_the_same_node_mask` fails at mask 0.

## pack-new-16 and parity

```text
NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999
merged=2084 failed=4204 mismatch=0 duplicate=15120 pack=493398911   (15,113 entries)
```

Parity run (`parity-check-16b`): distinct missing **7,523** (was 8,555; only-in-old
1,032, only-in-new 0) — the 479 Ms + 553 Vs covered. Remaining: Ms 5,116, Cs
2,086, Ps 195, Vs 126 (never captured). The run stopped at frame 859 on the VRAM
guard: usage 10,713,432,064 of budget 11,661,680,640, request 5,636,096, live
10,079,727,616 (guard left at default).
