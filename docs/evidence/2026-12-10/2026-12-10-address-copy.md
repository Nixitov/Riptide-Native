# Address-copy (one host copy per console address): measured split and first result

Date: 2026-12-10. Commits `01ace894` (feature, default off),
`9d4624c7`+ this note. Analysis only for the split; no extra game run.

## Split of overlapped backings at the guard (screen-lazy-b, frame 1432)

59 561 placements parsed in order (eager `backing`, lazy `deferred`/`created`).

| rule | backings | bytes | buffer | texture | target |
|---|---|---|---|---|---|
| a same VA + same desc | 9 | 1.5 MB | 1.5 MB | 0 | 0 |
| b same VA, diff desc | 1 300 | 766 MB | 124 MB | 251 MB | 390 MB |
| c partial overlap, diff VA | 24 754 | 4.69 GB | 647 MB | 2.53 GB | 1.51 GB |

Case (a) is already served by `existing_placement`; the lever is (b)+(c):
retire the older backing when a newer placement overlaps its range.

## Implementation (`RIPTIDE_ADDRESS_COPY=1`, default off)

- `retire_overlapped_on_placement` (d3d12_xs.rs ~35340): on every committed
  placement, retire older title-owned backings whose range overlaps the new
  range, through the existing two-submit aging queue (release waits for the
  last submit that used them). 
- Buffer borrow: `buffer_cover_for`/`buffer_cover_offset` (~35390) gives a
  buffer placement inside an older buffer a wrapper over the owner's host at
  `owner.gpu + (va - owner.title)`; `HOST_REFS` (`share_host`/`release_host_share`,
  ~33220, ~36935) keeps the host until the last wrapper goes. Tests in
  `address_copy_tests` (~35760).
- Retired host references: `resource_at`/`resource_containing*`/
  `resource_for_console_gpu`/`resource_covering_gpu` redirect to
  `newest_covering*` (never revive); `host_view_resource`/placed views use
  `redirect_decision`: outside recording revive, inside recording substitute the
  newest at VA or a null view (`REVIVED_IN_LIST`), removing the screen-long-e
  revival-during-recording crash. Counters `ADDRESS-COPY
  reused/retired/retired_bytes/newest_redirects/revived_in_list`.

## A/B (`screen-long-f` env, STOP 2400, dumps every 100)

Reports every 60 frames; 1020 is nearest to 1000 (no 1400/2000 report reached).

| run | 600 live/VRAM | 1020 | 1320 | last | guard/crash |
|---|---|---|---|---|---|
| A off | 6.10/6.70 GB | 6.68/7.35 | 7.76/8.47 | 1322 | crashed at 1322, no guard (C++ `0xe06d7363`) |
| B both | — | — | — | <60 | **crashed before frame 60**: 7 retirements, 0 reused, `ERASE-FAULT node=0xffffffff00000000`, title `+0x2474400`; minidump kept |

B counters never printed (no CPU-PROFILE). B dumps: none. A dump files from
earlier runs were cleared before B; none produced.

**Result:** the split says retire-on-overlap targets ~5.4 GB, but retiring a
backing at placement time in this code triggers the title's resource-erase path
before frame 60. The switch stays default off. Next step: defer the actual
retire/erase to after the placement's own submit (LARP `host::retire` per-list
`HeldResource`), rather than clearing cells synchronously at creation.

## 2026-12-10 (later): what the faults actually were, and the fix

Runs at `7156ac15` (side-table state, no `bits` writes).

- `screen-addr-a3` (both flags off, control): 600 → 6.10/6.70 GB,
  1020 → 6.64/7.31, 1380 → 7.76/8.47; `VRAM-GUARD` at 1490.
- `screen-addr-b2` (both on): fault before frame 60 at title `+0x2474400`
  (`mov eax,[rdi+r9]`), the title's own lazy table resolve. Dump: `r9` = table
  base, `rdx` = index word `0xd9ee0410`, table read at base + index*8. The
  earlier `screen-addr-b` dump is the same instruction with a different index
  (`0xda050410`): the index is not our `bits` residue, and the site is reached
  with a table base our change left behind.
- `screen-addr-iso` (address copy only, lazy off, 500 s): fault at 6 s in
  **our** `list_targets` → `D3D12Core!OMSetRenderTargets` → `nvwgf2umx`
  `mov rdx,[rax]` with `rax=0`: a bound render-target cell named nothing.
  `note_shadow_cell` records every view cell in `NamedCells`, and
  `retire_title_backing` nulled that cell (`null_cell_words`) and dropped the
  view in the placement path; the title still binds it.

Fix, `b58f3335`: retirement only marks the wrapper for redirection. The
destructive part (drop views, null cells, clear `host`, release) runs at the
submit boundary, and only when no recorded cell still holds the host's
descriptor (`still_named_in`); otherwise the item waits at the next boundary.
Unit test: a cell the title has not rewritten keeps the host, a rewritten one
frees it. Gates: 838 tests debug+release, clippy, fmt.

- `screen-addr-b3` (both on, `b58f3335`, 2400 s): **no fault**, frame 921.
  600 → 5.95/6.53 GB, 840 → 7.01/7.65; `retired=589`,
  `retired_bytes=1.28 GB`, `reused=0`, `newest_redirects=0`,
  `revived_in_list=418`. But 404 480 `retire-deferred` retries (589 items ×
  ~686 boundaries) and a 678 ms frame spike: the title's persistent views
  keep naming the retired copy, so the bytes are held, not saved.

**Conclusion.** Retiring a copy that a persistent descriptor names cannot free
anything, and re-creating it breaks descriptor stability. The oracle's rule is
the opposite: the copy belongs to the console range, and a re-placement finds
the same host resource (`shadow.rs:3421-3434`, `lookup:4495`; note §2). Next
slice is takeover at the same VA (`reusable_existing`, note §5.4/A), not
retirement. Address copy stays default off.

## 2026-12-10 (third pass): retire = redirect, free after the fence

Per the review: LARP's cells hold records and the host view is made from the
record at bind time (`descriptor.rs:185-206`), so a dead copy is never reachable
from a cell. Ours wrote host bytes into cells, so retirement waited for cells to
stop naming the host; b3 showed that never happens (404 480 retries, 1.28 GB
held). Implemented (`f14e505f`, `b389b713`, `a7a0ca50`, `6b0c6920`):

- `note_retired_words` records every cell that names the host and its console
  home; `redirect_retired_words` moves those bytes to the newest resource at the
  same address (VA in dwords 0/1, offset kept) at mirror and translate time;
  only a range with no live backing stays null. Words are marked retired at
  *retirement*, not release, and the mirror generation is bumped so an
  unchanged title table is re-mirrored.
- CPU views are rebuilt on the newest backing at release from the description
  each RTV/DSV handle was created with (`view_descs`, `depth_resources`).
- Release runs at present, after the frame's fence, and no longer consults
  title cells. Title-owned cells are never written at release (an all-zero DSV
  is an invalid call). Tests: verbatim-cell redirect keeps the offset; a CPU
  view on a retired host targets the newest backing. 839 tests, clippy, fmt.

Runs (both flags on, 2400 s): `screen-addr-b4`, `b5`, `b6`, `b7`. All remove the
device with `DXGI_ERROR_INVALID_CALL` before any CPU-PROFILE report:

| run | frame/presents | where raised |
|---|---|---|
| b4 | 1 / 0 | removal stack frame 11 `refresh_constant_uploads` (release at submit entry) |
| b5 | 1 / 0 | same |
| b6 | 1 / 0 | same (words retired at retirement) |
| b7 | 2 / 2 | frame 11 `queue_present_x` (release at present) |

b7 also logs `DESC-SRV-UPLOAD graphics table staging map failed hr=0x887a0005`
after the removal. The first freed backing in each run is the 4 MB target at
`0xd579e0000` (`gpu=0x0`, two recorded cells, no RTV map entry).

**State:** redirection and view rebuild are in and unit-tested; the free itself
still invalidates the device. The remaining question is why releasing that host
is an invalid call: its cells were not written by us, and the removal is raised
on the same call as our release. Next step is a release self-check (skip and
log a host already released, and log refcount/host identity) before any further
structural change. No B4 numbers exist: no run reached a CPU-PROFILE.

## Probe (`538a36ed`): `RIPTIDE_RELEASE_PROBE=1`

`screen-addr-eager` (address copy on, lazy off, 600 s): still
`DXGI_ERROR_INVALID_CALL` at frame 2, presents=2, removal stack frame 11
`queue_present_x+0x3002` (our release call). No refusal fired: no null, shared,
twin or already-released host. Every probe prints `refs=2` — one reference
before our AddRef, i.e. ours alone — so each release destroys the backing.
`title-superseded-release` reached n=16 across 15 hosts from 4 MB down to
61 KB, all with the same count. The invalid call is therefore not a double
release or a borrowed/twin host; the next step is to stamp each item with the
submit/fence value current at retirement and release only once that value is
observably complete, and to release before Present's readback copy rather than
after it.

## Debug layer (`RIPTIDE_D3D12_DEBUG=1`)

`screen-addr-dbg` (address copy on, lazy off, stop at 60): the layer names the
removal. Unique to this run: `id=42 ID3D12Device::CreateRenderTargetView: A
RenderTargetView cannot be created of a Resource that did not specify the
RENDER_TARGET MiscFlag`, immediately before `RemoveDevice`
(`DXGI_ERROR_INVALID_CALL`). It comes from `redirect_views_naming`: the newest
backing at a retired console address can be another kind (flags `0x300000`).

