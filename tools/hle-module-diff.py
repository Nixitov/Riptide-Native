#!/usr/bin/env python3
"""Compare the HLE module set with a reference translator's module set.

Reports reference modules whose DLLs our loader does not serve, with the title's
static import count per DLL and the reference export count. Names and counts only.

Usage:
    python tools/hle-module-diff.py --hle <dir> --ref <dir> --exe <title.exe>
"""
from __future__ import annotations

import argparse
import glob
import os
import re

import pefile

HOST_SHIM_FILES = {"files.rs", "kernel.rs"}


def parse_modules(directory, pattern):
    modules = {}
    for path in glob.glob(os.path.join(directory, "*.rs")):
        text = open(path, encoding="utf-8", errors="replace").read()
        match = re.search(r"dlls:\s*&\[([^\]]*)\]", text)
        if not match:
            continue
        dlls = [dll.lower() for dll in re.findall(r'"([^"]+)"', match.group(1))]
        names = re.findall(pattern, text)
        modules[os.path.basename(path)] = (dlls, names)
    return modules


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--hle", default=os.path.join("crates", "riptide-loader", "src", "hle"))
    parser.add_argument("--ref", required=True, help="reference victory-hle/src/modules")
    parser.add_argument("--exe", required=True, help="user-supplied title PE")
    parser.add_argument("--all", action="store_true", help="include host-forward shim modules")
    args = parser.parse_args()

    ours = parse_modules(args.hle, r'HleExport\s*\{\s*name:\s*"([^"]+)"')
    ref = parse_modules(args.ref, r"hle_export!\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)")
    ours_dlls = {dll for dlls, _names in ours.values() for dll in dlls}
    ours_names = {name.lower() for _dlls, names in ours.values() for name in names}

    pe = pefile.PE(args.exe, fast_load=True)
    pe.parse_data_directories(directories=[pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"]])
    imports = {}
    for entry in pe.DIRECTORY_ENTRY_IMPORT:
        dll = entry.dll.decode("utf-8", "replace").lower()
        imports[dll] = len(entry.imports)

    print(f"ours: {len(ours)} files, {len(ours_dlls)} DLLs, {len(ours_names)} exports")
    print(f"reference: {len(ref)} files")
    print("\n== reference modules with no DLL served by our HLE ==")
    total_imports = 0
    for name, (dlls, exports) in sorted(ref.items()):
        if not args.all and name in HOST_SHIM_FILES:
            continue
        pure = [dll for dll in dlls if dll in imports and dll not in ours_dlls]
        if not pure:
            continue
        count = sum(imports[dll] for dll in pure)
        total_imports += count
        absent = [export for export in exports if export.lower() not in ours_names]
        print(f"  {name:16s} imports={count:3d}  exports missing={len(absent):2d}/{len(exports):2d}  dlls={','.join(pure)}")
    print(f"\nstatic imports behind unserved reference families: {total_imports}")

    print("\n== reference exports damped by wildcard DLLs (informational) ==")
    for name, (dlls, exports) in sorted(ref.items()):
        if any("*" in dll for dll in dlls) and name not in HOST_SHIM_FILES:
            absent = [export for export in exports if export.lower() not in ours_names]
            print(f"  {name:16s} exports missing={len(absent):2d}/{len(exports):2d}  dlls={','.join(dlls)[:60]}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
