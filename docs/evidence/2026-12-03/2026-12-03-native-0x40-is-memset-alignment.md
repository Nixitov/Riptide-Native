# The 0x40 fault is VCRUNTIME memset aligning a NULL destination, not a stored pointer

**Run 25** (bounded harness, `RIPTIDE_D3D12_REAL=1`, `RIPTIDE_WATCH_SLOT=0x76b4260`),
2026-12-03. Report
`%TEMP%\opencode\riptide-wall-25\wall-report.md`; log `...\stderr.log`. Exit
`3221225477` (`0xC0000005`), 44 presents, `draws=0`, `removed=absent`.

## Correction: the slot RVA is 0x76b4260, not 0x77e4260

The load in the crashing function is:

```text
0x5ebea22  48 8b 0d 37 58 7f 01   mov rcx, qword ptr [rip + 0x17f5837]
```

The next RIP is `0x5ebea29`, so the target is `0x5ebea29 + 0x17f5837 = 0x76b4260`.
Capstone gives the same target for both the original
`game_scarlett_master.exe` and the cached patched image. The earlier
`0x77e4260` in `2026-12-03-native-av-0x40-object.md` was an arithmetic slip of
`0x130000`.

## The watch: the slot is only ever written with 0

The kind-3 slot watch (`RIPTIDE_WATCH_SLOT`) arms the `.data` page read-only and
lets one store through at a time, re-arming on the single-step. Run 25:

```text
SLOT-WATCH rva=0x76b4260 va=0x7ff8d1254260 value=0x0 armed=true
SLOT-WRITE #2 target=0x7ff8d1254260 at=0x7ff8d1254260 rip=...+0x5eb6aec code=4889056dd77f01... old=0x0
SLOT-NOW target=0x7ff8d1254260 value=0x0
```

`0x5eb6aec` is `mov qword ptr [rip + 0x17fd76d], rax` -> RVA `0x76b4260`, with
`rax=0`; it is part of the global initialiser at `0x5eb6a40`. Later stores in
the run (`0x29135ca`, `0x29135f3`, `0x2913480`, and the initialiser's other
stores) are adjacent wide zeroing that also leave the slot at `0`; every
`SLOT-NOW` reads `0x0`.

A byte-pattern scan of the whole `.text` for every RIP-relative memory operand
that resolves to RVA `0x76b4260` finds exactly two instructions:

```text
0x5eb6aec   mov qword ptr [rip + 0x17fd76d], rax   ; the initialiser store (rax=0)
0x5ebea22   mov rcx, qword ptr [rip + 0x17f5837]   ; the consumer load
```

No title instruction stores `0x40` to the slot. The populate site, if one
exists, is an indirect store or an external/provider write.

## At the crash the load reads 0

The run-25 handler saw the faulting AV and read the slot at that instant:

```text
SLOT-AV at=0x40 rip=0x7ff96018e250 target=0x7ff8d1254260 value=0x0
```

The stack return is title RVA `0x5ebea38`, i.e. the call at `0x5ebea33`; the
load at `0x5ebea22` read `0x0`. The crash context is `RCX=0x40 RDX=0x40
R8=0x3ffc0 R9=0xffffffffffffffc0` and `params write(1) address=0x40`.

## VCRUNTIME's memset produced the 0x40

`VCRUNTIME140.dll+0x1e250` is inside the memset that starts at `0x1e190`:

```text
0x1e190 mov rax, rcx              ; dest = 0
0x1e1a1 ...
0x1e204 vpbroadcastb zmm0, edx    ; value = 0
0x1e20a mov r9, rcx
0x1e20d and r9, 0x3f              ; rcx & 0x3f = 0
0x1e211 sub r9, 0x40              ; r9 = -0x40 (0xffffffffffffffc0)
0x1e215 sub rcx, r9               ; rcx = 0x40
0x1e218 sub rdx, r9               ; rdx = 0x40
0x1e21e add r8, r9                ; r8 = 0x40000 - 0x40 = 0x3ffc0
0x1e250 vmovdqa64 [rcx], zmm0     ; 64 bytes at 0x40 -> AV
```

So the call was `memset(0, 0, 0x40000)`; `0x40` and `RDX=0x40` are the
64-byte alignment of a null destination, and `R9=-0x40` is the alignment delta.
The two fault-context values are post-prologue, not the caller's arguments.

## The populate site: 0x2913480 stores a failed getter result

The slot is not merely uninitialised. It is the pointer field at `+0x10` of a
per-frame record: the 4-byte record is based at `0x76b4250` (field
`0x76b4260`), the 8-byte record at `0x76b42f0` (field `0x76b4300`). The exit
cleanup at `0x1d957b0` calls `0x2913410` for each record; `0x2913410` lazily
fills `+0x10`:

