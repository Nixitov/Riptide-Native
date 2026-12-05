# Journal

Append-only. New entries at the bottom. Never rewrite an entry; append a correction
with the date and the reason.

---

## 2026-12-02 - Project start

Repository created. Read, in order: `public-v082/docs/rt-m0-gate.md`,
`fork-ray-tracing.md`, `riptide-rt-programme.md`, `riptide-hard-roads.md`, plus
`foxhound-polish/docs/replay.md`. Started mapping the translator's reusable machinery
(loader, memory, detiling, capture/replay, shader compile) with subagents; findings go
to `docs/evidence/2026-12-02/`.

Starting position, all from the documents above unless marked otherwise:

- Translator: 12.0 fps median, 1440p internal, RT on, ~5,800-6,800 draws, 83-110 ms
  frame, ~84% card busy, ~80-100 ms CPU of which ~81% descriptor tables
  (`riptide-hard-roads.md:10-25`).
- Descriptor work is 13.9 us/draw, 8.2 us view resolution; 6,800 draws implies
  55.8 ms/frame of view resolution alone (arithmetic in the same table).
- The cheap translator switches are exhausted: cross-list caching 0-1 reuse/frame,
  placed-word cache 0.7 us of 13.9, descriptor cache 100% for 2% of the frame,
  indirect merging could join 0 of ~11,600 executions (maintainer brief; not yet
  re-measured here - UNVERIFIED in this repo until a log is attached).
- RT gate is open for 1,395 rehydrated static BLAS: 2,327,588 triangles, 0
  mismatches on 15,000 rays (`rt-m0-gate.md:21-33`, `:196-236`). 270 structures
  remain packed and are not recoverable from the arenas alone (`:238-245`).
- The dump is 37 arenas x 64 MiB = 2.31 GiB, `pages.txt` has 36,025 page-directory
  lines and 8,712 `built` lines (`rt-m0-gate.md:39-52`).

Decisions made this session are in `docs/decisions/`. Nothing has been run against the
title; the game was not launched.

## 2026-12-02 - N1.1: dump reader, and three corrections

**Correction: the structure root is a node index, not a pointer.** The first version
of `crates/riptide-dump/src/header.rs` said the root field was a console pointer and
deliberately did not bounds-check it. That was wrong. The gate scanner's
`Header::parse` (`foxhound-polish` branch `ws/rt-m0`,
`crates/victory-shader/examples/arena_scan.rs`) packs a node kind in the low 3 bits
(4 = box16, 5 = box32) and an index in the rest, and rejects `(root & 7)` outside
4..=5 or `(root >> 3) >= nodes`. My first independent scan, without that check, found
2,693 headers (0x8002: 1,406). Adding the check removed exactly 11 and reproduced the
gate: 2,682 total, 4/251/1,395/762/270 by marks. Evidence:
`docs/evidence/2026-12-02/2026-12-02-page-directory-verify.md`. Why it matters: a
scanner without the root check counts 11 false structures, so the gate count was
right and my first count was not.

**N1.1 is done.** `crates/riptide-dump` parses `pages.txt`, resolves a 40-bit address
across page boundaries, reads arena bytes, parses the 64-byte header, and scans all
37 arenas. It is pure: no device, no title. Tests: 15 unit, 1 opt-in real-dump
integration, 1 doc test; `clippy -D warnings` clean. The real-dump run round-trips
36,025/36,025 page entries, matches the three known mappings and headers, and
reproduces the gate scan. Commit `aaacf87`; evidence as above.

**Three mapping passes changed the architecture.**
- The loader is not a guest loader: it maps the Xbox PE as a DLL and runs the title
  natively, so guest VA is process VA. There is no address translation to port
  (`docs/evidence/2026-12-02/2026-12-02-translator-loader-memory.md:65-70`).
- The translator has no guest allocator and no ring heap: `memory.rs` is a page
  mirror/cache, and its arena free-list is a host free-list
  (`.../2026-12-02-translator-loader-memory.md:148-160`). N1 and N2 are new code.
- The replay capture is post-translation host D3D12, not the title's console stream;
  the title's inline packet writer is disabled, and no PM4 decoder exists. Detiling is
  never exercised by replay because `contents.bin` is host-layout
  (`.../2026-12-02-translator-replay-detiling.md:14-38`, `:97-121`, `:220-222`).
- The shader pipeline library is adapter/driver-bound, about 1.3 GB, and some
  pipelines bypass it; coverage is VS/PS/CS/MS only
  (`.../2026-12-02-translator-shader-compile.md`).

Consequences, applied to ADR 0001 and PLAN N1-N4: N1 owns the `XMem*` ABI and the
shader-visible page table; N2 starts by defining the ring contract; N3 ships its own
pack, not the translator library; N4's frame source is our runtime's IR, and its
detiling acceptance needs an explicit test.

## 2026-12-02 - Maintainer constraints, import census, ADR 0002/0003

**Three constraints from the maintainer.**

1. **N4 must not depend on translator replay.** The capture begins after the
   translator has turned the title's stream into host calls; rebuilding from it
   inherits the translator's decisions. Issue #25 replay work stays translator-only.
   Applied as a hard constraint in ADR 0001, PLAN N4 and `docs/ARCHITECTURE.md`.
2. **N2 is evidence-gated.** There is no ring-heap spec. What exists: a ring of
   constants at `0x34e10000` (`port.rs:15-16`, `host.rs:3697`), a 185 MB GPU-visible
   reservation at `0x34310000` (`port.rs:5-9`), and a translator staging ring that is
   ours, not the title's. The 185 MB figure is consistent with a ring of GPU-visible
   buffers but does not prove one. ADR 0003 blocks N2 until a second capture diff
   shows the rotation, and defines the capture and analysis. No address layout is
   invented.
3. **N0 waits.** A GPU traversal microbenchmark (hardware vs emulated) is running;
   launching the title would poison it. The maintainer will say when. Then take
   `tools/game.lock` from the riptide tools folder before launching, and never during
   another measurement. N1 offline meanwhile.

**Import census.** `tools/pe_census.py` (pefile 2024.8.26) read the user-supplied
exe without launching it: 68 imported DLLs, 587 imported symbols. The title imports
all 12 `XMem*` functions, `D3D12ConfigureVirtualMemoryX`,
`D3D12XboxCreateDevice`, `XGCreateTextureComputer`, `XGSuggestSwizzleMode`, and the
XboxBvhBuilder entry points; it exports `__XMemAllocationHooks__` at RVA `0x6844380`.
Evidence: `docs/evidence/2026-12-02/2026-12-02-exe-import-census.md`.

**ADR 0002.** `riptide-mem` owns the XMem state machine, the physical-page pool, the
sparse page table and a device-free snapshot; the page table is the source of truth
and the shader directory is a snapshot of it. Confirmed ABI facts: 64 KiB pages,
4 KiB page numbers (multiple of 16, title keeps 21-bit `number >> 4`), the hooks
export, placeholder reservation and mapping. Ours, not ABI: host section backing, the
page-number base, the 4 GiB..2^40 default range, write-watch/lazy views, run
coalescing, the 2^21-entry/2^37 shader directory, the working-set "used" figure and
the budgets. The ADR has a 14-row split and a boot-fault checklist. Still missing: a
call trace of the title's XMem calls, official GDK headers, the
`D3D12ConfigureVirtualMemoryX` inputs, and the title's hook policy. The first is an N0
artifact.

No title launch this session.

## 2026-12-02 - Page table green; N2 capture protocol corrected

**N1.2 page table.** `crates/riptide-mem` now implements the device-free model from
ADR 0002: `reserve`, `commit`, `decommit`, `release`, `allocate_physical`,
`free_physical`, `map`, `unmap`, `alias`, `query`, plus cross-page `read`/`write`.
The tests are 3 unit + 17 integration + 1 doc, clippy clean; commit `8705af9`;
evidence `docs/evidence/2026-12-02/2026-12-02-riptide-mem-tests.md`.

What the code settles:

- Reservations are page-aligned and explicit; commit zeroes; decommit keeps the
  reservation and the next commit reads zero.
- Physical page numbers are 4 KiB frame numbers, multiples of 16, with `number >> 4`
  in 21 bits; numbers are recycled only after the refcount reaches zero.
- `map` replaces a mapping and increments refcounts; `unmap` decrements; `free` of a
  mapped physical page fails loudly; `alias` snapshots the source and supports an
  overlapping target.
- The 36,025-page capture count is representable in one reservation.

What is still not in the crate, and therefore not claimed: the XMem export layer and
the title's `__XMemAllocationHooks__`, the Windows section/placeholder provider, the
shader directory and its 2^37 ceiling, `D3D12ConfigureVirtualMemoryX`, the working-set
and transfer policies, and the reference's run coalescing for consecutive section
slices. Those are N0/runtime work, not page-table work.

**N2 capture protocol corrected by the maintainer.** The arena dump is one-shot per
process: `memory.rs:1290` sets `self.dump.done = true`, and the trigger is read only
while it is false. So the capture is three separate runs, each its own folder: A at
~20 s after the world is drawn, B at ~35 s, C after a ~180-degree camera rotation.
Standing still still streams (90-1,100 write-watched pages a frame with no copy ready,
textures arriving), so A-vs-B is noise; the discriminator is a page set that changes
with the camera (C) and not with time (A/B). If the result is ambiguous, reject it;
do not fit a stride to noise. ADR 0003 is rewritten with this protocol and with the
**leading hypothesis** that the 185 MB reservation at `0x34310000` is the ring heap
(`NATIVE_RING_ORDER`), while the constants ring at `0x34e10000` is a different,
smaller object inside it. N2 stays blocked.

**One-line N0 risk.** The untested failure is the title's boot-time
`D3D12ConfigureVirtualMemoryX` / `XMemVirtualAlloc` sequence: we have the model and
the import names, but not one call's arguments or the range the title expects back.
The first loader artifact must log that sequence before any rendering work is called
done.

No title launch this session.

## 2026-12-02 - N2 decision: no copy fallback, trace first

**Retraction.** The earlier fallback - "if the ring never reveals itself, copy
instead of place, slower but running" - is withdrawn. The maintainer rejected it as an
architecture, and ADR 0004 records why.

- The translator already copies: about 110 MB a frame and 20-30 ms of an 83 ms frame,
  which is why the frame is CPU-bound (maintainer measurement, not yet reproduced
  here). A native repository that copies reproduces the wall this project exists to
  remove.
- "Native" has two layers: who owns the code, and the memory model. Only placement
  removes the cost; owning the code and copying is a translation layer with a new
  logo.
- The maintainer's rule: "we do not care how long it takes; we care about quality and
  speed. Do not trade permanent slowness for a shorter path."

**Decision.** N2 is core, not an optimization. A copy path may exist only as a
temporary, clearly labelled debugging mode, off by default, with a log line and a
counter, and it may never be the design, the default, or the thing that makes N2, N4
or N5 pass. N2 acceptance is now: the XMem trace replays to the same addresses and
mapping states, with no translator-side copy on the path. ADR 0003 is partially
superseded: its A/B/C snapshots are the geometry evidence; the trace is the primary
contract.

**Evidence order.** (1) XMem call trace from one boot + world session; (2) the three
A/B/C snapshots for ring geometry; (3) the contract and the implementation, tested by
replaying the trace. The trace says what the title asks for; the snapshots say what
the memory looks like over time; N2 needs both.

**Trace source.** Our runtime can emit the trace itself once the loader and the XMem
export layer exist, because it implements all 12 exports and sees every argument and
return. But N0 is first, so take the first trace from the translator now - it already
intercepts all 12 `XMem*` functions - and use it to write the contract. Re-capture the
same session through our runtime when it exists; that trace is the cross-check, not a
substitute for replaying the translator trace. ADR 0004 lists the fields: run/build/
frame, thread/time/sequence, function, calling address, every argument including
arrays, every return and out value, the mapping state after each map/unmap/free, and
the `D3D12ConfigureVirtualMemoryX` inputs/outputs. The returned addresses are expected
values, not hints: a replay that produces different addresses fails.

N1 is unchanged and N0 is still first. No title launch this session.

## 2026-12-02 - XMem trace verified: an aliased pool, not the 185 MB object

The maintainer supplied `traces/2026-12-02/xmem-boot.jsonl`: 29.5 MB, 189,914 lines,
37,142 call records, frames 0..5790, title sha256 `e95020...`, layer build `883ba64b...`.
I verified it with `tools/analyze_xmem_trace.py`; the derived evidence is
`docs/evidence/2026-12-02/2026-12-02-xmem-trace-analysis.md`. The raw trace stays
outside the repo.

**What the trace says.**

- `D3D12ConfigureVirtualMemoryX`: flags 0, `page_table_pages: 4`, preserved 0, range
  `0x10000..0x7ffffffeffff`, HRESULT 0. N1 is sized against 4 page-table pages, not
  thousands.
- Frame 0 has 37 calls: 15 `XMemVirtualAlloc`, 7 `XMemAlloc`, 6
  `XMemMapPhysicalPages`, 4 `VirtualFree`, 3 `XMemAllocatePhysicalPages`, 1
  `D3D12ConfigureVirtualMemoryX`, 1 scatter.
- The 185 MB reservation is at **`0x1e7a0000`**, not `0x34310000`; it is a boot heap
  split into five placeholders `0x1e7a0000` (10 MiB), `0x1f1a0000` (1 MiB),
  `0x1f2a0000` (27 MiB), `0x20da0000` (47 MiB), `0x23ca0000` (100 MiB). It is **not**
  the ring.
- The ring is the 2,368,864,256-byte reservation at **`0xe1fe00000`** (seq 126, frame
  89). Its 36,146 single-page maps all happen at **frame 89**, one time, not over the
  5,700 frames. The virtual set is `0xe1fe00000..0xead110000`, 2,259.125 MiB,
  contiguous by 0x10000, but the **call order is not ascending**; replay must use trace
  order.
- The 2,259.1 MiB is virtual. The physical pool is **6,345 pages** `1,048,576..1,150,080`
  (396.5625 MiB), reused 29,801 times; reuse counts run 1x..12x. The first 6,345 maps
  use each page once; later chunks reuse subsets (4,256, 4,299, 3,887, 5,255 unique
  pages), so there is no simple fixed-period cycle.
- No `XMemFree` or `XMemFreePhysicalPages` appears. The 909 scatter calls (1 boot, 908
  world; 75,822 non-zero, 40,793 zero/unmap) are a separate mapping path.

**Corrections to the earlier summary.** The set is contiguous, but the call order is
not ascending. The 2.26 GB is virtual, not physical. The 185 MB object is not the ring.
The 36,146 maps are one frame's setup, not a per-frame bump.

**Schema note.** The JSON has a record-level `kind` and an XMem argument `kind`; a
naive parser keeps the argument and drops the call. The analyzer keys on `fn`.

**N2.** ADR 0003 is rewritten with these numbers and with the acceptance: replay the
trace to the same boot sequence, the same `0xe1fe00000` virtual set, the same 6,345
physical pages and 29,801 aliases, the same states, and the scatter path separately,
with no copy. The 185 MB hypothesis is dead; the object is the 2,259.1 MiB run. The
snapshots are optional. Ring vs streaming: the physical reuse (6,345 for 36,146) rules
out a pure stream; temporal reuse is still unproven, because the map calls are one-time
and no frees appear. Call it a static aliased pool until a read/write trace shows the
pool rewritten in a cycle.

No title launch this session.

## 2026-12-02 - Trace corrections recorded; `riptide-pe` parse report

**Corrections to the maintainer's first reading, now in ADR 0003.**

- "Mapped in ascending order" was wrong: sorting the addresses hid the order. The
  set is contiguous, the call order is not, and the first map is `0xe807f0000`.
  ADR 0003 carries the warning: a replay built from sorted addresses produces the
  same set and a different history; use trace order.
- "36,152 maps across the world" was wrong: 36,152 is the total including six boot
  maps. The 36,146 single-page maps all occur at frame 89; one placement, not churn.
- The 185 MB reservation is at `0x1e7a0000`, a boot heap split into five
  placeholders; it is not the ring and not at `0x34310000`.
- The parser trap is in `tools/analyze_xmem_trace.py`: a naive `json.loads()` keeps
  the XMem argument `kind` and silently drops every call whose argument is called
  `kind`, including `XMemVirtualAlloc` and `VirtualFree`.

**Temporal question parked.** The maps happen once and never free, so "is it a ring"
only matters if something rewrites those pages. ADR 0003 now says it would be settled
by a read/write trace over frames or a session long enough to wrap/free; it is not
needed for N0 or N1, and it is parked until N4/N5 or until such a trace is cheap. N2's
placement contract proceeds on the static aliased pool and does not depend on it.

**N0.1 `riptide-pe`.** Ported `victory-pe`'s `lib.rs`, `image.rs` and `layout.rs` at
commit `91fa02e8...` (GPL, attributed in `NOTICE`; `implib.rs` not included). The
parser tests are 20 unit + 1 opt-in title test, clippy clean. The report example
(`examples/report.rs`) gives the first loader report in three sections:

- **Parsed:** 10 sections; 68 import modules / 587 symbols; 0 delay imports; 1 export
  `__XMemAllocationHooks__` at RVA `0x6844380`; 2 TLS callbacks; relocations,
  exception table and load config present; entry RVA `0x56a1ec8` backed at file offset
  `0x56a12c8`.
- **Bound (dry run):** 7 ours / 57 host / 4 title / 0 stub. No IAT writes; the binder
  is not built. 24 ordinal imports need resolver support (23 WS2_32, 1 GameInput).
- **Failed / needs attention:** parse ok; binding not attempted; no unresolved DLL
  class; the 24 ordinals are the list.

Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-report-0.md`. No title launch;
the GPU is free but a session waits for the maintainer's confirmation and
`tools/game.lock`. Next is `crates/riptide-loader` (prepare, map, bind, TLS redirect,
entry); the first live report keeps the parsed/bound/failed shape, failure list first.

## 2026-12-02 - HLE reuse, ordinals, title DLLs, prepare()

**ADR 0005: console HLE reuse.** The seven "ours" DLLs map to `xmem.rs`,
`d3d12x.rs` + `victory-gpu/device.rs`, `xg.rs` + `victory-formats/texture.rs`,
`apu.rs`, `audio.rs`, `dsp.rs`, `dstorage.rs`; `GameInput.dll` is the eighth surface
via `gameinput.rs`. The ADR keeps the ABI/semantics/error codes/tests, redoes the
translator's copy model, per-draw descriptor path and device interception, and keeps
every known gap visible (SHAPE units, stereo/512 DSP, XOR/MSAA/metadata planes, unknown
DirectStorage slots, APU limits). Ports are copy-and-adapt with `NOTICE` attribution,
not blind copy-paste.

**ADR 0006: ordinals and title DLLs.** The 23 `WS2_32` ordinals were checked against
the local `ws2_32.dll` export table (sha256 `d4dbce97...`, base 1, 500 functions / 196
names) and `GameInput.dll #1` is `GameInputCreate` (local sha256
`28e72f14...`). The runtime binds from the **loaded module's export table**, not a
hardcoded table; a missing export is a failure, never a guessed name. The translator's
`net.rs` hardcoded aliases (`#2` bind, `#4` connect, `#20` sendto, ...) are reference
only. The four title DLLs (`Bink2Scarlett`, `XboxBvhBuilder`,
`amd_fidelityfx_loader_xbox`, `libHttpClient.GDK`) are mapped as real PE modules from
the user's folder, dependency-first, not shimmed. Evidence:
`docs/evidence/2026-12-02/2026-12-02-hle-ordinals.md`; `tools/pe_exports.py`.

**N0.2 `prepare()`.** Ported `victory-loader/src/prepare.rs` at `91fa02e8...` into
`crates/riptide-loader` (GPL, `NOTICE`). The pure tests are 3/3: patching our own
binary, keeping IAT slots when the import size excludes the terminator, and a stable
file name. On the title: BLAKE3 `b99f876b...`; patched copy has DLL true, entry RVA 0,
imports 0, delay imports 0, `FORCE_INTEGRITY` clear, TLS callback VA 0, 10 sections and
120,181,760 bytes. The Windows-only TLS-slot test that needs `load()` was not ported
yet. Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-prepare.md`.

No title launch. Next is map/bind/TLS/entry, then the first live report.

Correction, same day: the dry-run report now counts `GameInput.dll` as **ours**
(8 ours / 56 host / 4 title / 0 stub), because ADR 0006 binds its `#1` to our HLE.
The "7 ours / 57 host" in the entry above is the pre-classification count.

## 2026-12-02 - Signature claims, entry sentence, failure-first report

**A name is not a contract.** `crates/riptide-loader/src/bind.rs` now defines
`SignatureClaim { function, arity, convention, checked_by }` and `BindRecord { module,
symbol, address, provenance, signature, note }`. HLE routing requires a claim; the
first table has `bind` (3), `connect` (3), `sendto` (6), `gethostbyname` (1) and
`GameInputCreate` (1), each with a hand-checked source note. `accept` has no claim, so
it does not route to HLE; it goes to the host export or the failure list. Host and
title records carry `signature: None` with a note. Four unit tests.

**Entry sentence.** `prepare()` zeroes the on-disk entry so Windows maps and runs
nothing; the original RVA survives in `PreparedImage.info.entry_rva`, and the loader
starts `base + info.entry_rva` itself after binding and after the two TLS callbacks.
Recorded in ADR 0006, `lib.rs` and `prepare.rs`.

**Report first line.** The parse report now starts with
`summary: parse ok; 8 ours / 56 host / 4 title / 0 stub; 24 ordinals; GameInput is ours
(#1)`. GameInput is on the first line because it changes what "0 stub" means.

**Boot report format.** `docs/BOOT_REPORT.md` fixes the live report: first line is the
first failure (`FAIL <stage> <module>!<symbol> [ordinal/name] -> <address-tried>
(<provenance>) : <reason>`), not a summary. An entry fault names RIP, module, RVA and
the last five imports bound. The parse-only report keeps a summary first because no
bind was attempted.

No title launch. The machine is free; I will ask before the live run and take
`tools/game.lock`. Next is map/bind/TLS/entry.

## 2026-12-02 - `accept` is a loud failure; Whiplash comparison recorded

**`accept`.** The XMem trace cannot answer whether the title calls `accept` during
boot or the menu. I did not pass it through. `WS2_32!accept` is a **loud-failure stub**
returning `WSAENETUNREACH`; the stub is the breakpoint-free check, so the first live
report will name it if it is called. The other 22 `WS2_32` ordinals have a recorded
route in ADR 0006: HLE claim (`bind`, `connect`, `sendto`, `gethostbyname`), host-safe
(`htons`, `inet_addr`, `gethostname`, `WSAGetLastError`, `WSAStartup`,
`__WSAFDIsSet`), or host under the host-socket invariant (`socket`, `closesocket`,
`getsockname`, `getsockopt`, `ioctlsocket`, `listen`, `recv`, `recvfrom`, `select`,
`send`, `setsockopt`, `shutdown`). `GameInput #1` is HLE.
`BindRecord::stub` records the loud failure; 5 bind tests.

**Whiplash table.** Self-reported, UNVERIFIED: M0-M2 100%, M3 75%, M4 command decoding
10%, M6 10%. ADR 0007 says: stay on D3D12 (no switch on a table; switch only on a
measured ≥5 ms CPU win at parity or a required feature gap; Windows Vulkan still sits
on WDDM); make the 8 GB/non-ReBAR profile a first-class cap in N1/N2, not N6, with real
8 GB hardware UNVERIFIED; adopt the bit-exact wave/ray test standard now, but compile
dual-mode Wave64/Wave32 only if measured need. The table's own gap between "100% boot"
and 10% command decoding is the reason not to copy its schedule.

No title launch. Next is map/bind/TLS/entry; the machine is free, but I will ask before
the live run and take `tools/game.lock`.

## 2026-12-02 - 8 GB evidence ask, accept caller log, binding plan

**ADR 0007 addition.** The 8 GB/non-ReBAR profile is not claimed until a contributor
with a real 8 GB card runs one N4/N5 session on the same route/build with the
`LowMemory` profile and posts the memory report and frame times. The ask is tracked
with a `hardware/8gb` label; a capped 12 GB card is a proxy, not the evidence. Until
that session exists, 8 GB performance is UNVERIFIED.

**ADR 0006 addition.** The `accept` stub logs the caller's module+RVA as well as the
callee: `accept called by <module>+0x<rva> -> INVALID_SOCKET; WSAENETUNREACH`. A
middleware caller such as `libHttpClient.GDK.dll` on a telemetry path is the case the
field exists for. `docs/BOOT_REPORT.md` has the `FAIL call ... from <caller>` format.

**Binding plan.** `crates/riptide-loader/src/plan.rs` adds `Resolver`, `Resolution`
(`Ours` with a `SignatureClaim`, `Host`, `Title`, `Stub`), `BindReport` and
`plan_image`/`plan_imports`. It preserves image order, records module/symbol/resolved
name/address/provenance/signature, and returns the first deliberate stub for the boot
report's first line. A claim whose name does not match the resolved export is a stub.
Tests: 2 plan + 5 bind + 3 prepare = 10 loader tests. Actual IAT writes, map, TLS
callbacks and entry are still next.

No title launch.

## 2026-12-02 - Windows loader path built; first live run pending

Ported `victory-loader`'s Windows machinery (`win.rs`, `tls.rs`, `thunks.rs`,
`resolve.rs`) with attribution in `NOTICE`; replaced its HLE dependency with
`BootResolver`:

- host imports come from `LoadLibraryW`/`GetProcAddress` (name or ordinal);
- title imports come from the mapped title DLLs' exports;
- the eight "ours" surfaces bind to loud stubs (trap on first call), so the first live
  report names the first unimplemented surface instead of failing at load;
- `WS2_32!accept` is a caller-naming stub: `RtlCaptureStackBackTrace` gives the caller,
  `describe` maps it to module+RVA, it returns `INVALID_SOCKET` and sets
  `WSAENETUNREACH`;
- a last-chance exception filter logs `ENTRY FAULT rip=... module+0x...` if entry
  faults before a stub;
- `examples/run.rs` maps the prepared image and the four title DLLs, binds main and
  title imports, writes `loader-report.txt`, runs TLS callbacks and entry.

Loader tests are 11 (3 prepare, 5 bind, 2 plan, 1 TLS); workspace tests and clippy
clean. The title has **not** been launched; the run waits for the maintainer's
confirmation and `tools/game.lock`. The first live report follows
`docs/BOOT_REPORT.md`, failure first. If the first line is `accept`, it is a result
about the title and names the caller, not a loader bug.

## 2026-12-02 - No blocking questions; bind-only report; live request queued

**Process rule.** No blocking question dialogs. Access, a long run or a direction
change goes into `docs/REQUESTS.md` (what, why, cost, if refused, exact command), then
the turn ends and the coordinator answers in the next prompt. The title launcher is
mechanical: take `public-v082\tools\game.lock` with `CreateNew`, launch one bounded
instance, release the lock in `finally`, and report the first failure line. The lock
was held by an RT probe at this session's end, so nothing launched.

