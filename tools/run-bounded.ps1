<#
.SYNOPSIS
  Build, hash and launch one bounded title instance.

.DESCRIPTION
  The canonical launcher. It always rebuilds the release runner, records the
  runner's SHA-256, refuses to take the lock if the file changed after the build,
  re-checks the hash immediately before launch, passes the hash into the report,
  and releases the lock in `finally` even on failure.

  A stale `run.exe` cannot masquerade as a result: the build is part of the launch,
  and the hash of the exact file launched is written beside the logs.

  A real-device run refuses to start unless `RIPTIDE_NATIVE_PACK` names an
  existing shader pack file, because a run without the pack makes zero draws;
  the value is forwarded to the runner. Both `RIPTIDE_NATIVE_PACK` and
  `RIPTIDE_SHADER_DUMP` must live outside the repository: a relative path is
  resolved against the repository root, refused when it lands in the tree, and
  forwarded to the runner as an absolute path.

.EXAMPLE
  powershell -File tools\run-bounded.ps1 `
    -Exe C:\Users\Nix\Desktop\gta6\GTA6.Xbox.v1.0.2.1\game_scarlett_master.exe `
    -Cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-5

.EXAMPLE
  powershell -File tools\run-bounded.ps1 `
    -Exe C:\path\to\game_scarlett_master.exe `
    -Cache C:\Users\Nix\AppData\Local\Temp\opencode\riptide-live-5 `
    -LockPath ..\..\public-v082\tools\game.lock -ValidateOnly
#>
param(
    [Parameter(Mandatory = $true)][string]$Exe,
    [Parameter(Mandatory = $true)][string]$Cache,
    [int]$TimeoutSeconds = 120,
    # Lock file. Default: <repo>\..\..\public-v082\tools\game.lock. A relative
    # path is resolved against the repository root.
    [string]$LockPath = '',
    # Validate the executable, cache path and lock path, and take and release
    # the lock, without building or launching anything.
    [switch]$ValidateOnly,
    # Run the real host device/queue path (`RIPTIDE_D3D12_REAL=1`). The boot
    # instrument stays the default so runs remain comparable. Requires
    # RIPTIDE_NATIVE_PACK to name an existing pack file; the value is forwarded
    # to the runner.
    [switch]$RealDevice,
    # Run the real boot path (`RIPTIDE_D3D12_REAL=1`, same arguments) on the
    # WARP adapter (`RIPTIDE_D3D12_WARP=1`). CPU-only, so a wrong descriptor
    # cannot hang the display driver. The runner refuses to continue unless the
    # created device is really on WARP (VendorId 0x1414).
    [switch]$Warp,
    # Minidumps: by default the newest one is kept for offline analysis and older
    # ones are removed (~21.8 MB each). -KeepDump keeps all; -DeleteDumps keeps none.
    [switch]$KeepDump,
    [switch]$DeleteDumps
)

$ErrorActionPreference = 'Stop'

# Resolve the final DOS path of an existing file or directory, with junctions,
# subst drives and symlinks resolved. This is a thin P/Invoke call, not a path
# library dependency: it only names the object the kernel already resolved.
if (-not ('RiptideRunBoundedPath' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

public static class RiptideRunBoundedPath
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafeFileHandle CreateFileW(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern uint GetFinalPathNameByHandleW(SafeFileHandle handle, StringBuilder buffer, uint chars, uint flags);

    public static string GetFinalPath(string path)
    {
        using (SafeFileHandle handle = CreateFileW(path, 0, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero))
        {
            if (handle.IsInvalid) { return null; }
            uint needed = GetFinalPathNameByHandleW(handle, null, 0, 0);
            if (needed == 0) { return null; }
            StringBuilder buffer = new StringBuilder((int)needed + 1);
            if (GetFinalPathNameByHandleW(handle, buffer, (uint)buffer.Capacity, 0) == 0) { return null; }
            string final = buffer.ToString();
            if (final.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
            {
                return @"\\" + final.Substring(8);
            }
            if (final.StartsWith(@"\\?\", StringComparison.OrdinalIgnoreCase))
            {
                return final.Substring(4);
            }
            return final;
        }
    }
}
'@
}

function Resolve-RunBoundedFinalPath {
    param([string]$Path)

    # Walk up to the nearest existing ancestor, resolve it, and append the rest.
    $candidate = $Path
    $suffix = @()
    while (-not [string]::IsNullOrEmpty($candidate)) {
        $final = [RiptideRunBoundedPath]::GetFinalPath($candidate)
        if (-not [string]::IsNullOrEmpty($final)) {
            if ($suffix.Count -eq 0) { return $final }
            return [IO.Path]::GetFullPath((Join-Path $final ($suffix -join '\')))
        }
        $parent = Split-Path -Parent $candidate
        if ([string]::IsNullOrEmpty($parent) -or $parent -eq $candidate) { break }
        $suffix = @((Split-Path -Leaf $candidate)) + $suffix
        $candidate = $parent
    }
    return $Path
}

function Resolve-RunBoundedPath {
    param([string]$Path, [string]$Base)

    if ([string]::IsNullOrWhiteSpace($Path)) { return $null }
    $candidate = $Path.Trim()
    # Normalize separators first so the prefix checks also catch //?/ forms.
    $candidate = $candidate.Replace('/', '\')
    # Extended-length paths are valid input, but GetFullPath keeps the `\\?\`
    # prefix verbatim, so strip it before the repository comparison.
    if ($candidate.StartsWith('\\?\UNC\', [StringComparison]::OrdinalIgnoreCase)) {
        $candidate = '\\' + $candidate.Substring(8)
    } elseif ($candidate.StartsWith('\\?\', [StringComparison]::OrdinalIgnoreCase)) {
        $candidate = $candidate.Substring(4)
    } elseif ($candidate.StartsWith('\\.\', [StringComparison]::OrdinalIgnoreCase)) {
        $candidate = $candidate.Substring(4)
    }
    # \\localhost\C$\... and \\<machine>\C$\... name a local drive, not a share.
    $candidate = Convert-RunBoundedLocalUncPath -Path $candidate
    if ([IO.Path]::IsPathRooted($candidate)) {
        $full = [IO.Path]::GetFullPath($candidate)
    } else {
        $full = [IO.Path]::GetFullPath((Join-Path $Base $candidate))
    }
    if ($full.Length -gt 3) {
        $full = $full.TrimEnd([char[]]@('\', '/'))
    }
    # A non-local UNC path cannot name the local checkout, and opening it here
    # could stall on an unreachable server. Leave it as the caller wrote it.
    if ($full.StartsWith('\\', [StringComparison]::Ordinal)) {
        return $full
    }
    # A mapped drive or symlink can resolve to a local admin share. Map the
    # resolved spelling too, not just the caller's input.
    return Convert-RunBoundedLocalUncPath -Path (Resolve-RunBoundedFinalPath -Path $full)
}

# Names and addresses that can spell \\<host>\C$\... for a local drive. The
# machine's own name, every local interface address, loopback and an IPv4
# loopback alias are local admin-share aliases, not remote shares.
$localUncHosts = @('localhost', '127.0.0.1', '::1', '[::1]')
foreach ($name in @([Environment]::MachineName, $env:COMPUTERNAME, [System.Net.Dns]::GetHostName())) {
    if (-not [string]::IsNullOrWhiteSpace($name)) { $localUncHosts += $name }
}
try {
    $ipProperties = [System.Net.NetworkInformation.IPGlobalProperties]::GetIPGlobalProperties()
    $localUncHosts += $ipProperties.HostName
    if (-not [string]::IsNullOrWhiteSpace($ipProperties.DomainName)) {
        $localUncHosts += ($ipProperties.HostName + '.' + $ipProperties.DomainName)
    }
    foreach ($nic in [System.Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces()) {
        foreach ($address in $nic.GetIPProperties().UnicastAddresses) {
            $ip = $address.Address.IPAddressToString
            $localUncHosts += $ip
            if ($ip.Contains(':')) { $localUncHosts += ('[' + $ip + ']') }
        }
    }
} catch { }
$localUncHosts = @($localUncHosts | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Select-Object -Unique)
$localUncHostPattern = ($localUncHosts | ForEach-Object { [regex]::Escape($_) }) -join '|'
$localUncHostPattern += '|127\.\d{1,3}\.\d{1,3}\.\d{1,3}'

function Convert-RunBoundedLocalUncPath {
    param([string]$Path)

    if ($Path -match ('^\\\\(?:' + $localUncHostPattern + ')\\([A-Za-z])\$(?=\\|$)')) {
        $rest = $Path.Substring($Matches[0].Length)
        if ([string]::IsNullOrEmpty($rest)) { $rest = '\' }
        return $Matches[1].ToUpperInvariant() + ':' + $rest
    }
    return $Path
}

$repo = Split-Path -Parent $PSScriptRoot
$repoFull = Resolve-RunBoundedPath -Path $repo -Base $repo
# Compare against the repository with a trailing separator so a sibling path
# that shares the prefix is not refused.
$repoPrefix = $repoFull.TrimEnd([char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar)) + [IO.Path]::DirectorySeparatorChar
$runner = Join-Path $repo 'target\release\examples\run.exe'
# The measurement lock lives outside the checkout. Keep the documented
# public-v082 location while making it repo-relative and overridable.
if ([string]::IsNullOrWhiteSpace($LockPath)) {
    $lockPath = [IO.Path]::GetFullPath((Join-Path $repoFull '..\..\public-v082\tools\game.lock'))
} elseif ([IO.Path]::IsPathRooted($LockPath)) {
    $lockPath = [IO.Path]::GetFullPath($LockPath)
} else {
    $lockPath = [IO.Path]::GetFullPath((Join-Path $repoFull $LockPath))
}
$cacheFull = Resolve-RunBoundedPath -Path $Cache -Base $repoFull
# The guard and the launch must use the same base for a relative path. Resolve
# both variables once here, forward the absolute values to the runner, and put
# the caller's values back in `finally`.
$dumpWas = $env:RIPTIDE_SHADER_DUMP
$packWas = $env:RIPTIDE_NATIVE_PACK
$shaderDump = $null
$nativePack = $null

if ($cacheFull.Equals($repoFull, [StringComparison]::OrdinalIgnoreCase) -or
    $cacheFull.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    Write-Output 'CACHE INSIDE REPO: refusing to write derived data there'
    exit 8
}

# Refuse a dump path inside the checkout before the lock so a later
# `git add -A` cannot capture the dump.
if (-not [string]::IsNullOrWhiteSpace($env:RIPTIDE_SHADER_DUMP)) {
    $dumpFull = Resolve-RunBoundedPath -Path $env:RIPTIDE_SHADER_DUMP -Base $repoFull
    if ($dumpFull.Equals($repoFull, [StringComparison]::OrdinalIgnoreCase) -or
        $dumpFull.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        Write-Output "RIPTIDE_SHADER_DUMP INSIDE REPO: choose a path outside $repoFull; dumped containers are game-derived"
        exit 8
    }
    $shaderDump = $dumpFull
}

# The pack is built from the title's shaders. Refuse a path inside the checkout
# before the lock so a later `git add -A` cannot capture game-derived bytes.
# A missing pack keeps its exit-9 behavior below.
if (-not [string]::IsNullOrWhiteSpace($env:RIPTIDE_NATIVE_PACK)) {
    $packFull = Resolve-RunBoundedPath -Path $env:RIPTIDE_NATIVE_PACK -Base $repoFull
    if ($packFull.Equals($repoFull, [StringComparison]::OrdinalIgnoreCase) -or
        $packFull.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        Write-Output "RIPTIDE_NATIVE_PACK INSIDE REPO: choose a path outside $repoFull; packs are game-derived"
        exit 8
    }
    $nativePack = $packFull
}

# The caller supplies the shader pack. A real-device run without it, or with a
# path that does not exist, starts the title with no pack, creates zero graphics
# PSOs and makes zero draws while the presents and dispatches still look healthy.
# Refuse before the lock; never invent a default path.
if ($RealDevice -and [string]::IsNullOrWhiteSpace($env:RIPTIDE_NATIVE_PACK)) {
    Write-Output 'RIPTIDE_NATIVE_PACK MISSING: -RealDevice requires RIPTIDE_NATIVE_PACK; a run without it starts the title with no shader pack and makes zero draws'
    exit 9
}
if ($Warp -and [string]::IsNullOrWhiteSpace($env:RIPTIDE_NATIVE_PACK)) {
    Write-Output 'RIPTIDE_NATIVE_PACK MISSING: -Warp uses the real boot path and requires RIPTIDE_NATIVE_PACK'
    exit 9
}
if (($RealDevice -or $Warp) -and -not (Test-Path -LiteralPath $nativePack -PathType Leaf)) {
    Write-Output "RIPTIDE_NATIVE_PACK not found: $($env:RIPTIDE_NATIVE_PACK)"
    exit 9
}

function New-RunBoundedLock {
    param([string]$Path)

    $directory = Split-Path -Parent $Path
    if (-not (Test-Path -LiteralPath $directory -PathType Container)) {
        Write-Output "LOCK DIR MISSING: $directory"
        exit 5
    }
    # `OpenOrCreate` with `FileShare.None` is the lock: a live holder excludes
    # everyone, while a file left behind by a crash or a machine freeze does not
    # block every later run (it cost one run to a stale lock after a freeze).
    try {
        return [IO.File]::Open($Path, 'OpenOrCreate', 'ReadWrite', 'None')
    } catch [System.IO.DirectoryNotFoundException] {
        # The directory can disappear between the check and the open.
        Write-Output "LOCK DIR MISSING: $directory"
        exit 5
    } catch [System.IO.IOException] {
        Write-Output "LOCK HELD: $Path"
        exit 5
    } catch {
        Write-Output "LOCK ERROR: $($_.Exception.Message)"
        exit 5
    }
}

function Test-RunBoundedCachePath {
    param([string]$Path)

    $parent = Split-Path -Parent $Path
    if (-not $parent) {
        Write-Output "CACHE PARENT NOT A DIRECTORY: $Path"
        exit 2
    }
    while ($parent -and -not (Test-Path -LiteralPath $parent)) {
        $parent = Split-Path -Parent $parent
    }
    if (-not $parent -or -not (Test-Path -LiteralPath $parent -PathType Container)) {
        Write-Output "CACHE PARENT NOT A DIRECTORY: $parent"
        exit 2
    }
}

if ($ValidateOnly) {
    if (-not (Test-Path -LiteralPath $Exe -PathType Leaf)) {
        Write-Output "EXE MISSING: $Exe"
        exit 2
    }
    Test-RunBoundedCachePath -Path $cacheFull
    $validateLock = $null
    try {
        $validateLock = New-RunBoundedLock -Path $lockPath
    } finally {
        if ($null -ne $validateLock) {
            try {
                $validateLock.Dispose()
            } finally {
                Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
            }
        }
    }
    $packShown = 'unset'
    if (-not [string]::IsNullOrEmpty($nativePack)) { $packShown = $nativePack }
    $dumpShown = 'unset'
    if (-not [string]::IsNullOrEmpty($shaderDump)) { $dumpShown = $shaderDump }
    Write-Output "VALIDATE OK: exe=$Exe cache=$cacheFull lock=$lockPath pack=$packShown dump=$dumpShown"
    exit 0
}

$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
Push-Location $repo
try {
    # Cargo writes progress to stderr. Treating native stderr as terminating would
    # abort the launcher before the exit-code check, so relax it for the build.
    $ErrorActionPreference = 'Continue'
    cargo build --release -p riptide-loader --example run
    $buildExit = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($buildExit -ne 0) {
        Write-Output 'BUILD FAILED'
        exit 6
    }
} finally {
    Pop-Location
}

if (-not (Test-Path -LiteralPath $runner)) {
    Write-Output 'RUNNER MISSING AFTER BUILD'
    exit 6
}

$built = (Get-FileHash -LiteralPath $runner -Algorithm SHA256).Hash
$beforeLock = (Get-FileHash -LiteralPath $runner -Algorithm SHA256).Hash
if ($beforeLock -ne $built) {
    Write-Output 'HASH MISMATCH BEFORE LOCK: refusing to launch'
    exit 7
}
Write-Output "runner sha256=$built"

if (Test-Path -LiteralPath $cacheFull) {
    Remove-Item -Recurse -Force $cacheFull
}
New-Item -ItemType Directory -Force $cacheFull | Out-Null
Set-Content -LiteralPath (Join-Path $cacheFull 'runner-sha256.txt') -Value $built -Encoding ascii
# Preserve the exact runner and PDB with the dump: a later build overwrites them,
# and then the dump's frames cannot be symbolized.
$runnerPdb = Join-Path (Split-Path -Parent $runner) 'run.pdb'
Copy-Item -LiteralPath $runner -Destination (Join-Path $cacheFull 'runner.exe') -Force
if (Test-Path -LiteralPath $runnerPdb) {
    Copy-Item -LiteralPath $runnerPdb -Destination (Join-Path $cacheFull 'runner.pdb') -Force
    $pdbHash = (Get-FileHash -LiteralPath $runnerPdb -Algorithm SHA256).Hash
    Set-Content -LiteralPath (Join-Path $cacheFull 'runner-pdb-sha256.txt') -Value $pdbHash -Encoding ascii
}

$lockStream = New-RunBoundedLock -Path $lockPath

try {
    $atLaunch = (Get-FileHash -LiteralPath $runner -Algorithm SHA256).Hash
    if ($atLaunch -ne $built) {
        throw 'HASH MISMATCH AT LAUNCH: refusing to start the stale runner'
    }

    $realWas = $env:RIPTIDE_D3D12_REAL
    if ($RealDevice -or $Warp) {
        $env:RIPTIDE_D3D12_REAL = '1'
    } else {
        Remove-Item Env:RIPTIDE_D3D12_REAL -ErrorAction SilentlyContinue
    }
    # WARP travels as a file, never an environment variable: the title's
    # environment block must stay byte-identical to a default run.
    $warpFlag = Join-Path $cacheFull 'warp.flag'
    if ($Warp) {
        Set-Content -LiteralPath $warpFlag -Value 'warp' -Encoding ascii
    } else {
        Remove-Item -LiteralPath $warpFlag -Force -ErrorAction SilentlyContinue
    }
    # The guard resolved both paths against the repository root. Forward the
    # absolute values so the runner cannot resolve a relative path against a
    # different cwd at launch.
    if ($null -ne $nativePack) { $env:RIPTIDE_NATIVE_PACK = $nativePack }
    if ($null -ne $shaderDump) { $env:RIPTIDE_SHADER_DUMP = $shaderDump }
    # Record the exact launch beside the logs. The title's load is
    # state-dependent, so two runs are only comparable when their switches
    # match: a missing RIPTIDE_*/VICTORY_* changes how far the title gets.
    $envLines = [System.Collections.Generic.List[string]]::new()
    $envLines.Add("exe=$Exe")
    $envLines.Add("cache=$cacheFull")
    $envLines.Add("runner=$runner")
    $envLines.Add("runner_sha256=$built")
    # Which source the runner was built from: a run is only evidence for the
    # commit it ran, and a reused worktree can hold an older build.
    $repoRoot = Split-Path -Parent $PSScriptRoot
    $commit = (git -C $repoRoot rev-parse HEAD 2>$null)
    $dirty = @(git -C $repoRoot status --porcelain 2>$null).Count
    $envLines.Add("commit=$commit")
    $envLines.Add("dirty=$dirty")
    $envLines.Add("real_device=$([bool]($RealDevice -or $Warp))")
    $envLines.Add("warp=$(if ($Warp) { 'True (flag file)' } else { 'False' })")
    $envLines.Add("arguments=--exe `"$Exe`" --cache `"$cacheFull`" --runner-hash $built")
    Get-ChildItem Env: |
        Where-Object { $_.Name -like 'RIPTIDE_*' -or $_.Name -like 'VICTORY_*' } |
        Sort-Object Name |
        ForEach-Object { $envLines.Add("$($_.Name)=$($_.Value)") }
    Set-Content -LiteralPath (Join-Path $cacheFull 'run-env.txt') -Value $envLines -Encoding utf8
    Write-Output "real-device=$([bool]$RealDevice)"

    $process = Start-Process -FilePath $runner -ArgumentList @(
        '--exe', $Exe,
        '--cache', $cacheFull,
        '--runner-hash', $built
    ) -NoNewWindow -PassThru `
        -RedirectStandardOutput (Join-Path $cacheFull 'stdout.log') `
        -RedirectStandardError (Join-Path $cacheFull 'stderr.log')

    # The GPU can be reset by the driver (nvlddmkm) while the title keeps
    # running; the in-process watcher should end it, but this is the outer
    # guard if that path misses. Poll the System log once a second for a new
    # nvlddmkm 153/13/14 event and kill the process tree on the first one.
    $started = Get-Date
    $deadline = $started.AddSeconds($TimeoutSeconds)
    $timedOut = $false
    $driverKill = $false
    while (-not $process.HasExited) {
        if ((Get-Date) -ge $deadline) {
            $timedOut = $true
            break
        }
        Start-Sleep -Milliseconds 1000
        if ($process.HasExited) { break }
        $gpuEvent = $null
        try {
            $gpuEvent = Get-WinEvent -FilterHashtable @{
                LogName      = 'System'
                ProviderName = 'nvlddmkm'
                StartTime    = $started
                Id           = @(153, 13, 14)
            } -MaxEvents 1 -ErrorAction Stop
        } catch {
            $gpuEvent = $null
        }
        if ($null -ne $gpuEvent) {
            Write-Output "RUNNER-KILL nvlddmkm id=$($gpuEvent.Id) pid=$($process.Id)"
            try { & taskkill.exe /PID $process.Id /T /F | Out-Null } catch { }
            $driverKill = $true
            break
        }
    }
    if (-not $process.HasExited) {
        try { & taskkill.exe /PID $process.Id /T /F | Out-Null } catch { }
    }
    Write-Output "timeout=$timedOut driver-kill=$driverKill"

    Write-Output '--- MISSING-* and BREAKPOINT in order ---'
    Select-String -Path (Join-Path $cacheFull 'stderr.log') `
        -Pattern 'MISSING-CALL|MISSING-EXPORT|MISSING-QAPI|MISSING-GAMEINPUT|MISSING-DSTORAGE|MISSING-D3D12|RESOURCE-|DESC-|D3D12-|EXCEPTION|BEHAVIOR|BREAKPOINT|TITLE-PATH|NET-REFUSE|DUMPS|CPP-THROW|DEBUG-STRING|ROOT-SIG' `
        -ErrorAction SilentlyContinue |
        ForEach-Object { $_.Line }

    Write-Output '--- ENTRY FAULT ---'
    Select-String -Path (Join-Path $cacheFull 'stderr.log') `
        -Pattern 'ENTRY FAULT' -ErrorAction SilentlyContinue |
        ForEach-Object { $_.Line }

    Write-Output '--- loader-report.txt ---'
    Get-Content -LiteralPath (Join-Path $cacheFull 'loader-report.txt') -ErrorAction SilentlyContinue
} finally {
    $lockStream.Dispose()
    Remove-Item -LiteralPath $lockPath -Force -ErrorAction SilentlyContinue
    if ($null -eq $realWas) {
        Remove-Item Env:RIPTIDE_D3D12_REAL -ErrorAction SilentlyContinue
    } else {
        $env:RIPTIDE_D3D12_REAL = $realWas
    }
    if ($null -eq $packWas) {
        Remove-Item Env:RIPTIDE_NATIVE_PACK -ErrorAction SilentlyContinue
    } else {
        $env:RIPTIDE_NATIVE_PACK = $packWas
    }
    if ($null -eq $dumpWas) {
        Remove-Item Env:RIPTIDE_SHADER_DUMP -ErrorAction SilentlyContinue
    } else {
        $env:RIPTIDE_SHADER_DUMP = $dumpWas
    }
    # The title can call ExitProcess, so the runner's drop guard may not run. Remove
    # the fixed DOS devices the loader owns. Flags 3 = REMOVE_DEFINITION | RAW_TARGET_PATH.
    try {
        Add-Type -TypeDefinition 'using System;using System.Runtime.InteropServices;public class RiptideDosDevice{[DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]public static extern bool DefineDosDevice(uint flags,string name,string target);}' -ErrorAction SilentlyContinue
        foreach ($drive in @('G:', 'T:')) {
            [RiptideDosDevice]::DefineDosDevice(3, $drive, $null) | Out-Null
        }
    } catch {
        Write-Output "mount cleanup failed: $($_.Exception.Message)"
    }
    # The crash handler writes a ~21.8 MB minidump per fatal throw into the T:
    # cache. The newest one is kept by default, so a crash can be analysed
    # afterwards; older dumps are removed. -KeepDump keeps all of them and
    # -DeleteDumps removes all of them (the old behaviour).
    $tempDir = Join-Path $cacheFull 'temp'
    $dumps = @(Get-ChildItem -LiteralPath $tempDir -Filter *.dmp -File -ErrorAction SilentlyContinue)
    $crashLogs = @(Get-ChildItem -LiteralPath $tempDir -Filter *.crash.log -File -ErrorAction SilentlyContinue)
    $dumpBytes = 0
    if ($dumps.Count -gt 0) {
        $dumpBytes = [int64]($dumps | Measure-Object Length -Sum).Sum
    }
    if ($KeepDump) {
        Write-Output "DUMPS kept=$($dumps.Count) bytes=$dumpBytes dir=$tempDir"
    } elseif (-not $DeleteDumps) {
        $newest = $dumps | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        $older = @($dumps | Where-Object { $_.FullName -ne $newest.FullName })
        foreach ($file in $older) {
            Remove-Item -LiteralPath $file.FullName -Force -ErrorAction SilentlyContinue
        }
        Write-Output "DUMPS kept_newest=$(if ($newest) { $newest.Name } else { 'none' }) removed_older=$($older.Count) bytes=$dumpBytes crash_logs=$($crashLogs.Count) dir=$tempDir"
    } else {
        foreach ($file in @($dumps) + @($crashLogs)) {
            Remove-Item -LiteralPath $file.FullName -Force -ErrorAction SilentlyContinue
        }
        Write-Output "DUMPS removed=$($dumps.Count) bytes=$dumpBytes crash_logs=$($crashLogs.Count) dir=$tempDir"
    }
}
