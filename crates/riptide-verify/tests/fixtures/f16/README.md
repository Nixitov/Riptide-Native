# DXC f16 fixtures

Compiled with DXC v1.10.2611 (Windows x64), `-T cs_6_5 -E main
-enable-16bit-types`. All entries are `cs 6.5` (`!dx.shaderModel = !{!3}`,
`!3 = !{!"cs", i32 6, i32 5}`).

| Fixture | HLSL operation line | Declarations from `dxc -dumpbin` | Half-value operations |
| --- | --- | --- | --- |
| `half2-minmax` | `half2 lo = min(a, b); half2 hi = max(a, b);` | `declare %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32, %dx.types.Handle, i32, i32, i8, i32) #0`<br>`declare half @dx.op.binary.f16(i32, half, half) #1`<br>`declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32) #2`<br>`declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #0` | `min` and `max` on `half2`; reinterpret raw `uint16_t2` lanes as half |
| `half2-add-mul` | `half2 sum = a + b; half2 product = a * b;` | `declare %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32, %dx.types.Handle, i32, i32, i8, i32) #0`<br>`declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32) #1`<br>`declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #0` | `fadd` and `fmul` on `half2` |
| `half-scalar-min` | `half result = min(a, b);` | `declare %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32, %dx.types.Handle, i32, i32, i8, i32) #0`<br>`declare half @dx.op.binary.f16(i32, half, half) #1`<br>`declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32) #2`<br>`declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #0` | `min` on scalar `half` |
| `i32-half2-bitcast` | `half2 values = asfloat16(lanes); half2 minimum = min(values, other);` | `declare %dx.types.ResRet.i32 @dx.op.rawBufferLoad.i32(i32, %dx.types.Handle, i32, i32, i8, i32) #0`<br>`declare half @dx.op.binary.f16(i32, half, half) #1`<br>`declare void @dx.op.rawBufferStore.i32(i32, %dx.types.Handle, i32, i32, i32, i32, i32, i32, i8, i32) #2`<br>`declare %dx.types.Handle @dx.op.createHandle(i32, i8, i32, i32, i1) #0` | Bitcast i32 bits to two `uint16_t` lanes and reinterpret as `half2`; `min` on half2 to preserve observable half lanes |

## External validation manifest

`tools/dxil-validate.sh` used the pinned archive SHA-256
`c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113`.

| Fixture | dxv verdict | Container bytes | Parts (payload bytes) |
| --- | --- | ---: | --- |
| `half2-minmax.dxbc` | `Validation succeeded.` (exit 0) | 3,192 | SFI0 8; ISG1 8; OSG1 8; PSV0 136; STAT 1,392; HASH 20; DXIL 1,504 |
| `half2-add-mul.dxbc` | `Validation succeeded.` (exit 0) | 3,072 | SFI0 8; ISG1 8; OSG1 8; PSV0 136; STAT 1,348; HASH 20; DXIL 1,428 |
| `half-scalar-min.dxbc` | `Validation succeeded.` (exit 0) | 3,080 | SFI0 8; ISG1 8; OSG1 8; PSV0 136; STAT 1,384; HASH 20; DXIL 1,400 |
| `i32-half2-bitcast.dxbc` | `Validation succeeded.` (exit 0) | 3,120 | SFI0 8; ISG1 8; OSG1 8; PSV0 136; STAT 1,384; HASH 20; DXIL 1,440 |
