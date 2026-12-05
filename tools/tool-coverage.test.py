#!/usr/bin/env python3
"""Gate the offline tools on self-test coverage.

Every tool script in tools/ must have a matching self-test sibling:

    foo.py   -> foo.test.py
    foo.ps1  -> foo.tests.ps1
    foo.sh   -> foo.tests.sh

Python tests are executed here, one process per file, with a bounded timeout.
A test file that reports no tests fails by name, so a deleted test case cannot
turn the gate green. The PowerShell and shell tests are only checked for
existence: this Python gate does not run them, and CI runs them in their own
steps.

ALLOWLIST names a tool that cannot have an offline matching test, with the
reason it is excepted. An entry is rejected when the tool is gone or when the
matching test now exists, so the list cannot silently hide a covered tool.

KNOWN_WINDOWS_FAILURES are still executed and counted. Their nonzero exit is
reported but not treated as a coverage failure on Windows only; Linux CI still
fails if one of them breaks.
"""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import re
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
TOOLS_DIR = ROOT / "tools"
SELF = Path(__file__).resolve()

DEFAULT_TIMEOUT_SECONDS = 120.0

# Issues name shell tests foo.test.sh; older tools use foo.tests.sh. Both are
# test files, never tools that need a matching sibling of their own.
TEST_SUFFIXES = (".test.py", ".test.sh", ".tests.ps1", ".tests.sh")
TEST_SUFFIX_FOR = {
    ".py": ".test.py",
    ".ps1": ".tests.ps1",
    ".sh": ".tests.sh",
}

# Tools that cannot have an offline matching test. Keep this list short: every
# entry needs a reason, and a stale entry fails the gate.
ALLOWLIST = {
    "pe_test_fixture.py": (
        "Shared synthetic-PE builder imported by the PE tool tests; it has no "
        "CLI and is not a tool itself."
    ),
    "run-bounded-proton.sh": (
        "Needs Proton, Wine, a live title image and a GPU; the offline CI "
        "runner cannot exercise it."
    ),
    "wall-lookup.py": (
        "Ships its own --self-test mode, which the wall-lookup CI step runs; a "
        "separate .test.py would duplicate that self-test."
    ),
}

# These three assert path or tool behaviour that differs on Windows. They are
# executed and named here; Linux CI runs the same loop and fails on a real
# regression. Each reason matches the failure seen on the Windows host.
KNOWN_WINDOWS_FAILURES = {
    "capture-reference.test.py": (
        "Asserts POSIX '/' paths in diagnostic messages; Windows renders '\\'."
    ),
    "run-wall.test.py": (
        "Its repeat test compares the child's cwd, which keeps the runner's 8.3 "
        "temp alias, with Path.resolve(); resolve the child path in the test."
    ),
    "tls-boundary-check.test.py": (
        "Its fixtures call objdump, which is not on this Windows host; Linux CI "
        "installs it."
    ),
}

RAN_PATTERN = re.compile(r"^Ran (\d+) tests? in ", re.MULTILINE)
TEST_REPORT_PATTERN = re.compile(r"^(?:PASS|ok)\b", re.MULTILINE)


def is_test_file(path):
    return path.name.endswith(TEST_SUFFIXES)


def expected_test(tool):
    return TOOLS_DIR / (tool.stem + TEST_SUFFIX_FOR[tool.suffix])


def tool_files():
    tools = [
        path
        for path in TOOLS_DIR.iterdir()
        if path.is_file()
        and path.suffix in TEST_SUFFIX_FOR
        and not is_test_file(path)
    ]
    return sorted(tools, key=lambda path: path.name.lower())


def reported_tests(output):
    """Return the test count a run reported, or 0 when it named none.

    unittest prints "Ran N tests"; the one custom reporter in tools/ prints one
    PASS line per group. Either form proves that at least one test ran.
    """
    counts = [int(match) for match in RAN_PATTERN.findall(output)]
    if counts:
        return counts[-1]
    return len(TEST_REPORT_PATTERN.findall(output))


