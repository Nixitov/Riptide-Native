# Real-device graphics PSO from pack entries (2026-12-02, #171 / #172)

`gpu_graphics_pso_from_pack` gives `pso::build_and_create` a pack with a synthetic
vertex shader and pixel shader. The vertex shader uses `SV_VertexID` to make a
full-screen triangle with no input layout. The pixel shader returns a single
color. The test uses one `DXGI_FORMAT_R8G8B8A8_UNORM` render target and the
builder's default rasterizer, blend, and depth/stencil state.

The test checks that the device returns a root signature and a graphics PSO.
It also checks that a missing key reports the exact stage and hash, and that a
nonempty, corrupt VS reaches and fails at `CreateGraphicsPipelineState`. The
adapter uses slot 10 of the PC `ID3D12DeviceVtbl`, checked against MinGW
`d3d12.h`. The test does not draw or use game data, the loader adapter, or the
Windows debug layer.

## Host and shader fixtures

Linux, Wine 11.23, Xvfb, and GE-Proton11-15's vkd3d-proton and DXVK DLLs.
`nvidia-smi --query-gpu=name,driver_version,pci.device_id --format=csv,noheader`
reported `NVIDIA GeForce RTX 5070 Ti, 620.73.04, 0x2C0510DE`.

The fixtures use DXC release [v1.10.2611](https://github.com/microsoft/DirectXShaderCompiler/releases/tag/v1.10.2611).
Run these commands from the repository root. Shader compilation and validation
do not require a GPU.

```bash
export TMPDIR=/arboretum/riptide-ggpso-run CARGO_TARGET_DIR=/arboretum/riptide-ggpso-target
mkdir -p "$TMPDIR"
WORKDIR="$TMPDIR"
(
  export WINEPREFIX="$WORKDIR/wineprefix" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
  DXC_DIR=/arboretum/riptide-gpu-assess.eJOa1o/dxc/win64
  sha256sum "$DXC_DIR/../dxc_2026_11_26.zip"
  xvfb-run -a wine "$DXC_DIR/dxc.exe" --version
  cd crates/riptide-render/tests/fixtures
  xvfb-run -a wine "$DXC_DIR/dxc.exe" -T vs_6_0 -E main -Fo gpu_pso_vs.dxil gpu_pso_vs.hlsl
  xvfb-run -a wine "$DXC_DIR/dxc.exe" -T ps_6_0 -E main -Fo gpu_pso_ps.dxil gpu_pso_ps.hlsl
  xvfb-run -a wine "$DXC_DIR/dxv.exe" gpu_pso_vs.dxil
  xvfb-run -a wine "$DXC_DIR/dxv.exe" gpu_pso_ps.dxil
  sha256sum gpu_pso_vs.dxil gpu_pso_ps.dxil
)
```

The archive SHA-256 was
`c3a3a2ae487b80907671eb2b141749a875fe316f50de228d1bf20eb96374f113`.
DXC printed `1.10.2611.19 (b6a4228f9)`. DXV printed `Validation succeeded.`
for each shader. The fixture SHA-256 sums were:

```plaintext
bde556d1fb72adae4d8c17e7789a966fa648417f2e1d250aa39fb1db1eedafdb  gpu_pso_vs.dxil
b8f05d93d466fba18409b0528bb42a158bdcb668da3129f43f5a6d20e5f418fd  gpu_pso_ps.dxil
```

## Device test commands

Compile before taking the GPU lock. Use a fresh target directory so the copy
command matches one test executable.

```sh
cargo test --locked -p riptide-render --test gpu_pso --target x86_64-pc-windows-gnu --no-run
```

```bash
GE=/home/quaternion/.local/share/Steam/compatibilitytools.d/GE-Proton11-15-x86_64/files/lib/wine
mkdir -p "$WORKDIR/bin"
ln -sf "$GE/vkd3d-proton/x86_64-windows/d3d12.dll" "$WORKDIR/bin/d3d12.dll"
ln -sf "$GE/vkd3d-proton/x86_64-windows/d3d12core.dll" "$WORKDIR/bin/d3d12core.dll"
ln -sf "$GE/dxvk/x86_64-windows/dxgi.dll" "$WORKDIR/bin/dxgi.dll"
cp "$CARGO_TARGET_DIR"/x86_64-pc-windows-gnu/debug/deps/gpu_pso-*.exe "$WORKDIR/bin/gpu-pso.exe"

run_gpu() (
  cd "$WORKDIR/bin"
  /home/quaternion/.local/bin/resource-queue run \
    --resource gpu --holder gpu-graphics-pso --nick 'next-issue-selection|task54' \
    --max-hold 20 --purpose "$1" \
    -- xvfb-run -a env WINEPREFIX="$WORKDIR/wineprefix" WINEDEBUG=-all \
      VK_DRIVER_FILES="$2" \
      WINEDLLOVERRIDES='d3d12,d3d12core,dxgi=n;mscoree,mshtml=' \
      DXVK_CONFIG='dxgi.hideNvidiaGpu = False' VKD3D_DEBUG=none DXVK_LOG_LEVEL=none \
      wine "$WORKDIR/bin/gpu-pso.exe" --ignored --nocapture --exact "$3"
)
set -o pipefail
run_gpu 'riptide-render graphics PSO GREEN with real device' \
  /usr/share/vulkan/icd.d/nvidia_icd.json gpu_graphics_pso_from_pack 2>&1 | tee "$WORKDIR/gpu-green.log"
run_gpu 'compute PSO adapter regression' \
  /usr/share/vulkan/icd.d/nvidia_icd.json gpu_compute_pso_from_pack 2>&1 | tee "$WORKDIR/gpu-compute.log"
run_gpu 'graphics PSO named no-device skip' \
  "$WORKDIR/no-such-icd.json" gpu_graphics_pso_from_pack 2>&1 | tee "$WORKDIR/gpu-no-device.log"
```

## Device test output

Before the adapter change, the graphics test on the RTX 5070 Ti failed with
`Pipeline(ComError(-2147467263))` (`E_NOTIMPL`, exit 101). After the adapter
change, it passed. Output with Xvfb/Mesa diagnostics omitted:

```text
adapter: NVIDIA GeForce RTX 5070 Ti (10de:2c05)
created a root signature and graphics PSO from 2876 VS + 2536 PS pack bytes
pack miss: pipeline 71ad53a817009dc0113d7f139f6cda6cfb1b2755156f55e1b9c64a0bc5ddbdbc (Vs) is not in the pack
308039.917:0020:00ec:err:vkd3d-proton:shader_parse_output_signature: Failed to parse output signature.
308039.917:0020:00ec:err:vkd3d-proton:shader_parse_input_signature: Failed to parse input signature.
CreateGraphicsPipelineState rejected the corrupt VS: HRESULT 0x80070057
test gpu_graphics_pso_from_pack ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 1.03s
```

The compute test also passed with the shared device helper:

```text
adapter: NVIDIA GeForce RTX 5070 Ti (10de:2c05)
created a root signature and compute PSO from 2060 pack bytes
test gpu_compute_pso_from_pack ... ok
```

The graphics test reported this skip when the command hid all Vulkan drivers:

```text
skip gpu_graphics_pso_from_pack: D3D12CreateDevice failed: HRESULT 0x80004005
test gpu_graphics_pso_from_pack ... ok
```

## Local checks

Rust 1.98.1, as pinned in the repository. All of these checks exited 0:

- `cargo test -p riptide-render`: 54 passed, 0 failed.
- `cargo clippy --locked --target x86_64-pc-windows-gnu --workspace --all-targets -- -D warnings`:
  ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 3.60s``.
- `cargo fmt --all -- --check`: no output.
- `cargo build --locked`: ``Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.96s``.

The full Windows GNU renderer suite ran under Wine with its built-in DLLs:

```sh
cargo test -p riptide-render --target x86_64-pc-windows-gnu --no-run
/home/quaternion/.local/bin/resource-queue run \
  --resource gpu --holder gpu-graphics-pso --nick 'next-issue-selection|task54' \
  --max-hold 20 --purpose 'unfiltered Wine renderer tests with GPU tests ignored' \
  -- xvfb-run -a env WINEPREFIX="$WORKDIR/wineprefix" WINEDEBUG=-all \
    WINEDLLOVERRIDES='mscoree,mshtml=' CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine \
    cargo test -p riptide-render --target x86_64-pc-windows-gnu
```

Exit 0: 57 passed, 0 failed, 4 ignored, 0 filtered out. This includes:

```text
test raw_frames_report_one_line_and_use_the_requested_exit_codes ... ok
test gpu_compute_pso_from_pack ... ignored, requires a real D3D12 GPU
test gpu_graphics_pso_from_pack ... ignored, requires a real D3D12 GPU
```

Native Windows CI was not run on this host.
