# Slot 41 `CreateCommandSignature`: the next fixed false in the initialiser

Static trace, 2026-12-02. Companion to
`2026-12-02-creation-av-determinism.md`; that file holds the run history.

Scope: the first false taken is `0x247934c` (runs 63/64, `2026-12-02-creation-av-determinism.md`, section "Result"), and
the current stop is the debug assert `+0x247af2d`, reached from `0x247942b`. The
translator reference run does not execute that assert (same file, runs 71-73); the divergence is
earlier in the initialiser or an HLE response. Both come before the slot 41 calls at
`0x247954e..0x2479646` in the same initialiser. This section names the five slot 41
descriptions and shows that slot 41 is a fixed `E_NOTIMPL` false once the initialiser
gets past `0x247942b`. It does not replace the run 63/64 result.

Source: local `game_scarlett_master.exe` outside the repo, SHA-256
`e95020b2fa4a721db3df59fdecf75621730ac559d8835252f6c3b658d5a08993`.
The PE unwind table gives the initializer range `0x2478440..0x2479682`.
To reproduce the disassembly with RVAs, use the title path as `$exe`:

```sh
objdump -d -M intel --no-show-raw-insn --adjust-vma=-0x140000000 \
  --start-address=0x2478440 --stop-address=0x2479682 "$exe"
```

**Check (when reached):** `game_scarlett_master.exe+0x247955f`, `js 0x24787a7`, after
`test esi,esi` at `+0x247955d`. It tests the signed HRESULT of the first
`CreateCommandSignature` call, not an out pointer or a queue count. This is a
required feature implementation, not `CheckFeatureSupport`.

```text
247953c  lea   r9,[rip+...]         ; +0x61e0678: IID_ID3D12CommandSignature
247954b  xor   r8d,r8d             ; no root signature
247954e  call  qword ptr [rax+0x148]; console device slot 41
2479554  mov   ecx,eax             ; return RVA
2479556  mov   esi,eax
2479558  call  0x4e9b660
247955d  test  esi,esi
247955f  js    0x24787a7
24787a7  xor   esi,esi
24787bb  mov   eax,esi
24787d0  ret
19f4f54  test  al,al
19f4f56  jne   0x19f4f59
19f4f58  int3
```

The IID bytes at `+0x61e0678` decode to `c36a797c-ec80-4f0a-8985-a7b2475082d1`
(`IID_ID3D12CommandSignature` in Windows SDK `d3d12.h`). The reference translator
also maps slot 41 to `signature::create` (`device.rs`). In this
loader, `device_vtable()` in `crates/riptide-loader/src/hle/d3d12_xs.rs` does not
assign slot 41. Its default `device_missing_unknown` returns `0x80004001`
(`E_NOTIMPL`), so the sign branch is taken whenever this call is reached.
`note_missing` logs `Device.Unknown` only once per process, not once per slot.
The absence of a new generic missing line cannot rule out this call.

The first description has stride 16, one argument of type 0 (draw), and node
mask 0. The next four slot 41 calls are at `+0x247958a`, `+0x24795c6`,
`+0x2479605`, and `+0x2479646`. Their `(stride, type)` pairs are `(20, 1)`,
`(12, 0x69)`, `(12, 2)`, and `(12, 0xa)`; their negative-HRESULT branches
are at `+0x247959b`, `+0x24795d7`, `+0x2479616`, and `+0x2479657`. The last
branch uses `EDI` and an already zeroed `ESI`. Only success sets `SIL=1`
at `+0x247967a` before the common return.

## Earlier gates and the DXGI correction

The QI at `+0x2481cd3` (return `+0x2481cd5`) is for **`IDXGIDevice`**, not
`ID3D12Device11`. Its IID is `54ec77fa-1377-44e6-8c32-88fd5f44c84c` (`dxgi.h`);
`ID3D12Device11` is `5405c344-d457-444e-b4dd-2366e45aee39` (`d3d12.h`).
`device_query` misnames the constant. Its host-failure branch also omits
`note_missing`, so the missing line's absence in run 61 does not prove success.

