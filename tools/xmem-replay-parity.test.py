"""Synthetic tests for xmem-replay-parity.py; run with python3."""

import importlib.util
import io
import unittest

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
    def test_correct_order_passes(self):
        rows = [(1, 0, 0x10000, 20), (2, 0, 0x20000, 30)]
        self.assertTrue(parity.check(parity.trace_rows(trace(*rows)),
                                     parity.transcript_rows(transcript(*rows)), io.StringIO()))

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


if __name__ == "__main__":
    unittest.main()
