#!/usr/bin/env python3
"""Check an N5 JSONL measurement log or the synthetic example in its plan."""

import argparse
import json
from pathlib import Path
import re
import sys


PLAN = Path(__file__).resolve().parents[1] / "docs/plans/N5-measurement-log.md"
SYNTHETIC = "SYNTHETIC - NOT A MEASUREMENT"
SENTINEL = "not produced: needs "

SOURCE_FIELDS = {
    "renderer_path_id": str,
    "route_id": str,
    "scene_id": str,
    "time_of_day_note": str,
    "internal_resolution": str,
    "ray_tracing_enabled": bool,
    "present_interval_source": str,
    "sample_count": int,
    "p10_interval_ns": int,
    "p50_interval_ns": int,
    "p90_interval_ns": int,
    "max_interval_ns": int,
    "present_stats_line": str,
    "accepted_present_count": int,
    "native_present_probe_line": str,
    "translator_host_d3d12_calls": int,
    "translator_path_probe_line": str,
}
FIELDS = {
    "schema_version": int,
    "record_type": str,
    "run_id": str,
    "git_sha": str,
    "worktree_dirty": bool,
    "toolchain_rustc": str,
    "toolchain_cargo": str,
    "build_profile": str,
    **SOURCE_FIELDS,
    "interval_samples_ns": list,
}
# PresentSummary::Display in crates/riptide-render/src/present_stats.rs.
SUMMARY_FIELDS = {
    "intervals": "sample_count",
    "p10_ns": "p10_interval_ns",
    "p50_ns": "p50_interval_ns",
    "p90_ns": "p90_interval_ns",
    "max_ns": "max_interval_ns",
}
SUMMARY_LINE = re.compile(
    r"present_stats intervals=(?P<intervals>[0-9]+) min_ns=(?P<min_ns>[0-9]+) "
    r"p10_ns=(?P<p10_ns>[0-9]+) p50_ns=(?P<p50_ns>[0-9]+) "
    r"p90_ns=(?P<p90_ns>[0-9]+) max_ns=(?P<max_ns>[0-9]+) "
    r"mean_ns=(?P<mean_ns>[0-9]+) histogram=\[(?P<histogram>[0-9]+(?:,[0-9]+){5})\]"
)
HISTOGRAM_EDGES_NS = (8_000_000, 16_000_000, 20_000_000, 34_000_000, 50_000_000)


def _check_fields(row, error):
    """Return only typed, available fields for the measurement checks."""
    fields = {}
    for field in sorted(row.keys() - FIELDS.keys()):
        error("wrong_field_type", f"unknown field {field!r}")
    for field, kind in FIELDS.items():
        if field not in row:
            if field != "interval_samples_ns":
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
        elif kind is list and any(type(item) is not int for item in value):
            error("wrong_field_type", f"{field}: expected an array of integers")
        elif field == "schema_version" and value != 1:
            error("wrong_field_type", "schema_version: expected integer 1")
        elif field == "record_type" and value not in ("measurement", SYNTHETIC):
            error("wrong_field_type", f"record_type: expected 'measurement' or {SYNTHETIC!r}")
        else:
            fields[field] = value
    return fields


