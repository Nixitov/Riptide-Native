#!/usr/bin/env python3
"""Validate `frame_compare --json` reports against the visual-regression list.

Usage:
    python3 tools/capture-report.py --dir DIR [--list PATH]

Each report is one `<id>.compare.json` file in DIR. Reports validate the shape
of the JSON, the id against the list, and the per-report pass flag. The summary
is stable:

    compared: N
    exact: N
    within threshold: N
    over threshold: N
    missing: N

Exit 0 only when every listed pair has a report and none is over threshold.
Malformed reports, duplicate/unknown ids and a missing directory are errors.
"""

import argparse
import glob
import importlib.util
import json
import math
import os
import sys
import tomllib

import cli_utf8


DEFAULT_LIST = os.path.join(
    os.path.dirname(__file__), "..", "docs", "visual-regressions.toml"
)
SUFFIX = ".compare.json"


def _load_visual_regressions():
    path = os.path.join(os.path.dirname(__file__), "visual-regressions.py")
    spec = importlib.util.spec_from_file_location("visual_regressions", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


_VISUAL = _load_visual_regressions()


def load_regressions(path):
    """Load and validate the TOML list; raise ValueError with named errors."""
    try:
        with open(path, "rb") as fh:
            data = tomllib.load(fh)
    except OSError as exc:
        raise ValueError(f"cannot open list: {exc}") from exc
    except tomllib.TOMLDecodeError as exc:
        raise ValueError(f"TOML parse error in {path!r}: {exc}") from exc

    regressions = data.get("regression", [])
    if not isinstance(regressions, list):
        raise ValueError("expected [[regression]] tables at the top level")
    errors = _VISUAL.validate(regressions)
    if errors:
        raise ValueError("\n".join(errors))
    return regressions


def _is_int(value):
    return isinstance(value, int) and not isinstance(value, bool)


def _is_finite_number(value):
    return _is_int(value) or (isinstance(value, float) and math.isfinite(value))


def validate_report(payload, path):
    """Return a list of named shape errors for one decoded report."""
    if not isinstance(payload, dict):
        return [f"{path}: expected a JSON object"]

    errors = []
    width = payload.get("width")
    height = payload.get("height")
    for field, value in (("width", width), ("height", height)):
        if not _is_int(value) or value <= 0:
            errors.append(f"{path}: {field} must be a positive integer")
    for field in ("exact", "pass"):
        if not isinstance(payload.get(field), bool):
            errors.append(f"{path}: {field} must be a boolean")
    differing = payload.get("differing_pixels")
    if not _is_int(differing) or differing < 0:
        errors.append(f"{path}: differing_pixels must be a non-negative integer")
    psnr = payload.get("psnr_db")
    threshold = payload.get("threshold_db")
    psnr_is_finite = _is_finite_number(psnr)
    threshold_is_finite = _is_finite_number(threshold)
    if psnr is not None and not psnr_is_finite:
        errors.append(f"{path}: psnr_db must be a finite number or null")
    if threshold is not None and not threshold_is_finite:
        errors.append(f"{path}: threshold_db must be a finite number or null")

    bbox = payload.get("bbox")
    if bbox is not None:
        if (
            not isinstance(bbox, list)
            or len(bbox) != 4
            or not all(_is_int(value) for value in bbox)
        ):
            errors.append(f"{path}: bbox must be null or four integers")
        elif _is_int(width) and width > 0 and _is_int(height) and height > 0:
            x0, y0, x1, y1 = bbox
            if not 0 <= x0 <= x1 <= width:
                errors.append(
                    f"{path}: bbox must satisfy 0 <= x0 <= x1 <= width "
                    f"(got x0={x0}, x1={x1}, width={width})"
                )
            if not 0 <= y0 <= y1 <= height:
                errors.append(
                    f"{path}: bbox must satisfy 0 <= y0 <= y1 <= height "
                    f"(got y0={y0}, y1={y1}, height={height})"
                )

    if "id" in payload and not isinstance(payload["id"], str):
        errors.append(f"{path}: id must be a string when present")

    exact = payload.get("exact")
    passed = payload.get("pass")
    differing = payload.get("differing_pixels")
    if exact is True and differing not in (None, 0):
        errors.append(f"{path}: exact=true requires differing_pixels=0")
    if exact is True and passed is False:
        errors.append(f"{path}: exact=true requires pass=true")
    if exact is False and psnr is None:
        errors.append(f"{path}: psnr_db is required for non-exact reports")
    if exact is False and threshold is None and passed is True:
        errors.append(
            f"{path}: non-exact report with threshold_db=null requires pass=false"
        )
    if (
        exact is False
        and psnr_is_finite
        and threshold_is_finite
        and isinstance(passed, bool)
    ):
        # frame_compare writes PSNR rounded to six decimal places. Allow either
        # decision when the rounding interval touches the threshold.
        rounding_margin = 0.0000005
        consistent = (
            psnr + rounding_margin >= threshold
            if passed
            else psnr - rounding_margin < threshold
        )
        if not consistent:
            errors.append(f"{path}: pass must match psnr_db vs threshold_db")
    return errors


def report_id(payload, path):
    """Use the JSON id, or the `<id>` filename stem when it is omitted."""
    value = payload.get("id")
    if isinstance(value, str) and value.strip():
        return value
    return os.path.basename(path)[: -len(SUFFIX)]


def build_report(regressions, report_dir):
    """Return `(summary, missing_ids, errors)` for one report directory."""
    known = {entry["id"] for entry in regressions}
    summary = {
        "compared": 0,
        "exact": 0,
        "within": 0,
        "over": 0,
        "missing": 0,
    }
    errors = []
    seen = set()

    for path in sorted(glob.glob(os.path.join(report_dir, "*" + SUFFIX))):
        try:
            with open(path, "r", encoding="utf-8") as fh:
                payload = json.load(fh)
        except OSError as exc:
            errors.append(f"{path}: cannot read: {exc}")
            continue
        except json.JSONDecodeError as exc:
            errors.append(f"{path}: malformed JSON: {exc.msg}")
            continue

        shape_errors = validate_report(payload, path)
        if shape_errors:
            errors.extend(shape_errors)
            continue

        ident = report_id(payload, path)
        if not ident:
            errors.append(f"{path}: empty id")
            continue
        if ident not in known:
            errors.append(f"{path}: id {ident!r} is not in the regression list")
            continue
        if ident in seen:
            errors.append(f"{path}: duplicate report id {ident!r}")
            continue
        seen.add(ident)

        summary["compared"] += 1
        if payload["exact"]:
            summary["exact"] += 1
        elif payload["pass"]:
            summary["within"] += 1
        else:
            summary["over"] += 1

    missing = sorted(known - seen)
    summary["missing"] = len(missing)
    return summary, missing, errors


def format_summary(summary):
    return "\n".join(
        [
            f"compared: {summary['compared']}",
            f"exact: {summary['exact']}",
            f"within threshold: {summary['within']}",
            f"over threshold: {summary['over']}",
            f"missing: {summary['missing']}",
        ]
    )


def main():
    cli_utf8.configure_utf8_stdio(newline="\n")
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--dir",
        required=True,
        metavar="DIR",
        help="directory containing *.compare.json reports",
    )
    parser.add_argument(
        "--list",
        default=DEFAULT_LIST,
        metavar="PATH",
        help="path to the TOML regression list",
    )
    args = parser.parse_args()

    if not os.path.isdir(args.dir):
        print(f"not a directory: {args.dir}", file=sys.stderr)
        return 2
    try:
        regressions = load_regressions(args.list)
    except ValueError as exc:
        print(exc, file=sys.stderr)
        return 1

    summary, missing, errors = build_report(regressions, args.dir)
    for error in errors:
        print(error, file=sys.stderr)
    print(format_summary(summary))
    return 1 if errors or missing or summary["over"] else 0


if __name__ == "__main__":
    sys.exit(main())
