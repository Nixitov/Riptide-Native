"""Synthetic converter tests. Run with python3 tools/xmem_trace_to_events.test.py."""

import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from xmem_trace_to_events import convert


class ConvertTest(unittest.TestCase):
    def test_scatter_aliases_convert_through_cli(self):
        source = (
            '{"fn":"XMemScatterEmbeddedGPUMemory","seq":9,"frame":0,'
            '"n":3,"addresses":["0x30000","0x10000","0x30000"],"pages":[32,null,"0x30"]}\n'
            '{"fn":"XMemMapPhysicalPagesScatter","seq":10,"frame":0,'
            '"n":1,"addresses":["0x10000"],"pages":[32]}\n'
            '{"fn":"XMemSetDescriptorUpdateScatterInfo","seq":3,"frame":89,'
            '"n":2,"address":["0x20000","0x10000"],"pages":null}\n'
        )
        with tempfile.TemporaryDirectory() as directory:
            trace = Path(directory) / "trace.jsonl"
            trace.write_text(source, encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(Path(__file__).with_name("xmem_trace_to_events.py")), str(trace)],
                capture_output=True,
                text=True,
                check=False,
            )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "9 0 XMemMapPhysicalPagesScatter addresses=196608,65536,196608 n=3 pages=32,0,48\n"
            "10 0 XMemMapPhysicalPagesScatter addresses=65536 n=1 pages=32\n"
            "3 89 XMemMapPhysicalPagesScatter addresses=131072,65536 n=2 pages=0,0\n",
        )

    def test_call_marker_is_fn_and_file_order_is_preserved(self):
        source = io.StringIO(
            '{"kind":"call","seq":1}\n'
            '{"kind":"call","fn":"XMemVirtualAlloc","kind":"0x2000",'
            '"seq":5,"frame":0,"base":null,"at":"0x10000","size":65536,"flags":"0x0"}\n'
            '{"kind":"call","fn":"XMemAllocatePhysicalPages","seq":6,"frame":0,"pages":[80,96]}\n'
            '{"fn":"XMemMapPhysicalPages","seq":9,"frame":1,"address":"0x30000","n":1,"pages":[80]}\n'
            '{"fn":"XMemMapPhysicalPagesScatter","seq":8,"frame":1,'
            '"addresses":["0x30000","0x10000","0x20000"],"n":3,"pages":[0,96,null]}\n'
            '{"fn":"XMemMapPhysicalPagesScatter","seq":10,"frame":1,'
            '"addresses":["0x10000"],"n":1,"pages":null}\n'
            '{"kind":"call","fn":"VirtualFree","seq":11,"frame":1,'
            '"kind":"0x8000","address":"0x10000","size":0,"return":1}\n'
            '{"fn":"XMemAlloc","seq":12,"frame":1}\n'
            '{"fn":"XMemFree","seq":13,"frame":1}\n'
            '{"fn":"D3D12ConfigureVirtualMemoryX","seq":14,"frame":1,"page_table_pages":2}\n'
            '{"fn":"XMemGetWorkingSetStatistics","seq":15,"frame":1}\n'
        )
        output = io.StringIO()
        convert(source, output)
        self.assertEqual(
            output.getvalue(),
            "5 0 XMemVirtualAlloc at=65536 size=65536 kind=8192 flags=0\n"
            "6 0 XMemAllocatePhysicalPages pages=80,96\n"
            "9 1 XMemMapPhysicalPages address=196608 n=1 pages=80\n"
            "8 1 XMemMapPhysicalPagesScatter addresses=196608,65536,131072 n=3 pages=0,96,0\n"
            "10 1 XMemMapPhysicalPagesScatter addresses=65536 n=1 pages=0\n"
            "11 1 VirtualFree address=65536 size=0 kind=32768 return=1\n"
            "12 1 XMemAlloc\n"
            "13 1 XMemFree\n"
            "14 1 D3D12ConfigureVirtualMemoryX page_table_pages=2\n"
            "15 1 XMemGetWorkingSetStatistics\n",
        )


if __name__ == "__main__":
    unittest.main()
