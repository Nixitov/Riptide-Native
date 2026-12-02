# Requests

Append-only. One block per request. Do **not** use a blocking question dialog for
access, a long run, or a direction change: append here, end the turn, and the
coordinator answers in the next prompt.

## 2026-12-02 - Live N0 boot run (first entry)

**What.** Run the title once through the new loader to get the first live report:
TLS callbacks, entry, and the first failure line.

**Why.** Bind-only already proves mapping and binding (1 HLE, 476 host, 72 title,
38 missing; first missing `xmem.dll!XMemAlloc`). The live run answers the next
question: which missing surface is actually called first, whether `accept` is called
(and by whom), and whether entry/TLS work. It is the first live result, not a
performance measurement.

**Cost.** One title process, bounded to 120 s, one cache directory outside the repo,
no frame measurement. The lock is held while it runs.

**If refused.** Do not launch. I will implement the first called HLE surface offline
(most likely `xmem`) and re-request; no other path needs the title yet.

**Exact command.** Run in PowerShell. It creates the lock with `CreateNew`; if the
lock is held, it prints `LOCK HELD` and does not launch. It releases the lock in
`finally`, even on failure.

```powershell
$lock = 'C:\Users\Nix\Desktop\VIctory-research\public-v082\tools\game.lock'
$cache = 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-1'
try { $lockStream = [IO.File]::Open($lock, 'CreateNew', 'Write', 'None') }
catch { Write-Output "LOCK HELD: $lock"; exit 5 }
try {
    if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
    $p = Start-Process -FilePath 'cargo' -ArgumentList @(
        'run', '--release', '--quiet', '-p', 'riptide-loader', '--example', 'run', '--',
        '--exe', 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe',
        '--cache', $cache
    ) -NoNewWindow -PassThru `
      -RedirectStandardOutput "$cache\stdout.log" -RedirectStandardError "$cache\stderr.log"
    if (-not $p.WaitForExit(120000)) { $p.Kill(); Write-Output 'TIMEOUT 120 s' }
    Write-Output "EXIT $($p.ExitCode)"
    Write-Output '--- stderr (tail) ---'
    Get-Content "$cache\stderr.log" -Tail 200 -ErrorAction SilentlyContinue
    Write-Output '--- loader-report.txt ---'
    Get-Content "$cache\loader-report.txt" -ErrorAction SilentlyContinue
} finally {
    $lockStream.Dispose()
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}
```

**What it will teach.**

- First line: the first called missing import (module, symbol/ordinal, address tried,
  provenance) or the first entry fault (`rip`, module+RVA, last five imports).
- Whether `WS2_32!accept` is called; the stub names the caller's module+RVA.
- Whether the two TLS callbacks run and entry starts.
- The bind-only baseline is `docs/evidence/2026-12-02/2026-12-02-loader-bind-only.md`.

**Do not launch while another run holds the lock.** The lock is the only arbiter.

## 2026-12-02 - Live N0 run 2 (after virtual-memory config)

**What.** Run the title once more through the loader, with the same trap instrument,
to name the next missing call after `D3D12ConfigureVirtualMemoryX` now succeeds.

**Why.** Live run 1 called exactly one missing import,
`d3d12_xs!D3D12ConfigureVirtualMemoryX`, then asserted on `E_NOTIMPL`
(`2026-12-02-loader-live-1.md`). That surface is now implemented for real
(`src/hle/d3d12_xs.rs`: validate, fill host user-space range, `S_OK`). The next call
is unknown: the list order says `D3D12XboxCreateDevice` (renderer-bound), but the title
may reach audio, input or more XMem first. Only the run can order them.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. Continue with the renderer-bound `D3D12XboxCreateDevice`
only if the renderer work has started; otherwise keep the 24-item table current and
wait.

**Exact command.** Run in PowerShell. It takes `game.lock` with `CreateNew`, runs the
release runner directly (so `Kill` stops the title, not a cargo wrapper), and releases
the lock in `finally`, even on failure.

```powershell
$lock = 'C:\Users\Nix\Desktop\VIctory-research\public-v082\tools\game.lock'
$cache = 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-2'
$runner = 'C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native\target\release\examples\run.exe'
try { $lockStream = [IO.File]::Open($lock, 'CreateNew', 'Write', 'None') }
catch { Write-Output "LOCK HELD: $lock"; exit 5 }
try {
    if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $p = Start-Process -FilePath $runner -ArgumentList @(
        '--exe', 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe',
        '--cache', $cache
    ) -NoNewWindow -PassThru `
      -RedirectStandardOutput "$cache\stdout.log" -RedirectStandardError "$cache\stderr.log"
    if (-not $p.WaitForExit(120000)) { $p.Kill(); Write-Output 'TIMEOUT 120 s' }
    Write-Output '--- MISSING-CALL in order ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'MISSING-CALL' | ForEach-Object { $_.Line }
    Write-Output '--- ENTRY FAULT ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'ENTRY FAULT' | ForEach-Object { $_.Line }
    Write-Output '--- loader-report.txt ---'
    Get-Content "$cache\loader-report.txt"
} finally {
    $lockStream.Dispose()
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}
```

**What it will teach.** The next missing import in call order, its caller
`module+RVA`, the failure value it was given, and whether the title proceeds past it.
`traps bound: 24` is the baseline; no missing import has been stubbed.

## 2026-12-02 - Live N0 run 3 (kernel loader, dynamic export names)

**What.** Run the title once more to name the first `xgameruntime.dll` export that the
title resolves after the dynamic load now succeeds.

**Why.** Run 2 got past `D3D12ConfigureVirtualMemoryX` but asserted because
`LoadLibraryExW("xgameruntime.dll")` returned null (`2026-12-02-loader-live-2.md`). The
kernel-loader HLE now answers console names with a pseudo handle and logs every
unresolved dynamic export as `MISSING-EXPORT <dll>!<name> from <module>+0x<rva>` before
returning null (`src/hle/kernel.rs`, `src/hle/xgameruntime.rs`). The next run tells us
the first runtime export the title actually asks for, in order.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. The next offline work is the first `xgameruntime` export
only if the title's own code or the translator makes the order clear; otherwise wait for
the run rather than guess.

**Exact command.** Run in PowerShell. It takes `game.lock` with `CreateNew`, runs the
release runner directly, and releases the lock in `finally`, even on failure.

```powershell
$lock = 'C:\Users\Nix\Desktop\VIctory-research\public-v082\tools\game.lock'
$cache = 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-3'
$runner = 'C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native\target\release\examples\run.exe'
try { $lockStream = [IO.File]::Open($lock, 'CreateNew', 'Write', 'None') }
catch { Write-Output "LOCK HELD: $lock"; exit 5 }
try {
    if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $p = Start-Process -FilePath $runner -ArgumentList @(
        '--exe', 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe',
        '--cache', $cache
    ) -NoNewWindow -PassThru `
      -RedirectStandardOutput "$cache\stdout.log" -RedirectStandardError "$cache\stderr.log"
    if (-not $p.WaitForExit(120000)) { $p.Kill(); Write-Output 'TIMEOUT 120 s' }
    Write-Output '--- MISSING-CALL / MISSING-EXPORT in order ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'MISSING-CALL|MISSING-EXPORT' | ForEach-Object { $_.Line }
    Write-Output '--- ENTRY FAULT ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'ENTRY FAULT' | ForEach-Object { $_.Line }
    Write-Output '--- loader-report.txt ---'
    Get-Content "$cache\loader-report.txt"
} finally {
    $lockStream.Dispose()
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}
```

**What it will teach.** The first dynamic export the title resolves (or the first
missing call, if the load path changes), its caller `module+RVA`, and whether the title
proceeds after a null. Baseline: `21 HLE / 470 host / 72 title / 24 missing`, 24
traps.

## 2026-12-02 - Live N0 run 4 (runtime initialisers, first area query)

**What.** Run the title once more now that the six `xgameruntime.dll` initialisation
exports exist, to see whether the title proceeds past initialisation and which runtime
area it asks for first.

**Why.** Run 3 resolved six runtime exports in one block and got null for all of them,
then asserted (`2026-12-02-loader-live-3.md`). Those six are now implemented; the
initialisers return `S_OK`, `XErrorReport` logs, and `QueryApiImpl` returns
`NOT_SUPPORTED` after logging `MISSING-QAPI provider=<guid> iid=<guid> from
<module>+0x<rva>`. Run 4 names the next area in call order, or shows that the
initialisation surface was all that was needed at this point.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. No runtime area is guessed from a GUID table; the run is
the authority on which area is reached first.

**Exact command.** Run in PowerShell. It takes `game.lock` with `CreateNew`, runs the
release runner directly, and releases the lock in `finally`, even on failure.

```powershell
$lock = 'C:\Users\Nix\Desktop\VIctory-research\public-v082\tools\game.lock'
$cache = 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-4'
$runner = 'C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native\target\release\examples\run.exe'
try { $lockStream = [IO.File]::Open($lock, 'CreateNew', 'Write', 'None') }
catch { Write-Output "LOCK HELD: $lock"; exit 5 }
try {
    if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $p = Start-Process -FilePath $runner -ArgumentList @(
        '--exe', 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe',
        '--cache', $cache
    ) -NoNewWindow -PassThru `
      -RedirectStandardOutput "$cache\stdout.log" -RedirectStandardError "$cache\stderr.log"
    if (-not $p.WaitForExit(120000)) { $p.Kill(); Write-Output 'TIMEOUT 120 s' }
    Write-Output '--- MISSING-CALL / MISSING-EXPORT / MISSING-QAPI in order ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'MISSING-CALL|MISSING-EXPORT|MISSING-QAPI' | ForEach-Object { $_.Line }
    Write-Output '--- ENTRY FAULT ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'ENTRY FAULT' | ForEach-Object { $_.Line }
    Write-Output '--- loader-report.txt ---'
    Get-Content "$cache\loader-report.txt"
} finally {
    $lockStream.Dispose()
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}
```

**What it will teach.** Whether the six initialisers suffice, and if not, the first
`MISSING-QAPI` GUID pair and caller. Baseline: `21 HLE / 470 host / 72 title / 24
missing`, 24 traps, 30 loader tests.

## 2026-12-02 - Live N0 run 5 (first input method)

**What.** Run the title once more now that `GameInputCreate` returns a real COM object,
to name the first `IGameInput` method the title calls.

**Why.** Run 4 got past the runtime initialisers and five area queries, then asserted at
`+0x5925915` because `GameInputCreate` returned `E_NOTIMPL`
(`2026-12-02-loader-live-4.md`). It is on the boot path. The object now exists with
working `IUnknown` and timestamp; every input method logs
`MISSING-GAMEINPUT <method> from <module>+0x<rva>` once and returns `E_NOTIMPL` or
zero. Run 5 names the first method, which is the next implementable piece.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. Do not guess an input method order; the run is the
authority.

**Exact command.** Run in PowerShell. It **rebuilds the release runner first** (the run
4 false start used a stale binary), then takes `game.lock` with `CreateNew`, runs the
release runner directly, and releases the lock in `finally`, even on failure.

```powershell
$lock = 'C:\Users\Nix\Desktop\VIctory-research\public-v082\tools\game.lock'
$cache = 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-5'
$runner = 'C:\Users\Nix\Desktop\VIctory-research\repos\riptide-native\target\release\examples\run.exe'
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo build --release -p riptide-loader --example run
if ($LASTEXITCODE -ne 0) { Write-Output 'BUILD FAILED'; exit 6 }
try { $lockStream = [IO.File]::Open($lock, 'CreateNew', 'Write', 'None') }
catch { Write-Output "LOCK HELD: $lock"; exit 5 }
try {
    if (Test-Path $cache) { Remove-Item -Recurse -Force $cache }
    New-Item -ItemType Directory -Force $cache | Out-Null
    $p = Start-Process -FilePath $runner -ArgumentList @(
        '--exe', 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe',
        '--cache', $cache
    ) -NoNewWindow -PassThru `
      -RedirectStandardOutput "$cache\stdout.log" -RedirectStandardError "$cache\stderr.log"
    if (-not $p.WaitForExit(120000)) { $p.Kill(); Write-Output 'TIMEOUT 120 s' }
    Write-Output '--- MISSING-* in order ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'MISSING-CALL|MISSING-EXPORT|MISSING-QAPI|MISSING-GAMEINPUT' | ForEach-Object { $_.Line }
    Write-Output '--- ENTRY FAULT ---'
    Select-String -Path "$cache\stderr.log" -Pattern 'ENTRY FAULT' | ForEach-Object { $_.Line }
    Write-Output '--- loader-report.txt ---'
    Get-Content "$cache\loader-report.txt"
} finally {
    $lockStream.Dispose()
    Remove-Item $lock -Force -ErrorAction SilentlyContinue
}
```

**What it will teach.** The first `IGameInput` method the title calls and its caller.
Baseline: `22 HLE / 470 host / 72 title / 23 missing`, 23 traps, 35 loader tests. The
five `MISSING-QAPI` pairs from run 4 are recorded in first-seen order and are not the
immediate blocker.

**Run 5 attempt 1, 2026-12-02: blocked, not launched.** `tools/run-bounded.ps1`
rebuilt the runner (`sha256=1C735790555FE1755805A8CC1AD52DB193A0DE8DD1840F2309D2C9029D600BCC`)
and stopped at `LOCK HELD` before `Start-Process`. The lock file exists but no process
holds it (exclusive open succeeds; empty file created 06:02:13; no game/runner process).
It is under the 45-minute stale threshold, so it was not removed. Evidence:
`docs/evidence/2026-12-02/2026-12-02-loader-run5-blocked.md`.

**Canonical command (use this from now on).** It always rebuilds, hashes the runner,
refuses a hash change before the lock and again before launch, records the hash in
`loader-report.txt`, and releases the lock in `finally`.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-5'
```