**Bind-only run.** `--no-entry` maps the prepared image and four title DLLs, redirects
static TLS (index 2, **53,246 loads patched**), and binds without running title code:
main **1 HLE / 476 host / 72 title / 38 missing**, first missing
`xmem.dll!XMemAlloc`; XboxBvhBuilder 55 host/2 missing (`d3d12_xs!`
`D3D12SerializeVersionedRootSignature`, `xmem!XMemVirtualQuery`), amd_fidelityfx 22
host, libHttpClient 198 host, Bink 58 host/2 missing (`xmem!XMemFree`,
`xmem!XMemAlloc`). Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-bind-only.md`.

**Live entry request.** `docs/REQUESTS.md` has the exact lock-aware command, bounded to
120 s, and what it will teach: first called missing import (module/symbol/address/
provenance), whether `accept` is called and by whom, and whether TLS/entry work. If
refused, the fallback is offline `xmem` implementation, not a launch.

No title launch.

## 2026-12-02 - xmem HLE over riptide-mem; 38 -> 25 missing, none stubbed

**xmem.** `crates/riptide-loader/src/hle/xmem.rs` now binds 13 exports over
`riptide_mem::AddressSpace`: reservation, commit, physical allocation, mapping,
refcount and release are the model's, while Windows supplies the bytes (placeholder, a
pagefile-backed section, `MapViewOfFile3`). Every export has a `SignatureClaim` in
`src/bind.rs`. `set_main_base` is wired so `XMemAlloc` can reach the title's own
`__XMemAllocationHooks__`.

**Serializer alias.** `d3d12_xs.dll!D3D12SerializeVersionedRootSignature` routes to the
checked host export `d3d12.dll!D3D12SerializeVersionedRootSignature`, under a signature
claim and `HOST_ALIASES`; it is counted as host, not HLE. A pure serializer with no
device or console handle. If the first live run disagrees, it moves to an owned
implementation.

**Scoreboard.** Bind-only: main **13 HLE / 477 host / 72 title / 25 missing**; all four
title DLLs at **0 missing**. The 38 -> 25 drop is 12 main `xmem` imports, one serializer
alias, plus the title DLLs' `xmem` uses. First missing is
`d3d12_xs.dll!D3D12ConfigureVirtualMemoryX`.

**Classification.** `docs/evidence/2026-12-02/2026-12-02-missing-classification.md`
lists all 25 with the translator reference and why each is deferred. None is a stub:
9 `AcpHal`, 5 `chad`, 5 `xapu` (audio), 2 `d3d12_xs` (device), 2 `xg_xs` (resource
model), 1 `XCRDAPI` (storage), 1 `GameInputCreate` (COM object graph). `accept` stays
the only deliberate loud failure and is bound, not missing.

**No launch.** The lock is free, but the first live request is unanswered and the
coordinator said not to queue a second one. The next offline surface is
`GameInputCreate`.

Tests: `riptide-loader` 19 (6 xmem, 2 HLE), clippy clean.

## 2026-12-02 - Live run 1: one trap call, then the title asserts

**Instrument.** Every unresolved import now gets its own thunk under
`UnimplementedPolicy::Report`: the first call prints `MISSING-CALL <dll>!<symbol> from
<module>+0x<rva> -> <failure>` to stderr and tracing, later calls are counted, and the
return is the symbol's failure shape (`E_NOTIMPL` for an HRESULT, zero for a pointer,
handle, BOOL or count). The report says `traps bound: 25`; a trap is never counted as
implemented. The entry-fault filter now also prints the last five IAT slots written.

**The run.** One instance, 120 s bound, lock created new and released in `finally`.
Result in `docs/evidence/2026-12-02/2026-12-02-loader-live-1.md`: exactly one missing
call, `d3d12_xs.dll!D3D12ConfigureVirtualMemoryX`, from
`game_scarlett_master.exe+0x1e1cfe5`. It returned `E_NOTIMPL` and the title raised
`STATUS_BREAKPOINT` (`0x80000003`) at `+0x1e1cfe9`. No second missing call; `accept`
was not called. The first call was the first name in the missing list, so the
classification order was good rather than lucky.

**Implemented the named call.** `src/hle/d3d12_xs.rs`: validate the 0x20-byte
configuration, fill `lowest`/`highest` from `GetSystemInfo`, return `S_OK`; no device.
Claim added. Bind-only is now **14 HLE / 477 host / 72 title / 24 missing**, all title
DLLs at 0. First missing is `D3D12XboxCreateDevice`, which is renderer-bound; run 2 is
requested in `docs/REQUESTS.md` to learn whether it or another surface is actually
called next.

Tests: `riptide-loader` 23 (6 xmem, 4 d3d12_xs, 2 HLE), clippy clean. No second run
launched.

## 2026-12-02 - Live run 2: a dynamic dependency, not an import

**Run 2.** One instance, 120 s bound, lock released in `finally`.
`D3D12ConfigureVirtualMemoryX` returned `S_OK` (flags 0, 4 page-table pages, 0
preserved). No `MISSING-CALL` followed. Windows recorded `STATUS_BREAKPOINT`
(`0x80000003`) at title RVA `0x5a91c21`; disassembly at `0x5a91bd0` shows the assert
after a negative HRESULT, and the chain reaches `LoadLibraryExW("xgameruntime.dll")`.
The host has no such DLL, the load returned null, and the title asserted. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-2.md`.

**Kernel loader HLE.** `src/hle/kernel.rs` now binds the loader calls the title
imports: `LoadLibraryExW/A`, `LoadLibraryW/A`, `GetProcAddress`, `GetModuleHandleW/A`
and `FreeLibrary`. Console DLL names get a stable pseudo handle; title images return
their mapped base; anything else goes to the host. `GetProcAddress` resolves HLE
exports and logs `MISSING-EXPORT <dll>!<name> from <module>+0x<rva>` once, returning
null for a name we do not implement. Null is the correct failure for a lookup and does
not move the failure away from the name.

**xgameruntime.** `src/hle/xgameruntime.rs` marks the DLL as ours with no exports yet,
so the load succeeds and run 3 will name the first runtime export the title asks for.

Bind-only: **21 HLE / 470 host / 72 title / 24 missing**, 24 traps, all title DLLs 0.
The missing table did not move: this was a dynamic dependency, not a static import.
Tests: `riptide-loader` 26 (3 prepare, 5 bind, 2 plan, 1 TLS, 6 xmem, 2 HLE, 4
d3d12_xs, 3 kernel), clippy clean. Run 3 requested; not launched.

## 2026-12-02 - Live run 3: six runtime exports, one resolution block

**Run 3.** One instance, 120 s bound, lock released in `finally`. The load of
`xgameruntime.dll` succeeded; the title resolved six exports in a single 4 ms block,
all null, then hit the same assert at `+0x5a91c21`. Order:
`QueryApiImpl`, `InitializeApiImpl`, `InitializeApiImplEx`, `InitializeApiImplEx2`,
`XErrorReport`, `UninitializeApiImpl`. It is not a retry: the title's runtime stub
builds its function table once. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-3.md`.

**Implemented the six.** `src/hle/xgameruntime.rs`: the three initialisers log and
return `S_OK`; `UninitializeApiImpl` is a no-op; `XErrorReport` logs the HRESULT and
message; `QueryApiImpl` clears the out pointer, logs
`MISSING-QAPI provider=<guid> iid=<guid> from <module>+0x<rva>` once per pair, and
returns `HRESULT_FROM_WIN32(ERROR_NOT_SUPPORTED)`. No runtime area is faked.

**ADR 0008.** `docs/decisions/0008-dynamic-console-dependencies.md` records the rule:
a static import census is a lower bound; `LoadLibraryExW` and `GetProcAddress` are part
of the ABI. Pseudo handles are stable per module, come from a leaked one-byte
allocation outside every image, and are kept in name and handle maps so they cannot
collide or be reused. A missing dynamic export is a named null, not a success stub.

Bind-only is unchanged at **21 HLE / 470 host / 72 title / 24 missing**, 24 traps:
these were dynamic exports, not imports. Tests: `riptide-loader` 30 (including 4
xgameruntime), clippy clean. Run 4 requested; not launched.

## 2026-12-02 - Live run 4: runtime works; input is the next blocker

**A false start first.** The first run-4 launch used a `run.exe` built before the six
runtime exports existed and reproduced run 3. That is not evidence about the new code.
The release runner was rebuilt and the approved run repeated once with the corrected
binary; the lock was taken and released each time. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-4.md`.

**Corrected run.** `D3D12ConfigureVirtualMemoryX` returned `S_OK`;
`InitializeApiImplEx2` ran with version 109083579393810, build 112098646433501, flags
2, options null. The title asked for five runtime areas through `QueryApiImpl` from
`+0x55de08c`, all logged in first-seen order and all `NOT_SUPPORTED`; it tolerated
them. Then it called `GameInputCreate` from `+0x59258c8`; the trap returned
`E_NOTIMPL` and the title asserted at `+0x5925915` — a **new** address. Input is on the
boot path, which is the condition ADR 0006 set.

**Input object.** `src/hle/gameinput.rs` returns `S_OK` and a real static COM object
with the console's 22-slot table: `QueryInterface` clears out and returns
`E_NOINTERFACE` (IID logged), `AddRef` 1, `Release` 0, timestamp from
`GetTickCount64`. Every input method logs `MISSING-GAMEINPUT <method> from
<module>+0x<rva> -> failure` once and returns `E_NOTIMPL` or zero; no reading or device
is fabricated. ADR 0009 records that this is a boot instrument, not the input layer.

Bind-only: **22 HLE / 470 host / 72 title / 23 missing**, 23 traps, all title DLLs 0.
`GameInput.dll #1` moved from missing to HLE. Tests: `riptide-loader` 35 (5 gameinput),
clippy clean. Run 5 requested; not launched.

## 2026-12-02 - Run 5 blocked; stale-binary launcher made structural

**Launcher.** `tools/run-bounded.ps1` is now the canonical launch path. It always runs
`cargo build --release` first, computes the runner's SHA-256, refuses a hash change
before taking the lock, takes `game.lock` with `CreateNew`, rechecks the hash
immediately before `Start-Process`, passes `--runner-hash` so `loader-report.txt` names
the exact binary, and releases the lock in `finally`. The cache guard refuses paths
inside the repository. The run 4 false start cannot recur through this path.

**Run 5 attempt 1 blocked.** The launcher rebuilt and hashed the runner
(`sha256=1C735790555FE1755805A8CC1AD52DB193A0DE8DD1840F2309D2C9029D600BCC`) and stopped at
`LOCK HELD` before launching. The lock file exists but no process holds it: exclusive
open succeeds, it is empty, created 06:02:13, and no game/runner/RT probe process is
running. It is under the documented 45-minute stale threshold, so it was not removed.
Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-run5-blocked.md`. No title
process ran; run 5 remains unperformed.

Tests: `riptide-loader` 35, clippy clean.

## 2026-12-02 - Run 5 after the lock cleared: input named, storage is next

**Launch.** The leftover lock disappeared on its own. The approved run was executed
through `tools/run-bounded.ps1`: it rebuilt, recorded runner
`sha256=1C735790555FE1755805A8CC1AD52DB193A0DE8DD1840F2309D2C9029D600BCC`, checked it
before the lock and again before launch, and released the lock in `finally`.

**Result.** `GameInputCreate` passed. The first input method was
`RegisterDeviceCallback` from `+0x592586e`; its failure was **tolerated**. The fatal
surface was `XCRDAPI.dll!DStorageGetFactory` from `+0x1d8e4f5`: the trap returned
`E_NOTIMPL` and a null factory, and the title asserted at `+0x1d8e505` — a third new
address. The five runtime-area queries repeated and were tolerated. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-5.md`.

**Storage factory.** `src/hle/dstorage.rs` now binds `DStorageGetFactory`: real factory
IID `{62959d11-d45f-4884-a0a3-f7862ea243ae}`, real static COM object with the 16-slot
table, working `IUnknown`, and `SetStagingBufferSize` stores the value and returns
`S_OK`. `OpenFile`, `CreateStatusArray`, `CreateQueue` and the rest log
`MISSING-DSTORAGE <method> from <module>+0x<rva>` once and fail. ADR 0010 records it as a
boot instrument, not the streaming layer.

Bind-only: **23 HLE / 470 host / 72 title / 22 missing**, 22 traps, all title DLLs 0.
Tests: `riptide-loader` 41 (6 dstorage), clippy clean. Run 6 requested; not launched.

## 2026-12-02 - Run 6 blocked by an active RT run

The canonical launcher rebuilt and hashed the runner
(`sha256=5A877AABF9C258AA910C1DECAB5FBEDE0BDEB810EA4957171C646507B306D210`) and stopped
at `LOCK HELD` before launching. The holder is active:
`victory-rtcache.exe run <title> --console series-x --execute` (PID 1556, started
06:18:01, 305 s CPU), lock content `23016 m2c-fallback`. It is fresh and not stale, so
it was not removed and no title process ran. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-run6-blocked.md`.

**ADR 0010 scoping.** The storage factory is a boot instrument only. If run 6 names
`OpenFile` or `CreateQueue`, storage stops being an instrument and becomes its own
DirectStorage/BCPack milestone; if the assert moves without a storage method, the
factory object alone was enough and storage stays deferred. Neither branch permits a
fabricated file, queue or completion. Commit `3b6e0d3`.

Tests: `riptide-loader` 41, clippy clean.

## 2026-12-02 - Run 6: factory alone was enough; assert moves to graphics

**Run 6.** Launched through `tools/run-bounded.ps1` with runner
`sha256=5A877AABF9C258AA910C1DECAB5FBEDE0BDEB810EA4957171C646507B306D210`. The storage
factory returned `S_OK`, `SetStagingBufferSize` was accepted, and **no `MISSING-DSTORAGE`
method was named**. The five area queries and `RegisterDeviceCallback` were tolerated.
The title asserted at a new RVA, `0x2237178`, in a graphics/feature dispatch path: it
checks `[rsi+0xc] != 0` after a feature-flag call. No missing import or storage call
precedes it. Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-live-6.md`.

**ADR 0010 outcome.** Second branch: the factory object alone was enough at this point.
Storage stays a deferred milestone; no file, queue, status array or completion exists.

**Instrumentation.** `examples/run.rs` now installs a vectored exception handler for
`STATUS_BREAKPOINT`. The title's own handler hides these from the unhandled-exception
filter; the VEH logs `BREAKPOINT rip=… <module>+0x…`, `rsi`, and twelve caller frames
before passing the exception on unchanged. Run 7 will name the graphics path instead of
guessing it.

Bind-only: **23 HLE / 470 host / 72 title / 22 missing**, 22 traps. Tests:
`riptide-loader` 41, clippy clean. Run 7 requested; not launched.

## 2026-12-02 - Run 7: the assert is a title heap lookup miss

**Run 7.** Launched after an active `victory-rtcache` job released the lock, through
`tools/run-bounded.ps1` (runner
`sha256=87AA1D8FA11A1A29CA5B62CC1A9AF2A9510B971ADA18A659C0F7D397BE875229`). The VEH
caught the title assert before its own handler:

- `rsi=0xd01539b00`, owner **private/heap**, not a GameInput/DStorage object, vtable,
  pseudo handle or mapped image;
- the 0x28-byte struct is zero: `[rsi]=0`, `[rsi+0xc]=0`; `+0x30=0x1b60` is the next
  heap block, outside the allocation;
- creation site is title code `0x2236d85` (allocate 0x28, zero it with `0x582a610`);
- the struct is passed to `0x2236e00`, which calls a table lookup `0x56eb10`; the lookup
  fails, jumps to `mov ecx,[rsi+0xc]`, and asserts because the output is zero.

**No HLE return is at the creation site.** The field is an output of the title's lookup,
not one of our objects. `+0xc` was not set to a fake value.

Frames: int3 `+0x2237178` <- `+0x2236dae` <- `+0x2240eab` <- `+0x81b253` <-
`+0x53ec04f` <- `+0x53ebf3a` <- `+0x661f0` <- `+0x1d109c9`. The lookup table walk is at
`0x56eb30` (entry size 0x100, count at `[rcx+0xc04]`), keyed by the pointers passed from
`0x2236e5d..0x2236e6e`.

**Launcher fix.** Cargo writes progress to stderr; under `$ErrorActionPreference='Stop'`
that terminated the launcher before its exit-code check. The build now runs with
`Continue`, then the explicit exit code is checked. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-7.md`.

Tests: `riptide-loader` 41, clippy clean. Next is offline decoding of the lookup
(`0x56eb10` / `0x643cd0` and its key); no run 8 until a real change is known.

## 2026-12-02 - QAPI hypothesis tested against the lookup: rejected

The leading hypothesis was that `[rcx+0xc04]` counts runtime areas we declined, and the
lookup key is one of the five GUID pairs. The code does not fit:

- `0x643cd0` is a TLS getter (`gs:[0x58]` → `+0x7f0`), not a QAPI registry.
- `0x643d60` initializes a 0xc10-byte thread-local path cache
  (`[+0xc00]=0x1_00000000`, `[+0xc08]=0`, `[+0xc0c]=0`).
- `0x643c90` tests `/`, `\`, `:` — a path predicate.
- `0x968480` parses drive/UNC prefixes and hashes them (`0xb37535d9`, `0x46b0fb26`,
  `0x5dccb711`).
- The key at `0x678d1bb` contains UTF-16 `D:\LocalDumps` / `D:/LocalDumps`.
- The five QAPI GUIDs are at `0x5f41040`…`0x5f41180`; none is passed to `0x56eb10`.

So the lookup is a virtual path/mount resolver and the key is a path. The direct QAPI
hypothesis is false. A runtime area may still populate mounts, but that has to be shown;
the next step is to find the mount producer and why `D:\LocalDumps` is not resolved.
`D:` exists on the host; `D:\LocalDumps` does not. The directory was not created and
`+0xc` was not faked. Evidence updated in `2026-12-02-loader-live-7.md`.

## 2026-12-02 - Fixed G:/T: mounts from the translator's known-good config

**Mounts.** `src/mounts.rs` maps `G:` to the title/package folder and `T:` to
`<cache>/temp` with `DefineDosDeviceW` (`DDD_RAW_TARGET_PATH`, the `subst` mechanism).
Each mapping is probed with `GetFileAttributesW(<letter>:\)`; a refused mapping or an
unreadable root is a hard error, not a silent fallback. `mount_fixed` creates the temp
root and mounts G then T before entry. Bind-only does not mount.

**Why.** The translator's `files.rs:66-83, 855-856` fixes G: (package) and T: (temp);
run 7 showed the title's `+0x2237178` assert is a path/mount resolver asking for
`D:\LocalDumps`. Run 8 tests whether those expected roots change that. `D:` is not
mounted, `D:\LocalDumps` is not created, and `+0xc` is not written.

**ADR.** 0011 records the mount decision and its file-HLE fallback if a host letter is
occupied. ADR 0010 now records the rejected QAPI-registry hypothesis so it is not
repeated.

Tests: `riptide-loader` 44 (2 mounts, including a real G:/T: map/probe/unmap), clippy
clean. Run 8 requested; not launched.

## 2026-12-02 - Run 8: mounts succeed, assert stays, OpenFile named

**Mounts.** G: mapped to the title folder and T: to `<cache>/temp`; both probes passed
and entry ran. The `+0x2237178` assert stayed at the same site with the same zeroed
`rsi`; the mounts did not stop the failing path lookup. The full path was not recovered
by that run's stack scan.

**New activity.** `DStorage OpenFile` was called from `+0x28c8c21` and failed; a sixth
QAPI pair (`b884675d-…`) appeared. Both were tolerated before the same assert. Per ADR
0010, naming `OpenFile` changes storage from a boot instrument to its own DirectStorage/
BCPack milestone; no file, queue or completion is faked.

**Instrumentation.** The VEH now scans the stack (0x4000), every general register
(0x200 each) and the key buffers (`0x74539f6`, `0x678d1bb`) for UTF-16 and ASCII
path-like strings, so a run can log the full path. It still passes the exception on.

No `D:\LocalDumps` was created, no `+0xc` was written. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-8.md`. Tests: 44, clippy clean. Run 9
requested; not launched.

## 2026-12-02 - Run 9: path recovered; mounts are not the cache producer

**Path.** The expanded VEH scan recovered the two keys at `+0x2237178`:
`appdata0.rpf` in the key buffer and `D:\LocalDumps` as the root literal. The title is
searching for its appdata package under the default root, not under the mounted package.
The title folder has `appdata0.rpf` (8,880 bytes), and `G:` maps there, but the lookup
never asks for `G:\appdata0.rpf`.

**Second rejected hypothesis.** G:/T: mounted and probed, yet the failing site and its
zeroed output did not move. Per-process DOS devices do not populate the title's internal
path cache; the roots come from the platform layer/config. Recorded in ADR 0011.

**New facts.** `DStorage OpenFile` was called and tolerated (`+0x28c8c21`); storage is
now its own DirectStorage/BCPack milestone in ADR 0010, deferred and not faked. A sixth
QAPI pair, `b884675d-b738-4a9c-815d-9a9a1e0c6c9b`, appeared and was tolerated; the
six-pair table is in the run-9 evidence.

**Next.** Instrument the path-taking HLE APIs (`CreateFileW/A`, `GetFileAttributesW/A`,
`FindFirstFileW/A`, `CreateDirectoryW/A`, `SetCurrentDirectoryW/A`, …) to log the full
path and caller, and identify what registers `D:\LocalDumps` / the appdata root. No run
10 until that is testable. No `D:\LocalDumps` directory, no `+0xc` write. Tests: 44,
clippy clean.

## 2026-12-02 - Mount cleanup fix; path-API logging

**Mount leak.** The G:/T: mappings outlived the process: removal used only
`DDD_REMOVE_DEFINITION`, which fails on a mapping created with
`DDD_RAW_TARGET_PATH`. `unmount_at` now uses both flags; `mount_fixed` returns a
`Mounts` guard that unmounts on normal return; and the launcher removes both letters in
`finally` because `ExitProcess` bypasses the guard. The leftover mappings were removed
and `subst` is empty after tests. ADR 0011 records it.

**Path logging.** `src/hle/files.rs` wraps `CreateFileW`, `GetFileAttributesW/ExW`,
`FindFirstFileW`, `CreateDirectoryW`, `DeleteFileW` and `MoveFileExW`: it logs the first
`(api, path)` with the caller as `TITLE-PATH` and forwards to the host. G:/T: are real
DOS devices, so no rewrite is needed. Bind-only is now **30 HLE / 463 host / 72 title /
22 missing**; claims 42; tests 45.

**Source checks for `D:\LocalDumps`.** The title imports only `GetModuleFileNameA/W`
from root-getting APIs; it does not import `GetCurrentDirectory`, `GetTempPath`,
`SHGetKnownFolderPath` or an `XPersistentLocalStorage` export. `MicrosoftGame.Config`
declares persistent storage size but no path; `appdata0.rpf`, the game-config binary and
the layout XML contain no `LocalDumps` string. The literal is in the exe at `0x678d1bb`,
next to `upload_file_minidump` and `ForceUseLocalServices`.

Run 10 requested to see the actual path API calls; not launched. No `D:\LocalDumps`
directory, no `+0xc` write.

## 2026-12-02 - Run 10: the root is right; OpenFile is the blocker

**Path log.** `TITLE-PATH GetFileAttributesW "G:\\appdata0.rpf" from +0x28c8bfe`
succeeded, then `MISSING-DSTORAGE OpenFile` from `+0x28c8c21` failed. The mounts work;
the package file is at the right root. `D:\LocalDumps` is the crash-reporting fallback:
after the assert the title writes `T:\<guid>.dmp`, and the literal sits with
`upload_file_minidump` / `ForceUseLocalServices` in `.rdata`. It is not a game-data root
and was not created.

**No storage API in the 22.** The missing imports are `d3d12_xs`, `chad`, `xg_xs`,
`xapu`, `AcpHal`; the title imports only `GetModuleFileNameA/W` from root-getting APIs.
The configs contain no `LocalDumps`. The root was never the bug.

**OpenFile.** `DStorageGetFactory` slot 4 now opens the host file for reading and
returns a real file object: real `IUnknown`, `Release` closes the handle, and the file
methods are named failures. No queue, read or decompression is faked. A test opens a
real temp file and checks AddRef/Release.

**Mounts.** The launcher's `finally` cleaned G:/T: after the run; `subst` is empty.
Tests: 46, clippy clean. Run 11 requested; not launched. No `D:\LocalDumps` directory,
no `+0xc` write.

## 2026-12-02 - Run 11: OpenFile works; device is the new blocker

**Storage broke through.** `DStorage OpenFile` succeeded and the title opened
`G:\appdata0.rpf`, `common.rpf`, `movies.rpf`, `shaders.rpf`, `anim.rpf`, `data.rpf`,
`levels.rpf`, `navmeshes.rpf`, `packs.rpf`, `textures.rpf`, `audio.rpf` and `script.rpf`
through `CreateFileW`. No `MISSING-DSTORAGE` method was named; queues/reads wait for a
run that asks.

**New blocker.** `MISSING-CALL d3d12_xs!D3D12XboxCreateDevice` from `+0x24785bc`,
then a new assert at `+0x19f4f58`. This is the device fork.

**ADR 0012 + implementation.** The device is now a labelled boot instrument: a 160-slot
table, real `IUnknown`, `NodeCount` 1, the `+0x18` out-of-line byte non-zero, and named
`MISSING-D3D12` failures for queue/allocator/list/pipeline/descriptor/resource/fence/
query methods. No renderer, resource or capability is faked; N3 owns the real device.

**QAPI.** Three new pairs, including the translator's storage provider
`f4faf4d4…/41a4e10c…` (pair 8). All tolerated; the title used `CreateFileW`. The full
table is in the run-11 evidence.

Bind-only: **31 HLE / 463 host / 72 title / 21 missing**, first missing
`chad.dll!XDspActivate`; 21 traps. Tests: 48. Run 12 requested; not launched. No
`D:\LocalDumps` directory, no `+0xc` write; `subst` empty.

## 2026-12-02 - Run 12: device created; first device calls named; N3 boundary

**Run 12.** The ADR 0012 boot device was created (`D3D12XboxCreateDevice` succeeded).
The first device calls were:

- `[rax+0xd0]` → slot 26 `GetCustomHeapProperties`, caller `+0x2478713`;
- `[rax+0x40]` → slot 8 `CreateCommandQueue`, caller `+0x247878d`;

both `E_NOTIMPL`, then the same `+0x19f4f58` assert. The boot table named the next
surface instead of pretending to be a device. The launcher now prints `MISSING-D3D12`
and slot 26 is named in the table.

**N0 storage is proven.** The real `OpenFile` opened the RPF set through `CreateFileW`
(appdata0, common, movies, shaders, anim, data, levels, navmeshes, packs, textures,
audio, script). No `MISSING-DSTORAGE` method was named; queues/read wait for a run.

**N3 entry.** Per the run-12 instruction, the wrapper chain stops here.
`docs/plans/N3-entry.md` sets the first real requirements: a real host device, real
`GetCustomHeapProperties`, a real `CreateCommandQueue`, then the first resource method.
No placeholder resources; no frame is claimed.

Tests: 48, clippy clean. No further loader run requested; the next step is the N3 entry
design, not another wrapper.

## 2026-12-02 - Run 13: the real device and queue; N0 is done

**N3 first slice.** `RIPTIDE_D3D12_REAL=1` (launcher `-RealDevice`) now sits behind the
instrument; the boot path remains the default for comparison (ADR 0013). The real path
creates a host `ID3D12Device` with `D3D12CreateDevice` (12_0, the adapter the host
picks), answers `GetCustomHeapProperties` for heap kinds 1/2/3 with
`kind=4/cpu_pages=3/pool=0` (custom, CPU-visible, no L0), and creates a real direct
`ID3D12CommandQueue` from `{kind=0, priority=0, flags=0, node_mask=1}`. Every method not
yet real still fails by name on the same 160-slot console table. No resource, heap,
descriptor or swapchain was created.

**Run 13.** The title accepted the host device and the direct queue, then asked for two
more device objects: `CreateFence` (slot 36, `[rax+0x120]`, caller `+0x1d0b300`) and
`CreateCommandQueueX` (slot 48, `[rax+0x180]`, caller `+0x2478819`, console descriptor
`{kind=2, flags=0, engine=1, queue=0}`). Both returned `E_NOTIMPL`; the assert moved to
`+0x2478826` (`rsi=0x80004001`), the slot-48 failure. Slot 48 is now named in the boot
table instead of logging `Device.Unknown`. The crash fallback wrote its dump on `T:`; no
`D:\LocalDumps` directory was created and `+0xc` was not written.

**The loader is done when the title creates its own device and queue.** Run 13 is that
point: the title created a real host `ID3D12Device` and a real direct
`ID3D12CommandQueue`, verified by `D3D12-DEVICE mode=real host=...` and
`D3D12-QUEUE created source=CreateCommandQueue ... kind=0 (DIRECT)` in the run log and
by the assert moving off `+0x19f4f58`. **N0 is complete; everything after this is the
renderer.** The next two real objects are `CreateFence` (slot 36) and
`CreateCommandQueueX` (slot 48); `docs/plans/N3-entry.md` records both. No run 14 is
requested until that slice is testable.

Tests: 52, clippy clean.

## 2026-12-02 - Run 14: fences and console compute queues real; first allocator named

**The fence and console-queue slice.** `CreateFence` (slot 36) now creates a real host
`ID3D12Fence` and keeps the console description (value at `+0x10`, flags, initial) on
the wrapper; `GetCompletedValue`, `SetEventOnCompletion` and `Signal` forward to the
host, and `Release` removes the wrapper from the fence registry. `CreateCommandQueueX`
(slot 48) maps the console description to a real host queue: the list kind is the
mapping, the host has no engine/pipe or queue index, and those are logged. The queue
mapping is logged once per distinct key:

`console kind=2 (COMPUTE) engine=1 queue=0 -> host type=2 (COMPUTE) priority=0 flags=0
node_mask=1`

so a later copy queue shows `kind=3 (COPY)` in the same place before it becomes a hang.
`Queue.Signal` forwards only fence objects in the registry; `Queue.Wait` and
`ExecuteCommandLists` stay named until a host command list exists.

**Run 14.** The title created five shared host fences (`initial=0, flags=0x1`) and four
real host COMPUTE queues (console engines 1, 2, 3 and engine 0/queue 1). It then called
`CreateCommandAllocator` (slot 9, `[rax+0x48]`, `edx=0` DIRECT) from `+0x2478b30` and
asserted at `+0x2478b34`. That is the first object on the resource path; an allocator
backs command lists but is not itself a GPU-memory resource. The first object that
holds actual GPU memory will be a resource or swapchain, named when asked.

Tests: 56, clippy clean. No run 15 requested until `CreateCommandAllocator` exists.

## 2026-12-02 - Run 15: real allocator; the port is a D3D12 implementation

**Allocator.** `CreateCommandAllocator` (slot 9) now creates a real host
`ID3D12CommandAllocator` from the console list kind and keeps the console kind at
`+0x10` with the host type next to it. `Reset` forwards to the host; the console's extra
allocation-callback method fails by name. The mapping is logged once
(`D3D12-ALLOCATOR map console kind=0 (DIRECT) -> host type=0 (DIRECT)`). Host
allocators are per list type; the next slice must compare a list's kind with its
allocator's kind before calling the host and fail loudly with both kinds if they differ.

**Run 15.** The DIRECT allocator was accepted. The title then called
`CreateCommandListX` (slot 73, `[rax+0x248]`, caller `+0x2478b77`) with the console
description `{kind=0 DIRECT, flags=2, nodes=1, barrier_batch=0}`, the same allocator,
a null pipeline and an out pointer; it asserted at `+0x2478b7b`. That is the next
requirement; no command list or GPU-memory resource exists yet.