def _check_summary(fields, samples, error):
    line = fields.get("present_stats_line")
    if line is None:
        return
    match = SUMMARY_LINE.fullmatch(line)
    if match is None:
        error("present_summary_mismatch", "expected a PresentSummary display line")
        return

    # Compare against canonical decimal strings to avoid parsing enormous integers.
    for label, field in SUMMARY_FIELDS.items():
        if field in fields and match[label] != str(fields[field]):
            error("present_summary_mismatch", f"{label} does not match {field}")

    try:
        count = int(match["intervals"])
        minimum, p10, p50, p90, maximum, mean = (
            int(match[label]) for label in ("min_ns", "p10_ns", "p50_ns", "p90_ns", "max_ns", "mean_ns")
        )
        histogram = [int(bucket) for bucket in match["histogram"].split(",")]
    except ValueError:
        error("present_summary_mismatch", "invalid summary integer")
        return
    if not minimum <= p10 <= p50 <= p90 <= maximum or not minimum <= mean <= maximum:
        error("present_summary_mismatch", "inconsistent summary statistics")
    histogram_total = sum(histogram)
    if histogram_total != count:
        error("present_summary_mismatch", "histogram counts do not sum to intervals")
    check_mean = samples is None and count > 0 and histogram_total == count
    min_total = max_total = 0
    bucket_ranges = tuple(zip((0, *HISTOGRAM_EDGES_NS), (*HISTOGRAM_EDGES_NS, None)))
    for index, (bucket_count, (lower, upper)) in enumerate(zip(histogram, bucket_ranges)):
        if bucket_count == 0:
            continue
        first = max(minimum, lower)
        last = maximum if upper is None else min(maximum, upper - 1)
        if first > last:
            error(
                "present_summary_mismatch",
                f"occupied histogram bucket {index} has no integer ns value in min_ns..max_ns",
            )
            check_mean = False
        elif check_mean:
            min_total += bucket_count * first
            max_total += bucket_count * last
    if samples:
        expected_histogram = [0] * 6
        for interval in samples:
            bucket = sum(interval >= edge for edge in HISTOGRAM_EDGES_NS)
            expected_histogram[bucket] += 1
        expected = (min(samples), sum(samples) // len(samples), expected_histogram)
        if (minimum, mean, histogram) != expected:
            error(
                "present_summary_mismatch",
                "min_ns, mean_ns or histogram does not match interval_samples_ns",
            )
    else:
        for label, value in (("min_ns", minimum), ("max_ns", maximum)):
            bucket = sum(value >= edge for edge in HISTOGRAM_EDGES_NS)
            if histogram[bucket] == 0:
                error("present_summary_mismatch", f"{label} falls in empty histogram bucket {bucket}")
                check_mean = False
        if samples is None and count > 0 and histogram_total == count:
            for percentile, value in ((10, p10), (50, p50), (90, p90)):
                rank = (percentile * count + 99) // 100
                bucket = sum(value >= edge for edge in HISTOGRAM_EDGES_NS)
                before = sum(histogram[:bucket])
                if not before < rank <= before + histogram[bucket]:
                    error(
                        "present_summary_mismatch",
                        f"p{percentile}_ns does not match histogram rank {rank} in bucket {bucket}",
                    )
        # Bound the floored mean without fixing any sample to an extremum or rank.
        if check_mean and not min_total // count <= mean <= max_total // count:
            error("present_summary_mismatch", "mean_ns is outside histogram bounds")


def _check_measurement(fields, error):
    for field, expected, rule in (
        ("internal_resolution", "1440p", "resolution_not_1440p"),
        ("build_profile", "release", "build_profile_mismatch"),
        ("present_interval_source", "PresentFrame.submitted_at", "present_source_invalid"),
    ):
        if field in fields and fields[field] != expected:
            error(rule, f"{field}: expected {expected!r}")

    count = fields.get("sample_count")
    accepted = fields.get("accepted_present_count")
    percentiles = ("p10_interval_ns", "p50_interval_ns", "p90_interval_ns", "max_interval_ns")
    samples = fields.get("interval_samples_ns")
    if count is not None and count <= 0:
        error("no_present_intervals", "sample_count must be greater than zero")
    for field in ("sample_count", *percentiles):
        if field in fields and fields[field] < 0:
            error("negative_interval", f"{field} must not be negative")
    if samples is not None:
        for index, sample in enumerate(samples):
            if sample < 0:
                error("negative_interval", f"interval_samples_ns[{index}] must not be negative")
        if count is not None and len(samples) != count:
            error("interval_sample_count_mismatch", f"expected {count} samples, got {len(samples)}")
    if accepted is not None and count is not None and accepted != count + 1:
        error("present_count_mismatch", "accepted_present_count must equal sample_count + 1")

    values = [fields[field] for field in percentiles if field in fields]
    if values != sorted(values):
        error("percentile_order_error", "require p10 <= p50 <= p90 <= max")
    if samples:
        sorted_samples = sorted(samples)
        for field, percentile in zip(percentiles, (10, 50, 90, 100)):
            rank = (percentile * len(samples) + 99) // 100
            if field in fields and fields[field] != sorted_samples[rank - 1]:
                error("percentile_order_error", f"{field} does not match the nearest rank")
    _check_summary(fields, samples, error)

    if "native_present_probe_line" not in fields or accepted is None or accepted <= 0:
        error("present_probe_missing", "need a probe line and a positive accepted_present_count")
    if "translator_path_probe_line" not in fields or fields.get("translator_host_d3d12_calls") != 0:
        error("translator_path_probe_missing", "need a probe line and zero translator_host_d3d12_calls")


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


def _fps_view(lines):
    runs = []
    measurements = 0
    synthetic = 0
    for _, line in lines:
        try:
            if isinstance(line, bytes):
                line = line.decode("utf-8")
            if not line.strip(" \t\r\n"):
                continue
            row = json.loads(line, parse_constant=_reject_constant)
        except (ValueError, RecursionError):
            continue
        if not isinstance(row, dict):
            continue
        if row.get("record_type") == SYNTHETIC:
            synthetic += 1
            continue
        if row.get("record_type") != "measurement":
            continue
        measurements += 1
        rates = []
        missing = 0
        zero = 0
        samples = row.get("interval_samples_ns")
        if isinstance(samples, list):
            for interval in samples:
                if type(interval) is int and interval > 0:
                    rates.append(1_000_000_000 / interval)
                elif interval == 0:
                    zero += 1
                else:
                    missing += 1
        else:
            count = row.get("sample_count")
            if type(count) is int and count > 0:
                missing = count
        rates.sort()
        runs.append((row.get("run_id", "unknown"), rates, missing, zero))
    lines_out = [
        "fps view: derived, not canonical",
        f"measurement rows: {measurements}; synthetic rows: {synthetic} (not evidence)",
    ]
    def percentile(p):
        rank = (p * len(rates) + 99) // 100
        return rates[rank - 1]
    for run_id, rates, missing, zero in runs:
        lines_out.append(
            f"run {run_id}: samples: {len(rates)} valid; missing: {missing}; zero: {zero}"
        )
        if rates:
            lines_out.extend([
                f"  p10_rate_fps: {percentile(10):.3f} (slow side)",
                f"  p50_rate_fps: {percentile(50):.3f}",
                f"  max_rate_fps: {rates[-1]:.3f}",
            ])
        else:
            lines_out.extend([
                "  p10_rate_fps: unavailable",
                "  p50_rate_fps: unavailable",
                "  max_rate_fps: unavailable",
            ])
    return "\n".join(lines_out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", metavar="FILE", nargs="?", type=Path,
                        help="JSONL file (default: the plan's synthetic example)")
    parser.add_argument("--allow-empty", action="store_true",
                        help="allow a supplied JSONL file with no rows")
    parser.add_argument("--fps", action="store_true",
                        help="print the derived per-sample rate p10/p50/max view")
    args = parser.parse_args()
    try:
        if args.file is None:
            lines = list(_plan_example())
            source = PLAN
            plan_example = True
        else:
            with args.file.open("rb") as stream:
                lines = list(enumerate(stream, 1))
            source = args.file
            plan_example = False
        failures, measurements, synthetic = _check_lines(lines, source, plan_example=plan_example)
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
    if args.fps:
        print(_fps_view(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main())