## 2026-12-02 - Live N0 run 6 (first storage method)

**What.** Run the title once more now that `DStorageGetFactory` returns a real factory,
to name the first real storage method the title calls.

**Why.** Run 5 got past `GameInputCreate` (first input method `RegisterDeviceCallback`
was tolerated) but asserted at `+0x1d8e505` because `DStorageGetFactory` returned
`E_NOTIMPL` and a null factory (`2026-12-02-loader-live-5.md`). The factory now exists;
`SetStagingBufferSize` is real, and every file/queue/status method logs
`MISSING-DSTORAGE <method> from <module>+0x<rva>` once and fails. Run 6 names the first
one, which is the next implementable piece.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. Do not guess the storage method order; the run is the
authority.

**Exact command (canonical launcher).** It always rebuilds, hashes the runner, refuses a
mismatch before the lock and again before launch, records the hash in
`loader-report.txt`, and releases the lock in `finally`.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-6'
```

**What it will teach.** The first `MISSING-DSTORAGE` method and its caller, or a new
assert address if factory contents are checked beyond the IUnknown and staging size.
Baseline: `23 HLE / 470 host / 72 title / 22 missing`, 22 traps, 41 loader tests.

**Run 6 attempt 1, 2026-12-02: blocked, not launched.** `tools/run-bounded.ps1`
rebuilt and hashed the runner (`sha256=5A877AABF9C258AA910C1DECAB5FBEDE0BDEB810EA4957171C646507B306D210`)
and stopped at `LOCK HELD` before `Start-Process`. The lock is active:
`victory-rtcache.exe run <title> --console series-x --execute` (PID 1556, started
06:18:01, 305 s CPU), lock content `23016 m2c-fallback`. It is not stale and was not
removed. Evidence: `docs/evidence/2026-12-02/2026-12-02-loader-run6-blocked.md`.
Rerun the canonical command above when the lock clears.

## 2026-12-02 - Live N0 run 7 (breakpoint context at the graphics assert)

**What.** Run the title once more with the new breakpoint-context VEH, to name the caller
chain and register state at the `+0x2237178` assert.

**Why.** Run 6 passed the storage factory, named no `MISSING-DSTORAGE` method, and
asserted at title RVA `0x2237178` in a graphics/feature path
(`2026-12-02-loader-live-6.md`). The title's own exception handler hides this from the
unhandled-exception filter. The runner now installs a vectored handler that logs
`BREAKPOINT rip=… <module>+0x…`, `rsi`, and twelve caller frames before passing the
exception on unchanged. Run 7 turns "some graphics path" into a named caller chain.

**Cost.** One title process, bounded to 120 s, one cache outside the repo, no frame
measurement. The lock is held while it runs.

**If refused.** Do not launch. Continue offline by decoding the function at `0x22370c0`
and the `[rsi+0xc]` field; do not guess a renderer surface.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-7'
```

