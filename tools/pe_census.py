#!/usr/bin/env python3
"""Read-only import/export census of a PE. Prints names only; copies no bytes.

Usage:
    python tools/pe_census.py <exe> [--full]

The default report is the memory/graphics-relevant surface plus counts. --full
adds every imported name, grouped by DLL. Evidence files should use the default.
"""
import sys

import pefile

import cli_utf8


def main() -> int:
    cli_utf8.configure_utf8_stdio()
    if len(sys.argv) < 2:
        print(__doc__.strip())
        return 2
    path = sys.argv[1]
    full = "--full" in sys.argv[2:]
    try:
        pe = pefile.PE(path, fast_load=False)
    except OSError:
        print(f"pe_census: cannot read {path}", file=sys.stderr)
        return 2
    except pefile.PEFormatError as exc:
        print(f"pe_census: not a PE (PEFormatError): {path}: {exc}", file=sys.stderr)
        return 2
    pe.parse_data_directories(
        directories=[
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_EXPORT"],
        ]
    )

    def symbols(entry):
        for imp in entry.imports:
            yield imp.name.decode("utf-8", "replace") if imp.name else f"ordinal:{imp.ordinal}"

    imports = {}
    for entry in getattr(pe, "DIRECTORY_ENTRY_IMPORT", []):
        imports.setdefault(entry.dll.decode("utf-8", "replace"), []).extend(symbols(entry))
    delay = {}
    for entry in getattr(pe, "DIRECTORY_ENTRY_DELAY_IMPORT", []):
        delay.setdefault(entry.dll.decode("utf-8", "replace"), []).extend(symbols(entry))

    print(f"file: {path}")
    print(f"machine: {pe.FILE_HEADER.Machine:#x}")
    print(f"image_base: {pe.OPTIONAL_HEADER.ImageBase:#x}")
    print(f"entry_rva: {pe.OPTIONAL_HEADER.AddressOfEntryPoint:#x}")
    print(f"sections: {pe.FILE_HEADER.NumberOfSections}")
    print(f"imported_dlls: {len(imports)}; delay_imported_dlls: {len(delay)}")
    print(f"imported_symbols: {sum(len(v) for v in imports.values())}")

    print("\n== memory-relevant imports ==")
    keywords = (
        "xmem", "virtual", "heap", "map", "commit", "decommit", "protect",
        "allocate", "free", "section", "placeholder", "working", "transfer",
    )
    for dll in sorted(imports, key=str.lower):
        hits = [n for n in imports[dll] if any(k in n.lower() for k in keywords)]
        if hits:
            print(f"\n[{dll}]")
            for name in sorted(hits, key=str.lower):
                print(f"  {name}")

    print("\n== xmem.dll imports ==")
    for dll in sorted(imports, key=str.lower):
        if "xmem" in dll.lower():
            print(f"[{dll}]")
            for name in sorted(imports[dll], key=str.lower):
                print(f"  {name}")

    print("\n== d3d12 / xg / bvh imports ==")
    for dll in sorted(imports, key=str.lower):
        if any(k in dll.lower() for k in ("d3d12", "xg_", "bvh")):
            print(f"[{dll}]")
            for name in sorted(imports[dll], key=str.lower):
                print(f"  {name}")

    print("\n== exports ==")
    exports = getattr(pe, "DIRECTORY_ENTRY_EXPORT", None)
    if exports:
        for sym in sorted(exports.symbols, key=lambda s: (s.name or b"")):
            name = sym.name.decode("utf-8", "replace") if sym.name else f"ordinal:{sym.ordinal}"
            print(f"  {name} rva={sym.address:#x}")
    else:
        print("  (none)")

    if full:
        print("\n== full import census ==")
        for dll in sorted(imports, key=str.lower):
            print(f"\n[{dll}]")
            for name in sorted(imports[dll], key=str.lower):
                print(f"  {name}")
    return 0

if __name__ == "__main__":
    raise SystemExit(main())
