#!/usr/bin/env python3
"""Read-only analysis of an XMem JSONL trace.

The trace has both a record "kind" and an XMem argument "kind". A naive
json.loads() keeps the argument and silently drops every call whose argument is
called kind - including every XMemVirtualAlloc and VirtualFree. This tool keys
on the presence of "fn" instead.

Usage: python tools/analyze_xmem_trace.py <trace.jsonl>
"""
import collections
import json
import sys


def load(path):
    run = None
    calls = []
    with open(path, "r", encoding="utf-8") as handle:
        for line in handle:
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if "fn" in obj:
                calls.append(obj)
            elif "schema" in obj and "layer" in obj:
                run = obj
    return run, calls


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__.strip())
        return 2
    run, calls = load(sys.argv[1])
    print("== run ==")
    for key in ("date", "layer", "build_sha256", "title_sha256", "profile", "console", "title_id"):
        print(f"{key}: {run.get(key)}")
    print("calls:", len(calls), "frames:", min(c["frame"] for c in calls), "..", max(c["frame"] for c in calls))
    print("frame 0 calls:", sum(1 for c in calls if c["frame"] == 0))

    print("\n== calls by function ==")
    for fn, n in collections.Counter(c["fn"] for c in calls).most_common():
        print(f"{fn}: {n}")

    print("\n== frame 0 calls by function ==")
    for fn, n in collections.Counter(c["fn"] for c in calls if c["frame"] == 0).most_common():
        print(f"{fn}: {n}")

    print("\n== D3D12ConfigureVirtualMemoryX ==")
    for c in calls:
        if c["fn"] == "D3D12ConfigureVirtualMemoryX":
            print({k: c.get(k) for k in ("seq", "frame", "flags", "page_table_pages", "preserved_bytes", "lowest", "highest", "hresult")})

    print("\n== XMemVirtualAlloc ==")
    for c in calls:
        if c["fn"] == "XMemVirtualAlloc":
            print({k: c.get(k) for k in ("seq", "frame", "base", "size", "kind", "flags", "protect", "at")})

    print("\n== XMemAllocatePhysicalPages ==")
    for c in calls:
        if c["fn"] == "XMemAllocatePhysicalPages":
            pages = c.get("pages") or []
            print({k: c.get(k) for k in ("seq", "frame", "flags")}, "pages:", len(pages), "first:", pages[:2], "last:", pages[-2:])

    print("\n== frees ==")
    for fn in ("XMemFree", "XMemFreePhysicalPages", "VirtualFree"):
        cs = [c for c in calls if c["fn"] == fn]
        print(f"{fn}: {len(cs)}")
        for c in cs[:6]:
            print({k: c.get(k) for k in ("seq", "frame", "address", "size", "kind", "return")})

    single = [
        c for c in calls
        if c["fn"] == "XMemMapPhysicalPages" and c["frame"] > 0 and c.get("n") == 1
        and c["pages"] is not None
    ]
    rows = [(c["seq"], c["frame"], int(c["address"], 0), c["pages"][0]) for c in single]
    print("\n== single-page maps ==")
    print("count:", len(rows), "frames:", collections.Counter(r[1] for r in rows).most_common(5))
    if rows:
        addrs = [r[2] for r in rows]
        ordered = sorted(set(addrs))
        print("virtual set:", hex(min(addrs)), "..", hex(max(addrs)), "unique:", len(set(addrs)))
        print("call order ascending:", all(a <= b for a, b in zip(addrs, addrs[1:])))
        print("set contiguous by 0x10000:", all(b - a == 0x10000 for a, b in zip(ordered, ordered[1:])))
        print("virtual bytes:", (max(addrs) - min(addrs) + 0x10000), "MiB:", (max(addrs) - min(addrs) + 0x10000) / (1 << 20))
        pages = [r[3] for r in rows]
        unique = sorted(set(pages))
        print("physical pages: unique", len(unique), "range", unique[0], "..", unique[-1],
              "contiguous by 16:", all(b - a == 16 for a, b in zip(unique, unique[1:])))
        print("physical span MiB:", (unique[-1] - unique[0] + 16) * 4096 / (1 << 20))
        print("page-number repeats:", len(pages) - len(unique))
        print("reuse distribution:", dict(sorted(collections.Counter(collections.Counter(pages).values()).items())))

        period = len(unique)
        print("\n== mapping chunks of the unique-page count ==")
        for k in range(0, len(rows), period):
            chunk = pages[k:k + period]
            if len(chunk) < period:
                print(f"chunk {k // period}: partial {len(chunk)} maps, {len(set(chunk))} unique")
                break
            print(f"chunk {k // period}: {len(chunk)} maps, {len(set(chunk))} unique, "
                  f"same sequence as chunk 0: {chunk == pages[:period]}")

    scatter = [c for c in calls if c["fn"] == "XMemMapPhysicalPagesScatter"]
    nonzero = sum(1 for c in scatter for p in (c.get("pages") or []) if p)
    zero = sum(
        len(c.get("addresses") or []) if "pages" in c and c["pages"] is None
        else sum(1 for p in (c.get("pages") or []) if not p)
        for c in scatter
    )
    print("\n== scatter maps ==")
    print("count:", len(scatter), "frame0:", sum(1 for c in scatter if c["frame"] == 0),
          "nonzero entries:", nonzero, "zero/unmap entries:", zero)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