**What it will teach.** The breakpoint RIP, the `rsi` value, and the first title frames
leading to the assert. If the frames name a known subsystem (renderer, shader, storage),
that is the next piece; if not, the decoded frames decide the next offline step.
Baseline: `23 HLE / 470 host / 72 title / 22 missing`, 22 traps, 41 loader tests.

## 2026-12-02 - Live N0 run 8 (fixed G: and T: mounts)

**What.** Run the title with the translator's fixed mounts: `G:` = the title/package
folder, `T:` = the cache temp folder, both mapped with `DefineDosDeviceW` and probed
before entry.

**Why.** Run 7 showed the `+0x2237178` assert is a virtual path/mount resolver asking
for `D:\LocalDumps`, not a QAPI registry (rejected and recorded in ADR 0010). The
translator's known-good configuration mounts `G:` (package) and `T:` (temp) before the
title starts. Run 8 tests whether those expected roots make the resolver stop asking for
the fallback, or move the assert.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the mount producer; do not create
`D:\LocalDumps` and do not write `+0xc`.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-8'
```

**What it will teach.** The `virtual drive mounted G:` / `T:` lines, whether
`D:\LocalDumps` is still requested, and the next assert address. A hard error at mount
time means a host drive occupies G: or T: and the file-HLE rewrite is the fallback.
Baseline: `23 HLE / 470 host / 72 title / 22 missing`, 22 traps, 44 loader tests.

## 2026-12-02 - Live N0 run 9 (full path at the assert)

**What.** Run the title with the expanded breakpoint path scan (stack, every register,
and the two key buffers; UTF-16 and ASCII), to recover the full path and the
`DStorage OpenFile` path.

**Why.** Run 8 mounted G:/T: successfully but the `+0x2237178` assert stayed, and the
old stack scan found no path. It also named `DStorage OpenFile` from `+0x28c8c21` and a
sixth QAPI pair. The expanded scan answers whether the path changed and what `OpenFile`
was asked to open. It is instrumentation only; the exception is still passed on.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the mount producer (`0x643d60` and
who registers roots) and the `OpenFile` caller at `+0x28c8c21`.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-9'
```

