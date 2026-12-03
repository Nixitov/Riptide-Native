date: 2026-12-03
result: 1,420 3D element offsets across four mips match Mesa addrlib. The volume uses SW_4KB_S and has a mip tail beginning at mip 1.

# Mesa 3D volume offsets for SW_4KB_S (#347)

The offline integration test `crates/riptide-texture/tests/reference_volume.rs`
compares every active element offset for an 11 × 9 × 13 RGBA8 volume with four
mips against AMD addrlib from Mesa commit
`be9c2e25f1bd4fd32be5face7e0bd7ec4fd16919`. The 3D layout uses an 8 × 16 × 8
element swizzle block. The full mip chain occupies 24,576 bytes, and Mesa
reports its first mip-tail level as 1. Depths by mip are 13, 6, 3, and 1, so the
base level spans multiple depth slabs.

## Golden generation

The generator follows the existing 2D reference mechanism: it creates an
addrlib context for engine `0xD`, Navi family `0x8f`, revision `0x28`, with
four pipes and eight packers; calls `Addr2ComputeSurfaceInfo`; then queries
`Addr2ComputeSurfaceAddrFromCoord` once per active coordinate in mip, z, y, x
order. It prints the resulting byte offsets, which are saved in scratch at
`/arboretum/riptide-detile-scratch/volume-golden.txt`. The build and run used:

```sh
M=/arboretum/riptide-detile-scratch/mesa/src/amd/addrlib
INCS="-I$M/inc -I$M/src -I$M/src/core -I$M/src/chip/gfx9 -I$M/src/chip/r800 -I$M/src/chip/gfx10 -I$M/src/chip/gfx11 -I$M/src/chip/gfx12"
g++ -std=c++17 -O2 -DADDR_FASTCALL= -DADDR_ALLOW_SIMD=1 -DLITTLEENDIAN_CPU $INCS \
  /arboretum/riptide-detile-scratch/volume.cpp \
  $(find "$M/src" -name '*.cpp' -print) \
  -o /arboretum/riptide-detile-scratch/volume-golden
cd /arboretum/riptide-detile-scratch
./volume-golden > volume-golden.txt
```

The SHA-256 of the ordered golden stream (each offset encoded as a little-endian
u64, with no separators) is
`4c2d454c751fa89df7723de6f53353b4c3a495c86800d7e4e47efa5e30e87820`.

These are software-reference results from Mesa addrlib. They are not proof of
console-hardware addresses. No game data was used.
