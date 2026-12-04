"""Test the N6 checker through its command-line interface."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


CHECKER = Path(__file__).resolve().with_name("memory-report.py")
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
        "profile": "LowMemory",
        "hardware_status": "real-8gb-non-rebar",
        "peak_rss_bytes": 200,
        "gpu_local_bytes": 300,
        "physical_pages_budget": 114_688,
        "physical_pages_measured": 2,
        "alias_pages_budget": 262_144,
        "alias_pages_measured": 3,
        "staging_bytes_budget": 268_435_456,
        "staging_bytes_measured": 0,
        "shader_directory_entries_budget": 2_097_152,
        "shader_directory_entries_measured": 2_097_152,
        "directory_entries_total": 2_097_152,
        "directory_mapped_pages": 5,
        "directory_holes": 2_097_147,
        "directory_aliases": 3,
        "directory_write_to_status": "ok",
        "memory_usage_fields_charged": [
            "physical_pages", "alias_pages", "staging_bytes", "shader_directory_entries",
        ],
    }


class MemoryReportTest(unittest.TestCase):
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
        plan = plans / "N6-memory-report.md"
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
        default = {**_measurement(), "run_id": "test-default", "profile": "Default"}
        for field in default:
            if field.endswith("_budget"):
                default[field] = 18_446_744_073_709_551_615
        default["memory_usage_fields_charged"].reverse()
        synthetic = {
            **_measurement(), "record_type": SYNTHETIC, "run_id": "test-synthetic",
            "peak_rss_bytes": "not produced: needs process sampler", "profile": "synthetic",
        }
        result = self._run(_measurement(), "", default, synthetic)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(
            result.stdout,
            "rows: 3; measurement rows: 2; synthetic rows: 1 (not evidence)\n",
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
        del row["toolchain_cargo"]
        self._fails(self._run(row), "missing_required_field")

    def test_wrong_field_types(self):
        for field, value in (
            ("physical_pages_measured", True), ("memory_usage_fields_charged", [1]),
            ("schema_version", 2), ("record_type", "mock"), ("typo", 0),
            ("hardware_status", "not produced: needs "), ("git_sha", None),
            ("worktree_dirty", "not produced: needs git"), ("directory_aliases", -1),
        ):
            with self.subTest(field=field, value=value):
                result = self._run({**_measurement(), field: value})
                self._fails(result, "wrong_field_type")
                self.assertIn(field, result.stderr)

    def test_synthetic_enums_allow_the_plan_placeholder_not_arbitrary_values(self):
        for field in ("hardware_status", "directory_write_to_status"):
            with self.subTest(field=field):
                row = {**_measurement(), "record_type": SYNTHETIC, field: "invalid"}
                result = self._run(row)
                self._fails(result, "wrong_field_type")
                self.assertIn(field, result.stderr)

    def test_measurement_rules(self):
        for rule, field, value in (
            ("not_produced_measurement_value", "profile", "not produced: needs runner"),
            ("unknown_profile", "profile", "custom"),
            ("budget_profile_mismatch", "physical_pages_budget", 114_687),
            ("usage_over_budget", "alias_pages_measured", 262_145),
            ("charged_fields_mismatch", "memory_usage_fields_charged", ["physical_pages"]),
            ("directory_count_mismatch", "directory_holes", 0),
            ("directory_write_to_failed", "directory_write_to_status", "error"),
            ("peak_rss_not_produced", "peak_rss_bytes", "not produced: needs RSS sampler"),
            ("gpu_local_bytes_not_produced", "gpu_local_bytes", "not produced: needs GPU telemetry"),
            ("hardware_status_missing", "hardware_status", "unknown"),
        ):
            with self.subTest(rule=rule, field=field):
                self._fails(self._run({**_measurement(), field: value}), rule)

    def test_charged_fields_must_not_repeat(self):
        row = _measurement()
        row["memory_usage_fields_charged"].append("physical_pages")
        self._fails(self._run(row), "charged_fields_mismatch")

    def test_consistent_directory_counts_still_require_the_full_directory(self):
        row = {**_measurement(), "directory_entries_total": 5, "directory_holes": 0}
        self._fails(self._run(row), "directory_count_mismatch")

    def test_measured_directory_counts_are_consistent(self):
        cases = (
            ("directory_count_mismatch", {"directory_aliases": 2}),
            ("directory_count_mismatch", {
                "directory_aliases": 5, "alias_pages_measured": 5,
                "directory_mapped_pages": 5, "directory_holes": 2_097_147,
            }),
            ("directory_count_mismatch", {
                "directory_aliases": 1, "alias_pages_measured": 1,
                "directory_mapped_pages": 0, "directory_holes": 2_097_152,
            }),
            ("directory_count_mismatch", {"shader_directory_entries_measured": 2_097_151}),
        )
        for rule, updates in cases:
            with self.subTest(updates=updates):
                self._fails(self._run({**_measurement(), **updates}), rule)

    def test_valid_all_hole_directory_and_default_additional_charge(self):
        all_holes = {
            **_measurement(),
            "directory_mapped_pages": 0,
            "directory_holes": 2_097_152,
            "directory_aliases": 0,
            "alias_pages_measured": 0,
        }
        default = {**_measurement(), "profile": "Default"}
        for field in default:
            if field.endswith("_budget"):
                default[field] = 18_446_744_073_709_551_615
        default["shader_directory_entries_measured"] += 9
        for row in (all_holes, default):
            result = self._run(row)
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_independent_errors_on_the_same_row(self):
        result = self._run({**_measurement(), "profile": "custom", "directory_write_to_status": "error"})
        self._fails(result, "unknown_profile")
        self._fails(result, "directory_write_to_failed")


if __name__ == "__main__":
    unittest.main()