**What it will teach.** `BREAKPOINT path <origin>: <full path>` lines for the stack,
registers and key buffers; whether the path is still `D:\LocalDumps` or a G:/T: path;
and the path `OpenFile` receives. Baseline: `23 HLE / 470 host / 72 title / 22 missing`,
22 traps, 44 loader tests. No `D:\LocalDumps` creation, no `+0xc`.

## 2026-12-02 - Live N0 run 10 (path API logging; clean mounts)

**What.** Run the title with logging wrappers on the path-taking file APIs
(`CreateFileW`, `GetFileAttributesW`, `GetFileAttributesExW`, `FindFirstFileW`,
`CreateDirectoryW`, `DeleteFileW`, `MoveFileExW`), and verify G:/T: are removed after
the run.

**Why.** Run 9 recovered the failing keys: `appdata0.rpf` under `D:\LocalDumps`, while
the title folder has `appdata0.rpf` and G: maps there. The title imports only
`GetModuleFileNameA/W` from root getters; no HLE getter returns `D:\LocalDumps`, and the
configs do not contain it. The literal sits next to crash/telemetry strings in the
exe. The path API log will show whether the title ever passes
`D:\LocalDumps\appdata0.rpf` (and from where) or `G:\appdata0.rpf`.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the path table producer and the
QAPI/storage area mapping. Do not create `D:\LocalDumps`, do not write `+0xc`.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-10'
```

**What it will teach.** `TITLE-PATH <api> "<path>" from <module+RVA>` lines for the
first use of each path, whether any call names `D:\LocalDumps`, and whether the fixed
G:/T: mapping is gone after the process (`subst` empty). Baseline: `30 HLE / 463 host /
72 title / 22 missing`, 22 traps, 45 loader tests.

## 2026-12-02 - Live N0 run 11 (after a real DStorage OpenFile)

**What.** Run the title once more now that `DStorageGetFactory` slot 4 (`OpenFile`)
opens a real host file and returns a real file object.

**Why.** Run 10 showed `GetFileAttributesW("G:\\appdata0.rpf")` succeeding and
`OpenFile` failing (`2026-12-02-loader-live-10.md`). The root is correct; storage is the
blocker. `OpenFile` now owns the handle, has real `IUnknown`/`Release`, and names the
remaining file methods. Run 11 names the next storage surface (`File.GetFileInfo`,
`CreateQueue`, …) or moves the assert.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the DStorage file/queue interfaces
and BCPack decompression. Do not create `D:\LocalDumps`, write `+0xc`, or fake a queue,
read or completion.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-11'
```

