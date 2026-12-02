"""Synthetic visual-regression checker tests. Run with python3 tools/visual-regressions.test.py."""

import importlib.util
import os
import sys
import tempfile
import unittest

# Load visual-regressions.py by path (hyphens prevent a plain import).
_TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
_MODULE_PATH = os.path.join(_TOOLS_DIR, "visual-regressions.py")
_spec = importlib.util.spec_from_file_location("visual_regressions", _MODULE_PATH)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)
validate = _mod.validate
summarise = _mod.summarise


def _tmpdir():
    """Return a TemporaryDirectory whose base lives under TMPDIR or the repo target."""
    base = os.environ.get("TMPDIR")
    if not base:
        # Repo root is two levels above this file (tools/../).
        repo_root = os.path.dirname(_TOOLS_DIR)
        base = os.path.join(repo_root, "target")
        os.makedirs(base, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=base)


def _good():
    return {
        "id": "shadow-acne",
        "title": "Shadow acne on interior surfaces",
        "owner": "quaternion",
        "status": "open",
        "expected": "ref/shadow-acne-ref.png",
        "actual": "run/shadow-acne-actual.png",
    }


class ValidateEmptyListTest(unittest.TestCase):
    def test_empty_list_passes(self):
        self.assertEqual(validate([]), [])


class ValidateGoodEntryTest(unittest.TestCase):
    def test_good_entry_passes(self):
        self.assertEqual(validate([_good()]), [])

    def test_all_statuses_accepted(self):
        for status in ("open", "fixed", "wontfix"):
            entry = {**_good(), "id": f"entry-{status}", "status": status}
            self.assertEqual(validate([entry]), [], msg=f"status={status!r}")

    def test_optional_notes_ignored(self):
        entry = {**_good(), "notes": "some notes"}
        self.assertEqual(validate([entry]), [])


