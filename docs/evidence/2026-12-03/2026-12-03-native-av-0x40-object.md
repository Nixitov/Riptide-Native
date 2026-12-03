# The 0x40 null object is a title `.data` global used by a CRT memset, not the skipped UAV

**Crash dump analysis of run 225**, 2026-12-03. Dump
`riptide-wall-13\cache\temp\aaea9bd7-...dmp`.

## Exception

```text
thread=0x57a0 code=0xc0000005 addr=0x7ff96018e250 VCRUNTIME140.dll+0x1e250
params write(0x1) address=0x40
RIP=0x7ff96018e250 VCRUNTIME140.dll+0x1e250
RCX=0x40 RDX=0x40 R8=0x3ffc0 R9=0xffffffffffffffc0 RAX=0
RSP=0x9e92bfe8b8
```

## The call site and the object

The top return address is `riptide-image-b99f...dll+0x5ebea38` (title RVA
`0x5ebea38`), immediately after:

```text
0x5ebea10 sub rsp, 0x28
0x5ebea14 movsxd rax, [rip + 0x17f57bd]     ; global A
0x5ebea1b movsxd r8,  [rip + 0x17f57ba]     ; global B
0x5ebea22 mov rcx, [rip + 0x17f5837]        ; -> title RVA 0x77e4260 = 0x40
0x5ebea29 xor edx, edx
0x5ebea2b imul r8, rax
0x5ebea2f shl r8, 2
0x5ebea33 call 0x145f40580                  ; memset thunk -> VCRUNTIME140+0x1e250
0x5ebea38 ...
```

`0x145f40580` is a delay-load import thunk (`jmp qword ptr [rip+0x853de2]`) to
the VCRUNTIME memset. The destination is the `.data` BSS global at title RVA
`0x77e4260`; it holds `0x40` at the fault. The file's `.data` raw data does not
cover this RVA (it is in the zero-initialized tail), so `0x40` was written at
runtime. The same routine clears further globals at `0x77e4300`, etc.

The caller frames include title RVA `0x5b82e26` and `0x5b82eb0`; the latter calls
`0x141d957b0` and then `0x14084a120` with `ecx=0`/`1` (the CRT/exit path). The
fault is therefore a CRT cleanup/initializer memset through a global pointer
that holds `0x40`, after the title's exit path was entered.

## Is it the skipped depth UAV?

No: the skipped UAV's handles were `0x31e24f00` (title) and `0x23906994f00`
(host); the null destination here is a title `.data` global (a pointer slot), not
a UAV view or descriptor handle. The skip wrote a null descriptor into the heap
and returned success; no draw was recorded (`draws=0`, `skipped_draws=0`), so no
dependent draw was skipped. The object to name is the title BSS global at RVA
`0x77e4260`, and the call is the memset at RVA `0x5ebea33` (thunk `0x5f40580`)
from the CRT/exit routine at RVA `0x5ebea10`.

The writer of `0x40` into that global is not in this dump's stack; a watchpoint
on title RVA `0x77e4260` (or a scan for stores to it) is the next instrument.
No non-null object was fabricated.

## Wall state

- Depth UAV: still skipped as a named deviation; no device removal.
- New wall: title-side access violation (CRT memset) through a `.data` global
  holding `0x40`, not the skipped UAV.
- `PHASE-GUARD` hits = 0; slot-25 pipeline calls = 0.
- `#88` stays open. Zero-clear deviation, identity, pack/profile, slot pin,
  allocator fix, flag-1 deviation, `#52`, colour twin, placed contents, `#344`,
  `#447` and the debug-layer gap unchanged.
