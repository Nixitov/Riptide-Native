#!/usr/bin/env python3
"""Run one command under a wall, capture its log, and write a compact report."""

from __future__ import annotations

import argparse
from collections import Counter
import os
import re
import shlex
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

COUNTER_KEYS = (
    "pso",
    "removed",
    "presents",
    "draws",
    "translated",
    "native_refused",
    "SetPipelineState",
)
MARKERS = ("Game State", "D3D12-PRESENT image")
COUNTER_RE = re.compile(r"\b(" + "|".join(COUNTER_KEYS) + r")=(\d+)\b")
PSO_OBJECT_RE = re.compile(r"^D3D12-PSO (?:graphics|compute) object=")
REMOVAL_TRANSITION_RE = re.compile(r"^DEVICE-REMOVED-TRANSITION\b")
REMOVAL_RE = re.compile(r"^DEVICE-REMOVED\b")
TRANSLATED_RE = re.compile(r"^SHADER-TRANSLATED\b")
NATIVE_REFUSED_RE = re.compile(
    r"^SHADER-PREPARE native console shader: native container ([0-9a-fA-F]+)"
)
SET_PIPELINE_RE = re.compile(r"^D3D12-LIST SetPipelineState\b")
SET_PIPELINE_BIND_RE = re.compile(r"^NATIVE-BIND pipeline\b")

STDOUT_LOG = "stdout.log"
STDERR_LOG = "stderr.log"
COMBINED_LOG = "combined.log"
REPORT = "wall-report.md"

TIMEOUT_CODE = 124
MISSING_CODE = 127
START_FAILED_CODE = 126
INVALID_CODE = 1


def command_text(argv):
    if os.name == "nt":
        return subprocess.list2cmdline(argv)
    return shlex.join(argv)


def pump(pipe, own_path, combined, lock):
    try:
        with open(own_path, "wb") as own:
            while True:
                chunk = pipe.readline()
                if not chunk:
                    break
                own.write(chunk)
                own.flush()
                with lock:
                    combined.write(chunk)
                    combined.flush()
    except (OSError, ValueError):
        return


def kill_tree(process):
    if os.name == "nt":
        try:
            subprocess.run(
                ["taskkill", "/F", "/T", "/PID", str(process.pid)],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                timeout=10,
                check=False,
            )
            return
        except (OSError, subprocess.SubprocessError):
            pass
    else:
        try:
            os.killpg(os.getpgid(process.pid), signal.SIGKILL)
            return
        except OSError:
            pass
    try:
        process.kill()
    except OSError:
        pass


def marker_hit(marker, line):
    if marker == "Game State":
        return re.match(r"^\s*Game\s*State\s*:", line, re.IGNORECASE) is not None
    stripped = line.lstrip()
    if not stripped.startswith("D3D12-PRESENT image "):
        return False
    rest = stripped.removeprefix("D3D12-PRESENT image ")
    return not (rest.startswith("copy failed") or rest.startswith("plane "))


def crash_log_texts(out):
    try:
        paths = sorted(Path(out).rglob("*.crash.log"))
    except OSError:
        return []
    texts = []
    for path in paths[:20]:
        try:
            texts.append(path.read_text(encoding="utf-8", errors="replace"))
        except OSError:
            continue
    return texts


