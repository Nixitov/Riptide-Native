command: cargo test --locked -p riptide-render --test gpu_descriptor_table -- --ignored --nocapture
date: 2026-12-04
host: Windows 11 Pro 10.0.26200 x64; Rust 1.98.1 MSVC; native D3D12; NVIDIA GeForce RTX 5080, driver 596.49
result: The indexed triangle samples a synthetic 2x2 RGBA8 texture through a shader-visible SRV heap and root descriptor table; all 4096 readback pixels match the expected image (BLAKE3 equal), including exact red, green, blue and yellow quadrants.
title: GPU draw through a shader-visible descriptor table (#757, claim #776)

# GPU draw through a shader-visible descriptor table (#757, claim #776)

This probe draws one indexed triangle whose pixel shader samples `Texture2D<float4>` at `t0`
through a real D3D12 root descriptor table. The root signature has a single root parameter,
`D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE` with one SRV range, plus one static point sampler
at `s0`. The table points at a one-descriptor shader-visible `CBV_SRV_UAV` heap that holds an SRV
for a synthetic 2x2 RGBA8 texture. There is no root constant and no root SRV in this root
signature, so the sampled colors can only arrive through the table.

Only synthetic fixtures are used. No title, capture, game data or production renderer code is
involved. The new test is `#[ignore = "requires a real D3D12 GPU"]`; the existing root-constant
`gpu_draw` test is unchanged.

## Inputs and pipeline

Shader fixture: `crates/riptide-render/tests/fixtures/gpu_descriptor_table.hlsl`.

```text
dxcompiler.dll: 1.8 - 1.8.2502.11 (239921522); dxil.dll: 1.8(1.8.2502.11)
dxc.exe -T vs_6_0 -E vs_main -Fo gpu_descriptor_table_vs.dxil gpu_descriptor_table.hlsl
dxc.exe -T ps_6_0 -E ps_main -Fo gpu_descriptor_table_ps.dxil gpu_descriptor_table.hlsl
```

```text
a914e2339b7e0fbfbfe70d559b08f64d27766044667e6c5433b6037a03ca0e38  gpu_descriptor_table_vs.dxil
0d01e5d2cf2d8f9a6295bb6bab1bfc34437c4c8c1e4a74801266933da1131583  gpu_descriptor_table_ps.dxil
```

The 2x2 RGBA8 texture is uploaded from a 256-byte-pitch upload buffer with
`CopyTextureRegion`, then transitioned `COPY_DEST -> PIXEL_SHADER_RESOURCE`. The vertex shader
draws an oversized triangle with indices `[0, 1, 2]`; the pixel shader divides `SV_Position`
by 64.0 and point-samples the texture. The 2x2 texels are red, green, blue and yellow, and the
texture split at pixel 32 does not land on a pixel centre. The target is cleared to zero,
drawn with `DrawIndexedInstanced(3, 1, 0, 0, 0)`, transitioned to `COPY_SOURCE`, copied to a
readback buffer, and compared as a full 64x64 RGBA8 image with pitch 256.

## Host and device result

```text
adapter: NVIDIA GeForce RTX 5080 (10de:2c02, hardware)
feature level: 0xc000 requested 12_0, max supported 0xc000
PSO shader bytes: VS 2880, PS 3728; pack bytes: 6814
barriers: texture COPY_DEST -> PIXEL_SHADER_RESOURCE; target COMMON -> RENDER_TARGET -> COPY_SOURCE
draw calls: 1 (DrawIndexedInstanced(3, 1, 0, 0, 0))
fence 1 passed; copied bytes: 16384 (64x64 RGBA8, pitch 256)
result: differing_pixels=0, expected BLAKE3=ba37a218a946f87f84ebd09d30b4cbdc0d86bd63865a2c3609f6442e66657447, readback BLAKE3=ba37a218a946f87f84ebd09d30b4cbdc0d86bd63865a2c3609f6442e66657447
pixel (8, 8): [255, 0, 0, 255]
pixel (40, 8): [0, 255, 0, 255]
pixel (8, 40): [0, 0, 255, 255]
pixel (40, 40): [255, 255, 0, 255]
pixel (31, 31): [255, 0, 0, 255]
pixel (32, 32): [255, 255, 0, 255]
test gpu_descriptor_table_texture_draw_and_readback ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.22s
```

The adapter is native Windows D3D12. `CheckFeatureSupport` reports 12_0 for the requested
`D3D_FEATURE_LEVEL_12_0`, which is the feature level used here, not a claim about the adapter's
absolute maximum. Driver from `nvidia-smi --query-gpu=name,driver_version,pci.device_id
--format=csv,noheader`: `NVIDIA GeForce RTX 5080, 596.49, 0x2C0210DE`.

## Negative control

The same test was run once with `SetGraphicsRootDescriptorTable(0, gpu_table)` commented out.
The fence still passed and the copy completed, but every sampled pixel stayed at the zero
clear. Restoring the call restored the exact match above, so the pass depends on binding the
descriptor table.

```text
result: differing_pixels=4096, expected BLAKE3=ba37a218a946f87f84ebd09d30b4cbdc0d86bd63865a2c3609f6442e66657447, readback BLAKE3=111f6c2f2ac0fc43154414a6e3e4c104cb04907e9453d3ac85cc5f55cc015b48
pixel (8, 8): [0, 0, 0, 0]
assertion `left == right` failed: pixel (8, 8)
  left: [0, 0, 0, 0]
 right: [255, 0, 0, 255]
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.24s
```

## Gates

`cargo test --locked -p riptide-render` exit 0. The new target is ignored by default:

```text
Running tests\gpu_descriptor_table.rs (target\debug\deps\gpu_descriptor_table-1dcba891e1685729.exe)
test gpu_descriptor_table_texture_draw_and_readback ... ignored, requires a real D3D12 GPU
test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

The unchanged root-constant target also still passes on the same device:

```text
adapter: NVIDIA GeForce RTX 5080 (10de:2c02)
result: differing_pixels=0, expected BLAKE3=6d64d5d80fab945daea9574c1194e551ef146a1ab68ee76bad400ac3ca5470dd, readback BLAKE3=6d64d5d80fab945daea9574c1194e551ef146a1ab68ee76bad400ac3ca5470dd
test gpu_indexed_triangle_draw_and_readback ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.31s
```

`cargo fmt --all -- --check` exit 0. `cargo clippy -p riptide-render --all-targets
-- -D warnings` exit 0 (the same gate with `--locked` also passed). `pwsh -NoProfile -File
tools/evidence-index.ps1 -Check -Strict` exit 0 after regenerating this index.
