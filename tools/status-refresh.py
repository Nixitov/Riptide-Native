#!/usr/bin/env python3
"""Refresh STATUS progress counters from the newest wall report.

The newest wall report under docs/evidence that carries a `## Counters` block
is authoritative for the counters it actually measured. Missing/absent
counters leave the STATUS value unchanged, and a report that measures none of
the three counters is an error rather than a successful no-op. The progress
generator then updates README.md and docs/status.svg from the refreshed STATUS
block.

Usage:
    python3 tools/status-refresh.py [--check] [--report PATH] [--snapshot-date YYYY-MM-DD]
"""

from __future__ import annotations

import argparse
import importlib.util
import re
import sys
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
DEFAULT_STATUS = Path("docs/STATUS.md")
DEFAULT_README = Path("README.md")
DEFAULT_SVG = Path("docs/status.svg")
DEFAULT_EVIDENCE = Path("docs/evidence")

COUNTERS = (("psos", "pso"), ("presents", "presents"), ("draws", "draws"))
COUNTER_VALUE_RE = re.compile(r"^-?\d+$")


def _load(name: str, filename: str):
    spec = importlib.util.spec_from_file_location(name, TOOLS / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def update_status(text: str, counters: dict, progress) -> tuple[str, list[str]]:
    """Return the updated text and the counter names that changed."""
    match = progress.BLOCK_RE.search(text)
    if not match:
        raise ValueError("STATUS.md has no progress block")
    block = match.group(0)
    fenced = progress.FENCE_RE.search(block)
    if not fenced:
        raise ValueError("STATUS progress block has no TOML fence")
    payload = fenced.group(1)
    changed = []
    for status_name, report_name in COUNTERS:
        raw = counters.get(report_name)
        if raw is None or not COUNTER_VALUE_RE.match(raw):
            continue
        wanted = int(raw)
        pattern = re.compile(rf"(?m)^({re.escape(status_name)}\s*=\s*)(\d+)\s*$")
        match_counter = pattern.search(payload)
        if match_counter is None:
            raise ValueError(f"STATUS progress block has no {status_name} counter")
        current = int(match_counter.group(2))
        if current != wanted:
            payload = pattern.sub(lambda m: f"{m.group(1)}{wanted}", payload, count=1)
            changed.append(f"{status_name}: {current} -> {wanted}")
    updated = text[: match.start()] + block[: fenced.start(1)] + payload + block[fenced.end(1) :] + text[match.end() :]
    # Validate before writing anything.
    progress.parse_status(updated)
    return updated, changed


def refresh(
    status: Path,
    evidence: Path,
    readme: Path,
    svg: Path,
    snapshot: str | None,
    check: bool,
    report: str | None = None,
) -> list[str]:
    status_check = _load("status_check", "status-check.py")
    progress = _load("progress", "progress.py")
    found = status_check.latest_report(evidence, report)
    if found is None:
        raise ValueError(f"no wall report under {evidence}")
    report_path, counters = found
    if not any(
        status_check.counter_value(counters, name) is not None for _, name in COUNTERS
    ):
        raise ValueError(f"no comparable counters in {report_path}")
    original = status.read_text(encoding="utf-8")
    updated, changed = update_status(original, counters, progress)
    if check:
        return [f"{report_path}: " + ", ".join(changed)] if changed else []
    data = progress.parse_status(updated)
    today = progress.parse_snapshot_date(snapshot)
    svg_text = progress.render_svg(data, today)
    block = progress.render_readme(data, today)
    readme_path = readme
    readme_text = readme_path.read_text(encoding="utf-8")
    new_readme = progress.update_readme(readme_text, block)
    svg_path = svg
    if changed:
        status.write_text(updated, encoding="utf-8")
    if new_readme != readme_text:
        readme_path.write_text(new_readme, encoding="utf-8")
    svg_path.parent.mkdir(parents=True, exist_ok=True)
    svg_path.write_text(svg_text, encoding="utf-8")
    return [
        f"{report_path}: " + (", ".join(changed) if changed else "no counter changes")
    ]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--status", default=str(DEFAULT_STATUS))
    parser.add_argument("--evidence", default=str(DEFAULT_EVIDENCE))
    parser.add_argument("--readme", default=str(DEFAULT_README))
    parser.add_argument("--svg", default=str(DEFAULT_SVG))
    parser.add_argument("--snapshot-date", default=None, help="YYYY-MM-DD; defaults to today")
    parser.add_argument(
        "--report",
        default=None,
        help="use this report instead of the newest one (resolves a same-date tie)",
    )
    parser.add_argument("--check", action="store_true", help="report drift without writing")
    args = parser.parse_args()
    try:
        changes = refresh(
            Path(args.status),
            Path(args.evidence),
            Path(args.readme),
            Path(args.svg),
            args.snapshot_date,
            args.check,
            args.report,
        )
    except (OSError, ValueError) as exc:
        print(f"status-refresh: {exc}", file=sys.stderr)
        return 2
    if args.check and changes:
        for change in changes:
            print(f"status-refresh: {change}", file=sys.stderr)
        return 1
    for change in changes:
        print(f"status-refresh: {change}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
