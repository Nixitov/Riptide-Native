#!/usr/bin/env python3
"""Check the STATUS counters against the latest wall report.

The wall report is the newest file under docs/evidence whose body carries a
"## Counters" block (the block tools/run-wall.py writes). Every counter the
report states is compared with the matching line of the STATUS progress block,
so a hand-edited STATUS cannot drift away from the run it describes.

A counter the report records as `absent` made no claim about that number and is
skipped: the report only speaks for the counters it measured.

Run with no arguments in the repository root; exit 1 on drift, 2 on unusable
input.
"""

from __future__ import annotations

import argparse
import importlib.util
import re
import sys
from pathlib import Path

DEFAULT_STATUS = Path("docs/STATUS.md")
DEFAULT_EVIDENCE = Path("docs/evidence")

# STATUS name -> wall-report counter name.
COUNTERS = (("psos", "pso"), ("presents", "presents"), ("draws", "draws"))

DATE_RE = re.compile(r"(\d{4}-\d{2}-\d{2})")
COUNTER_LINE_RE = re.compile(r"^- ([A-Za-z0-9_ -]+)=(\S+)\s*$")


def _load_progress():
    path = Path(__file__).resolve().with_name("progress.py")
    spec = importlib.util.spec_from_file_location("progress", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def counters_of(text: str) -> dict:
    """Counters from the first `## Counters` block, or {} when there is none."""
    counters = {}
    inside = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("## "):
            inside = stripped.lower() == "## counters"
            continue
        if not inside:
            continue
        match = COUNTER_LINE_RE.match(stripped)
        if match:
            counters[match.group(1).strip().lower()] = match.group(2)
    return counters


def report_date(path: Path, root: Path) -> str:
    for part in path.relative_to(root).parts:
        match = DATE_RE.search(part)
        if match:
            return match.group(1)
    return ""


def latest_report(root: Path) -> tuple[Path, dict] | None:
    best = None
    for path in sorted(root.rglob("*.md")):
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        counters = counters_of(text)
        if not counters:
            continue
        key = (report_date(path, root), str(path))
        if best is None or key > best[0]:
            best = (key, path, counters)
    if best is None:
        return None
    return best[1], best[2]


def compare(progress: dict, counters: dict, report: Path) -> list[str]:
    errors = []
    for status_name, report_name in COUNTERS:
        raw = counters.get(report_name)
        if raw is None or not raw.lstrip("-").isdigit():
            continue
        expected = int(raw)
        actual = progress[status_name]
        if actual != expected:
            errors.append(
                f"{report}: {report_name}={expected} but STATUS.md says "
                f"{status_name}={actual}"
            )
    return errors


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--status", default=str(DEFAULT_STATUS))
    parser.add_argument("--evidence", default=str(DEFAULT_EVIDENCE))
    args = parser.parse_args()

    progress_mod = _load_progress()
    try:
        progress = progress_mod.load_status(Path(args.status))
    except (OSError, ValueError) as exc:
        print(f"status-check: {exc}", file=sys.stderr)
        return 2

    root = Path(args.evidence)
    found = latest_report(root)
    if found is None:
        print(f"status-check: no wall report under {root}", file=sys.stderr)
        return 2
    report, counters = found

    errors = compare(progress, counters, report)
    for error in errors:
        print(f"status-check: {error}", file=sys.stderr)
    if errors:
        return 1
    print(f"status-check: counters agree with {report}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