**What it will teach.** Whether `OpenFile` succeeds far enough to reach
`File.GetFileInfo`/`CreateQueue`; the next `MISSING-DSTORAGE` method and its caller, or a
new assert. Baseline: `30 HLE / 463 host / 72 title / 22 missing`, 22 traps, 46 loader
tests. No `D:\LocalDumps` creation, no `+0xc`.

## 2026-12-02 - Live N0 run 12 (first device method)

**What.** Run the title once more now that `D3D12XboxCreateDevice` returns the ADR 0012
boot device.

**Why.** Run 11 opened `G:\appdata0.rpf` and the rest of the RPF set through the real
`OpenFile`, then named `D3D12XboxCreateDevice` from `+0x24785bc` and asserted at the new
`+0x19f4f58` (`2026-12-02-loader-live-11.md`). The boot device has a 160-slot table,
real IUnknown, `NodeCount` 1 and named failures for the known device methods. Run 12
names the first one the title actually uses.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the device interface list and the
N3 renderer entry. Do not create `D:\LocalDumps`, write `+0xc`, or fake a queue/resource/
renderer.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-12'
```

**What it will teach.** The first `MISSING-D3D12` device method and its caller, or a new
assert. A `CreateCommandQueue`/`CreateCommandAllocator`/`CheckFeatureSupport` result
moves work into N3; no renderer is claimed here. Baseline: `31 HLE / 463 host / 72 title
/ 21 missing`, 21 traps, 48 loader tests.

## 2026-12-02 - Live N3 run 13 (real host device and one queue)

**What.** Run the title with `RIPTIDE_D3D12_REAL=1` (launcher `-RealDevice`) so
`D3D12XboxCreateDevice` creates a real host `ID3D12Device`, `GetCustomHeapProperties`
answers with real defaults, and `CreateCommandQueue` returns a queue backed by a real
host `ID3D12CommandQueue`.

**Why.** Run 12 named `Device.GetCustomHeapProperties` (slot 26) then
`Device.CreateCommandQueue` (slot 8), both `E_NOTIMPL`
(`2026-12-02-loader-live-12.md`). The N3 entry (`docs/plans/N3-entry.md`) makes those the
first real requirements. The instrument remains the default and every method not yet
real still fails by name, so the run cannot pass a wrapper off as a renderer. Run 13 is
the first run that can name the first **real** resource need: a descriptor heap, an
allocator or a swapchain, whichever the title calls first.

**Cost.** One title process, bounded to 120 s, one cache outside the repo. The lock is
held while it runs.

**If refused.** Do not launch. Continue offline with the N3 entry requirement list; do
not create a resource, heap or swapchain before the title names it.

**Exact command (canonical launcher).**

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe 'C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe' `
  -Cache 'C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-13' `
  -RealDevice
```

