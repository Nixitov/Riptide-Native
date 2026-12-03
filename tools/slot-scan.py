#!/usr/bin/env python3
"""Static console-slot call-site census.

Decodes the .pdata function ranges and counts `call qword ptr [reg + disp]`
instructions by displacement. Console vtable slots are displacements, so this
recovers slot call sites and caller RVAs without launching the title.

It cannot tell which object a register holds. Use the caller RVA to confirm a
hit against the evidence before naming a wall.

Usage:
    python tools/slot-scan.py --exe <title.exe> [--slot 0x1c8 ...] [--top 15]
"""
from __future__ import annotations

import argparse
import collections
import re
import struct
import sys

import pefile

try:
    import capstone
except ImportError:  # pragma: no cover
    capstone = None

DEFAULT_SLOTS = (0x1C8, 0x2B0, 0x470, 0x160, 0x218, 0x1F0)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--exe", required=True)
    parser.add_argument("--slot", action="append", default=[], help="hex displacement, repeatable")
    parser.add_argument("--top", type=int, default=12)
    args = parser.parse_args()
    if capstone is None:
        print("capstone is required", file=sys.stderr)
        return 2

    pe = pefile.PE(args.exe, fast_load=True)
    sections = {s.Name.rstrip(b"\x00").decode(): s for s in pe.sections}
    text_section = sections[".text"]
    text = text_section.get_data()
    base = text_section.VirtualAddress
    pdata = sections[".pdata"].get_data()
    functions = []
    for index in range(0, len(pdata) - 11, 12):
        begin, end, _unwind = struct.unpack_from("<III", pdata, index)
        if begin and base <= begin < end <= base + len(text):
            functions.append((begin, end))
    functions.sort()
    print(f"functions: {len(functions)}; text: {len(text)/1e6:.1f} MB")

    decoder = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    decoder.detail = False
    counts = collections.Counter()
    samples = collections.defaultdict(list)
    for begin, end in functions:
        for ins in decoder.disasm(text[begin - base:end - base], begin):
            if ins.mnemonic != "call":
                continue
            match = re.search(r"\[[a-z0-9]+ \+ (0x[0-9a-f]+)\]", ins.op_str)
            if not match:
                continue
            displacement = int(match.group(1), 16)
            counts[displacement] += 1
            if len(samples[displacement]) < 4:
                samples[displacement].append(ins.address)

    print(f"\n== top {args.top} indirect-call displacements ==")
    for displacement, count in counts.most_common(args.top):
        print(f"  {count:5d}  [{displacement:#x}]  callers={[hex(x) for x in samples[displacement]]}")

    wanted = [int(value, 16) for value in args.slot] or list(DEFAULT_SLOTS)
    print("\n== selected console slots ==")
    for displacement in wanted:
        print(
            f"  [{displacement:#x}] {counts.get(displacement, 0):5d} static sites  "
            f"callers={[hex(x) for x in samples.get(displacement, [])]}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
