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

    def _run(self, *rows, options=()):
        source = self.root / "fixture.jsonl"
        source.write_text("".join(
            (row if isinstance(row, str) else json.dumps(row)) + "\n" for row in rows
        ), encoding="utf-8")
        return subprocess.run(
            [sys.executable, CHECKER, *options, source], capture_output=True, text=True
        )

    def _fails(self, result, rule, line=1):
        self.assertEqual(result.returncode, 1, (result.stdout, result.stderr))
        self.assertIn(f":{line}: {rule}:", result.stderr)
        self.assertEqual(result.stdout, "")


    def _run_fps(self, *rows):
        source = self.root / "fps.jsonl"
        source.write_text("".join(
            (row if isinstance(row, str) else json.dumps(row)) + "\n" for row in rows
        ), encoding="utf-8")
        return subprocess.run(
            [sys.executable, CHECKER, "--fps", source], capture_output=True, text=True
        )

    def _with_samples(self, samples):
        row = _measurement()
        ordered = sorted(samples)
        n = len(ordered)
        def rank(p):
            return ordered[(p * n + 99) // 100 - 1]
        edges = (8_000_000, 16_000_000, 20_000_000, 34_000_000, 50_000_000)
        histogram = [0] * 6
        for interval in samples:
            histogram[sum(interval >= edge for edge in edges)] += 1
        row.update({
            "sample_count": n,
            "interval_samples_ns": samples,
            "p10_interval_ns": rank(10),
            "p50_interval_ns": rank(50),
            "p90_interval_ns": rank(90),
            "max_interval_ns": max(samples),
            "accepted_present_count": n + 1,
            "present_stats_line": (
                f"present_stats intervals={n} min_ns={min(samples)} "
                f"p10_ns={rank(10)} p50_ns={rank(50)} p90_ns={rank(90)} "
                f"max_ns={max(samples)} mean_ns={sum(samples) // n} "
                f"histogram=[{','.join(str(value) for value in histogram)}]"
            ),
        })
        return row

    def test_fps_uses_per_sample_rates_not_reciprocal_intervals(self):
        samples = [1_000_000_000 // rate for rate in range(10, 101, 10)]
        result = self._run_fps(self._with_samples(samples))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("p10_rate_fps: 10.000", result.stdout)
        self.assertIn("p50_rate_fps: 50.000", result.stdout)
        self.assertIn("max_rate_fps: 100.000", result.stdout)
        self.assertNotIn("p10_rate_fps: 100.000", result.stdout)

    def test_fps_slow_side_and_unavailable_samples(self):
        samples = [200_000_000] + [16_666_666] * 9
        result = self._run_fps(self._with_samples(samples))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("p10_rate_fps: 5.000", result.stdout)
        self.assertIn("p50_rate_fps: 60.000", result.stdout)

        unavailable = self._run_fps(self._with_samples([0, 20_000_000]))
        self.assertEqual(unavailable.returncode, 0, unavailable.stderr)
        self.assertIn("missing: 0; zero: 1", unavailable.stdout)
        self.assertIn("p10_rate_fps: 50.000", unavailable.stdout)

    def test_fps_reports_each_measured_run_and_excludes_synthetic_rows(self):
        first = self._with_samples([1_000_000_000, 500_000_000, 250_000_000])
        first["run_id"] = "run-a"
        second = self._with_samples([100_000_000, 50_000_000, 25_000_000])
        second["run_id"] = "run-b"
        summary_only = _measurement()
        summary_only["run_id"] = "run-summary"
        del summary_only["interval_samples_ns"]
        synthetic = {
            **self._with_samples([1]),
            "record_type": SYNTHETIC,
            "run_id": "synthetic",
        }

        result = self._run_fps(first, summary_only, synthetic, second)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("measurement rows: 3; synthetic rows: 1 (not evidence)", result.stdout)
        self.assertIn(
            "run run-a: samples: 3 valid; missing: 0; zero: 0\n"
            "  p10_rate_fps: 1.000 (slow side)\n  p50_rate_fps: 2.000\n  max_rate_fps: 4.000",
            result.stdout,
        )
        self.assertIn(
            "run run-summary: samples: 0 valid; missing: 3; zero: 0\n"
            "  p10_rate_fps: unavailable\n  p50_rate_fps: unavailable\n"
            "  max_rate_fps: unavailable",
            result.stdout,
        )
        self.assertIn(
            "run run-b: samples: 3 valid; missing: 0; zero: 0\n"
            "  p10_rate_fps: 10.000 (slow side)\n  p50_rate_fps: 20.000\n  max_rate_fps: 40.000",
            result.stdout,
        )
        self.assertNotIn("run synthetic:", result.stdout)
        self.assertNotIn("equals interval", result.stdout)

    def test_fps_counts_missing_and_zero_samples_separately_per_run(self):
        row = self._with_samples([0, 20_000_000])
        row["run_id"] = "zero-run"
        result = self._run_fps(row)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(
            "run zero-run: samples: 1 valid; missing: 0; zero: 1\n"
            "  p10_rate_fps: 50.000",
            result.stdout,
        )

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

    def test_empty_file_fails(self):
        for rows in ((), ("", " \t")):
            with self.subTest(rows=rows):
                result = self._run(*rows)
                self._fails(result, "no_rows")
                self.assertIn(f"{self.root / 'fixture.jsonl'}:1:", result.stderr)

    def test_allow_empty_accepts_empty_file(self):
        result = self._run(options=("--allow-empty",))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "rows: 0; measurement rows: 0; synthetic rows: 0 (not evidence)\n",
        )

    def test_allow_empty_does_not_accept_invalid_rows(self):
        for row, rule in (("{", "invalid_json"), ({}, "missing_required_field")):
            with self.subTest(rule=rule):
                self._fails(self._run(row, options=("--allow-empty",)), rule)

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

    def test_summary_only_rejects_occupied_bucket_outside_interval_range(self):
        row = _measurement()
        del row["interval_samples_ns"]
        row["present_stats_line"] = row["present_stats_line"].replace(
            "histogram=[2,1,0,0,0,0]", "histogram=[0,0,3,0,0,0]"
        )
        self._fails(self._run(row), "present_summary_mismatch")

    def test_summary_only_rejects_missing_extremum_bucket(self):
        for extremum, histogram, bucket in (
            ("min_ns", "0,3,0,0,0,0", 0),
            ("max_ns", "3,0,0,0,0,0", 1),
        ):
            with self.subTest(extremum=extremum):
                row = _measurement()
                del row["interval_samples_ns"]
                row["present_stats_line"] = row["present_stats_line"].replace(
                    "[2,1,0,0,0,0]", f"[{histogram}]"
                )
                result = self._run(row)
                self._fails(result, "present_summary_mismatch")
                self.assertIn(f"{extremum} falls in empty histogram bucket {bucket}", result.stderr)

    def test_summary_only_accepts_interval_at_histogram_boundary(self):
        for edge, histogram in (
            (8_000_000, "0,1,0,0,0,0"),
            (16_000_000, "0,0,1,0,0,0"),
            (20_000_000, "0,0,0,1,0,0"),
            (34_000_000, "0,0,0,0,1,0"),
            (50_000_000, "0,0,0,0,0,1"),
        ):
            with self.subTest(edge=edge):
                row = _measurement()
                del row["interval_samples_ns"]
                row.update({
                    "sample_count": 1,
                    "p10_interval_ns": edge,
                    "p50_interval_ns": edge,
                    "p90_interval_ns": edge,
                    "max_interval_ns": edge,
                    "accepted_present_count": 2,
                    "present_stats_line": (
                        f"present_stats intervals=1 min_ns={edge} p10_ns={edge} "
                        f"p50_ns={edge} p90_ns={edge} max_ns={edge} "
                        f"mean_ns={edge} histogram=[{histogram}]"
                    ),
                })
                result = self._run(row)
                self.assertEqual(result.returncode, 0, result.stderr)

    def test_summary_only_checks_conservative_mean_bounds(self):
        row = _measurement()
        del row["interval_samples_ns"]
        # Two intervals are in [1000000, 7999999], and one is exactly 8000000.
        # Floor the totals divided by three. Do not pin any sample to p50_ns.
        for mean, valid in (
            (3_333_332, False),
            (3_333_333, True),
            (7_999_999, True),
            (8_000_000, False),
        ):
            with self.subTest(mean=mean):
                line = row["present_stats_line"].replace("mean_ns=4000000", f"mean_ns={mean}")
                result = self._run({**row, "present_stats_line": line})
                if valid:
                    self.assertEqual(result.returncode, 0, result.stderr)
                else:
                    self._fails(result, "present_summary_mismatch")
                    self.assertIn("mean_ns is outside histogram bounds", result.stderr)

    def test_summary_only_checks_nearest_rank_buckets(self):
        row = _measurement()
        del row["interval_samples_ns"]
        # Ranks 2, 6 and 10 fall in buckets 1, 1 and 4. The mean rounds down.
        row.update({
            "sample_count": 11,
            "p10_interval_ns": 8_000_000,
            "p50_interval_ns": 8_000_000,
            "p90_interval_ns": 34_000_000,
            "max_interval_ns": 50_000_000,
            "accepted_present_count": 12,
            "present_stats_line": (
                "present_stats intervals=11 min_ns=7999999 p10_ns=8000000 "
                "p50_ns=8000000 p90_ns=34000000 max_ns=50000000 "
                "mean_ns=21272727 histogram=[1,5,0,0,4,1]"
            ),
        })
        result = self._run(row)
        self.assertEqual(result.returncode, 0, result.stderr)

        for percentile, value in ((10, 7_999_999), (50, 34_000_000), (90, 50_000_000)):
            with self.subTest(percentile=percentile):
                field = f"p{percentile}_interval_ns"
                label = f"p{percentile}_ns"
                line = row["present_stats_line"].replace(
                    f"{label}={row[field]}", f"{label}={value}"
                )
                result = self._run({**row, field: value, "present_stats_line": line})
                self._fails(result, "present_summary_mismatch")
                self.assertIn(f"{label} does not match histogram rank", result.stderr)

    def test_independent_errors_on_the_same_row(self):
        result = self._run({**_measurement(), "internal_resolution": "720p", "build_profile": "debug"})
        self._fails(result, "resolution_not_1440p")
        self._fails(result, "build_profile_mismatch")


if __name__ == "__main__":
    unittest.main()
