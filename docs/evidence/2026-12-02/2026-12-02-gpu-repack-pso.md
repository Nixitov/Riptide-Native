# Real-device compute PSO from a repacked DXIL container (#228, claim #229)

The ignored test uses one D3D12 device and one empty root signature for
all three inputs to `CreateComputePipelineState`. The original input is the
DXC `cs_6_0` fixture. Both repacks replace its DXIL program with the synthetic
writer control (`main`, threads `1,1,1`, no resources). Only the rebuilt
repack replaces `PSV0`: `dx.valver = {1, 0}` selects V0 (24 bytes of runtime
info) instead of the fixture's V4 (60 bytes).

## Results

Adapter reported by the test: NVIDIA GeForce RTX 5070 Ti (`10de:2c05`).
Host driver: NVIDIA `620.73.04`. The test ran on Linux with Wine `11.23`,
GE-Proton `11-15` vkd3d-proton for D3D12, DXVK for DXGI, and Xvfb. The root
signature returned HRESULT `0x00000000`.

```text
repack with rebuilt PSV0 (1892 bytes): HRESULT 0x00000000
test gpu_compute_pso_from_repacked_container ... ok
```

| Container | Size (bytes) | CreateComputePipelineState | Pinned dxv |
| --- | ---: | --- | --- |
| Unmodified DXC `cs_6_0` | 2060 | `0x00000000` (`S_OK`) | Validation succeeded (exit 0) |
| Repacked with stale `PSV0` | 1944 | `0x00000000` (`S_OK`) | Validation failed (exit 1) |
| Repacked with rebuilt `PSV0` | 1892 | `0x00000000` (`S_OK`) | Validation succeeded (exit 0) |

vkd3d-proton accepted the stale `PSV0` too. A successful PSO on this host
does not check `PSV0` strictly. Pinned `dxv` is the stricter check here: it
rejected the stale container with `PSVRuntimeInfoSize` 60 in the part versus
24 in the DXIL module. The test logs the stale result without asserting it.
The native Windows D3D12 runtime may reject an input that vkd3d-proton
accepts. This run did not use the Windows debug layer and says nothing
about the real shader in #77.

## Commands

From the repository root:

```sh
export TMPDIR=/arboretum/riptide-grepack-run
export CARGO_TARGET_DIR=/arboretum/riptide-grepack-target
export WINEPREFIX="$TMPDIR/wineprefix" WINEDEBUG=-all
mkdir -p "$TMPDIR"/{bin,blobs}
GE=/home/quaternion/.local/share/Steam/compatibilitytools.d/GE-Proton11-15-x86_64/files/lib/wine
ln -s "$GE/vkd3d-proton/x86_64-windows/d3d12.dll" "$TMPDIR/bin/d3d12.dll"
ln -s "$GE/vkd3d-proton/x86_64-windows/d3d12core.dll" "$TMPDIR/bin/d3d12core.dll"
ln -s "$GE/dxvk/x86_64-windows/dxgi.dll" "$TMPDIR/bin/dxgi.dll"
WINEDLLOVERRIDES='mscoree,mshtml=' xvfb-run -a wineboot -u
queue=/home/quaternion/.local/bin/resource-queue
nick='next-issue-selection|task76'
"$queue" run --resource build --holder gpu-repack-pso-build --nick "$nick" \
    --max-hold 120 --purpose 'Compile the Windows render tests' -- \
    cargo test -p riptide-render --target x86_64-pc-windows-gnu --no-run \
    2>&1 | tee "$TMPDIR/compile-gpu.log"
exe=$(sed -n 's/^  Executable tests\/gpu_repack_pso.rs (\(.*\.exe\))$/\1/p' "$TMPDIR/compile-gpu.log")
cp "$exe" "$TMPDIR/bin/gpu_repack_pso.exe"
(
    cd "$TMPDIR"
    export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json
    export WINEDLLOVERRIDES='d3d12,d3d12core,dxgi=n;mscoree,mshtml='
    export DXVK_CONFIG='dxgi.hideNvidiaGpu = False' VKD3D_DEBUG=none DXVK_LOG_LEVEL=none
    export RIPTIDE_GPU_REPACK_DUMP_DIR='Z:\arboretum\riptide-grepack-run\blobs'
    "$queue" run --resource gpu --holder gpu-repack-pso --nick "$nick" \
        --max-hold 20 --purpose 'Create D3D12 compute PSOs from original and two repacked containers' -- \
        xvfb-run -a wine "$TMPDIR/bin/gpu_repack_pso.exe" \
        --ignored --nocapture --exact gpu_compute_pso_from_repacked_container
) 2>&1 | tee "$TMPDIR/gpu.log"
```

Validate the exact three files that the test wrote. `tools/dxil-validate.sh`
checks the archive SHA-256 before it runs DXC v1.10.2611 (Windows x64).

```sh
export WINEDLLOVERRIDES='mscoree,mshtml='
export RIPTIDE_DXC_DIR="$TMPDIR/dxc"
mkdir -p "$RIPTIDE_DXC_DIR"
cp /arboretum/riptide-gpu-assess.eJOa1o/dxc/dxc_2026_11_26.zip "$RIPTIDE_DXC_DIR/"
{
    nvidia-smi --query-gpu=name,driver_version --format=csv,noheader
    wine --version
    sha256sum "$TMPDIR/blobs/"{original,stale,rebuilt}.dxbc
    for blob in "$TMPDIR/blobs/"{original,stale,rebuilt}.dxbc; do
        rc=0
        xvfb-run -a tools/dxil-validate.sh "$blob" || rc=$?
        printf '\n%s: dxv exit %d\n' "${blob##*/}" "$rc"
    done
} 2>&1 | tee "$TMPDIR/dxv.log"
```

## Local checks

- `cargo test -p riptide-render`: 71 passed; Linux excludes the new GPU test.
- `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine xvfb-run -a cargo test -p riptide-render --target x86_64-pc-windows-gnu`
  reported 74 passed and 5 ignored, including the new GPU test.
- `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings`
  passed.
- `cargo fmt --all -- --check` exited 0 with no output.
- `cargo build --locked` passed.
- `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1` regenerated
  the index. The same command with `-Check` reported
  `docs/evidence/INDEX.md is up to date`.
