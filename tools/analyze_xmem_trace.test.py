"""Synthetic CLI tests for analyze_xmem_trace.py; run with python3."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("analyze_xmem_trace.py")


def run_trace(calls):
    run = {
        "schema": 1,
        "layer": "synthetic",
        "date": "test",
    }
    with tempfile.TemporaryDirectory() as directory:
        trace_path = Path(directory) / "trace.jsonl"
        trace_path.write_text(
            "\n".join(json.dumps(record) for record in [
                run,
                {
                    "fn": "XMemMapPhysicalPages",
                    "seq": 0,
                    "frame": 1,
                    "address": "0x60000",
                    "n": 1,
                    "pages": [99],
                },
                *calls,
            ]) + "\n",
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
    def test_null_scatter_pages_count_listed_addresses_as_unmaps(self):
        result = run_trace([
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