**What it will teach.** Whether the host device and queue are accepted, the logged
`D3D12-DEVICE`/`D3D12-HEAP`/`D3D12-QUEUE` lines, and the next `MISSING-D3D12` method —
the first real resource need. Baseline: `31 HLE / 463 host / 72 title / 21 missing`,
21 traps, 52 loader tests.

## 2026-12-02 - Write-heavy backing for the 174 MB span (decided)

**Question.** What backs run 19's 174 MiB write-heavy buffer (the translator's
constants/skinning span) after ADR 0015 refused title-memory placement?

**Options.**

1. GPU-local resource with a watched, counted sync: real DEFAULT resource; page-watch
   uploads dirty pages; copy-back only when a CPU read is observed. Cost: a page-watch
   subsystem; CPU writes still cross PCIe.
2. In-place zero-copy: exact, smallest, but this exact span measured 18.9 -> 7.6 fps
   (GPU reads host memory over PCIe).
3. Unconditional per-frame sync: GPU-local plus upload/copy-back over the declared
   range. Correct, known cost, no guard subsystem.
4. Hold the resource; implement `ExecuteCommandLists`/descriptors first.

**Recommendation.** Option 1.

**Cost.** One bounded title run for slice 1 (creation plus page-watch telemetry); no
frame claim. Upload and readback land with `ExecuteCommandLists`.

