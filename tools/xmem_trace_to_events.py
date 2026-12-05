#!/usr/bin/env python3
"""Convert external XMem JSONL to replay events on stdout (Python 3 stdlib only).

Usage: python3 tools/xmem_trace_to_events.py <trace.jsonl> > <events-file>
Format: seq frame fn key=value..., with comma-separated arrays and '-' for
empty arrays. See docs/evidence/2026-12-02/2026-12-02-xmem-replay.md.
"""

import argparse
import json
import sys


FIELDS = {
    "XMemVirtualAlloc": ("at", "size", "kind", "flags"),
    "VirtualFree": ("address", "size", "kind", "return"),
    "XMemAllocatePhysicalPages": ("pages",),
    "XMemFreePhysicalPages": ("pages",),
    "XMemMapPhysicalPages": ("address", "n", "pages"),
    "XMemMapPhysicalPagesScatter": ("addresses", "n", "pages"),
    "XMemAlloc": (),
    "XMemFree": (),
    "XMemGetWorkingSetStatistics": (),
    "D3D12ConfigureVirtualMemoryX": ("page_table_pages",),
}

SCATTER_ALIASES = {
    "XMemScatterEmbeddedGPUMemory": "XMemMapPhysicalPagesScatter",
    "XMemSetDescriptorUpdateScatterInfo": "XMemMapPhysicalPagesScatter",
}


def number(value):
    if type(value) is str:
        value = int(value, 16 if value.lower().startswith("0x") else 10)
    if type(value) is not int or not 0 <= value < 2**64:
        raise ValueError(f"expected an unsigned 64-bit number, got {value!r}")
    return value


def array(values, *, null_entries=False):
    if not isinstance(values, list):
        raise ValueError("expected an array")
    return ",".join(
        str(0 if item is None and null_entries else number(item)) for item in values
    ) or "-"


def event(call):
    fn = SCATTER_ALIASES.get(call["fn"], call["fn"])
    fields = FIELDS[fn]
    values = {key: call.get(key) for key in fields}
    scatter = fn == "XMemMapPhysicalPagesScatter"
    if scatter:
        # Accept either spelling of the address array. Never infer a stride.
        addresses = call.get("addresses", call.get("address"))
        if not isinstance(addresses, list) or len(addresses) != number(call["n"]):
            raise ValueError("scatter n must match the address array length")
        values["addresses"] = addresses
        if "pages" in call and call["pages"] is None:
            values["pages"] = [0] * len(addresses)

    tokens = [str(number(call["seq"])), str(number(call["frame"])), fn]
    for key, value in values.items():
        if key == "pages" and fn == "XMemMapPhysicalPages" and call[key] is None:
            encoded = "null"
        elif key in ("pages", "addresses"):
            if key == "pages" and "n" in call:
                if not isinstance(value, list) or len(value) != number(call["n"]):
                    raise ValueError("n must match the page array length")
            encoded = array(value, null_entries=scatter and key == "pages")
        elif key == "at" and call[key] is None:
            encoded = "0"
        else:
            encoded = str(number(value))
        tokens.append(f"{key}={encoded}")
    return " ".join(tokens)


def convert(source, output):
    """Write events in input order; raise ValueError with the source line on bad input."""
    for line_number, line in enumerate(source, 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
            if not isinstance(record, dict):
                raise ValueError("expected a JSON object")
            if "fn" in record:
                print(event(record), file=output)
            elif "schema" in record and "layer" in record:
                # Run header, as recognized by analyze_xmem_trace.py.
                continue
            else:
                raise ValueError("missing fn")
        except (KeyError, TypeError, ValueError) as error:
            raise ValueError(f"trace line {line_number}: {error}") from error


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("trace")
    args = parser.parse_args()
    try:
        with open(args.trace, encoding="utf-8") as source:
            convert(source, sys.stdout)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
