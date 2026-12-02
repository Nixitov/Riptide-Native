# Run the pinned x64 Windows DXIL validator on a copy of the input.
$ErrorActionPreference = 'Stop'

$version = 'v1.10.2611'
$archive = 'dxc_2026_11_26.zip'
$expected = 'c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113'
$url = "https://github.com/microsoft/DirectXShaderCompiler/releases/download/$version/$archive"

function Confirm-Archive([string]$Path) {
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $expected) {
        throw "DXC archive SHA-256 mismatch: $archive"
    }
}

$stage = $null
try {
    $fetch = $args.Count -gt 0 -and $args[0] -in '--fetch', '-Fetch'
    $index = [int]$fetch
    if ($args.Count -ne ($index + 1) -or $args[$index] -like '-*') {
        throw 'Usage: dxil-validate.ps1 [--fetch] <blob>'
    }
    $blob = $args[$index]
    if (-not (Test-Path -LiteralPath $blob -PathType Leaf)) {
        throw "Blob not found: $blob"
    }
    $blob = (Resolve-Path -LiteralPath $blob).ProviderPath

    $cache = $env:RIPTIDE_DXC_DIR
    if (-not $cache) {
        if (-not $env:LOCALAPPDATA) { throw 'Set RIPTIDE_DXC_DIR or LOCALAPPDATA' }
        $cache = Join-Path $env:LOCALAPPDATA 'riptide/dxc'
    }
    $cache = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($cache)
    $zip = Join-Path $cache $archive
    $cached = Test-Path -LiteralPath $zip -PathType Leaf
    if ($cached) {
        Confirm-Archive $zip
    } elseif (-not $fetch) {
        throw "DXC archive not found: $zip (use --fetch to download it)"
    }
    if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT) {
        throw 'Native Windows required; on Linux use dxil-validate.sh'
    }

    $stage = Join-Path $cache ('.validate.' + [Guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($stage)
    if (-not $cached) {
        $download = Join-Path $stage $archive
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $download
        Confirm-Archive $download
        Move-Item -LiteralPath $download -Destination $zip -Force
    }

    # Extract with the ZIP's literal backslashes.
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $package = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        foreach ($file in 'dxv.exe', 'dxil.dll', 'dxcompiler.dll') {
            $entry = $package.GetEntry("bin\x64\$file")
            if ($null -eq $entry) { throw "Cannot find $file in $archive" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, (Join-Path $stage $file))
        }
    } finally {
        $package.Dispose()
    }

    # The validator can sign DXIL containers. Keep the original input unchanged.
    $inputCopy = Join-Path $stage 'input.dxil'
    [IO.File]::Copy($blob, $inputCopy)
    Write-Output "DXIL validator: DXC $version (Windows x64)"
    # Keep native stderr out of the PowerShell error stream, including in 5.1.
    $validator = Start-Process -FilePath (Join-Path $stage 'dxv.exe') `
        -ArgumentList ('"{0}"' -f $inputCopy) -NoNewWindow -Wait -PassThru
    $code = $validator.ExitCode
} catch {
    [Console]::Error.WriteLine("dxil-validate: $($_.Exception.Message)")
    $code = 2
} finally {
    if ($stage) { Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue }
}
exit $code
