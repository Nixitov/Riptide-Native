"""Synthetic tests for xmem-replay-parity.py; run with python3."""

import importlib.util
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location(
    "xmem_replay_parity", "tools/xmem-replay-parity.py"
)
parity = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(parity)


def trace(*rows):
    return io.StringIO("".join(
        '{"fn":"XMemMapPhysicalPages","seq":%d,"frame":%d,'
        '"address":"0x%x","n":1,"pages":[%d]}\n' % row
        for row in rows
    ))


def transcript(*rows):
    return io.StringIO("XMem replay (local, LowMemory)\nfailures: 0\n"
                       "applied one-page map transcript (seq frame VA trace-page):\n" +
                       "".join(f"{seq} {frame} 0x{address:x} {page}\n"
                               for seq, frame, address, page in rows))


class ReplayParityTest(unittest.TestCase):
    def test_unsigned_u64_bounds_preserve_decimal_and_hex_forms(self):
        maximum = 2**64 - 1
        self.assertEqual(parity.number(maximum), maximum)
        self.assertEqual(parity.number(str(maximum)), maximum)
        self.assertEqual(parity.number(hex(maximum)), maximum)

    def test_out_of_range_numbers_are_cli_input_errors_without_parity(self):
        cases = (
            ("trace", '{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,'
             '"address":"0x10000","n":1,"pages":["-1"]}\n',
             transcript().getvalue(), False, "trace line 1: seq=7: invalid unsigned number: -1\n"),
            ("transcript", trace((7, 0, 0x10000, 20)).getvalue(),
             transcript((7, 0, 0x10000, 20)).getvalue().replace(
                 "7 0 0x10000 20", f"7 0 {2**64} 20"), False,
             f"transcript line 4: invalid unsigned number: {2**64}\n"),
            ("scatter", '{"fn":"XMemMapPhysicalPagesScatter","seq":"0x10000000000000000",'
             '"frame":0,"n":1,"addresses":["0x10000"],"pages":[20]}\n',
             "XMem replay (synthetic)\n"
             "applied scatter map transcript (seq frame [VA trace-page]...):\n7 0 0x10000 20\n",
             True, f"trace line 1: invalid unsigned number: {2**64}\n"),
        )
        for label, raw_trace, raw_transcript, scatter, diagnostic in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as directory:
                trace_path = Path(directory) / "trace.jsonl"
                transcript_path = Path(directory) / "transcript.txt"
                trace_path.write_text(raw_trace, encoding="utf-8")
                transcript_path.write_text(raw_transcript, encoding="utf-8")
                command = [sys.executable, SPEC.origin]
                if scatter:
                    command.append("--scatter")
                command.extend([trace_path, transcript_path])
                result = subprocess.run(command, capture_output=True, text=True, check=False)
            self.assertEqual(result.returncode, 2, label)
            self.assertEqual(result.stderr, diagnostic, label)
            self.assertEqual(result.stdout, "", label)

    def test_incomplete_one_page_trace_record_is_a_cli_input_error(self):
        malformed = (
            ('{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,'
             '"address":"0x10000","n":1}', "missing pages array"),
            ('{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,'
             '"address":"0x10000","n":1,"pages":"bad"}', "pages must be an array or null"),
            ('{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,'
             '"address":"0x10000","n":1,"pages":[]}', "n=1 requires exactly one page"),
            ('{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,'
             '"address":"0x10000","n":1,"pages":[20,30]}', "n=1 requires exactly one page"),
        )
        for record, message in malformed:
            with self.subTest(message=message, record=record):
                with tempfile.TemporaryDirectory() as directory:
                    trace_path = Path(directory) / "trace.jsonl"
                    transcript_path = Path(directory) / "transcript.txt"
                    trace_path.write_text(record + "\n", encoding="utf-8")
                    transcript_path.write_text(transcript().getvalue(), encoding="utf-8")
                    result = subprocess.run(
                        [sys.executable, SPEC.origin, trace_path, transcript_path],
                        capture_output=True, text=True, check=False,
                    )
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stderr, f"trace line 1: seq=7: {message}\n")
                self.assertEqual(result.stdout, "")

    def test_explicit_null_and_valid_multi_page_trace_rows_stay_excluded(self):
        source = io.StringIO(
            '{"fn":"XMemMapPhysicalPages","seq":7,"frame":0,"address":"0x10000",'
            '"n":1,"pages":null}\n'
            '{"fn":"XMemMapPhysicalPages","seq":8,"frame":0,"address":"0x20000",'
            '"n":2,"pages":[20,30]}\n'
        )
        self.assertEqual(parity.trace_rows(source), [])

    def test_correct_order_passes(self):
        rows = [(1, 0, 0x10000, 20), (2, 0, 0x20000, 30)]
        self.assertTrue(parity.check(parity.trace_rows(trace(*rows)),
                                     parity.transcript_rows(transcript(*rows)), io.StringIO()))

    def test_one_page_mode_ignores_the_following_scatter_section(self):
        rows = [(1, 0, 0x10000, 20)]
        combined = io.StringIO(
            transcript(*rows).getvalue()
            + "applied scatter map transcript (seq frame [VA trace-page]...):\n2 0\n"
        )
        self.assertEqual(parity.transcript_rows(combined), rows)

    def test_permutation_with_identical_totals_fails_and_names_divergence(self):
        rows = [(1, 0, 0x10000, 20), (2, 0, 0x20000, 30)]
        output = io.StringIO()
        self.assertFalse(parity.check(parity.trace_rows(trace(*rows)),
                                      parity.transcript_rows(transcript(*rows[::-1])), output))
        self.assertIn("first divergence at row 1", output.getvalue())
        self.assertIn("seq=1 frame=0 VA=0x10000 trace-page=20", output.getvalue())
        self.assertIn("seq=2 frame=0 VA=0x20000 trace-page=30", output.getvalue())

    def test_duplicate_and_missing_rows_are_named(self):
        rows = [(1, 0, 0x10000, 20), (2, 0, 0x20000, 30)]
        actual = [rows[0], rows[0]]
        output = io.StringIO()
        self.assertFalse(parity.check(rows, actual, output))
        self.assertIn("missing (1): seq=2 frame=0 VA=0x20000 trace-page=30", output.getvalue())
        self.assertIn("extra (1): seq=1 frame=0 VA=0x10000 trace-page=20", output.getvalue())


