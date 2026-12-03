"""Offline CLI test for pe_census.py."""

import tempfile
import unittest
from pathlib import Path

from pe_test_fixture import run_tool, write_pe_fixture


class PeCensusTest(unittest.TestCase):
    def test_full_census_reports_static_import_and_named_exports(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(Path(directory))
            report = run_tool("pe_census.py", fixture, "--full")

        header, _, details = report.partition("\n== exports ==\n")
        exports, _, imports = details.partition("\n== full import census ==\n")
        self.assertIn("machine: 0x8664", header.splitlines())
        self.assertIn("imported_dlls: 1; delay_imported_dlls: 0", header.splitlines())
        self.assertEqual(
            exports.rstrip().splitlines(),
            ["  FixtureAlpha rva=0x1104", "  FixtureBeta rva=0x1100"],
        )
        self.assertEqual(
            imports.strip().splitlines(), ["[KERNEL32.dll]", "  GetCurrentProcessId"]
        )


if __name__ == "__main__":
    unittest.main()
