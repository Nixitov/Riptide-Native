#!/usr/bin/env python3
"""Check that a Markdown ``path:line`` citation points at a real line.

Usage:
    python tools/citation-check.py
    python tools/citation-check.py --check
    python tools/citation-check.py --write-allowlist
    python tools/citation-check.py --path docs/glossary.md

The default targets are ``docs/specs/instructions/INDEX.md``,
``docs/glossary.md`` and ``docs/plans/*.md``.

Grammar
-------
A citation is ``path:line`` or ``path:line-line``, optionally followed by
comma-separated lines and ranges (``path:4,10-12``). A path is checked when it
is rooted at this repository (``crates/``, ``docs/``, ``tools/``,
``.github/``) or names one of the repository's top-level files. A bare file
name such as ``gameinput.rs:12`` is a continuation, not a path, and is skipped.
A path into a quoted external tree (``victory-gpu/src/...``) is skipped too.

A Markdown link whose label is a bare ``name:line`` and whose target resolves
to a file with that name is a citation of the target. This is how the
instruction index's ``[`lower.rs:7251`](../../../crates/.../lower.rs)`` rows
are checked.

A single-line citation must land on a non-blank line. A range is checked for
bounds only: its end often lands on the blank line that follows a block.

Allowlist
---------
``docs/citation-allowlist.txt`` grandfathers known broken citations. Each line
is ``<source>:<line>: <reference>`` exactly as a problem row starts. A listed
problem is suppressed; a listed entry that no longer matches a problem is a
``CITATION_CHECK_STALE_ALLOWLIST`` failure, so the file can only shrink.
``--write-allowlist`` regenerates the file from the current problems. It is
UTF-8 without BOM, LF line endings, one entry per line, sorted ordinal, and
ends with a newline.

Errors
------
``CITATION_CHECK_MISSING``           the path does not exist;
``CITATION_CHECK_RANGE``             a line is outside the file, or a range is invalid;
``CITATION_CHECK_BLANK``             a single-line citation lands on a blank line;
``CITATION_CHECK_STALE_ALLOWLIST``   a listed entry no longer has a problem.

Exit status is 0 when every citation resolves, 1 when at least one fails or a
listed entry is stale, and 2 when the target list, the root or the allowlist is
invalid. The checker does not read the cited line's meaning; that needs
judgement and is out of scope.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import sys

TOP_LEVEL_DIRS = frozenset({"crates", "docs", "tools", ".github"})
ROOT_FILES = frozenset(
    {
        "Cargo.lock",
        "Cargo.toml",
        "CONTRIBUTING.md",
        "LICENSE",
        "NEXT.md",
        "NOTICE",
        "PROCESS.md",
        "README.md",
        "rust-toolchain.toml",
    }
)
EXTENSIONS = "rs|md|py|toml|yml|yaml|ps1|sh|json|txt|cs|css|html"

CITATION_RE = re.compile(
    rf"(?<![\w./\\-])"
    rf"((?:\.{{0,2}}/)?(?:[A-Za-z0-9_.-]+/)*[A-Za-z0-9_.-]+\.(?:{EXTENSIONS}))"
    rf":(\d+)(?:-(\d+))?((?:,\s*\d+(?:-\d+)?)*)"
)
LINK_RE = re.compile(r"\[([^\]]+)\]\(([^()\s]+)\)")
LINK_LABEL_RE = re.compile(
    rf"(?<![\w./\\-])([A-Za-z0-9_.-]+\.(?:{EXTENSIONS}))"
    rf":(\d+)(?:-(\d+))?((?:,\s*\d+(?:-\d+)?)*)"
)

DEFAULT_PATHS = (
    "docs/specs/instructions/INDEX.md",
    "docs/glossary.md",
)
DEFAULT_GLOB = "docs/plans/*.md"
ALLOWLIST_RELATIVE = "docs/citation-allowlist.txt"

MISSING_ERROR = "CITATION_CHECK_MISSING"
RANGE_ERROR = "CITATION_CHECK_RANGE"
BLANK_ERROR = "CITATION_CHECK_BLANK"
STALE_ERROR = "CITATION_CHECK_STALE_ALLOWLIST"
ALLOWLIST_ERROR = "CITATION_CHECK_ALLOWLIST"
INPUT_ERROR = "CITATION_CHECK_INPUT"
ROOT_ERROR = "CITATION_CHECK_ROOT"

LinePart = tuple[int, int | None]


class AllowlistError(Exception):
    """The allowlist file is malformed or unreadable."""


@dataclass(frozen=True)
class Citation:
    source: str
    source_line: int
    reference: str
    path: Path
    parts: tuple[LinePart, ...]


@dataclass(frozen=True)
class Problem:
    citation: Citation
    code: str
    detail: str

    @property
    def key(self) -> str:
        return (
            f"{self.citation.source}:{self.citation.source_line}: "
            f"{self.citation.reference}"
        )

    def __str__(self) -> str:
        return f"{self.key}: {self.code}: {self.detail}"


def _within(path: Path, root: Path) -> bool:
    try:
        path.relative_to(root)
    except ValueError:
        return False
    return True


def _line_parts(match: re.Match[str], path_group: int = 1) -> tuple[LinePart, ...]:
    parts: list[LinePart] = []
    start = int(match.group(path_group + 1))
    end = int(match.group(path_group + 2)) if match.group(path_group + 2) else None
    parts.append((start, end))
    for item in re.findall(r"\d+(?:-\d+)?", match.group(path_group + 3) or ""):
        first, separator, last = item.partition("-")
        parts.append((int(first), int(last) if separator else None))
    return tuple(parts)


def _link_reference(target: str, match: re.Match[str]) -> str:
    reference = f"{target}:{match.group(2)}"
    if match.group(3):
        reference += f"-{match.group(3)}"
    reference += match.group(4) or ""
    return reference


def _resolve_text_path(raw: str, doc: Path, root: Path) -> Path | None:
    path = Path(raw)
    if path.is_absolute():
        return None
    if raw.startswith("./") or raw.startswith("../"):
        candidate = (doc.parent / path).resolve()
    elif path.parts[0] in TOP_LEVEL_DIRS:
        candidate = (root / path).resolve()
    elif len(path.parts) == 1 and path.name in ROOT_FILES:
        candidate = root / path
    else:
        return None
    return candidate if _within(candidate, root) else None


def _source_line(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def scan_text(text: str, doc: Path, root: Path) -> list[Citation]:
    citations = []
    seen: set[tuple[int, Path, tuple[LinePart, ...]]] = set()

    def add(citation: Citation) -> None:
        key = (citation.source_line, citation.path, citation.parts)
        if key not in seen:
            seen.add(key)
            citations.append(citation)

    for match in CITATION_RE.finditer(text):
        resolved = _resolve_text_path(match.group(1), doc, root)
        if resolved is None:
            continue
        add(
            Citation(
                source=doc.relative_to(root).as_posix(),
                source_line=_source_line(text, match.start()),
                reference=match.group(0),
                path=resolved,
                parts=_line_parts(match),
            )
        )
    for match in LINK_RE.finditer(text):
        label, target = match.group(1), match.group(2)
        if target.startswith(("http://", "https://", "mailto:", "#")):
            continue
        target = target.split("#", 1)[0]
        if not target:
            continue
        label_match = LINK_LABEL_RE.search(label)
        if label_match is None or "/" in label_match.group(1):
            continue
        resolved = (doc.parent / target).resolve()
        if not _within(resolved, root) or resolved.name != label_match.group(1):
            continue
        add(
            Citation(
                source=doc.relative_to(root).as_posix(),
                source_line=_source_line(text, match.start()),
                reference=_link_reference(target, label_match),
                path=resolved,
                parts=_line_parts(label_match),
            )
        )
    return citations


def _read_lines(path: Path) -> list[str]:
    return path.read_text(encoding="utf-8", errors="replace").splitlines()


def check_citation(citation: Citation, lines: list[str]) -> list[Problem]:
    problems = []
    count = len(lines)
    for start, end in citation.parts:
        if end is not None:
            if start < 1 or end < 1 or end < start:
                detail = f"range {start}-{end} is not a valid range"
            elif start > count or end > count:
                detail = f"range {start}-{end} exceeds the {count}-line file"
            else:
                continue
            problems.append(Problem(citation, RANGE_ERROR, detail))
            continue
        if start < 1:
            problems.append(
                Problem(
                    citation,
                    RANGE_ERROR,
                    f"line {start} is not a valid 1-based line",
                )
            )
        elif start > count:
            problems.append(
                Problem(
                    citation,
                    RANGE_ERROR,
                    f"line {start} exceeds the {count}-line file",
                )
            )
        elif not lines[start - 1].strip():
            problems.append(Problem(citation, BLANK_ERROR, f"line {start} is blank"))
    return problems


def scan_file(doc: Path, root: Path, cache: dict[Path, list[str]]) -> tuple[int, list[Problem]]:
    text = doc.read_text(encoding="utf-8", errors="replace")
    citations = scan_text(text, doc, root)
    problems = []
    for citation in citations:
        if not citation.path.is_file():
            problems.append(Problem(citation, MISSING_ERROR, "no such file"))
            continue
        lines = cache.get(citation.path)
        if lines is None:
            lines = _read_lines(citation.path)
            cache[citation.path] = lines
        problems.extend(check_citation(citation, lines))
    return len(citations), problems


def _default_targets(root: Path) -> list[Path]:
    targets = [root / relative for relative in DEFAULT_PATHS]
    targets.extend(sorted(root.glob(DEFAULT_GLOB)))
    return targets


def _deduplicate(paths: list[Path]) -> list[Path]:
    seen = set()
    unique = []
    for path in paths:
        if path not in seen:
            seen.add(path)
            unique.append(path)
    return unique


def _allowlist_source(entry: str) -> str | None:
    head, separator, _reference = entry.partition(": ")
    if not separator:
        return None
    source, separator, line = head.rpartition(":")
    if not separator or not source or not line.isdigit():
        return None
    return source


def _read_allowlist(
    root: Path, checked_sources: set[str], full_scope: bool
) -> tuple[set[str], bool]:
    path = root / ALLOWLIST_RELATIVE
    if not path.is_file():
        return set(), False
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        raise AllowlistError(f"cannot read {ALLOWLIST_RELATIVE}: {exc}") from exc

    entries = set()
    for number, raw in enumerate(lines, 1):
        entry = raw.strip().replace("\\", "/")
        while entry.startswith("./"):
            entry = entry[2:]
        if not entry:
            continue
        source = _allowlist_source(entry)
        if source is None:
            raise AllowlistError(
                f"{ALLOWLIST_RELATIVE}:{number}: malformed entry: {raw.strip()}"
            )
        if full_scope or source in checked_sources:
            entries.add(entry)
    return entries, True


def _write_allowlist(root: Path, problems: list[Problem]) -> Path:
    keys = sorted({problem.key for problem in problems})
    content = "".join(f"{key}\n" for key in keys)
    path = root / ALLOWLIST_RELATIVE
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content.encode("utf-8"))
    return path


def _scan_targets(targets: list[Path], root: Path) -> tuple[int, list[Problem]]:
    cache: dict[Path, list[str]] = {}
    citations = 0
    problems = []
    for doc in targets:
        found, doc_problems = scan_file(doc, root, cache)
        citations += found
        problems.extend(doc_problems)
    return citations, problems


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Check that Markdown path:line citations point at a real line.",
    )
    parser.add_argument(
        "--path",
        action="append",
        metavar="FILE",
        help=(
            "Markdown file to check, relative to --root; repeat as needed. "
            "Default: docs/specs/instructions/INDEX.md, docs/glossary.md and "
            "docs/plans/*.md."
        ),
    )
    parser.add_argument(
        "--root",
        metavar="DIR",
        help="repository root for relative paths (default: current directory)",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--check",
        action="store_true",
        help="run the check (default)",
    )
    mode.add_argument(
        "--write-allowlist",
        action="store_true",
        help=(
            f"write {ALLOWLIST_RELATIVE} from the current problems and exit "
            "(uses the default targets)"
        ),
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)

    if args.write_allowlist and args.path:
        parser.error("--write-allowlist uses the default targets; do not pass --path")

    root = Path(args.root).resolve() if args.root else Path.cwd().resolve()
    if not root.is_dir():
        print(f"{ROOT_ERROR}: {root} is not a directory", file=sys.stderr)
        return 2

    if args.path:
        targets = []
        for raw in args.path:
            path = Path(raw)
            target = path if path.is_absolute() else root / path
            target = target.resolve()
            if not _within(target, root) or not target.is_file():
                print(f"{INPUT_ERROR}: no such Markdown file: {raw}", file=sys.stderr)
                return 2
            targets.append(target)
    else:
        targets = _default_targets(root)
        missing = [
            target.relative_to(root).as_posix()
            for target in targets
            if not target.is_file()
        ]
        if missing:
            for name in missing:
                print(f"{INPUT_ERROR}: no such Markdown file: {name}", file=sys.stderr)
            return 2

    targets = _deduplicate(targets)
    citations, problems = _scan_targets(targets, root)

    if args.write_allowlist:
        _write_allowlist(root, problems)
        keys = {problem.key for problem in problems}
        print(f"wrote {ALLOWLIST_RELATIVE} ({len(keys)} entries)")
        return 0

    checked_sources = {doc.relative_to(root).as_posix() for doc in targets}
    try:
        allowlist, allowlist_active = _read_allowlist(
            root, checked_sources, full_scope=not args.path
        )
    except AllowlistError as exc:
        print(f"{ALLOWLIST_ERROR}: {exc}", file=sys.stderr)
        return 2

    unlisted = []
    matched = set()
    for problem in problems:
        if problem.key in allowlist:
            matched.add(problem.key)
        else:
            unlisted.append(problem)
    stale = sorted(allowlist - matched)

    for problem in unlisted:
        print(problem, file=sys.stderr)
    for entry in stale:
        print(f"{entry}: {STALE_ERROR}: no such problem", file=sys.stderr)

    summary = (
        f"citation-check: checked {citations} citation(s) in "
        f"{len(targets)} file(s); {len(unlisted) + len(stale)} problem(s)"
    )
    if allowlist_active:
        summary += f"; allowlist {len(allowlist)} entries, {len(stale)} stale"
    print(summary)
    return 1 if unlisted or stale else 0


if __name__ == "__main__":
    sys.exit(main())