def run_scatter(raw, rows):
    with tempfile.TemporaryDirectory() as directory:
        trace_path = Path(directory) / "trace.jsonl"
        transcript_path = Path(directory) / "transcript.txt"
        trace_path.write_text(raw, encoding="utf-8")
        transcript_path.write_text(
            "XMem replay (synthetic)\n"
            "applied scatter map transcript (seq frame [VA trace-page]...):\n" + rows,
            encoding="utf-8",
        )
        return subprocess.run(
            [sys.executable, SPEC.origin, "--scatter", trace_path, transcript_path],
            capture_output=True, text=True, check=False,
        )


class ScatterParityTest(unittest.TestCase):
    raw = (
        '{"fn":"XMemScatterEmbeddedGPUMemory","seq":9,"frame":0,'
        '"n":3,"addresses":["0x30000","0x10000","0x30000"],"pages":[32,null,"0x30"]}\n'
        '{"fn":"XMemMapPhysicalPages","seq":10,"frame":0,"address":"0x10000","n":1,"pages":[32]}\n'
        '{"fn":"XMemSetDescriptorUpdateScatterInfo","seq":3,"frame":89,'
        '"n":2,"address":["0x20000","0x10000"],"pages":null}\n'
    )
    rows = "9 0 0x30000 32 0x10000 0 0x30000 48\n3 89 0x20000 0 0x10000 0\n"

    def test_empty_scatter(self):
        raw = ('{"fn":"XMemMapPhysicalPagesScatter","seq":6,"frame":0,'
               '"n":0,"addresses":[],"pages":[]}\n')
        for trace, rows, count in (("", "", 0), (raw, "6 0\n", 1)):
            with self.subTest(calls=count):
                result = run_scatter(trace, rows)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f"trace: {count} scatter calls ({count} boot, 0 world); "
                              "0 non-zero entries, 0 zero/unmap entries", result.stdout)
                self.assertIn(f"parity: {count} applied scatter calls", result.stdout)

    def test_exact_match_in_trace_order(self):
        result = run_scatter(self.raw, self.rows)
        self.assertEqual(result.returncode, 0, result.stderr)
        counts = "2 scatter calls (1 boot, 1 world); 2 non-zero entries, 3 zero/unmap entries"
        self.assertIn(f"trace: {counts}\nreplay: {counts}", result.stdout)
        self.assertIn("parity: 2 applied scatter calls", result.stdout)

    def test_first_mismatch_per_call_with_identical_counts(self):
        result = run_scatter(
            self.raw, "9 0 0x30000 32 0x30000 48 0x10000 0\n3 89 0x10000 0 0x20000 0\n",
        )
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("scatter call 1 (seq=9 frame=0), entry 2: "
                      "expected VA=0x10000 trace-page=0; actual VA=0x30000 trace-page=48",
                      result.stdout)
        self.assertIn("scatter call 2 (seq=3 frame=89), entry 1: "
                      "expected VA=0x20000 trace-page=0; actual VA=0x10000 trace-page=0",
                      result.stdout)
        self.assertNotIn("entry 3:", result.stdout)

    def test_reordered_calls_fail(self):
        first, second = self.rows.splitlines()
        result = run_scatter(self.raw, f"{second}\n{first}\n")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("scatter call 1: expected seq=9 frame=0; actual seq=3 frame=89",
                      result.stdout)

    def test_truncated_call_reports_first_missing_entry(self):
        result = run_scatter(self.raw, self.rows.rsplit(" 0x10000 0", 1)[0] + "\n")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("scatter call 2 (seq=3 frame=89), entry 2: "
                      "expected VA=0x10000 trace-page=0; actual <missing>", result.stdout)

    def test_missing_call_reports_first_missing_entry(self):
        result = run_scatter(self.raw, self.rows.splitlines()[0] + "\n")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("scatter call 2: expected seq=3 frame=89; actual <missing>", result.stdout)
        self.assertIn("scatter call 2 (seq=3 frame=89), entry 1: "
                      "expected VA=0x20000 trace-page=0; actual <missing>", result.stdout)

    def test_truncated_source_array_is_rejected(self):
        result = run_scatter(self.raw.replace('"pages":null', '"pages":[0]'), self.rows)
        self.assertEqual(result.returncode, 2, result.stdout)
        self.assertIn("trace line 3: scatter seq=3: n must match the page array length",
                      result.stderr)


if __name__ == "__main__":
    unittest.main()
