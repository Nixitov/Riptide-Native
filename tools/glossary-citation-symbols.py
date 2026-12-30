#!/usr/bin/env python3
"""Check that each glossary citation still lands on the symbol it names.

The glossary cites `file:line` for many d3d12_xs symbols.  The bounds-only
citation checker cannot see when a symbol moves inside the file, so this check
pins each citation to a short marker text from the cited range.  The manifest
`tools/glossary-citation-symbols.json` maps (glossary line, file, lines) to the
expected symbol name and marker.  A moved symbol, a changed citation or an
unmapped citation fails; a manifest row that is no longer cited also fails.

Usage:
    python tools/glossary-citation-symbols.py
    python tools/glossary-citation-symbols.py --root <repo> --manifest <json>

This checker is semantic by construction: the marker is a line of the code the
citation currently names, so editing or moving that line requires updating the
manifest together with the glossary.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys

GLOSSARY = "docs/glossary.md"
DEFAULT_MANIFEST = "tools/glossary-citation-symbols.json"
SCOPE = (
    "crates/riptide-loader/src/hle/d3d12_xs.rs",
    "crates/riptide-loader/src/hle/d3d12_xs/common.rs",
)
TOKEN_RE = re.compile(
    r"(?:(?P<path>(?:\.{0,2}/)?(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:rs|md|py|toml|yml|yaml|ps1|sh|json|txt|cs|css|html))|(?P<bare>`))"
    r":(?P<parts>\d+(?:-\d+)?(?:,\s*\d+(?:-\d+)?)*)"
)
PARTS_RE = re.compile(r"^\d+(?:-\d+)?(?:,\d+(?:-\d+)?)*$")


class Problem(Exception):
    pass


def read_lines(path: Path) -> list[str]:
    return path.read_text(encoding="utf-8", errors="replace").splitlines()


def citations(lines: list[str]):
    """Yield (line number, path, parts) for in-scope citations."""
    for number, line in enumerate(lines, 1):
        path = None
        for match in TOKEN_RE.finditer(line):
            if match.group("path"):
                path = match.group("path").replace("\\", "/")
            if path in SCOPE:
                yield number, path, match.group("parts")


def manifest_rows(path: Path) -> list[dict]:
    rows = json.loads(path.read_text(encoding="utf-8"))
    seen = set()
    for row in rows:
        key = (row["doc_line"], row["path"], row["parts"])
        if key in seen:
            raise Problem(f"{path}: duplicate manifest row {key}")
        seen.add(key)
        if row["path"] not in SCOPE:
            raise Problem(f"{path}: out-of-scope path in manifest: {row['path']}")
        if not PARTS_RE.fullmatch(row["parts"]):
            raise Problem(f"{path}: malformed parts in manifest: {row['parts']}")
        markers = row.get("markers")
        if markers is not None:
            count = len(row["parts"].split(","))
            if not isinstance(markers, list) or len(markers) != count:
                raise Problem(f"{path}: markers must match the {count} ranges for {key}")
            if not all(isinstance(marker, str) and marker for marker in markers):
                raise Problem(f"{path}: empty marker in markers for {key}")
        elif not row.get("marker"):
            raise Problem(f"{path}: empty marker for {key}")
    return rows


def cited_text(lines: list[str], parts: str) -> str:
    chunks = []
    for part in parts.split(","):
        start, separator, end = part.partition("-")
        first = int(start)
        last = int(end) if separator else first
        if first < 1 or last < first or last > len(lines):
            raise Problem(f"range {part} is outside the {len(lines)}-line file")
        chunks.extend(lines[first - 1 : last])
    return "\n".join(chunks)


def check(root: Path, manifest_path: Path) -> list[str]:
    glossary = root / GLOSSARY
    if not glossary.is_file():
        return [f"{GLOSSARY}: no such file"]
    lines = read_lines(glossary)
    rows = manifest_rows(manifest_path)

    cache: dict[Path, list[str]] = {}

    def source_lines(relative: str) -> list[str]:
        path = root / relative
        if path not in cache:
            if not path.is_file():
                raise Problem(f"{relative}: no such file")
            cache[path] = read_lines(path)
        return cache[path]

    problems = []
    expected = {(row["doc_line"], row["path"], row["parts"]): row for row in rows}
    seen = set()
    for doc_line, path, parts in citations(lines):
        key = (doc_line, path, parts)
        row = expected.get(key)
        if row is None:
            problems.append(
                f"{GLOSSARY}:{doc_line}: {path}:{parts} is not in the symbol manifest"
            )
            continue
        seen.add(key)
        source = source_lines(path)
        markers = row.get("markers")
        if markers is None:
            checks = [(parts, row["marker"])]
        else:
            checks = list(zip(parts.split(","), markers))
        for check_parts, marker in checks:
            try:
                text = cited_text(source, check_parts)
            except Problem as error:
                problems.append(
                    f"{GLOSSARY}:{doc_line}: {path}:{check_parts}: {error}"
                )
                continue
            if marker not in text:
                problems.append(
                    f"{GLOSSARY}:{doc_line}: {path}:{check_parts} does not contain "
                    f"{row['symbol']!r} (marker {marker!r})"
                )

    for key in sorted(set(expected) - seen):
        row = expected[key]
        problems.append(
            f"{GLOSSARY}:{row['doc_line']}: stale manifest row for "
            f"{row['path']}:{row['parts']} ({row['symbol']})"
        )
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check that glossary citations still land on their symbols."
    )
    parser.add_argument("--root", metavar="DIR", help="repository root (default: cwd)")
    parser.add_argument(
        "--manifest",
        metavar="FILE",
        help=f"symbol manifest (default: {DEFAULT_MANIFEST})",
    )
    args = parser.parse_args(argv)
    root = Path(args.root).resolve() if args.root else Path.cwd().resolve()
    manifest = Path(args.manifest) if args.manifest else root / DEFAULT_MANIFEST
    if not manifest.is_absolute():
        manifest = root / manifest
    try:
        problems = check(root, manifest.resolve())
    except (OSError, ValueError, json.JSONDecodeError, Problem) as error:
        print(f"glossary-citation-symbols: {error}", file=sys.stderr)
        return 2
    for problem in problems:
        print(problem, file=sys.stderr)
    print(
        f"glossary-citation-symbols: checked {len(manifest_rows(manifest))} "
        f"manifest row(s); {len(problems)} problem(s)"
    )
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
