#!/usr/bin/env python3
"""Check the STATUS counters against the newest wall report.

The wall report is the newest file under docs/evidence whose body carries a
"## Counters" block (the block tools/run-wall.py writes). Only the last such
block in a report is read: a key missing from it is not borrowed from an
earlier block. Every counter the report states is compared with the matching
line of the STATUS progress block, so a hand-edited STATUS cannot drift away
from the run it describes.

Two reports that share the newest date are ambiguous; pass `--report <path>`
to name the one to use. An empty last block is authoritative for its report,
so it is not replaced by an older report with counters. A counter the report
records as `absent` made no claim about that number and is skipped. A report
that leaves every counter unmeasured is unusable input, not agreement.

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
COUNTER_VALUE_RE = re.compile(r"^-?\d+$")


def _load_progress():
    path = Path(__file__).resolve().with_name("progress.py")
    spec = importlib.util.spec_from_file_location("progress", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def counters_of(text: str) -> dict | None:
    """Counters from the last `## Counters` block.

    Returns None when there is no heading, and {} when the last heading has no
    parsable counters. The empty dict keeps that report authoritative: it must
    not fall back to an older report that still has counters.
    """
    counters = None
    inside = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.startswith("## "):
            inside = stripped.lower() == "## counters"
            if inside:
                counters = {}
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


def latest_report(root: Path, report: str | None = None) -> tuple[Path, dict] | None:
    """Return the report and its Counters, or None when there is no report.

    An explicit report bypasses the same-date check. Otherwise only the newest
    dated report is used; when several reports share that date the choice is
    ambiguous and ValueError names the candidates.
    """
    if report is not None:
        path = Path(report)
        counters = counters_of(path.read_text(encoding="utf-8", errors="replace"))
        if counters is None:
            raise ValueError(f"no wall report in {path}")
        return path, counters

    newest_date = None
    candidates = []
    for path in sorted(root.rglob("*.md")):
        try:
            text = path.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        counters = counters_of(text)
        if counters is None:
            continue
        date = report_date(path, root)
        if newest_date is None or date > newest_date:
            newest_date = date
            candidates = [(path, counters)]
        elif date == newest_date:
            candidates.append((path, counters))
    if not candidates:
        return None
    if len(candidates) > 1:
        names = ", ".join(str(path) for path, _ in candidates)
        raise ValueError(
            f"same-date tie on {newest_date or 'undated reports'}: {names}; "
            "pass --report <path>"
        )
    return candidates[0]


def counter_value(counters: dict, report_name: str) -> int | None:
    raw = counters.get(report_name)
    if raw is None or not COUNTER_VALUE_RE.match(raw):
        return None
    return int(raw)


def compare(progress: dict, counters: dict, report: Path) -> tuple[list[str], int]:
    errors = []
    compared = 0
    for status_name, report_name in COUNTERS:
        expected = counter_value(counters, report_name)
        if expected is None:
            continue
        compared += 1
        actual = progress[status_name]
        if actual != expected:
            errors.append(
                f"{report}: {report_name}={expected} but STATUS.md says "
                f"{status_name}={actual}"
            )
    return errors, compared


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--status", default=str(DEFAULT_STATUS))
    parser.add_argument("--evidence", default=str(DEFAULT_EVIDENCE))
    parser.add_argument(
        "--report",
        default=None,
        help="use this report instead of the newest one (resolves a same-date tie)",
    )
    args = parser.parse_args()

    progress_mod = _load_progress()
    try:
        progress = progress_mod.load_status(Path(args.status))
    except (OSError, ValueError) as exc:
        print(f"status-check: {exc}", file=sys.stderr)
        return 2

    root = Path(args.evidence)
    try:
        found = latest_report(root, args.report)
    except (OSError, ValueError) as exc:
        print(f"status-check: {exc}", file=sys.stderr)
        return 2
    if found is None:
        print(f"status-check: no wall report under {root}", file=sys.stderr)
        return 2
    report, counters = found

    errors, compared = compare(progress, counters, report)
    if compared == 0:
        print(f"status-check: no comparable counters in {report}", file=sys.stderr)
        return 2
    for error in errors:
        print(f"status-check: {error}", file=sys.stderr)
    if errors:
        return 1
    print(f"status-check: counters agree with {report}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