def analyse(text, extra_texts=()):
    lines = text.splitlines()
    all_lines = lines + [
        line for extra in extra_texts for line in extra.splitlines()
    ]
    counters = {}
    for line in all_lines:
        for match in COUNTER_RE.finditer(line):
            key = match.group(1)
            counters[key] = max(counters.get(key, 0), int(match.group(2)))

    def bump(key, value):
        counters[key] = max(counters.get(key, 0), value)

    pso_objects = sum(1 for line in all_lines if PSO_OBJECT_RE.match(line))
    if pso_objects:
        bump("pso", pso_objects)

    transitions = sum(1 for line in all_lines if REMOVAL_TRANSITION_RE.match(line))
    observations = sum(1 for line in all_lines if REMOVAL_RE.match(line))
    if transitions or observations:
        bump("removed", transitions or observations)

    translated = sum(1 for line in all_lines if TRANSLATED_RE.match(line))
    if translated:
        bump("translated", translated)

    refused = [
        match.group(1)
        for line in all_lines
        if (match := NATIVE_REFUSED_RE.match(line)) is not None
    ]
    native_lines = sum(
        1 for line in all_lines if line.startswith("SHADER-PREPARE native console shader:")
    )
    if refused or native_lines:
        bump("native_refused", len(set(refused)) if refused else native_lines)

    set_calls = sum(
        1
        for line in all_lines
        if SET_PIPELINE_RE.match(line) or SET_PIPELINE_BIND_RE.match(line)
    )
    if set_calls:
        bump("SetPipelineState", set_calls)
    elif any("SetPipelineState" in line for line in all_lines):
        counters.setdefault("SetPipelineState", 0)

    markers = {}
    for line in all_lines:
        for marker in MARKERS:
            if marker_hit(marker, line):
                count, _ = markers.get(marker, (0, ""))
                markers[marker] = (count + 1, line.strip())
    return lines, counters, markers


def last_line(lines, prefix):
    found = None
    for line in lines:
        if line.lstrip().startswith(prefix):
            found = line.strip()
    return found


def first_line(lines, prefix):
    for line in lines:
        if line.lstrip().startswith(prefix):
            return line.strip()
    return None