This is an optional display-mode probe inside `+0x247ab10` (call at
`+0x247ab19`). QI failure at `+0x2481cec` skips the probe and returns to
`+0x247ab1e`, which does not test its return. On the QI success path,
`+0x2481d08` and `+0x2481d40` use `+0x38` (`GetAdapter` and `EnumOutputs`);
`+0x2481d97` and `+0x2481dd0` use output slot 21 to count and read mode
records in the title's ABI. The code checks for an entry with refresh
value `0x78` at `+0x2481dfd`, sets a mode flag if found, and releases the
interfaces at `+0x2481e41`, `+0x2481e53`, and `+0x2481e65`. None of these
tests yields the outer initializer's false. Do not assume the console
output slot 21 has the same ABI on a PC host (`IDXGIOutput1` slot 21 in
`dxgi1_2.h` is `GetDisplaySurfaceData1`, not `GetDisplayModeList1`).

| Call or gate after the display probe | Result and link to the outer return |
|---|---|
| `+0x247abd8` / `+0x247abfc`, device slots 78 / 79 | `set_frame_interval` / `schedule_frame_event`. Failure exits the pacing helper, not the initializer. The latter checks its own slot 79 call at `+0x2478dea`; a failure hits a different `int3` at `+0x2478dee`. |
| `+0x2478e22`, resource setup helper | `+0x2478e27` / `+0x2478e29` test its bool. It uses device slot 15 (`+0x5c5ff2f`, descriptor increment), virtual and physical memory, then device slot 133 (`+0x1e8684c`, `create_placed_resource_x`, sign check at `+0x1e86868`). Existing runs reached the later descriptor views, so this earlier gate passed. |
| `+0x2478e42`, `+0x2478e5f`, `+0x2478e71`, `+0x2478e83`, `+0x2478e9a` | Device slot 15; the first increment is stored, not tested. `+0x5a54700` calls `+0x1cf3280`: device slot 15 at `+0x1cf32be`, slot 14 (`create_descriptor_heap`) at `+0x1cf32fa`, and heap slot 9 (`heap_cpu_start`) at `+0x1cf3358`. Its pointer check can hit a different `int3` at `+0x1cf336c`, not return false here. The initializer also reads heap slot 9 at `+0x2478f5a` and `+0x2478f97`. |
| `+0x247905a..+0x24790b5` and `+0x24791cf..+0x2479224` | The SRV and UAV wrappers call device slots 18 (`+0x164efb`) and 19 (`+0x1647610`). No return check. The optional device slot 17 call at `+0x247927a` is selected by `[device+0x18]`, not by a previous HRESULT; its return is not tested. |
| `+0x2479345` and `+0x2479366`, allocator pools | `test al,al` / `je` at `+0x247934a/+0x247934c` and `+0x247936b/+0x247936d`. The pools call device slot 9 through `+0x161d0a0`; a negative HRESULT from `create_command_allocator`, or a null resulting pointer, can fail an entry. These are not queue-count gates. Runs 63/64 showed the first gate taken: the host device had been removed by the wrong host view slots (`2026-12-02-creation-av-determinism.md`, section "Result"). |
| `+0x247944f`, `XboxBvhBuilder` constructor | This is an import that takes a device, not the QI above. `+0x247943d` tests the caller's allocation before calling the constructor. Its return is not tested. |
| `+0x247954e`, device slot 41 | First fixed failure once this point is reached. The four later slot 41 calls are not reached with the current table. |

Before the QI, the two list-pool gates at `+0x2478d16` and `+0x2478d74`
test for non-null completed pools. The helper calls device slot 9 at
`+0x17f6bcf` and device slot 73 at `+0x17f6d34`; a negative HRESULT
clears the pool return. The list close calls use list slot 9. The logged
581 lists match the five first lists plus the pool sizes 512 and 64.
These paths do not test the four queue descriptions.

**Next fix:** implement real command-signature creation at slot 41. Decode
and validate the console description before translating it. The five
signatures include console argument type `0x69`; the reference translator
handles it as a single-pass dispatch, so a blind host forward is not valid.
Add tests for the five observed shapes and failure handling before installing
a host-backed producer. Do not change the branch or return success without
creating a signature. No loader change or live run was needed for this static
finding.
