"""Synthetic CLI tests for analyze_xmem_trace.py; run with python3."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("analyze_xmem_trace.py")
SINGLE_MAP = {
    "fn": "XMemMapPhysicalPages",
    "seq": 0,
    "frame": 1,
    "address": "0x60000",
    "n": 1,
    "pages": [99],
}


def run_trace(calls):
    run = {
        "schema": 1,
        "layer": "synthetic",
        "date": "test",
    }
    with tempfile.TemporaryDirectory() as directory:
        trace_path = Path(directory) / "trace.jsonl"
        trace_path.write_text(
            "\n".join(json.dumps(record) for record in [run, *calls]) + "\n",
            encoding="utf-8",
        )
        return subprocess.run(
            [sys.executable, str(SCRIPT), str(trace_path)],
            capture_output=True,
            text=True,
            check=False,
            env={**os.environ, "TMPDIR": "/arboretum"},
        )


class AnalyzeXmemTraceTest(unittest.TestCase):
    def test_single_page_unmap_does_not_change_map_totals(self):
        result = run_trace([
            SINGLE_MAP,
            {**SINGLE_MAP, "seq": 1, "frame": 2, "address": "0x80000", "pages": None},
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 2,
                "addresses": ["0x10000", "0x20000"],
                "pages": [32, 0],
            },
        ])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("XMemMapPhysicalPages: 2\n", result.stdout)
        self.assertIn("count: 1 frames: [(1, 1)]\n", result.stdout)
        self.assertIn("virtual set: 0x60000 .. 0x60000 unique: 1\n", result.stdout)
        self.assertIn("physical pages: unique 1 range 99 .. 99", result.stdout)
        self.assertIn("== scatter maps ==\n"
                      "count: 1 frame0: 0 nonzero entries: 1 zero/unmap entries: 1",
                      result.stdout)

    def test_unmap_only_reports_zero_single_page_maps(self):
        result = run_trace([
            {**SINGLE_MAP, "pages": None},
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 1,
                "addresses": ["0x10000"],
                "pages": None,
            },
        ])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("XMemMapPhysicalPages: 1\n", result.stdout)
        self.assertIn("== single-page maps ==\ncount: 0 frames: []\n", result.stdout)
        self.assertNotIn("virtual set:", result.stdout)
        self.assertNotIn("physical pages:", result.stdout)
        self.assertIn("== scatter maps ==\n"
                      "count: 1 frame0: 0 nonzero entries: 0 zero/unmap entries: 1",
                      result.stdout)

    def test_boot_only_reports_zero_post_boot_single_page_maps(self):
        result = run_trace([
            {**SINGLE_MAP, "frame": 0},
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 0,
                "addresses": ["0x10000"],
                "pages": [32],
            },
        ])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("frame 0 calls: 2\n", result.stdout)
        self.assertIn("== single-page maps ==\ncount: 0 frames: []\n", result.stdout)
        self.assertNotIn("virtual set:", result.stdout)
        self.assertNotIn("physical pages:", result.stdout)
        self.assertIn("== scatter maps ==\n"
                      "count: 1 frame0: 1 nonzero entries: 1 zero/unmap entries: 0",
                      result.stdout)

    def test_null_scatter_pages_count_listed_addresses_as_unmaps(self):
        result = run_trace([
            SINGLE_MAP,
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 1,
                "addresses": ["0x10000", "0x20000"],
                "pages": [12, 0],
            },
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 1,
                "addresses": ["0x30000", "0x40000", "0x50000"],
                "pages": None,
            },
        ])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("count: 2 frame0: 0", result.stdout)
        self.assertIn("nonzero entries: 1 zero/unmap entries: 4", result.stdout)

    def test_explicit_page_list_keeps_per_entry_counting(self):
        result = run_trace([
            SINGLE_MAP,
            {
                "fn": "XMemMapPhysicalPagesScatter",
                "frame": 2,
                "addresses": ["0x10000", "0x20000", "0x30000"],
                "pages": [32, 0, None],
            },
        ])

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("count: 1 frame0: 0", result.stdout)
        self.assertIn("nonzero entries: 1 zero/unmap entries: 2", result.stdout)


if __name__ == "__main__":
    unittest.main()