**What 'native' means now.** The title issues its own D3D12 calls and we answer with
real host objects. `docs/ARCHITECTURE.md` now says it plainly: from N3 the port is a
D3D12 implementation with a real memory model and AOT shaders, not a translator
rewriting another API. The difference from the translator is memory placement and shader
compilation, not the API surface. The command IR remains the frame/replay record.

Tests: 58, clippy clean. No run 16 requested until `CreateCommandListX` exists.

## 2026-12-02 - Command list slice; run 16 blocked by the lock

**Command list.** `CreateCommandListX` (slot 73) now creates a real host
`ID3D12GraphicsCommandList` from the console description and the DIRECT allocator. The
wrapper keeps the console prefix (kind at `+0x10`, put/limits zero at `+0x18..+0x40` so
every inline record takes the table) and the console description at `+0x960`. `Close`
(slot 9) and `Reset` (slots 10 and 139) forward to the host. `Reset` and
`CreateCommandListX` compare the list kind with the allocator's kind first and fail with
both kinds and the caller RVA; a COMPUTE list over a DIRECT allocator cannot reach the
host.

**Flags decoded, not passed.** The host `CreateCommandList` has no flags argument. The
recovered console enum is `NONE=0`, `ENABLE_IB_CHAINING=1`; the observed `flags=2` is
neither, so it is logged as an unrecovered console-only recording hint.
`barrier_batch=0` means no explicit batching. If a later measurement shows the bit
changes barrier promotion or batching, the barrier policy must account for it.

**Stream counters.** Calls per list, lists created, draws, dispatches, copies and the
first list's first twenty calls (with callers) are recorded now; `frames` stays 0 until
`PresentX`, so `lists_per_frame` is reported as unavailable. The known recording slots
are named failures for this slice.

**Run 16 attempt 1: blocked.** The canonical launcher rebuilt the runner
(`sha256=719D2454179BB98C85F99B567FFECACF9F4B721E010F8E8801C2A0B72BB30062`) and stopped
at `LOCK HELD` before `Start-Process`. The lock is active (PID 22804, `lift-capture`), so
it was not removed. No title launched; evidence in
`docs/evidence/2026-12-02/2026-12-02-loader-run16-blocked.md`. The command-list slice has
no live evidence yet; rerun when the lock clears.

Tests: 61, clippy clean.

## 2026-12-02 - Run 16: 581 lists, frame pacing is the next requirement

**The list slice ran.** The title created 581 command lists and closed every one; DIRECT
and COMPUTE allocators matched every list kind, and no mismatch fired. The first list's
first calls were the two console pipeline syncs and Close:

`SyncBottomOfPipeX` (slot 132), `SyncTopOfPipeX` (slot 131), `Close` (slot 9).

No `Reset` was called in this phase: the title creates a list per use and closes it. The
stream counters after the loop are **lists=581, calls=591, draws=0, dispatches=0,
copies=0**; no recording call has arrived. The first list is DIRECT with `flags=0x2`; the
later lists are COMPUTE with `flags=0x6`. Both are unrecovered console-only bits, not
passed to the host; the trace now names the sync slots instead of `List.Unknown`.

**The assert is frame pacing.** `SetFrameIntervalX` (device slot 78) returned
`E_NOTIMPL` and was handled; `ScheduleFrameEventX` (slot 79) failed and the title hit
`+0x2478dee`. `Device.QueryInterface` at `+0x2481cd5` asked for console IID
`37c55d5a-b6af-efb0-6476-b2652a2dfdef`, got `E_NOINTERFACE`, and proceeded; it is
optional for now. The queryable interfaces behind the title's pacing path are not yet
needed.

**Next.** Frame pacing slots 78-81: `SetFrameIntervalX`, `ScheduleFrameEventX`,
`WaitFrameEventX` (which makes `lists_per_frame` real), `GetFrameStatisticsX`. The first
recording call remains the unknown after pacing. Tests: 62, clippy clean; no run 17
until the pacing slice exists.

## 2026-12-02 - Run 17: pacing accepted; descriptor increment size next

**Pacing (ADR 0014).** `SetFrameIntervalX`, `ScheduleFrameEventX`, `WaitFrameEventX` and
`GetFrameStatisticsX` are a host clock, not GPU objects. The interval was 33,333 us
(30 Hz); origin (kind 0) and flip (kind 2) were scheduled at offset 0. The title did not
wait: the next call is `GetDescriptorHandleIncrementSize` (device slot 15, heap type 0),
which returned `E_NOTIMPL` and was used as a size; the title asserted at `+0x19f4f58`.
The boot table now needs the real increment-size query before the first wait and the
first recording call.

**The stream shape is still the loading phase.** Counts are unchanged from run 16:
lists=581, calls=591, draws=0, dispatches=0, copies=0. The 581 lists are a warm-up, not
a per-frame count. They also show the title creates a list per use and closes it rather
than resetting; a renderer that pools and resets lists will beat the title's own pattern.
That is a legitimate native advantage, not a shim, and it is recorded for N4.

**Probed interface.** `Device.QueryInterface` at `+0x2481cd5` asked for
`37c55d5a-b6af-efb0-6476-b2652a2dfdef`, got `E_NOINTERFACE`, and proceeded. It is an
optional probe, recorded in the N3 entry's probed-interface table; a later different IID
is a new fact.

Tests: 65, clippy clean. No run 18 until `GetDescriptorHandleIncrementSize` exists.

## 2026-12-02 - Run 18: increment size, first GPU resource, resource policy

**Increment size and descriptor heap.** `GetDescriptorHandleIncrementSize` (slot 15)
forwards the heap type to the host and returns the host's own number: run 18 saw
`kind=0 (CBV_SRV_UAV) -> host size=32`, and the title accepted it. `CreateDescriptorHeap`
(slot 14) is a real host `ID3D12DescriptorHeap` with the console description kept and the
shader-visible bit preserved; the host CPU/GPU handles are returned as-is, no descriptor
copy. The title did not call `CreateDescriptorHeap` in this run, so that path is tested
but has no live call yet.

**First GPU resource.** The title then called `CreatePlacedResourceX` (device slot 133)
at one of its own VAs, state `0xffffffff` (UNDEFINED), before any descriptor heap. It is
the first GPU-memory call. Per the standing rule it was not wrapped: the resource policy
was written first (`docs/plans/N3-resource-policy.md`, ADR 0015).

**Policy.** Every resource is a real host `ID3D12Resource`; title placement comes first,
using `riptide-mem`'s pages and aliases, not a copy. Descriptor heaps are real host heaps
and the title writes through the host CPU handle; our descriptor copy count is zero.
When placement is unavailable, the call returns a named `RESOURCE-PLACEMENT` failure and
counts it; no silent committed copy. A debug stand-in is opt-in
(`RIPTIDE_DEBUG_RESOURCE_COPY=1`), labelled `DEBUG-COPY`, counted, and never used for
evidence. A `Copy*` the title records is the title's own copy, counted separately.

**Stream counts.** Still the 581-list loading phase: lists=581, calls=591, draws=0,
dispatches=0, copies=0. They did not change with the increment query or the resource
call. The first recording call is still ahead, after the resource path.

Tests: 68, clippy clean. No run 19 until the first-resource slice exists under the
policy.

## 2026-12-02 - Run 19: the first resource is a write-heavy 174 MiB buffer

**The first resource.** Slot 133 was called with a buffer at title VA `0x162f0000`:
dimension 1, width 182,452,224 bytes (174 MiB), height 1, mips 1, format 0,
`flags=0x20004` (ALLOW_UNORDERED_ACCESS plus a console bit), console layout 1,
initial layout `0xffffffff` (UNDEFINED). The classifier assigned **write-heavy**: the
GPU writes this buffer, exactly the class ADR 0015 says must not live over system
memory.

**The policy held.** The call returned the named `RESOURCE-PLACEMENT` failure with the
VA, description and caller RVA; no host resource, committed copy or debug copy was
created; the title asserted at `+0x19f4f58`. This is the translator's 185 MB in-place
lesson made concrete: the first big resource is the constants/skinning span itself, the
one the translator placed and lost on.

**Cross-reference: this is the translator's 174 MB span.** The size is exactly
`0xAE00000 = 182,452,224 = 174 MiB`, and the call returns to `+0x1e86853`, inside the
routine `victory-gpu/src/port.rs:4-5` identifies at `+0x1e86440` as the one that reserves
the 185 MB graphics heap. `port.rs:15-24` places the title's 174 MB buffer at
`0x34e10000` (at `+0xB00000` in the 185 MB stretch) - "where its ring of constants lies,
and what the skinning passes write through one view of all of it". Our VA `0x162f0000`
fits the same layout (stretch base `0x16240000`).

**What the `0xae00000` traffic line is.** `copystat.rs:186-188` defines `RANGES` "per
source range"; `copystat.rs:1423-1435` prints `copied from {src:#x}+{len:#x}`. So the
line is the **upload source**, title memory to the card, not a readback: the title writes
the span on the CPU (`port.rs:20-21`: 17 MB a frame in ~600 pieces; the line quoted from a
live translator log, outside this repository, showed ~1.2 MB a frame). Copy-back is the
separate `COMPARED`/`Shadow::copy_back` stat (`copystat.rs:283-289`, `shadow.rs:4005-4076`),
87 MB / 23 ms at 9k+ draws (`riptide-journal.md:237-240`).

**CPU reads are the open question.** The translator's GPU-only copyback was rejected
because its shadow model has no CPU-read hook; "the title reads title memory directly
through data pointers, and the copy-back *is* the sync" (`:222-240`). That is a defensive
copy-back, not evidence that this buffer is read. Which buffers the title never reads is
what the translator "cannot observe" (`:239-240`).

**The next decision is ADR 0016.** The buffer is GPU-local; CPU writes are watched and
uploaded as dirty pages; CPU reads of GPU-written pages are watched and copied back only
when observed, counted. In-place placement stays rejected on measurement (`:355-372`:
copies 96.6 -> 46.6 MB and prepare 37 -> 27 ms, but GPU wait 1-3 -> 87-90 ms, fps 18.9 ->
7.6). `GPU_UPLOAD` does not remove the copy because the title writes its VA, not a `Map`
pointer. Slice 1 (run 20) creates the GPU-local resource and watches CPU access; upload
and readback land with `ExecuteCommandLists`, which the loader has not reached
(`draws=0 dispatches=0 copies=0`). No frame claim from that run.

The 581-list loading phase, the host increment size 32 and the pacing calls are
unchanged; the stream counts are still lists=581, calls=591, draws=0, dispatches=0,
copies=0. Tests: 72, clippy clean. No run 20 until ADR 0016 is approved and its slice 1
exists.

## 2026-12-02 - Run 22: the first GPU-local resource; the watch waits; the descriptor heap wall

**The resource is real.** Run 22 (`docs/evidence/2026-12-02/2026-12-02-loader-live-22.md`)
created the 174 MiB write-heavy buffer as a committed `D3D12_HEAP_TYPE_DEFAULT` resource:
title VA `0x239c0000`, host `0x2f2c29be260`, GPU `0x12000000`, size `0xae00000`,
alignment `0x10000`, `created_total=1`, `refused=0`. The title VA is a key; no copy was
made. This is the first real GPU resource the port has returned.

**An ABI bug found by a dump.** The first attempt (run 20) crashed in
`D3D12Core!GetResourceAllocationInfo` reading `0x12e180`. The host vtable thunk is
`(this, out, visible_mask, count, descs)` - the hidden result pointer is the **second**
argument - and the code passed `(out, this, ...)`, so the runtime used the stack as
`this`. The dump's module list and context located it (`D3D12Core+0x24361`, `rsi` a stack
address, `r9=0x12e180`). The call order was fixed and the resource was created.

**The watch waits for the mapping.** The title creates the placed resource before mapping
its physical pages, so the host range is `MEM_RESERVE` at creation
(`state=0x2000 protect=0x0 type=0x40000`, three placeholder regions). The watch is now
`watch_or_pend`: it stays pending, and `xmem::map_pages` calls `on_mapped` after
`MapViewOfFile3`; the range is guarded only when all 174 MiB is committed. Run 22 never
reached the mapping, so there is no `RESOURCE-WATCH armed` line and no CPU-touch count.
That is "not reached", not "never touches".

**The next wall.** The title asks for a shader-visible CBV/SRV/UAV heap of **1,245,184**
descriptors; the host caps it at 1,000,000 and returns `E_INVALIDARG` (`0x80070057`). The
translator's answer is a virtual descriptor heap with a 1,000,000-slot host heap, a null
slot past it, and descriptor copies (`descriptor.rs:2053-2103`,
`descriptor/host.rs:2162-2378`). That is a descriptor-capacity slice of its own. The run
then dumps at the title's own handler.

**Process.** The maintainer's rule is now in `PROCESS.md`, `NEXT.md` and
`docs/REQUESTS.md`: no blocking question dialogs; decisions go in `REQUESTS.md` with a
recommended default; reversible cheap defaults are taken and labelled. The slice-1 choice
is recorded there (option 1).

The 581-list loading phase, the host increment size 32 and the pacing calls are
unchanged; the stream counts are still lists=581, calls=591, draws=0, dispatches=0,
copies=0. Tests: 74, clippy clean. Next is the descriptor heap capacity; the watch is
ready for the first run that maps the buffer.

## 2026-12-02 - Runs 24-29: the descriptor heap is a 1,245,184-slot placement, not a host heap

**The cap worked.** The title asks for a shader-visible CBV/SRV/UAV heap of **1,245,184**
descriptors (39,845,888 bytes at 32). The host accepts a **1,000,000**-slot heap
(`DESC-HEAP-CAP`); its host GPU handle is valid. The cap is not the failure.

**The heap is placed.** The console description is followed by a placement
`{address, size}`; run 29's is `0x37e70000`, `39,845,888` bytes. The title requires the
CPU handle to equal that placement. Run 24's wrapper asserted at
`game_scarlett_master.exe+0x1cf336c` when the host returned a 64-bit pointer: `r14` was
the host handle, `rbx` the placement.

**The placement is not backed.** The host reports `MEM_RESERVE`, `protect=0`; the xmem
model says `Mapped` (soft pages). The first descriptor write (index 0) faults with a
write AV at the placement (run 25: `ExceptionInformation [1, 0x2e600000]`,
`+0x555e3b1`). `VirtualAlloc2(MEM_COMMIT)` and `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)`
at the whole range, at the 10 MiB host region, and at 64 KiB each all return
`ERROR_INVALID_ADDRESS` (487). The reservation is neither a committable private range nor
a replaceable placeholder of those sizes. The run now returns the named
`DESC-HEAP-BACKING` failure instead of an AV.

**Two host ABI fixes.** `GetResourceAllocationInfo` is `(this, result, mask, count,
descs)`; the swapped call crashed `D3D12Core` in run 20. `GetCPUDescriptorHandleForHeapStart`
and `GetGPUDescriptorHandleForHeapStart` are `(this, result)` with a hidden result
pointer; the missing argument crashed `D3D12Core` in run 23. Both were found from dumps.

**What is not answered.** No descriptor above 1,000,000 has been observed, because index 0
faults before the placement is backed. The tail watch is armed on the placement
(`start + 1,000,000*32`); it will report `tail_write_pages` once the shadow exists.
ADR 0017 proposes the virtual heap: a committed CPU shadow at the placement, a 1M host
heap, and descriptor copies only for the ranges a bind names. The backing method is the
open question; the cheap next probe is 1 MiB/2 MiB placeholder views.

Stream counts: `lists=581 calls=591 draws=0 dispatches=0 copies=0`. Tests: 75, clippy
clean. `docs/REQUESTS.md` has the virtual-heap decision block.


## 2026-12-02 - Run 34: the placement shadow is 10 MiB, the max descriptor index is 327,679

**The logical size was not the reservation.** The heap asks for 1,245,184 slots
(39,845,888 bytes), but the title's own `XMemVirtualAlloc` for the CPU placement is
**10,485,760 bytes** (`DESC-HEAP-RESERVE ... record=Some(Reservation { size: 10485760,
placeholder: false })`). The `placement.size` field is the logical shader-visible heap.
Run 34's `commit_range` now walks the placement while `AllocationBase` stays equal to the
placement and stops at the next allocation (`0x20eb0000`, `MEM_RESERVE`); the 174 MiB
resource starts one MiB later at `0x20fb0000`. The earlier count had treated the foreign
regions as committed and would have armed guards on the resource.

**The title writes the whole shadow.** `DESC-INDEX-MAX index=327679 nonzero=327680
stride=32 base=0x204b0000 backed_end=0x20eb0000 watched_bytes=10485760
first_write=0x204b0000 first_rip=0x7ff8cf0fe3b1`. All 2,560 pages (10,485,760 bytes) were
written; the first write is at `game_scarlett_master.exe+0x555e3b1`, the same routine run
25 saw. The samples are a free list, not live descriptors: slot 0 = 1, slot 1 = 2, ...,
slot 327,678 = 327,679, last slot = `0xFFFFFFFF`. The free list covers exactly the 327,680
slots the 10 MiB shadow can hold.

**No tail and no boundary crossing.** The logical tail at `0x22334800` is unbacked
(`DESC-HEAP-TAIL unbacked`, `tail_write_pages=0`), and there is no `DESC-SHADOW-AV`; the
title did not write at `0x20eb0000` in this run. The stream still has no
`ExecuteCommandLists` (`lists=581 calls=591 draws=0 dispatches=0 copies=0`).

**Decision.** `327,679 < 1,000,000`: identity slots + copy-on-bind. The host heap stays
1,000,000 slots; a bind copies only the named range from the shadow to the host heap at
the same index. The title can name at most its 327,680 shadow slots; indices above that
are outside its allocation, not a virtual tail to build. ADR 0017 is accepted with run 34
as its measurement.

**The crash is not the backing.** Runs 29-32 (no backing) and runs 33-34 (backed) all end
in the same title dump and the loader's breakpoint at `+0xcc2834`, before execution. The
next wall is still the title's initialisation, not the descriptor writes.

Tests: 76 (75 at run time; one commit_range test added after), clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-34.md`.


## 2026-12-02 - Run 35: the init stop is a QAPI assert, not a first-chance fault

The first-chance VEH now logs AV, illegal instruction, stack overflow, divide-by-zero and
privileged instruction, capped at 64 and passed on unchanged; the resource watch stays in
front of it. Run 35 produced **zero** `EXCEPTION` lines. The title stops at one breakpoint
in its own dump path (`game_scarlett_master.exe+0xcc2834`) after three QAPI providers are
refused from `+0x55de08c`:
`973a344e-24bf-4d0f-8457-56c534892b29`,
`e349bd1a-fc20-4e40-b99c-4178cc6b409f`,
`b884675d-b738-4a9c-815d-9a9a1e0c6c9b`.

The descriptor shadow repeats at a different placement (`0x4d0000`): 10 MiB backed, all
2,560 pages / 327,680 slots written, max index 327,679, free-list samples, no tail write,
no boundary AV. The stream still has no `ExecuteCommandLists`.

The next wall is the initialisation QAPI/assert, not the descriptor model. Copy-on-bind is
chosen and waits for the title to name `SetDescriptorHeaps` or
`SetGraphicsRootDescriptorTable`; their argument layout is not known yet, so it is not
guessed.

Tests: 76, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-35.md`.


## 2026-12-02 - Runs 36-44: null SRVs become real host descriptors; the UAV/CBV ABI is next

The first-chance VEH and the `D3D12-DEVICE QueryInterface` line named the device probe:
`54ec77fa-1377-44e6-8c32-88fd5f44c84c` (a modern standard device interface). The title
tolerates `E_NOINTERFACE` and continues. Its last unmapped call before the dump was
console device slot 18 at `+0x164efb`; the wrapper at `+0x164ee0` passes
`(resource, desc, handle)`, so console slot 18 is the standard `CreateShaderResourceView`
(the console table is +2 in this range).

The first four calls have `resource = 0`: the title initialises the heap with **null
SRVs** at consecutive shadow slots. Giving D3D12Core the shadow handle directly made the
host write into the runner (`D3D12Core+0x22e00`, `and [rsi], 0`) or null. Run 44 added a
heap registry: for a placed heap, translate `handle` to `host_start + index*32`, let the
host write the real descriptor into the host heap, then copy the 32 bytes back to the
shadow at the same index. The four null SRVs then succeed and the shadow holds real host
descriptors (`nonzero` drops by four).

The next calls are console slot 19 (UAV, wrapper `+0x16475f0`) and slot 17 (CBV). Their
arguments are not the standard `(resource, desc, handle)`: the UAV wrapper calls
`(arg1, NULL, arg2)` and keeps `arg3` for cleanup, and the title passes a stack pointer in
the handle/resource positions. The handlers reject safely; the title then reaches its own
breakpoint at `+0xcc2834` and dumps. The next slice reverses those two wrappers; it does
not probe the descriptor heap again.

The descriptor shadow is unchanged: 10 MiB, 327,680 slots, max 327,679, no tail write.
Stream counts: `lists=581 calls=591 draws=0 dispatches=0 copies=0`. Tests: 77, clippy
clean. Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-live-44.md`.


## 2026-12-02 - Run 47: standard CBV/UAV signatures work; bind still unproven

The three corrections from the review are in. `DESC-SHADOW-BOUNDS` now refuses any
descriptor handle whose offset is outside the 10 MiB / 327,680-slot shadow, before a host
call or a copy; the next committed region is the 174 MiB resource, so this is the guard
that makes a bad index a named error. The virtual tail heap is recorded in ADR 0017 as
**rejected by measurement** (10,485,760 bytes, 327,680 slots, max 327,679, no tail writes).

The view ABI now follows the standard signatures: CBV is `(desc, handle)`; UAV is
`(resource, counter, desc, handle)` with the handle on the stack. Null resources write a
zeroed 32-byte descriptor to both heaps without calling D3D12Core; the null-SRV host call
was the run-45/46 write AV. Unit tests use a fake host vtable to assert the CBV/UAV
argument order and the 32-byte shadow copy.

Run 47 completed four null SRVs, a CBV and a UAV, with **no first-chance exception**. The
title then called unmapped console device slot **70** (`call [rax+0x230]`, wrapper
`+0x4ecc800`) and asserted at `+0x19f4f58`. The descriptor cap and typed-creation path are
answered; the **bind path remains unproven** (0 draws, 0 executed binds, 0 descriptors
copied at bind). Tests: 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-47.md`.


## 2026-12-02 - Run 48: placed SRV of the 174 MiB buffer works; generic assert is next

Console device slots 70/71 are now `CreatePlacedSRVX` / `CreatePlacedUAVX`, matching the
translator (`device.rs:537`, `descriptor.rs:1842`). The call is `(resource description
[14 words], view description [16 words], handle)`; the address is words 10/11 of the view
description. A resource registry maps the title address to the live `ResourceObject`, so
the placed view uses the host resource already created for that address.

Run 48 completed four SRVs, a CBV, a placed SRV of the **174 MiB buffer**
(`address=0x37170000`, `dim=1`, `width=182452224`, `flags=0`) and a UAV, with no
first-chance fault. The title then hit its generic breakpoint at `+0x19f4f58`; there is no
further `MISSING-D3D12` call, so the next step is the caller chain, not another slot.

Status: the descriptor **cap** and **typed creation** are answered; the **bind path is
still unproven** (0 draws, 0 executed binds, 0 descriptors copied at bind). The shadow is
10 MiB / 327,680 slots, max 327,679; `DESC-SHADOW-BOUNDS` is enforced. Tests: 80, clippy
clean. Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-live-48.md`.


## 2026-12-02 - Run 51: the assert compares a boolean; shadow content contract is host-format

The breakpoint and first-chance paths now dump a bounded D3D12 call ring with HRESULTs,
the last view's shadow/host bytes and the heap ranges. Run 51 reached the assert with no
first-chance fault and **23 recorded calls, all `hr=0x0`**: five null SRVs, five null
UAVs, a CBV, a placed SRV of the 174 MiB buffer at `0x148f0000`, and a UAV. The last view
is the UAV at `0x13df0240`; its shadow and host bytes are zero.

The assert site is `call sub_2478440; test al, al; jne; int3`. Its immediate operand is
**AL**, the boolean return of `sub_2478440`; there is no descriptor pointer, handle, byte
or format field at the assert. `sub_2478440` is a subsystem state check (first calls
`0x5caba60`, a `0x300000050` structure, a function pointer, `test ax, ax`). This is the
**second** fork: a behavioural/earlier state mismatch, not console-format shadow reading.

ADR 0018 records the shadow content contract: **host-format descriptors + identity
copy-on-bind**, no console -> host translation on this evidence. The fork stays open only
if a later assert/validation names a descriptor byte/format operand or `sub_2478440` is
shown to read the shadow. Null views are zeroed and counted as `DESC-NULL-WRITTEN`
(10 in run 51); that is a named deviation, not the runtime null encoding.

The creation-time host call is not settled: runs 49/50 hit a D3D12Core write AV at the
placed-SRV call, run 51 completed it. That is a separate risk; it is not evidence for
console format.

Tests: 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-live-51.md`; ADR 0018.


## 2026-12-02 - Creation determinism: 0/40 AV, and the initialiser calls our device

Forty bounded real-device runs with the current instrumentation produced **0 AVs** and
40 asserts. The earlier runs 49/50 AVs are not reproducing. Both prior dumps resolve the
first-chance destination to the **same fixed `run.exe+0xa6303`**, not the shadow start or
the host heap start, so the prime "shadow handle reached the host" hypothesis is not
supported. The ten placed calls recorded distinct host handles and live
`ResourceObject`s. The AV is not named, and the instrumentation may be masking it; no
fix is claimed.

One-shot probes at `sub_2478440`'s return addresses (opt-in,
`RIPTIDE_TRACE_PROBES=1`) name the assert's callee: the vtable is **our
`device_vtable()`**, not a host object. Slot 26 is `get_custom_heap_properties`
(`out, this, nodes, kind`; kinds 1/2/3 return the out pointer), and slot 8 is
`create_command_queue`, which returns `S_OK=0`. The initialiser's `jns` treats 0 as
success and tail-jumps to `0x24787d1`; that continuation returns 0 and the caller's
`test al,al` asserts. The false is in our device behaviour/continuation, not the shadow
content.

The bind copy remains blocked: 0 draws, 0 executed binds, 0 descriptors copied at bind.
Tests 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0018.


## 2026-12-02 - AV context: host handle correct; continuation pointer is truncated

The run 49/50 minidumps carry the **first-chance AV** exception. Run 49's context:
`RIP=D3D12Core+0x22e00`, `RSI=run.exe+0xa6303` (destination), `R9/R15=0x232046c0220`
(translated host handle), `R12=0x8e40000` (shadow start), `R13=0x232046c0000`
(host_start), `R8=view description`, `RDX=host resource`. The destination is a stack
local at `RSP+0xb8`, a `.rdata` pointer; the host handle is correct. The shadow-handle
hypothesis is dead.

A pre-`7a9c817` (`e679f7b`) build with only a fault-time register dump produced **0 AVs
in 10 runs**. Together with the current 40, the count is **0/50**; the 2/3 failure is not
reproducible from that snapshot. The run 49/50 binary/PDB was overwritten, so frame names
are not recoverable with the current PDB.

With opt-in one-shot probes, run 56/58 hit a deterministic **continuation** AV at
`+0x2478813` (`call [rax+0x180]`): `rax` is exactly our `DeviceVTable`; the slot's pointer
is not in any module and its low 32 bits match the slot address. That is a
pointer-width/truncation signature in the device object/continuation, not a descriptor
handle. The probes are diagnostic; the AV does not reproduce without them.

The initialiser false itself is named: slot 8 is our `create_command_queue`, returns
`S_OK=0`; the `jns` tail-jumps to `0x24787d1`, whose continuation calls the bad
`[rax+0x180]` slot and returns 0 to the caller. The bind copy stays gated. Tests 80,
clippy clean. Evidence: `docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`;
ADR 0018.


## 2026-12-02 - Slot 48 plain read: the probe AV was an artifact

Run 59 dumped the whole 160-slot device vtable once at creation with plain reads and no
patching. Every slot is non-null because the default stub fills unimplemented slots; slot
48 is exactly our `create_command_queue_x` thunk (`run.exe+0x2dcc0`, expected == actual).
The probe-induced AV's "low 32 bits match the slot" signature is therefore an artifact of
the one-shot `int3` instrumentation. The pointer-width theory is retired.

The continuation's four slot-48 calls are `CreateCommandQueueX` with an HRESULT checked by
`jns`; the translator's `queue::create_x` returns `HRESULT`, so our `S_OK` is correct. The
continuation does not return that result directly; the final `AL=0`/assert is later. No
queue-return change is justified.

The launcher now copies `runner.exe`, `runner.pdb` and both SHA-256 files into the cache
beside every dump. Run 49/50's pair was lost to later builds; that process bug is fixed.
The rare AV remains unexplained (0/50) and is not being chased further. Bind stays gated.
Tests 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0018.


## 2026-12-02 - Queues and Device11 are healthy; the tail false is later

