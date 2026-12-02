# Local DXIL validator: writer controls (#150, claim #151)

Use DXC `v1.10.2611` for Windows x64. `dxv.exe` does not have a version
option. The wrappers print the pinned release after they check the archive.
This is a bitcode validation check, not a D3D12 pipeline test. It does not
require a GPU.

Use a cache outside the checkout. Set `RIPTIDE_DXC_DIR` to change the cache
path. The default is `${XDG_CACHE_HOME:-$HOME/.cache}/riptide/dxc` on Linux
and `%LOCALAPPDATA%\riptide\dxc` on Windows. The wrappers verify the zip
before extraction on each run. They use a temporary copy of the input
because the validator can write a signed container.

## Linux: build the control and fetch the validator

Run from the repository root. Install Bash, Wine (with `winepath`), `unzip`,
and the GNU coreutils. `curl` is required only for `--fetch`. The commands
below use an existing Wine prefix; set `WINEPREFIX` to your own prefix or
leave it unset to use Wine's default.

The full setup and first run on Linux with Wine 11.23:

```sh
export TMPDIR=/arboretum CARGO_TARGET_DIR=/arboretum/riptide-dxv-target
scratch=/arboretum/riptide-dxv-checks
mkdir -p "$scratch"
export WINEPREFIX=/arboretum/riptide-gpu-assess.eJOa1o/wine-device
cargo run --locked --quiet -p riptide-dxil-writer --example validate_control -- "$scratch/control input.bc"
RIPTIDE_DXC_DIR="$scratch/fetch-cache" tools/dxil-validate.sh --fetch "$scratch/control input.bc"
printf '\nexit=%s\n' "$?"
```

```text
DXIL validator: DXC v1.10.2611 (Windows x64)
Validation succeeded.
exit=0
```

Without `--fetch`, a missing archive is an error. To use a local copy,
place `dxc_2026_11_26.zip` in the cache. Both wrappers use this [release
archive](https://github.com/microsoft/DirectXShaderCompiler/releases/download/v1.10.2611/dxc_2026_11_26.zip)
and SHA-256:

```text
c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113
```

## Linux: valid, truncated, and archive mismatch

The cached copy for these runs came from the prior probe.

```sh
export RIPTIDE_DXC_DIR="$scratch/cache"
mkdir -p "$RIPTIDE_DXC_DIR" "$scratch/corrupt-cache"
cp /arboretum/riptide-gpu-assess.eJOa1o/dxc/dxc_2026_11_26.zip "$RIPTIDE_DXC_DIR/"
head -c 20 "$scratch/control input.bc" > "$scratch/truncated.bc"
cp "$RIPTIDE_DXC_DIR/dxc_2026_11_26.zip" "$scratch/corrupt-cache/"
printf '\0' >> "$scratch/corrupt-cache/dxc_2026_11_26.zip"
```

```sh
tools/dxil-validate.sh "$scratch/control input.bc"
printf '\nexit=%s\n' "$?"
```

```text
DXIL validator: DXC v1.10.2611 (Windows x64)
Validation succeeded.
exit=0
```

```sh
tools/dxil-validate.sh "$scratch/truncated.bc"
printf 'exit=%s\n' "$?"
```

```text
DXIL validator: DXC v1.10.2611 (Windows x64)
error: Invalid record
Validation failed - error code 0x80004005.
exit=1
```

```sh
RIPTIDE_DXC_DIR="$scratch/corrupt-cache" tools/dxil-validate.sh --fetch "$scratch/control input.bc"
printf 'exit=%s\n' "$?"
```

```text
dxil-validate: DXC archive SHA-256 mismatch: dxc_2026_11_26.zip
exit=2
```

The mismatch fails before extraction or Wine. `--fetch` does not replace
a mismatched archive. Remove the bad copy before downloading it again.
`bash tools/dxil-validate.tests.sh` also checks the no-download and
hash-mismatch paths with stubs that report any call to `curl`, `unzip`,
`winepath`, or `wine`.

## Windows recipe and PowerShell checks

Run from the repository root on Windows x64. Use `--fetch` for the first
run if the cache does not contain the zip.

```powershell
cargo run --locked --quiet -p riptide-dxil-writer --example validate_control -- "$env:TEMP\control input.bc"
powershell -NoProfile -File tools/dxil-validate.ps1 --fetch "$env:TEMP\control input.bc"
$LASTEXITCODE
```

Native Windows execution was not tested. PowerShell 7.7.0 on Linux ran the
argument and hash checks:

```sh
/arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.ps1
printf 'exit=%s\n' "$?"
/arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.ps1 "$scratch/not here.bc"
printf 'exit=%s\n' "$?"
RIPTIDE_DXC_DIR="$scratch/corrupt-cache" /arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.ps1 --fetch "$scratch/control input.bc"
printf 'exit=%s\n' "$?"
/arboretum/pwsh/pwsh -NoProfile -File tools/dxil-validate.ps1 "$scratch/control input.bc"
printf 'exit=%s\n' "$?"
```

```text
dxil-validate: Usage: dxil-validate.ps1 [--fetch] <blob>
exit=2
dxil-validate: Blob not found: /arboretum/riptide-dxv-checks/not here.bc
exit=2
dxil-validate: DXC archive SHA-256 mismatch: dxc_2026_11_26.zip
exit=2
dxil-validate: Native Windows required; on Linux use dxil-validate.sh
exit=2
```

`cargo test -p riptide-dxil-writer` also checks the control's bitcode with
the Rust reader. That test does not use the DXC archive or Wine.
