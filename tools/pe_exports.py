#!/usr/bin/env python3
"""Read a PE's export table and print selected ordinals.

This is the offline check for the loader's runtime ordinal policy: the loader
reads the *loaded* module's export directory at run time; this tool proves what
the local Windows build says today. Never hardcode this table as truth.

Usage:
    python tools/pe_exports.py <dll> <ordinal> [<ordinal> ...]
"""
import hashlib
import sys

import pefile

import cli_utf8


def main() -> int:
    cli_utf8.configure_utf8_stdio()
    if len(sys.argv) < 3:
        print(__doc__.strip())
        return 2
    path = sys.argv[1]
    wanted = []
    for value in sys.argv[2:]:
        try:
            wanted.append(int(value, 0))
        except ValueError:
            print(f"invalid ordinal: {value}", file=sys.stderr)
            return 2

    pe = pefile.PE(path, fast_load=True)
    pe.parse_data_directories(
        directories=[pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_EXPORT"]]
    )
    export = getattr(pe, "DIRECTORY_ENTRY_EXPORT", None)
    if export is None:
        print(f"no export directory: {path}", file=sys.stderr)
        return 2
    name = export.name
    print(f"file: {path}")
    print(f"name: {name.decode(errors='replace') if isinstance(name, bytes) else name}")
    print(
        f"ordinal_base: {export.struct.Base} "
        f"functions: {export.struct.NumberOfFunctions} "
        f"names: {export.struct.NumberOfNames}"
    )
    print(f"timestamp: {export.struct.TimeDateStamp:#x}")
    print(f"sha256: {hashlib.sha256(open(path, 'rb').read()).hexdigest()}")
    symbols = {
        symbol.ordinal: (
            symbol.name.decode(errors="replace") if symbol.name else None
        )
        for symbol in export.symbols
    }
    for ordinal in wanted:
        print(f"  #{ordinal} -> {symbols.get(ordinal, '<not exported>')}")
    print(f"exported: {len(symbols)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