`0x4e9b660` is an HRESULT pass-through: on success it returns the same code; the loop
calls it with the queue HRESULT and tests `esi`, not its return. The four
`CreateCommandQueueX` calls are logged with out handles and console keys: engines 1/2/3
queue 0 and engine 0 queue 1, all COMPUTE, all S_OK. `Queue.GetDesc` is never called, and
the console description is now stored on the QueueObject anyway.

The tail queries `ID3D12Device11` (`54ec77fa-...`). `device_query` now forwards that QI to
the real host device and returns the host interface; the `MISSING-D3D12` line is gone, but
`+0x19f4f58` remains. So the false is **later than the four queues and the Device11 QI**.
Classification: not a queue count/coverage, not `0x4e9b660`, not the Device11 feature
query. The next trace is the remaining continuation.

The vtable dump is behind `RIPTIDE_VTABLE_DUMP=1`; normal runs are quiet. The rare 49/50
AV is left unexplained; runner/PDB preservation is in the launcher. Bind stays gated.
Tests 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0018.


## 2026-12-02 - Queue-kind and Device11 hypotheses ruled out

The translator's `queue::create_x` copies `x.kind` into the host description and does not
map `engine_or_pipe` to a kind. The title passes `kind=2` for all four queues, including
engine 0/queue 1; our HLE does the same. The queue-kind hypothesis is not supported.

The Device11 QI at `+0x2481cd3` is in a separate title function (`+0x2481ca0`), not in the
assert stack (`+0x19f4f54` <- `+0x580437e`). Forwarding it to the real host device removed
the `MISSING-D3D12` line but did not move `+0x19f4f58`; it is not the false.

One-shot probes at the continuation's later `test eax,eax` checks re-triggered the slot-48
probe AV before those checks, so they are not a valid trace. The non-patching call ring
now records each queue create (`engine`, `queue`, `out`, kind), but the remaining false is
in title code after the HLE calls and needs a non-patching instrument. No bind copy;
tests 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0018.


## 2026-12-02 - The false at 0x19f4f58 is named: a wrong host view slot, not a title check

Static CFG of `0x2478440..0x2479682` (one `.pdata` function, shared epilogue `0x24787a9`)
enumerated every path that returns `AL=0`. The selected one is
`0x247934c: je 0x24787a9` with `ESI` zeroed at `0x247932b`: the array builder
`0x161cef0` returned false because `CreateCommandAllocator` at `0x161d0a0` returned
`0x887a0005` and the host reason was `0x887a0001` (`DXGI_ERROR_INVALID_CALL`).

The host device had been removed by the view path: the console table and the PC
`ID3D12Device` table are the same order, but the HLE called host slots 15-19 instead of
17-21. The placed SRV at `0x2478f85` therefore called `CreateRootSignature` with a
16-byte view description and `blob_len = host_handle`; the UAV called
`CreateConstantBufferView` with a null handle. Corrected to CBV 17, SRV 18, UAV 19,
RTV 20, DSV 21 (placed SRV 18, placed UAV 19); the tests' fake vtable moved with them.

Run 63 (diagnostic, no patch) logged the caller, HRESULT, reason and thread. Run 64 (the
fix) creates all allocators, clears the `0x19f4f58` assert, and stops at
`+0x344196` after `MISSING-D3D12 Device.Unknown from +0x344188`: device slot 25
`GetResourceAllocationInfo` is unimplemented, and the assert checks the returned size's
high dword. That is the next work item. No bind copy; 0 draws; 0 executed binds; 0
descriptors copied. Tests 80, clippy clean. Evidence:
`docs/evidence/2026-12-02/2026-12-02-creation-av-determinism.md`; ADR 0019.


## 2026-12-02 - Named host slots, descriptor equality, and console slot 25

The host slot bug is now a class fix: `mod pc` names the PC `ID3D12Device` slots from
`d3d12.h` 10.0.26100.0 (0-43, Device3 48, Device13 81), every `host_method` index is a
named constant, and the fake vtable in the tests uses the same names. A slot-map test
pins the SDK order. The `#if _MSC_VER` / `#else` pairs are one slot each.

Run 65 checked the wrapper's descriptors (`RIPTIDE_VIEW_EQUALITY=1`): the placed SRV and
the UAV shadow bytes are byte-equal to a direct host call with the same arguments at the
same handle (`equal=true` for all 32 bytes). Null views are skipped.

Console slot 25 is `GetResourceAllocationInfo` in the translator's table (`f[25]`,
`0xc8`), with console ABI `(out, this, visible, count, descs) -> out`. The host is the same
slot but `(this, out, visible, count, descs)`. Run 65 returns the real
`size=33423360 alignment=65536`, and the `0x344196` assert is gone.

The boot now stops at console slot 127 (`+0x3f8`), `CreateCommittedResource3` in the
translator's table: `MISSING-D3D12 Device.Unknown from +0x193e1ba`, breakpoint
`+0xcc2834`. That is the next method. No bind copy; 0 draws; 0 executed binds; 0
descriptors copied. Tests 81, clippy clean.


## 2026-12-02 - Console slot 127 creates the back buffers; the next wall is a span assert

`CreateCommittedResource3` is console slot 127 and the translator's `create_committed3`
is a plain committed allocation (heap, no title address), ABI
`(this, heap, heap_flags, desc, layout, clear, protected, castable_count, castable, iid,
out)`. The host is QI'd for `ID3D12Device10` and called at PC slot 76 with the 72-byte
`D3D12_RESOURCE_DESC1`; no fallback was needed. Two 3840x2160 back buffers are created
(heap_flags 8, layout 3, format 28, flags 0x300005).

Run 66 showed the wrapper gap: the host pointer was handed out raw and the title's view
calls rejected it (`vtable=0x7ff90ffa89d0` vs our resource vtable). Run 67 wraps it with
`finish_resource`: the SRV/RTV/UAV views are accepted and the first back-buffer SRV is
byte-equal to a direct host call (ADR 0020). The placed SRV/UAV equality still passes.

The boot stops at `+0x247af2d`: `0x247ad10` sets a 64/82 MiB range at `[rsp+0x70..0x78]`,
calls `0x5c8f990`, and asserts `span + [rip+0x516c0cb] <= 0x1fffff`. No D3D12 call before
it is missing. Next is to name the range and the global. Tests 83, clippy clean. No bind
copy; 0 draws; 0 executed binds; 0 descriptors copied.


## 2026-12-02 - The span assert is the page-table/trace model, not a D3D12 slot

Run 68 dumped the exact values at `+0x247af2d`: `low=0`, `high=0x4000000`,
`span=0x4000000`, `global=0`, `span_plus_global=0x4000000`, limit `0x1fffff`. The global
at `game_scarlett_master.exe+0x75e6ff0` is zero; the range is the title's 64 MiB constant (82 MiB when
`0x75140` is true). The check fails on the span, not on a nonzero base.

The title image has five direct references to the global; the only store is the shutdown
zero at `0x248d944`. No direct nonzero store exists in `.text`. `0x5c8f990` only
registers `(callback 0x56a2a60, range, object)` and does not modify the range.
`0x247ad10` is the title's GPU trace/telemetry buffer registration, called from the
initialiser at `0x247942b` and the shutdown at `0x248d94f`.

The 2 MiB limit is a console page-table block. The HLE still returns host user space from
`D3D12ConfigureVirtualMemoryX` and `XMemVirtualAlloc` reserves one `VirtualAlloc2` block
(2 MiB alignment only for `PAGES_2M`). This is the page-table/ring model (ADR 0002/0003,
N1/N2), not the renderer. The resource and descriptor paths were not changed. The
equality checker remains gated on. Tests 83, clippy clean. No bind copy; 0 draws; 0
executed binds; 0 descriptors copied.


## 2026-12-02 - The span global is title BSS with no title writer; it is a trace canary

The global at `game_scarlett_master.exe+0x75e6ff0` is not in `run.exe`: the loader's
`main_base()` is the title image, and the module list starts with
`game_scarlett_master.exe` (`examples/run.rs`). Run 68's title base is `0x7ff8c9ba4000`,
so the global is `0x7ff8d10fcff0`, inside `.data`; the word is BSS.

A full `.text` scan found five direct references: the assert load at `0x247af1e`, the
shutdown comparisons at `0x248d859`/`0x248d92b`, the shutdown zero at `0x248d944`, and
the callback compare at `0x248d98e`. There is no `lea` to the global, no immediate
address, and no data pointer to it; the only store is the zero. The title image cannot set
it nonzero.

That fits the canary reading: the console establishes a trace session before this call
and uses a small range; the 64/82 MiB constants are the not-yet-configured defaults. The
global is a runtime/loader-provided session pointer, not a 2 MiB allocation policy. The
import census has no trace/telemetry entry point; the QAPI providers are the GDK COM
classes, and the only analytics one (`XSystemAnalyticsImpl`) is stubbed with
`XSystemGetAnalyticsInfo` (OS/device diagnostics), not a trace session.

Scope: a boot instrument/loader fixup, not N1/N2 and not the renderer. ADR 0021 records
it. No 2 MiB split was coded. Tests 83, clippy clean. No bind copy; 0 draws; 0 executed
binds; 0 descriptors copied.


## 2026-12-02 - The wider trace-word scan is negative; the writer is still unidentified

The module-ownership correction said the global is title `.data` BSS, not `run.exe`. The
wider scan now covers every loaded title module: the exe and the 16 sibling DLLs present
were searched for the `0x75e6ff0` immediate, the absolute `0x14075e6ff0` and the
`.data`-relative `0xdf4ff0`; there are no hits. The six mapped modules have no trace or
telemetry API beyond HTTP tracing (XCurl ETW, libHttpClient HCTrace). `chad.dll` and
`xmem.dll` are not in the title directory; their imports are XDsp audio and XMem.

The translator's loader does not patch title BSS or runtime pointers (`prepare.rs` only
patches headers, imports, TLS callbacks and relocations), and its QAPI providers (task
queue `073b7dcb`, analytics `b884675d`, game events `bbfbdcc7`) do not write the title
BSS. The PE has no load config, no base relocation at `0x75e6ff0`, and `.xbld`/`.retplne`/
`.voltbl` are edition/retpoline/volatile metadata, not BSS fixups. `MicrosoftGame.Config`,
`appxmanifest.xml` and `microsoft_gameconfig.bin` have no trace/session entry.

The writer remains unidentified. The canary reading stands, but "console loader only" is
not proven; the console package/runtime loader or a module not present remains. No fake
session object and no 2 MiB split. No watchpoint without a candidate. Tests 83, clippy
clean. No bind copy; 0 draws; 0 executed binds; 0 descriptors copied.


## 2026-12-02 - Translator reference: the trace word is zero and the assert is non-fatal

One bounded read-only translator run (`victory-v082ours.exe`, profile `v082ours`, game
lock held and released in `finally`) reached **2048 frames** in ~69 s with 13,312 draws
and 1,024 dispatches. The title base was `0x7ff8c9ba0000`. The translator log has no
`0x247af2d`, first-chance exception, breakpoint, `int3` or crash line. The initialiser
completed and frames presented, so the trace registration path is behind it and the
working run does not stop on the assert.

The translator maps the cached image
`...\cache\images\native-1440p-upscaler-quality-sdr\victory-image-b99f876b74d4a77f.dll`.
Its `.data` BSS at RVA `0x75e6ff0` is beyond raw and zero; `prepare` does not patch it.
The `VICTORY_WATCH`/`VICTORY_CRASH_SAVE` diagnostics are not in that build (no `title+`
lines and no crash dump), so the zero is the mapped image's BSS, not a live watch read;
the 2048 frames with that zero are the evidence that the assert is non-fatal.

Branch: **reaches, zero**. The int3 is a debug assert a working run does not stop on. The
port stops at it. Next is the title's handler/continuation and the port's VEH: the title
imports `SetUnhandledExceptionFilter`/`UnhandledExceptionFilter`/`_seh_filter_exe` but not
`AddVectoredExceptionHandler`; compare the translator's `AddVectoredExceptionHandler(0)`
+ `report_unhandled` with our `(1)` + `entry_fault`. No session object, no memory split,
no renderer change. The lock path in the request
(`C:\Users\Nix\Desktop\public-v082\tools\game.lock`) does not exist; the actual lock
under `VIctory-research\public-v082\tools` was used.


## 2026-12-02 - The VEH order is not the cause; the translator does not execute the int3

`entry_fault` (unhandled filter) and `breakpoint_context` (diagnostic VEH) both return
`EXCEPTION_CONTINUE_SEARCH` for `STATUS_BREAKPOINT` and never terminate. Run 72 moved the
diagnostic VEH from first to last, keeping the logging; the title still stopped at
`game_scarlett_master.exe+0x247af2d` with `span=0x4000000`, `global=0`, limit
`0x1fffff`. There was no `ENTRY FAULT` line, so the title's SEH consumed the assert after
our VEH and exited. The first-VEH interference is ruled out.

The translator's VEH is also last, and its run 71 log has no breakpoint. A VEH runs before
SEH, so a reached int3 would have been logged. The translator's title therefore does not
execute the int3: it either never reaches the trace registration or its runtime global was
written nonzero by the translator's HLE. The cached image is stock at `0x247af2d` and its
`.data` BSS at `0x75e6ff0` is zero, so a reached trace registration would fail the check.

The divergence is earlier in the initialiser/HLE response, not the port's VEH and not the
memory model. Do not blind-resume at `0x247af2e`; the reference does not prove the assert
is benign, it proves the working run does not reach it. The next diagnostic is a second
translator run with a diagnostics watch or a hardware watchpoint on `0x75e6ff0`/`0x247ad10`,
and a comparison of the pre-`0x247942b` HLE responses. VEH restored to first for the
first-chance view. Tests 83, clippy clean. No bind copy; 0 draws.


## 2026-12-02 - Static call-site and run 73 name the task-queue divergence

The static call-site check: `0x247942b` is on the only success path. The only nonzero
return of `sub_2478440` is `0x247967a: mov sil,1`, after the call; every early failure
returns zero. The translator's frames prove it passes the pre-call HLE checks, so it
executes the trace registration.

Diagnostics run 73 (`victory-attrib.exe`, `VICTORY_WATCH`, lock held, bounded 60 s) read
`title+0x75e6ff0 = 0x84010000`, trace count `0xa94390c = 2`, arrays `0xa9439a8 =
0x191ec00` and `0xa9439b0 = 0x191ed80`; no int3/first-chance/crash. The registration ran
and the global is nonzero. The naive `64 MiB + 0x84010000 <= 2 MiB` check is false, so
the assert was not reached: the post-`0x5c8f990` registration is asynchronous and does
not return to the check.

The translator implements the QAPI task queue (`073b7dcb`, `XTaskQueue*`) in
`victory-hle/src/modules/xasync.rs`; our HLE returns `NOT_SUPPORTED` for it. The offline
pre-trace diff has no failed device/queue/fence/allocator/XMem response; the task queue
is the named HLE divergence. Next is to implement/verify that provider and check the
registration; no blind resume, no session object, no 2 MiB split, no slot 41. Tests 83,
clippy clean. No bind copy; 0 draws.


## 2026-12-02 - The real task queue provider is in; the trace global is still zero

The `073b7dcb` QAPI provider is now a real queue/XAsync object ported from the
translator's `victory-hle/src/modules/xasync.rs`: static provider object, QueryApiImpl
dispatch, queue/port/worker and manual-dispatch completion rules, delayed callbacks,
terminate, monitors, process queue. Each implemented provider method has a
SignatureClaim, and a method-name test checks the claim table. The ported tests plus the
dispatch/claim tests bring the loader to 98 passed; clippy clean.

Native run 74 (`RIPTIDE_TRACE_WATCH=1`, real device, lock held) shows the registration is
now asynchronous: `title+0xa94390c=2`, arrays `0xd0191ec00`/`0xd0191ed80`; but
`title+0x75e6ff0` stays `0x0` (translator `0x84010000`) and `+0x247af2d` is still
reached. The task queue was necessary but not sufficient: the trace buffer base/callback
completion (or a title allocation at `0x84010000`) is still missing. The difference is
recorded, not forced. ADR 0022 accepts the task queue as the boot instrument; the next
step is the trace buffer base/callback, not a fake session, 2 MiB split or slot 41. No
bind copy; 0 draws.


## 2026-12-02 - The 0x10000 allocation is not the trace base; a claim collision we own

Runs 76/77 hooked the title's deferred-filter registration and filter body. The filter
`0x56a2a60` is registered at `0x247ad64` but never invoked; no guard-page exception occurs;
the `0x10000` XMem allocation at `+0x24786be` returns `0xdd2b00000`, exactly as in the
translator, and is stored at `title+0x75e7020`/`0x75e7028`. The only store to
`0x75e6ff0` is inside the filter (`0x56a2aca`), plus the shutdown zero. Translator run 73's
`0x84010000` appears immediately after a `victory_gpu::copystat` "block of ours of 64 MB or
more ... mb=64" line: the trace base is a 64 MiB GPU-side host block, not the 0x10000
allocation. Our port makes no 64 MiB block on that path before the assert, so the span
stays 64 MiB. ADR 0021 gets an addendum; the next step is the 64 MiB host shadow and the
callback dispatch, with no forced global.

Claim collision we own: the contributor had #10 for the QAPI task queue at 15:45, before our
`bb1eb25`; he closed it as superseded. That is the third collision (slot 41, the initialiser
trace, the task queue), and the reason the board is now mandatory: check labels **and**
`[claim]` titles before starting a slice. #4 DStorage is his under #19; we do not take it.


## 2026-12-02 - #13 static half: the 64 MiB block is the 0x283 pool, the filter is a mapping callback

The translator's `copystat` 64 MiB line is its own host allocation, not the title's
0x10000 XMem call (both sides get 0xdd2b00000 for that). The title call it serves is the
`XMemVirtualAlloc` of the 0x283 40-bit pool at `game_scarlett_master.exe+0x1e1d4db`
(size `0x89700000`, flags `0x283`); the translator backs that pool with 64 MiB host
blocks, one at 0x84010000. Our xmem reserves the pool as one region at 0xd49400000 with
no 64 MiB split. The deferred filter `0x56a2a60` checks a status/VA word and calls the
next handler to map a page, so the trigger is a memory mapping/commit callback, not a
guard-page fault and not a task-queue callback. No fake block; next is to log the
translator's block name/address and our pool sub-block maps after #17 lands.


## 2026-12-02 - #13 probes: the 0x283 pool is flat; the trace sub-block has no 64 MiB cursor

Translator probe (diagnostics build with `copystat` address/frames and a title watch):
`title+0x75e6ff0=0x21d04010000`, arrays `0xd0191ec00`/`0xd0191ed80`. The global lies
inside a 114 MiB `copystat` block at `0x21d02000000` at +0x2010000. The block serves the
0x283 `XMemVirtualAlloc` (`+0x1e1d4db`, size `0x89700000`), not the 0x10000 allocation.
Native run 78: the 0x283 pool is at `0xd49400000`; both the translator-relative
`0xd4b410000` and the older `0xd84010000` are already `MEM_COMMIT/PAGE_READWRITE` in one
flat reservation. `0x56a2a60` is registered at `0x247ad64` but never invoked; global 0;
span `0x4000000`. The gap is the N2 pool's 64 MiB host-block mapping/cursor and the
mapping callback, not a guard page or a queue dispatch. No fake block.


## 2026-12-02 - #13 run 81: the pool cursor dispatch works

The diagnostic cursor dispatcher invokes the title's registered callback `0x56a2a60` at
all 1024 64 KiB boundaries of the 0x4000000 range, with a chain whose next handler returns
the actual 0x283 sub-block base `0xd4b410000` (`pool_283_base() + 0x2010000`). The title
callback wrote `title+0x75e6ff0=0xd4b410000` and advanced the cursor to `0xd4f410000`;
the `+0x247af2d` assert was not reached and no first-chance exception occurred. The
`POOL-CURSOR done` line prints the pre-loop cursor (0); the live final cursor is the
`i=1024` line. N2 is un-parked in ADR 0003/0004; the dispatcher is still gated by
`RIPTIDE_POOL_DISPATCH` and the registration hook, and making it default is next.


## 2026-12-02 - #13 default-on: the trace wall is passed; the next wall is the IDXGIDevice QI

The registration bridge is now default (no `RIPTIDE_POOL_DISPATCH`, no
`RIPTIDE_HOOK_TRACE`) and the dispatcher lives in `xmem::map_pool_range`. Run 82 fired
1024 callbacks, the title callback wrote `title+0x75e6ff0=0xd4b410000`, the final cursor
was `0xd4f410000`, the summary was `ranges=1 calls=1024`, and `+0x247af2d` did not return.
With the trace wall passed, the next named unsupported call is
`Device.QueryInterface IDXGIDevice` at `+0x2481cd5` (`E_NOINTERFACE`); the run continued
to the 60 s bound with 0 draws. #31/#34/#37 stay untouched; the console QI is a separate
HLE slice.


## 2026-12-02 - #45: the console IDXGIDevice QI now uses the real host adapter

The title's QI at +0x2481cd5 asks for IDXGIDevice (54ec77fa-...). The host D3D12 device
does not implement it, so the loader gets the device's LUID, creates a real DXGIFactory1,
finds the adapter with that LUID, and returns a thin wrapper. The console slots are not PC
slots: IDXGIDevice slot 7 = GetAdapter, adapter slot 7 = EnumOutputs, output slot 21 =
GetDisplayModeList (32-byte modes, 120 Hz at +8), mapped to host PC slot 8. Run 86 logs
each slot once, the QI no longer returns E_NOINTERFACE, and the trace wall still passes
(1024 callbacks, global 0xd4b410000). Host detail: GetAdapterLuid writes the LUID through
the out slot (0xdace), not the return. The title then reaches frame pacing/resources/
descriptors/views (581 lists, 0 draws) and throws a caught C++ exception (0xe06d7363),
writing a dump, followed by the known missing QAPI providers. SyncBottom/Top are not
HRESULT-tested; they stay named. The 0x5c8f990 int3 bridge is recorded as a temporary
deviation in ADR 0023; a follow-up claim removes it.


## 2026-12-02 - #51: the caught throw is a fatal root-signature E_INVALIDARG