def triage_verdict(log_path):
    triage = Path(__file__).resolve().with_name("triage.py")
    try:
        result = subprocess.run(
            [sys.executable, str(triage), str(log_path)],
            capture_output=True,
            text=True,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return f"triage unavailable: {exc}"
    if result.returncode != 0:
        return f"triage failed (exit {result.returncode})"
    for line in result.stdout.splitlines():
        if line.startswith("verdict: "):
            return line.removeprefix("verdict: ")
    return "triage returned no verdict"


def render_report(command, cwd, result, elapsed, log_text, counters, markers, lines, verdict):
    report = [
        "# Wall report",
        "",
        f"- command: `{command}`",
        f"- cwd: `{cwd}`",
        f"- result: {result}",
        f"- duration: {elapsed:.2f}s",
        f"- log: {log_text}",
        "",
        "## Counters",
        "",
    ]
    for key in COUNTER_KEYS:
        value = counters.get(key)
        report.append(f"- {key}={value}" if value is not None else f"- {key}=absent")
    for marker in MARKERS:
        hit = markers.get(marker)
        if hit is None:
            report.append(f"- {marker}: absent")
        else:
            count, last = hit
            report.append(f"- {marker}: {count} line(s), last: {last}")
    report += ["", "## Walls", ""]
    for label, value in (
        ("last MISSING-CALL", last_line(lines, "MISSING-CALL")),
        ("last BREAKPOINT", last_line(lines, "BREAKPOINT")),
        ("first DEVICE-REMOVED", first_line(lines, "DEVICE-REMOVED")),
    ):
        report.append(f"- {label}: {value if value is not None else 'absent'}")
    report += ["", "## Triage", "", f"verdict: {verdict}"]
    return "\n".join(report) + "\n"


def write_report(out, text):
    try:
        (out / REPORT).write_text(text, encoding="utf-8")
    except OSError as exc:
        print(f"run-wall: cannot write {out / REPORT}: {exc}", file=sys.stderr)
        return False
    return True


def repeat_runs(args, parser):
    if args.repeat < 1:
        parser.error("--repeat must be positive")
    if args.repeat == 1:
        return None
    out = Path(args.out)
    cwd = os.path.realpath(args.cwd or os.curdir)
    outcomes = []
    presents = Counter()
    invalid = 0
    labeled = 0
    marker_runs = 0
    script = str(Path(__file__).resolve())
    for number in range(1, args.repeat + 1):
        run_out = out / f"run-{number:02d}"
        command = [
            sys.executable, script, "--timeout", str(args.timeout), "--out", str(run_out)
        ]
        if args.cwd:
            command += ["--cwd", args.cwd]
        if args.allow_empty:
            command.append("--allow-empty")
        command += ["--", *args.command]
        result = subprocess.run(command, check=False)
        try:
            text = (run_out / COMBINED_LOG).read_text(encoding="utf-8", errors="replace")
        except OSError:
            text = ""
        lines, counters, markers = analyse(text)
        if markers:
            marker_runs += 1
        removal = next(
            (line.strip() for line in lines
             if line.lstrip().startswith("DEVICE-REMOVED")
             and re.search(r"\bfirst=true\b", line)),
            None,
        )
        valid = result.returncode == 0 and bool(text.strip())
        if not valid:
            invalid += 1
            outcome = "invalid capture"
        elif not markers:
            outcome = "no marker observed"
        elif removal is None:
            outcome = "no transition observed"
        else:
            match = re.search(r"\blabel=([^\s]+)", removal)
            if match:
                labeled += 1
                outcome = match.group(1)
            else:
                outcome = "transition (label absent)"
        if "presents" in counters:
            presents[counters["presents"]] += 1
        outcomes.append(f"- run {number}: {outcome}")
    report = [
        "# Repeated wall report", "", f"- command: `{command_text(args.command)}`",
        f"- cwd: `{cwd}`",
        f"- per-run timeout: {args.timeout}s",
        f"- runs: {labeled}/{args.repeat} with a first DEVICE-REMOVED-TRANSITION label",
        "", "## Per-run outcomes", "", *outcomes, "", "## Presents distribution", "",
    ]
    if presents:
        report.extend(
            f"- presents={value}: {count}/{args.repeat} run(s)"
            for value, count in sorted(presents.items())
        )
    else:
        report.append("- unavailable")
    report += ["", f"- invalid captures: {invalid}/{args.repeat}", ""]
    try:
        out.mkdir(parents=True, exist_ok=True)
        (out / REPORT).write_text("\n".join(report), encoding="utf-8")
    except OSError as exc:
        print(f"run-wall: cannot write repeated report in {out}: {exc}", file=sys.stderr)
        return 2
    print(f"run-wall: repeated report={out / REPORT}")
    failures = []
    if invalid and not args.allow_empty:
        failures.append(f"invalid captures: {invalid}/{args.repeat}")
    if marker_runs == 0 and (args.require_markers or not args.allow_empty):
        failures.append(f"no marker in {args.repeat} run(s)")
    if failures:
        print(f"run-wall: {'; '.join(failures)}; report={out / REPORT}", file=sys.stderr)
        return INVALID_CODE
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--timeout", type=float, required=True, help="seconds before the command is killed"
    )
    parser.add_argument("--out", required=True, help="directory for logs and the wall report")
    parser.add_argument(
        "--repeat",
        type=int,
        default=1,
        help="run the command N times in separate directories",
    )
    parser.add_argument(
        "--require-markers",
        action="store_true",
        help="fail unless the capture contains a Game State or D3D12-PRESENT image line",
    )
    parser.add_argument(
        "--allow-empty",
        "--permissive",
        dest="allow_empty",
        action="store_true",
        help="keep the permissive behaviour: do not fail an empty capture or a "
        "repeated run without a marker",
    )
    parser.add_argument("--cwd", help="working directory for the command")
    parser.add_argument("command", nargs=argparse.REMAINDER, help="command and arguments after --")
    args = parser.parse_args()

    if args.command and args.command[0] == "--":
        args.command = args.command[1:]
    if not args.command:
        parser.error("missing command after --")
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.repeat > 1:
        return repeat_runs(args, parser)
    if args.repeat < 1:
        parser.error("--repeat must be positive")

    out = Path(args.out)
    try:
        out.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        print(f"run-wall: cannot create {out}: {exc}", file=sys.stderr)
        return 2

    if args.cwd is not None:
        cwd = Path(args.cwd)
        if not cwd.is_dir():
            print(f"run-wall: cwd not found: {args.cwd}", file=sys.stderr)
            return 2
    else:
        cwd = Path.cwd()
    cwd_text = str(cwd.resolve())

    stdout_path = out / STDOUT_LOG
    stderr_path = out / STDERR_LOG
    combined_path = out / COMBINED_LOG
    try:
        for path in (stdout_path, stderr_path, combined_path):
            path.write_bytes(b"")
    except OSError as exc:
        print(f"run-wall: cannot write logs in {out}: {exc}", file=sys.stderr)
        return 2

    started = time.monotonic()
    popen_kwargs = {}
    if os.name == "posix":
        popen_kwargs["start_new_session"] = True
    try:
        process = subprocess.Popen(
            args.command,
            cwd=str(cwd),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            **popen_kwargs,
        )
    except FileNotFoundError:
        elapsed = time.monotonic() - started
        name = args.command[0]
        print(f"run-wall: executable not found: {name}", file=sys.stderr)
        report = render_report(
            command_text(args.command),
            cwd_text,
            f"not run: executable not found: {name}",
            elapsed,
            "not captured",
            {},
            {},
            [],
            "not run",
        )
        if not write_report(out, report):
            return 2
        return MISSING_CODE
    except OSError as exc:
        elapsed = time.monotonic() - started
        name = args.command[0]
        print(f"run-wall: could not start {name}: {exc}", file=sys.stderr)
        report = render_report(
            command_text(args.command),
            cwd_text,
            f"not run: could not start {name}: {exc}",
            elapsed,
            "not captured",
            {},
            {},
            [],
            "not run",
        )
        if not write_report(out, report):
            return 2
        return START_FAILED_CODE

    timed_out = False
    lock = threading.Lock()
    with open(combined_path, "wb") as combined:
        readers = [
            threading.Thread(
                target=pump,
                args=(process.stdout, stdout_path, combined, lock),
                daemon=True,
            ),
            threading.Thread(
                target=pump,
                args=(process.stderr, stderr_path, combined, lock),
                daemon=True,
            ),
        ]
        for reader in readers:
            reader.start()
        try:
            process.wait(timeout=args.timeout)
        except subprocess.TimeoutExpired:
            timed_out = True
            kill_tree(process)
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                pass
        elapsed = time.monotonic() - started
        for reader in readers:
            reader.join(timeout=5)
        for pipe in (process.stdout, process.stderr):
            if pipe is not None:
                try:
                    pipe.close()
                except OSError:
                    pass
        for reader in readers:
            reader.join(timeout=1)

    try:
        text = combined_path.read_text(encoding="utf-8", errors="replace")
    except OSError as exc:
        print(f"run-wall: cannot read {combined_path}: {exc}", file=sys.stderr)
        text = ""
    crash_texts = crash_log_texts(out)
    lines, counters, markers = analyse(text, crash_texts)

    if timed_out:
        code = TIMEOUT_CODE
        result = f"timed out after {args.timeout:g}s (killed)"
    else:
        code = process.returncode if process.returncode is not None else 0
        result = f"exit {code}"

    capture_errors = []
    if not text.strip() and not args.allow_empty:
        capture_errors.append("empty capture")
    if args.require_markers and not markers:
        capture_errors.append("required marker missing")
    if capture_errors:
        result = f"{result}; {'; '.join(capture_errors)}"
        if code == 0:
            code = INVALID_CODE

    if lines:
        log_text = f"{len(lines)} line(s)"
    else:
        log_text = "empty"
    if crash_texts:
        log_text += f"; crash logs: {len(crash_texts)}"

    report = render_report(
        command_text(args.command),
        cwd_text,
        result,
        elapsed,
        log_text,
        counters,
        markers,
        lines,
        triage_verdict(combined_path),
    )
    if not write_report(out, report):
        return 2

    status = f"run-wall: {result}; report={out / REPORT}"
    if capture_errors:
        print(status, file=sys.stderr)
    else:
        print(status)
    return code


if __name__ == "__main__":
    raise SystemExit(main())