def failure_detail(output):
    for line in output.splitlines():
        stripped = line.strip()
        if stripped.startswith(("FAIL:", "ERROR:")):
            return stripped[:200]
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    return lines[-1][:200] if lines else "no output"


def run_test(path, timeout):
    started = time.monotonic()
    try:
        completed = subprocess.run(
            [sys.executable, str(path)],
            cwd=str(ROOT),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return None, "", True, time.monotonic() - started
    except OSError as exc:
        return 127, f"cannot start {path.name}: {exc}", False, time.monotonic() - started
    output = (completed.stdout or "") + (completed.stderr or "")
    return completed.returncode, output, False, time.monotonic() - started


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--timeout",
        type=float,
        default=DEFAULT_TIMEOUT_SECONDS,
        help=f"seconds allowed per Python test file (default {DEFAULT_TIMEOUT_SECONDS:g})",
    )
    args = parser.parse_args(argv)
    if args.timeout <= 0:
        parser.error("--timeout must be greater than zero")

    failures = 0
    tools = tool_files()
    covered = 0
    allowed = 0

    print(f"tool-coverage: checking {len(tools)} tool script(s) in tools/")
    for tool in tools:
        test = expected_test(tool)
        if test.is_file():
            covered += 1
            print(f"COVERED  {tool.name} -> {test.name}")
            continue
        reason = ALLOWLIST.get(tool.name)
        if reason:
            allowed += 1
            print(f"ALLOWED  {tool.name}: {reason}")
            continue
        failures += 1
        print(f"UNTESTED {tool.name}: no {test.name} and no allowlist reason")

    known_names = {tool.name for tool in tools}
    for name, reason in ALLOWLIST.items():
        tool = TOOLS_DIR / name
        test = expected_test(tool) if tool.suffix in TEST_SUFFIX_FOR else None
        if name not in known_names:
            failures += 1
            print(f"STALE-ALLOWLIST {name}: no such tool script")
        elif test is not None and test.is_file():
            failures += 1
            print(f"STALE-ALLOWLIST {name}: {test.name} exists; remove the allowlist entry")
        if not reason.strip():
            failures += 1
            print(f"STALE-ALLOWLIST {name}: empty reason")

    tests = sorted(TOOLS_DIR.glob("*.test.py"), key=lambda path: path.name.lower())
    ran = 0
    reported = 0
    windows_failures = 0
    print(f"tool-coverage: running {len(tests)} Python test file(s)")
    for test in tests:
        if test.resolve() == SELF:
            print(f"SELF     {test.name}: skipped; this gate runs the remaining loop")
            continue
        ran += 1
        code, output, timed_out, elapsed = run_test(test, args.timeout)
        count = reported_tests(output)
        if timed_out:
            failures += 1
            print(f"TIMEOUT  {test.name}: exceeded {args.timeout:g}s")
            continue
        if count == 0:
            failures += 1
            print(f"ZERO-TEST {test.name}: reported 0 tests")
            continue
        reported += 1
        if code != 0:
            if os.name == "nt" and test.name in KNOWN_WINDOWS_FAILURES:
                windows_failures += 1
                print(
                    f"WINDOWS  {test.name}: {count} test(s), exit {code}; "
                    f"known Windows-only failure ({KNOWN_WINDOWS_FAILURES[test.name]})"
                )
            else:
                failures += 1
                print(
                    f"FAIL     {test.name}: {count} test(s), exit {code}; "
                    f"{failure_detail(output)}"
                )
            continue
        print(f"PASS     {test.name}: {count} test(s) in {elapsed:.2f}s")

    print(
        f"tool-coverage: {len(tools)} tool(s): {covered} covered, {allowed} allowlisted; "
        f"{ran} Python test file(s) ran, {reported} reported at least one test, "
        f"{windows_failures} known Windows-only failure(s), {failures} failure(s)"
    )
    return 0 if failures == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