Added a tested MSVC C++ exception decoder (`src/eh.rs`) and wired it into the runner's
VEH, plus an OutputDebugString reader and a backtrace at the `.dmp` write. Run 87 threw
`0xe06d7363` with the EH magic `0x19930520`, type `.J` (an `int`) and value `0x80070057`
(`E_INVALIDARG`). The title's debug strings name the call:
`D3D12SerializeVersionedRootSignature(&desc, &pRootSignatureBlob, nullptr)`. The import
is from console `d3d12_xs.dll`, bound to the host `d3d12.dll` export; the call site is
`XboxBvhBuilder.dll+0x213a1` from `game_scarlett_master.exe+0x2479455`. Breakpad catches
the throw, writes and uploads a 21.8 MB minidump (HTTP 200), and the process exits
(`timeout=False`, 0 draws). The three missing QAPI providers `973a344e`/`e349bd1a`/
`b884675d` are crash context queried after the throw, not the cause. Fixed the
`D3D12SerializeVersionedRootSignature` claim arity from 2 to 3. The next wall is the
desc the host serializer rejects; it also blocks the first `ExecuteCommandLists`. The
submit slice is split: @Quat3rnion owns the recorder, we keep the `d3d12_xs.rs` wiring
and live verification (claim #56). 122 tests, clippy clean.


## 2026-12-02 - #57/#61: upload refused, dump deleted, console root-signature flags dropped

The breakpad handler had uploaded a 21.8 MB minidump on every run that reached the
throw; run 87's log shows HTTP 200 and the maintainer found 80+ dumps across the
riptide-live-8..87, det* and pre-e679* caches. ADR 0024 replaces only
WINHTTP.dll!WinHttpConnect: the exact host submit.backtrace.io gets a null handle and
ERROR_WINHTTP_NAME_NOT_RESOLVED with a counted NET-REFUSE line, every other host
forwards. tools/run-bounded.ps1 now counts and deletes *.dmp/*.crash.log after each run
unless -KeepDump. Runs 88 and 89 show NET-REFUSE count=1, no HTTP/result/WinHttpReadData,
DUMPS removed=1, and an empty temp directory. Run 87 remains the one upload that left.

The E_INVALIDARG from #51 was the console root-signature flags: the title's desc has
flags 0x03000000 (bits 24-25), and the translator (victory-gpu/src/root.rs) drops
CONSOLE_FLAGS = 0xff000000 before the host serializer. The d3d12_xs export now copies
the 48-byte versioned header, masks the flags, and forwards; run 89 logs
ROOT-SIG version=2 params=3 flags=0x3000000 -> 0x0 and the serializer succeeds. The next
call, Device.CreateRootSignature (console slot 16), now forwards to the host device and
returns a real object (bytes=140). The next wall is slot 62 create_compute_x (0x1f0),
the console compute-PSO translation owned by #44; 0 draws throughout.


## 2026-12-02 - #63: console compute-PSO slot 62 wired; the 49th shader is the wall

Slot 62 (0x1f0, CreateComputePipelineStateX) now decodes the console compute desc prefix,
ignores the console extension list (victory-gpu/src/pipeline.rs:695-708), builds
riptide_render::pso::ComputePipelineDesc, and creates the host PSO through a
PipelineDevice adapter and ID3D12Device::CreateComputePipelineState. Runs 90 and 92 create
48 real host PSOs. The 49th call is XboxBvhBuilder+0x2c1b0, a 38,248-byte DXBC container
(blake3 5e68767498c57eb6) whose DXIL part uses the console XDAT layout (bitcode offset
0x70, 24,804 bytes of LLVM bitcode). Run 90 returned E_OUTOFMEMORY and run 92 aborted in
the host LLVM with Invalid record (LLVM7.0.1); no dump. The 48 successes use the same XDAT
layout, so the container is accepted and the failing bitcode content is the wall. The
translator's victory-shader documents console-only intrinsics/GFX10 translation. That is
the next slice; #56 stays blocked on it and on #60. 0 draws; 130 tests; no bind copy.


## 2026-12-02 - #66: console DXIL pre-pass; the 49th shader is xbox.TypedLoad.i32

Extracted XboxBvhBuilder+0x2c1b0 (38248 bytes, blake3 5e68767498c57eb6) to temp only.
The container is a normal DXBC/DXIL part with the console XDAT prefix and an xbop/XBCH
trailer. LLVM 15 parses the bitcode: target dxil-ms-xb2, cs 6.5, all dx.* metadata
present. Across the 49 calls in run 92, the only xbox.* intrinsic outside the 48
accepted shaders is xbox.TypedLoad.i32, called twice; xbox.V_ALIGNBYTE_B32 and the
x2/x4 cached loads all appear in accepted shaders. The function names are char6-encoded,
so the pre-pass scans the 6-bit encoding, not ASCII. hle/shader.rs allow-lists the 30
names the host accepted and fails any other name as SHADER-CONSOLE-ONLY before the host
call. Run 93: 48 real PSOs, then SHADER-CONSOLE-ONLY intrinsic=xbox.TypedLoad.i32, no
Invalid record/Program aborted, E_NOTIMPL, upload refused, dump deleted, 0 draws. Port
scope: one intrinsic, two call sites; do not translate the 29 accepted names. 135 tests.


## 2026-12-02 - Typed-load lowering: rewrite valid, LLVM 15 re-emission rejected

xbox.TypedLoad.i32 is opcode 138 on an R16G16B16A16_UNORM SRV; the shader consumes raw
integer fields. The translator lowers typed loads to bufferLoad.f32 (68) plus format
conversion, or rawBufferLoad (139) for raw/structured. Three LLVM 15 rewrites were tested
against the host via the env-gated RIPTIDE_SHADER_PROBE: bufferLoad.i32 (68), rawBufferLoad
(139) with 16-bit extraction, and bufferLoad.f32 (68) with fmul 65535/fptoui. All parse and
verify in LLVM 15 and the host parses them (no Invalid record), but each returns E_FAIL.
The control - re-emitting the unmodified module through LLVM 15 - also returns E_FAIL, so
the cause is the LLVM 15 bitcode version (header 35 14 vs the original 21 0C), not the
lowering or the resource type. The next slice is an LLVM 7-compatible bitcode writer
(translator emit/bitcode), not the GFX10 path. Pre-pass unchanged; 48 PSOs; 0 draws.


## 2026-12-02 - #77: the translator's bitcode module is a full re-emitter

Read victory-shader/src/emit/bitcode.rs before writing anything. It is a full re-emitter,
not a patcher: "A DXIL module and its LLVM 3.7 bitcode, written with unabbreviated records
only"; write() at line 552 builds a new Writer, emits BC C0 DE, then the module block from
the translator's V/TypeDef/Const IR, and never parses the console bitcode. The output is
the old unabbreviated DXIL format the host accepts, unlike the LLVM 15 re-emission that
failed the control. Size: writer 1,279 lines/42,014 B, opt 2,228/86,278, census 174/6,164
= 3,681 lines/134,456 B. It is a discrete module with unit tests; a contributor could port
it with synthetic round-trip tests and we own the first integration. Because it re-emits,
using it needs the full module IR (or a new patcher for the original abbreviated bitcode);
the writer is the bigger slice and was not started. Pre-pass/allow list unchanged; 48 PSOs;
0 draws.


## 2026-12-02 - #77: LLVM 7.0.1 control; the target is the DXIL-fixed 3.7 format

Obtained the official LLVM 7.0.1 Linux tarball and ran llvm-dis/llvm-as in an Ubuntu 20.04
container. llvm-dis gave typed-pointer IR; we replaced both xbox.TypedLoad.i32 calls with
bufferLoad.f32 (68) + fmul 65535/fptoui and reassembled with llvm-as 7.0.1. The emitted
header is BC C0 DE 35 14, not the original BC C0 DE 21 0C. The host parses it but returns
E_FAIL (run 98). So 21 0C is not LLVM 7.0.1's bitcode version; it is the DXIL-fixed LLVM
3.7 format the translator's writer doc names. LLVM 7.0.1 llvm-as cannot emit it. The writer
port is proven necessary and must target LLVM 3.7/DXIL with unabbreviated records
(translator bitcode.rs, 1,279 lines). The writer is a discrete module with tests; a
contributor could port it with synthetic round-trip tests, and we do the first
integration. Pre-pass/allow list unchanged; 48 PSOs; 0 draws; 0 dumps.


## 2026-12-02 - #77: writer port plan, numbers, and the contributor split

Numbered the two routes before porting. emit/bitcode.rs is 1,279 lines: Writer+IR+write()+
block/VBR tables ~1,046 logic plus 233 tests; opt.rs 2,228 and census.rs 174 are not needed.
The input is the translator's Module (generic DXIL SSA, not GFX10); only the hard-coded
dxil-ms-dx triple/data layout (~10-20 lines) and the missing InsertValue op (~30-50) need
work. So the writer is a discrete/generic port: contributor claim #91. The converter
(console DXIL 3.7 -> writer Module) is mine: ~1,200-2,500 with a small 3.7 reader, or
~800-1,500 mapping plus an LLVM binding. Decision (a) writer+converter, total ~2,500-3,800,
critical path the converter; (b) a targeted patcher ~900-1,800 is the fallback. Downstream
order: when host-valid, #88 -> #89 -> #56; #52 blocked; #88/#89/#90 are contributors'. Not
started. Plan: docs/plans/N3-typed-load-writer.md.


## 2026-12-02 - #77: converter started; DXIL 3.7 reader first increment

Started the converter in a new riptide-dxil crate: bit-level reader (VBR with the top-bit
continuation, blocks, abbreviation definitions, char6, blob, unabbreviated and abbreviated
records, block tree), module triple/data-layout, examples/read.rs, and five synthetic
tests. The real 24,804-byte console bitcode parses BC C0 DE, MODULE_BLOCK (6198 words,
code 3) and VERSION, then stops at the console BLOCKINFO abbreviation table with bad
record. llvm-bcanalyzer 7.0.1 gives the block sequence (MODULE, VERSION, BLOCKINFO,
PARAMATTR_GROUP, PARAMATTR, TYPE...); the BLOCKINFO has 19 words of abbreviation table
that the current reader does not decode. Next increment: BLOCKINFO SETBID/DEFINE_ABBREV
inheritance, then the typed types/constants/functions/metadata. The writer port (#91)
proceeds in parallel; the pre-pass/allow list are unchanged; 48 PSOs; 0 draws.


## 2026-12-02 - #77: the DXIL reader parses the real module through BLOCKINFO

Fixed three reader bugs: the abbreviation id is a fixed code-bit field (not a VBR); the
BLOCKINFO SETBID/DEFINE_ABBREV records are keyed by target block and merged into the
module's table; and a parent resumes at the child block's word-aligned end. The real
24,804-byte console blob now parses whole: dxil-ms-xb2, the expected data layout, 24
module records and 9 child blocks (BLOCKINFO 3, PARAMATTR_GROUP 4, PARAMATTR 4, TYPE 85,
CONSTANTS 23, METADATA 62+18, VALUE_SYMTAB 21, FUNCTION 3219 with 2 children). Six reader
tests. Next: the typed module and the writer mapping. Writer port #91 parallel; pre-pass
unchanged; 48 PSOs; 0 draws.


## 2026-12-02 - #77: the DXIL reader decodes the typed module and the real body

Implemented the typed layer between the bitstream and the writer: the type table (73
types, with the char6 alphabet mapped so names like dx.types.ResRet.i32 and
dx.types.Handle are real), module values and names (21 functions), module constants
(17) and function-local constants (76), and the function body decoder. The value-ID
scheme is LLVM 3.7's: operands are relative to the instruction ID, a forward reference
carries its type as the next operand, phis use signed VBRs, IDs are contiguous over
non-void instructions, and a function's local constants precede its body. The real
24,804-byte module now decodes main to 275 blocks, 3,218 instructions and 556 calls,
with the two xbox.TypedLoad.i32 sites at instructions 56 and 98 (value IDs 168 and
207). 18 reader tests, clippy clean. Next: the !dx.* metadata and the mapping to
riptide-dxil-writer. Pre-pass unchanged; 48 PSOs; 0 draws.


## 2026-12-02 - #77: the DXIL reader decodes !dx.* metadata

Added the metadata layer: METADATA_STRING/VALUE/NODE/NAME/NAMED_NODE/KIND with
LLVM 3.7's 1-based node operands and record-order IDs. The real module has 48
definitions, 7 named nodes and 18 kinds: xbox.compiler.options, llvm.ident,
dx.version 1.5, dx.valver, dx.shaderModel cs 6.5, dx.resources and dx.entryPoints
(which points at @main through its pointer-to-function type). 21 reader tests,
clippy clean. Next: the mapping to riptide-dxil-writer.


## 2026-12-02 - #77: the console module maps onto the writer

Added riptide-dxil::lower: module values, constants (module then function-local),
blocks and instructions with deferred phi operands, terminators and metadata replayed
through riptide-dxil-writer. The real 24,804-byte blob re-emits as 27,868 bytes with
BC C0 DE 21 0C and reads back with the same 21 values, 93 constants, 48 metadata
definitions, 7 named nodes, 275 blocks, 3,218 instructions, 556 calls and two
typed-load sites. The writer grew switch (12), alloca (19), general gep (43), vector
and anonymous-struct types for this body. Remaining: lower the two xbox.TypedLoad.i32
calls and validate on the host. 24 reader tests; clippy clean.


## 2026-12-02 - #77: the typed load lowers to bufferLoad.f32 and re-emits

The converter now rewrites the two xbox.TypedLoad.i32 calls (opcode 138, format 65 =
GFX10 16_16_16_16_UNORM) while mapping: dx.op.bufferLoad.f32 (68) with a zero offset,
then per channel extractvalue + fmul 65535.0 + fptoui to recover the raw 16-bit field,
and a ResRet.i32 rebuilt with insertvalue (status at [4]). The console declaration is
not emitted, so the pre-pass name scan is clean. The real blob lowers to 28,108 bytes
with BC C0 DE 21 0C, 3,254 instructions (was 3,218), 556 calls, and zero typed-load
sites. 25 reader tests, clippy clean. The host probe is not run yet: the title
executable is not reachable on this machine. Pre-pass deny unchanged; 48 PSOs.


## 2026-12-02 - #77: the lowered typed-load blob fails the host with E_FAIL

Ran the bounded loader with RIPTIDE_SHADER_PROBE pointing at the 28,108-byte lowered
blob. The probe replaced the console bitcode for call #48 (blake3 5e68767498c57eb6),
the pre-pass accepted it (no console name), and CreateComputePipelineState returned
E_FAIL (0x80004005), a clean COM throw from D3D12Core rather than the earlier LLVM
abort. Count stays at 48 host PSOs; the launcher removed the 21.7 MB dump. Open
questions: the SRV class is StructuredBuffer<D3D12_RAYTRACING_GEOMETRY_TRIANGLES_DESC>
so bufferLoad.f32 may be the wrong op, operand 65 is not a byte offset, and a control
re-emit of an already-accepted shader would separate a writer problem from the
lowering. Pre-pass deny unchanged.


## 2026-12-02 - #77: offline validator finds a GEP typing bug; host still E_FAIL

dxc.exe -dumpbin runs the DXIL validator on a bitcode module and reported "Explicit
load/store type does not match pointee type of pointer operand" for the lowered blob.
The writer's gep typed the result as pointer-to-source, but LLVM's GEP result is the
type reached by walking the indices, so loads/stores through a two-index GEP over
[2 x i32] carried [2 x i32] as their explicit type. Fixed the writer's gep (walk
arrays/vectors/structs/pointers) and the reader's GEP result type, with a round-trip
test. The 28,104-byte module now passes the offline validator, but the host still
returns E_FAIL (0x80004005) on call #48. The D3D12 debug layer cannot be enabled here:
D3D12GetDebugInterface returns 0x887A002D (SDK_COMPONENT_MISSING), installing Graphics
Tools needs elevation, and the Agility 1.611 opt-in (exports verified in the PE, core
and layer deployed) is ignored by this OS (SYSTEM32 D3D12Core loads). Metadata
comparison with the original is identical for !dx.resources and !dx.entryPoints; only
unreferenced TBAA nodes are not copied. Next: rawBufferLoad for the StructuredBuffer
SRV, or a debug-layer-capable machine.


## 2026-12-02 - #77: structured lowering is validator-clean but the host still E_FAILs

Lowered the two xbox.TypedLoad.i32 calls to the structured path: the SRV is a
StructuredBuffer of stride 48, so each call becomes dx.op.rawBufferLoad.i32 (139, the
module's existing declaration) at byte address index*48 with mask 3 and alignment 4;
the four 16-bit fields are extracted from two dwords (lshr/and 0xFFFF) and rebuilt into
ResRet.i32 with insertvalue, status at [4]. dxc -dumpbin accepts the 28,024-byte module
(exit 0), but CreateComputePipelineState still returns E_FAIL 0x80004005 on call #48.
Both reasoned lowerings (bufferLoad.f32+scale and rawBufferLoad+extraction) are
validator-clean and rejected, so the load op is unlikely to be the cause; the
re-emission differs from the original in abbreviation, RPO/latch folding, merged
constants, missing METADATA_ATTACHMENT and type interning order. Per the plan, switch
to fallback (b): a minimal in-place patch of the original LLVM 3.7 module, which
preserves everything the host already accepts. 48 PSOs, 0 draws.


## 2026-12-02 - #77: the unchanged re-emission control fails; route (b) is mandatory

Added TypedLoadLowering::{Lower,Keep} and a probe-only pre-pass bypass. The Keep mode
re-emits the original module through the reader and writer with no lowering: 27,864
bytes, dxc -dumpbin clean, 21 values, 93 constants, 275 blocks, 3218 instructions, 556
calls, two typed-load sites. The host still returns E_FAIL 0x80004005 on call #48 with
48 PSOs. The writer's re-emission is therefore sufficient to fail without the lowering;
route (b) - patching the original 3.7 bytes - is mandatory. First patch: rename the
single 4-parameter ResRet.i32 declaration to dx.op.bufferLoad.i32 (same signature) and
set the two call constants to 68 and 0, leaving the function body untouched.


## 2026-12-02 - #77: route (b) minimal patch is validator-clean but the host still fails

Added riptide-dxil::patch_typed_load: a position-aware walker patches the original 3.7
bitstream in place. The console typed load is a single 4-parameter ResRet.i32
declaration with the same signature as dx.op.bufferLoad.i32, so the patch renames value
6 in the value symbol table (18 -> 20 chars, the block stays 104 words) and changes its
opcode/offset constants from 138/65 to 68/0 (bit records at 20263..20303, padded VBR).
The file stays 24,804 bytes; only words 570..607 and 633..634 change; dxc -dumpbin
passes and the calls read dx.op.bufferLoad.i32(68, handle, index, 0). The host still
returns E_FAIL 0x80004005 on call #48 with 48 PSOs. With the unchanged re-emission
control also failing, the writer and the console name/opcode are not the only causes;
the rejection is at the shader/PSO level. Stop and record; the next step is either the
full in-place insertion editor or an investigation of the PSO context the loader passes
for call #48.


## 2026-12-02 - #77: the original container aborts the host reader; no editor

Ran the never-run control: submitted the original 38,248-byte DXBC container unchanged to
call #48 (probe + allow-console). The host aborts with "Invalid record (Producer:
'LLVM7.0.1' Reader: 'LLVM 7.0.1')"; 48 PSOs, no dump. Context diff against accepted call
#1: same triple dxil-ms-xb2, DXIL 1.5, shader model cs 6.5, node mask 0, flags 0, cached
PSO null, 4-byte-aligned lengths; call #47 shares #48's root signature and is accepted.
So the PSO context and shader model are fine and the module records are unreadable to the
host. Per the decision rule, do not build the insertion editor; the next step is a
host-consumable shader from the lifted IR. Added a shader-blob dump
(RIPTIDE_SHADER_DUMP) and a container inspector for these comparisons; noted that the
probe replaces a DXBC container while earlier lowered probes passed raw bitcode.


## 2026-12-02 - #77: container splice experiments both return E_INVALIDARG

Built two DXBC containers from the original, changing only the DXIL part's bitcode:
(a) the 24,804-byte in-place patch (same size; only 152 bytes differ) and (b) the
writer's unchanged 27,864-byte re-emission (DXIL part 34,340 -> 37,400; XDAT program
size 27,888; xbop 27,984; container 38,248 -> 41,308). Both return E_INVALIDARG
(0x80070057) at call #48, versus E_FAIL for raw bitcode; 48 PSOs. Per the matrix, the
next step is the offline AOT recompile of the lifted IR. Notes: the pre-pass still finds
the console name in the container's STAT part (a second metadata-only module), and the
container digest is not any standard hash of the original bytes, so it and the HASH part
were left untouched.


## 2026-12-02 - #77: accepted part shape, STAT and writer emission all reject

Compared accepted containers: their DXIL parts have the same 112-byte header + 8-byte
wrapper + bitcode at part+120 + xbop as #48, so pure bitcode is not the format. The STAT
part's console declaration was renamed in place (same 3,284 bytes): A1 (patched DXIL +
patched STAT, 38,248 B, sha256 57cd3163...) still returns E_INVALIDARG, and A2 (STAT
removed, 34,928 B, 3a0b097a...) does too. The writer-lowered rawBufferLoad module
(28,024 B, dxc -dumpbin clean) in the normal DXIL part with patched STAT (W1, 41,468 B,
7e7aa3a6...) also returns E_INVALIDARG. Recorded the correction that the earlier (b)
kept the intrinsic and did not test a host-valid writer emission. Next: the offline
one-time AOT recompile of the lifted IR.


## 2026-12-02 - #77: the DXC control passes; the module content is the wall

Submitted a trivial DXC cs_6_0 container at call #48: the host created the PSO (path
probe, 48 real + 1 stand-in), proving the context, root signature and container path are
fine. Accepted DXIL parts come in two shapes: console (112-byte XDAT header + wrapper +
bitcode + xbop) and DXC (16-byte header + wrapper + bitcode). Dropping PSV0/HASH does not
help; with the console XDAT/xbop shape the patched module returns E_INVALIDARG, while a
DXC-shaped part puts the bitcode at 24 and the host compiles it, returning E_FAIL for
both the patched module (A4b, 28,516 B) and the writer rawBufferLoad module (A5b, 31,736 B),
despite both being dxc -dumpbin clean. The wall is the module content. Next: the offline
recompile with DXC-shaped parts. Also switched lower_with to try_call/try_write with a
named Error::Writer, closing the writer half of the robustness issue.


## 2026-12-02 - #77: metadata diff and the C matrix; the module content is the wall

Compared the DXC reference (dxil-ms-dx, DXIL 1.0, cs 6.0, numthreads entry, no resources,
no dx.op declarations) with ours (dxil-ms-xb2, DXIL 1.5, cs 6.5, 3 resource ranges, 20
declarations). C1 (patched module in the accepted DXC parts, DXC 6.0/1.0 header), C2
(minus PSV0/STAT/HASH) and C3 (dx-triple writer module) all returned E_INVALIDARG; C2c and
C3c, with a module-consistent 6.5/1.5 header and the minimal DXC-shaped parts, returned
E_FAIL for both modules. So the E_INVALIDARG was the header-version mismatch, the triple
alone is not the wall, and the module content is. Added lower_target plus
RIPTIDE_DXIL_TRIPLE/LAYOUT env overrides for the experiments. The recompile slice is
justified with the DXC-shaped target.


## 2026-12-02 - #77: a DXC reference for the exact operation is accepted

Wrote an HLSL structured buffer with 48-byte elements, loaded two dwords at the element,
extracted four 16-bit fields and checked the status. DXC compiles it to cs_6_5 and the
3,508-byte container is accepted at call #48 (path probe: 48 real PSOs + 1 stand-in). The
reference bitcode is 1,532 bytes: dxil-ms-dx, DXIL 1.5, cs 6.5, six declarations (main,
threadId, rawBufferLoad, checkAccessFullyMapped, rawBufferStore, createHandle), SRV 12/48,
UAV 12/16, numthreads entry point. Our writer emission still differs: 20 declarations
including console intrinsics, two UAVs 11/0 plus a CBV 76, and console entry attributes
{0,9437200,4,[1024,1,1]}. The next writer increment is to match the reference. Recorded
the container invariant: a DXIL part header with 6.0/1.0 carrying a 6.5/1.5 module
produces E_INVALIDARG before the module is compiled.


## 2026-12-02 - #77: the widened DXC reference hits the interface wall

Rebuilt the DXC reference with the real interface: SRV t12 stride 48, UAVs u11/u12, CBV
b76, numthreads [1024,1,1], same two-dword/four-field operation. It compiles (3,968 B,
bitcode 1,752; DXIL 1.5, cs 6.5) but call #48 returns E_INVALIDARG 0x80070057. The
trivial and narrow references (no resources / t0+u0, one thread) are accepted, so the
interface is the wall. Noted the nuance: the console module records the same resources at
0-based DXIL binds (0/0/1/0, space 0), while DXC maps the source registers to binds
12/11/12/76; the passing narrow reference used binds 0/0. No register was changed in the
failed run; the next decision is whether the interface wall stands or the reference
should carry the console's DXIL binds.


## 2026-12-02 - #77: the root signature contract and the 0-based reference

Dumped the root signature at call #48 with D3D12's deserializer: 4 params, flags 0, no
static samplers - root constants b0 with 19 dwords, root UAV u0, root UAV u1, root SRV t0,
all space 0, visibility ALL. The DXC reference rebuilt with the console numbering (SRV
t0/48, UAVs u0/u1, CBV b0, numthreads 1024) is accepted at call #48 (48 real PSOs + 1
stand-in). The earlier t12/u11/u12/b76 reference was rejected because it did not match the
signature. So the interface is cleared with the console's 0-based binds, which our
emission already carries; the remaining wall is module encoding only (entry-point
attributes and declaration set). Added RIPTIDE_ROOT_SIG_DUMP to the loader.


## 2026-12-02 - #77: category A (flags) and B (declarations) both leave E_FAIL

Decoded the entry-point attributes: 0x900010 = bit 4 raw/structured buffers + bit 20
64-bit integers + bit 23 native low-precision types; the reference's 0x1010 = bit 4 +
bit 12 tiled resources. Kept the semantic bits 4 and 20, cleared only bit 23 (the module
has no native i16/half types; the Integer(16) hits are i32 constant values). With flags
0x100010, dxil-ms-dx, minimal DXC-shaped parts and a module-consistent 6.5/1.5 header,
call #48 returns E_FAIL (28,152 B container, 48 real PSOs). Category B: the body calls all
19 declarations, so the used-functions pass drops nothing and the module is identical to
A. The remaining deltas are the body and resource formats, not flags or dead declarations.
Added the entry-flags override and the used-functions filter.


## 2026-12-02 - #77: binds match; the writer round-trip is container-blocked

Printed our !dx.resources exactly: SRV bind 0, UAVs 0/1, CBV 0, space 0 (76 is the CBV
format), so the console numbering already matches the root signature; no renumbering.
Round-tripped the accepted bind-0 DXC reference through our writer unchanged: the
re-emission is 1,888 bytes, dxc -dumpbin clean, metadata semantically identical (zero
fields as Integer(0) vs i32 Null). The DXIL part word1 is the part size in words (0x1B8
-> 0x1DE for the new size). Both the same-parts container and the minimal-parts container
return E_INVALIDARG: the full one has stale HASH/PSV0/STAT for the new bytes, the minimal
one drops parts the runtime appears to require. So the writer's encoding is neither
exonerated nor proven; the next confound is generating DXC-consistent parts for a
re-emitted module, or preserving the original bitstream entirely. 48 real PSOs + 1
stand-in.


## 2026-12-02 - #77: the digest and PSV0 were the wall; the 49th PSO is created

The container rebuilds had kept the reference's DXBC header digest while changing bytes; the host
checks DXC's retail hash (modified MD5 over `container[20..]`) and returned E_INVALIDARG. With the
digest recomputed, a minimal+PSV0 container with the re-emitted reference is accepted (2,204 B);
PSV0 is required at #48 (minimal parts alone E_FAIL even with DXC's own module), while STAT/HASH are
optional. The title's lowered 49th module (flags 0x100010, 28,024 B) in the title's SFI0/PSV0 plus a
DXC-shaped DXIL part (28,340 B, digest 421b97ed) creates the 49th host PSO: 49 created, 0 failed,
0 draws. The writer/converter are host-consumable and the raw UAV formats are accepted. The next
call (#49, the 50th PSO, 11,840 B, blake3 caa78b8c) stops at xbox.V_PK_MAX_F16 /
xbox.V_PK_MIN_F16 with E_NOTIMPL. Added examples/checksum for the retail digest.


## 2026-12-02 - #77: default loader path creates the 49th PSO (49 default)

The loader now parses the console container with the named `parse_console` (`parse` stays
strict), replaces only the DXIL part with the DXC-shaped header + lowered bitcode, lets
`replace_part` write the retail digest, runs `riptide-verify`, and submits the full 9-part
container (SFI0 ISG1 OSG1 PSV0 RTS0 STAT ILDN HASH DXIL). The default run, with no
`RIPTIDE_SHADER_PROBE*`, creates the 49th host PSO: 49 created, 0 failed, 0 draws; rebuilt
31,956 B, digest 97db9185..., original flags 0x900010. The 50th PSO (call #49, 11,840 B,
blake3 caa78b8c) stops at xbox.V_PK_MAX_F16 / xbox.V_PK_MIN_F16. Next: a DXC half2 min/max
reference with -enable-16bit-types.


## 2026-12-02 - #77: the 50th shader's half2 min/max reference is accepted

The 50th module (call #49, 11,840 B, blake3 caa78b8c) is cs 6.5 with 64 threads, no SRV, raw
UAVs 0/1 and CBV 0 16 B, and calls xbox.V_PK_MIN_F16 / xbox.V_PK_MAX_F16. A DXC reference
that does half2 min/max on an i32 split into two 16-bit lanes (asfloat16/asuint16,
-enable-16bit-types -HV 2021; bit_cast is unavailable in this dxc) is accepted at call #49
with the 50th's SFI0/PSV0: 50 host PSOs, 0 failed. The next shader (28918b71, 11,052 B) uses
the same intrinsics. Counts: 49 default, 50 with the call-#49 probe.


## 2026-12-02 - #77: packed half min/max lowered; 53 default PSOs

The 50th intrinsic is {half,half} (i32, {half,half}, {half,half}); the accepted DXC reference
proves dx.op.binary.f16 FMin=36/FMax=35 per lane. Added writer Half (record 10) and
half_const, reader Module.globals from MODULE_GLOBAL (pointee + address space), the lowerer's
global/Half mapping and per-lane packed-half lowering, and the loader's two names. Default
run: the 49th/50th/51st rebuild (digests 97db9185/f4e45424/2c60c318), the 52nd/53rd pass;
53 host PSOs, 0 failed, 0 draws. The title then crashes (breakpad); the next slice is the
first failure after the PSOs or the draw path.


## 2026-12-03 - #77: the post-53-PSO crash is the title's assert on device slot 0x250

The crash is EXCEPTION_BREAKPOINT (0x80000003) at the title's game_scarlett_master.exe+0x1e6c2c5:
call [device_vtable+0x250] (slot 74) returned E_NOTIMPL and the title's jns falls into its own
int3. The last recorded HLE is device slot +0x1E8 (61) Device.Unknown E_NOTIMPL at +0x12b981e,
ignored; the slot-74 record was deduped. Last success: Device.CreateRootSignature S_OK. The
ignored HRESULTs are Device.CreateQueryHeap and slot-0x1E8 Device.Unknown. #56 is not confirmed:
no Queue.ExecuteCommandLists call; the gate is the device slot 0x250 resource method (and
0x1E8), not the submit. Rebuild is content-scoped (3 rebuilt, 2 untouched; the debug probe is
hash-scoped). The VEH stack was the analysis; no minidump; dump removed, upload refused.


## 2026-12-03 - #77: RegisterPagePool implemented; the next assert is the root sig

The translator (public-v082 70fb13b, GPL-3.0-or-later) validates only out/pages/64 KiB
alignment, records (address, pages) and writes a 1-based handle; its create_at_address never
consults the pools. Our hle/page_pool.rs records base/pages/bytes/alignment/bits, requires the
range in xmem::modeled_range (32/40/41..47), and create_placed_resource_x requires a 40-bit
address inside a registered pool. Run: handle=1 base=0xe1c800000 pages=99776 bytes=6538919936
end=0xfa2400000 alignment=0x10000 bits=40; the title passes it. Next assert: the title's error
helper int3 at +0x2474606 after Device.CreateRootSignature (slot 16) returned 0x887A0005
(DXGI_ERROR_DEVICE_REMOVED); last success Device.CreateConstantBufferView; the ignored slot 61
is not the gate. 53 PSOs, 585 lists, 0 draws; no dump retained, upload refused.


## 2026-12-03 - #77: the device was already removed at the CBV (DXGI_ERROR_INVALID_CALL)

The raw root-sig host HR is logged (host_hr=0x887a0005; the wrapper returns it unchanged).
With RIPTIDE_DEVICE_REMOVED_PROBE=1, the host reason is queried after the creations/submits: the
first observation is Device.CreateConstantBufferView (call #14, void hr=0x0) with reason
0x887A0001 (DXGI_ERROR_INVALID_CALL); CreateRootSignature (call #15) only sees it. Not
HUNG/RESET/DRIVER_INTERNAL. The 6.09 GiB pool is CPU-only and no 40-bit placed resource exists
before the CBV; the suspect is the CBV host descriptor/handle or GPU address (console VA vs
host resource GPU VA). 53 PSOs, 0 draws; no dump retained, upload refused.


## 2026-12-03 - #77: the reason probe is unverified; the fence oracle's slots are shifted

The 0x887A0001 reason is not accepted. The device vtable was dumped at runtime (host
0x1ee5c2b1d10, vtable 0x7ff8eff49078; 36 CreateFence, 37 GetDeviceRemovedReason, 38
GetCopyableFootprints), but the independent fence oracle failed on its own slots: the queue
Signal 13 returned 0xeff4bab8 (not an HRESULT) and the fence GetCompletedValue 7 crashed before
any stage; 0 PSOs. pc::queue::SIGNAL is 14 vs the PC 13 and EXECUTE_COMMAND_LISTS is 10 vs the
PC 9, so the pc table is shifted. No first stage/reason recorded; the 0x887A0001 is unproven.
Next: dump the queue/fence vtables, compare with the MinGW-w64 header order, fix the oracle
slots, then re-run the fence oracle and the reason. No dump retained, no upload.


## 2026-12-03 - #77: the probe indices were wrong, not pc; the CBV is the exact flip

The fence oracle is corrected: fence GetCompletedValue is 8 and queue Signal is 14 (the earlier
7/13 called GetDevice/EndEvent). pc was right; only the probe indices changed. The oracle now
signals S_OK, the 53 PSOs/root sigs/earlier CBV stay completed=0x1, and the first
0xffffffffffffffff is at stage=CBV. Slot 37 resolves to D3D12Core.dll+0x528e0 and a fresh device
returns S_OK from 37, so the title's device is genuinely removed. The per-call oracle from
RegisterPagePool onward shows the COPY CreateCommandQueue does not change the value; the
post-pool Device.CreateConstantBufferView flips it (previous=0x1 -> MAX). Its inputs: handle
0x8ec0320 / host 0x21c84ed0320, offset 0x320 index 25 stride 32, in the 10 MiB shadow and 32 MB
host heap, BufferLocation 0xd49401b00, SizeInBytes 0x80. 0x80 is not a multiple of 256; the
address is a console/title VA in the 0xd49400000 title pool with resource=none (the placed SRVs
there have no host resource), so it was not translated to a host GPU VA. The pre-pool CBV was
(0,0) (null). No descriptor write outside the shadow. Next: translate the CBV (256-byte-aligned
upload copy as the translator does at draw.rs:4725-4730 / :4970-4980, or reject the
untranslated address). 53 PSOs stand; dump removed, no upload.

A first run (58) called the reason probe with a list/queue `this`; that read a foreign vtable
and reported 0x11/0x14 on List.Close, consuming the first-reason flag. `oracle_after_call` now
checks only the fence, and the reason probe is called only with a device `this`; run 59's first
reason is the CBV (`first=true`), with the root signature second.


## 2026-12-03 - #77: the CBV is translated; the device survives; xg_xs is next

The CBV now follows the translator's View::Constant policy instead of forwarding the console
descriptor. constant_bytes(size)=min(size,64KiB).next_multiple_of(256); a real host upload
buffer (UPLOAD heap, ROW_MAJOR=1, GENERIC_READ) is created per (title,size,host descriptor
handle), persistently mapped, and filled from the title VA after a desc_readable check. The host
descriptor uses the upload GPU VA and the rounded 0x100 size. The first attempt used layout 0
(UNKNOWN) and the host rejected it with 0x80070057; host_resource_desc already sets 1 for
buffers. Initial fill at creation makes the descriptor valid; refresh_constant_uploads() runs at
the Queue.ExecuteCommandLists/X submit entry, matching the reference's submission-time fill, but
no host submit exists yet (#56). The buffers are persistent for now, not per-list scratch.
Run 64: title=0x749401b00 size=0x80 -> host_bytes=0x100 upload_gpu=0x11e1f000; stage=CBV
completed=0x1, no DEVICE-REMOVED, shadow holds 0x11e1f000/0x100. The title then reaches the
next gap: MISSING-CALL xg_xs.dll!XGSuggestSwizzleMode and XGCreateTextureComputer, then an AV
at game_scarlett_master.exe+0x16f71fb (not the CBV). The title pool at 0x749400000 is not the
registered 0xe1c800000 pool; placed SRVs at 0x749400000/0x749401800 report no host resource, and
no CreatePlacedResourceX registered that address. The CBV copy uses the committed title page;
SRV/UAV still needs the registry entry. RIPTIDE_CBV_UNTRANSLATED is a crawl aid (logs
CBV-UNTRANSLATED, writes a null descriptor) and is not a fix. No dump retained, no upload.


## 2026-12-03 - #77: the XG texture computer is real; the xg_xs wall is cleared

The reference (victory-hle/src/modules/xg.rs:50-135, 278-598) answers the two questions:
XGSuggestSwizzleMode returns 0x100|mode (1D linear 0x100, depth 0x118 SW_64KB_Z_X, render
target 0x11b SW_64KB_R_X, ordinary 0x105 SW_4KB_S; the translator's older optimal-mode
shortcut, quoted as such). XGCreateTextureComputer returns an opaque ref-counted object, not a
filled structure: add_ref/release/layout/element offset/copy into/out/tiling, the other slots
E_NOTIMPL. The title does not null-check the out pointer; the old E_NOTIMPL left it null and
the title faulted at +0x16f71fb. hle/xg.rs now creates the real Box<Computer> with a static
vtable, backed by riptide-texture layouts (new Layout::desc()/is_thick()); module/claims added.
TDD: the xg tests failed on missing exports, then on XG-UNUSED/E_NOTIMPL, and the global claim
test failed on XGCreateTextureComputer has no SignatureClaim before the claims. Run 66:
XG-TEXTURE create width=256 height=128 format=61 layout=0x105 size=32768; xg_missing=0,
av16f71=0, pso=53, removed=0, fence stage=CBV completed=0x1. The next first failure is a title
breakpoint at +0xf2cc4b, immediately after DESC-PLACED-RESOURCE unregistered
address=0xd49402000 dimension=3 width=256. The title pool at 0xd49400000/0xd49401800/
0xd49401b00 has no CreatePlacedResourceX registration; CBV-SOURCE-UNREGISTERED and
DESC-PLACED-RESOURCE unregistered now name it. Next descriptor job: create/register the host
resource for the title pool. No dump retained, no upload.


## 2026-12-03 - #77: the placed-resource registry is real; +0xf2cc4b is a path assert

The placed views at 0xd49400000/0xd49401800/0xd49402000 all come from the same title caller,
game_scarlett_master.exe+0x4ecc821, and carry complete 14-dword resource records (texture dim 3,
256x128, format 61, layout 0x105, flags 0x300000; buffers 6144/768). XG-TEXTURE create only
computed the layout; the title never called CreatePlacedResourceX. The addresses are in the
title's own committed pool at 0xd49400000, not the registered 0xe1c800000 pool, so the normal
page-pool gate refused them. placed_resource_desc reads the resource record (not the view) and
create_placed_view_impl creates real committed host resources on demand, bypassing the
page-pool gate only for this path; this is a named deviation whose removal condition is the
title's actual creator/pool registration. TDD: a_placed_view_reads_the_resource_record_not_the_view
failed on missing placed_resource_desc, then passed. Run 72: three resources created, placed
views n=2/3/4 succeed, created=3 pso=53 removed=0, fence stage=CBV 0x1. The data fill is still
a gap: the host copies are created but not filled from title memory (the reference fills on
first use; no draw reached). The +0xf2cc4b breakpoint remains and is not the resource: it is a
title path-key assert dumping data0.rpf...D:\LocalDumps, after the DStorage
CreateStatusArray/CreateQueue calls; next slice is the path/RPF/storage resolver. No dump
retained, no upload.


## 2026-12-03 - #77: the storage wall was XMem scatter/commit, not a path resolver

The +0xf2cc4b call is XMemMapPhysicalPagesScatter, not a path API; the data0.rpf/D:/
LocalDumps lines are the breakpoint reporter's path-key dump. The scatter addresses 0x500000000
are inside the 24 GiB placeholder 0x100000000..0x700000000; MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)
failed with ERROR_INVALID_ADDRESS until the subrange was split out with
VirtualFree(MEM_RELEASE|MEM_PRESERVE_PLACEHOLDER), as the reference show_as/split does. After the
split, the mapped section was still SEC_RESERVE and the DStorage worker faulted at 0x500000040;
map_pages now commits the mapped range with VirtualAlloc(MEM_COMMIT, PAGE_READWRITE), as the
reference commit_shown/commit does. New test a_mapped_physical_page_is_writeable maps, writes and
reads a page. Run 77: break_f2=0, av500=0, pso=53, removed=0, fence stage=CBV 0x1; the DStorage
EnqueueRequest/EnqueueStatus/Submit/IsComplete calls proceed and the status entry is published
after the read (initial S_OK entries match the reference). The new first failure is a title heap
breakpoint at +0xabfe1b with rsi=... owner=private/heap, not XMem/storage. #344 pitch_texels is
queued; do not change xg.rs until the title call site is checked. No dump retained, no upload.


## 2026-12-03 - #77: the "heap" breakpoint was slot 108; the title pool is the next wall

The +0xabfe1b int3 is cmp dword [rsi+4],0; je; int3 after call [rax+0x360]. 0x360/8=108,
GetResourceAllocationInfo2, not a heap validator; rsi is the private-heap block holding the out
struct. Slot 108 was unimplemented, so the output was stale. Implemented the console ABI
(out,this,visible,count,descs,each) with per-resource allocations and the total, matching
resource.rs:934-1009; the TDD test allocation_info2_packs_each_resource_and_total failed on the
missing function, then passed. Run 78: break_ab=0, D3D12-ALLOC2 size=4194304 alignment=4194304.
The next wall was explicit CreatePlacedResourceX at 0xd57c00000, inside the committed 0x283
pool (0xd49400000 + 0xe800000) but outside the registered page pool. Added the named title-pool
deviation: a committed 0x283 address may create a real committed host resource from the console
record; normal placements still require a registered pool; removal when the title registers the
0x283 pool or the real creator path is found. Run 79: break_ab=0 break_cc=0 pso=53 removed=0,
stage=CBV 0x1; resources/views at 0xd57c00000/title-pool addresses succeed. New first failure:
AV at game_scarlett_master.exe+0x24840c5, rax=0 rsi=0 info1=0x48, after the 540-byte placed
buffer at 0xd579c6c80 (view0=0, buffer format 0). Next: that null pointer/540-byte view, not the
heap. Open: placed contents unfilled until first use; #344 pitch_texels queued. No dump
retained, no upload.


## 2026-12-03 - #77: the +0x24840c5 AV is a title-table null, not the 540-byte view

The fault is mov rcx,[rax+0x48] with rax=0 from [r14+index*8+0x290]; +0x290 is +0x270+0x20,
so the code reads title table index and index+4 as a pair and does not null-check the second.
The table dump shows entries 0..3 are title heap objects (0x70 bytes, vtable
game_scarlett_master.exe+0x61ece20, field8=0x800, field48 a destination); entries 4..7 are null.
The code copies 0x800 bytes with memmove (IAT name) into each. The 540-byte record is
[1,0,0,0,540,0,1,65537,0,1,0,1,0,0], view [0,1,5768,0,0,0,3,180,0,0,0x579c6c80,0xd,0,0,0,0]: a
structured buffer SRV (3 elements x 180) whose resource and host view are created; it is not the
null. The table entries are title-side objects, not our resource pointer (0x298... in run 80).
Next: identify the title loop/class that fills r14+0x270 and why only four of the eight pair slots
exist; do not fabricate table[4]. Placed contents still unfilled until first use; #344 pitch_texels
queued. No dump retained, no upload.


## 2026-12-03 - #77: the +0x24840c5 AV was a missing CreateQueryHeap

The r14+0x270 writer is game_scarlett_master.exe+0x247af60: a fixed 4+4 allocation
(two ring banks), not a loop, with sizes r14+0x188=0x800 and r14+0x18c=0x99c. The
"four" is a title constant, not a count we returned. Bank 1 (mode 1) calls
Device.CreateQueryHeap (slot 39) and then Device.CreateCommittedResource (slot 27);
both were missing_device! stubs returning E_NOTIMPL, so the four bank-1 entries
stayed null and the consumer faulted at +0x24840c5 on [rax+0x48].

Implemented both slots by forwarding to the host (the console already passes the
PC IID_ID3D12QueryHeap and IID_ID3D12Resource) and wrapping the readback buffer in
ResourceObject; tests first. resource_at no longer matches committed resources
(title address 0), and an address-0 placed texture view now creates a committed
resource from the 14-dword record. Runs 87-90: the AV is gone; run 90 is
pso=53 removed=0 break_ab=0 break_cc=0 with no AV. The next wall is
GetResourceAllocationInfo refusing dimension=3 2560x1440 format=86
(B5G5R5A1_UNORM) flags=0x5 (RT/UAV), followed by the title breakpoint +0x344196.
The reference maps 86/115 -> 28 and 67 -> 10 for targets, and views must use the
stand-in. Placed contents remain unfilled until first use; #344 pitch_texels
queued. No dump retained, no upload.


## 2026-12-03 - #77: console target stand-ins and the +0x344196 clear

TARGET_STAND_INS is explicit: 86/115 -> 28, 67 -> 10, applied only to RT/UAV
textures. host_resource_desc uses it and the allocation is computed from the
stand-in; run 91 recorded console 7372800 bytes vs host 15728640 (delta 8355840)
for the 2560x1440 format-86 target. Views map their first descriptor word through
host_view_format only when the resource really is in that stand-in, so a sampled
format-67 texture keeps 67. A refused target emits the named TARGET-FORMAT line.

Run 91 cleared the format-86 refusal but the same +0x344196 breakpoint fired on
the next target: depth format 19 with UAV. The host refuses depth + UAV; the
reference drops the UAV bit for the host (colour twin later). host_resource_desc
now does the same. Run 92 is pso=53 removed=0 break_344196=0 refused=0; the next
wall is CreatePlacedResourceX at 0xfa2400000, exactly the registered pool end,
then the title breakpoint +0x5707b8c. resource_at(0) still does not match
committed resources; the regression test is added. Placed contents remain
unfilled until first use; #344 pitch_texels queued. No dump retained, no upload.


## 2026-12-03 - #77: the pool end is exclusive; the reference never checks it

The reference never reads PAGE_POOLS: register/unregister only push/clear, and
create_at_address checks only desc != null and address != 0. So end and end+1 are
accepted there; that is an absence of validation, not an inclusive range.

The title's pool size is hardcoded: movabs r11,0x185c00000 at +0x24796bc, selected
by the TLS/version check +0x75140. Its helper +0x1e6c110 computes pages=size>>16,
keeps pages-1 as the last index (+0x1e6c1f3), and calls RegisterPagePool with
pages (+0x1e6c2bb). 0xfa2400000 is one page past that last index.

Decision: keep the exclusive guard. the_pool_end_is_exclusive pins end-1 inside
and end/end+1 outside. Run 93 is unchanged: pso=53 removed=0 refused=0, the
+0x5707b8c breakpoint remains. Next: find whether a second pool starts at end
(registration pending) or the allocator overruns; a diagnostic run may let end
through, but the committed guard stays. Colour twin for depth-UAV still
unimplemented; placed contents unfilled until first use; #344 pitch_texels
queued. No dump retained, no upload.


## 2026-12-03 - #77: pool-end diagnostic, no second pool, named deviation

Run 94 (RIPTIDE_POOL_END_PROBE=1) placed at 0xfa2400000 (xmem Committed,
backing 186897) and saw no second RegisterPagePool (registers=1). The title's
allocator places one page past its own last index into a committed page.

The final handling is a named deviation: pool_end_deviation(address, committed)
allows only a registered pool's exact end when xmem says Committed/Mapped;
end+1 and an uncommitted end stay outside. It logs D3D12-POOL-END-DEVIATION
with the removal condition (the allocator places inside). The env var now only
adds verbose logs; the deviation is default and named.

Run 95 (default): pso=53 removed=0 refused=0 break5707=0 deviation=1. The new
first failure is MISSING-CALL AcpHal.dll!ApuCreateHeap from +0x43ad938, then
the title breakpoint +0x43ad94e; the next wall is APU, not graphics. Colour
twin still unimplemented; placed contents unfilled until first use; #344
pitch_texels queued. No dump retained, no upload.


## 2026-12-03 - #77: AcpHal/xapu APU heap, shape contexts, Acp and connection are real

Ported the reference AcpHal/xapu heap and control objects. acphal.rs now has
ApuCreateHeap/ApuAlloc/ApuFree/maps (first-fit 32-bit device addresses from
0x10000, zeroed host blocks), AcpHalAllocate/ReleaseShapeContexts (real arrays;
run 100 XMA count 350 at APU 0x10000), and AcpHalCreate with a real Acp vtable:
connect/submit/messages. xapu.rs has a real Connection with the requested memory
and event, XApuEnqueueCommand/GetResultCount/DequeueResult for control results,
and PROCESS returns a named E_NOTIMPL (no Opus/XMA decode).

Runs 96-100 walked the init chain: heap -> shape contexts -> AcpHalCreate ->
connection -> result count. Run 100 has no APU/AcP/XApu MISSING-CALL; the shared
+0x43ad94e assert is now reached from chad.dll!XDspConnectWithMaximumStreamLimit,
the separate DSP slice (reference dsp.rs), and remains a named failure. Run 100:
pso=53 removed=0 refused=0 deviation=1. The APU heap and the handle the title
passes back are real; playback is deliberately not faked.

Colour twin still unimplemented; placed contents unfilled until first use; #344
pitch_texels queued. No dump retained, no upload.


## 2026-12-03 - #77: chad.dll DSP control path real; +0x43ad94e clears

Ported the reference DSP control path: hle/dsp.rs has a real Dsp/Stream/Status/
Command set, XDspConnectWithMaximumStreamLimit with the reference validation,
XDspActivate/Deactivate/Disconnect, and XDspSubmitCommand with the real
submitted/completed/result and ticket. The convolution is not computed; the
output block is silence and the log names it. Two tests (round-trip, bad args);
202 loader tests, clippy clean.

Run 101: D12-DSP connect base=0x1571746efc0 length=393216 ir_seconds=30
max_streams=128 max_channels=1; break43ad94e=0, apu_missing=0, dsp_missing=0,
pso=53 removed=0 refused=0 deviation=1. The breakpoint clears because the DSP
calls are real, not a stub.

The title then reaches Bink and fails 191 new compute PSOs with hr=0x80070057
(E_INVALIDARG), then hits the +0xf2cc4b breakpoint. That is a shader/PSO slice,
not the DSP; named here and not widened. Colour twin, placed contents and #344
stay open. No dump retained, no upload.


## 2026-12-03 - #77: the 190-PSO family is one 7-part console container shape

Run 102 dumped every submitted container (RIPTIDE_SHADER_DUMP). 53 created, 209
failed: 190 E_INVALIDARG + 19 E_OUTOFMEMORY. The first failed call is #53,
40f2f9ed6d702c11, 1264 bytes, node_mask=1, from the heap buffer; the nearest
accepted #52 is 162216b9cfd91aaf, 5284 bytes, node_mask=0, from the lowered image.

Parts: failed = SFI0 ISG1 OSG1 PSV0 HASH DXIL PRIV (7); accepted = SFI0 ISG1 OSG1
PSV0 RTS0 STAT ILDN HASH DXIL (9). The accepted STAT part carries the PC DXIL
bitcode 42 43 C0 DE 21 0C; the failed container has no STAT/RTS0/ILDN and keeps
a console PRIV part. riptide-verify on the failed: SizeInUint32Mismatch (167 vs
7 words) and BitcodeMagic. All 209 failed share the same 7-part signature (209
unique hashes, 192 sizes); the 19 OOM are the same shape at 572..64128 bytes,
not a different family. prepare rebuilt only the 49th-51st; the failed family is
unchanged console, so the host rejects it.

Next: the general PC-shaped rebuild (STAT/DXIL/RTS0/ILDN), like the 49th but not
only when the typed-load replacement applies. +0xf2cc4b is after the failures and
not chased. Colour twin, placed contents and #344 stay open. No crash dump, no
upload.

## 2026-12-03 - #77: the 7-part PSO family is native FSSM/XBCH, not DXIL

Run 105 closes the question left by run 102. The failed family's DXIL part has no
LLVM bitcode: its XDAT kind 0x0d entry is XBCH (zlib) and inflates to FSSM v0x101
(native GFX10). Example: #53 40f2f9ed6d702c11, DXIL part 668 B, XBCH packed=525
unpacked=1435, payload starts 46 53 53 4d 01 01 00 00; no 42 43 C0 DE anywhere.
The accepted #52 162216b9cfd91aaf carries the same XBCH entry AND bitcode at
DXIL+0x78; its STAT is a second program. Across all 271 run-102 dumps: 219 have
XBCH without bitcode, 52 have both, none other. So the earlier "general PC-shaped
container rebuild" plan does not apply; the console compiler stripped the portable
bitcode and kept only native code.

prepare now checks native_blob before the bytecode pre-pass. It requires both the
kind 0x0d XBCH entry and the absence of 42 43 C0 DE, so #52 stays unchanged and the
family is named: SHADER-PREPARE native console shader: FSSM/XBCH ... -> E_FAIL.
riptide-dxbc::build (part table + retail digest) is ported for the tests/NOTICE;
two native tests pin both branches. Run 105: pso=53 failed=0 rebuild=3 prepare=151
native=151 removed=0 refused=0 deviation=1 apu_missing=0 dsp_missing=0; #52 call
#46 creates an object. +0xf2cc4b is reached and not chased. No crash dump, no
upload.

Next slice: port the reference native front end and DXIL emitter (victory-shader
native.rs, gfx10/, emit/; translate() at emit/mod.rs:587) and its HostShader
binding/root-signature scheme (victory-gpu pipeline/root.rs, pipeline/host.rs).
Emitting the dxil alone will not match the title's root signature. ADR 0001 item
5 sanctions the port. Open: colour twin, placed contents, #344.

## 2026-12-03 - #77: native front end ported; #53 translated and PSO-created

ADR 0026 records the mapping: port victory-shader (70fb13b) as the pure,
offline crates/riptide-shader; keep the GPU/D3D12 modules and tests out; the
binding contract is b0/space 0 user data, root CBV/SRV/UAV in space 1, static
samplers s<n>/space 0, both heaps directly indexed. The pack key stays
PipelineKey::derive(Stage, console_container, flags + translator fingerprint),
and the pack blob is the HostShader encoding (dxil + binding metadata). Offline
a native container that does not translate is a build error; live it is counted
and refused by name, never silently skipped.

The vertical slice is green: #53 40f2f9ed decodes to IR, emits a 2680 B cs 6.6
DXIL container (user_data_dwords=8, one static sampler), riptide-verify
--check-psv0 accepts it (retail 3fc2aaa6...), and a real RTX 5070 creates a
compute PSO with the translated root signature. The port has 178 tests and is
clippy clean.

The first root-signature attempt AV'd: D3D12 parameter types are
DESCRIPTOR_TABLE=0, 32BIT_CONSTANTS=1, CBV=2, SRV=3, UAV=4 (I used the DX11
order), and the heap flags are 0x400/0x800; the union also needs the 16-byte
table member or RootParameter1 is 20 bytes. The layout test pins all of it.

Reconciled 209 vs 219: 271 dump files = 209 logged failures + 52 accepted-shape
+ 10 native tail containers; the tail was written in the last 1.1 s while
stderr ended mid-line, so their failure lines were cut. 209 is the logged count,
219 is the container census. Not a second family.

The live gate is unchanged: 151 native refusals, #52 green, 53 PSOs, removed=0,
deviation=1. Next: remap the title's root signature/constants/descriptors into
the translated signature, then wire prepare and the pack. The 219 are not
batched; +0xf2cc4b not chased. Open: colour twin, placed contents, #344.

## 2026-12-03 - #77: native bind remap and #53 dispatch

Added crates/riptide-render/src/roots.rs: HostShader.user_data is the only
authority for the title-slot -> b0 dword map. Table declarations take the
title's table byte offset; Constants declarations take the root-constants
dword; Descriptor/ImmediateSampler/ResourceHeap/SamplerHeap/Other and any
mismatch or missing title binding fail by name (RootMapError). Three unit tests
pin the algorithm.

#53's declaration is exactly UserData { index: 4, slot: 0, Table, dword: 0 };
the device test asserts it and maps the title table to b0[4] through that
declaration, not a hand offset. The dispatch harness (same native_pso file)
places an 8x8 R32_FLOAT 2D-array SRV, UAV and CBV at heap offsets 0/32/64,
sets b0 from map_user_data, Dispatch(1,1,1), UAV barrier, copies the UAV to a
readback and compares.

First attempt with CBV {1,1,0,0} produced 32.5/36/60.5/64: sampleLevel treated
the texel coordinates as normalized. The native sample instruction's unorm bit
is 0 (words f0900128 00020000), so the title's CBV holds inverse dimensions;
with 1/8 the output is the exact copy. NATIVE-DISPATCH ok source=1..64
expected=1..64 readback=1..64 device_removed=false on the RTX 5070. A source
readback proves the input texture before the dispatch.

The loader's SetComputeRoot* setters are still E_NOTIMPL and prepare still
refuses native by name live; next is wiring them through the mapping, then
prepare/pack. #52 stays on the bitcode path, the 219 are not batched,
+0xf2cc4b not chased. Open: colour twin, placed contents, #344.

## 2026-12-03 - #77: native pack live; #53's translated PSO; loader setters

Added riptide-shader's HostShader pack encoding (magic/version, dxil, user
data, samplers, static samplers, root slots, indexed views) with round-trip and
truncation tests. riptide-render's native_pack bin translates offline,
verifies with PSV0, and writes a one-entry pack; the key is
PipelineKey::derive(stage, console container, "riptide-native-v1" + node_mask +
pso flags + translation_fingerprint). The fingerprint includes
debug_assertions, so the pack and the release loader must share a profile; the
release key for #53 is 0ecc2a79... (the debug pack key 751c2e... does not
match and was not used).

The loader's native_pack module loads RIPTIDE_NATIVE_PACK once, computes the
same key, looks up and decodes the HostShader, and verifies the DXIL; it never
calls translate. prepare_with_state returns Prepared::Translated, the PSO path
creates the translated root signature (b0 constants, one static sampler, heap
flags 0xc00) and registers the PSO with the HostShader/root. Run 106:
NATIVE-PACK loaded 2915, SHADER-TRANSLATED dxil=2680, NATIVE-ROOT created,
NATIVE-PSO registered, pso=54 failed=0 translated=1 registered=1 removed=0
native_refused=41, #52 accepted. The first live translated container reaches
the host without device removal.

The list vtable now implements SetPipelineState, SetDescriptorHeaps and the
three compute-root setters through map_user_data and the recorded heap start;
failures log NATIVE-BIND <error> -> E_NOTIMPL, never a zero. Loader unit tests
pin table b0[4]=0x60 and constants b0[0]=9. The roots tests also pin the CBV
contract: the sample's unorm bit is 0, so the title CBV holds inverse
dimensions and is passed as a descriptor.

The next first failure is MISSING-D3D12 Allocator.AllocationCallback from
+0x188501 -> E_NOTIMPL, then an AV at rip=0x7ff8eff3742f; +0xf2cc4b is not
reached and not chased. The 219 are not batched; #52 stays on the bitcode
path. Open: colour twin, placed contents, #344.

## 2026-12-03 - #77: allocator callback recorded; the AV was our heap forwarding

Named the wall exactly: console allocator slot 9 is
SetAllocatorCallbackX(callback, context); the title calls it at
game_scarlett_master.exe+0x1884fe (logged return +0x188501) with
callback=image+0x55a5a10, context=0xd041e47c0. The reference (victory-gpu
list.rs:1637) ignores it; the Leonida ABI note records callback/context and
returns S_OK without invoking on the PC path. Implemented that: AllocatorObject
stores callback/context for its lifetime, returns S_OK, logs the recorded
values, refuses a null allocator, and has a unit test. The callback's own
invocation ABI is not known (the pointer lands inside .pdata function
0x55a4fb0..0x55a5ac9, a sort loop), so it is not guessed.

The AV at 0x7ff8eff3742f is D3D12Core.dll+0x23742f (base 0x7ff8efd00000); its
string is "Node mask mismatch between descriptor heap and command list." The
title's +0x4e4cac2 calls list slot 32 SetDescriptorHeaps, and our list_heaps
was forwarding the console heap wrappers to the host. Fixed by unwrapping each
wrapper through its vtable and host field, failing by name on a foreign heap,
and using the console heap start for translated table offsets. The callback
setter alone (run 107b) left the AV and 41 refusals; the heap unwrap (run 108)
removed it.

Run 108: pso=54 failed=0 translated=1 registered=1 removed=0
native_refused=213 (+#53 = 214 of 219; the five unreached are the run-102 tail
17fba369..., 305809281..., 6b60e764..., 7dfd9a07..., e4d850a7...),
EXCEPTION first=0, #52 accepted. The run reaches +0xf2cc4b and +0x3dda76b, not
chased. Next named missing: Queue.CopyPageMappingsBatchX (slot 31, +0xf2cc86);
the graphics list setters are the next graphics slice. The pack had to be
rebuilt because a formatting-only translator change altered the source hash
(release key bacbbd27...). The 219 are not batched; +0xf2cc4b stays unchased;
colour twin, placed contents and #344 stay open.

## 2026-12-03 - #77: real page-mapping batch; graphics setters reach the host

Read the reference queue.rs:1192-1256 and queue/behind.rs:35-37 first.
CopyPageMappingsBatchX(count, batches, pool, pool_pages, flags) maps pool
pages into the tiled heap at once; PageBatch { destination, count, ranges },
PageRange { kind, start, count }, 64 KiB pages, kinds 0 map / 1 one source to
many / 2 unmap / 3 no-op. It executes on the PC path through the page mapper,
not a recorded no-op.

Implemented xmem::copy_page_mappings: source PageState::Mapped frames ->
map_pages (MapViewOfFile3 + model map), kind 2 via UnmapViewOfFile2 with
MEM_PRESERVE_PLACEHOLDER; outside the pool, non-physical source, unknown kind
and host-map failure are named E_INVALIDARG. Loader test
the_batch_decodes_and_fails_by_name. Run 110: D3D12-QUEUE page mappings
count=1 pool=0xe1c800000 pool_pages=99776 with no failure.

Graphics: SetGraphicsRootSignature and SetGraphicsRootDescriptorTable are
stage-aware (translated root and b0 via SetGraphicsRoot32BitConstants for a
translated graphics PSO, title host root/handle otherwise); RSSetViewports,
RSSetScissorRects and OMSetBlendFactor forward. The translated table base is
the host GPU heap start, because GetGPUDescriptorHandleForHeapStart returns
that to the title. Unit test a_graphics_table_maps_into_b0 pins b0[0]=0x60.

Run 110: pso=54 translated=1 registered=1 removed=0,
native_refused=259 (+#53 = 260), EXCEPTION first=0, all four graphics setters
no longer missing, #52 accepted. All 219 run-102 native containers incl. the
five previous tail hashes are reached; the other 41 are new on the further
path. Reaches +0xf2cc4b/+0x3dda76b, not chased.

Pack/source rule recorded: the key includes the translator source revision and
settings, so a formatting-only shader change moved the release key 0ecc2a to
bacbbd27; the loader refuses a mismatched pack by name ("is not in the
translation pack: pipeline ..."). The 219 are not batched; +0xf2cc4b stays
unchased; colour twin, placed contents and #344 stay open.

## 2026-12-03 - #77: the scatter's page-0 unmap; +0xf2cc4b cleared; the terminal is the crash context

Run 111 with `RIPTIDE_XMEM_SCATTER_PROBE=1` proved `+0xf2cc4b` was
`xmem.dll!XMemMapPhysicalPagesScatter` returning 0: the title mapped
`0x540040000/0x540050000/0x540060000` to `0x162590/0x1625a0/0x1625b0`, then
asked for page 0 at each. Reference
`victory-hle/src/modules/xmem.rs:1317-1354`: null `pages` or page 0 unmaps.
Our scatter fed page 0 to `map_pages`, which rejected it.

Fix: `map_pages` unmaps on null `pages` (`unmap_frames` +
`UnmapViewOfFile2(MEM_PRESERVE_PLACEHOLDER)`), and the scatter maps a null
`pages` array or page 0 to null. Test `a_scatter_with_page_zero_unmaps`. 210
loader tests, clippy clean.

Run 112: `scatter_calls=5 scatter_failed=0`, `+0xf2cc4b` gone,
`pso=54 translated=1 registered=1 removed=0`, 642 unique refusals + #53 = 643,
#52 accepted, page mapping `count=1`, no AV/throw/device removal. The only
breakpoint is `+0x3dda76b`: a chain of `strncmp(rdi, ..., 0x20)` on the 32-byte
crash-context text at `rsi+0x2e` (the object holds
`guid=00000000-0000-0000-0000-000000000000` and XML), followed by a
30,642,893-byte minidump and a `submit.backtrace.io` attempt (DNS 12007). About
9.5 s, not the 120 s bound; it is independent of the scatter (it fired in run
110 too).

Frame: `Queue.ExecuteCommandListsX` 1, `Queue.PresentX` 1, both `E_NOTIMPL`;
draws 0. 625 recorded lists are setter-only, so there is no first draw; the
stopping calls are `Queue.ExecuteCommandListsX`/`PresentX`. Pack rule
unchanged (only #53; `bacbbd27...`). #52, the colour twin, placed contents and
`#344` unchanged.

## 2026-12-03 - #77: real queue submits and a real swapchain present

`Queue.ExecuteCommandLists`/`X` now map the console list pointers through the
`ListObject` registry (insert on create, remove on release), require a host list
and a `closed` flag (set on a successful host `Close`, cleared on `Reset`), and
call host queue slot 10 `ExecuteCommandLists`. Foreign, unclosed, hostless,
null-queue and null-array cases are named; the `E_NOTIMPL` note is gone. Tests
`a_submit_runs_only_closed_known_lists` and `a_present_requires_a_direct_queue`;
212 loader tests, clippy clean.

`Queue.PresentX` requires a DIRECT queue, creates a hidden-window flip-discard
`riptide_render::Swapchain` (256x256, R8G8B8A8_UNORM, 2 buffers) on the first
present, presents every call with `Present(1,0)`, and returns the real DXGI
status. Non-direct, no-host and swapchain-failure are named. The back buffer is
not cleared and the title's plane is not copied (named deviations).

Run 113: `exec_missing=0 present_missing=0`, submits=4 (1+1+1+2 = 5 lists),
presents=2 (index 0/1, S_OK), swapchain=1, removed=0, pso=54 translated=1
registered=1, 642 refusals + #53 = 643, #52 accepted, draws=0. The title creates
and closes 625 lists but submits 5; the 625 are the pool, not a submitted batch.

`+0x3dda76b` remains after both real submits and the real present, and the title
continues past it (present 2 is after it). It is the title's own no-identity
path: the object carries `guid=00000000-...`, empty `xbox.id`/`xbox.family`,
`TitleID: unknown`, and the `strncmp` key chain fails. The title writes a
31,000,379-byte minidump and tries `submit.backtrace.io` (DNS 12007). Recorded,
not chased; no identity synthesized, no constants decoded.

The first draw is gated by the title's load condition: after both presents it is
still creating resources and PSOs, and the no-identity crash path ends the run
before a draw. The only failing D3D12 calls in the direct-list path are the
state/sync setters (`IASetPrimitiveTopology`, `OMSetStencilRef`, `BarrierGroup`,
`SyncTop/BottomOfPipeX`, and slot 71 `WaitValue`), not a missing resource, PSO,
root signature or query. Pack rule unchanged (only #53; `bacbbd27...`). #52, the
colour twin, placed contents and `#344` unchanged.

## 2026-12-03 - #77: list state/sync real; the clear wall

`IASetPrimitiveTopology` (slot 20) now maps console 6/17..20 to triangle list 4
and 1..5 through, then calls the host; `OMSetStencilRef` (24) calls the host;
`BarrierGroup` (146) and `SyncTop/BottomOfPipeX` (131/132) emit a host UAV
barrier. The newer list layout correction: slot 71/72 (`0x238/0x240`) are
`WriteValue32/64`, and the waits are 73/74 (`0x248/0x250`); the old 0x238 call
is a bottom-of-pipe write, not a wait. Writes are recorded and applied at
submit; waits are recorded and checked before submit (50 ms poll, named
failure). A flag-1 write stores the passed value, not a GPU timestamp (named
deviation). Tests `list_state_and_barriers_reach_the_host`,
`a_bottom_of_pipe_write_is_applied_at_submit`,
`a_met_wait_passes_and_an_unmet_wait_is_named`; 215 loader tests, clippy clean.

Run 114: `topo/stencil/barrier/sync_missing=0`, 16 writes, 4 met waits
(`0xdd2b00000 comparison=7 reference=0x1`), submits=4, presents=2, removed=0,
draws=0, 580 refusals + #53 = 581, #52 accepted.

New wall before a draw: `ClearRenderTargetView` (console list slot 52, call
`+0x50a62d8`, return `+0x50a62de`) is `List.Unknown`; our vtable has no slot 52.
Named and stopped per the rule; no batch or widening. The next slice starts
with that clear (the present image needs it). `+0x3dda76b` remains: the title's
no-identity path, recorded, not chased. Pack rule unchanged (only #53;
`bacbbd27...`). #52, the colour twin, placed contents and `#344` unchanged.

## 2026-12-03 - #77: ClearRenderTargetView real; the open clear list blocks ResetX

Slot 52 `ClearRenderTargetView` is real: the title's RTV CPU handle maps through
`view_handle` to the host heap, `CreateRenderTargetView` records the host
resource in `RTV_RESOURCES`, the resource is transitioned `COMMON(0)` ->
`RENDER_TARGET(4)` once (`RTV_STATES`), and the host list records the clear.
Foreign handle, null RTV/color and null/invalid rects fail by name. Tests
`a_clear_maps_the_rtv_and_transitions_once`,
`a_clear_of_a_foreign_handle_is_named`; 217 loader tests, clippy clean.

Submits now wait on a private host fence (decision 0007): run 119
`D3D12-QUEUE submit wait value=1 completed=1`. The list reset resets the host
allocator first (`host.rs:7933-7937`) and skips a left-open empty list
(`host.rs:7927-7931`).

Run 120: the title records the clear into an **open** list it never closes
(`calls=14 reset_calls=2 closed=0`), submits a different closed list, then
`ResetX` (slot 139) at `+0x2474cc0` hits `+0x2474ce1` because the host `Reset`
is `E_INVALIDARG`; a host `Close` on that open list is `E_FAIL` (run 116). The
clear is recorded but not submitted, so it never reaches the GPU; the present
is still the blank swapchain. Named and stopped; the next slice is the open
clear list's Close/Reset. The present image is not done.

Native count reconciliation: every run's unique `SHADER-PREPARE native` set is
a strict subset of run 113's 642 (run 114 580, only-in-113 62, only-in-114 0;
runs 115-120 132..174, all subsets). It is a path branch, not a counter change:
each earlier wall truncates the later branch. 643->581 is the slot-52 clear
wall; 581->132..174 is the reset wall. Pack rule unchanged (only #53;
`bacbbd27...`); the flag-1 timestamp deviation stays. #52, colour twin, placed
contents and #344 unchanged.

## 2026-12-03 - #77: the clear close is the ClearRenderTargetView command

The clear path is real: slot 52 maps the RTV handle, records a fresh host RTV
(reference `list.rs:1472`) from the stored resource/words, transitions
COMMON(0)->RENDER_TARGET(4) once, and records the host clear. `create_committed3`
forces COMMON (reference). Foreign/null/unsupported fail by name.

The host Close of the clear list is E_INVALIDARG. Bisection: heaps skipped only
still fails; heaps+clear or clear alone skipped closes and resets; clear
skipped with the barrier kept closes; fresh RTV and legacy committed do not
change it. The allocator, PSO/resource presence, barrier, submit wait and
close/reset logic are exonerated; the rejected command is the
`ClearRenderTargetView` itself. The exact D3D12 validation is not exposed (the
debug layer is unavailable, 0x887A002D). The title's Close fails, the list
stays open, ResetX fails (+0x2474ce1) or the error path (+0x5707b8c); the clear
is recorded but never submitted, so it never reaches the GPU; the present-image
readback is not done. The console allows reset-on-open; the host needs a valid
Close; the removal condition is a host-accepted clear. No force-close, skip or
fake submit.

Native count: every run's unique SHADER-PREPARE set is a strict subset of run
113's 642 (114 580; 115-120 132..174; 130 41), a path branch, not a counter
change. Pack rule unchanged (only #53; bacbbd27). #52, colour twin, placed
contents, #344 and the flag-1 timestamp deviation unchanged.

## 2026-12-03 - #77: ClearRenderTargetView was slot 52; the real slot is 48

The loader called `CLEAR_RENDER_TARGET_VIEW = 52`. The live
`ID3D12GraphicsCommandList` vtable (read through the windows crate) gives
`ClearDepthStencilView = 47`, `ClearRenderTargetView = 48`; slot 52 is
`BeginQuery`. The host rejected the wrong-slot command and the list Close was
`E_INVALIDARG`. Fixed to 48 (unit fake slot too).

The minimal host experiment on a committed 3840x2160 R8G8B8A8_UNORM RT, with a
host RTV heap, `COMMON -> RENDER_TARGET`, clear `[0,0,0,0]`, close, execute and
readback: `rt-only` and the title's `rt+uav` (flags 0x5) both pass with
`RGBA=[0,0,0,0]` exact. A typeless view removes the device at execution (the
view must be concrete); an array2 resource removes it (not the title's array 1).
The `windows`-crate clear passes on the same resource; the raw slot-52 call
fails.

Run 131: `clear=3 bad_close=0 reset_failed=0 submits=4 presents=1`; the clear
lists close, reset and submit, and the clear executes. New wall: device removal
`0x887A0005`, reason `0x887A0001` (`DXGI_ERROR_INVALID_CALL`), at `+0x2474606`;
the present-image copy is not done. Native count remains strict subsets of run
113's 642 (114 580; 115-120 132..174; 130 41). Pack unchanged (only #53;
`bacbbd27...`); the flag-1 timestamp deviation stands; #52, colour twin, placed
contents and #344 unchanged.

## 2026-12-03 - #77: the 0x887A0001 removal was one shared host allocator

The device removal after the clear was not a recorded command. A per-list trace
and a diagnosis-only record limit showed that even an **empty** closed list
removed the device at its execute. The reset trace then showed every console
list created with the same host allocator: the title passes one console
allocator to `CreateCommandListX` for several lists, and the loader reset that
shared allocator for each list. Resetting it invalidated the earlier closed
lists' recorded commands, and their execution was the invalid call.

The reference's `HostList` owns a dedicated host allocator and always resets
that one (`host.rs:7927-7937`). Each host list now creates its own host
allocator, resets it, and releases it. The title's allocator is still checked
for kind.

Run 153: `clear=4 bad_close=0 reset_failed=0 submits=4 presents=2 removed=0
draws=0`; both presents are accepted. The PC slot map is pinned in a test;
`wait_for_submit` treats the `0xffffffffffffffff` sentinel as a removal before
the value loop; a duplicate host list in one `ExecuteCommandLists` is refused.
A 0-draw present is still not a frame; the present image is not yet cleared or
filled from the title's plane. `+0x3dda76b` recorded, not chased. Pack unchanged
(only #53; `bacbbd27...`); #52, colour twin, placed contents and #344 unchanged.

## 2026-12-03 - #77: present image copied and read back equal to the title's plane

The `Queue.PresentX` plane pointer is one of our `ResourceObject` wrappers; its
`host` field is the real 3840x2160 format-28 texture, so there is no "no host
backing" wall. The hidden swapchain now matches the plane's size. A dedicated
copy allocator/list records `COMMON/PRESENT -> COPY_DEST` on the back buffer,
`COMMON -> COPY_SOURCE` on the plane, `CopyResource(back, plane)`, copies both
sides to READBACK buffers with `CopyTextureRegion` (row pitch 15360), and
restores the states. The fresh list is closed once after creation because D3D12
will not reset an allocator a list holds.

Run 157: `bytes=33177600 equal=true psnr_db=inf hash=0x7f2c...`, `presents=2`,
`removed=0`. `nonzero=0` because the plane is the render target the title clears
to `[0,0,0,0]` and it records 0 draws; the copy and readback are real, but a
non-zero image needs a draw (#88). Pack unchanged (only #53; `bacbbd27...`);
the flag-1 timestamp deviation, #52, colour twin, placed contents and #344 are
unchanged.

## 2026-12-03 - #88: draw slots are correct; the title submits no draw

The live `ID3D12GraphicsCommandList` vtable has `DrawInstanced=12`,
`DrawIndexedInstanced=13`, `Dispatch=14` (clear 47/48); the loader maps the same
slots and the title has 3141/1305/1419 draw/dispatch call sites, including
`[rax+0x68]`/`[rax+0x60]` at 0x31ddf/0x31e17. So the slots are not the clear's
52-vs-48 problem.

The title does not reach them: the submitted frame records the full draw state
(index/vertex buffers 47/48, render targets 50, root signature/tables,
viewport/scissor, clear) but no Draw/Dispatch/Copy and no `SetPipelineState`;
`draws=0`. The draw helper at 0x31d50 gates slots 13/12 on `[rbx+0x30]==2` and a
non-null list, and its caller skips it when `sil==3`. 612/613 shader
preparations fail and only 1/54 PSOs translate, so the menu pipelines are not in
the pack. The gate is the title's render phase / missing pipelines, not the list
slot; no draw recording was written (it would be a fabricated frame). #88 stays
open behind the pipeline/phase gate. Pack unchanged (only #53); the slot pin,
shared-allocator fix, flag-1 deviation, #52, colour twin, placed contents and
#344 are unchanged.

## 2026-12-03 - #88: the phase is the menu; the wall is device slot 57

The frame is the menu, not a loading clear: it records graphics state (index and
vertex buffers 47/48, render targets 50, root signature/tables) and calls the UI
graphics pipeline at device slot 57 (`0x1c8`) 10,241 times. The 613
`SHADER-PREPARE ... E_FAIL` lines are all compute (`Cs`) background work, not
the load.

Device slot 57 is unset in the loader, so it falls to `device_missing_unknown`
and returns `E_NOTIMPL`; the title never gets a graphics PSO, never calls
`SetPipelineState`, and never draws. The reference calls 57 `unknown_pipeline`
and documents 0x1c8 as the root signature plus 388 bytes of console register
state, a POSITION/COLOR/TEXCOORD input layout and two shaders. The pipeline
creation is refused before the shader pack is consulted, so translating a
shader alone would not help. No PSO or draw was fabricated. The next step is to
decode 0x1c8 into a host graphics PSO, translate one UI shader pair, and
re-check for `SetPipelineState` plus a draw. Pack unchanged (only #53); #88
open; the slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed
contents and #344 are unchanged.

## 2026-12-03 - #88: 0x1c8 decoded; the 388-byte register state is the wall

Slot 57's 0x1c8 description is the reference's documented one: the root
signature in the first word, then six pairs ? 388 bytes of console register
state, a 188-byte input layout with POSITION/COLOR/TEXCOORD, and 512+208 /
512+176 shader code+metadata for two stages. The dump is under
`RIPTIDE_PSO57_DUMP` (first 48 calls, outside the repository).

The 388-byte block is a PM4-style register stream (`08 d8 05 40 ...`), not the
reference's subobject kinds 8/10/11/12/15, so its blend/raster/depth/topology/RT
format/sample fields are not decoded. The reference says the descriptions'
contents are "not known" and only dumps them. No host
`D3D12_GRAPHICS_PIPELINE_STATE_DESC` was guessed; slot 57 has a named handler
that returns `E_NOTIMPL`. The root signature in `w[0]` is also a console VA and
needs the title's record. #88 stays open; no PSO/draw/readback was fabricated.
Pack unchanged (only #53); the slot pin, allocator fix, flag-1 deviation, #52,
colour twin, placed contents and #344 are unchanged.

## 2026-12-03 - #88: Route 1 recovers the fixed-function state from slot 86

Device slot 86 (`0x2b0`) is the reference's `create_stream`; the title calls it
and the `StreamDesc` uses the decoded subobject kinds: 8 blend, 9 sample mask,
10 rasterizer, 21 depth-stencil, 12 input layout, 14 topology, 15 RT formats,
16 depth format, 17 samples, plus the VS/PS bytecodes. Run 164 decoded e.g.
blend `rt0 enable=1 src=5 dst=6`, raster `fill=3 cull=1`, depth `enable=0
func=8`, `topology=3`, RT `count=1 format=87`, `samples=1`. This bypasses the
388-byte slot-57 register block, and the written path makes its own root
signature from the translated shaders, so the console root-signature VA is not
needed for it.

The loader still returns `E_NOTIMPL` for slot 86 (and slot 57), so the title
never gets these PSOs and never draws. The remaining gate is translating one UI
shader pair through the #53 AOT path and creating the host graphics PSO; no PSO
or draw was fabricated. #88 stays open. Pack unchanged (only #53); the slot pin,
allocator fix, flag-1 deviation, #52, colour twin, placed contents and #344 are
unchanged.

## 2026-12-03 - #88: the UI VS/PS translate; pack and graphics PSO are the walls

The 1192-byte VS and 1452-byte PS from slot 86's written stream are DXBC and
translate through the same AOT front end as #53 (`native_pack`:
`translate` + `verify_with_psv0`), keys `14f079...`/`397807...`, DXIL
3532/3829. No graphics instruction was unsupported. `PackBuilder::insert` and
`native_pack --merge` merged #53 + the pair into a 3-entry pack.

The runtime probe shows the #53 Cs entry hits, but the runtime's 1192/1452 pair
is a different UI permutation (`33bfc6ec...`/`bc7911f9...`) than the packed
pair; the title creates many permutations. Separately, the loader's
`HostPipelineDevice` is compute-only: `create_graphics_pipeline` returns
`E_NOTIMPL`, the host graphics desc is not built, and the combined VS/PS root
signature and list bindings are not wired. No PSO/draw was fabricated; #88
stays open. The next step is to capture/translate the exact runtime pair (or
the set) and implement the one graphics PSO. Pack rule, slot pin, allocator
fix, flag-1 deviation, #52, colour twin, placed contents and #344 unchanged.

## 2026-12-03 - #88: graphics PSO adapter written; pack key still misses

`HostPipelineDevice::create_graphics_pipeline` now builds the host
`D3D12_GRAPHICS_PIPELINE_STATE_DESC` from the decoded state (blend, raster,
depth, topology, RT formats, input layout) and the VS/PS bytecodes;
`native_bind::create_root_signature_many` merges the VS/PS root bindings, and
`register_pso` registers the PSO. Format 87 is B8G8R8A8_UNORM, so no stand-in.

The run's exact pair (call 13, 33bfc6ec.../bc7911f9...) is captured.
`native_pack --merge` reports the containers as duplicate keys, but the runtime
`prepare_with_state` still returns PackMiss for that key: a pack
key/flags/translation-fingerprint mismatch, not a missing shader. Run 168 made
a root signature but no PSO object; SetPipelineState and Draw stayed 0,
presents=2, removed=0. No PSO/draw was fabricated; #88 stays open. Pack rule,
slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed contents and
#344 unchanged.

## 2026-12-03 - #88: graphics PSOs created; the draw is the next gate

The pack key miss was the profile: `translation_fingerprint` includes
`debug_assertions`, and the pack tool was built debug while the loader is built
release. The pack is now built with `cargo run --release` (same profile and
revision); the side-by-side log shows identical keys for the exact pair
(33bfc6ec.../bc7911f9..., fp/flags equal).

`CreateGraphicsPipelineState` still returned E_INVALIDARG until the graphics
root signature gained `ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT` (0x1; flags 0x0c01).
Run 170 then created 102 graphics PSOs (rtv=87, topology Triangle, vs 3532 /
ps 3829), 0 failures, presents=2, removed=0.

The draw is not submitted: SetPipelineState=0, Draw=0; only the clear/present
lists are submitted. The next gate is the draw submission (or the slot-57
preload PSO). #88 stays open. Pack rule, slot pin, allocator fix, flag-1
deviation, #52, colour twin, placed contents and #344 unchanged.

## 2026-12-03 - #88: the title records no draw list

With the list trace on, none of the 625 created/closed lists contains
SetPipelineState or a Draw* (draw-capable=0, setpipeline=0, draws=0); the
submitted lists are the clear/present ones. The draw is not a list that is
merely not submitted: it is not recorded at all.

The run ends while the title is still creating compute pipelines (hundreds of
Cs misses, then the breakpad dump). The gate is before list recording: the
slot-57 preload PSO (still E_NOTIMPL) or the initialization the failing compute
shaders hold up, not the queue. The 102 graphics PSOs from run 170 are real but
unused in these frames. No draw or readback was fabricated; #88 stays open.
Pack rule, slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed
contents and #344 unchanged.

## 2026-12-03 - #88: the slot-57 preload matches no stream PSO

Run 172 captured the written streams: the 102 graphics PSOs are 24 distinct
layouts (empty, POSITION 1016/1088, COLOR+POSITION 1192/1452, POSITION
1128/1244), all DXBC, none with TEXCOORD. The slot-57 preload is 512-byte
console machine code with a POSITION/COLOR/TEXCOORD input layout and a 388-byte
PM4 state block. The shader pair, input layout and (unknown) topology/RT differ,
so mapping the preload to a stream PSO would be a guess; none was made. The
title records no draw list; the remaining candidate gate is the init held up by
the compute misses (hundreds of Cs E_FAIL), not the queue. #88 stays open. Pack
rule, slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed
contents and #344 unchanged.

## 2026-12-03 - #88: the init gate was the sandbox id; 64 presents now

Run 173 (300 s bound, list trace, dump kept) ended at 22.2 s with 2 presents.
The minidump named STATUS_BREAKPOINT at title RVA 0x3dda76b, Game Init/Frame 0.
Disassembly showed a strncmp gate whose decrypted keys are RETAIL, CERT,
RKTR.99 and CERT.DEBUG (final 4-byte RKTR). The buffer comes from the stub at
0x55deaf4, which queries QueryApiImpl(XSystemImpl e349bd1a..., IXSystemImpl5
1861cf2e...) and calls vtable +0x20, XSystemGetXboxLiveSandboxId. The loader
returned NOT_SUPPORTED, leaving the tag empty.

The GDK documents RETAIL as the default when no sandbox is configured, and the
title's check accepts it. The loader now returns RETAIL at slot 4 (slots 3/5
stay E_NOTIMPL). Run 174: presents 2 -> 64, Game Environment prod, removed=0,
still draws=0/SetPipelineState=0/draw-capable=0; the next terminal is a null
resource lookup (call 0x145204e60 ... je int3) at title RVA 0x5707b8c, Game
Init/Frame 0.

The 586 compute Cs misses are background: the title advanced 62 more presents
with them still failing and did not wait on them. No compute shader was added
to the pack and the 612 were not batched. #88 stays open (no draw, no RT-87
pixels, no PSNR). Pack rule, profile, slot pin, allocator fix, flag-1
deviation, #52, colour twin, placed contents, #344, #447 and the debug-layer
gap unchanged.

## 2026-12-03 - #88: the reporter's int3 was the sandbox check; the fault is a deferred resource

The minidump's STATUS_BREAKPOINT at 0x3dda76b was the title's sandbox tag
check, not the cause. The real identity is read from the title's own package
(MicrosoftGame.Config TitleId 7952987A, TargetDeviceFamily Scarlett;
appxmanifest Microsoft.GameOs 10.0.18362.0) plus the reference's offline
console id/device id. The loader now serves XSystem (console/sandbox/device),
XSystemAnalytics (family/OS) and XGame TitleID; run 175 fills the reporter
(TitleID 7952987a, xbox.id ...0001, xbox.family Scarlett, xbox.os.version
10.0.18362.0, Sandbox RETAIL).

The original fault is the title's null resource getter: 0xcc2834 calls
0x5204e60 and the 0x2478140 check fails. The 2048x8192 format-53 texture at
0xfa4400000 is a committed page outside the page pool and is now created from
that page. The next resource, the 1024x4096 depth format-53 texture at
0xdae7f0000, is refused by the host (E_INVALIDARG); the getter returns null
and the title asserts.

The clear-value conversion, the null-host hand-out and the 3D-RT flag drop
were tried and reverted: the first regressed an early resource (0 presents,
access violation), the second removed the device at 97 presents
(0x887A0005/0x887A0001), and the third was wrong (dimension=3 is Texture2D).
Run 182 is the clean state: presents 61, removed 0, Game Init/Frame 0.

The next gate is the unhostable depth format-53 resource and the reference's
lazy-null host plus skipped views/draws. Draw and PSNR remain behind that.
#88 stays open; pack/profile, slot pin, allocator fix, flag-1 deviation, #52,
colour twin, placed contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: depth format 53 hosts as D32_FLOAT; dependent views skipped

The console depth format 53 is the typeless half of the reference's (55,53)
pair and has no number-compatible host format. It now hosts as D32_FLOAT (40)
for the resource/DSV and R32_FLOAT (41) for the SRV, a named stand-in; the
console clear value is omitted for the stand-in (no clear conversion). The
dependent SRV/DSV of a depth-53 resource removed the device, so both are now
null descriptors and counted (skipped_views=6, skipped_draws=0).

Run 188: presents 63, removed 0, Game Init/Frame 0. The next resource is the
format-86 render target at 0xdaf7f0000 (host CreateCommittedResource
E_INVALIDARG on its console clear value); the clear-value conversion stays
reverted. #88 stays open; identity values, pack/profile, slot pin, allocator
fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: the format-86 target depends on its optimized clear

The format-86 render target at 0xdaf7f0000 hosts as the named 86 -> 28
stand-in when its console clear value is omitted; its RTV/SRV host at 28 (the
RTV test pins it), and the target-stand-in UAV is a null descriptor counted.
But the title creates the target, reads it through an SRV and dispatches with
no explicit ClearRenderTargetView for 0xdaf7f0000, so it depends on the
optimized clear the host stand-in omits. The dependent work still removes the
device: a broad 86-view skip reached 80 presents and removed at 81; the
UAV-only skip removed at 62; the normal SRV/RTV host removed at 62.

The clean depth-53 state a1d3e20 is restored: presents 63, removed 0,
skipped_views 6, skipped_draws 0, Game Init/Frame 0. The clear-value conversion
and the ALLOW_RENDER_TARGET drop stay reverted. The next gate is the format-86
target's clear content on the host; #88 stays open. Identity, pack/profile,
slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed contents,
#344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: the format-86 zero clear; the removal is the Dispatch

The format-86 target at 0xdaf7f0000 hosts as 28 with a valid zero host clear
value (host format 28; the console B5G5R5A1 colour is not safely mapped to
R8G8B8A8, so zero is the named content deviation); the RTV/SRV/UAV views stay
hosted. Run 193 still removes the device (67 presents, 0x887A0005/0x887A0001),
so the clear content is not the cause; the direct zero-clear test refutes the
optimized-clear inference.

The submitted list trace names the state/descriptor: SetComputeRootSignature,
SetComputeRootDescriptorTable, Dispatch. The title's SetPipelineState=0 and
its compute PSO is bound through a console-only list slot the loader leaves
Unknown/E_NOTIMPL, so the host Dispatch runs without a bound host PSO and
removes the device. The next gate is the console compute-pipeline binding /
Dispatch state. The clean depth-only state a1d3e20 has no removal (63 presents,
skipped_views 6). #88 stays open; identity, pack/profile, slot pin, allocator
fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: slot 44 is a null pipeline clear; the host Dispatch is wired

The title's console SetPipelineState wrapper calls list slot 44 (0x160), not
PC slot 25; table[44] is now list_pipeline, failing by name when the PSO is not
a registered host pipeline. The loader's Dispatch was a stub returning
E_NOTIMPL (it never called the host); it is now wired to the host Dispatch with
a bound compute PSO and fails by name otherwise.

Run 194: slot 44's runtime argument is pso=0x0 (a null pipeline clear), so the
54 compute PSOs are bound through another console-only slot; slot 75 (0x258,
a byte index into a pipeline bank) is the next candidate, with 47/48/50/70 also
unknown. The compute dispatch still does not run; presents 68, removed 1 from
another host command; Game Init/Frame 0. The zero-clear content deviation
stays. #88 stays open; identity, pack/profile, slot pin, allocator fix, flag-1
deviation, #52, colour twin, placed contents, #344, #447 and the debug-layer
gap unchanged.

## 2026-12-03 - #88: console slot 75 is a descriptor heap; 47/70 are title wrappers

The console-only list slots are probed. Slot 75 carries a descriptor heap/base,
not a pipeline bank; slots 47/70 carry a stable title pointer whose entries are
title console-PSO wrappers, none a registered host PSO (host_pso_at=[]). The
bank read was unsafe on a non-pointer argument and faulted in the loader (run
196, run.exe+0x4d4b1), so only the safe argument probes remain. Slot 44 is the
console SetPipelineState wrapper with pso=0x0 (a null clear); the host Dispatch
is wired and fails by name without a bound PSO.

Run 195: presents 68, removed 1, Game Init/Frame 0; the zero-clear content
deviation stays. The next gate is the console PSO wrapper->host PSO registration
(create_compute_pipeline_state_x / register_pso key and the wrapper's host
field), not a blind read. #88 stays open; identity, pack/profile, slot pin,
allocator fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447
and the debug-layer gap unchanged.

## 2026-12-03 - #88: pipeline setter is slot 142; the removal is a CPU-side INVALID_CALL

Disassembly fixes the console pipeline slot: `[rax+0x160]` (44) is a per-element state
setter (`pso=0x0`), while `+0x329a7` loads `[ctx+0x12360]` and calls `[obj+0x470]` (slot
142). Every observed slot 142 call passes `0xffffffffffffffff` (null/unbind). No
console-slot argument matches a registered host PSO (0 of 690 probed; all 73
pipeline-handler calls are slot 44, never slot 25); the slot 47/70 bank entries are title
wrappers, not host PSOs. There is no wrapper->host PSO mapping to bind yet; the Dispatch
guard stays and fails by name.

The removal's reason is DXGI_ERROR_INVALID_CALL. The first host call that observes it is
`Device.CreateShaderResourceView` (host slot 18), but the view is a detector: leaking
released resources (202) or every host object (203), waiting the queue fence after each
submit (205), skipping clears (206) and skipping the present copy (207) all leave the
removal and only move it. The submit and present fences complete, so the invalid call is
CPU-side; the next instrument brackets resource create, descriptor writes, reset, submit
and present with before/after GetDeviceRemovedReason, per thread. #88 stays open; identity,
pack/profile, slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed contents,
#344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: slot map corrected; phase guard and slot 25 not reached; the bracket names the SRV

The reference fixes the console slots: 25 (`0xc8`) is `set_pipeline`, 44 (`0x160`)
is the SRV setter, 47 is the index buffer, 142 (`0x470`) is the ignored sample
mask. Slot 142 now returns S_OK; slot 25 maps a registered host PSO or one
unambiguous host-PSO field in a commit-checked wrapper. The state flush skips
`[rax+0xc8]` while the pipeline pointer is null, and run 213 records 0 slot-25
calls. The `0x31d50` phase guard, instrumented with the same int3/single-step
hook as the filter probes, gets 0 hits (the filter hooks fired 1047 times), so
the menu phase is behind the removal.

The removal bracket is now per-call (before/after on the same call) and tested by
a fake host that flips the reason on call N for N = 1..=5. Run 213's first
transition is `Device.CreateShaderResourceView` on the format-86 stand-in, before
S_OK and after DXGI_ERROR_INVALID_CALL. The state it invalidates is the 6-word
rewritten view description: a PC TEXTURE2D SRV is seven words, and the format
rewrite passes the stack copy. Recorded, not fixed. #88 stays open; identity,
pack/profile, slot pin, allocator fix, flag-1 deviation, #52, colour twin, placed
contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: wall harness reproduces the format-86 SRV transition

Run 214 under `tools/run-wall.py` (240 s wall) records presents=22, draws=0, and the
first DEVICE-REMOVED transition at `Device.CreateShaderResourceView` (before S_OK,
after 0x887A0001) on the format-86 stand-in. Its description is the 6-word rewritten
copy (resource 0x1c, title 0x56), so the seventh PC TEXTURE2D word is outside it.
PHASE-GUARD hits are 0 and slot-25 pipeline calls are 0. Triage reports an
`E_NOTIMPL wall` from `CreatePlacedResourceX` after the removal, a consequence.
#88 stays open; identity, pack/profile, slot pin, allocator fix, flag-1 deviation,
#52, colour twin, placed contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: host SRV width fixed; a typed buffer SRV is the new wall

`widen_view_desc` now rebuilds the PC view width (TEXTURE2D SRV 7,
TEXTURE2DARRAY SRV 9, BUFFER SRV 8, BUFFER UAV 10, ...), copies the readable
console words, zero-fills the rest, and rewrites only the format. A six-word
console TEXTURE2D record yields a seven-word host record with
`ResourceMinLODClamp = 0`; `a_six_word_texture2d_srv_gets_the_seventh_host_word`
holds it (228 tests).

Run 215 under the wall harness moves the first transition to a buffer SRV
`[0x27,1,0x1688,0,0,0,0x01680000,0]` (R32_TYPELESS, NumElements 0,
StructureByteStride 0x01680000, Flags 0). A TYPELESS buffer SRV without the RAW
flag is invalid, so this is the new named wall. PHASE-GUARD 0, slot 25 0; the
bind is still ahead. #88 stays open; identity, pack/profile, slot pin, allocator
fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: buffer SRV fields mapped by name

The console SRV description has a padding word at index 3, so the buffer union
starts at word 4: FirstElement (u64), NumElements, StructureByteStride, Flags.
`widen_view_desc` maps those fields by name; the earlier index inference took
NumElements from the padding word and StructureByteStride from NumElements, so
`0x1680000` looked like a stride when it is the element count. The real-record
test asserts the host fields and the TYPELESS/RAW rule (229 tests).

Run 216 under the wall harness still flips at `Device.CreateShaderResourceView`,
but on a valid structured buffer `[0x0,1,0x1688,0,0,0x1c200,4,0]` (UNKNOWN,
FirstElement 0, NumElements 0x1c200, stride 4) covering the 460,800-byte
resource. The field-order wall is cleared at the descriptor level; the remaining
removal at the same call is not the buffer mapping. PHASE-GUARD 0, slot 25 0;
the bind is still ahead. #88 stays open; identity, pack/profile, slot pin,
allocator fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447
and the debug-layer gap unchanged.

## 2026-12-03 - #88: the buffer SRV's resource is a buffer, not a texture

Run 217 logs the resource record at the view call: `resource_dim=1`,
width 460800, format UNKNOWN, flags 0x4; `host_res_dim=1`, same format/flags.
The SRV is a structured buffer over it (`NumElements=0x1c200`, stride 4,
460,800 bytes). The console and host types match, so there is no texture/buffer
mismatch to remap; the real pair is covered by
`a_console_buffer_resource_and_its_srv_keep_buffer_types` (230 tests). The
same-call bracket still reads `S_OK -> 0x887A0001`; the remaining cause is not
the descriptor or the resource/view type pair. #88 stays open; identity,
pack/profile, slot pin, allocator fix, flag-1 deviation, #52, colour twin,
placed contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: the buffer SRV's handle, heap and resource pointer are valid

Run 218 logs the host heap COM pointer, kind/flags/slots, handle index and the
resource registration. The failing buffer SRV and two succeeding texture SRVs
share heap 0x1495ce2cd70 (kind 0 = CBV/SRV/UAV, flags 0x1 = shader-visible,
1,000,000 slots, stride 32); the buffer handle is index 83, aligned, heap_ok,
the resource is registered and its host COM pointer matches. No
HEAP-VIEW-MISMATCH. The only difference from the succeeding views is the buffer
view itself. The last-slot/past-end bound is covered by
`a_view_handle_is_valid_at_the_last_heap_slot_and_not_one_past` (231 tests).
The same-call bracket still reads S_OK -> 0x887A0001. #88 stays open; identity,
pack/profile, slot pin, allocator fix, flag-1 deviation, #52, colour twin,
placed contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: the global oracle names the buffer SRV, no overlap

`bracket_call` records every instrumented host call in a global sequence
(thread, label, before/after, monotonic window) and dumps the last 32 records
and overlapping windows on the first transition. Run 220: `seq=241`,
tid 10844, `Device.CreateShaderResourceView`, before S_OK, after 0x887A0001, with
no overlapping call. The buffer SRV is the cause, not a detector for another
thread. The resource heap is DEFAULT committed, flags 0x4, host desc dim 1 /
width 460800 / format 0 / ROW_MAJOR / mips 1 / sample 1; the descriptor heap is
kind 0, flags 0x1, 1,000,000 slots, index 83, heap_ok. All valid; the remaining
invalid field is inside the host and needs its own removal oracle. PHASE-GUARD 0,
slot 25 0. #88 stays open; identity, pack/profile, slot pin, allocator fix,
flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: the host wrote no descriptor for the buffer SRV

Run 221 reads the 8 dwords at the CPU descriptor handle. Texture SRVs in the
same heap hold real encoded descriptors; the buffer SRV slot is all zeros. The
input description is at the PC offsets (Format, Dimension, Mapping,
FirstElement, NumElements=0x1c200, Stride=4, Flags=0), not at words 2-5, so the
two-word-late copy is not this build's state and the host did not read
NumElements=0. The zero output means the host rejected or no-op'd the call
before writing; the host's own removal reason is still needed. PHASE-GUARD 0,
slot 25 0. #88 stays open; identity, pack/profile, slot pin, allocator fix,
flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: SRV union is at offset 16; buffer SRV fixed, wall moves to a UAV

The device-gated named-field `D3D12_SHADER_RESOURCE_VIEW_DESC` buffer SRV test
passes. The offset test shows `Anonymous` at offset 16, not 12: the union is
8-byte aligned because `FirstElement` is u64, so word 3 is padding and the union
starts at word 4. The console record matches, so the loader copies in place and
the widths include the pad (BUFFER 9, TEXTURE2D 8, TEXTURE2DARRAY 10). 233 tests
pass. Run 222 writes a real buffer-SRV descriptor, reaches 25 presents, and the
first removal moves to `Device.CreateUnorderedAccessView` (seq 4376, before S_OK,
after 0x887A0001). The buffer SRV wall is cleared; the UAV is the new named wall.
PHASE-GUARD 0, slot 25 0. #88 stays open; identity, pack/profile, slot pin,
allocator fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447
and the debug-layer gap unchanged.

## 2026-12-03 - #88: UAV union at word 2; the wall moves to a depth-53 UAV

`D3D12_UNORDERED_ACCESS_VIEW_DESC` has no Shader4ComponentMapping, so its union
starts at word 2; the buffer fields are FirstElement 8-15, NumElements 16,
Stride 20, CounterOffset 24-31, Flags 32. The loader's words already match and
the named-field device test plus the offset test pass (235 tests). Run 224 writes
real UAV descriptors and advances from 25 to 59 presents. The first removal
moves to `Device.CreateUnorderedAccessView` on the depth-53 resource (console
format 53 hosted as D32_FLOAT, flags ALLOW_DEPTH_STENCIL) with view format 0x38,
dimension 5 (TEXTURE2DARRAY), array size 6; the host descriptor slot is all
zeros. That depth UAV is the new named wall. PHASE-GUARD 0, slot 25 0. #88 stays
open; identity, pack/profile, slot pin, allocator fix, flag-1 deviation, #52,
colour twin, placed contents, #344, #447 and the debug-layer gap unchanged.

## 2026-12-03 - #88: depth UAV skipped; no removal, new VCRUNTIME access violation

`is_depth_resource` (depth flag and console 53 or host D32_FLOAT) makes
`create_unordered_access_view` write a null descriptor, count `VIEWS_SKIPPED` and
return success; `the_depth_stand_in_uav_is_skipped` covers it (236 tests). Run
225: 312 depth-UAV skips, skipped_views=4282, no device removal, 57 presents.
A new wall follows: an access violation writing address 0x40 in
VCRUNTIME140.dll+0x1e250 after the skipped UAV, title-side, not a host removal.
No draw was recorded, so no dependent draw was skipped. PHASE-GUARD 0, slot 25 0.
#88 stays open; identity, pack/profile, slot pin, allocator fix, flag-1
deviation, #52, colour twin, placed contents, #344, #447 and the debug-layer gap
unchanged.

## 2026-12-03 - #88: the 0x40 null is a title .data global in a CRT memset

The run-225 dump gives thread 0x57a0, 0xC0000005 at VCRUNTIME140+0x1e250,
write to 0x40, RCX=RDX=0x40. The top return is title RVA 0x5ebea38, after the
memset thunk 0x145f40580 at 0x5ebea33; the destination is loaded from title RVA
0x77e4260 (a .data BSS global holding 0x40). The caller frames include the
CRT/exit path 0x5b82e26/0x5b82eb0. It is not the skipped depth UAV: its handles
were 0x31e24f00/0x23906994f00, and no draw used the UAV (draws=0). The next
instrument is a watch on RVA 0x77e4260 for the writer of 0x40. PHASE-GUARD 0,
slot 25 0. #88 stays open; identity, pack/profile, slot pin, allocator fix,
flag-1 deviation, #52, colour twin, placed contents, #344, #447 and the
debug-layer gap unchanged.

## 2026-12-03 - #88: the 0x40 is memset aligning a NULL destination, not a stored pointer

Run 25 arms the new kind-3 slot watch at RVA 0x76b4260 (the earlier 0x77e4260
was off by 0x130000). The only direct writer is 0x5eb6aec `mov [rip+0x17fd76d],
rax` with rax=0; the only reader is 0x5ebea22. No title store writes 0x40. At
the crash the load reads 0 and the call is memset(0, 0, 0x40000). VCRUNTIME's
memset aligns the null destination up to a 64-byte boundary: r9 = (0 & 0x3f) -
0x40 = -0x40, rcx becomes 0x40, r8 becomes 0x3ffc0, and `vmovdqa64 [rcx], zmm0`
faults writing 0x40. The crash context's RCX=RDX=0x40 and R9=-0x40 are those
post-prologue alignment values, not the caller's arguments. The two 256x256
pointer slots (0x76b4260, 0x76b4300) are both null. The populate site is
0x2913480 `mov [rsi+0x10], rax`: for the records at 0x76b4250 and 0x76b42f0 it
stored the getter 0x4fd2940's result, which was 0. The title's own crash log
records `Game State: Game Init`, `Frame: 0`; the entry thread (tid 9984) is on
the CRT exit path while the render thread (16436) still presents. The trigger
for main returning and the getter's null result are follow-on. Run 25: 44
presents, removed absent, draws=0. PHASE-GUARD 0, slot 25 0. #88 stays open;
depth UAV guard, zero-clear deviation, identity, pack/profile, slot pin,
allocator fix, flag-1 deviation, #52, colour twin, placed contents, #344, #447
and the debug-layer gap unchanged.

## 2026-12-03 - #499: 2679 of 2682 missing (Cs) containers merged; the compute bind works

`riptide-dxil` now decodes the new-style casts (code 38 `SIToFP`, plus 30-33
and 35-37); the offline `native_pack --merge-manifest` re-run merges 2679 of
2682, with 3 residuals: two verifier `bad record` at the 8-operand code-46
record and one GFX10 lane-mask translate. The 278 MB pack
`riptide-native-pso-release.hsh` drops the runtime misses to 3 and the dispatch
refusals to 0. Run 33: 655 presents, `translated=2448`, `native_refused=241`,
`SetPipelineState=30`, `NATIVE-BIND pipeline graphics=false`, draws=0, then the
same `0x40` VCRUNTIME AV with the crash log at Game Init/Frame 0. The bind gap
is confirmed as PSO creation; slot 57 is the draw gate; #490 stays draft.
Depth-53 UAV skip, slot 25, identity, pack/profile and phase guard unchanged.
## 2026-12-04 - Backfill: runs 139-144 and the 2026-12-04 evidence

This entry closes the journal gap left at 2026-12-03. Each source below is linked; a
run or file with no measured evidence is named as such and is not summarised.

### Live runs

Runs 139 and 142 are recorded in
[2026-12-03-present-target-instruments.md](evidence/2026-12-03/2026-12-03-present-target-instruments.md)
on this branch. Runs 143 and 144 are recorded in the same file on
`upstream/research/483-pso-gap` at commit `9a105d4`; they are linked at that pinned
commit because they are not on `master` yet.

**Run 139** ([section](evidence/2026-12-03/2026-12-03-present-target-instruments.md#live-run-139-the-real-irreducible-set-is-19-and-526-is-reached)):
the wave-32 pack had 19 irreducible misses (the 16 `#854` group=64 refusals plus
three known), and #526 was reached. The run recorded `draws=220 presents=73
SetPipelineState=247 translated=2670 native_refused=19`; every one of the 73 presents
was black (`nonzero=0`).

**Runs 140 and 141** ([file](evidence/2026-12-03/2026-12-03-present-target-instruments.md)):
the evidence file has no run-140 or run-141 section. They are not summarised. This is
the stop condition, not a measured result.

**Run 142** ([section](evidence/2026-12-03/2026-12-03-present-target-instruments.md#live-run-142-526-clears-and-the-mesh-psos-are-created)):
the emitter workaround (a volatile private hop before the LDS atomic) cleared #526:
0 compute-PSO failures, 18 remaining `Cs` misses, and 2,921 `Ms` graphics PSOs
created. The run recorded `presents=74 draws=223 dispatches=26 SetPipelineState=249
translated=2671 native_refused=18 pso=60145`; all 74 presents were black, no mesh
dispatch was recorded, and the terminal was the #88 getter-null `memset` at Game
Init. The root-1 user-data remap gap is separate.

**Run 143** ([record](https://github.com/Nixitov/Riptide-Native/blob/9a105d41dd637975a3cc39da51bdc3df36fc5e57/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#run-143g-the-user-data-5-deferral-clears-the-e_notimpl)):
the user-data-5 deferral cleared the E_NOTIMPL (143g); the #88 record's getter
returned the console GPU VA and the AV cleared (143h/i/k); `Device.CreateStream` was
implemented and the pack was the gate. Runs 143u/v/w/x showed the terminal is the
title's CPU-mirror flag gate at `[rsi+0x45] & 4`, not VirtualAlloc; 143y showed the
flag is title-side opt-in and the dimension>1 heap returns 0. Run 143x recorded
`pso=60676 presents=102 draws=307 SetPipelineState=355 translated=2671
native_refused=18`; the frame was black.

**Run 144a-c** ([section](https://github.com/Nixitov/Riptide-Native/blob/9a105d41dd637975a3cc39da51bdc3df36fc5e57/docs/evidence/2026-12-03/2026-12-03-present-target-instruments.md#run-144a-c-the-dim1-heap-is-the-0xd49400000-pool-and-it-is-full)):
the dimension>1 heap is the title's `0xd49400000` pool (size `0x89700000`). The
`size=0x260000`, `align=0x10000` request does not fit: the last free block is
`0x2baa0`, the allocator returns `0xffffffff`, and the title raises at `0x2219620`
(`0x2219650`). The run backed 6,136 resources / 2,756,907,008 bytes; this is the
title-pool free state, not a refused `VirtualAlloc` and not the `+0x45` flag. Run
144c recorded `pso=60676 presents=103 draws=307 SetPipelineState=353 translated=2671
native_refused=18`; the frame was black 103/103.

### 2026-12-04 evidence files

- **[CBV upload lifetime and submit refresh (#563)](evidence/2026-12-04/2026-12-04-cbv-upload-lifetime.md)**:
  the one-upload-per-(title, size, host handle) rule is documented, and a loader test
  refreshes the same upload across two simulated submits, updating the bytes and
  keeping the zeroed tail; refresh is wired at both queue submit entries.
- **[Offline CI gates batch (#564, #565, #567, #568, #569, #574)](evidence/2026-12-04/2026-12-04-ci-offline-gates-batch.md)**:
  17 Python self-test files pass, status-check and wall-lookup exit 0, and the
  strict-joins and diagnostics shader tests pass; the frame-compare test now fails by
  name when a pinned interpreter is missing instead of skipping.
- **[Console slot call-site scan (#750, claim #784)](evidence/2026-12-04/2026-12-04-console-slot-scan.md)**:
  `--all` ranks 160 console slot candidates, joins 66 loader vtable entries, keeps the
  three anchors at 57/86/142, and reports 5342 ambiguous displacements without
  guessing a slot; the slot-scan self-test passes.
- **[Full console view-descriptor width and field table (#558)](evidence/2026-12-04/2026-12-04-console-view-descriptors.md)**:
  the SRV/UAV/RTV/DSV width matrix is documented and pinned by a named loader test;
  RTAS remains UNKNOWN at 5 words against the 6-word PC struct, and code-derived rows
  are labelled separately from the observed buffer SRV/UAV runs.
- **[CPP-THROW and terminate triage (#749, claim #778)](evidence/2026-12-04/2026-12-04-cpp-throw-triage.md)**:
  triage parses the `CPP-THROW` records and the terminate `int3`; run-124 is a
  `_com_error` `E_OUTOFMEMORY`, run-143u terminates at
  `game_scarlett_master.exe+0x2219650` after `D3D12-ALLOC2 size=2490368`, and 24
  triage tests pass.
- **[Fake-host call-order baseline for the d3d12_xs split (Slice 0, #453, claim #713)](evidence/2026-12-04/2026-12-04-d3d12-xs-call-order-slice0.md)**:
  29 fake-host callbacks are instrumented test-only; the baseline has 83 `FAKECALL`
  lines, 91 test-ok lines, 0 failures and SHA-256
  `e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9`; the full
  loader suite is 235 lib plus 3 integration plus 1 example (239), all passing.
- **[d3d12_xs.rs mechanical split plan (#453, claim #713)](evidence/2026-12-04/2026-12-04-d3d12-xs-split-plan.md)**:
  all 709 top-level items are mapped to a destination module, the 15,880-line base
  file and the 235/91 test counts are pinned, and source and tests are untouched;
  fmt, clippy, the loader suite and the evidence index pass.
- **[Dashboard push retry after concurrent merges](evidence/2026-12-04/2026-12-04-dashboard-push-retry.md)**:
  a rejected dashboard push is rebased onto the new master and the retry succeeds;
  the observed non-fast-forward failure is reproduced and cleared.
- **[Nightly dashboard refreshes STATUS counters (#648)](evidence/2026-12-04/2026-12-04-dashboard-status-refresh.md)**:
  a synthetic newer report updated STATUS presents 22 to 73 and draws 0 to 220 and
  re-rendered the README; with no newer report the tool made no counter changes and
  all three files stayed byte-identical.
- **[Remove the dead loader record/submit slice (#463)](evidence/2026-12-04/2026-12-04-dead-recorder-removal.md)**:
  the dead record/submit slice is deleted; `cargo test -p riptide-loader` passes 232
  unit tests (236 across targets) after removing 27 dead tests, and fmt, clippy and
  the reference search pass.
- **[Fresh-device bisect of the run-224 depth-UAV rejection (#448, claim #732)](evidence/2026-12-04/2026-12-04-depth-uav-probe.md)**:
  on an RTX 5080 the exact run-224 case is rejected with `0x887A0001` and the device
  does not survive (`0x887A0005`); a mismatched view format and the resource's
  missing UAV access are each sufficient, while the colour view control and the depth
  resource without a view survive.
- **[DXBC version/size/PSV0 mutations on native Windows D3D12 (#583, claim #730)](evidence/2026-12-04/2026-12-04-dxbc-psv0-host-mutations.md)**:
  native D3D12 accepts the valid controls, the too-small DXIL `SizeInUint32`, stale
  PSV0 and an oversized outer size; it returns `E_FAIL` for outer version 2.0, a
  too-large DXIL `SizeInUint32`, a truncated outer size and stale DXIL part sizes;
  no case removed the device.
- **[Network-free DXIL validator gate (#671)](evidence/2026-12-04/2026-12-04-dxil-validate-synthetic.md)**:
  a missing archive is a named SKIP, a synthetic archive reaches the validator
  success path through a test-only checksum override, and a wrong checksum still
  exits 2; curl is never called.
- **[Offline DXIL validator gate tests (#570, claim #615)](evidence/2026-12-04/2026-12-04-dxil-validator-offline-gates.md)**:
  both offline gate tests exited 0; hosted Windows is not yet verified.
- **[Changed-only evidence contract (#566)](evidence/2026-12-04/2026-12-04-evidence-check-changed.md)**:
  the self-test passes, including the unchanged legacy skip, added and modified
  invalid entries failing by name, a modified valid entry passing, and an unknown
  base exiting 2.
- **[GPU draw through a shader-visible descriptor table (#757, claim #776)](evidence/2026-12-04/2026-12-04-gpu-descriptor-table-draw.md)**:
  an indexed triangle samples a synthetic 2x2 RGBA8 texture through a shader-visible
  SRV heap and a root descriptor table; all 4096 readback pixels match the expected
  image (BLAKE3 equal), including exact red, green, blue and yellow quadrants.
- **[Graphics-stage PSV0 resource checks (#748, claim #780)](evidence/2026-12-04/2026-12-04-graphics-psv0-resources.md)**:
  9 PSV0 integration tests pass with 0 failed; stage tags and resources are checked
  for Vs/Ps/Gs/Hs/Ds/Ms/As, V0 keeps the no-stage rule, and the compute tests still
  pass.
- **[Bound HLE wide and narrow string walks (#591)](evidence/2026-12-04/2026-12-04-hle-string-bounds.md)**:
  shared `wide_text` and `narrow_text` helpers stop at 4096 units and refuse a
  missing NUL; the Windows-target build and clippy pass, and the HLE tests are
  `cfg(windows)` so Windows CI executes them.
- **[Checked title array spans before HLE slicing (#589)](evidence/2026-12-04/2026-12-04-hle-title-spans.md)**:
  `title_span` checks overflow and the whole readable committed span before slicing;
  tests cover XMem free/copy and the active root-constant/rect slices, the
  Windows-target build and clippy pass, and Windows CI executes the tests.
- **[Direct hostile-pointer coverage for the loader probes (#521, claim #709)](evidence/2026-12-04/2026-12-04-hostile-probe-coverage.md)**:
  direct tests for `list_heaps`, `list_pipeline` and `list_probe_slot` assert the
  shared guard's named refusal, no fault and no host call; 262 loader library tests
  pass (up from 259).
- **[Root-signature version and parameter-kind census (#562)](evidence/2026-12-04/2026-12-04-root-signature-census.md)**:
  the only committed RTS0 fixture is version 1 with one constant block, one SRV root
  descriptor and two UAV root descriptors; no version 3 entry exists, and synthetic
  tests cover versions 1, 2 and unsupported 3.
- **[Workspace rustdoc gate (#575)](evidence/2026-12-04/2026-12-04-rustdoc-gate.md)**:
  the workspace documents with warnings denied; six public docs that linked private
  items in `riptide-shader` now use code spans, and CI runs the gate.
- **[Texture layout validation errors (#595, claim #616)](evidence/2026-12-04/2026-12-04-texture-layout-errors.md)**:
  RED showed 25 unit tests passing and five failing; GREEN showed 31 unit tests and
  11 integration tests passing.
- **[Synthetic PE fixtures for the tool tests (#573)](evidence/2026-12-04/2026-12-04-tool-synthetic-fixtures.md)**:
  the shared fixture now carries `.text`, `.pdata` and the IAT thunk; 8 new
  assertions cover wall-probe, slot-scan and all four tls-boundary-check outcomes.
- **[Atomic XMem model free and backing removal (#520)](evidence/2026-12-04/2026-12-04-xmem-free-lock.md)**:
  a `PHYSICAL_OPS` guard spans the model free and backing removal, an allocate now
  waits for that window, the regression test is added, and the Windows-target build
  and clippy pass.
- **[XMem LowMemory profile and statistics (#578)](evidence/2026-12-04/2026-12-04-xmem-low-memory-profile.md)**:
  `RIPTIDE_XMEM_PROFILE` selects Default/LowMemory once and logs `MEM-PROFILE`;
  working-set statistics use `AddressSpace::usage()` and the selected cap; transfer
  rounds to 2 MiB and refuses more than the used span; tests cover both profiles and
  transfer, and a live Windows run is still pending.
- **[Journal and NEXT backfill for runs 139-144 and the 2026-12-04 evidence (#751, claim #788)](evidence/2026-12-04/2026-12-04-journal-next-backfill.md)**:
  the backfill's own record of the 26 pre-existing source files, the measured run
  entries (with runs 140-141 named as unmeasured), and the status-check and strict
  evidence-index commands.
- **[Correction: the "interactive player-select" runs 471-477 were our non-advancing reading stream](evidence/2026-12-03/2026-12-03-present-target-instruments.md)**:
  `GetNextReading` always returned `S_OK` with the same reading and
  `GetSequenceNumber` was always 0, so the title's 392M-call drain never
  terminated and the frame stayed in the apparent "interactive" loop
  (`presents` ~700, `stage=Ms 0`). Run 478's fixed stream removed the drain and
  the title matched the no-input baseline (`presents=162`, `stage=Ms 2930`); the
  player-select-loop conclusion is withdrawn and the runs are kept.
- **[Run 480 300 s default: finite PSO precompile then a flat black steady loop; Run 481 frame probe](evidence/2026-12-03/2026-12-03-present-target-instruments.md)**:
  the `Ms` precompile is done by ~90 s (`Ms` 18 -> 2,930; graphics 50,608 ->
  58,020) and the title then runs 1,837 presents / 19,499 draws / 1,764
  dispatches with every present black, `MESH-BIND=0`, no `Game State`; the
  90 s frame probe target (160) was not reached (154 presents) and the Run 480
  frame-180 chain rules out refused PSO, degenerate counts, clear-after and the
  general present-source mismatch, leaving viewport/scissor and a black sampled
  texture/vertex colour as the next measurement.
- **[Run 487/488: content streaming is active; the late window hammers QAPI.Query and never binds Ms](evidence/2026-12-03/2026-12-03-present-target-instruments.md)**:
  the uncapped aggregates withdraw the "world read never issued" conclusion —
  9,767 DStorage enqueues / 407.6 MB, 24,267 plain `ReadFile`, 7,305 resources
  (1,684 textures), largest request 18.4 MB. The late-window census hammers
  `QAPI.Query` (+2,773 in 70..110 s) while `Bind.Ms`, `DrawMeshTasks` and
  `DispatchMesh` are 0; the first call after the last content read is one
  `Fence.GetCompletedValue` returning value 426 (no error), and `Queue.Wait`
  (E_NOTIMPL) is never called.
