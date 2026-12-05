#!/usr/bin/env python3
"""Offline wall probe for a user-supplied title PE.

Answers three questions without launching the title:

1. Which console imports are not served by an HLE export?
2. How many static call sites does each import have (IAT thunk count)?
3. Which reference export names appear as strings but are not HLE exports?

It prints names, counts and RVAs only. It writes no game bytes and needs no GPU.

Usage:
    python tools/wall-probe.py --exe <title.exe> [--hle <dir>] [--ref <dir>]

The call-site pass needs pefile and capstone. The import census needs pefile only.
"""
from __future__ import annotations

import argparse
import collections
import glob
import os
import re
import struct
import sys
import time

import pefile

import cli_utf8

HOST_SHIM_FILES = {"files.rs", "kernel.rs"}
LOADER_SPECIAL = {("gameinput.dll", "ordinal:1")}


def hle_modules(hle_dir: str):
    modules = {}
    for path in glob.glob(os.path.join(hle_dir, "*.rs")):
        text = open(path, encoding="utf-8", errors="replace").read()
        match = re.search(r"dlls:\s*&\[([^\]]*)\]", text)
        if not match:
            continue
        dlls = [dll.lower() for dll in re.findall(r'"([^"]+)"', match.group(1))]
        names = re.findall(r'HleExport\s*\{\s*name:\s*"([^"]+)"', text)
        modules[os.path.basename(path)] = (dlls, names)
    return modules


def require_reference_dir(ref_dir: str) -> bool:
    if not os.path.isdir(ref_dir):
        print(f"reference directory not found: {ref_dir}", file=sys.stderr)
        return False
    if not any(os.path.isfile(path) for path in glob.glob(os.path.join(ref_dir, "*.rs"))):
        print(f"no reference modules found under {ref_dir}", file=sys.stderr)
        return False
    return True


def ref_exports(ref_dir: str):
    out = {}
    if not ref_dir:
        return out
    for path in glob.glob(os.path.join(ref_dir, "*.rs")):
        text = open(path, encoding="utf-8", errors="replace").read()
        match = re.search(r"dlls:\s*&\[([^\]]*)\]", text)
        if not match:
            continue
        dlls = re.findall(r'"([^"]+)"', match.group(1))
        for name in re.findall(r"hle_export!\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)", text):
            out[name] = (name, dlls)
    return out


def open_pe(path: str):
    pe = pefile.PE(path, fast_load=False)
    pe.parse_data_directories(
        directories=[
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_EXPORT"],
        ]
    )
    return pe


def import_table(pe):
    base = pe.OPTIONAL_HEADER.ImageBase
    rows = []
    for entry in getattr(pe, "DIRECTORY_ENTRY_IMPORT", []):
        dll = entry.dll.decode("utf-8", "replace")
        for imp in entry.imports:
            name = imp.name.decode("utf-8", "replace") if imp.name else f"ordinal:{imp.ordinal}"
            rows.append((dll, name, imp.address - base))
    for entry in getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", []):
        dll = entry.dll.decode("utf-8", "replace")
        for imp in entry.imports:
            name = imp.name.decode("utf-8", "replace") if imp.name else f"ordinal:{imp.ordinal}"
            rows.append((dll, name, imp.address - base))
    return rows


def sections(pe):
    return {s.Name.rstrip(b"\x00").decode(): s for s in pe.sections}


def thunk_map(pe, iat):
    text = sections(pe)[".text"].get_data()
    base = sections(pe)[".text"].VirtualAddress
    out = {}
    pos = 0
    while True:
        i = text.find(b"\xff\x25", pos)
        if i < 0:
            break
        pos = i + 2
        if i + 6 > len(text):
            continue
        rel = struct.unpack_from("<i", text, i + 2)[0]
        target = base + i + 6 + rel
        if target in iat:
            out[base + i] = iat[target]
    return out


def call_sites(pe, thunks):
    import capstone

    all_sections = sections(pe)
    text_section = all_sections[".text"]
    text = text_section.get_data()
    text_base = text_section.VirtualAddress
    pdata_section = all_sections.get(".pdata")
    functions = []
    if pdata_section is not None:
        pdata = pdata_section.get_data()
        for i in range(0, len(pdata) - 11, 12):
            begin, end, _unwind = struct.unpack_from("<III", pdata, i)
            if begin and text_base <= begin < end <= text_base + len(text):
                functions.append((begin, end))
    functions.sort()
    if not functions:
        functions = [(text_base, text_base + len(text))]

    decoder = capstone.Cs(capstone.CS_ARCH_X86, capstone.CS_MODE_64)
    decoder.detail = False
    counts = collections.Counter()
    imports_by_function = collections.defaultdict(collections.Counter)
    edges = collections.defaultdict(set)
    starts = {begin for begin, _end in functions}
    for begin, end in functions:
        for ins in decoder.disasm(text[begin - text_base:end - text_base], begin):
            if ins.mnemonic != "call" or not ins.op_str.startswith("0x"):
                continue
            target = int(ins.op_str, 16)
            if target in thunks:
                counts[thunks[target]] += 1
                imports_by_function[begin][thunks[target]] += 1
            elif target in starts:
                edges[begin].add(target)
    return counts, imports_by_function, edges, functions


