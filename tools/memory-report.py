#!/usr/bin/env python3
"""Check an N6 JSONL memory report or the synthetic example in its plan."""

import argparse
import json
from pathlib import Path
import re
import sys


PLAN = Path(__file__).resolve().parents[1] / "docs/plans/N6-memory-report.md"
SYNTHETIC = "SYNTHETIC - NOT A MEASUREMENT"
SENTINEL = "not produced: needs "
RESOURCES = ("physical_pages", "alias_pages", "staging_bytes", "shader_directory_entries")

SOURCE_FIELDS = {
    "profile": str,
    "hardware_status": str,
    "peak_rss_bytes": int,
    "gpu_local_bytes": int,
    **{f"{resource}_{suffix}": int for resource in RESOURCES for suffix in ("budget", "measured")},
    "directory_entries_total": int,
    "directory_mapped_pages": int,
    "directory_holes": int,
    "directory_aliases": int,
    "directory_write_to_status": str,
}
FIELDS = {
    "schema_version": int,
    "record_type": str,
    "run_id": str,
    "git_sha": str,
    "worktree_dirty": bool,
    "toolchain_rustc": str,
    "toolchain_cargo": str,
    **SOURCE_FIELDS,
    "memory_usage_fields_charged": list,
}
# MemoryBudget in crates/riptide-mem/src/budget.rs.
PROFILE_CAPS = {
    "Default": (2**64 - 1,) * 4,
    "LowMemory": ((7 << 30) // (64 << 10), 1 << 18, 256 << 20, 1 << 21),
}
DIRECTORY_ENTRIES = 1 << 21  # riptide_mem::MAX_PAGE_INDEX
HARDWARE_STATUSES = {"target-12gb-card", "real-8gb-non-rebar", "capped-card-proxy", "other"}
ENUM_FIELDS = {
    "hardware_status": HARDWARE_STATUSES,
    "directory_write_to_status": {"ok", "error"},
}


def _check_fields(row, error):
    """Return only typed, available fields for the measurement checks."""
    fields = {}
    for field in sorted(row.keys() - FIELDS.keys()):
        error("wrong_field_type", f"unknown field {field!r}")
    for field, kind in FIELDS.items():
        if field not in row:
            error("missing_required_field", field)
            continue
        value = row[field]
        if isinstance(value, str) and value.startswith("not produced"):
            if value.startswith(SENTINEL) and value[len(SENTINEL):].strip():
                if row.get("record_type") == "measurement":
                    error("not_produced_measurement_value", field)
                if field in SOURCE_FIELDS:
                    continue
            error("wrong_field_type", f"{field}: invalid or disallowed sentinel")
        elif type(value) is not kind or (kind is str and not value.strip()):
            label = "non-blank string" if kind is str else kind.__name__
            error("wrong_field_type", f"{field}: expected {label}")
        elif kind is int and field != "schema_version" and value < 0:
            error("wrong_field_type", f"{field}: expected a non-negative integer")
        elif kind is list and any(type(item) is not str or not item.strip() for item in value):
            error("wrong_field_type", f"{field}: expected an array of non-blank strings")
        elif field == "schema_version" and value != 1:
            error("wrong_field_type", "schema_version: expected integer 1")
        elif field == "record_type" and value not in ("measurement", SYNTHETIC):
            error("wrong_field_type", f"record_type: expected 'measurement' or {SYNTHETIC!r}")
        elif (row.get("record_type") == SYNTHETIC and field in ENUM_FIELDS
              and value not in ENUM_FIELDS[field] | {"synthetic"}):
            # The plan example demonstrates this placeholder in both enum fields.
            options = ", ".join(sorted(ENUM_FIELDS[field] | {"synthetic"}))
            error("wrong_field_type", f"{field}: expected one of: {options}")
        else:
            fields[field] = value
    return fields


def _check_measurement(fields, error):
    profile = fields.get("profile")
    caps = PROFILE_CAPS.get(profile)
    if profile is not None and caps is None:
        error("unknown_profile", "profile must be 'Default' or 'LowMemory'")
    for idx, resource in enumerate(RESOURCES):
        budget = fields.get(f"{resource}_budget")
        measured = fields.get(f"{resource}_measured")
        if budget is not None and caps is not None and budget != caps[idx]:
            error("budget_profile_mismatch", f"{resource}_budget: expected {caps[idx]} for {profile}")
        if budget is not None and measured is not None and measured > budget:
            error("usage_over_budget", f"{resource}_measured ({measured}) exceeds its budget ({budget})")

    charged = fields.get("memory_usage_fields_charged")
    if charged is not None and sorted(charged) != sorted(RESOURCES):
        error("charged_fields_mismatch", f"expected exactly: {', '.join(RESOURCES)}")
    total = fields.get("directory_entries_total")
    mapped = fields.get("directory_mapped_pages")
    holes = fields.get("directory_holes")
    if total is not None:
        if total != DIRECTORY_ENTRIES:
            error("directory_count_mismatch", f"directory_entries_total must equal {DIRECTORY_ENTRIES}")
        if mapped is not None and holes is not None and mapped + holes != total:
            error("directory_count_mismatch", "mapped pages + holes must equal directory_entries_total")
    aliases = fields.get("directory_aliases")
    measured_aliases = fields.get("alias_pages_measured")
    if aliases is not None and measured_aliases is not None and aliases != measured_aliases:
        error("directory_count_mismatch", "directory_aliases must equal alias_pages_measured")
    if mapped is not None and aliases is not None:
        if mapped == 0 and aliases != 0:
            error("directory_count_mismatch", "directory_aliases must be zero when directory_mapped_pages is zero")
        elif mapped > 0 and aliases >= mapped:
            error("directory_count_mismatch", "directory_aliases must be fewer than directory_mapped_pages")
    measured_entries = fields.get("shader_directory_entries_measured")
    if (fields.get("directory_write_to_status") == "ok" and total is not None
            and measured_entries is not None and measured_entries < total):
        error("directory_count_mismatch",
              "shader_directory_entries_measured must cover directory_entries_total after a successful write")

    if fields.get("directory_write_to_status") != "ok":
        error("directory_write_to_failed", "directory_write_to_status must be 'ok'")
    if "peak_rss_bytes" not in fields:
        error("peak_rss_not_produced", "need a sampled peak_rss_bytes value")
    if "gpu_local_bytes" not in fields:
        error("gpu_local_bytes_not_produced", "need a live gpu_local_bytes value")
    if fields.get("hardware_status") not in HARDWARE_STATUSES:
        error("hardware_status_missing", f"expected one of: {', '.join(sorted(HARDWARE_STATUSES))}")


def _reject_constant(value):
    raise ValueError(f"{value} is not a JSON value")


def _plan_example():
    text = PLAN.read_text(encoding="utf-8")
    block = re.search(r"^```json[ \t]*\n(.*?)^```[ \t]*$", text, re.M | re.S)
    if not block or not block[1].strip():
        raise ValueError("missing synthetic JSON example")
    return enumerate(block[1].split("\n"), text.count("\n", 0, block.start(1)) + 1)


def _check_lines(lines, source, *, plan_example=False):
    failures = []
    seen_ids = {}
    measurements = synthetic = 0
    for number, line in lines:
        def error(rule, detail):
            failures.append(f"{source}:{number}: {rule}: {detail}")

        try:
            if isinstance(line, bytes):
                line = line.decode("utf-8")
            if not line.strip(" \t\r\n"):
                continue
            row = json.loads(line, parse_constant=_reject_constant)
        except (ValueError, RecursionError) as exc:
            error("invalid_json", str(exc))
            continue
        if not isinstance(row, dict):
            error("expected_object", "expected one JSON object")
            continue
        fields = _check_fields(row, error)
        if "run_id" in fields:
            run_id = fields["run_id"]
            first = seen_ids.setdefault(run_id, number)
            if first != number:
                error("duplicate_run_id", f"{run_id!r} first appears on line {first}")
        if fields.get("record_type") == SYNTHETIC:
            synthetic += 1
        else:
            if plan_example:
                error("synthetic_not_measurement", f"plan example must be marked {SYNTHETIC!r}")
            if fields.get("record_type") == "measurement":
                measurements += 1
                _check_measurement(fields, error)
    return failures, measurements, synthetic


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", metavar="FILE", nargs="?", type=Path,
                        help="JSONL file (default: the plan's synthetic example)")
    parser.add_argument("--allow-empty", action="store_true",
                        help="allow a supplied JSONL file with no rows")
    args = parser.parse_args()
    try:
        if args.file is None:
            failures, measurements, synthetic = _check_lines(_plan_example(), PLAN, plan_example=True)
        else:
            with args.file.open("rb") as stream:
                failures, measurements, synthetic = _check_lines(enumerate(stream, 1), args.file)
    except OSError as exc:
        parser.exit(1, f"{exc}\n")
    except ValueError as exc:
        parser.exit(1, f"{PLAN}:1: invalid_json: {exc}\n")

    if failures:
        print(*failures, sep="\n", file=sys.stderr)
        return 1
    if args.file is not None and not args.allow_empty and not (measurements or synthetic):
        parser.exit(1, f"{args.file}:1: no_rows: expected at least one JSONL row\n")
    print(f"rows: {measurements + synthetic}; measurement rows: {measurements}; "
          f"synthetic rows: {synthetic} (not evidence)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
