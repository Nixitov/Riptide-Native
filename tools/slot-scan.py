#!/usr/bin/env python3
"""Static console-slot call-site census.

Decodes the .pdata function ranges and counts `call qword ptr [reg + disp]`
instructions by displacement. Console vtable slots are displacements, so this
recovers slot call sites and caller RVAs without launching the title.

It cannot tell which object a register holds. A displacement that is 8-aligned
and inside the loader's 160-slot console vtable range is reported as a candidate
slot; every other indirect call displacement is reported as ambiguous and is
never assigned a slot.

`--all` ranks every candidate slot and joins it to the loader vtables:
implemented, named missing, or not in table. `--table` emits the markdown table
(and `--all` emits it too). The three anchors 0x1c8=57, 0x2b0=86 and 0x470=142
are always shown.

Usage:
    python tools/slot-scan.py --exe <title.exe> [--slot 0x1c8 ...] [--top 15]
    python tools/slot-scan.py --all --top 40 <title.exe>
"""
from __future__ import annotations

import argparse
import collections
import re
import struct
import sys
from pathlib import Path

import pefile

try:
    import capstone
except ImportError:  # pragma: no cover
    capstone = None

DEFAULT_SLOTS = (0x1C8, 0x2B0, 0x470, 0x160, 0x218, 0x1F0)
CONSOLE_SLOT_COUNT = 160
ANCHORS = (0x1C8, 0x2B0, 0x470)
DEFAULT_LOADER = (
    Path(__file__).resolve().parent.parent
    / "crates"
    / "riptide-loader"
    / "src"
    / "hle"
    / "d3d12_xs.rs"
)
# Names the loader comments do not spell out. These are console method names
# from the evidence, not game data.
KNOWN_SLOT_NAMES = {
    41: "CreateCommandSignature",
    86: "CreateStream",
}

CALL_OPERAND = re.compile(r"\[([^\]]+)\]")
STACK_BASES = {"rip", "rsp", "rbp"}


def call_operand(op_str: str) -> tuple[str, int | None] | None:
    """Return the memory operand text and displacement, or None for a register call."""
    match = CALL_OPERAND.search(op_str)
    if not match:
        return None
    inner = " ".join(match.group(1).split())
    parts = re.fullmatch(
        r"([a-z0-9]+)(?:\s*([+-])\s*(0x[0-9a-f]+|\d+))?", inner
    )
    if not parts:
        return inner, None
    base, sign, value = parts.groups()
    if base in STACK_BASES or base.startswith("0x") or base.isdigit():
        return inner, None
    if value is None:
        return inner, 0
    displacement = int(value, 0)
    return inner, displacement if sign == "+" else -displacement


SUCCESS_MARKERS = (
    "S_OK",
    "stream_pipeline",
    "finish_resource",
    "host_method",
    "host_vtable",
    "prepare_with_state",
    "create_root_signature",
    "host_release",
    "let status =",
    "let hr =",
    "let result =",
)


def is_char_literal(text: str, index: int) -> bool:
    """Tell `'a'` and `'\\n'` from lifetimes such as `'static`."""
    if text[index] != "'" or index + 2 >= len(text):
        return False
    if text[index + 1] == "\\":
        return True
    return text[index + 2] == "'"


