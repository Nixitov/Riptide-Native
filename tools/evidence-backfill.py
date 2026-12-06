#!/usr/bin/env python3
"""Report the evidence header fields that are missing from allowlisted files.

`docs/evidence/header-allowlist.txt` grandfathers files that predate the
four-field contract. This tool reads that list and, for every entry, prints:

- which of `command:`, `date:`, `host:`, `result:` are still missing under the
  strict checker in `tools/evidence-check.ps1`;
- whether a candidate value is already stated in the file body, with the line
  number it was found on;
- a date that disagrees with the path, marked ambiguous and never proposed.

It only reports. It never writes a file, never adds a value it did not find,
and never treats a path-only date as a missing date.

    python tools/evidence-backfill.py --report

`--root` and `--allowlist` exist for the self-test. The default allowlist is
`docs/evidence/header-allowlist.txt` under the repository root.
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

FIELDS = ("command", "date", "host", "result")
DEFAULT_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_ALLOWLIST = Path("docs/evidence/header-allowlist.txt")

DATE_RE = re.compile(r"\d{4}-\d{2}-\d{2}")
HEADING_RE = re.compile(r"^\s*#")
HOST_HEADER_RE = re.compile(r"(?im)^\s*(?:[-*]\s*)?host\s*:")
COMMAND_HEADER_RE = re.compile(r"(?im)^\s*(?:[-*]\s*)?command\s*:")
RESULT_HEADER_RE = re.compile(r"(?im)^\s*(?:[-*]\s*)?result\s*:")
RESULT_HEADING_RE = re.compile(
    r"(?im)^\s*#{1,6}\s*(?:result|first failure|conclusion)\b"
)
FENCE_RE = re.compile(r"(?ms)^```([^\r\n]*)\r?\n(.*?)^```")

# Fences that hold code or shell commands, never program output. Result
# detection skips them: an assignment or a status word in code is not a
# stated outcome. A console transcript is output and stays eligible.
SHELL_FENCES = frozenset(
    {
        "bash",
        "bat",
        "cmd",
        "console",
        "fish",
        "ksh",
        "powershell",
        "ps1",
        "pwsh",
        "shell",
        "sh",
        "terminal",
        "zsh",
    }
)
CODE_FENCES = (SHELL_FENCES - {"console", "terminal"}) | frozenset(
    {
        "c",
        "c++",
        "csharp",
        "cs",
        "go",
        "hlsl",
        "hpp",
        "java",
        "javascript",
        "js",
        "json",
        "llvm",
        "py",
        "python",
        "rs",
        "rust",
        "toml",
        "ts",
        "typescript",
        "yaml",
        "yml",
    }
)

# A text fence holds data, not a transcript. A line beginning with an
# executable name is a command outside a shell fence only when it carries a
# shell prompt.
PROMPT_RE = re.compile(r"(?i)^\s*(?:\$\s+|PS>)")

# A fenced line that starts with an executable is a command, not output.
COMMAND_RE = re.compile(
    r"(?i)^\s*(?:\$\s+|PS>\s*)?"
    r"(?:(?:[A-Za-z_][A-Za-z0-9_]*=\S*)\s+)*"
    r"(?:cargo|python3?|pwsh|powershell|bash|sh|git|gh|objdump|rabin2|dumpbin|"
    r"nix|cmake|ninja|clang|gcc|node|npm|\./|/arboretum|[A-Z]:\\)(?=\s|$)"
)

# A host line names an OS or machine and enough context to reproduce it:
# an architecture, toolchain, GPU or Wine/Proton. A bare mention of Windows as
# a cross-target is not a host.
HOST_MARKER_RE = re.compile(
    r"(?i)(?:Microsoft Windows NT|Windows (?:NT|10|11)|WSL/Linux|"
    r"Linux(?: x86[_-]?64|x86-64| x86)?|macOS|CachyOS|DESKTOP-[A-Z0-9]+)"
)
HOST_CONTEXT_RE = re.compile(
    r"(?i)(?:x86|Rust \d+\.\d+|rustc \d+|Wine \d+\.\d+|wine-\d+|RTX \d+|"
    r"GeForce|DESKTOP-|CachyOS|Windows NT|WSL/Linux|macOS|GE-Proton)"
)
HOST_EXCLUDE_RE = re.compile(
    r"(?i)(?:host heap|host-side|on the host|the host|host user|host memory|"
    r"host gpu|host calls?|host-|target x86_64-pc-windows-gnu|"
    r"Windows debug-layer|Windows runtime test|cross-target|Windows Rust test job)"
)

# A result line states an outcome, not merely that something was "passed" to a
# function. The narrow forms below keep prose such as "the raw entry passed but
# the wrapped entry failed" out of the report.
RESULT_RE = re.compile(
    r"(?i)(?:"
    r"test result:\s*(?:ok|FAILED)"
    r"|^\s*test\s+\S+.*\.\.\.\s*ok\b"
    r"|\bboth tests? passed\b"
    r"|\b\d+ passed\b"
    r"|\b\d+ tests?\b.{0,40}\bpass(?:ed|es)?\b"
    r"|\bpass(?:ed|es)?\b.{0,40}\b\d+ tests?\b"
    r"|\bexit(?:ed)? (?:status )?0\b"
    r"|\bexit 0\b"
    r"|^\s*(?:[-*]\s*)?result\s*:"
    r"|^\s*#{1,6}\s*(?:result|first failure|conclusion)\b"
    r")"
)
RESULT_LINE_RE = re.compile(
    r"(?i)^\s*(?:[-*]\s*)?(?:GREEN|PASS(?:ED)?)(?:\s*\([^)]*\))?\s*(?::|$)"
)


@dataclass(frozen=True)
class Candidate:
    field: str
    value: str
    line: int
    note: str = ""


@dataclass(frozen=True)
class FileReport:
    path: str
    missing: tuple[str, ...]
    candidates: dict[str, tuple[Candidate, ...]]
    date_mismatch: Candidate | None = None
    notes: tuple[str, ...] = ()
    command_header: bool = False
    has_fence: bool = False

    def is_completable(self) -> bool:
        """True when adding header lines only would satisfy the strict checker."""
        if self.date_mismatch:
            return False
        for name in self.missing:
            if name == "command":
                if self.command_header or not self.candidates.get("command"):
                    return False
            elif not self.candidates.get(name):
                return False
        return True


def _lines(text: str) -> list[str]:
    return text.splitlines()


def _line_of(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def _has_nonempty_fence(text: str) -> bool:
    return any(match.group(2).strip() for match in FENCE_RE.finditer(text))


def _code_fence_lines(text: str) -> set[int]:
    """Line numbers inside code or command fences, which are never results."""
    lines: set[int] = set()
    for match in FENCE_RE.finditer(text):
        if match.group(1).strip().lower() not in CODE_FENCES:
            continue
        start = _line_of(text, match.start(2))
        lines.update(range(start, start + len(match.group(2).splitlines())))
    return lines


def _first_heading(text: str) -> tuple[int, str]:
    for index, line in enumerate(_lines(text), 1):
        if HEADING_RE.match(line):
            return index, line
    return 0, ""


def _fenced_commands(text: str) -> list[Candidate]:
    found: list[Candidate] = []
    for match in FENCE_RE.finditer(text):
        language = match.group(1).strip().lower()
        start = _line_of(text, match.start(2))
        for offset, line in enumerate(match.group(2).splitlines()):
            stripped = line.strip()
            if stripped.startswith("#"):
                continue
            if language not in SHELL_FENCES and not PROMPT_RE.match(stripped):
                continue
            if COMMAND_RE.match(stripped):
                value = re.sub(r"^(?:\$\s+|PS>\s*)", "", stripped)
                found.append(Candidate("command", value, start + offset))
    return found


def _host_candidates(text: str) -> list[Candidate]:
    found: list[Candidate] = []
    for index, line in enumerate(_lines(text), 1):
        stripped = line.strip()
        if not stripped or stripped.startswith(("```", "|")):
            continue
        if HOST_EXCLUDE_RE.search(stripped):
            continue
        if HOST_MARKER_RE.search(stripped) and HOST_CONTEXT_RE.search(stripped):
            found.append(Candidate("host", stripped, index))
    return found


def _result_candidates(text: str) -> list[Candidate]:
    found: list[Candidate] = []
    code_lines = _code_fence_lines(text)
    for index, line in enumerate(_lines(text), 1):
        stripped = line.strip()
        if not stripped or stripped.startswith(("```", "|")):
            continue
        if index in code_lines:
            continue
        if COMMAND_RE.match(stripped) and not RESULT_RE.search(stripped):
            continue
        if RESULT_RE.search(stripped) or RESULT_LINE_RE.search(stripped):
            found.append(Candidate("result", stripped, index))
    return found


def _date_candidates(text: str) -> list[Candidate]:
    found: list[Candidate] = []
    for index, line in enumerate(_lines(text), 1):
        match = DATE_RE.search(line)
        if match:
            found.append(Candidate("date", match.group(0), index))
    return found


def _date_mismatch(text: str, relative: str) -> Candidate | None:
    """A heading date that disagrees with the path date is ambiguous.

    The strict checker compares the path with the first heading. Other dates in
    the body are often links to other evidence entries, so they are not treated
    as a statement about this file.
    """
    path_date = DATE_RE.search(relative)
    heading_line, heading = _first_heading(text)
    heading_date = DATE_RE.search(heading) if heading else None
    if path_date and heading_date and path_date.group(0) != heading_date.group(0):
        return Candidate(
            "date",
            heading_date.group(0),
            heading_line,
            note=f"path date is {path_date.group(0)}",
        )
    return None


def analyze_text(text: str, relative: str) -> FileReport:
    if text.startswith("\ufeff"):
        text = text[1:]

    path_date = DATE_RE.search(relative)
    heading_line, heading = _first_heading(text)
    heading_date = DATE_RE.search(heading) if heading else None
    date_present = bool(path_date or heading_date)

    command_header = bool(COMMAND_HEADER_RE.search(text))
    has_fence = _has_nonempty_fence(text)
    command_present = command_header and has_fence
    host_present = bool(HOST_HEADER_RE.search(text))
    result_present = bool(
        RESULT_HEADER_RE.search(text) or RESULT_HEADING_RE.search(text)
    )

    missing = []
    if not command_present:
        missing.append("command")
    if not date_present:
        missing.append("date")
    if not host_present:
        missing.append("host")
    if not result_present:
        missing.append("result")

    found: dict[str, tuple[Candidate, ...]] = {}
    if "command" in missing and not command_header:
        commands = _fenced_commands(text)
        if commands:
            found["command"] = tuple(commands)
    if "date" in missing:
        dates = _date_candidates(text)
        if dates:
            found["date"] = tuple(dates)
    if "host" in missing:
        hosts = _host_candidates(text)
        if hosts:
            found["host"] = tuple(hosts)
    if "result" in missing:
        results = _result_candidates(text)
        if results:
            found["result"] = tuple(results)

    notes = []
    if "command" in missing and command_header and not has_fence:
        notes.append("command: header present, no non-empty fenced block")
    if "command" in missing and command_header and has_fence:
        # Defensive: command_present would then be true.
        notes.append("command: header and fence present")

    return FileReport(
        path=relative,
        missing=tuple(missing),
        candidates=found,
        date_mismatch=_date_mismatch(text, relative),
        notes=tuple(notes),
        command_header=command_header,
        has_fence=has_fence,
    )


def load_allowlist(path: Path) -> list[str]:
    entries = []
    for line in path.read_text(encoding="utf-8").splitlines():
        entry = line.strip()
        if entry:
            entries.append(entry.replace("\\", "/"))
    return entries


def build_report(root: Path, allowlist: Path) -> list[FileReport]:
    reports = []
    for relative in load_allowlist(allowlist):
        path = root / relative
        if not path.is_file():
            reports.append(
                FileReport(
                    path=relative,
                    missing=FIELDS,
                    candidates={},
                    notes=("file not found",),
                )
            )
            continue
        reports.append(analyze_text(path.read_text(encoding="utf-8"), relative))
    return reports


def summarize(reports: list[FileReport]) -> dict:
    fields = {}
    for name in FIELDS:
        missing = [report for report in reports if name in report.missing]
        with_candidate = [report for report in missing if report.candidates.get(name)]
        fields[name] = {
            "missing": len(missing),
            "candidate": len(with_candidate),
            "without": len(missing) - len(with_candidate),
        }
    return {
        "files": len(reports),
        "fields": fields,
        "date_mismatch": sum(1 for report in reports if report.date_mismatch),
        "completable": sum(1 for report in reports if report.is_completable()),
    }


def _candidate_text(report: FileReport) -> str:
    parts = []
    for name in FIELDS:
        candidates = report.candidates.get(name, ())
        if not candidates:
            continue
        first = candidates[0]
        value = first.value.replace("\n", " ")
        if len(value) > 72:
            value = value[:69] + "..."
        more = f" (+{len(candidates) - 1} more)" if len(candidates) > 1 else ""
        parts.append(f"{name}@L{first.line}: {value}{more}")
    if report.date_mismatch:
        mismatch = report.date_mismatch
        parts.append(
            f"date mismatch@L{mismatch.line}: {mismatch.value} ({mismatch.note})"
        )
    for note in report.notes:
        parts.append(note)
    return "; ".join(parts) if parts else "-"


def format_report(reports: list[FileReport]) -> str:
    path_width = max([len("file")] + [len(report.path) for report in reports])
    missing_width = max(
        [len("missing")] + [len(", ".join(report.missing) or "-") for report in reports]
    )
    rows = [f"{'file':<{path_width}}  {'missing':<{missing_width}}  candidates"]
    for report in reports:
        missing = ", ".join(report.missing) if report.missing else "-"
        rows.append(
            f"{report.path:<{path_width}}  {missing:<{missing_width}}  "
            f"{_candidate_text(report)}"
        )
    return "\n".join(rows) + "\n\n" + format_summary(summarize(reports))


def format_summary(summary: dict) -> str:
    lines = [f"files scanned: {summary['files']}"]
    for name in FIELDS:
        counts = summary["fields"][name]
        if name == "date":
            lines.append(
                f"date: {counts['missing']} missing, {counts['candidate']} with a "
                f"candidate, {summary['date_mismatch']} mismatch"
            )
        else:
            lines.append(
                f"{name}: {counts['missing']} missing, {counts['candidate']} with a "
                f"candidate, {counts['without']} without"
            )
    lines.append(f"completable by header only: {summary['completable']}")
    return "\n".join(lines)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--report",
        action="store_true",
        help="print the missing-field report (the only mode; no writing)",
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=DEFAULT_ROOT,
        help="repository root (default: the parent of tools/)",
    )
    parser.add_argument(
        "--allowlist",
        type=Path,
        default=None,
        help="allowlist path (default: docs/evidence/header-allowlist.txt under root)",
    )
    args = parser.parse_args(argv)

    root = args.root.resolve()
    allowlist = args.allowlist or (root / DEFAULT_ALLOWLIST)
    if not allowlist.is_file():
        print(f"error: allowlist not found: {allowlist}", file=sys.stderr)
        return 2

    reports = build_report(root, allowlist)
    print(format_report(reports))
    return 0


if __name__ == "__main__":
    sys.exit(main())