**If no answer.** Take option 1, labelled `DECISION-DEFAULT`.

**Decision (maintainer, 2026-12-02).** Option 1. Slice 1 is creation plus telemetry:
log per interval/frame the CPU read and write pages separately from GPU writes, and
show the upload/copy-back counters (zero until execution). ADR 0016.
## 2026-12-02 - First descriptor heap: 1,245,184 shader-visible descriptors (open)

**Question.** The title asks for a shader-visible CBV/SRV/UAV heap of 1,245,184
descriptors; the host caps a shader-visible heap at 1,000,000 and returns `E_INVALIDARG`
(`0x80070057`). What does the heap become?

**Options.**

1. **Cap at 1,000,000 (probe).** Create the host heap at the host limit, keep the console
   count on the object, log `DESC-HEAP-CAP`, and let indices past the cap read the null
   tail. Cheap and reversible; only safe if the title does not write past 1M. A tail write
   would be an AV or corruption.
2. **Virtual heap.** Give the title a CPU shadow of the full count and feed a 1,000,000
   slot shader-visible host heap, copying only the descriptors a bind names. Correct for a
   title that uses the tail; this is the translator's model (`descriptor.rs:2053-2103`,
   `descriptor/host.rs:2162-2378`) and reintroduces descriptor copies.
3. **Split heaps + handle remap.** Two host heaps, with `SetDescriptorHeaps` and root-table
   handles remapped per index. Bigger than 2 and still a copy on bind.
4. **Leave it failing.** No frame path until the descriptor model is redesigned.

**Recommendation.** Option 1 for the next bounded run. If the tail is written (AV or a
corrupt descriptor names the index), switch to option 2.

**Cost.** One bounded run (120 s, lock held) for 1. The virtual heap is a larger slice.