Control `screen-addr-dbg0` (both flags off): same `id=527/709/822/1003/645`
messages, **no removal** — pre-existing, not this regression.

Fix `e0d109c3`: a rebuilt RTV requires `ALLOW_RENDER_TARGET`, a DSV
`ALLOW_DEPTH_STENCIL`; otherwise the old host is kept and counted
(`retire-view-incompatible`). Red test covers both directions.

`screen-addr-b8` (both flags on, 2400 s): no invalid call. Reports 60 and 120:
live 375/379 MB, VRAM 572/585 MB, `retired=13`, `retired_bytes=92 MB`,
`releases=8`, `incompatible=8`, `revived_in_list=118/238`. Ends at frame 158,
presents=157, `DXGI_ERROR_DEVICE_HUNG` from the submit wait — a new class
(GPU-side), not the API misuse. Next: find which redirected or freed
descriptor the hung submit read; `revived_in_list` at 118 by frame 60 is the
first number to drive down.

## Offline release scheduler (`50d8b356`) and WARP (`bf1fec5e`)

`hle/release_scheduler.rs` is pure bookkeeping over opaque queue/list/host ids:
a host is named by each list that recorded a reference until that list is
submitted and the submission's real fence value on its queue is observed
completed; reset-unsubmitted lists keep naming; internal copies/readbacks are
submissions; nothing is releasable until a fence value has been observed (fail
closed). Wired: `stamp_use` and the table mirror name hosts for the current
list, `wait_for_submit` records lists and the completed value, and title-owned
retirement items leave the submit-count aging and are released only when
`releasable(host)`. Eight scheduler tests cover the requested cases. 850 tests,
clippy, fmt.

WARP: `RIPTIDE_D3D12_REAL=0` is a stub (`d3d12_xs.rs:43814-43819`,
`mode=instrument`), not WARP. `RIPTIDE_D3D12_WARP=1` creates the device on
`IDXGIFactory4::EnumWarpAdapter` (slot 26, Factory4 by QueryInterface from
Factory1: `CreateDXGIFactory1` refuses the Factory4 IID). The WARP control run
crashed before device creation in the title's own account/erase machinery
(`INSERT-FAULT ... foreign=true`, garbage container vtable) — the boot path
differs when `-RealDevice` is absent, so no WARP comparison data yet. No
real-GPU run was made.

### `-Warp` (`4d14844f`)

`tools/run-bounded.ps1 -Warp` sets `RIPTIDE_D3D12_REAL=1` with the same
arguments and `RIPTIDE_D3D12_WARP=1`, requires the native pack, records
`warp=True`, and restores both variables. At device creation the loader asks
Factory4 for the WARP adapter even on the real boot path, logs
`D3D12-DEVICE adapter_desc="..." vendor=0x1414`, and refuses with
`WARP-ASSERT FAILED` unless VendorId is 0x1414 (`adapter_is_warp` unit test).
A released host seen at `stamp_use`, the table mirror, `OMSetRenderTargets`, or
a submitted list's target logs `D3D12-RELEASE-VIOLATION`.

Two `-Warp` attempts (control flags off, `warp=True`, debug layer, STOP 200)
both crashed during boot in the title's own account/erase machinery
(`INSERT-FAULT ... foreign=true`, `AV-CONTAINER` with a garbage vtable) before
`D3D12-DEVICE` was reached, so there is no adapter line and no frame. The same
failure occurred earlier with the instrument boot path, so it is a boot-path
problem, not WARP. No WARP pair data and no real-GPU run.

### Discriminating runs (2026-12-10, later)

- HEAD default path, debug off, STOP 100, `-RealDevice`: boots to frame 100
  twice; also boots with `RIPTIDE_D3D12_WARP=0` and with a `warp-*` cache name.
- `RIPTIDE_D3D12_WARP=1`: crashes 4/4 during the title's account insert, before
  any D3D12 call (`BEHAVIOR calls=0`), with no `D3D12-DEVICE` or `adapter_desc`
  line: no WARP code has executed, so the correlation is not causal.
- Found and fixed while checking the path (`bedc5041`): `IDXGIAdapter::GetDesc`
  is slot 8, not 9. Slot 9 is `CheckInterfaceSupport`, which takes a third
  argument; calling it with two writes through an uninitialized register and
  corrupts the heap. Named slot constants plus a red test now pin 8 and 26.
  852 tests.
- The boot crash persists with WARP=1 after that fix. It is in the loader's
  account-insert hook, not in the device path; next step is to instrument that
  hook, not to guess at WARP.

No run with ADDRESS_COPY or retirement on the real GPU.

### Answer: the slot-9 call and the WARP variable

- Slot 9 was introduced with `adapter_desc` in `4d14844f`, reachable only when
  `warp_device_enabled()`. The default path reads `DXGI_ADAPTER_DESC1` through
  slot 10 (`remember_vram_adapter`, d3d12_xs.rs:17885 and the two probe sites).
  No default-path run since `df1f25ce` carried that corruption; the WARP
  attempts crashed before the device, so the slot-9 call never even ran.
- `RIPTIDE_D3D12_WARP` has exactly one reader (`warp_device_enabled`,
  d3d12_xs.rs:43972); no prefix env scans, no env-derived fingerprint or hash.
  Instrumented (`8a0c957b`): `ENV-FINGERPRINT vars/hash` at startup and the
  insert fault's target region. Same run with and without the variable:
  default 108 vars boots to frame 100; WARP 109 vars crashes with
  `INSERT-FAULT ... begin=0 end=0 foreign=true target=0x19811d30000
  region=0x4000 off=0x2f8`: a write into an *uncommitted* page of a 16 KiB
  private allocation, into a container whose header is still zero.

So the variable is causal through the environment block layout alone, and it
exposes a title-side insert into an uninitialized account container. The fix
belongs in the account hook that must initialise that container before the
insert, with a red test over the two environment sizes; not in WARP.

### HOOK-ORDER follow-up

Instrumented the hook dispatcher (`ce237b2e`, `82d69efe`, `a91ce680`) to log
index/name/tid/title-caller for every hit, and always for the account sites
(acct-tracker/row/init 34-36, ui/row/vfs 45-49, user/insert/record 55-70).

- Default run: 400+ hook hits from the first filter-register breakpoint on and
  reaches frame 100; the account hooks never fire in it either (the auto-sign-in
  path skips them).
- WARP run: **no hook hit at all** before the crash. The failing run diverges
  before the first hooked site, so the account init/insert ordering in our hooks
  is not where the difference lives.

