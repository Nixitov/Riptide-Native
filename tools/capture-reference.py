#!/usr/bin/env python3
"""Build a reference-capture manifest without putting images in the repository.

Usage:
    python3 tools/capture-reference.py --captures DIR --list PATH [--out PATH]

The TOML list is a sequence of [[capture]] tables. Paths are relative to the
capture root; absolute paths and `..` components are rejected. Every entry names
a reference image, an actual image, and a `frame_compare --json` report. The
manifest contains only paths, SHA-256 hashes, byte sizes, dimensions and the
comparison result. Image bytes never leave the capture root.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import sys
import tomllib
from pathlib import Path

SCHEMA = 1
MODES = ("exact", "psnr")


def _text(entry: dict, field: str) -> str:
    value = entry.get(field)
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"capture.{field} must be a non-empty string")
    return value


def _number(value, field: str, *, positive: bool = False) -> float:
    if not isinstance(value, (int, float)) or isinstance(value, bool):
        raise ValueError(f"{field} must be a number")
    if not math.isfinite(value):
        raise ValueError(f"{field} must be finite")
    if positive and value <= 0:
        raise ValueError(f"{field} must be positive")
    return float(value)


def load_list(path: Path | str) -> list[dict]:
    path = Path(path)
    try:
        with path.open("rb") as handle:
            data = tomllib.load(handle)
    except OSError as exc:
        raise ValueError(f"cannot open list {path}: {exc}") from exc
    except tomllib.TOMLDecodeError as exc:
        raise ValueError(f"TOML parse error in {path}: {exc}") from exc

    entries = data.get("capture")
    if not isinstance(entries, list) or not entries:
        raise ValueError("list must contain at least one [[capture]] table")
    for index, entry in enumerate(entries):
        if not isinstance(entry, dict):
            raise ValueError(f"capture[{index}] must be a table")
        for field in ("route", "frame", "resolution", "reference", "actual", "compare", "capture"):
            _text(entry, field)
        mode = entry.get("mode", "exact")
        if mode not in MODES:
            raise ValueError(f"capture[{index}].mode must be one of {', '.join(MODES)}")
        entry["mode"] = mode
        if mode == "psnr":
            _number(entry.get("threshold_db"), f"capture[{index}].threshold_db", positive=True)
    return entries


def _relative(root: Path, name: str) -> Path:
    path = Path(name)
    if path.is_absolute() or ".." in path.parts:
        raise ValueError(f"capture path escapes the root: {name!r}")
    resolved = (root / path).resolve()
    try:
        resolved.relative_to(root.resolve())
    except ValueError as exc:
        raise ValueError(f"capture path escapes the root: {name!r}") from exc
    return resolved


def _digest(path: Path) -> dict:
    try:
        payload = path.read_bytes()
    except OSError as exc:
        raise ValueError(f"cannot read {path}: {exc}") from exc
    return {"sha256": hashlib.sha256(payload).hexdigest(), "bytes": len(payload)}


def _compare(path: Path, expected_id: str | None = None) -> dict:
    try:
        with path.open("r", encoding="utf-8") as handle:
            payload = json.load(handle)
    except OSError as exc:
        raise ValueError(f"cannot read {path}: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise ValueError(f"malformed JSON in {path}: {exc.msg}") from exc
    if not isinstance(payload, dict):
        raise ValueError(f"{path}: compare report must be an object")
    actual_id = payload.get("id")
    if expected_id is not None and actual_id is not None and actual_id != expected_id:
        raise ValueError(f"{path}: PSNR report id mismatch: expected {expected_id!r}, actual {actual_id!r}")
    for field in ("width", "height"):
        value = payload.get(field)
        if not isinstance(value, int) or isinstance(value, bool) or value <= 0:
            raise ValueError(f"{path}: {field} must be a positive integer")
    if not isinstance(payload.get("exact"), bool):
        raise ValueError(f"{path}: exact must be a boolean")
    differing = payload.get("differing_pixels")
    if not isinstance(differing, int) or isinstance(differing, bool) or differing < 0:
        raise ValueError(f"{path}: differing_pixels must be a non-negative integer")
    psnr = payload.get("psnr_db")
    if psnr is not None and (
        not isinstance(psnr, (int, float))
        or isinstance(psnr, bool)
        or not math.isfinite(psnr)
    ):
        raise ValueError(f"{path}: psnr_db must be a finite number or null")
    area = payload["width"] * payload["height"]
    if differing > area:
        raise ValueError(f"{path}: differing_pixels ({differing}) exceeds image area ({area})")
    return {
        "width": payload["width"],
        "height": payload["height"],
        "exact": payload["exact"],
        "psnr_db": psnr,
        "differing_pixels": differing,
    }


def _same_path(left: Path, right: Path) -> bool:
    if os.path.normcase(os.path.abspath(left)) == os.path.normcase(os.path.abspath(right)):
        return True
    if left.resolve() == right.resolve():
        return True
    try:
        return left.samefile(right)
    except OSError:
        return False


def _output_collision(output: Path, list_path: Path, root: Path, entries: list[dict]) -> str | None:
    inputs = [(list_path, str(list_path))]
    for entry in entries:
        for field in ("reference", "actual", "compare"):
            try:
                path = _relative(root, entry[field])
            except ValueError:
                continue
            inputs.append((path, entry[field]))
    for path, name in inputs:
        if _same_path(output, path):
            return name
    return None


def build_manifest(root: Path | str, entries: list[dict]) -> tuple[dict, list[str]]:
    root = Path(root)
    records = []
    errors = []
    for index, entry in enumerate(entries):
        try:
            reference_path = _relative(root, entry["reference"])
            actual_path = _relative(root, entry["actual"])
            compare_path = _relative(root, entry["compare"])
            if not reference_path.is_file():
                raise ValueError(f"reference is missing: {entry['reference']}")
            if not actual_path.is_file():
                raise ValueError(f"actual is missing: {entry['actual']}")
            if not compare_path.is_file():
                raise ValueError(f"compare is missing: {entry['compare']}")
            reference = _digest(reference_path)
            actual = _digest(actual_path)
            mode = entry.get("mode", "exact")
            expected_id = f"{entry['route']}-{entry['frame']}-{entry['resolution']}" if mode == "psnr" else None
            compare = _compare(compare_path, expected_id)
            threshold = float(entry["threshold_db"]) if mode == "psnr" else None
            if mode == "exact":
                passed = reference["sha256"] == actual["sha256"]
                reason = "exact hash" if passed else "hash mismatch"
            elif reference["sha256"] == actual["sha256"]:
                passed = True
                reason = "exact hash"
            elif compare["psnr_db"] is None:
                passed = compare["exact"] and compare["differing_pixels"] == 0
                reason = (
                    "exact pixels (PSNR is infinite; reported as null)"
                    if passed
                    else "PSNR missing"
                )
            else:
                psnr = compare["psnr_db"]
                passed = psnr >= threshold
                score_text, threshold_text = f"{psnr:.2f}", f"{threshold:.2f}"
                if not passed and score_text == threshold_text:
                    score_text, threshold_text = str(psnr), str(threshold)
                    if isinstance(psnr, int) and threshold.is_integer():
                        # A float's short form can round across a nearby integer score.
                        threshold_text = f"{threshold:.0f}"
                operator = ">=" if passed else "<"
                reason = f"PSNR {score_text} dB {operator} {threshold_text} dB"
            records.append({
                "route": entry["route"],
                "frame": entry["frame"],
                "resolution": entry["resolution"],
                "capture": entry["capture"],
                "reference": {"path": entry["reference"], **reference},
                "actual": {"path": entry["actual"], **actual},
                "compare": {"path": entry["compare"], **compare},
                "rule": {"mode": mode, "threshold_db": threshold},
                "pass": passed,
                "reason": reason,
            })
        except ValueError as exc:
            errors.append(f"capture[{index}] ({entry.get('route', '?')}/{entry.get('frame', '?')}): {exc}")
    summary = {
        "captures": len(records),
        "passed": sum(1 for record in records if record["pass"]),
        "failed": sum(1 for record in records if not record["pass"]),
        "errors": len(errors),
    }
    return {"schema": SCHEMA, "captures": records, "summary": summary}, errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--captures", required=True, metavar="DIR")
    parser.add_argument("--list", required=True, metavar="PATH")
    parser.add_argument("--out", default="reference.json", metavar="PATH")
    args = parser.parse_args()

    root = Path(args.captures)
    if not root.is_dir():
        print(f"not a directory: {root}", file=sys.stderr)
        return 2
    try:
        entries = load_list(Path(args.list))
    except ValueError as exc:
        print(exc, file=sys.stderr)
        return 2
    collision = _output_collision(Path(args.out), Path(args.list), root, entries)
    if collision is not None:
        print(f"output path names input: {collision}", file=sys.stderr)
        return 2
    manifest, errors = build_manifest(root, entries)
    for error in errors:
        print(error, file=sys.stderr)
    if errors:
        return 1
    try:
        encoded = json.dumps(manifest, indent=2, sort_keys=True, allow_nan=False)
    except ValueError as exc:
        print(f"capture-reference: invalid manifest number: {exc}", file=sys.stderr)
        return 2
    Path(args.out).write_text(encoded + "\n", encoding="utf-8")
    print(f"captures: {manifest['summary']['captures']}; passed: {manifest['summary']['passed']}; failed: {manifest['summary']['failed']}")
    return 0 if manifest["summary"]["failed"] == 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())