**If no answer.** Option 1, labelled `DECISION-DEFAULT` and `DESC-HEAP-CAP`.
## 2026-12-02 - Descriptor heap virtual backing (resolved by run 34; ADR 0017 accepted)

**Question.** The console's first CBV/SRV/UAV heap is 1,245,184 descriptors
(39,845,888 logical bytes). The title requires its CPU handle to be its 32-bit placement
address, but the host range was `MEM_RESERVE`; the first descriptor write faulted.
`VirtualAlloc2(MEM_COMMIT)` and `MapViewOfFile3(MEM_REPLACE_PLACEHOLDER)` failed at the
logical size because the logical size is not the reservation.

**Resolution.** Run 34 measured the title's own allocation for the CPU shadow:
**10,485,760 bytes** (`Reservation { size: 10485760 }`), not 39,845,888. The first 10 MiB
is contiguous and owned by the placement; the next region belongs to another allocation
and the 174 MiB resource starts at `placement + 11 MiB`. The title writes all 2,560 pages
/ 327,680 slots and stops, max index **327,679**, free-list samples, no tail write, no
boundary AV. The 1 MiB/2 MiB placeholder probe is superseded and was not run.

**Decision.** Identity slots + copy-on-bind. The title's CPU handle stays the placement;
the 1,000,000-slot host heap stays the shader-visible side; a bind copies only the named
32-byte ranges from the shadow to the host heap at the same index. No virtual tail heap.

**Cost.** 10,485,760 bytes of shadow plus 32,000,000 bytes of host heap per large view
heap. The bind copy must be counted per frame (descriptors, bytes, microseconds); it is
not called a win until measured. The title still stops in initialisation before any bind,
so the copy path is implemented and unit-tested first.

**Evidence.** `docs/evidence/2026-12-02/2026-12-02-loader-live-34.md`; ADR 0017.

## 2026-12-02 - Bounded run: CreateCommandSignature (slot 41)

**Question.** Approve one real-device run to check that the host creates all five
command signatures and to identify the next failure?

**Options and cost.**

1. Run once with `tools/run-bounded.ps1 -RealDevice` (`RIPTIDE_D3D12_REAL=1`).
   Cost: one Windows title process, up to 120 seconds, with the game lock held.
   Use a new cache directory outside the repository.
2. Do not run. No title process starts, but host creation and the next failure
   remain unverified.

**Recommendation.** Option 1, after approval and only when the game lock is free.

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools\run-bounded.ps1 `
  -Exe $TitleExe -Cache $NewExternalCache -TimeoutSeconds 120 -RealDevice
```

**If no answer.** Do not launch. Keep the runtime result open.

**Status.** Recommendation only; approval pending the coordinator. Ordering: the port
currently stops at `+0x247af2d` (reached from `0x247942b`), before the slot 41 calls, and
the translator run does not execute that assert. Until the port gets past it, this run
cannot show a `D3D12-COMMAND-SIGNATURE` line.

**Acceptance.** Capture five `D3D12-COMMAND-SIGNATURE slot=41` lines with
`0x00000000 S_OK`. In call order, require these
`(stride, console_type, host_type)` tuples:
`(16, 0x0, 0x0)`, `(20, 0x1, 0x1)`, `(12, 0x69, 0x2)`,
`(12, 0x2, 0x2)`, `(12, 0xa, 0xa)`. Check that initialization passes the assert
at `+0x19f4f58`, or name the new first failure from the actual result and caller
module and RVA. A refused signature is a failure, not a successful run.

**ABI evidence.** The reference translator's `signature.rs:22-29` gives the
console layout. Its `list.rs:2143-2149,2168-2180` maps single-pass dispatch
(`0x69`) to `DISPATCH` (`0x2`) without a payload change. The PC `d3d12.h` enum
keeps `DRAW=0`, `DRAW_INDEXED=1`, `DISPATCH=2`, and `DISPATCH_MESH=10`.
