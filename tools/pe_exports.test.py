"""Offline CLI test for pe_exports.py."""

import tempfile
import unittest
from pathlib import Path

from pe_test_fixture import run_tool, write_pe_fixture


class PeExportsTest(unittest.TestCase):
    def test_selected_ordinals_report_named_exports(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = write_pe_fixture(Path(directory))
            report = run_tool("pe_exports.py", fixture, "7", "8")

        lines = report.splitlines()
        self.assertIn("name: fixture.dll", lines)
        self.assertIn("ordinal_base: 7 functions: 2 names: 2", lines)
        self.assertEqual(
            [line for line in lines if line.startswith("  #")],
            ["  #7 -> FixtureBeta", "  #8 -> FixtureAlpha"],
        )
        self.assertIn("exported: 2", lines)


if __name__ == "__main__":
    unittest.main()
