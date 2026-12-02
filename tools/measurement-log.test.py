"""Test the N5 checker through its command-line interface."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


CHECKER = Path(__file__).resolve().with_name("measurement-log.py")
SYNTHETIC = "SYNTHETIC - NOT A MEASUREMENT"


def _measurement():
    return {
        "schema_version": 1,
        "record_type": "measurement",
        "run_id": "test-run",
        "git_sha": "test-sha",
        "worktree_dirty": False,
        "toolchain_rustc": "rustc test",
        "toolchain_cargo": "cargo test",
        "build_profile": "release",
        "renderer_path_id": "test-path",
        "route_id": "test-route",
        "scene_id": "test-scene",
        "time_of_day_note": "daylight",
        "internal_resolution": "1440p",
        "ray_tracing_enabled": True,
        "present_interval_source": "PresentFrame.submitted_at",
        "sample_count": 3,
        "p10_interval_ns": 1_000_000,
        "p50_interval_ns": 3_000_000,
        "p90_interval_ns": 8_000_000,
        "max_interval_ns": 8_000_000,
        "interval_samples_ns": [8_000_000, 1_000_000, 3_000_000],
        "present_stats_line": (
            "present_stats intervals=3 min_ns=1000000 p10_ns=1000000 "
            "p50_ns=3000000 p90_ns=8000000 max_ns=8000000 "
            "mean_ns=4000000 histogram=[2,1,0,0,0,0]"
        ),
        "accepted_present_count": 4,
        "native_present_probe_line": "accepted=4",
        "translator_host_d3d12_calls": 0,
        "translator_path_probe_line": "calls=0",
    }


class MeasurementLogTest(unittest.TestCase):
    def setUp(self):
        base = Path(os.environ.get("TMPDIR") or CHECKER.parents[1] / "target")
        base.mkdir(exist_ok=True)
        temp = tempfile.TemporaryDirectory(dir=base)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def _run(self, *rows):
        source = self.root / "fixture.jsonl"
        source.write_text("".join(
            (row if isinstance(row, str) else json.dumps(row)) + "\n" for row in rows
        ), encoding="utf-8")
        return subprocess.run([sys.executable, CHECKER, source], capture_output=True, text=True)

    def _fails(self, result, rule, line=1):
        self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
        self.assertIn(f":{line}: {rule}:", result.stderr)
        self.assertEqual(result.stdout, "")

    def test_plan_example_is_not_evidence(self):
        result = subprocess.run(
            [sys.executable, CHECKER], capture_output=True, text=True
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "rows: 1; measurement rows: 0; synthetic rows: 1 (not evidence)\n",
        )

    def test_plan_example_must_be_marked_synthetic(self):
        (self.root / "tools").mkdir()
        plans = self.root / "docs/plans"
        plans.mkdir(parents=True)
        plan = plans / "N5-measurement-log.md"
        plan.write_text(f"# Plan\n\n```json\n{json.dumps(_measurement())}\n```\n", encoding="utf-8")
        copied = shutil.copy(CHECKER, self.root / "tools")
        result = subprocess.run([sys.executable, copied], capture_output=True, text=True)
        self._fails(result, "synthetic_not_measurement", line=4)

    def test_empty_file_passes(self):
        result = self._run()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "rows: 0; measurement rows: 0; synthetic rows: 0 (not evidence)\n",
        )

    def test_counts_only_measurement_rows_as_evidence(self):
        measurement = _measurement()
        del measurement["interval_samples_ns"]
        synthetic = {
            **_measurement(), "record_type": SYNTHETIC, "run_id": "test-synthetic",
            "sample_count": "not produced: needs present timestamps", "build_profile": "debug",
        }
        result = self._run(measurement, "", synthetic)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "rows: 2; measurement rows: 1; synthetic rows: 1 (not evidence)\n",
        )

    def test_invalid_lines_and_duplicate_id(self):
        measurement = _measurement()
        synthetic = {**measurement, "record_type": SYNTHETIC}
        result = self._run("{", "", [], measurement, synthetic, "NaN")
        self._fails(result, "invalid_json")
        self._fails(result, "expected_object", line=3)
        self._fails(result, "duplicate_run_id", line=5)
        self._fails(result, "invalid_json", line=6)

    def test_missing_required_field(self):
        row = {**_measurement(), "record_type": SYNTHETIC}
        del row["toolchain_rustc"]
        self._fails(self._run(row), "missing_required_field")

    def test_wrong_field_types(self):
        for field, value in (
            ("sample_count", True), ("interval_samples_ns", [False]),
            ("schema_version", 2), ("record_type", "mock"), ("typo", 0),
            ("route_id", "not produced: needs "), ("git_sha", None),
            ("worktree_dirty", "not produced: needs git"),
        ):
            with self.subTest(field=field, value=value):
                result = self._run({**_measurement(), field: value})
                self._fails(result, "wrong_field_type")
                self.assertIn(field, result.stderr)

    def test_measurement_rules(self):
        for rule, field, value in (
            ("not_produced_measurement_value", "route_id", "not produced: needs route logger"),
            ("resolution_not_1440p", "internal_resolution", "1080p"),
            ("build_profile_mismatch", "build_profile", "debug"),
            ("present_source_invalid", "present_interval_source", "wall clock"),
            ("no_present_intervals", "sample_count", 0),
            ("negative_interval", "p10_interval_ns", -1),
            ("negative_interval", "interval_samples_ns", [8_000_000, -1, 3_000_000]),
            ("present_summary_mismatch", "present_stats_line", "present_stats intervals=3"),
            ("interval_sample_count_mismatch", "interval_samples_ns", [1_000_000]),
            ("present_count_mismatch", "accepted_present_count", 3),
            ("percentile_order_error", "p50_interval_ns", 9_000_000),
            ("percentile_order_error", "p50_interval_ns", 2_000_000),
            ("percentile_order_error", "max_interval_ns", 9_000_000),
            ("present_probe_missing", "native_present_probe_line", " "),
            ("translator_path_probe_missing", "translator_host_d3d12_calls", 1),
        ):
            with self.subTest(rule=rule, field=field, value=value):
                self._fails(self._run({**_measurement(), field: value}), rule)

    def test_summary_matches_named_statistics_not_only_prefix(self):
        row = _measurement()
        row["present_stats_line"] = row["present_stats_line"].replace("p10_ns=1000000", "p10_ns=2")
        self._fails(self._run(row), "present_summary_mismatch")

    def test_summary_matches_histogram_when_samples_exist(self):
        row = _measurement()
        row["present_stats_line"] = row["present_stats_line"].replace("[2,1,0,0,0,0]", "[3,0,0,0,0,0]")
        self._fails(self._run(row), "present_summary_mismatch")

    def test_independent_errors_on_the_same_row(self):
        result = self._run({**_measurement(), "internal_resolution": "720p", "build_profile": "debug"})
        self._fails(result, "resolution_not_1440p")
        self._fails(result, "build_profile_mismatch")


if __name__ == "__main__":
    unittest.main()
