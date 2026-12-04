command: python tools/triage.test.py
date: 2026-12-04
host: Windows 11 x64; Python 3.14.5; no GPU and no title; offline
result: tools/triage.py reports run-124 as CPP-THROW com_error hr=0x8007000e and run-143u as CPP-THROW terminate at game_scarlett_master.exe+0x2219650, each after its last HLE line; 17 triage tests pass and exit 0.
title: CPP-THROW and terminate triage (#749, claim #778)

# CPP-THROW and terminate triage (#749, claim #778)

`tools/triage.py` now parses the loader's `CPP-THROW` records and the title's
terminate `int3`. The record fields are the ones printed by
`crates/riptide-loader/examples/run.rs:356-409`: the `#N at=... magic=...`
start line, `type=/pretty=/image=`, `words=[] first_module=`, the payload
(`com_error hr=`, `system_error`, or `scalar=`), and `frame N image` lines.
Every line uses the stable `CPP-THROW ` prefix; a detail line without a start
line becomes a stub record instead of being dropped.

The classifier records every HLE line (`BEHAVIOR`, `MISSING-*`, `D3D12-*`) in
log order. A throw is terminal when no HLE line follows it. A `BREAKPOINT` is a
terminate when it is the last HLE/throw/breakpoint event and no HLE line follows
it. The terminal throw names its payload HRESULT and the last HLE line before
it; the terminate names the title RVA and the last HLE line before the `int3`.
A terminal throw is checked before the existing MISSING/E_NOTIMPL wall verdicts,
so run 124's earlier `E_NOTIMPL` lines no longer hide the `_com_error`. A bare
terminal `int3` is checked after the wall verdicts, so an assert that follows a
real HLE `E_NOTIMPL` keeps the wall verdict. Removal verdicts remain first, and
the existing `exception:`, `missing calls:`, and downstream sections are
unchanged.

The JSON report gains `cpp_throw.records` and `cpp_throw.terminal`; the text
report gains a `cpp-throw:` block. No other verdict text changed.

## Fixtures

Run 124 is the `_com_error` `E_OUTOFMEMORY` wall recorded in
`docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1026`. The
frame images are the ones in that record; `object` and `throw_info` are
synthetic fixture addresses, not measured values.

```text
D3D12-DEVICE mode=real feature=12_0
D3D12-QUEUE created kind=0 (DIRECT)
D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 targets=1 topology=Triangle
MISSING-D3D12 Device.Unknown from game_scarlett_master.exe+0x12b981e -> E_NOTIMPL
MISSING-D3D12 Device.CreateStream from game_scarlett_master.exe+0x2479a87 -> E_NOTIMPL
MISSING-CALL D3D12!CreatePlacedResourceX from game_scarlett_master.exe+0x2474606 -> E_NOTIMPL
D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 cs=0xa17d7cdb90 bytes=3484 magic=[44,58,42,43] (DXBC) blake3=7f61193d2c0e5f22 node_mask=1
CPP-THROW #0 at=D3D12Core.dll+0x2fb060 magic=0x19930520 object=0x1000 throw_info=0x2000
CPP-THROW type=Some(".?AV_com_error@@") pretty=Some("_com_error") image=Some("D3D12Core.dll+0x2fb060")
CPP-THROW words=[0x1cc8007000e, 0x0, 0x2, 0x1000, 0x2000, 0x0] first_module=Some("d3d12.dll")
CPP-THROW com_error hr=0x8007000e
CPP-THROW frame 0 run.exe+0x3747
CPP-THROW frame 1 ntdll.dll+0xc9c5c
CPP-THROW frame 2 KERNELBASE.dll+0xc569a
CPP-THROW frame 3 ucrtbase.dll+0x55a9
CPP-THROW frame 4 d3d12.dll+0x187b
CPP-THROW frame 5 D3D12Core.dll+0x21980
CPP-THROW frame 6 D3D12Core.dll+0x7783
CPP-THROW frame 7 D3D12Core.dll+0xd896c
CPP-THROW frame 8 run.exe+0x92f44
CPP-THROW frame 9 run.exe+0x8d70f
CPP-THROW frame 10 riptide-image-2d3fbea0ca5034e7.dll+0xc468
```

Run 143u is the CPU-mirror terminate recorded on the research branch at
`upstream/research/483-pso-gap:docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md:1980`
(commit `f30b344`). That record gives the title RVA `0x2219650` and the last
HLE `D3D12-ALLOC2 size=2490368`; it does not give a `com_error` payload, so the
fixture does not invent an HRESULT. The RIP is the synthetic host address used
by the other triage fixtures.

```text
D3D12-DEVICE mode=real feature=12_0
D3D12-QUEUE created kind=0 (DIRECT)
D3D12-PSO graphics object=0x100 root=0x200 vs=3532 ps=3829 rtv=87 targets=1 topology=Triangle
D3D12-PSO graphics object=0x300 root=0x400 vs=0x500 ps=0x600 bytes=38248
D3D12-RESOURCE request va=0x10000000 dimension=1 width=4096 height=1
D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
BREAKPOINT rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650
```

Before the change, the two new tests failed on the old classification:

```text
FAIL: test_run_124_cpp_throw_outranks_an_earlier_notimpl_wall
AssertionError: 'E_NOTIMPL wall' == 'E_NOTIMPL wall'
FAIL: test_run_143u_terminate_int3_names_the_last_hle
AssertionError: 'unknown' == 'unknown'
```

## Exact output

```text
$ python tools/triage.py <run-124.log>
run: devices=1 queues=1
  PSO objects=1 failed=1 rebuilds=0
  stream: not present
first removal: not present
last calls: not present
non-zero HRESULTs: not present
missing calls:
  D3D12!CreatePlacedResourceX from game_scarlett_master.exe+0x2474606 -> E_NOTIMPL
exception: not present
cpp-throw: type=.?AV_com_error@@ image=D3D12Core.dll+0x2fb060 frames=11
  last HLE: D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 cs=0xa17d7cdb90 bytes=3484 magic=[44,58,42,43] (DXBC) blake3=7f61193d2c0e5f22 node_mask=1
verdict: CPP-THROW com_error hr=0x8007000e after D3D12-PSO compute failed hr=0x8007000e root=0x2516216f9c0 cs=0xa17d7cdb90 bytes=3484 magic=[44,58,42,43] (DXBC) blake3=7f61193d2c0e5f22 node_mask=1
exit=0
```

```text
$ python tools/triage.py <run-143u.log>
run: devices=1 queues=1
  PSO objects=2 failed=0 rebuilds=0
  stream: not present
first removal: not present
last calls: not present
non-zero HRESULTs: not present
exception: rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650
cpp-throw: not present
  terminate: int3 rip=0x7ff8cb2971fb game_scarlett_master.exe+0x2219650
  last HLE: D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
verdict: CPP-THROW terminate at=game_scarlett_master.exe+0x2219650 rip=0x7ff8cb2971fb after D3D12-ALLOC2 size=2490368 alignment=65536 dimension=3 width=960 height=540 format=42 layout=0x102 flags=0x300004
exit=0
```

## Tests

```text
$ python tools/triage.test.py
.................
----------------------------------------------------------------------
Ran 17 tests in 1.123s

OK
$ echo $LASTEXITCODE
0
```

`tools/run-wall.test.py` still reads the existing `E_NOTIMPL wall`,
`assert-after-removal`, and `unknown` verdicts:

```text
$ python tools/run-wall.test.py
..........
----------------------------------------------------------------------
Ran 10 tests in 4.094s

OK
exit=0
```
