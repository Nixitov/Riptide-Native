"""Self-tests for tools/capture-report.py. Run with python3 tools/capture-report.test.py."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest

_TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
_MODULE_PATH = os.path.join(_TOOLS_DIR, "capture-report.py")
_spec = importlib.util.spec_from_file_location("capture_report", _MODULE_PATH)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)


def _tmpdir():
    base = os.environ.get("TMPDIR")
    if not base:
        repo_root = os.path.dirname(_TOOLS_DIR)
        base = os.path.join(repo_root, "target")
        os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


def _entry(ident):
    return {"id": ident, "title": ident, "owner": "tester", "status": "open",
            "expected": f"{ident}-ref.png", "actual": f"{ident}-actual.png"}


def _payload(ident="a", exact=False, passed=True, differing=0):
    return {
        "id": ident,
        "width": 1,
        "height": 1,
        "exact": exact,
        "psnr_db": None if exact else (40.0 if passed else 20.0),
        "differing_pixels": differing,
        "bbox": None if exact else [0, 0, 1, 1],
        "threshold_db": None if exact else 30.0,
        "pass": passed,
    }


def _write(directory, name, payload):
    path = os.path.join(directory, name)
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh)
    return path


class SummaryTest(unittest.TestCase):
    def test_empty_directory_reports_every_pair_missing(self):
        with _tmpdir() as root:
            summary, missing, errors = _mod.build_report(
                [_entry("a"), _entry("b")], root
            )
        self.assertEqual(errors, [])
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(summary["missing"], 2)
        self.assertEqual(missing, ["a", "b"])
        self.assertIn("missing: 2", _mod.format_summary(summary))

    def test_exact_within_over_and_missing(self):
        with _tmpdir() as root:
            _write(root, "a.compare.json", _payload("a", exact=True))
            _write(root, "b.compare.json", _payload("b", exact=False, passed=True))
            _write(root, "c.compare.json", _payload("c", exact=False, passed=False))
            summary, missing, errors = _mod.build_report(
                [_entry("a"), _entry("b"), _entry("c"), _entry("d")], root
            )
        self.assertEqual(errors, [])
        self.assertEqual(
            (summary["compared"], summary["exact"], summary["within"],
             summary["over"], summary["missing"]),
            (3, 1, 1, 1, 1),
        )
        self.assertEqual(missing, ["d"])

    def test_filename_is_the_fallback_id(self):
        with _tmpdir() as root:
            payload = _payload("ignored")
            payload.pop("id")
            _write(root, "a.compare.json", payload)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertEqual(errors, [])
        self.assertEqual(summary["compared"], 1)
        self.assertEqual(missing, [])

    def test_non_exact_finite_psnr_without_threshold_is_counted_as_over(self):
        with _tmpdir() as root:
            payload = _payload("a", passed=False, differing=1)
            payload["threshold_db"] = None
            _write(root, "a.compare.json", payload)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertEqual(errors, [])
        self.assertEqual((summary["compared"], summary["over"]), (1, 1))
        self.assertEqual(missing, [])


class ErrorTest(unittest.TestCase):
    def test_malformed_json_is_named(self):
        with _tmpdir() as root:
            with open(os.path.join(root, "a.compare.json"), "w", encoding="utf-8") as fh:
                fh.write("{")
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("malformed JSON" in error for error in errors))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_unknown_id_is_named(self):
        with _tmpdir() as root:
            _write(root, "z.compare.json", _payload("z"))
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("not in the regression list" in error for error in errors))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_duplicate_id_is_named(self):
        with _tmpdir() as root:
            _write(root, "a.compare.json", _payload("a"))
            _write(root, "a-again.compare.json", _payload("a"))
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("duplicate report id" in error for error in errors))
        self.assertEqual(summary["compared"], 1)
        self.assertEqual(missing, [])

    def test_exact_with_false_pass_is_rejected(self):
        with _tmpdir() as root:
            _write(root, "a.compare.json", _payload("a", exact=True, passed=False))
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("exact=true requires pass=true" in error for error in errors))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_non_exact_pass_flag_must_match_psnr_threshold(self):
        with _tmpdir() as root:
            below = _payload("a", passed=True)
            below.update(psnr_db=20.0, threshold_db=35.0)
            _write(root, "a.compare.json", below)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("pass must match psnr_db vs threshold_db" in e for e in errors))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_cli_rejects_missing_or_null_psnr_for_non_exact_report(self):
        with _tmpdir() as root:
            list_path = os.path.join(root, "list.toml")
            with open(list_path, "w", encoding="utf-8") as fh:
                fh.write("[[regression]]\n")
                for field, value in _entry("a").items():
                    fh.write(f"{field} = {json.dumps(value)}\n")

            for omit_psnr in (False, True):
                with self.subTest(omit_psnr=omit_psnr):
                    payload = _payload("a", differing=1)
                    if omit_psnr:
                        payload.pop("psnr_db")
                    else:
                        payload["psnr_db"] = None
                    path = _write(root, "a.compare.json", payload)
                    result = subprocess.run(
                        [sys.executable, _MODULE_PATH, "--dir", root, "--list", list_path],
                        capture_output=True, text=True,
                    )
                    self.assertEqual(result.returncode, 1, result.stdout)
                    self.assertIn(f"{path}: psnr_db", result.stderr)
                    self.assertIn("compared: 0\n", result.stdout)
                    self.assertIn("missing: 1\n", result.stdout)

    def test_non_exact_pass_without_threshold_is_rejected(self):
        with _tmpdir() as root:
            payload = _payload("a", passed=True)
            payload.update(psnr_db=20.0, threshold_db=None)
            _write(root, "a.compare.json", payload)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any(
            "non-exact report with threshold_db=null requires pass=false" in e
            for e in errors
        ))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_db_fields_reject_booleans_and_nonfinite_numbers(self):
        for field in ("psnr_db", "threshold_db"):
            for value in (True, False, float("nan"), float("inf"), float("-inf")):
                with self.subTest(field=field, value=value), _tmpdir() as root:
                    payload = _payload("a")
                    payload[field] = value
                    path = _write(root, "a.compare.json", payload)
                    summary, missing, errors = _mod.build_report([_entry("a")], root)
                    self.assertEqual(
                        errors, [f"{path}: {field} must be a finite number or null"]
                    )
                    self.assertEqual(summary["compared"], 0)
                    self.assertEqual(missing, ["a"])

    def test_consistent_non_exact_pass_flags_are_accepted(self):
        with _tmpdir() as root:
            passed = _payload("a", passed=True)
            passed.update(psnr_db=35.0, threshold_db=35.0)
            failed = _payload("b", passed=False)
            failed.update(psnr_db=20, threshold_db=35)
            _write(root, "a.compare.json", passed)
            _write(root, "b.compare.json", failed)
            summary, missing, errors = _mod.build_report(
                [_entry("a"), _entry("b")], root
            )
        self.assertEqual(errors, [])
        self.assertEqual((summary["within"], summary["over"]), (1, 1))
        self.assertEqual(missing, [])

    def test_rounding_at_threshold_boundary_is_accepted(self):
        with _tmpdir() as root:
            payload = _payload("a", passed=False)
            payload.update(psnr_db=35.0, threshold_db=35.0)
            _write(root, "a.compare.json", payload)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertEqual(errors, [])
        self.assertEqual(summary["over"], 1)
        self.assertEqual(missing, [])

    def test_non_object_report_is_named(self):
        with _tmpdir() as root:
            _write(root, "a.compare.json", [])
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("expected a JSON object" in error for error in errors))
        self.assertEqual(summary["compared"], 0)
        self.assertEqual(missing, ["a"])

    def test_invalid_shape_is_named(self):
        with _tmpdir() as root:
            payload = _payload("a")
            payload["width"] = 0
            payload["bbox"] = [1, 2]
            _write(root, "a.compare.json", payload)
            summary, missing, errors = _mod.build_report([_entry("a")], root)
        self.assertTrue(any("width must be a positive integer" in error for error in errors))
        self.assertTrue(any("bbox must be null or four integers" in error for error in errors))
        self.assertEqual(summary["compared"], 0)


class ListTest(unittest.TestCase):
    def test_invalid_list_is_named(self):
        with _tmpdir() as root:
            path = os.path.join(root, "bad.toml")
            with open(path, "w", encoding="utf-8") as fh:
                fh.write("[[regression]]\nid = \"a\"\n")
            with self.assertRaises(ValueError) as caught:
                _mod.load_regressions(path)
        self.assertIn("missing required field", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
