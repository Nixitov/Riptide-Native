"""Offline CLI test for hle-module-diff.py."""

import tempfile
import unittest
from pathlib import Path

from pe_test_fixture import run_tool, write_pe_fixture


class HleModuleDiffTest(unittest.TestCase):
    def test_reports_unserved_dll_with_import_and_missing_export_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = write_pe_fixture(root)
            hle = root / "hle"
            ref = root / "ref"
            hle.mkdir()
            ref.mkdir()
            (hle / "ours.rs").write_text(
                'dlls: &["other.dll"]\nHleExport { name: "FixtureAlpha" }\n',
                encoding="utf-8",
            )
            (ref / "process.rs").write_text(
                'dlls: &["kernel32.dll"]\nhle_export!(FixtureAlpha)\nhle_export!(FixtureBeta)\n',
                encoding="utf-8",
            )
            report = run_tool("hle-module-diff.py", "--hle", hle, "--ref", ref, "--exe", fixture)

        _, _, details = report.partition("\n== reference modules with no DLL served by our HLE ==\n")
        unserved, _, _ = details.partition("\n== reference exports damped")
        lines = [" ".join(line.split()) for line in unserved.splitlines() if line.strip()]
        self.assertEqual(
            lines,
            [
                "process.rs imports= 1 exports missing= 1/ 2 dlls=kernel32.dll",
                "static imports behind unserved reference families: 1",
            ],
        )


if __name__ == "__main__":
    unittest.main()
