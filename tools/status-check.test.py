"""Self-tests for tools/status-check.py. Run with python3 tools/status-check.test.py."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).resolve().with_name("status-check.py")

STATUS = """# Status

<!-- progress:start -->
```toml
[progress]
psos = 53
draws = 0
presents = {presents}
tests = "not measured"

[progress.milestones]
N0 = "done"
N1 = "partial"
N2 = "partial"
N3 = "partial"
N4 = "not-started"
N5 = "not-started"
N6 = "not-started"
```
<!-- progress:end -->
"""

REPORT = """# Wall harness run

```markdown
# Wall report

## Counters

- pso={pso}
- presents={presents}
- draws=0
- translated=absent

## Walls

- last MISSING-CALL: absent
```
"""


class StatusCheckTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.status = self.root / "STATUS.md"
        self.evidence = self.root / "evidence"
        self.evidence.mkdir()

    def _status(self, presents=22):
        self.status.write_text(STATUS.format(presents=presents), encoding="utf-8")

    def _report(self, name, pso="absent", presents=22, day="2026-12-03"):
        path = self.evidence / day / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(REPORT.format(pso=pso, presents=presents), encoding="utf-8")
        return path

    def _run(self):
        return subprocess.run(
            [
                sys.executable,
                str(TOOL),
                "--status",
                str(self.status),
                "--evidence",
                str(self.evidence),
            ],
            capture_output=True,
            text=True,
            timeout=30,
        )

    def test_matching_counters_pass(self):
        self._status(presents=22)
        self._report("2026-12-03-run.md", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("counters agree", result.stdout)

    def test_drifted_presents_fails(self):
        self._status(presents=0)
        report = self._report("2026-12-03-run.md", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 1)
        self.assertIn("presents=22", result.stderr)
        self.assertIn("presents=0", result.stderr)
        self.assertIn(str(report), result.stderr)

    def test_drifted_psos_fails(self):
        self._status(presents=22)
        self._report("2026-12-03-run.md", pso="54", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 1)
        self.assertIn("pso=54", result.stderr)
        self.assertIn("psos=53", result.stderr)

    def test_absent_counter_makes_no_claim(self):
        self._status(presents=22)
        self._report("2026-12-03-run.md", pso="absent", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_newest_report_wins(self):
        self._status(presents=22)
        self._report("2026-12-01-old.md", presents=5, day="2026-12-01")
        newest = self._report("2026-12-03-new.md", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(str(newest), result.stdout)

    def test_no_wall_report_is_an_input_error(self):
        self._status(presents=22)
        (self.evidence / "2026-12-03" / "note.md").parent.mkdir(parents=True)
        (self.evidence / "2026-12-03" / "note.md").write_text("# Note\n", encoding="utf-8")
        result = self._run()
        self.assertEqual(result.returncode, 2)
        self.assertIn("no wall report", result.stderr)

    def test_status_without_progress_block_is_an_input_error(self):
        self.status.write_text("# Status\n", encoding="utf-8")
        self._report("2026-12-03-run.md", presents=22)
        result = self._run()
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
