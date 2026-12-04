# Exercise the prerequisite gates without networking or DXC.
$ErrorActionPreference = 'Stop'

$validator = Join-Path $PSScriptRoot 'dxil-validate.ps1'
$temp = Join-Path ([IO.Path]::GetTempPath()) ('dxil-validate-selftest-' + [guid]::NewGuid().ToString('N'))
$previousCache = $env:RIPTIDE_DXC_DIR
$downloadMarker = Join-Path $temp 'unexpected-download'

# Shadow the download cmdlet in the called script and record any call.
function Invoke-WebRequest {
    [IO.File]::WriteAllText($downloadMarker, 'Invoke-WebRequest')
    throw 'Unexpected DXC download attempt'
}

function Assert-GateError([string]$Expected, [string[]]$ValidatorArgs) {
    $previousError = [Console]::Error
    $stderr = [IO.StringWriter]::new()
    try {
        [Console]::SetError($stderr)
        & $validator @ValidatorArgs
        $code = $LASTEXITCODE
    } finally {
        [Console]::SetError($previousError)
        $output = $stderr.ToString().TrimEnd()
        $stderr.Dispose()
    }
    if (Test-Path -LiteralPath $downloadMarker) {
        throw 'Unexpected DXC download attempt'
    }
    if ($code -ne 2 -or $output -cne "dxil-validate: $Expected") {
        throw "Expected exit 2 and '$Expected', got exit $code with stderr: $output"
    }
}

try {
    $env:RIPTIDE_DXC_DIR = Join-Path $temp 'cache'
    [void][IO.Directory]::CreateDirectory($env:RIPTIDE_DXC_DIR)
    $blob = Join-Path $temp 'control input.bc'
    $archiveName = 'dxc_2026_11_26.zip'
    $archive = Join-Path $env:RIPTIDE_DXC_DIR $archiveName

    Assert-GateError "Blob not found: $blob" @('--fetch', $blob)
    [IO.File]::WriteAllText($blob, 'placeholder input')
    Assert-GateError "DXC archive not found: $archive (use --fetch to download it)" @($blob)
    [IO.File]::WriteAllText($archive, 'not a DXC archive')
    Assert-GateError "DXC archive SHA-256 mismatch: $archiveName" @('--fetch', $blob)
} finally {
    $env:RIPTIDE_DXC_DIR = $previousCache
    if (Test-Path -LiteralPath $temp) {
        Remove-Item -LiteralPath $temp -Recurse -Force
    }
}

Write-Output 'DXIL validator prerequisite gates passed.'
# Do not pass the validator's expected exit 2 to CI.
exit 0
