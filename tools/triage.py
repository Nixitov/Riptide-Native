#!/usr/bin/env python3
"""Turn a loader log into a compact, honest one-page verdict."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

BEHAVIOR_RE = re.compile(r"^BEHAVIOR call #(\d+) (\S+) hr=0x([0-9a-fA-F]+)")
STREAM_RE = re.compile(
    r"^D3D12-STREAM after close: lists=(\d+).*?calls=(\d+) draws=(\d+) "
    r"dispatches=(\d+) copies=(\d+)"
)
REMOVAL_RE = re.compile(r"^DEVICE-REMOVED(?:-TRANSITION)?\s+first=(true|false)\b")
REMOVAL_FIELD_RE = re.compile(r"(\w+)=(\S+)")
BREAKPOINT_RE = re.compile(
    r"^BREAKPOINT rip=(0x[0-9a-fA-F]+)(?:\s+(\S+))?"
)
MISSING_RE = re.compile(r"^MISSING-D3D12\s+(.+?)\s+from\s+(\S+)\s+->\s+(\S+)")
MISSING_CALL_RE = re.compile(
    r"^MISSING-CALL\s+([^!\s]+)!(\S+)\s+from\s+(\S+)\s+->\s+(\S+)"
)
REBUILD_RE = re.compile(r"^SHADER-REBUILD\b")
FENCE_RE = re.compile(r"^FENCE-ORACLE\b")
CPP_THROW_RE = re.compile(r"^CPP-THROW\b")
CPP_THROW_START_RE = re.compile(
    r"^CPP-THROW #(\d+) at=(\S+) magic=(0x[0-9a-fA-F]+) "
    r"object=(0x[0-9a-fA-F]+) throw_info=(0x[0-9a-fA-F]+)"
)
CPP_THROW_TYPE_RE = re.compile(r"^CPP-THROW type=(.*?) pretty=(.*?) image=(.*)$")
CPP_THROW_WORDS_RE = re.compile(r"^CPP-THROW words=\[(.*?)\] first_module=(.*)$")
CPP_THROW_COM_ERROR_RE = re.compile(r"^CPP-THROW com_error hr=(0x[0-9a-fA-F]+)$")
CPP_THROW_SYSTEM_ERROR_RE = re.compile(
    r"^CPP-THROW system_error message=(.*?) code=(.*?) category=(.*)$"
)
CPP_THROW_SCALAR_RE = re.compile(r"^CPP-THROW scalar=(0x[0-9a-fA-F]+)$")
CPP_THROW_FRAME_RE = re.compile(r"^CPP-THROW frame (\d+) (\S+)$")
# HLE call/record prefixes. Startup and shutdown summaries (D3D12-QUEUE
# created, D3D12-STREAM, D3D12-DEVICE core=/mode=) and watch diagnostics are
# not call events; D3D12-DEVICE QueryInterface/unknown are runtime calls. The
# breakpoint VEH also prints a dump_behavior() block of BEHAVIOR lines;
# analyse() marks that block and excludes it so a terminal int3 is not hidden
# by its own diagnostics.
HLE_EVENT_RE = re.compile(
    r"^(?:"
    r"BEHAVIOR call #\d+ "
    r"|MISSING-(?:D3D12|CALL|EXPORT|QAPI|GAMEINPUT|DSTORAGE)\b"
    r"|D3D12-(?!"
    r"QUEUE created\b|STREAM\b|DEBUG\b|VTABLE\b|INFOQUEUE\b|DEVICE (?:core=|mode=)"
    r")[A-Z0-9-]+\b"
    r"|NATIVE-(?:BIND|ROOT)\b"
    r"|CBV-[A-Z0-9-]+\b"
    r"|XMEM-[A-Z0-9-]+\b"
    r"|XG-[A-Z0-9-]+\b"
    r"|SHADER-(?:TRANSLATED|PREPARE|VERIFY)\b"
    r")"
)

WATCH_EVENT_RE = re.compile(r"^RESOURCE-WATCH (pending|armed|released|deferred|probe)\b")
WATCH_SAMPLE_RE = re.compile(r"^RESOURCE-WATCH ((?:interval|frame)=[^ ]*)(?: (.*))?$")
WATCH_REQUEST_RE = re.compile(
    r"^D3D12-RESOURCE request va=(0x[0-9a-fA-F]+) dimension=1 width=([0-9]+)(?= |$)"
)
WATCH_DESCRIPTOR_RE = re.compile(
    r"^DESC-(INDEX-MAX watch|HEAP-TAIL watch|HEAP-TAIL unbacked) "
    r"va=(0x[0-9a-fA-F]+) bytes=([0-9]+)(?= |$).*?(?: watched=(true|false)(?= |$)|$)"
)
WATCH_BACKING_RE = re.compile(
    r"^D3D12-RESOURCE backing va=(0x[0-9a-fA-F]+) .*? "
    r"watch=(true|false) watch_bytes=([0-9]+)(?= |$)"
)
WATCH_COUNTERS = set(
    "watched cpu_read_pages cpu_write_pages read_bytes write_bytes tail_read_pages "
    "tail_write_pages uploads upload_bytes copybacks copyback_bytes maps gpu_writes failures page"
    .split()
)
WATCH_LABELS = {"copyback_reason", "first_touch"}
OBSERVATION_FIELDS = ("cpu_read_pages", "cpu_write_pages", "failures")
PAGE = 4096


def parse_hr(text: str) -> str:
    return f"0x{int(text, 16) & 0xFFFFFFFF:08x}"


def parse_debug_option(text: str):
    """Read a Rust ``Option<String>`` debug value, or return the raw text."""
    text = text.strip()
    if text == "None":
        return None
    match = re.fullmatch(r'Some\("(.*)"\)', text, re.DOTALL)
    if match:
        return match.group(1).replace('\\"', '"').replace("\\\\", "\\")
    match = re.fullmatch(r"Some\((.*)\)", text, re.DOTALL)
    if match:
        return match.group(1)
    return text


def cpp_throw_payload(line: str):
    if match := CPP_THROW_COM_ERROR_RE.match(line):
        return {"kind": "com_error", "hr": parse_hr(match.group(1))}
    if match := CPP_THROW_SYSTEM_ERROR_RE.match(line):
        return {
            "kind": "system_error",
            "message": parse_debug_option(match.group(1)),
            "code": parse_debug_option(match.group(2)),
            "category": parse_debug_option(match.group(3)),
        }
    if match := CPP_THROW_SCALAR_RE.match(line):
        return {"kind": "scalar", "value": f"0x{int(match.group(1), 16):x}"}
    return None


def breakpoint_text(breakpoint):
    if breakpoint["offset"]:
        return f"{breakpoint['module']}+{breakpoint['offset']}"
    return breakpoint["module"]


def new_cpp_throw(line_no: int):
    return {
        "line": line_no,
        "last_line": line_no,
        "index": None,
        "at": None,
        "magic": None,
        "object": None,
        "throw_info": None,
        "type": None,
        "pretty": None,
        "image": None,
        "words": [],
        "first_module": None,
        "payload": None,
        "frames": [],
    }


def watch_range(va, size):
    base = int(va, 16)
    start = base // PAGE * PAGE
    end = (base + int(size) + PAGE - 1) // PAGE * PAGE
    return start, end - start


def watch_fields(text, numeric, labels=()):
    fields = {}
    for token in text.split():
        name, _, value = token.partition("=")
        if name in fields:
            raise ValueError(f"duplicate {name}")
        if name in numeric and re.fullmatch(r"[0-9]+", value):
            fields[name] = int(value)
        elif name in labels and value:
            fields[name] = value
        else:
            raise ValueError(f"invalid field {token!r}")
    return fields


def analyse_watches(lines):
    # Ranges use the guarded (page-aligned) VA and size, not a heap's logical end.
    ranges = {}
    probes = set()
    active = set()
    zero = set()
    aggregates = []
    unaccounted = False
    unaccounted_ranges = set()

    def mark_armed(key, states):
        if "armed" in states and key not in active:
            states.add("conflict")
        states.discard("pending")
        active.add(key)
        states.add("armed")

    for line_no, line in enumerate(lines, 1):
        try:
            if match := WATCH_SAMPLE_RE.match(line):
                context, text = match.groups()
                if not re.fullmatch(r"interval=[0-9]+s|frame=[0-9]+", context):
                    raise ValueError(f"invalid resource-watch context {context!r}")
                fields = watch_fields(text or "", WATCH_COUNTERS, WATCH_LABELS)
                watched = fields["watched"]
                aggregates.append({"line": line_no, "context": context, **fields})
                # These are snapshots across all active watches, including descriptors.
                # Never subtract counters or allocate a nonzero total to any range.
                zero.difference_update(active)
                if watched != len(active) or (
                    watched == 0 and any(fields.get(k, 0) for k in OBSERVATION_FIELDS)
                ):
                    unaccounted = True
                    unaccounted_ranges.update(ranges)
                elif all(fields.get(k) == 0 for k in OBSERVATION_FIELDS):
                    zero.update(active)
            elif match := WATCH_EVENT_RE.match(line):
                event = match[1]
                va = re.match(r" va=(0x[0-9a-fA-F]+)(?: |$)", line[match.end():])
                if va is None:
                    raise ValueError(f"{event} is missing a valid va")
                if event == "probe":
                    probes.add(int(va[1], 16))
                    continue
                fields = watch_fields(
                    line[match.end() + va.end():].split(" (", 1)[0],
                    {"bytes", "requested", "guarded", "read_pages", "write_pages", "failures"},
                    {"protect"},
                )
                size = fields["requested" if event == "deferred" else "bytes"]
                key = watch_range(va[1], size)
                if not size or event == "armed" and (
                    fields.get("requested", size) != size or fields["guarded"] != size
                ):
                    raise ValueError(f"inconsistent {event} range")
                states = ranges.setdefault(key, set())
                if event == "armed":
                    if "armed" in states:
                        states.add("conflict")
                    mark_armed(key, states)
                elif event == "released":
                    if key not in active:
                        states.add("conflict")
                    active.discard(key)
                    zero.discard(key)
                    if all(fields[k] == 0 for k in ("read_pages", "write_pages", "failures")):
                        zero.add(key)
                else:
                    if event == "pending" and "armed" in states:
                        states.add("conflict")
                    states.add(event)
            elif match := WATCH_REQUEST_RE.match(line):
                if int(match[2]):
                    ranges.setdefault(watch_range(match[1], match[2]), set()).add("resource")
            elif match := WATCH_BACKING_RE.match(line):
                key = watch_range(match[1], match[3])
                states = ranges.setdefault(key, set())
                states.add("resource")
                if match[2] == "true":
                    mark_armed(key, states)
                else:
                    states.add("deferred")
            elif match := WATCH_DESCRIPTOR_RE.match(line):
                key = watch_range(match[2], match[3])
                states = ranges.setdefault(key, set())
                states.add("descriptor")
                if match[4] == "true":
                    mark_armed(key, states)
                elif match[4] == "false" or match[1] == "HEAP-TAIL unbacked":
                    states.add("not-watched")
                else:
                    raise ValueError("descriptor watch is missing a valid watched status")
        except KeyError as exc:
            raise ValueError(f"line {line_no}: missing {exc.args[0]} in resource-watch record") from exc
        except ValueError as exc:
            raise ValueError(f"line {line_no}: {exc}") from exc

    armed_bases = {base for (base, _), states in ranges.items() if "armed" in states}

    def classify(key, states):
        if "conflict" in states or {"resource", "descriptor"} <= states:
            return "unknown"
        if "armed" in states:
            if key in zero and "not-watched" not in states:
                return "armed-with-observed-zero"
        elif "pending" in states:
            if key not in unaccounted_ranges and key[0] not in armed_bases and "not-watched" not in states:
                return "pending-only"
        elif "not-watched" in states or (
            key not in unaccounted_ranges and "deferred" not in states
            and key[0] not in probes and key[0] not in armed_bases
        ):
            return "absent"
        return "unknown"

    rows = [
        {"va": f"0x{base:x}", "bytes": size, "state": classify((base, size), states)}
        for (base, size), states in sorted(ranges.items())
    ]
    known_bases = {base for base, _ in ranges}
    rows.extend(
        {"va": f"0x{base:x}", "bytes": None, "state": "unknown"}
        for base in sorted(probes - known_bases)
    )
    return {"ranges": rows, "aggregates": aggregates, "unaccounted": unaccounted}


def analyse(lines):
    behaviors = []
    removals = []
    missing = []
    missing_calls = []
    breakpoints = []
    devices = []
    queues = []
    fences = []
    pso_objects = 0
    pso_failed = 0
    rebuilds = 0
    stream = None
    shader_verify = []
    cpp_throws = []
    hle_lines = []
    behavior_dump = False

    for line_no, raw in enumerate(lines, 1):
        line = raw.rstrip("\r\n")
        if line.startswith("BEHAVIOR null_descriptors="):
            behavior_dump = True
        if behavior_dump:
            if line.startswith("BEHAVIOR"):
                continue
            behavior_dump = False
        if HLE_EVENT_RE.match(line):
            hle_lines.append({"line": line_no, "text": line})
        match = CPP_THROW_START_RE.match(line)
        if match:
            record = new_cpp_throw(line_no)
            record.update(
                {
                    "index": int(match.group(1)),
                    "at": match.group(2),
                    "magic": match.group(3).lower(),
                    "object": match.group(4).lower(),
                    "throw_info": match.group(5).lower(),
                }
            )
            cpp_throws.append(record)
            continue
        if CPP_THROW_RE.match(line):
            if not cpp_throws:
                cpp_throws.append(new_cpp_throw(line_no))
            record = cpp_throws[-1]
            record["last_line"] = line_no
            if match := CPP_THROW_TYPE_RE.match(line):
                record["type"] = parse_debug_option(match.group(1))
                record["pretty"] = parse_debug_option(match.group(2))
                record["image"] = parse_debug_option(match.group(3))
            elif match := CPP_THROW_WORDS_RE.match(line):
                record["words"] = [
                    word.strip().lower() for word in match.group(1).split(",") if word.strip()
                ]
                record["first_module"] = parse_debug_option(match.group(2))
            elif match := CPP_THROW_FRAME_RE.match(line):
                record["frames"].append(
                    {"index": int(match.group(1)), "image": match.group(2)}
                )
            elif payload := cpp_throw_payload(line):
                record["payload"] = payload
            continue
        match = BEHAVIOR_RE.match(line)
        if match:
            behaviors.append(
                {
                    "line": line_no,
                    "call": int(match.group(1)),
                    "method": match.group(2),
                    "hr": parse_hr(match.group(3)),
                }
            )
            continue
        match = STREAM_RE.match(line)
        if match:
            stream = {
                "lists": int(match.group(1)),
                "calls": int(match.group(2)),
                "draws": int(match.group(3)),
                "dispatches": int(match.group(4)),
                "copies": int(match.group(5)),
            }
            continue
        match = REMOVAL_RE.match(line)
        if match:
            fields = dict(REMOVAL_FIELD_RE.findall(line[match.end():]))
            label = fields.get("label")
            reason_text = fields.get("reason") or fields.get("after")
            if label is None or reason_text is None:
                continue
            removals.append(
                {
                    "line": line_no,
                    "first": match.group(1) == "true",
                    "kind": (
                        "transition"
                        if line.startswith("DEVICE-REMOVED-TRANSITION")
                        else "observation"
                    ),
                    "label": label,
                    "reason": parse_hr(reason_text),
                }
            )
            continue
        match = BREAKPOINT_RE.match(line)
        if match:
            described = match.group(2) or ""
            module_offset = re.match(r"^(\S+)\+0x([0-9a-fA-F]+)$", described)
            if module_offset:
                module = module_offset.group(1)
                offset = f"0x{int(module_offset.group(2), 16):x}"
            else:
                # boot::describe() returns bare hex when RIP is outside the
                # mapped title modules; keep that raw value rather than dropping
                # the breakpoint.
                module = described or "unknown"
                offset = ""
            breakpoints.append(
                {
                    "line": line_no,
                    "rip": match.group(1),
                    "module": module,
                    "offset": offset,
                }
            )
            continue
        match = MISSING_RE.match(line)
        if match:
            missing.append(
                {
                    "line": line_no,
                    "call": match.group(1),
                    "from": match.group(2),
                    "result": match.group(3),
                }
            )
            continue
        match = MISSING_CALL_RE.match(line)
        if match:
            call = f"{match.group(1)}!{match.group(2)}"
            missing_calls.append(
                {
                    "line": line_no,
                    "call": call,
                    "from": match.group(3),
                    "result": match.group(4),
                }
            )
            continue
        if line.startswith("D3D12-DEVICE"):
            devices.append(line)
        elif line.startswith("D3D12-QUEUE"):
            queues.append(line)
        elif line.startswith("D3D12-PSO"):
            if " failed" in line:
                pso_failed += 1
            elif " object=" in line:
                pso_objects += 1
        elif REBUILD_RE.match(line):
            rebuilds += 1
        elif FENCE_RE.match(line):
            fences.append(line)
        elif line.startswith("SHADER-VERIFY"):
            shader_verify.append(line)

    first = next((removal for removal in removals if removal["first"]), None)
    if first is not None:
        earlier = [call for call in behaviors if call["line"] < first["line"]][-5:]
    else:
        earlier = []
    nonzero = [call for call in behaviors if call["hr"] != "0x00000000"]
    nonzero_counts = {}
    for call in nonzero:
        key = (call["method"], call["hr"])
        nonzero_counts[key] = nonzero_counts.get(key, 0) + 1

    def is_notimpl(result: str) -> bool:
        if result.upper() == "E_NOTIMPL":
            return True
        try:
            return parse_hr(result) == "0x80004001"
        except ValueError:
            return False

    exception = breakpoints[0] if breakpoints else None
    downstream = None
    if first is not None:
        later = [
            {
                "line": item["line"],
                "kind": "MISSING-CALL",
                "call": item["call"],
                "result": item["result"],
            }
            for item in missing_calls
            if item["line"] > first["line"]
        ]
        later += [
            {
                "line": item["line"],
                "kind": "MISSING-D3D12",
                "call": item["call"],
                "result": item["result"],
            }
            for item in missing
            if item["line"] > first["line"]
        ]
        later += [
            {
                "line": call["line"],
                "kind": "BEHAVIOR",
                "call": call["method"],
                "result": call["hr"],
            }
            for call in nonzero
            if call["line"] > first["line"]
        ]
        if later:
            downstream = min(later, key=lambda item: item["line"])

    last_throw = cpp_throws[-1] if cpp_throws else None
    last_breakpoint = breakpoints[-1] if breakpoints else None
    last_hle = hle_lines[-1] if hle_lines else None

    def last_hle_before(line_no):
        return next(
            (item for item in reversed(hle_lines) if item["line"] < line_no),
            None,
        )

    last_event = max(
        [item["line"] for item in (last_hle, last_breakpoint) if item is not None]
        + ([last_throw["last_line"]] if last_throw is not None else [])
        or [0]
    )
    terminal = None
    if last_throw is not None and last_throw["last_line"] == last_event:
        terminal = {
            "kind": (last_throw["payload"] or {}).get("kind", "throw"),
            "line": last_throw["line"],
            "throw": last_throw,
            "payload": last_throw["payload"],
            "terminate": (
                last_breakpoint
                if last_breakpoint is not None
                and last_breakpoint["line"] > last_throw["last_line"]
                else None
            ),
            "last_hle": last_hle_before(last_throw["line"]),
        }
    elif last_breakpoint is not None and last_breakpoint["line"] == last_event:
        before = last_hle_before(last_breakpoint["line"])
        throw_after_hle = (
            last_throw
            if last_throw is not None
            and last_throw["line"] > (before["line"] if before is not None else 0)
            else None
        )
        if throw_after_hle is not None:
            terminal = {
                "kind": (throw_after_hle["payload"] or {}).get("kind", "throw"),
                "line": throw_after_hle["line"],
                "throw": throw_after_hle,
                "payload": throw_after_hle["payload"],
                "terminate": last_breakpoint,
                "last_hle": before,
            }
        else:
            terminal = {
                "kind": "terminate",
                "line": last_breakpoint["line"],
                "throw": None,
                "payload": None,
                "terminate": last_breakpoint,
                "last_hle": before,
            }

    if first is not None:
        if exception is not None and exception["line"] > first["line"]:
            verdict = "assert-after-removal"
        else:
            verdict = "device-removed"
    elif terminal is not None and terminal["throw"] is not None:
        payload = terminal["throw"]["payload"] or {}
        if payload.get("kind") == "com_error":
            verdict = f"CPP-THROW com_error hr={payload['hr']}"
        elif payload.get("kind") == "scalar":
            verdict = f"CPP-THROW scalar {payload['value']}"
        elif payload:
            verdict = f"CPP-THROW {payload['kind']}"
        else:
            verdict = "CPP-THROW"
        verdict += (
            f" after {terminal['last_hle']['text']}"
            if terminal["last_hle"] is not None
            else " after last HLE: not present"
        )
    elif missing_calls:
        verdict = "E_NOTIMPL wall" if any(is_notimpl(item["result"]) for item in missing_calls) else "MISSING-CALL wall"
    elif any(item["result"] == "E_NOTIMPL" for item in missing) or any(
        call["hr"] == "0x80004001" for call in behaviors
    ):
        verdict = "E_NOTIMPL wall"
    elif terminal is not None and terminal["kind"] == "terminate":
        terminate = terminal["terminate"]
        verdict = (
            f"CPP-THROW terminate at={breakpoint_text(terminate)} "
            f"rip={terminate['rip']}"
        )
        verdict += (
            f" after {terminal['last_hle']['text']}"
            if terminal["last_hle"] is not None
            else " after last HLE: not present"
        )
    elif exception is None and pso_objects:
        verdict = "clean-stop"
    else:
        verdict = "unknown"

    return {
        "run": {
            "devices": devices,
            "queues": queues,
            "pso_objects": pso_objects,
            "pso_failed": pso_failed,
            "rebuilds": rebuilds,
            "stream": stream,
            "fence_oracle": fences,
            "shader_verify": shader_verify,
        },
        "first_removal": (
            {
                **first,
                "calls_before": earlier,
            }
            if first is not None
            else None
        ),
        "last_calls": behaviors[-10:],
        "nonzero_hresults": [
            {"method": method, "hr": hr, "count": count}
            for (method, hr), count in sorted(
                nonzero_counts.items(), key=lambda item: (-item[1], item[0][0], item[0][1])
            )
        ],
        "exception": exception,
        "missing_calls": missing_calls,
        "cpp_throw": {"records": cpp_throws, "terminal": terminal},
        "downstream": downstream,
        "verdict": verdict,
    }


def render_text(report):
    lines = []
    run = report["run"]
    if not run["pso_objects"] and not run["devices"] and not run["queues"] and run["stream"] is None:
        lines.append("run: not present")
    else:
        lines.append(f"run: devices={len(run['devices'])} queues={len(run['queues'])}")
        lines.append(
            f"  PSO objects={run['pso_objects']} failed={run['pso_failed']} rebuilds={run['rebuilds']}"
        )
        if run["stream"] is None:
            lines.append("  stream: not present")
        else:
            stream = run["stream"]
            lines.append(
                "  stream: lists={lists} calls={calls} draws={draws} "
                "dispatches={dispatches} copies={copies}".format(**stream)
            )
        if run["shader_verify"]:
            lines.append(f"  shader-verify: {len(run['shader_verify'])} line(s)")
        if run["fence_oracle"]:
            lines.append(f"  fence-oracle: {len(run['fence_oracle'])} line(s)")

    removal = report["first_removal"]
    if removal is None:
        lines.append("first removal: not present")
    else:
        lines.append(
            f"first removal: line={removal['line']} label={removal['label']} "
            f"reason={removal['reason']}"
        )
        if removal["calls_before"]:
            lines.append("  calls before:")
            for call in removal["calls_before"]:
                lines.append(f"    #{call['call']} {call['method']} {call['hr']}")
        else:
            lines.append("  calls before: not present")

    if not report["last_calls"]:
        lines.append("last calls: not present")
    else:
        lines.append("last calls:")
        for call in report["last_calls"]:
            lines.append(f"  #{call['call']} {call['method']} {call['hr']}")

    if not report["nonzero_hresults"]:
        lines.append("non-zero HRESULTs: not present")
    else:
        lines.append("non-zero HRESULTs:")
        for item in report["nonzero_hresults"]:
            lines.append(f"  {item['method']} {item['hr']} x{item['count']}")

    if report["missing_calls"]:
        lines.append("missing calls:")
        for item in report["missing_calls"]:
            lines.append(f"  {item['call']} from {item['from']} -> {item['result']}")

    exception = report["exception"]
    if exception is None:
        lines.append("exception: not present")
    elif exception["offset"]:
        lines.append(
            f"exception: rip={exception['rip']} {exception['module']}+{exception['offset']}"
        )
    else:
        lines.append(f"exception: rip={exception['rip']} {exception['module']}")

    cpp_throw = report.get("cpp_throw") or {}
    records = cpp_throw.get("records") or []
    terminal = cpp_throw.get("terminal")
    if records or (
        terminal is not None and str(report.get("verdict", "")).startswith("CPP-THROW")
    ):
        if records:
            latest = records[-1]
            lines.append(
                f"cpp-throw: type={latest.get('type') or 'unknown'} "
                f"image={latest.get('image') or 'unknown'} "
                f"frames={len(latest.get('frames') or [])}"
            )
        else:
            lines.append("cpp-throw: not present")
        if terminal is not None:
            terminate = terminal.get("terminate")
            if terminate is not None:
                lines.append(
                    f"  terminate: int3 rip={terminate['rip']} "
                    f"{breakpoint_text(terminate)}"
                )
            last_hle = terminal.get("last_hle")
            if last_hle is not None:
                lines.append(f"  last HLE: {last_hle['text']}")
            else:
                lines.append("  last HLE: not present")

    downstream = report.get("downstream")
    if downstream is not None and report.get("first_removal") is not None:
        lines.append(
            f"downstream: {downstream['kind']} {downstream['call']} -> "
            f"{downstream['result']} at line {downstream['line']} "
            "(after the removal, so it is a consequence)"
        )
        lines.append(
            f"verdict: {report['verdict']} (the later {downstream['call']} "
            "miss is downstream)"
        )
    else:
        lines.append(f"verdict: {report['verdict']}")
    return "\n".join(lines)


def render_watches(report):
    rows, aggregates = report["ranges"], report["aggregates"]
    lines = ["resource watches:" if rows or report["unaccounted"] else "resource watches: absent"]
    for row in rows:
        size = row["bytes"] if row["bytes"] is not None else "unknown"
        lines.append(f"  va={row['va']} bytes={size}: {row['state']}")
    if report["unaccounted"]:
        lines.append("  unmatched watch counts: unknown")
    lines.append("resource-watch aggregates (all active watches, including descriptors):")
    for sample in aggregates:
        fields = " ".join(
            f"{key}={value}" for key, value in sample.items() if key not in {"line", "context"}
        )
        lines.append(f"  line={sample['line']} {sample['context']} {fields}")
    if not aggregates:
        lines.append("  not present")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", nargs="?", help="loader log; stdin when omitted")
    parser.add_argument("--json", action="store_true", help="emit JSON instead of text")
    parser.add_argument("--resource-watch", action="store_true", help="classify resource-watch evidence")
    args = parser.parse_args()

    try:
        if args.path:
            lines = Path(args.path).read_text(encoding="utf-8").splitlines()
        else:
            lines = sys.stdin.read().splitlines()
    except OSError as exc:
        print(f"triage: {exc}", file=sys.stderr)
        return 2
    except UnicodeError as exc:
        if not args.resource_watch:
            raise
        print(f"triage: {exc}", file=sys.stderr)
        return 2

    if args.resource_watch:
        try:
            report = analyse_watches(lines)
        except ValueError as exc:
            print(f"triage: {exc}", file=sys.stderr)
            return 2
        print(json.dumps(report, indent=2, sort_keys=True) if args.json else render_watches(report))
        return 0

    report = analyse(lines)
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(render_text(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
