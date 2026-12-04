"""Self-tests for tools/status-refresh.py. Run with python3 tools/status-refresh.test.py."""

import importlib.util
import tempfile
import unittest
from pathlib import Path

TOOLS = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("status_refresh", TOOLS / "status-refresh.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
status_check = mod._load("status_check", "status-check.py")
progress = mod._load("progress", "progress.py")

STATUS = """# Status

<!-- progress:start -->
```toml
[progress]
psos = 53
draws = 0
presents = 0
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


def report(path: Path, pso="absent", presents=22, draws=0):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        f"# Run\n\n## Counters\n\n- pso={pso}\n- presents={presents}\n- draws={draws}\n",
        encoding="utf-8",
    )


class UpdateTest(unittest.TestCase):
    def test_updates_measured_counters_and_skips_absent(self):
        with tempfile.TemporaryDirectory() as root:
            status = Path(root) / "STATUS.md"
            status.write_text(STATUS, encoding="utf-8")
            text, changed = mod.update_status(STATUS, {"pso": "absent", "presents": "22", "draws": "0"}, progress)
        self.assertIn("presents = 22", text)
        self.assertIn("psos = 53", text)
        self.assertEqual(changed, ["presents: 0 -> 22"])

    def test_missing_progress_block_is_an_error(self):
        with tempfile.TemporaryDirectory() as root:
            with self.assertRaises(ValueError):
                mod.update_status("# no block\n", {"presents": "22"}, progress)

    def test_refresh_writes_status_and_progress(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            status = root / "STATUS.md"
            status.write_text(STATUS, encoding="utf-8")
            evidence = root / "evidence"
            report(evidence / "2026-12-03" / "run.md", presents=22)
            readme = root / "README.md"
            readme.write_text("before\n<!-- progress:start -->\nold\n<!-- progress:end -->\nafter\n", encoding="utf-8")
            svg = root / "docs/status.svg"
            changes = mod.refresh(status, evidence, readme, svg, "2026-12-03", False)
            self.assertEqual(changes, [str(evidence / "2026-12-03" / "run.md") + ": presents: 0 -> 22"])
            self.assertIn("presents = 22", status.read_text(encoding="utf-8"))
            self.assertIn("**1/7 milestones done**", readme.read_text(encoding="utf-8"))
            self.assertIn("Snapshot 2026-12-03", svg.read_text(encoding="utf-8"))

    def test_refresh_missing_readme_marker_leaves_outputs_unchanged(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            status = root / "STATUS.md"
            status_bytes = STATUS.encode("utf-8")
            status.write_bytes(status_bytes)
            evidence = root / "evidence"
            report(evidence / "2026-12-03" / "run.md", presents=22)
            readme = root / "README.md"
            readme_bytes = b"before\n<!-- progress:start -->\nold\n"
            readme.write_bytes(readme_bytes)
            svg = root / "docs/status.svg"

            with self.assertRaisesRegex(ValueError, r"README\.md has no progress block"):
                mod.refresh(status, evidence, readme, svg, "2026-12-03", False)

            self.assertEqual(readme.read_bytes(), readme_bytes)
            self.assertEqual(status.read_bytes(), status_bytes)
            self.assertFalse(svg.exists())

    def test_check_does_not_write(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            status = root / "STATUS.md"
            status.write_text(STATUS, encoding="utf-8")
            evidence = root / "evidence"
            report(evidence / "2026-12-03" / "run.md", presents=22)
            readme = root / "README.md"
            readme.write_text(STATUS, encoding="utf-8")
            svg = root / "docs/status.svg"
            changes = mod.refresh(status, evidence, readme, svg, "2026-12-03", True)
            self.assertEqual(len(changes), 1)
            self.assertEqual(status.read_text(encoding="utf-8"), STATUS)
            self.assertEqual(readme.read_text(encoding="utf-8"), STATUS)
            self.assertFalse(svg.exists())


if __name__ == "__main__":
    unittest.main()