There is therefore no grounded fix yet: the cause sits in the pre-hook boot of
the title (or the loader's own early path), exposing an uninitialized container
insert (write at region+0x2f8, header begin=end=0). Next: symbolize the failing
run's fault RIP (frame 0) and log the title's first calls before the hooks are
installed; a patch now would be a guess. No WARP pair, and no ADDRESS_COPY or
retirement run on the real GPU.

### The environment-size theory is dead

`a34e6b83`: the WARP request now travels as `<cache>\warp.flag` (the runner
reads it before boot and forces the adapter); `run-bounded -Warp` adds and
removes no environment variable. `run-env.txt` records `warp=True (flag file)`.

`warp-flag` run: `ENV-FINGERPRINT vars=108 hash=085c8b9eaabe0ee6` — identical to
the passing default run — yet WARP still crashes in the same place
(`INSERT-FAULT`, no `D3D12-DEVICE`, no frame, debug dump written at +0x1efc57).
So the crash is caused by the WARP request/code path, not by the environment
block size: the extra variable earlier merely correlated because the WARP code
never ran when the request was absent. Next: step-log `warp_adapter()` (after
Factory4 QI, after EnumWarpAdapter, after GetDesc, before/after
D3D12CreateDevice) to find the call that corrupts; the WARP pair stays blocked
until then.

### WARP unblocked (`c6c9423f`): slot 27, verified against dxgi1_4.h

`EnumWarpAdapter` is IDXGIFactory4 slot 27 (26 is `EnumAdapterByLuid`); the SDK
header `Windows Kits\10\Include\10.0.26100.0\shared\dxgi1_4.h` confirms the
order and the constant test pins 27.

WARP pair (`-Warp` flag file, debug layer in both, STOP 200, vars=108 both):

| run | frames | end | adapter |
|---|---|---|---|
| control | 200 | STOP-AT-FRAME | "Microsoft Basic Render Driver" vendor=0x1414 |
| B | 60 report, 109 | `DXGI_ERROR_INVALID_CALL` frame=109 | same |

B-only debug error (verbatim): `id=38 ID3D12Device::CreateRenderTargetView: The
Format (0x1c, R8G8B8A8_UNORM) is invalid when creating a View; it is not a fully
qualified format within the same family as the Format of the Resource (0x2,
R32G32B32A32_FLOAT)`, then `id=232 RemoveDevice`.

Scheduler: 6 released (`title-superseded-release`), 0 held, 7
`release-refused reason=already-released`, 8 `retire-view-incompatible`, 8
`retire-deferred`, and **18 `D3D12-RELEASE-VIOLATION`**, all `site=stamp_use`:
a wrapper still reaches a host after its release. The release is not safe yet;
next fix the format check in the view rebuild and the stale wrapper->host at
`stamp_use`.

### Fixes `36f96442`, `bb3753e8` and the WARP acceptance pair

- View rebuild requires the view format to equal the newest host format
  (id=38); refused views keep the old host.
- Release marks every wrapper mapping the host retired and clears it
  (`unmap_host_everywhere`); one retirement per host (`retire-duplicate`).
- A new host at a reused COM address clears the released flag (`mark_live_host`),
  which removed the control run's false violations (416).

Pair (`-Warp`, debug in both, STOP 200, vars=108): control 200, B 200; adapter
`Microsoft Basic Render Driver` vendor=0x1414 in both. B: released 6, violations
0, error ids identical to control (646, 527, 822) — no B-only error. Acceptance
met at 200.

Longer B (STOP 600): `DXGI_ERROR_INVALID_CALL` at frame 494, presents 493;
zero violations, 6 released, no new debug error id (only 646/527/822). So the
descriptor-use-after-release class is gone at this length; a different invalid
call remains around frame 494, unnamed by the debug layer. Next: capture the
last submit/call before 494 (list close and fence-watch path).

### 494 is not reproducible; both 600 runs pass (`f486d3b5`)

- WARP control, STOP 600, debug on: frame 600, `STOP-AT-FRAME`, ids 646/527/822.
- WARP B, STOP 600, debug + DRED on: frame 600 (presents 600),
  `title-superseded-release=6`, `RELEASE-VIOLATION=0`, ids 646/527/822 — the
  same set as control (no B-only error), no `DEVICE-REMOVED`, no crash.
- A 128-call ring (`CALL-RING`) is now dumped on removal, plus DRED breadcrumbs;
  it saw nothing because this run did not remove. The earlier 494 removal is
  therefore B-specific but not reproducible (timing/WARP); keep DRED and the
  ring in place for the next occurrence.

Acceptance for the release path at 600: B matches control, zero
`D3D12-RELEASE-VIOLATION`, released > 0 (6), no B-only debug error.

### WARP 1500: streaming phase (debug off, DRED + ring on)

Both runs `STOP-AT-FRAME` at 1500 with present 1500; no guard, no removal, no
B-only debug messages (debug layer off in both).

| live GB @600/@1020/@1380 | VRAM GB | wall |
|---|---|---|
| control 5.63 / 6.00 / 6.63 | 6.69 / 7.55 / 8.88 | 38 ms/frame |
| B 5.25 / 5.46 / 6.06 | 6.31 / 6.93 / 8.20 | 38 ms/frame |

B: `retired=561`, `retired_bytes=1.05 GB`, `reused=0`, `newest_redirects=1`,
`revived_in_list=484`; released 6 hosts, 12.4 MB; zero violations, refusals,
duplicates. The other 555 are held because the view rebuild refuses (a
`retire-deferred`/incompatible item retries every release pass: thousands of
retry lines, only the first 8 and every 1024th logged).

So the measured 0.38-0.57 GB live and 0.38-0.68 GB VRAM saving is almost all
lazy backing, not release: the release itself frees ~12 MB. The 1.05 GB marked
for retirement is still live. The next lever for the streaming phase is making
those views rebuildable (or the retirement independent of them), not more runs.

### Nulling unrebuilt views is unsafe (3934f4a1, reverted in 4f2e205d)

WARP B, 1500, debug off: device removed at frame 3, presents 2,
DXGI_ERROR_DEVICE_REMOVED from submit, right after 10 releases and 4
etire-view-nulled groups. RETIRED-VIEW-BOUND=0 (no new bind) and
RELEASE-VIOLATION=0, so the reader was a command list recorded before the
elease: it reads the descriptor heap at execution and finds the zeroed RTV.
Nulling must wait until no list that may bind the handle can run, i.e. per-view
last-use tracking (record the handle against the list at bind, null after that
list is submitted and its fence completes). Hold policy restored; 855 tests.


### View/bind stamping and the 1500 pair (abbc0a45)

Depth binds (OMSetRenderTargets) and every injected ResourceBarrier now name the
host for the current list (stamp_host/stamp_host_for_view); RTV binds and ClearRTV
already did via stamp_use. Nulling of unrebuilt views stays reverted (the frame-3
removal). Pair on WARP, debug off, DRED on, STOP 1500:

| live GB @600/@1020/@1380 | VRAM GB | wall |
|---|---|---|
| control 5.63/6.04/6.63 | 6.69/7.61/8.89 | 37.6 ms/frame |
| B 5.25/5.55/6.21 | 6.30/7.07/8.45 | 44.1 ms/frame |

Both STOP-AT-FRAME 1500, no guard, no removal. B: 6 released, 0
D3D12-RELEASE-VIOLATION, 20 retire-view-incompatible (held),
D3D12-RETIRED-VIEW-BOUND 0. Saving 0.38-0.49 GB live, 0.39-0.54 GB VRAM,
all from lazy backing; release still frees ~12 MB because the views are held.


### RIPTIDE_RETIRE_NULL_VIEWS=1 on WARP (337b7f62)

B, 1500, debug off: title crash at frame ~240 after 12 releases and 8
retire-view-nulled groups. D3D12-RETIRED-VIEW-BOUND=9: the title does rebind
nulled streaming RTVs, and binding the null view kills it. RELEASE-VIOLATION=0.
The switch stays default off. Nulling a persistent view cannot be made safe by
host-level last-use alone: the handle itself is rebound. The 4.69 GB class must
be reclaimed by never creating the duplicate (address-keyed copy / takeover),
not by releasing one of two copies.


### Bind-time revival (eba89732) and the WARP attempt

A retired RTV/DSV handle bound again now recreates its host from the recorded
ViewDesc.resource, rebuilds the view into the same CPU handle and names it for
the list. WARP B 1500 with RIPTIDE_RETIRE_NULL_VIEWS=1: title crash before the
first frame report; 11 releases, 5 retire-view-nulled groups, but
D3D12-REVIVED-AT-BIND=0 and D3D12-RETIRED-VIEW-BOUND=0 (no handle was
rebound), so the crash follows the host release itself: a reference the
scheduler did not see remains. Switch stays default off; the next work is to
find that reference (dump the call ring on title crash, not only on device
removal) before another nulling attempt.


### GBV names the missing stamp; the next crash is not a destroyed resource

GBV id=921: an ID3D12Resource (0x...B90, lazily created 33 MB at
 xd5cd70000) 'referenced in a command list was deleted prior to executing the
command list'. Root cause: OMSetRenderTargets/root binds ran before
CURRENT_LIST was set, so the list never named the host; stamping now uses the
list object itself (60da640a), and the shader-visible cells are nulled with the
switch (1faa3977). Re-run: id=921 count 0. The run still crashes at frame 23
fter OMSetRenderTargets -> ExecuteCommandLists, with no GBV message and no new
debug error id (only the pre-existing 646/527/822), so it is no longer a
destroyed-resource read; a CPU-side nulling race or a null RTV still in a
ecorded list is the remaining suspect. Switch stays off; no 1500 numbers.


### Frame-23 dump, title-shadow writes, and the stale pack

Dump: d3d10warp!UMDevice::CreateRenderTargetView12+0x15e (mov [rbx],rax,
bx=0) <- D3D12Core!CDevice::CreateRenderTargetView <-
un!revive_view_at_bind <- un!list_targets. Revival passed the format/flag gate
and WARP still null-stored, so revival on WARP is not usable as-is.

Audit: write_null_view zeroed the title-visible shadow cell when
start != host_start (14501), and revive copied into it. Fixed in cce272c0:
etirement uses write_null_view_with(..., false) (host cell only, red test with
two buffers), and revive no longer writes the shadow.

Default control after 60da640a: WARP 1500, STOP-AT-FRAME, live 6.63 GB at 1380 �
no regression.

The next B run did not reach the release: NATIVE-PACK STALE FINGERPRINT`n(pack-new-16.hsh, sidecar mismatch), every SHADER-PREPARE failed and the run
timed out at load. The nulling switch stays off.


### WARP measurements are unrepresentative (correction)

Every WARP run before warpR read the pack as stale: all of them reported
NATIVE-PACK STALE FINGERPRINT (device caps: wave lanes 0, 802,815-cell
shader-visible heap) and 50k-84k (later 168k) 
ot in the pack lines, so almost
no draws ran. Their 1500 passes, live/VRAM numbers and release counts do not
represent the real workload and must not be used as measurements.

6297518 accepts the pack on WARP-requested runs when only the caps tail
differs (NATIVE-PACK accepted-for-warp, red test; real adapters still
reject), and logs the heap clamp (802,816 vs the pack's 999,999). With the pack
accepted the WARP control and B at 1500 still show 168,370 
ot in the pack`nlines: the pack does not contain this title build's containers, so coverage is
still not the real workload. Control live 6.63 / VRAM 8.85 GB at 1380; B
(ADDRESS_COPY+LAZY) 6.23 / 8.45, 6 released, 0 violations, 19 incompatible.
No B with RETIRE_NULL_VIEWS: its revive path crashes inside WARP's
CreateRenderTargetView12, and the workload would be unrepresentative anyway.
A pack rebuilt for this build is required before WARP can measure the release.


### WARP coverage is a capture problem, not a caps problem

The lookup key has no device caps: 	ranslated() keys on stage, container, the
node-mask default and 
ative_pack_flags (native_pack.rs:230-283); the
fingerprint is checked only when the pack loads (native_pack.rs:162). After
6297518 accepted the pack on WARP: 0 has no translation, 86,874 is not in
the translation pack � absent entries, not caps.

A WARP control 600 with RIPTIDE_SHADER_DUMP captured 11,314 containers
(187.6 MB) under C:\\Users\\Nix\\AppData\\Local\\Temp\\opencode\\warp-dump-1. The
pack build is deferred: --merge-manifest rows need <container> <node_mask>
<flags>, and the dump line records only the container and a mask-0/flags-0 key.
Building with guessed flags would key entries the runtime never asks for. Next:
emit the mask/flags actually requested at the prepare site in the dump line,
redump, then 
ative_pack --merge-manifest into pack-warp-1.hsh and rerun the
control (target: misses near the real-GPU count). No real-GPU run while the user
is away; WARP only.


### pack-warp-1: built, loaded, still misses every key

Manifest from the exact lookup inputs (	ranslated() writes <hash>.bin +
<path>\\t<mask>\\t<flags> while RIPTIDE_SHADER_DUMP is set): 7,965 rows.

ative_pack --merge-manifest with RIPTIDE_PACK_CAPS=warp (vendor 0x1414,
wave 0) merged 5,898, failed 2,066 (SHADER-HOP volatile hop), and wrote
pack-warp-1.hsh (322 MB).

WARP control 600 with it: loaded as ccepted-for-warp (built caps
3f420f�, device caps ff3f0c�), pointer 600 presents, adapter Microsoft
Basic Render Driver, and **63,389 misses over 7,965 distinct keys � exactly the
dumped set, zero matches**. So the merge's key/profile does not equal the
runtime's derivation; the next check is 
ative_pack --keys on the manifest
versus NATIVE-PACK runtime key=� (RIPTIDE_KEY_LOG=1) for one container.
No real-GPU run.


### Key fix works; the WARP pack still faults the device (heap clamp)

The pack key embeds the translator fingerprint (roots.rs:18-22), so the same
Cs container keyed three ways: runtime 000297e9, packer 32-lane 20cb6fa7,
packer warp 43585f85.  f7be316 derives the lookup key with the pack's sidecar
fingerprint (native_pack_key_with); packer unchanged, pack-new-16 keys
byte-identical.

WARP control 600 with pack-warp-1: distinct misses 7,965 -> 5,362 (2,603
now found), total 59,550, no has no translation; but DEVICE_REMOVED
(0x887a0005) at frame 410 from fence-watch. Flags off, so this is the
pack/shaders, not the release path. Suspect: the pack was translated with
VICTORY_VIEW_HEAP_LIMIT=999999 while the WARP heap holds 802,816 slots, so
the baked clamp index can point past the heap. Next: build pack-warp-2 with
VICTORY_VIEW_HEAP_LIMIT=802815 (pack + run), which also changes the
fingerprint prefix on both sides. Stopped after the removal.


### WARP bench: the wave width is 4, not 0

pack-warp-2 (VICTORY_VIEW_HEAP_LIMIT=802815 in pack and run, fingerprint
verified) still removed the device at frame 404. GBV named it: id=622
ID3D12Device::CreateComputeShader: Shader wants wave lane count of 64 but
maximum wave lane count for device is 4. To check for support, check device
caps via CheckFeatureSupport() � WARP's wave width is 4, while
`RIPTIDE_PACK_CAPS=warp used max=0 and the translator emitted a 64-lane
equirement. The heap clamp was not the cause (same removal before and after
802815).

Next: caps_profile(warp) must be endor 0x1414, max 4, and the loader must
apply that same profile when the created adapter is WARP, so pack and runtime
keys agree; rebuild pack-warp-3 and rerun the control. The descriptor pair
(RIPTIDE_DESC_RECORDS=1) waits for a clean bench. No real-GPU runs.


### WARP cannot run the wave programs: width 4 is below the translator's floor

The translator folds console wave64 COMPUTE to wave32 only (old.rs:1-4,
1552-1560: stage == Cs && native.wave64); there is no 4-lane path. WARP
reports WaveLaneCountMax 4, so any translated shader that declares a wave
width (wave64-folded compute or native wave intrinsics) fails
CreateComputeShader/CreateShader with id=622 and the title then faults.
pack-warp-2's removal at frame 404 is therefore a WARP capability limit, not
	he heap, pack keys or the release path.

Options, in order of safety: (a) on WARP, skip compute PSOs whose creation
ails with the wave-size error (draws and the release/descriptor paths still
un; buffers those passes would write stay stale, so visuals/frame logic may
diverge); (b) add a 4-lane fold (new translator work, high risk); (c) keep
WARP for unit/integration paths that do not use a pack. The bench cannot be
declared representative until (a) or (b) exists; no further runs were made.


### WARP bench is green (pack-warp-2 + WARP-SKIP)

Recipe (WARP only, environment identical to a default real run):
- pack: C:\\Users\\Nix\\AppData\\Local\\Temp\\opencode\\pack-warp-2.hsh`n- env: RIPTIDE_NATIVE_PACK=<pack> VICTORY_VIEW_HEAP_LIMIT=802815`n- launch: 	ools\\run-bounded.ps1 -Exe <game> -Cache <dir> -Warp`n- the flag file <cache>\\warp.flag plus the env carries the request; the loader
  asserts the adapter is vendor 0x1414 and sets HOST_IS_WARP only then.
- on WARP, compute entries are returned as pack misses (WARP-SKIP) because the
  translator floor is wave32 and WARP's WaveLaneCountMax is 4; graphics,
  binds, barriers, descriptors and releases are still exercised.

Results: control 600 frames, no removal/crash, 62,857 misses over 8,659
distinct keys, 5,407 WARP-SKIP log lines. GBV 150: clean apart from the known
646 x1, 527 x8, 822 x2.

The descriptor slice-2 pair was not run: 1508b83b contains the key fix but

ot the WARP-SKIP commit, and cherry-picking e2b063c conflicts in the same
PSO/lookup code. The helper's two commits need to land on the bench branch
(or vice versa) before the pair; no hand resolution was attempted.


### Descriptor slice-2 pair on the WARP bench

Both runs at 4de4255a, pack-warp-2, VICTORY_VIEW_HEAP_LIMIT=802815, WARP,
STOP 600, debug off.

| run | frames | end | misses |
|---|---|---|---|
| control | 600 | STOP-AT-FRAME | 62,857 |
| records | 600 | STOP-AT-FRAME | 62,857 |

The records run logs the counter line ten times (once per 60 frames), every
field zero: DESC-RECORD resolves=0 cache_hits=0 rebuilds=0 stale=0 window=0
ns=0; there is no D3D12-RECORD refused line and the env reached the process
(RIPTIDE_DESC_RECORDS=1, RIPTIDE_DESC_WINDOW=0). So slice 2 is present but
inactive on this path: nothing increments those counters during the 600
frames. The GBV pair was not run because it would only re-measure the bench.

The pair cannot accept slice 2 until the record resolution is actually reached
by the bind/mirror path at these settings; that wiring (or the counter site) is
the next thing to find in the helper's slice-2 commit.



### Why those counters are zero: this bench never binds a table (2026-12-11)

Logs: `Temp\opencode\slice2-records600` (`RIPTIDE_DESC_RECORDS=1`,
`RIPTIDE_DESC_WINDOW=0`), control in `slice2-control600`. Both reach STOP 600 with
the same 62,857 pack misses over 8,659 keys. In `CPU-PROFILE frame=600` every
descriptor counter is zero, not only the record ones: `vq_tables=0`,
`tail_sync_calls=0`, `tail_pages_seen=0`, `desc_translate_hit=0`,
`desc_cell_refresh=0`. `OFFSCREEN-PRODUCER ... rtv_draws=0` and
`D3D12-STREAM frame=1..3 ... draws_frame=0 dispatches_frame=0`. So no table is
bound and no cell is read: the record path has nothing to resolve, and no change
to it could move those counters on this pack.

The class is right. `Device.CreateConstantBufferView` is called 15,360 times by
frame 600 (`D3D12-VIEW ... n=15360`), so constants do arrive through the API and
slice 2 writes records for the cells it may write. What the line did not say, now
counted as `writes/no_shadow/refused`:

- 11 of the 16 heaps are created with `start == host_start`
  (`D3D12-DESC heap created ... count=3128 flags=0x0 shader_visible=false
  start=0x237846304f0`), and the sampled CBV handles are in that range. In those
  heaps the title cell *is* the host descriptor a `CopyDescriptors` hands to the
  GPU, so a record there would be read as one. Slice 2 now refuses them
  (`no_shadow`) instead of writing; they need a per-list window (slice 4) or a
  `CopyDescriptors` that resolves record sources.
- The one shader-visible heap (`count=802816, flags=0x1, start=0x31520000`) has a
  console shadow; records are written there (`writes`).

The pair therefore neither accepts nor rejects slice 2: it measures a boot that
draws nothing. The next pair should report non-zero `writes` and its `no_shadow`
share, which is the class split the design needs; resolution still needs a pack
that covers the boot PSOs.

### Slice-2 redirect: the class is in-place CBV heaps, and the stride is 64 (2026-12-11)

Pair `slice2b4-records600` (HEAD 1508b83b + the redirect, pack-warp-2,
VICTORY_VIEW_HEAP_LIMIT=802815, WARP, STOP 600, switch on): STOP-AT-FRAME 600,
same 62,857 misses, no removal. `DESC-RECORD writes=578 inline=578 refused=0`
over the last 60 frames.

Two defects that the first pair's zero line hid:

1. `write_constant_record` required `stride == 32`; the host heaps report
   `stride = 64` (`DESC-RECORD-REFUSE ... stride=64 flags=0x1`), so every view was
   refused. A record is 32 bytes in the low half of a 64-byte cell; the guard is now
   `stride >= 32`, and `copy_record_cells` follows the same rule.
2. Slice 2 only wrote records into heaps with a console shadow. The measurement
   says the class is the opposite: `inline` == `writes`, i.e. every constant view
   in this boot is created into a heap with `start == host_start`, whose cells are
   the host descriptors `CopyDescriptors` copies into the visible heap. Those heaps
   now hold records (a shader-visible in-place heap is still refused, `no_shadow`),
   and both `CopyDescriptors` forms resolve a record source into the destination
   after the copy, leaving a null cell if the view cannot be made.

`resolves` remains 0 because no table is bound on this pack (previous note), so the
copy and bind paths are still unproven. What this pair shows: the record write
covers the class (578/60 frames, none refused except a null view and sizes the
15-bit code cannot hold), and the boot is unchanged with records in in-place heaps.
The next acceptance needs a pack that draws, or a bench that binds a table.

### pack-warp-3: coverage fixed, a descriptor-type mismatch appears

Merge: 15,135 merged / 14,635 failed (vs 6,314 on the NVIDIA pack); top
failures are GFX10 translation limits ( descriptor outside the heaps,
n LDS address,  descriptor changed after loading) plus SHADER-HOP.

Bench control 600 with pack-warp-3: loaded verified; misses 684 distinct / 684
total (down from 62,857), but the device is removed at frame 3 (GBV run:
frame 4). GBV names a new class: id=939 ... Descriptor Heap Index: [733046],
Descriptor Type in Heap: SRV, Register Type: CBV, Shader Stage: PIXEL, Draw
Index: [1] � inside WARP's 802,816 slots, so a binding/contents mismatch
now reachable because draws happen. No frame report, so draws_frame was not
printed; the process dies before the STREAM line. Descriptor pair not run.


### id=939 (SRV in heap read as CBV at index 733046): three hypotheses falsified (2026-12-11)

Bench: pack-warp-3, WARP, GBV on (`RIPTIDE_D3D12_DEBUG=1 RIPTIDE_D3D12_GBV=1`).
The index maps exactly to heap byte offset 0x165EEC0 (733046 * 32), a four-cell
table bound at `offset=0x165eec0` (`DESC-TABLE-MIRROR`). The cell is never
translated: a `RIPTIDE_DESC_PLAN=1` probe (`DESC-PLAN`) logs cells at
0x165ef00/0x165ef40 (kind=Cbv, declared=None, plan=null, console floats) but
never cell 0. So the failing slot keeps a descriptor from an earlier bind.

Candidate fixes tried and each measured against the GBV run; id=939 survived all
three at frame 3, same index:
1. a Null plan writes a null of the *declared* kind (`null_plan_requested`,
   18 null descriptors written) - not the slot.
2. `known_host_skip`: never skip on host-cell bytes when the pack declares a
   kind - the range is skipped before any cell is considered.
3. range cache keyed by the declared kinds (`kinds_hash`) - the failing bind's
   range still reuses the remembered cell.

What remains: the slot is written by a path that is not `translate_mirrored_cell`
and not `write_tail_cell` (the probe covers both). Next instrument: log in
`CopyDescriptors(Simple)` and in the direct cell writes (`note_console_descriptor`
/ `copy_view_to_shadow`) for this offset, plus the bind's table offset and
`buffer_kinds` at draw index 1. Do not try a fourth fix before that log.

State: the three changes above are in the tree as candidate decisions with tests;
none is accepted, and this note is the reason they are not relied on.

### id=939 counter-check: what the PS declares, and the DXIL capture gap (2026-12-11)

Instrumentation (commit after this note): the deferred-PSO line now prints the first
stage's container hash and the PS container length; a pack hit (`Prepared::Rebuilt`)
dumps its DXIL like the translation path already did.

Findings from `dxil-run` (pack-warp-3, GBV on, STOP 10):

- Draw 1's PS container length is one of 1983 / 2727 / 3873 / 5229 / 5525 / 4665 /
  4269 / 3600 (the DEFERRED lines before the removal).
- The PS's own metadata line is `cbvs=[] srvs=[] uavs=[] indexed=[]`: the console-ISA
  analysis produced **no** `ResourceType::Cbv` entry for it. The recorder's rule is
  `cbv_buffer_kinds` (`crates/riptide-shader/src/emit/lower.rs:14665-14680`): a
  `UsedResource` with `root == Table && kind == Cbv`, offset
  `table_offset_dwords * 4`. With no such entry, every cell of the table is
  `declared=None`, so the off-by-one-cell hypothesis is excluded: there is no kind at
  any offset, not a kind on the wrong offset.
- The pack's DXIL for that PS is not captured: of 1,420 dumped artifacts only three
  are DXIL (10,100 / 31,956 / 10,572 bytes; blake3 28918b71, 5e687674, caa78b8c),
  none matching a failing PSO length. Every other shader comes out of
  `prepare_with_state` as `Prepared::Unchanged`, a path that neither logs the hash nor
  exposes the bytes.

Next: make `Prepared::Unchanged` name the container it satisfied and dump the bytes it
returns (it is the pack's DXIL), then `dxc -dumpbin` the PS with the matching length and
list every `ResourceDescriptorHeap` access (index expression, class) against
`buffer_kinds`. Only then decide between "the ISA analysis missed the CBV" and
"the emitted DXIL reads a class the analysis typed differently".

### id=939: the register type is the console root signature's (2026-12-11, later)

`Device.CreateRootSignature` forwards the title's blob to the host unchanged
(`d3d12_xs.rs:2333`), so a descriptor-table range's register type in GBV is the
console root signature's own range type, not our translation. That matches id=709
in the same run ("parameter [0] ... type SRV"): the bound host root signature is
the title's.

So the cell is wrong, not the range: the table's cell 0 holds an SRV we created on
an earlier bind. The mirror skips it as `known_host` (its host bytes are a
descriptor in `HOST_DESCRIPTOR_CELLS`) because the pack declares **no kind** for
that cell (`declared=None`), so the Null-plan path - which would write a null of
the declared kind - never runs. The skip must compare the kind the cell was
*created* as against the kind the range declares now; `SrvRecord` does not carry
that kind today.

The `Prepared::Unchanged` dump is in (`SHADER-UNCHANGED`, `<blake3>-<len>-unchanged.dxil`):
49 DXILs captured in `dxil-run2`. Correlating one with the failing PS needs the PS
container's hash at PSO creation: the DEFERRED `ps=` length is the console
container length in the stream, while the bytes the pack supplies are a different
length, so length matching fails. Next: log the PS stage's hash at PSO creation.

Draw 1 is a title draw (DEFERRED PSO from the title's CreateGraphicsPipelineStateX);
the injected composite/present passes are recorded on our own lists and were not
drawing at frame 3.

### id=939 survives the kind-aware skip; the index points 0x40 below the table (2026-12-11)

Run `kindskip2-gbv` (pack-warp-3, GBV, STOP 60): id=939 still at frame 3, same text,
device removed at submit. The change (a host cell is skipped only when it was created
as the kind the bound range declares; a CBV range cannot keep an SRV cell and either
rebuilds it as a CBV or nulls it) is correct and tested, but it is not this bug.

The numbers now point at the cell mapping. GBV reports heap index 733046; with the
32-byte increment that is byte offset 0x165EEC0. The `DESC-PLAN` probe for the same
table logs cells at 0x165EF00 and 0x165EF40 as the first cells it translates - 0x40,
two descriptors, above the index the shader reads. So the shader reads two cells
*before* the first cell the mirror wrote for that table: either the `b0` table offset
handed to the shader is 0x40 low relative to the title's handle (`record_table`,
`handle - heap_start`, `native_bind.rs:588-599`), or the mirrored range's first cell
is 0x40 high relative to the table base.

Next measurement (no fix yet): print `b0` (the title handle, heap start and the stored
offset) and the mirror's first cell for the same bind, at draw 1. That decides which
side is off by one cell; a one-line probe on the bind path answers it.

### The b0 offset and the mirror agree; id=939 survives the kind-note fix (2026-12-11)

Same-run probe `RIPTIDE_BIND_OFFSETS=1` (`offsets-gbv`): `BIND-TABLE slot=0
handle=0x20dcf24eec0 heap_start=0x20dcdbf0000 offset=0x165eec0` and
`BIND-MIRROR ... offset=0x165eec0` - the byte offset handed to the shader (b0) and
the mirror's range start are the same value, and 0x165eec0 / 32 = 733046 is GBV's
index exactly. The earlier 0x40 gap was a comparison across two runs, not a real
offset; the descriptor increment question is therefore not implicated by that gap
(the increment was not yet logged).

One real defect found on the way: `apply_console_plan` recorded the *bound* kind for
every successful write, including verbatim copies, so a copied SRV could be recorded
as a CBV and then approved by `known_host_skip` forever. It now records a kind only
when the plan *creates* a view of that kind (`plan_creates_kind`); copies and
HostBytes leave the cell's kind unknown so the next bind re-evaluates.

Run `kindnote-gbv` (GBV, STOP 30) with that fix: id=939 still at frame 3, same
index, device removed at fence watch. This is the fifth candidate that leaves the id
unchanged. Next measurement, in one run: whether `translate_mirrored_cell` is called
for cell 0 at all (log inside the loop before the `known_host` branch, with the
branch's inputs), plus GetDescriptorHandleIncrementSize once at device creation.

### id=939 root cause: WARP's descriptor increment is 64, the shader indexes in 32s (2026-12-11)

Measurement `trace-gbv` (`RIPTIDE_CELL_TRACE=1`, GBV, STOP 10), one run, same bind:

- `DESC-TRACE increment 0=64 1=64 2=32 3=8 4=0`: WARP's CBV_SRV_UAV descriptor
  increment is 64, not the 32 every other device reports.
- `DESC-TRACE cache offset=0x165eec0 count=4 unchanged=false` - the range is walked.
- `DESC-TRACE cell=0 ... known_host=false mapped=None retired=false kind=Cbv` with
  words `[0,0,0,0x10, ptr, 0x189, 0x100, 0]` - cell 0 is visited and planned, and it
  is not a console V#/T# (plan null). So no skip is involved.

The index arithmetic then explains id=939: b0 is the table's byte offset
(0x165eec0); the shader indexes `ResourceDescriptorHeap[b0/32 + k]`, i.e. it assumes
32-byte descriptors. In a 64-byte heap descriptor index `b0/64` is the cell we
mirrored; `b0/32` is twice that, a slot we never wrote, holding the heap's creation
null-fill (an SRV). GPU-based validation reads that slot, sees an SRV where the CBV
range expects a CBV, and names index 733046 = 0x165eec0 / 32. On NVIDIA the increment
is 32, so both units agree and the class never appeared.

Fix direction (one variable, next build): hand the table offset to the shader in
*descriptor units of the host heap* (byte offset / GetDescriptorHandleIncrementSize),
and index the heap in the same units in `riptide-shader` (the emitter's heap base).
The null-state invalidation added this round is correct but unrelated; id=939 is
unchanged by it (`state-gbv`).

### Host descriptor addressing scales by the increment (2026-12-11)

`host_increment(kind)` reads GetDescriptorHandleIncrementSize once per heap kind
(32 with no device, 64 on WARP); `host_offset(record, console_offset)` returns
`(console_offset / record.stride) * increment`. Routed through it: `view_handle` and
`descriptor_copy_handle` (title CPU handle to host CPU handle), the table mirror's
destination cell, the tail page and per-cell host address, and the reserved-window
copy. Every one is `host_start + host_offset(...)` instead of `host_start + console
offset`; on a 32-byte device this is byte-identical to the old arithmetic.

Red/green test `a_host_address_scales_the_console_index_by_the_host_increment`:
0x40 -> 0x40 at increment 32, 0x40 -> 0x80 at 64, and a heap whose console stride is
64 stays one cell. The shader's b0 stays the console byte offset, so the invariant
`host descriptor index == console index` holds on every device.

Not yet measured: the GBV bench after this change. Sites left on the old arithmetic
and to be checked next: the record-cell resolver's host cell (it goes through the
mirror), `CopyDescriptors(Simple)` destination handles (they use
`descriptor_copy_handle`, now scaled), and the null fill (writes through view handles).

### Increment fix in place; id=939 unchanged, and the stride question is now the one (2026-12-11)

Run `incr2-gbv150` at 92f667b4 (the heap's own increment is now stored at heap
creation): no frame-0 crash (the previous run's "CPU descriptor handle does not
refer to a location in a descriptor heap" is gone), draws_frame=4, but id=939 is
still at frame 3, byte-identical: index 733046, SRV in the heap, CBV in the pixel
shader.

The index arithmetic now says the remaining mismatch is our *console* stride, not
the host increment. GBV's index 733046 is the console offset 0x165eec0 / 32, and the
shader (built for the console) uses that unit. Our `HeapRecord.stride` is 64 for
these heaps (the same number as WARP's increment), and the mirror steps
`cell_offset = offset + cell * stride`, i.e. 64. So cell 0 is mirrored at console
offset 0x165eec0 but cell 1 at 0x165ef40, while the title's cells and the shader's
index space step 32. The cell the shader reads as a CBV is the one we wrote as
cell 0's host address divided by 64 - a different host index - and the heap's
null-fill (an SRV) stays where the shader looks.

Next (one measurement, no fix): log the title's CreateDescriptorHeap argument (its
requested increment) next to our `stride`. If the title asks 32, `stride` must be
32 and the mirror's stepping is the bug; if it asks 64, the shader's unit is the
thing to change and the loader cannot fix it alone.

### The title is told the console size; id=939 is gone, a title breakpoint stops frame 8 (2026-12-11)

`get_descriptor_handle_increment_size` forwarded the host's value, so on WARP the
title stepped its console heap by 64 and HeapRecord.stride became 64 while the
shaders and GPU-based validation index in 32s. `reported_increment` now returns 32
for every kind; the host heap keeps its own increment for sizing and null fill, and
HeapRecord.stride is DESCRIPTOR_CONSOLE_STRIDE (32) so host_offset scales a console
index into host bytes. Run `console-size-gbv150` at e5e0a733: **no id=939** (and no
GBV id at all beyond the known 646/1016), but the title hits a BREAKPOINT (int3) at
frame 8 and writes its own dump; it is not a device removal and the run does not
reach STOP 150.

Next: resolve the frame-8 breakpoint from the dump/backtrace (title address
0x580437e is in the stack), one fix, then the GBV/control/pair sequence.

### Per-type console sizes: id=939 stays gone, the frame-8 int3 persists (2026-12-11)

`reported_increment` and the console stride now use the console table views 32,
samplers 16, RTV 128, DSV 128 (LARP descriptor.rs:337-345), with host_offset scaling
by the host increment per kind. Run `pertype-gbv150` at 3caf78b6: no id=939, no GBV
id beyond the known 646/1016, but 45 BREAKPOINT frames (first at frame 0, title
rip 0x580437e in the earlier run) and no STOP 150. So the descriptor-size defect is
fixed and the run now stops on a title assertion, not on validation.

Next: `cdbX64 -z <dmp> -c ".ecxr; kc 40; q"` on the kept dump to name the title RVA
and what it asserts, then one fix and the GBV/control/pair sequence.

### The frame-8 int3 is the title's, and predates the console sizes (2026-12-11)

`cdbX64 -z pertype-gbv150/temp/f1b1c7c3...dmp -c ".ecxr; r; kc 40; q"`:
rip `game_scarlett_master.exe+0x1cf336c`, `int 3`, r12=0x20 (32), r13=0xb, rdi=0x02600000,
r14=0x020f25080000 (the host descriptor-heap base). The log places it immediately after
the first heap: `D3D12-DESC placement address=0x31ad0000 size=39845888 expected=79691776
placed=false` and `D3D12-DESC heap created ... kind=0 count=1245184 ... start=0x20f25080000`
(an unplaced heap whose CPU base is a host address), then `INT3-UNKNOWN`.

It is not new and not caused by the console sizes: every WARP run on disk has BREAKPOINT
frames, including those before e5e0a733 - kindskip2 31, kindnote 29, state 29, nullstate 29,
offsets 29, trace 29, incr2 29, console-size 45, pertype 45. Every one of those also had
`RIPTIDE_D3D12_DEBUG=1`. The discriminating variable is therefore the debug layer, not the
size table; the next run is a control 600 with GBV off, which would separate a title assert
on our returned host CPU handle from a debug-layer-only int3.

For the real-GPU default path: the console table (32/16/128/128) is now what the title is
told on every device, which is the console fact; the host values were only ever diagnostic.
No fix was made this round.

### Console-stride placement works; the next stop is an unbacked placement (2026-12-11)

Run `placed-control600` at 8a955074 (no debug layer, STOP 600):
`D3D12-DESC placement address=0x37db0000 size=39845888 expected=39845888 placed=true
host_start=0x186d5070000 start=0x37db0000`, and **0 BREAKPOINT frames** - the frame-8
int3 was the placement refusal (host increment used to size the console heap), not the
debug layer. The title now gets its own console address as the heap's CPU base.

The run still ends early (frame ~8, title stack, `EXCEPTION fault r10=... 
r10_owner=private/heap`), and the log names why: `D3D12-DESC placement commit
address=0x37db0000 logical=39845888 backed=10485760` - only 10 MiB of the 38 MiB heap
is backed, so a later write into the title's own heap has no page behind it.

Next: back the whole placement (or commit on the title's page fault) instead of only
the pages committed at creation; one fix, red test, then control 600 -> GBV 150 ->
slice-2 pair.

### 10 MiB of a 38 MiB placement is by design; the WARP fault is host-side (2026-12-11)

Real-GPU log `screen-retire-off`: `D3D12-DESC placement commit address=0x2b140000
logical=39845888 backed=10485760` - the identical numbers as WARP. So the partial
commit is the title's own committed extent at creation, not a host-increment size,
and the rest is expected to come from the lazy xmem path. Committing the whole
placement would be a blind change.

The WARP fault (`placed-control600`, frame ~8) is not in the placement: `EXCEPTION
fault r10=0x186c9b34120 r10_owner=private/heap info1=0x186c9b34020
info1_owner=private/heap` - both operands are the loader's own heap allocations, not
the title's 0x37db0000 range. So the divergence after the placement fix is host-side
(a host pointer into a private heap), not descriptor sizing or console backing.

Next: cdb the `placed-control600` dump (same command as before) and name the loader
RVA that dereferenced r10; it is the first host-side fault in this chain, and the
placement/descriptor work before it is now accepted by the title.

### The next fault is title code initializing a 128-byte-stride table (2026-12-11)

`placed-control600` dump, `.ecxr`: rip `riptide_image_b99f876b74d4a77f+0x1f770b3`
(the riptide-image DLLs are the prepared *title* images, 120 MB, so this is title code),
`mov dword ptr [rax],1` in a loop `cmp rax,rdx; mov [rax],1; lea r10,[r8+rcx];
mov [rax],0FFFFFFFFh`. Registers: rax 0x186c9b34020, rdx 0x186c9b3b8a0 (end),
rcx **0x80** (128), r9 1 - a per-descriptor initializer stepping 128 bytes, writing 1
then -1, over 0x7880 bytes. The first write faults: the array is not where the title
thinks it is (private-heap range, not the placement at 0x37db0000).

128 is the console's RTV/DSV descriptor size in the oracle table (LARP
descriptor.rs:339), so the reported size is consistent with the loop's stride; the
fault is in the allocation the loop walks, not in the size HLE. Next: find where that
array is allocated (the 0x7880-byte block at 0x186c9b34020) and what count x size
product produced it - a stack walk from the same dump, or a breakpoint on the
allocator with the caller's RVA.

### Console-stride shadow: the 128-stride walk is gone, a new fault follows (2026-12-11)

Run `shadow-control600` at e903aa53 (no debug, STOP 600): every unplaced heap now
returns a title-visible shadow - SAMPLER 0x259232d0000, RTV 0x259232f0000, DSV
0x25923370000 - sized count * console_stride(kind), and no BREAKPOINT frames. The
title's 241-cell x 128 RTV walk no longer faults. The run still ends early with a new
`EXCEPTION fault r10=0x20 ... info1=0xef3dd9400 info1_owner=memory type 0x0`
(not private/heap), frame 0 in the stack - a different class from the 128-stride walk.

No STOP 600, no GBV, no pair this round. Next: cdb the shadow-control600 dump at the
new exception (`r10=0x20` looks like a size/stride operand again) and name the module
and RVA before changing anything else.

### shadow-control600: title read at [rdi + 0x1410000], the placed heap address (2026-12-11)

Dump `shadow-control600`: rip `riptide_image_...` +0x55ac280 (prepared title),
`mov eax,dword ptr [rdi+r9]` with rdi=0x0ef29c9400, r9=**0x01410000** - the view
heap's *placed* console address from the same run (`D3D12-DESC cpu_handle n=1 ...
handle=0x1410000`) - so the faulting address 0x0ef3dd9400 = rdi + heap address, and
r10=0x20 (32) is the size/stride beside it. The title is resolving its descriptor
heap through a base pointer with the console address added; that sum is unmapped
because the placement is reserved (10 MiB committed) and the rest is not backed at
that VA.

This is the consequence of the placement now being accepted (8a955074) where before
the title got host memory and never did this arithmetic on WARP. On NVIDIA the same
handle is host memory, so the class cannot appear there.

Default-path changes made today, all to be re-checked on the real GPU:
e5e0a733 (console descriptor size to the title), 3caf78b6 (per-type 32/16/128/128),
8a955074 (placement sized by console stride), e903aa53 (console-stride shadow for
unplaced heaps), 92f667b4 (increment from the heap's own device), f7c86c68
(host_offset scaling). None has had a real-GPU run.

Next: decide whether a placed descriptor heap must be *mapped* (all pages backed) or
whether the title's base arithmetic means it should keep host memory; one measurement
on the dump's rdi's origin decides it.

### shadow-control600 fault is an insert into a title table with a garbage node (2026-12-11)

Cross-checks: the NVIDIA run `screen-retire-off` also has `placed=true` for the view
heap (0x2b140000, 10 MiB committed), so "host memory on NVIDIA" was wrong - both
devices place. One real divergence: NVIDIA caps `host_count=1000000` where WARP keeps
`host_count=1245184` for the same 1,245,184-cell heap, so the two runs do not exercise
the same host-heap layout.

The WARP dump's fault is inside our *insert hook*, not a plain title read:
`INSERT-FAULT node=0xffffffff00000000 ... foreign=true target=0x20 region=0x1410000
... c8=0x1000001fe0000 d8=0xa8 e0=0x2`, with the title registers rdi=0xef29c9400,
r9=0x1410000 (the placed heap address), r10=0x20. The title inserts its heap region
into a table whose node pointer is 0xffffffff00000000 - an uninitialised entry - and
the hook faults on it.

Next: the insert hook's own code (the string is in a doc comment at d3d12_xs.rs:45945)
and the title structure it walks; decide whether the entry is ours to initialise or
whether accepting the placement is what drives the title into this table at all
(the same table is not walked when the CPU handle is host memory).

### Audit of writes into title-visible descriptor ranges (2026-12-11)

Sites and their length unit (after 3caf78b6/8a955074, `record.stride` is the console
stride 32/16/128):

- `copy_view_to_shadow` (d3d12_xs.rs:15816) copies `record.stride` from host to title;
  console stride now, so a 32-byte view cell, 16-byte sampler cell and 128-byte RTV/DSV
  cell are each written exactly. Before the size fixes this was the host increment (64
  on WARP) into a 32-byte title cell - a 32-byte overrun per view; fixed by the stride
  change.
- `write_null_view_with(..., true)` (:15790-15810) writes one null cell at the title
  handle; 32 bytes, in-bounds for every console cell size.
- `write_constant_record` writes 32 bytes and refuses stride < 32; CBV heaps only.
- `fill_null_descriptors(device.host, host_start, host_count, stride, kind)` (:33988,
  called :34238) writes the HOST heap with host_count x host increment - not the title
  range.
- The mirror/tail paths write host cells only (`host_offset`), never the placement.
- Retirement nulls title cells 32 bytes at a time (in-bounds for all sizes).

No writer with a host-sized length into a title-visible range remains in the audit.
The fault is a title read/insert, so the guard-page experiment (PAGE_NOACCESS after the
placement, diagnostic switch, log the writer and continue) is still the way to settle
whether the 0xffffffff00000000 node comes from an earlier overrun; it was not run.

### Guard not hit: the fault is the title's region table, not an overrun (2026-12-11)

Run `guard-control600` at aaae9b4b with `RIPTIDE_GUARD_PLACEMENT=1`:
`DESC-GUARD armed address=0x26760000 placement=0x24160000 size=39845888 ok=true`, and
the fault is not there: `INSERT-FAULT node=0xffffffff00000000 ... foreign=true
target=0x20 region=0x24160000`, `EXCEPTION fault r10=0x20 ... info1=0x1101735400`.
No writer of ours touches the page after the placement, so the host-sized-overrun
hypothesis is dropped (and `copy_view_to_shadow` was the host-sized writer, now console
sized).

The title inserts an entry keyed by the *placement base* (0x24160000) into its own
memory-region table and walks a node of 0xffffffff00000000. That table is the title's
bookkeeping of regions; the entry was never initialised on this path. Since 8a955074
the heap is placed at its own address, so the title takes the "region already mine"
path where before (host CPU base) it did not.

Next: find the insert hook (the string is only a doc comment at d3d12_xs.rs:45945; the
code is in the kernel/resource_watch hooks) and the title call that registers the
region (an XMemAlloc / AllocatePhysical or a region-register API we answer without
creating the title-side entry). One fix there, red test, then control 600 -> GBV -> pair.

### Raw device slots audited against the SDK metadata: all correct (2026-12-11)

`configure_host_waves` (new for WARP) calls GetAdapterLuid at `pc::device::GET_ADAPTER_LUID`
= 43. A hand-count of d3d12.h suggested 30; the Windows metadata says otherwise, and a
test now pins it from `ID3D12Device_Vtbl` itself:
`offset_of!(ID3D12Device_Vtbl, GetAdapterLuid) / size_of::<usize>() == 43`. The same
test pins CheckFeatureSupport (13), GetDescriptorHandleIncrementSize (15) and
CreateRootSignature (16) - every raw device slot the loader calls. All four match, so
the "wrong vtable slot" hypothesis is not supported by the metadata. The adapter walk
itself (`HostEnumAdapters1` 12, `GetDesc1` 10, LUID at 0x128 in a 0x138 buffer) matches
IDXGIFactory1/IDXGIAdapter1 and DXGI_ADAPTER_DESC1.

With the guard page also untouched (guard-control600), both the overrun and the wrong-
slot explanations for `INSERT-FAULT node=0xffffffff00000000` are dropped. The remaining
explanation is the region register path: the title inserts a region keyed by the placed
heap address and expects an entry created by an allocation call whose answer changed
when the heap became placed (8a955074).

### Discriminators (a) and (b): partial, no verdict yet (2026-12-11)

(a) host count. `descriptor_host_count` caps kind 0 + shader-visible at
HOST_VIEW_HEAP_CAP = 1,000,000 when `requested.count` exceeds it, so WARP's
1,245,184-cell heap *should* be capped like NVIDIA's. The log still prints
host_count=1245184 and the only WARP branch found (`D3D12-HEAP WARP-CLAMP`) merely
logs. Either this heap does not take that path or host_count is overwritten later;
the forced-cap run is the discriminator and was not run (budget).

(b) the insert hook. `INSERT-FAULT`, `foreign=true` and the hook's other field names
appear in the workspace only inside doc comments (d3d12_xs.rs), not as literals in the
hook code, so the emitting layer was not located by a workspace grep. The boot log
names it (`HOOK installed ... insert-guard, object-vt..., resource-erase`), so the next
grep is for those hook names (`insert_guard`, `HOOK installed`) in the hook/binary
crates rather than for the message string.

No fix, no red test, no bench and no pair this round: both discriminators need the
follow-up (a forced-cap run; the hook's source by hook name) and neither was settled.

### Discriminator (a) answered: the WARP full heap is the driver accepting it (2026-12-11)

Heap creation retries with the whole console count and keeps it when the driver
accepts: `if capped && count == requested.count { ... host_count = count; capped = false; }`
with the log line `DESC-HEAP-FULL ... (the host holds the whole console heap; no cap)`.
WARP accepted the 1,245,184-descriptor heap, NVIDIA did not and kept 1,000,000. So the
host-count difference is the device's capacity, by design, not a target divergence - the
forced-cap run is unnecessary.

The runner's handler (run.rs:5525-5591) confirms INSERT-FAULT is diagnostic: `target` is
a stride and `region` is meaningless there. The real fact is the title's read at
[rdi + r9], r9 = the placed CPU address 0x1410000, rdi = 0xef29c9400, and the sum lands
in FREE memory (`info1_owner=memory type 0`, not reserved) - neither our placement
(0x24160000) nor a lazy page. 0xef... looks like a title GPU VA, so the working
hypothesis is that when the heap is placed the title expects its CPU handle to be an
offset in the same address space as the GPU handle; we return the placement CPU address
and the GPU handle separately.

### Handle pairs, WARP vs NVIDIA (2026-12-11)

WARP `shadow-control600`: view heap `cpu_handle=0x1410000`,
`gpu_handle=0x2591e6d0000`; fault `rdi=0xef29c9400`, `r9=0x1410000`, sum
`0xef3dd9400` (free memory). NVIDIA `screen-retire-off`: `cpu_handle=0x2b140000`,
`gpu_handle=0x5678a01000000`.

Arithmetic check: neither device's rdi is `gpu_handle - cpu_handle` (WARP:
0x2591d8be000, not 0xef29c9400), and rdi is not a host GPU VA on either. So the
title's base is not derived from the pair we return; it is a GPU-VA-style base
(0xef...) it uses as the mapping for the CPU placement. Both devices return the CPU
handle as the placement and a host VA as the GPU handle, yet only WARP faults, so the
handle values alone do not explain the difference - the path that reaches this RVA
(rather than rdi or the pair) differs. No fix follows from the measurement; a real-GPU
inline probe at this RVA (user present) is needed to see rdi's origin there.

### The faulting RVA is the CRT heap allocator: title heap metadata is corrupted (2026-12-11)

Capstone over the prepared image (RVA 0x55ac240, `.text` at 0x1000):
`push rsi/rdi/rbx; mov rax,[rip+..]; mov r9,[rip+..]; mov r10,[rax+0x30];
mov edx,[rip+..]; mov edi,edx; cmp rdi,-1; imul rdi,r10; mov rbx,rdx; and rbx,rsi;
mov eax,[rdi+r9]; or rbx,rax; lock cmpxchg [rip+..],rbx; ...` - a lock-free
free-list pop with a 64-bit tagged pointer: r9 is the heap base, r10 the element
stride, rdi the index times stride, and `mov eax,[rdi+r9]` reads the next-pointer /
tag word of a freed block. rsi = 0xffffffff00000000 is the tag mask.

So the title is inside its C runtime heap allocator, reading metadata at
base + index*stride; the index/tag is garbage, i.e. the title's own heap metadata has
been overwritten. That is consistent with the INSERT-FAULT signature
(0xffffffff00000000) and explains why the placement guard was untouched: the
corruption is in a CRT allocation, not past the descriptor heap.

Next: find host-side writes into title-allocated buffers by length (our HLE copying
host-sized data into title memory, or a title API whose out-size we mis-state), rather
than any further descriptor-address theory. No fix yet; this is the first evidence that
identifies the faulting subsystem (title CRT heap, not GPU memory).

### Out-parameter audit: ResourceAllocationInfo is 16 bytes and correct (2026-12-11)

Checked the first of the out-struct suspects: `D3D12_RESOURCE_ALLOCATION_INFO` in
d3d12.h is `{UINT64 SizeInBytes; UINT64 Alignment;}` - 16 bytes (the Format/offset
fields are in `..._INFO1`, a different struct), matching our `ResourceAllocationInfo`
and the "room for the 16-byte result" comment at d3d12_xs.rs:18153. No overrun there.

Also corrected a reading: the allocator's `rsi = 0xffffffff00000000` is `movabs` - a
constant tag mask in a lock-free tagged free list, not corrupt data. The fault is
`[rdi + r9]` with rdi = index x stride and r9 the heap base, i.e. an out-of-range
free-list index, not a poisoned tag.

Not done in this turn (budget): the hardware data-breakpoint probe on the heap word
(r9 + index*stride) and the rest of the out-param audit (GetCopyableFootprints out
arrays, CheckFeatureSupport forwarding, adapter desc copies, string copies). Those
remain the next measurements; no fix, no bench, no pair this round.

### Free-list interpretation confirmed; no host-scaled title writer found (2026-12-11)

r9 = 0x1410000 is the placed view heap's CPU address, r10 = 0x20 is the increment we
report, so the pop reads `[r9 + index*32]` inside the title's own descriptor free
list; the bad index is a free cell's overwritten next-link. NVIDIA (32) survives,
WARP (64) does not, so a host-scaled write into a title cell is the class.

Audit of every write that can reach a title cell:
- `copy_view_to_shadow` (d3d12_xs.rs:15823) copies `record.stride` - console stride
  (32/16/128) - at the title handle. Correct.
- `write_constant_record` (:11086) writes 32 bytes at the title handle, CBV heaps only.
- retirement nulling writes `[0;8]` at recorded title cells (32 bytes, in-bounds).
- `copy_record_cells` copies 32 title bytes between title handles.
- every `host_offset` use (:6335, :6420, :7108, :7686, :7723) is added to
  `record.host_start` (host cells), never to `record.start`.

So no writer in this audit scales a *title* address by the host increment. The
overwriting writer is not in this set; the next measurement is the title-write check
log (`address != start + 32*k`) or the hardware data breakpoint on the free cell's
link. No fix, no bench, no pair this round.

### copy_view_to_shadow wrote 64 bytes into 32-byte cells; the class persists (2026-12-11)

`RIPTIDE_TITLE_CELL_LOG` named the writer in `celllog100`:
`TITLE-CELL-WRITE api=copy_view cell=0x1d1d0000 k=0 stride=64 first=0xb3dee2b0`, and the
same run's fault had r9=0x1d1d0000 (that heap), r10=0x20 (the increment), and the bad
free-list link rdx=0xb3dee2b0 - exactly the first dword we wrote. `copy_view_to_shadow`
was copying `record.stride` (64 on WARP) into 32-byte title cells, over the next cell's
free-list link.

Fixed at 857b1706: the copy is bounded by console_stride(kind); test writes a 64-byte
host source into a title cell and asserts the next cell is untouched.

Run `cellstride-control600`: still faults, same class -
r9=0x3b510000, r10=0x20, rdx=0xb2e5e8a0, rdi=0xb2e5e8a0*0x20 - so another write still
puts a host-descriptor-shaped dword into a free cell. The cell log (`first=` and `k=`)
is the instrument: rerun with it and match the new link, or use the data breakpoint.

### HeapRecord stride: one runtime construction, and it uses console_stride (2026-12-11)

Audit of `DescriptorHeapObject` (HeapRecord) constructions in d3d12_xs.rs: one runtime
site at :34420 with `stride: console_stride(requested.kind)` (views 32, samplers 16,
RTV/DSV 128), one test fixture at :51899 with 32, and the struct itself at :33531. No
second registry or alternate creation path exists, so the `stride=64` printed by the
cell log in `celllog100` is inconsistent with this source: either that run's loader
image was a stale cached one (the runner reuses an image keyed by its hash), or the
record came from a path not visible here.

Next measurement: rerun the WARP bench at the current HEAD with
RIPTIDE_TITLE_CELL_LOG=1 and print the loader image hash next to the log line; if the
stride is still 64, the image is stale and the console-stride change never reached
that run (which would also explain why the fault class persisted after 857b1706). If it
is 32 and the class persists, the second writer is a different path and the cell log's
`first=` value names it.

No code change this round: the audit found nothing to fix yet, and the run is the
discriminator.

### After the shadow/host-stride fixes the boot passes and the composite class is back (2026-12-11)

GBV run at 68446522 (`gbv-after-shadow`, STOP 10): no allocator fault, the title reaches
the composite draw, and GBV names the *known* cell:
`id=939 ... Descriptor Heap Index: [372600], Descriptor Type in Heap: SRV, Register
Type: CBV, Shader Stage: PIXEL, Draw Index: [1]` - 372600 is the composite's table cell
from the morning's evidence (the V# the title built and reads as a CBV), not the
descriptor-allocator fault and not the 733046 index (which was the 2x scaling).

So the descriptor addressing chain is now consistent with the real-GPU failure: the
remaining item is the composite cell class (BufferKind::Cbv / Rebuild path, 48930fa2),
which is what slice 2/3 targets.