```text
0x2913437 cmp qword ptr [rsi + 0x10], 0
0x291343c jne 0x2913484
0x291346c mov rax, qword ptr [rsi]              ; record->object
0x291346f mov rax, qword ptr [rax + 8]
0x2913473 mov rcx, qword ptr [rax + 0x18]
0x2913477 mov rdx, qword ptr [rax + 0x20]
0x291347b call 0x4fd2940                        ; translate/get the pointer
0x2913480 mov qword ptr [rsi + 0x10], rax       ; <-- the populate store
```

Run 25 caught this store on the crashing thread:

```text
SLOT-WRITE #7 target=0x7ff8d1254260 at=0x7ff8d1254260
  rip=0x7ff8cc4b3480 game_scarlett_master.exe+0x2913480 old=0x0
  regs ... rax=0x0 rsi=0x7ff8d1254250 ...
```

`rsi + 0x10` is the watched slot and `rax = 0`, so the populate store wrote a
null result. The getter `0x4fd2940` first calls `0x4fd2980`, which returns
`[object+0x18]` when `[object+0x20]` is null, or the `[rdx]+0x58` virtual
result; `0x4fd2940` then maps that value through the address range
`0x9e1dad0`/`0x9e1dac8`/`0x9e1dac0`. The result was 0.

The record's other two fields were written just before by the same setup:
`SLOT-WRITE #5` at `0x29135ca` (`[rsi]`) and `#6` at `0x29135f3` (`[rsi+8]`),
both from `0x29134e0` (which calls `0xcc24a0` and `0x1647200`). The null is the
getter's result, not a missing store. The same `0x2913480` store populates
`0x76b4300` from the record at `0x76b42f0`; the watch was on the first slot,
and the code path is identical.

## Why the CRT/exit path at Game Init Frame 0

The title's Breakpad crash log (`cache\temp\run-*.crash.log`) records:

```text
Game Running Time: 0h:0m:0s
Game State: Game Init [T:173814079]
Frame: 0
```

The crashing thread is the loader's `title-main` thread (tid `0x2700`/9984),
which runs the title entry; the render/present thread is separate (tid 16436,
44 presents). The stack is `0x5ebea10 <- 0x5b82eb0 <- 0x5b82dd0 <- 0x2620a8b`,
i.e. the CRT exit path (`__scrt_common_main_seh` and its exit/cleanup) after
the title's `main` returned. The cleanup `0x1d957b0` re-populates the
per-frame records and tail-calls the destructor at `0x5ebea10`; the getter
returns 0; the destructor memsets the null pointer.

So the game's `main` returned during Game Init (Frame 0) and the CRT teardown
ran while the render thread was still presenting. The trigger for `main`
returning is not in this log; it is a separate question from the null field.

## The two arrays the cleanup expected

Run 23's crash diagnostic read the surrounding globals: `a=0x100`, `b=0x100`
(`0x76b41d8`/`0x76b41dc`, the `movsxd rax`/`movsxd r8` at `0x5ebea14`/
`0x5ebea1b`), `a*b*4 = 0x40000`, and the parallel pointer `0x76b4300 = 0x0`.
The routine at `0x5ebea10` clears two 256x256-element arrays (4-byte and
8-byte elements) through the two pointer slots; both pointers are null.

## Classification

- **Not a size mistaken for a pointer.** No title store writes `0x40`; the only
  store to the slot writes the getter result.
- **A failed lazy population.** The populate store at `0x2913480` ran and wrote
  `0`; the getter `0x4fd2940` returned 0. This is neither an uninitialised
  global nor an unproven allocation: the field was written, with a null result.
- **The next layer** is why `0x4fd2940` returns 0: the object fields at
  `+0x18`/`+0x20` or the `[rdx]+0x58` virtual call. The two 256x256 resources
  created immediately before the crash (`D3D12-RESOURCE ... width=256
  height=256 ... size=0x40000/0x80000`) are the likely owners.

This supersedes the object/value in
`2026-12-03-native-av-0x40-object.md`: RVA `0x76b4260`, value `0`, and the
`0x40` is VCRUNTIME's alignment of the null destination.

## Wall state

- No device removal; 44 presents; `draws=0`, `dispatches=30`, `skipped_views=4282`,
  `skipped_draws=0`.
- The depth-53 UAV stays skipped as a named deviation; slot 25 and the `0x31d50`
  phase guard are untouched.
- #88 stays open: this is a title shutdown memset, not the pipeline bind or a
  draw. The populate site is named (`0x2913480`, wrote 0 from the getter
  `0x4fd2940`); the next instruments are why `0x4fd2940` returns 0 and why the
  title's `main` returned at Game Init Frame 0. Both are follow-on.