class MissingFieldTest(unittest.TestCase):
    def test_missing_id(self):
        entry = {k: v for k, v in _good().items() if k != "id"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("missing required field", errors[0])
        self.assertIn("'id'", errors[0])

    def test_missing_title(self):
        entry = {k: v for k, v in _good().items() if k != "title"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'title'", errors[0])

    def test_missing_owner(self):
        entry = {k: v for k, v in _good().items() if k != "owner"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'owner'", errors[0])

    def test_missing_status(self):
        entry = {k: v for k, v in _good().items() if k != "status"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'status'", errors[0])

    def test_missing_expected(self):
        entry = {k: v for k, v in _good().items() if k != "expected"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'expected'", errors[0])

    def test_missing_actual(self):
        entry = {k: v for k, v in _good().items() if k != "actual"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'actual'", errors[0])


class EmptyOwnerTest(unittest.TestCase):
    def test_empty_string_owner(self):
        entry = {**_good(), "owner": ""}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("owner is empty", errors[0])

    def test_whitespace_only_owner(self):
        entry = {**_good(), "owner": "   "}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("owner is empty", errors[0])


class UnknownStatusTest(unittest.TestCase):
    def test_unknown_status(self):
        entry = {**_good(), "status": "pending"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("unknown status", errors[0])
        self.assertIn("'pending'", errors[0])


class DuplicateIdTest(unittest.TestCase):
    def test_duplicate_id(self):
        a = _good()
        b = {**_good(), "id": "shadow-acne"}  # same id
        errors = validate([a, b])
        self.assertEqual(len(errors), 1)
        self.assertIn("duplicate id", errors[0])

    def test_different_ids_ok(self):
        a = _good()
        b = {**_good(), "id": "other-regression"}
        self.assertEqual(validate([a, b]), [])


class PathSafetyTest(unittest.TestCase):
    def test_absolute_expected_rejected(self):
        entry = {**_good(), "expected": "/abs/path.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("absolute path not allowed", errors[0])
        self.assertIn("expected", errors[0])

    def test_absolute_actual_rejected(self):
        entry = {**_good(), "actual": "/abs/path.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("absolute path not allowed", errors[0])
        self.assertIn("actual", errors[0])

    def test_dotdot_expected_rejected(self):
        entry = {**_good(), "expected": "../outside/ref.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'..'", errors[0])
        self.assertIn("expected", errors[0])

    def test_dotdot_actual_rejected(self):
        entry = {**_good(), "actual": "subdir/../../escape.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'..'", errors[0])
        self.assertIn("actual", errors[0])

    def test_dotdot_in_windows_path_rejected(self):
        entry = {**_good(), "expected": "subdir\\..\\escape.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("'..'", errors[0])

    def test_safe_subdirectory_ok(self):
        entry = {**_good(), "expected": "2026-12-02/subdir/ref.png"}
        self.assertEqual(validate([entry]), [])


class MultipleErrorsTest(unittest.TestCase):
    def test_all_errors_reported(self):
        """validate() reports all errors, not just the first."""
        entry = {
            "id": "bad",
            "title": "Bad entry",
            "owner": "",
            "status": "unknown-status",
            "expected": "/absolute.png",
            "actual": "../escape.png",
        }
        errors = validate([entry])
        # Expect: empty owner, unknown status, absolute expected, dotdot actual.
        self.assertGreaterEqual(len(errors), 4)


class CapturesRootTest(unittest.TestCase):
    def test_missing_file_named(self):
        with _tmpdir() as root:
            # Create actual so only expected is missing.
            open(os.path.join(root, "actual.png"), "w").close()
            entry = {**_good(), "expected": "nonexistent-ref.png", "actual": "actual.png"}
            errors = validate([entry], captures_root=root)
            self.assertEqual(len(errors), 1)
            self.assertIn("file not found", errors[0])
            self.assertIn("expected", errors[0])

    def test_present_file_ok(self):
        with _tmpdir() as root:
            open(os.path.join(root, "ref.png"), "w").close()
            open(os.path.join(root, "actual.png"), "w").close()
            entry = {**_good(), "expected": "ref.png", "actual": "actual.png"}
            errors = validate([entry], captures_root=root)
            self.assertEqual(errors, [])

    def test_missing_actual_named(self):
        with _tmpdir() as root:
            # Create expected but not actual.
            open(os.path.join(root, "ref.png"), "w").close()
            entry = {**_good(), "expected": "ref.png", "actual": "missing-actual.png"}
            errors = validate([entry], captures_root=root)
            self.assertEqual(len(errors), 1)
            self.assertIn("actual", errors[0])

    def test_absolute_path_skips_existence_check(self):
        """An absolute path is already a path error; no double-report for that field."""
        with _tmpdir() as root:
            # Create actual so the only error is the absolute expected path.
            open(os.path.join(root, "actual.png"), "w").close()
            entry = {**_good(), "expected": "/absolute.png", "actual": "actual.png"}
            errors = validate([entry], captures_root=root)
            # Only one error (the absolute-path error on expected), not two.
            self.assertEqual(len(errors), 1)
            self.assertIn("absolute path", errors[0])


class SummariseTest(unittest.TestCase):
    def test_empty_list(self):
        result = summarise([])
        self.assertIn("regressions: 0", result)

    def test_counts_by_status(self):
        entries = [
            {**_good(), "id": "a", "status": "open"},
            {**_good(), "id": "b", "status": "open"},
            {**_good(), "id": "c", "status": "fixed"},
        ]
        result = summarise(entries)
        self.assertIn("open: 2", result)
        self.assertIn("fixed: 1", result)

    def test_counts_by_owner(self):
        entries = [
            {**_good(), "id": "a", "owner": "alice"},
            {**_good(), "id": "b", "owner": "alice"},
            {**_good(), "id": "c", "owner": "bob"},
        ]
        result = summarise(entries)
        self.assertIn("alice: 2", result)
        self.assertIn("bob: 1", result)

    def test_stable_order(self):
        """Owners and statuses are sorted alphabetically."""
        entries = [
            {**_good(), "id": "z", "owner": "zara", "status": "wontfix"},
            {**_good(), "id": "a", "owner": "alice", "status": "open"},
        ]
        result = summarise(entries)
        lines = result.splitlines()
        owner_lines = [l for l in lines if l.startswith("  ")]
        # "alice" and "open" should appear before "zara" and "wontfix".
        alice_pos = next(i for i, l in enumerate(owner_lines) if "alice" in l)
        zara_pos = next(i for i, l in enumerate(owner_lines) if "zara" in l)
        self.assertLess(alice_pos, zara_pos)


if __name__ == "__main__":
    unittest.main()
