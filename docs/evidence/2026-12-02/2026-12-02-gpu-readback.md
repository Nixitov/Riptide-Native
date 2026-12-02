# Texture copy and readback with tracked barriers

Refs #155 and #154. Base: `98d3c58`.

```sh
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_barrier_readback --no-run
```

The test uploads a synthetic 65 x 32 RGBA8 gradient, copies texture A to
texture B, and copies texture B to a readback buffer. The pixel rows hold
260 bytes. The placed footprints use a 512-byte row pitch. The test waits
for the direct queue's fence before it maps the readback buffer. The
comparison uses the source and readback pitches and ignores row padding.

The GPU test is Windows-only and ignored by default. If device creation fails,
the test prints a skip with its name and the HRESULT. The separate CPU test
leaves out texture A's `COPY_SOURCE` use when it plans the second copy. It then
checks the actual copy's source use in strict mode. Strict mode reports
`MissingBarrier` for resource 1, subresource 0, with `COPY_DEST` tracked and
`COPY_SOURCE` required. This test does not submit GPU work.

## GPU result

The NVIDIA ICD selected the GeForce RTX 5070 Ti (PCI ID `10de:2c05`,
driver `620.73.04`). The tracker emitted two transition barriers in this order:

1. Before A to B: texture A (resource 1), subresource 0, `COPY_DEST` (`0x400`)
   to `COPY_SOURCE` (`0x800`), flags `None`.
2. Before B to readback: texture B (resource 2), subresource 0, `COPY_DEST`
   (`0x400`) to `COPY_SOURCE` (`0x800`), flags `None`.

The upload heap stayed in `GENERIC_READ` and the readback heap stayed in
`COPY_DEST`. The fence reached 1. `compare::compare` reported `exact: true`.
Output from the GPU test, with Xvfb diagnostics omitted:

```text
NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE
texture A (resource 1) subresource 0: 0x400 -> 0x800, flags None
texture B (resource 2) subresource 0: 0x400 -> 0x800, flags None
65x32 RGBA8; source pitch 260, GPU pitch 512, fence 1 passed
source BLAKE3: 8761fdbf4ac8795030a485b1546d768f48150bf87a185d9556e16e9dba0d375e
readback BLAKE3: 8761fdbf4ac8795030a485b1546d768f48150bf87a185d9556e16e9dba0d375e
exact: true
test gpu::gpu_texture_copy_and_readback_with_tracked_barriers ... ok
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.82s
```

## Commands

Rust 1.98.1, Linux, and Wine 11.23. The GPU run uses the GE-Proton 11-15
vkd3d-proton D3D12 DLLs and DXVK DXGI DLL. It does not use the Windows D3D12
debug layer, run a title, or verify the full N4 milestone.

```sh
export TMPDIR=/arboretum/riptide-greadback-tmp
export CARGO_TARGET_DIR=/arboretum/riptide-greadback-target
GE=/home/quaternion/.local/share/Steam/compatibilitytools.d/GE-Proton11-15-x86_64/files/lib/wine
WORKDIR=$(mktemp -d /arboretum/riptide-gpu-XXXXXX)
mkdir -p "$WORKDIR/bin"
ln -sf "$GE/vkd3d-proton/x86_64-windows/d3d12.dll" "$WORKDIR/bin/d3d12.dll"
ln -sf "$GE/vkd3d-proton/x86_64-windows/d3d12core.dll" "$WORKDIR/bin/d3d12core.dll"
ln -sf "$GE/dxvk/x86_64-windows/dxgi.dll" "$WORKDIR/bin/dxgi.dll"
xvfb-run -a env WINEPREFIX="$WORKDIR/wineprefix" WINEDEBUG=-all \
    WINEDLLOVERRIDES='mscoree,mshtml=' wine cmd /c exit
cargo test --locked --target x86_64-pc-windows-gnu -p riptide-render --test gpu_barrier_readback --no-run
cp "$CARGO_TARGET_DIR/x86_64-pc-windows-gnu/debug/deps/gpu_barrier_readback-dc16f74deab38d44.exe" \
    "$WORKDIR/bin/gpu_barrier_readback.exe"
/home/quaternion/.local/bin/resource-queue run --resource gpu \
    --holder gpu-readback --nick 'next-issue-selection|task50' --max-hold 20 \
    --purpose 'Run D3D12 texture copy and readback on the RTX 5070 Ti' -- \
    bash -c 'nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader &&
        exec xvfb-run -a env WINEPREFIX="$1/wineprefix" WINEDEBUG=-all \
            VK_DRIVER_FILES=/usr/share/vulkan/icd.d/nvidia_icd.json \
            WINEDLLOVERRIDES="d3d12,d3d12core,dxgi=n;mscoree,mshtml=" \
            DXVK_CONFIG="dxgi.hideNvidiaGpu = False" VKD3D_DEBUG=none DXVK_LOG_LEVEL=none \
            wine "$1/bin/gpu_barrier_readback.exe" --ignored --nocapture \
            --exact gpu::gpu_texture_copy_and_readback_with_tracked_barriers' bash "$WORKDIR"
```

## Local checks

Use the same `TMPDIR` and `CARGO_TARGET_DIR` as above. Use a separate Wine
prefix without native D3D12 DLL overrides for tests that do not need a GPU.

```sh
cargo test -p riptide-render
export WINEPREFIX="$WORKDIR/wineprefix-offline" WINEDEBUG=-all
export WINEDLLOVERRIDES='mscoree,mshtml='
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER='xvfb-run -a wine'
xvfb-run -a wine cmd /c exit
cargo test -p riptide-render --target x86_64-pc-windows-gnu
cargo test -p riptide-render --target x86_64-pc-windows-gnu -- --skip raw_frames_report_one_line_and_use_the_requested_exit_codes
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings
cargo fmt --all -- --check
cargo build --locked
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1
/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check
```

- Native render tests: 54 passed. The strict test first failed with `Ok([])`
  when both uses were included in planning. It passed after removal of texture
  A's source use from planning.
- Full Wine render tests: exit 101. The unchanged `frame_compare_cli` test
  failed at `Command::output().unwrap()` with OS error 6 (`Invalid handle`).
  The run that filtered only that case passed 56 tests, with two GPU tests
  ignored.
- Windows GNU workspace Clippy and `cargo build --locked` exited 0.
  `cargo fmt --all -- --check` exited 0 with no output.
- Index generation found 95 entries with no missing dates. `-Check` reported
  `docs/evidence/INDEX.md is up to date`.

Full GPU output is in `/arboretum/riptide-greadback-logs/gpu.log`.
The other check logs are in the same directory.
