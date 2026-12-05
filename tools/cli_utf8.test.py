"""Offline tests for CLI output under a legacy Windows code page.

Every CLI run sets PYTHONIOENCODING explicitly, so the result does not depend
on the console's active code page. The Unicode directory is created inside the
test's temporary root and contains no title data.
"""

import importlib.util
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from pe_test_fixture import write_pe_fixture

TOOLS = Path(__file__).resolve().parent
ROOT = TOOLS.parent
LEGACY = "cp1252"
UTF8 = "utf-8"
UNICODE = "\u03a9"


def _helper():
    path = TOOLS / "cli_utf8.py"
    spec = importlib.util.spec_from_file_location("cli_utf8_under_test", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def run_tool(name, *args, encoding=LEGACY):
    env = os.environ.copy()
    env["PYTHONIOENCODING"] = encoding
    env.pop("PYTHONUTF8", None)
    return subprocess.run(
        [sys.executable, str(TOOLS / name), *map(str, args)],
        cwd=ROOT,
        env=env,
        capture_output=True,
        text=True,
        encoding=UTF8,
        errors="replace",
        timeout=30,
        check=False,
    )


def unicode_root(directory):
    root = Path(directory) / UNICODE
    root.mkdir()
    return root


class _Stream:
    def __init__(self):
        self.calls = []

    def reconfigure(self, **kwargs):
        self.calls.append(kwargs)


class HelperTest(unittest.TestCase):
    def test_configures_both_streams_for_utf8_with_backslashreplace(self):
        stdout, stderr = _Stream(), _Stream()
        with mock.patch.object(sys, "stdout", stdout), mock.patch.object(
            sys, "stderr", stderr
        ):
            _helper().configure_utf8_stdio()

        self.assertEqual(
            stdout.calls,
            [
                {
                    "encoding": UTF8,
                    "errors": "backslashreplace",
                    "newline": None,
                }
            ],
        )
        self.assertEqual(
            stderr.calls,
            [{"encoding": UTF8, "errors": "backslashreplace"}],
        )

    def test_forwards_the_stdout_newline_choice_and_leaves_stderr_alone(self):
        stdout, stderr = _Stream(), _Stream()
        with mock.patch.object(sys, "stdout", stdout), mock.patch.object(
            sys, "stderr", stderr
        ):
            _helper().configure_utf8_stdio(newline="\n")

        self.assertEqual(stdout.calls[0]["newline"], "\n")
        self.assertNotIn("newline", stderr.calls[0])


class UnicodePathTest(unittest.TestCase):
    def test_pe_census_reads_a_valid_pe_under_a_unicode_path(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(unicode_root(directory))
            completed = run_tool("pe_census.py", fixture)

        output = completed.stdout + completed.stderr
        self.assertEqual(completed.returncode, 0, output)
        self.assertNotIn("UnicodeEncodeError", output)
        self.assertNotIn("Traceback", output)
        self.assertIn(f"file: {fixture}", completed.stdout)

    def test_pe_exports_reads_a_valid_pe_under_a_unicode_path(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(unicode_root(directory))
            completed = run_tool("pe_exports.py", fixture, "7")

        output = completed.stdout + completed.stderr
        self.assertEqual(completed.returncode, 0, output)
        self.assertNotIn("UnicodeEncodeError", output)
        self.assertNotIn("Traceback", output)
        self.assertIn(f"file: {fixture}", completed.stdout)
        self.assertIn("  #7 -> FixtureBeta", completed.stdout)

    def test_wall_probe_reads_a_valid_pe_under_a_unicode_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = unicode_root(directory)
            fixture = write_pe_fixture(root)
            hle = root / "hle"
            hle.mkdir()
            (hle / "title.rs").write_text(
                'dlls: &["KERNEL32.dll"]\n'
                'HleExport { name: "GetCurrentProcessId" }\n',
                encoding=UTF8,
            )
            completed = run_tool(
                "wall-probe.py", "--exe", fixture, "--hle", hle, "--top", "5"
            )

        output = completed.stdout + completed.stderr
        self.assertEqual(completed.returncode, 0, output)
        self.assertNotIn("UnicodeEncodeError", output)
        self.assertNotIn("Traceback", output)
        self.assertIn(f"image: {fixture}", completed.stdout)

    def test_capture_report_names_a_malformed_report_under_a_unicode_path(self):
        with tempfile.TemporaryDirectory() as directory:
            root = unicode_root(directory)
            list_path = root / "list.toml"
            list_path.write_text(
                "[[regression]]\n"
                'id = "a"\n'
                'title = "a"\n'
                'owner = "tester"\n'
                'status = "open"\n'
                'expected = "a-ref.png"\n'
                'actual = "a-actual.png"\n',
                encoding=UTF8,
            )
            bad = root / "a.compare.json"
            bad.write_text("{", encoding=UTF8)
            completed = run_tool(
                "capture-report.py", "--dir", root, "--list", list_path
            )

        output = completed.stdout + completed.stderr
        self.assertEqual(completed.returncode, 1, output)
        self.assertNotIn("UnicodeEncodeError", output)
        self.assertNotIn("Traceback", output)
        self.assertIn(f"{bad}: malformed JSON", completed.stderr)
        self.assertIn("compared: 0", completed.stdout)


class AsciiInvarianceTest(unittest.TestCase):
    def test_pe_census_ascii_report_does_not_depend_on_the_code_page(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(Path(directory))
            legacy = run_tool("pe_census.py", fixture, encoding=LEGACY)
            utf8 = run_tool("pe_census.py", fixture, encoding=UTF8)

        self.assertEqual(legacy.returncode, 0, legacy.stderr)
        self.assertEqual(legacy.stdout, utf8.stdout)
        self.assertEqual(legacy.stderr, utf8.stderr)


if __name__ == "__main__":
    unittest.main()
