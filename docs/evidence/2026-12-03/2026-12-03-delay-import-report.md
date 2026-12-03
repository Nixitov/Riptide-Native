command: cargo run -q -p riptide-pe --example report -- <synthetic-pe>
date: 2026-12-03
host: Linux; synthetic PE32+ fixture
result: Both import sources appear in the dry-run report. The delay ordinal counts toward the totals and triggers both attention rows. The input PE is unchanged.

# Dry-run delay-import inventory (#484)

The fixture has one ordinary import (`ADVAPI32.dll!RegCloseKey`) and one delay import (`unknown-delay.dll!#42`). It has no code or entry point. Run this check from the repository root. It runs the example, checks the report, and compares the input bytes before and after.

```sh
TMPDIR=/arboretum CARGO_NET_OFFLINE=true python3 - <<'PY'
from pathlib import Path
from struct import pack_into
from subprocess import check_output
from tempfile import TemporaryDirectory

pe = bytearray(0x400)
pe[:2] = b"MZ"
pack_into("<I", pe, 0x3C, 0x80)
pe[0x80:0x84] = b"PE\0\0"
pack_into("<HHIIIHH", pe, 0x84, 0x8664, 1, 0, 0, 0, 0xF0, 0x22)
opt = 0x98
pack_into("<H", pe, opt, 0x20B)
pack_into("<QII", pe, opt + 24, 0x140000000, 0x1000, 0x200)
pack_into("<II", pe, opt + 56, 0x2000, 0x200)
pack_into("<H", pe, opt + 68, 3)
pack_into("<I", pe, opt + 108, 16)
pack_into("<II", pe, opt + 112 + 8, 0x1000, 40)       # Import directory
pack_into("<II", pe, opt + 112 + 13 * 8, 0x1040, 64)  # Delay-import directory
pack_into(
    "<8sIIIIIIHHI", pe, opt + 0xF0,
    b".idata", 0x200, 0x1000, 0x200, 0x200, 0, 0, 0, 0, 0xC0000040,
)

# .idata: RVA 0x1000 corresponds to file offset 0x200.
pack_into("<IIIII", pe, 0x200, 0x10C0, 0, 0, 0x1080, 0x10E0)
pack_into("<8I", pe, 0x240, 1, 0x1090, 0x1100, 0x10F0, 0x10D0, 0, 0, 0)
pe[0x280:0x28D] = b"ADVAPI32.dll\0"
pe[0x290:0x2A2] = b"unknown-delay.dll\0"
pe[0x2B0:0x2BE] = b"\0\0RegCloseKey\0"
pack_into("<Q", pe, 0x2C0, 0x10B0)          # Ordinary name thunk
pack_into("<Q", pe, 0x2D0, (1 << 63) | 42)  # Delay ordinal thunk
pack_into("<Q", pe, 0x2E0, 0x10B0)          # Ordinary IAT slot
pack_into("<Q", pe, 0x2F0, 0x140001108)     # Delay IAT slot

with TemporaryDirectory(prefix="riptide-report-") as tmp:
    path = Path(tmp) / "mixed.exe"
    path.write_bytes(pe)
    output = check_output(
        ["cargo", "run", "-q", "-p", "riptide-pe", "--example", "report", "--", str(path)],
        text=True,
    )
    print(output, end="")
    assert path.read_bytes() == pe, "input PE changed"

lines = output.splitlines()
assert lines[0] == (
    "summary: parse ok; 0 ours / 1 host / 0 title / 1 stub; "
    "symbols 0 / 1 / 0 / 1; 1 ordinals; GameInput is ours (#1)"
), lines[0]
for expected in (
    "imports: 1 modules, 1 symbols",
    "delay_imports: 1 modules, 1 symbols",
    "== bound (dry-run classification; no IAT writes) ==",
    "  host  [ordinary] ADVAPI32.dll: 1",
    "  stub  [delay] unknown-delay.dll: 1",
    "  host: 1 modules, 1 symbols",
    "  stub: 1 modules, 1 symbols",
    "  binding: not attempted (the table above is a dry-run classification)",
    "  unresolved DLL class: [delay] unknown-delay.dll (1 symbols)",
    "  ordinal import: [delay] unknown-delay.dll!#42",
    "needs attention: 2",
):
    assert expected in lines, f"missing: {expected}"
print("PASS: mixed import inventory; input PE and both IAT slots unchanged")
PY
```

Before the change, the report showed one delay module in the parse section, but counted zero stub modules and zero ordinals. After the change, the same check passed. The relevant output is:

```text
summary: parse ok; 0 ours / 1 host / 0 title / 1 stub; symbols 0 / 1 / 0 / 1; 1 ordinals; GameInput is ours (#1)
imports: 1 modules, 1 symbols
delay_imports: 1 modules, 1 symbols

== bound (dry-run classification; no IAT writes) ==
  host  [ordinary] ADVAPI32.dll: 1
  stub  [delay] unknown-delay.dll: 1
  host: 1 modules, 1 symbols
  stub: 1 modules, 1 symbols

== failed / needs attention ==
  parse: ok
  binding: not attempted (the table above is a dry-run classification)
  unresolved DLL class: [delay] unknown-delay.dll (1 symbols)
  ordinal import: [delay] unknown-delay.dll!#42

needs attention: 2
PASS: mixed import inventory; input PE and both IAT slots unchanged
```