def rust_function_bodies(text: str) -> dict[str, str]:
    """Return `fn name` bodies by balancing braces, with strings and comments skipped."""
    bodies: dict[str, str] = {}
    for match in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(", text):
        name = match.group(1)
        line_start = text.rfind("\n", 0, match.start()) + 1
        prefix = text[line_start:match.start()]
        if "//" in prefix or prefix.lstrip().startswith("*"):
            continue
        brace = text.find("{", match.end())
        if brace < 0:
            continue
        depth = 0
        index = brace
        in_line_comment = False
        in_block_comment = False
        in_string = False
        in_char = False
        escaped = False
        while index < len(text):
            char = text[index]
            following = text[index + 1] if index + 1 < len(text) else ""
            if in_line_comment:
                if char == "\n":
                    in_line_comment = False
            elif in_block_comment:
                if char == "*" and following == "/":
                    in_block_comment = False
                    index += 1
            elif in_string:
                if escaped:
                    escaped = False
                elif char == "\\":
                    escaped = True
                elif char == '"':
                    in_string = False
            elif in_char:
                if escaped:
                    escaped = False
                elif char == "\\":
                    escaped = True
                elif char == "'":
                    in_char = False
            elif char == "/" and following == "/":
                in_line_comment = True
                index += 1
            elif char == "/" and following == "*":
                in_block_comment = True
                index += 1
            elif char == '"':
                in_string = True
            elif char == "'" and is_char_literal(text, index):
                in_char = True
            elif char == "{":
                depth += 1
            elif char == "}":
                depth -= 1
                if depth == 0:
                    bodies.setdefault(name, text[brace + 1:index])
                    break
            index += 1
    return bodies


def slot_names(text: str) -> dict[int, str]:
    r"""Read `Console [device] slot N ... \`Method\`` names from source comments."""
    names: dict[int, str] = {}
    for line in text.splitlines():
        match = re.search(r"Console (?:device )?slot (\d+)\b(.*)", line)
        if not match:
            continue
        slot = int(match.group(1))
        method = re.search(r"`([A-Za-z_][A-Za-z0-9_]*)`", match.group(2))
        if method:
            names.setdefault(slot, method.group(1))
    for slot, name in KNOWN_SLOT_NAMES.items():
        names.setdefault(slot, name)
    return names


def module_constants(text: str) -> dict[str, dict[str, int]]:
    """Read `pub const NAME: usize = N;` inside `pub mod NAME { ... }` blocks."""
    modules: dict[str, dict[str, int]] = {}
    for match in re.finditer(r"pub mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{", text):
        depth = 1
        start = match.end()
        index = start
        while index < len(text) and depth:
            if text[index] == "{":
                depth += 1
            elif text[index] == "}":
                depth -= 1
            index += 1
        modules[match.group(1)] = {
            name: int(value)
            for name, value in re.findall(
                r"pub const\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*usize\s*=\s*(\d+)\s*;",
                text[start:index],
            )
        }
    return modules


def loader_slots(path: Path) -> dict[int, dict[str, object]]:
    """Parse every loader vtable into one status row per displacement slot."""
    text = path.read_text(encoding="utf-8", errors="replace")
    bodies = rust_function_bodies(text)
    names = slot_names(text)
    macro_labels = {
        name: label
        for name, label in re.findall(
            r'missing_[a-z_]+!\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*,\s*"([^"]+)"',
            text,
            re.S,
        )
    }
    constants = {
        name: int(value)
        for name, value in re.findall(
            r"const\s+([A-Za-z_][A-Za-z0-9_]*)\s*:\s*usize\s*=\s*(\d+)\s*;", text
        )
    }
    modules = module_constants(text)

    tables: dict[str, dict[int, str]] = {}
    for function, body in bodies.items():
        if not function.endswith(("_vtable", "_table")) or "table[" not in body:
            continue
        object_name = function.removesuffix("_vtable").removesuffix("_table")
        assigned: dict[int, str] = {}
        for raw_slot, handler in re.findall(
            r"table\[([^\]]+)\]\s*=\s*([A-Za-z_][A-Za-z0-9_]*)", body
        ):
            raw_slot = raw_slot.strip()
            if re.fullmatch(r"\d+", raw_slot):
                slot = int(raw_slot)
            elif re.fullmatch(r"0x[0-9a-fA-F]+", raw_slot):
                slot = int(raw_slot, 16)
            elif raw_slot in constants:
                slot = constants[raw_slot]
            elif raw_slot.startswith("pc::") and "::" in raw_slot:
                module, name = raw_slot[4:].split("::", 1)
                slot = modules.get(module, {}).get(name, -1)
            else:
                slot = -1
            if 0 <= slot < CONSOLE_SLOT_COUNT:
                assigned[slot] = handler
        if assigned:
            tables[object_name] = assigned

    rows: dict[int, dict[str, list[dict[str, str]]]] = collections.defaultdict(list)
    for object_name, assigned in tables.items():
        for slot, handler in assigned.items():
            body = bodies.get(handler, "")
            if handler in macro_labels:
                status = "named missing"
                method = macro_labels[handler]
            elif "note_missing" in body and not any(
                marker in body for marker in SUCCESS_MARKERS
            ):
                status = "named missing"
                method = names.get(slot, handler)
            else:
                status = "implemented"
                method = names.get(slot, handler)
            rows[slot].append({"status": status, "object": object_name, "method": method})

    table_priority = {"device": 0, "list": 1}
    merged: dict[int, dict[str, object]] = {}
    for slot, entries in rows.items():
        chosen = min(
            entries,
            key=lambda entry: (table_priority.get(str(entry["object"]), 2), str(entry["object"])),
        )
        merged[slot] = {
            "status": chosen["status"],
            "object": chosen["object"],
            "method": chosen["method"],
            "tables": entries,
        }
    for slot, method in names.items():
        merged.setdefault(
            slot,
            {"status": "named missing", "object": "-", "method": method, "tables": []},
        )
    return merged


def markdown_table(
    candidates: dict[int, dict[str, object]], top: int
) -> str:
    ranked = sorted(candidates.items(), key=lambda item: (-item[1]["count"], item[0]))
    rank = {slot: index + 1 for index, (slot, _row) in enumerate(ranked)}
    selected = [slot for slot, _row in ranked[:top]]
    for anchor in ANCHORS:
        slot = anchor // 8
        if slot not in selected:
            selected.append(slot)
    selected.sort(key=lambda slot: (-candidates[slot]["count"], slot))

    lines = [
        "| rank | slot | displacement | call sites | loader status | loader table | method | top caller RVAs |",
        "| ---: | ---: | ---: | ---: | --- | --- | --- | --- |",
    ]
    for slot in selected:
        row = candidates[slot]
        callers = ", ".join(hex(address) for address in row["callers"][:4]) or "-"
        lines.append(
            f"| {rank[slot]} | {slot} | {slot * 8:#x} | {row['count']} | "
            f"{row['status']} | {row['object']} | {row['method']} | {callers} |"
        )
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("exe", nargs="?", metavar="exe", help="user-supplied title PE")
    parser.add_argument("--exe", dest="exe_option", help="user-supplied title PE")
    parser.add_argument("--slot", action="append", default=[], help="hex displacement, repeatable")
    parser.add_argument("--top", type=int, default=12)
    parser.add_argument("--all", action="store_true", help="rank every console slot candidate")
    parser.add_argument("--table", action="store_true", help="emit the markdown table")
    parser.add_argument(
        "--loader",
        default=str(DEFAULT_LOADER),
        help="loader source with the console device vtable (default: %(default)s)",
    )
    args = parser.parse_args()
    exe = args.exe_option or args.exe
    if not exe:
        parser.error("a title PE is required (positional or --exe)")
    if args.top < 1:
        parser.error("--top must be at least 1")
    if capstone is None:
        print("capstone is required", file=sys.stderr)
        return 2

    pe = pefile.PE(exe, fast_load=True)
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
    ambiguous = collections.Counter()
    ambiguous_samples = collections.defaultdict(list)
    for begin, end in functions:
        for ins in decoder.disasm(text[begin - base:end - base], begin):
            if ins.mnemonic != "call":
                continue
            parsed = call_operand(ins.op_str)
            if parsed is None:
                continue
            operand, displacement = parsed
            if displacement is None:
                ambiguous[f"[{operand}]"] += 1
                if len(ambiguous_samples[f"[{operand}]"]) < 4:
                    ambiguous_samples[f"[{operand}]"].append(ins.address)
                continue
            counts[displacement] += 1
            if len(samples[displacement]) < 4:
                samples[displacement].append(ins.address)

    if not (args.all or args.table):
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

    try:
        loader = loader_slots(Path(args.loader))
    except OSError as error:
        print(f"loader source unavailable: {error}", file=sys.stderr)
        return 2

    candidates: dict[int, dict[str, object]] = {}
    for displacement, count in counts.items():
        slot = displacement // 8
        if displacement % 8 == 0 and 0 <= slot < CONSOLE_SLOT_COUNT:
            status_row = loader.get(
                slot, {"status": "not in table", "object": "-", "method": "-"}
            )
            candidates[slot] = {
                "count": count,
                "callers": samples[displacement],
                "status": status_row["status"],
                "object": status_row["object"],
                "method": status_row["method"],
            }
        else:
            label = f"{displacement:#x}"
            ambiguous[label] += count
            for address in samples[displacement][:4]:
                if len(ambiguous_samples[label]) < 4:
                    ambiguous_samples[label].append(address)

    for anchor in ANCHORS:
        slot = anchor // 8
        if slot not in candidates:
            status_row = loader.get(
                slot, {"status": "not in table", "object": "-", "method": "-"}
            )
            candidates[slot] = {
                "count": 0,
                "callers": [],
                "status": status_row["status"],
                "object": status_row["object"],
                "method": status_row["method"],
            }

    status_counts = collections.Counter(row["status"] for row in candidates.values())
    print(
        f"loader: {len(loader)} vtable slots joined from {args.loader}\n"
        "anchors: 0x1c8=57, 0x2b0=86, 0x470=142\n"
        f"console slots: {len(candidates)} candidates; "
        f"slot status: implemented={status_counts['implemented']} "
        f"named missing={status_counts['named missing']} "
        f"not in table={status_counts['not in table']}"
    )
    print(
        f"ambiguous: {len(ambiguous)} displacements "
        "(not an 8-aligned console slot, or a stack/RIP/indexed operand; no slot guessed)"
    )
    for label, count in ambiguous.most_common(5):
        print(
            f"  {count:5d}  {label}  "
            f"callers={[hex(x) for x in ambiguous_samples[label]]}"
        )
    print()
    print(markdown_table(candidates, args.top))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
