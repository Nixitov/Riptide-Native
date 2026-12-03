# #483: the per-frame getter returns 0 and the title exits at Game Init Frame 0

**Status:** investigating. This is the follow-on to #482 (merged `848d1e4`).

- Baseline run: 25.
- Report: `%TEMP%\opencode\riptide-wall-25\wall-report.md`
- Log: `%TEMP%\opencode\riptide-wall-25\stderr.log`
- Crash log: `%TEMP%\opencode\riptide-wall-25\cache\temp\run-20261203-153247-22216.crash.log`
- Dump: `%TEMP%\opencode\riptide-wall-25\cache\temp\99a3b748-357f-4147-94f7-26672d42565e.dmp`

## Live checklist

- [x] Populate store named (#482): `0x2913480` `mov [rsi+0x10], rax` writes `0x76b4260` (record `0x76b4250`) and `0x76b4300` (record `0x76b42f0`) with the getter result.
- [ ] Name the object and fields the getter reads: `[record]` -> object, `[object+8]`, `[object+8]+0x18`, `[object+8]+0x20`.
- [ ] Name the virtual method at `[[object+8]+0x20]+0x58` and its result.
- [ ] Name the mapping globals `0x9e1dad0` (base), `0x9e1dac8` (size), `0x9e1dac0` (offset) and the translation rule.
- [ ] Name the condition that makes the getter return 0.
- [ ] Explain why the title's `main` returned at Game Init / Frame 0 while the render thread was still presenting.
- [ ] Re-run the bounded harness with the field probe and record the result.
- [ ] Keep the depth-53 UAV skip, slot 25, identity, pack/profile and phase guard.

## Starting facts

From #482 / run 25:

```text
SLOT-WRITE #7 target=0x7ff8d1254260 at=0x7ff8d1254260
  rip=...+0x2913480 old=0x0  regs rax=0x0 rsi=0x7ff8d1254250
```

The crash log records:

```text
Game Running Time: 0h:0m:0s
Game State: Game Init [T:173814079]
Frame: 0
```

The crashing thread is the title entry thread (tid `0x2700`/9984); the render
thread (tid 16436) was still presenting 44 frames. The stack is
`0x5ebea10 <- 0x5b82eb0 <- 0x5b82dd0 <- 0x2620a8b` (CRT exit cleanup after
`main` returned).

## Getter shape

`0x2913410` lazily fills `record+0x10`:

```text
0x291346c mov rax, qword ptr [rsi]          ; record->object
0x291346f mov rax, qword ptr [rax + 8]
0x2913473 mov rcx, qword ptr [rax + 0x18]
0x2913477 mov rdx, qword ptr [rax + 0x20]
0x291347b call 0x4fd2940
0x2913480 mov qword ptr [rsi + 0x10], rax
```

`0x4fd2940` calls `0x4fd2980` (returns `rcx` when `rdx == 0`, else the
`[rdx]+0x58` virtual result) and maps the result through
`0x9e1dad0`/`0x9e1dac8`/`0x9e1dac0`.

No fix is applied here: the memset and the pointer are not patched.