def tls_callbacks(pe):
    directory = getattr(pe, "DIRECTORY_ENTRY_TLS", None)
    if directory is None:
        return []
    address = directory.struct.AddressOfCallBacks - pe.OPTIONAL_HEADER.ImageBase
    callbacks = []
    for index in range(64):
        raw = pe.get_data(address + index * 8, 8)
        if len(raw) != 8:
            break
        value = struct.unpack("<Q", raw)[0]
        if value == 0:
            break
        callbacks.append(value - pe.OPTIONAL_HEADER.ImageBase)
    return callbacks


def reachable(pe, imports_by_function, edges, functions):
    roots = [pe.OPTIONAL_HEADER.AddressOfEntryPoint, *tls_callbacks(pe)]
    starts = [begin for begin, _end in functions]

    def containing(rva):
        lo, hi = 0, len(starts)
        while lo < hi:
            mid = (lo + hi) // 2
            if starts[mid] <= rva:
                lo = mid + 1
            else:
                hi = mid
        index = lo - 1
        if index >= 0 and rva < functions[index][1]:
            return functions[index][0]
        return rva

    seen = set()
    queue = collections.deque((containing(root), 0) for root in roots)
    reached = collections.Counter()
    while queue:
        function, depth = queue.popleft()
        if function in seen or depth > 8:
            continue
        seen.add(function)
        for imp in imports_by_function.get(function, {}):
            reached[imp] += 1
        for callee in edges.get(function, ()):
            if callee not in seen:
                queue.append((callee, depth + 1))
    return seen, reached


def dynamic_names(pe, ref, ours, console_dlls):
    found = {}
    for section in pe.sections:
        if section.Name.rstrip(b"\x00") not in (b".rdata", b".data"):
            continue
        blob = section.get_data()
        for match in re.finditer(rb"[A-Za-z_][A-Za-z0-9_]{3,63}", blob):
            value = match.group().decode("ascii", "replace")
            entry = ref.get(value)
            if entry is None or value.lower() in ours:
                continue
            dlls = [dll for dll in entry[1] if dll.lower() in console_dlls]
            if dlls:
                found.setdefault(value, (section.VirtualAddress + match.start(), dlls))
    return found


def main() -> int:
    cli_utf8.configure_utf8_stdio()
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", required=True, help="user-supplied title PE")
    parser.add_argument("--hle", default=os.path.join("crates", "riptide-loader", "src", "hle"))
    parser.add_argument("--ref", default=None, help="reference victory-hle/src/modules (optional)")
    parser.add_argument("--boot", action="store_true", help="also report direct-call reachability")
    parser.add_argument("--top", type=int, default=25)
    args = parser.parse_args()

    started = time.time()
    modules = hle_modules(args.hle)
    if not modules:
        print(f"no HLE modules found under {args.hle}", file=sys.stderr)
        return 2
    if args.ref is not None and not require_reference_dir(args.ref):
        return 2
    console_modules = {f: value for f, value in modules.items() if f not in HOST_SHIM_FILES}
    console_dlls = {dll for dlls, _names in console_modules.values() for dll in dlls}
    ours = {name.lower() for _dlls, names in modules.values() for name in names}
    ref = ref_exports(args.ref)

    pe = open_pe(args.exe)
    rows = import_table(pe)
    iat = {rva: (dll, name) for dll, name, rva in rows}
    thunks = thunk_map(pe, iat)
    print(f"image: {args.exe}")
    print(f"imports: {len(rows)} symbols, {len({d for d, _n, _r in rows})} DLLs; console DLLs: {len(console_dlls)}")
    print(f"HLE: {len(modules)} module files, {len(ours)} exports; reference exports: {len(ref)}")
    print(f"time to parse: {time.time() - started:.1f}s")

    uncovered = [
        (dll, name, rva)
        for dll, name, rva in rows
        if dll.lower() in console_dlls
        and name.lower() not in ours
        and (dll.lower(), name.lower()) not in LOADER_SPECIAL
    ]
    print(f"\n== uncovered console imports: {len(uncovered)} ==")
    for dll, name, rva in uncovered:
        print(f"  {dll}!{name} iat_rva={rva:#x}")

    counts, imports_by_function, edges, functions = call_sites(pe, thunks)
    print(f"\n== console imports by static call sites (top {args.top}) ==")
    rows2 = [(counts[(dll, name)], dll, name) for dll, name, _rva in rows if dll.lower() in console_dlls]
    for count, dll, name in sorted(rows2, reverse=True)[: args.top]:
        state = "ours" if name.lower() in ours else "MISSING"
        print(f"  {count:6d}  {state:7s} {dll}!{name}")

    if args.boot:
        seen, reached = reachable(pe, imports_by_function, edges, functions)
        print(f"\n== direct-call reachability from entry and TLS callbacks ==")
        print(f"  functions in .pdata: {len(functions)}; reachable within 8 hops: {len(seen)}")
        for (dll, name), count in reached.most_common(args.top):
            print(f"  {count:4d} reachable callers  {dll}!{name}")

    if ref:
        found = dynamic_names(pe, ref, ours, console_dlls)
        print(f"\n== reference export names present as title strings, not in HLE: {len(found)} ==")
        for value, (rva, dlls) in sorted(found.items(), key=lambda item: item[1][0]):
            print(f"  {value:36s} {','.join(dlls):28s} string_rva={rva:#x}")
    print(f"\ntotal: {time.time() - started:.1f}s")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
