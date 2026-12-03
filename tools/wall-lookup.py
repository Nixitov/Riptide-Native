#!/usr/bin/env python3
"""Name a wall from an offline loader log or wall report.

This is the lookup half of the wall-signature library. It reads text only; it does
not open the title and does not need a GPU. Signatures are extracted from
docs/evidence and keyed on the tuples the loader already prints:

    MISSING-CALL dll!symbol -> HRESULT
    MISSING-EXPORT dll!symbol from module+0xRVA
    DEVICE-REMOVED ... label=... before=... after=...
    BREAKPOINT ... module+0xRVA
    slot N (0xXXX)  N calls

Usage:
    python tools/wall-lookup.py <report-or-log>
    python tools/wall-lookup.py --self-test
    python tools/wall-lookup.py --scan docs/evidence

Exit code 0 when a signature matches, 1 when nothing matches.
"""
from __future__ import annotations

import argparse
import re

SIGNATURES = [
    {
        "id": "format-86-srv-detector",
        "name": "Device.CreateShaderResourceView on the format-86 stand-in",
        "requires": {
            "removed_label": "device.createshaderresourceview",
            "removed_after": "0x887a0001",
            "resource_format": "0x1c",
            "title_format": "0x56",
        },
        "next": "Bracket the remaining host calls per thread; the view is the detector, not the cause.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-native-wall-harness-removal-bracket.md",
    },
    {
        "id": "d3d12-virtual-memory",
        "name": "d3d12_xs!D3D12ConfigureVirtualMemoryX returned E_NOTIMPL",
        "requires": {"missing_dll": "d3d12_xs.dll", "missing_symbol": "D3D12ConfigureVirtualMemoryX"},
        "next": "Implement the configuration from GetSystemInfo; no device is created here.",
        "evidence": "docs/evidence/2026-12-02/2026-12-02-loader-live-1.md",
    },
    {
        "id": "xgameruntime-init",
        "name": "xgameruntime initialisation export is not HLE",
        "requires": {"text": "XGameRuntimeInitialize"},
        "next": "Add XGameRuntimeInitialize/Uninitialize beside the six existing runtime exports.",
        "evidence": "docs/evidence/2026-12-02/2026-12-02-loader-live-3.md",
    },
    {
        "id": "device-slot-57-graphics-pso",
        "name": "Device slot 57 (0x1c8) CreateGraphicsPipelineStateX",
        "requires": {"slot": "57"},
        "next": "Decode 0x1c8 and create one host graphics PSO; do not batch the 10,241 calls.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-native-draw-phase-menu.md",
        "phrases": ["0x1c8"],
    },
    {
        "id": "device-slot-142-pipeline-setter",
        "name": "Device slot 142 (0x470) console pipeline setter, argument -1",
        "requires": {"slot": "142"},
        "next": "Map the title PSO wrapper to the registered host PSO before binding.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-native-pipeline-slot-142-and-removal-detector.md",
        "phrases": ["0x470"],
    },
    {
        "id": "list-slot-44-not-pipeline",
        "name": "List slot 44 is the state-block setter, not SetPipelineState",
        "requires": {"slot": "44"},
        "next": "Keep slot 44 as a probe; look for slot 25 or slot 142 for the pipeline.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-native-pipeline-slot-142-and-removal-detector.md",
        "phrases": ["0x160"],
    },
    {
        "id": "device-slot-86-stream",
        "name": "Device slot 86 (0x2b0) written pipeline stream",
        "requires": {"slot": "86"},
        "next": "Read the fixed-function state from the written stream; it is not a PSO bind.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-native-pso86-written-stream.md",
        "phrases": ["0x2b0"],
    },
    {
        "id": "breakpoint-19f4f58",
        "name": "Title init assert at +0x19f4f58",
        "requires": {"breakpoint": "19f4f58"},
        "next": "Name the device or resource call that returned the bad value before the assert.",
        "evidence": "docs/evidence/2026-12-02/2026-12-02-loader-live-11.md",
    },
    {
        "id": "query-heap-missing",
        "name": "Missing CreateQueryHeap at +0x24840c5",
        "requires": {"text": "CreateQueryHeap"},
        "next": "Wire device slot 39 CreateQueryHeap; the AV is a missing heap, not a ring bug.",
        "evidence": "docs/evidence/2026-12-03/2026-12-03-query-heap-producer.md",
        "phrases": ["0x24840c5"],
    },
    {
        "id": "descriptor-heap-cap",
        "name": "Descriptor heap cap: title asks 1,245,184 slots",
        "requires": {"text": "DESC-HEAP-CAP"},
        "next": "Keep the host heap at 1,000,000 and copy named ranges on bind.",
        "evidence": "docs/evidence/2026-12-02/2026-12-02-loader-live-34.md",
    },
]


