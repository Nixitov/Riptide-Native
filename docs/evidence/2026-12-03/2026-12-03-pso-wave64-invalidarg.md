title: The 390 E_INVALIDARG compute PSOs ask for WaveSize(64) on a 32-lane host (#515)
command: Select-String -Path %TEMP%\opencode\riptide-wall-61\stderr.log -Pattern 'D3D12-PSO compute failed.*blake3=([0-9a-f]+)'
date: 2026-12-03
host: Windows 11 26100, NVIDIA GeForce RTX 5070 (PCI 0x10DE) + AMD Radeon iGPU; default DXGI adapter is NVIDIA
result: All 390 unique failed compute PSOs are translated shaders whose PSV0/DXIL declares WaveSize=64; D3D12 refuses that on a 32-lane host with E_INVALIDARG. With the translator told the 32-lane limit, 374 of 390 emit <=32-lane DXIL that DXC's validator accepts; 16 need the paired-lane lowering.

# The 390 E_INVALIDARG compute PSOs ask for `WaveSize(64)`

Run 61: 390 unique compute PSOs fail host creation with
`hr=0x80070057` (`E_INVALIDARG`). The `0x40` AV at CRT teardown is
downstream of the title's `_com_error`; this file is about the PSO
refusal only.

## Inputs

- Run 61 log: `%TEMP%\opencode\riptide-wall-61\stderr.log` (read-only).
- Dumps: `%TEMP%\opencode\riptide-mesh-dump2` and
  `riptide-mesh-dump3` (local only; not committed).
- Pack: `%TEMP%\opencode\riptide-native-mesh2-release.hsh` (read-only).
- Host: `Get-CimInstance Win32_VideoController` reports
  `NVIDIA GeForce RTX 5070` and `AMD Radeon(TM) Graphics`; the default
  DXGI adapter (index 0) is NVIDIA, `WAVE-HOST vendor=0x10de max=32`.

## The 390 keys

Every `D3D12-PSO compute failed` line names one `blake3`:

```text
lines: 390
unique blake3: 390
present in riptide-mesh-dump2: 390
present in riptide-mesh-dump3: 390
```

Sample, unchanged from run 50 through run 61:

```text
D3D12-PSO compute failed hr=0x80070057 root=0x227fb0e1f00 cs=0xc7328cdae0
  bytes=1644 magic=[44, 58, 42, 43] blake3=7f6bccdca1b81e79 node_mask=1 flags=0x0
```

All are `node_mask=1`, `flags=0`, `DXBC` containers, and all were
`SHADER-TRANSLATED` (FSSM/XBCH pack entry) in the same run. None is one
of the 3 residual Cs.

## Failure class: `WaveSize(64)` on a host of 32-lane waves

Reproduction path (`crates/riptide-loader/src/hle/d3d12_xs.rs`,
`create_compute_pipeline_state_x`): the pack entry is decoded
(`native_pack::translated`), the translated root signature is created,
then `create_compute_pipeline` calls the host
`ID3D12Device10::CreateComputePipelineState`. The host returns
`0x80070057` there, before shader compilation.

For each of the 390 keys:

```text
translate <dump>/<key>.bin <key>.dxbc        # emitted host container
dxc -dumpbin <key>.dxbc                      # DXC's DXIL validator
```

Result:

```text
checked: 390
WaveSize=64 in PSV0: 390
dxc -dumpbin exit 0: 390
```

The emitted module is well-formed and validator-clean; the container is
not the problem.

The root signature is not the problem either. The failed
`7f6bccdca1b81e79` and the accepted `40f2f9ed6d702c11` both translate to
the same description:

```text
user_data_dwords=8  user_data=[{index 4, slot 0, Table}]
root_cbvs=[] root_srvs=[] root_uavs=[]
samplers=1 static_samplers=1 indexed_views=0
```

(The accepted PSO is logged as `NATIVE-PSO registered` in the same run;
the failed one is not.)

NVIDIA's D3D12 driver supports only 32-lane waves and refuses an explicit
`WaveSize(64)`. The translator already knows this: its 32-lane forms are
gated on `lower::host_max_wave() == 32`, and `supported()` refuses to hand
a 64-lane module to such a host. Nothing in the production path ever
called `set_host_max_wave`, so the pack was built with the unknown-host
default (0) and every console wave64 program kept `WaveSize(64)`.

## Offline 32-lane measurement

The same 390 dumps were translated with the translator told the host
limit is 32. At the unknown-host default `dxc` reports `WaveSize=64` for
all 390; this branch's `riptide-dxil` reader (before `a2cfc9a`) can read
284 of those modules, and the other 106 fail on record code 38. At
`host_max_wave=32` the 32-lane lowering adds code-38 (`SIToFP`) casts to
modules that were readable, so the pack-builder split is:

```text
host_max_wave=32, before a2cfc9a     host_max_wave=32, with a2cfc9a
packaged 57                          packaged 374 (Some(32) 56, none 318)
record code 38 317                   record code 38 0
wave32 refusal 16                    wave32 refusal 16
```

So 317 is the reader gap at `host_max_wave=32`, not a wave-size class:
the combined tree needs the reader from `a2cfc9a` on
`origin/research/483-pso-gap` (and `test/525-live`) as well as this
branch's wave-cap wiring. This branch alone keys only 57/390. With the
reader cherry-picked, `native_pack` over all 390 dumps produces 374
one-entry packs, 16 refusals by name, and no `record code 38`; merging
them produces a 374-entry pack (14,821,693 bytes).

All 374 emitted modules in the second column were written and validated:

```text
dxc -dumpbin checked: 374, exit 0: 374
riptide-verify checked: 374, exit 0: 374
```

The 16 refusals are named, not handed to the host:

```text
GFX10 code at 0x0: no wave32 lowering for this wave64 program is not supported
WAVE64-WHY group=64 lds=true [LDS in a group over 32,
  an LDS read and write in one lane-branch region]
```

Keys:

```text
18d957e62926ed3e 1d434307d981352a 2889c21328c69e58 3b02415f67c6b0d8
6832a9da15c2e584 6871d6e4b3ac9a10 6b82bc7d22016cb5 888af37a584acf98
98fef92f7a6d825e 9fe711566bec0d0a a09f0c1fae2b5ca3 a40ae27594631121
a4cb3ce527ad8569 aeac9d880daff3ba f38f83439083b9ef ffa3a7645374474b
```

They need the paired-lane form (fork #854: one host thread carries
console lanes n and n+32) because an LDS read and write meet inside one
lane-branch region. That form is not in this tree; it is a separate
port.

## Fix in this branch

`crates/riptide-render/src/host.rs` maps the adapter vendor to the
translator's wave cap:

```text
NVIDIA 0x10DE -> 32    AMD 0x1002 -> 64
Intel  0x8086 -> 32    other      -> unknown (0)
```

and applies it with `set_host_max_wave`. The vendor's float forms
(`set_host_nvidia`/`set_host_rdna`) are left as they were: this
branch changes only the wave decision, so the accepted shaders keep the
lowering they already had. Both sides that build the pack key call it:

- offline `riptide-render --bin native_pack` (`single_pack`,
  `merge_packs`), which reads the default DXGI adapter (index 0);
- the live loader (`d3d12_xs::configure_host_waves`) at
  `D3D12CreateDevice`, which matches the device's LUID and reads
  `DXGI_ADAPTER_DESC1.VendorId`.

`host_settings()` is part of `translation_fingerprint()`, so the pack
key carries the limit: a pack built for 0, 32 or 64 is not served to a
host with a different one. **The AOT pack must be rebuilt with the
patched builder**; the current `riptide-native-mesh2-release.hsh`
entries were keyed with `host_max_wave=0` and will miss.

## Tests and gates

Red first: `host::tests::a_profile_sets_the_wave_cap_and_the_pack_key`
failed with `left: 0, right: 32` while `apply` did not call the setter; it
passes after. Also:

```text
cargo test -p riptide-render --lib host::     2 passed
cargo test -p riptide-dxil                    32 + 1 + 3 + 1 passed
cargo test -p riptide-loader                 238 passed + 3 + 1
cargo test -p riptide-render                 all suites pass (0 failed)
cargo fmt --all -- --check                   clean
cargo clippy --workspace --all-targets -- -D warnings  clean
native_pack over the 390 dumps               374 packaged, 16 wave32 refusals
```

## Remaining

- 374/390 can stop failing once the pack is rebuilt with
  `host_max_wave=32` **and** the record-code-38 reader from `a2cfc9a`
  (`origin/research/483-pso-gap`). This branch alone packages only
  57/390 (317 `record code 38`, 16 wave32 refusals); the combined tree
  packages 374 and refuses 16 by name.
- 16/390 need the paired-lane lowering (fork #854); until then the
  builder refuses them by name, so they reach the loader as a pack miss
  (`E_FAIL`), not as `E_INVALIDARG`.
- The live run must confirm both the 374 host PSOs and what the title
  does with the 16.