def parse(text):
    lowered = text.lower()
    state = {"text": lowered, "slots": set(), "breakpoints": set(), "missing": set()}
    for match in re.finditer(r"MISSING-(?:CALL|EXPORT)\s+([A-Za-z0-9_.]+)!([^\s]+)", text):
        state["missing"].add((match.group(1).lower(), match.group(2)))
    for match in re.finditer(r"slot\s*=?\s*(\d+)", lowered):
        state["slots"].add(match.group(1))
    for match in re.finditer(r"BREAKPOINT[^\n]*?(?:[+ ]0x|0x)([0-9a-f]{6,})", text):
        state["breakpoints"].add(match.group(1).lower())
    removed = {}
    for match in re.finditer(r"label=(\S+)", text):
        removed["label"] = match.group(1).lower()
    for key in ("before", "after", "resource_format", "title_format", "reason"):
        match = re.search(rf"\b{key}=(0x[0-9a-fA-F]+)", text)
        if match:
            removed[key] = match.group(1).lower()
    state["removed"] = removed
    return state


def matches(signature, state):
    required = signature["requires"]
    if "slot" in required and required["slot"] not in state["slots"]:
        return False
    if "missing_dll" in required:
        if not any(
            dll == required["missing_dll"].lower() and symbol == required["missing_symbol"]
            for dll, symbol in state["missing"]
        ):
            return False
    if "text" in required and required["text"].lower() not in state["text"]:
        return False
    for phrase in signature.get("phrases", []):
        if phrase.lower() not in state["text"]:
            return False
    if "breakpoint" in required:
        if not any(value.endswith(required["breakpoint"].lower()) for value in state["breakpoints"]):
            return False
    removed = state["removed"]
    for key in ("removed_label", "removed_after", "resource_format", "title_format", "reason"):
        if key in required:
            field = key.removeprefix("removed_")
            if removed.get(field) != required[key]:
                return False
    return True


def lookup(text):
    state = parse(text)
    hits = [signature for signature in SIGNATURES if matches(signature, state)]
    hits.sort(key=lambda signature: len(signature["requires"]) + len(signature.get("phrases", [])), reverse=True)
    return hits


def self_test():
    fixtures = [
        (
            "run-214 removal",
            "- first DEVICE-REMOVED: DEVICE-REMOVED-TRANSITION first=true "
            "label=Device.CreateShaderResourceView tid=21056 before=0x00000000 "
            "after=0x887a0001 (DXGI_ERROR_INVALID_CALL)\n"
            "resource_format=0x1c, title_format=0x56",
            "format-86-srv-detector",
        ),
        (
            "run-1 import",
            "MISSING-CALL d3d12_xs.dll!D3D12ConfigureVirtualMemoryX from "
            "game_scarlett_master.exe+0x1e1cfe5 -> 0x80004001",
            "d3d12-virtual-memory",
        ),
        (
            "run-160 slot table",
            "slot 57 (0x1c8)  10,241 calls   the UI graphics pipeline",
            "device-slot-57-graphics-pso",
        ),
    ]
    failed = 0
    for label, text, expected in fixtures:
        hits = lookup(text)
        ids = [hit["id"] for hit in hits]
        status = "ok" if expected in ids else "FAIL"
        print(f"{status:4s} {label}: expected {expected}, got {ids}")
        failed += expected not in ids
    return failed


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("path", nargs="?")
    parser.add_argument("--scan", help="scan a directory of .md evidence files and summarise matches")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--all", action="store_true", help="print every matching signature")
    args = parser.parse_args()
    if args.self_test:
        return 1 if self_test() else 0
    if args.scan:
        import glob
        import os

        files = glob.glob(os.path.join(args.scan, "**", "*.md"), recursive=True)
        by_id = {}
        multi = 0
        hit_files = 0
        for path in files:
            text = open(path, encoding="utf-8", errors="replace").read()
            hits = lookup(text)
            if hits:
                hit_files += 1
                if len(hits) > 1:
                    multi += 1
                for hit in hits:
                    by_id.setdefault(hit["id"], []).append(os.path.basename(path))
        print(f"scanned: {len(files)} files; matched: {hit_files}; ambiguous (2+): {multi}")
        for key, paths in sorted(by_id.items(), key=lambda item: -len(item[1])):
            print(f"  {len(paths):3d}  {key}")
        return 0
    if not args.path:
        parser.print_help()
        return 2
    text = open(args.path, encoding="utf-8", errors="replace").read()
    hits = lookup(text)
    if not hits:
        print("no wall signature matched")
        return 1
    if not args.all:
        hits = hits[:1]
    for hit in hits:
        print(f"wall: {hit['id']}")
        print(f"name: {hit['name']}")
        print(f"next: {hit['next']}")
        print(f"evidence: {hit['evidence']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
