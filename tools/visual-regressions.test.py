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
build_plan = _mod.build_plan
format_plan = _mod.format_plan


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

    def test_windows_root_relative_expected_rejected(self):
        entry = {**_good(), "expected": "\\abs\\path.png"}
        errors = validate([entry])
        self.assertEqual(len(errors), 1)
        self.assertIn("absolute path not allowed", errors[0])
        self.assertIn("expected", errors[0])

    def test_windows_drive_absolute_expected_rejected(self):
        for path in ("C:\\abs\\path.png", "C:/abs/path.png", "C:relative.png"):
            with self.subTest(path=path):
                entry = {**_good(), "expected": path}
                errors = validate([entry])
                self.assertEqual(len(errors), 1, msg=f"path={path!r}")
                self.assertIn("absolute path not allowed", errors[0])
                self.assertIn("expected", errors[0])

    def test_windows_drive_absolute_actual_rejected(self):
        entry = {**_good(), "actual": "C:\\abs\\path.png"}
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

    def test_relative_subdirectories_ok(self):
        for path in ("subdir/file.png", "subdir\\file.png"):
            with self.subTest(path=path):
                entry = {**_good(), "expected": path}
                self.assertEqual(validate([entry]), [], msg=f"path={path!r}")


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


class FieldTypeTest(unittest.TestCase):
    def test_non_string_id_is_named(self):
        errors = validate([{**_good(), "id": ["x"]}])
        self.assertTrue(any("id: expected a string" in error for error in errors))

    def test_non_string_status_is_named(self):
        errors = validate([{**_good(), "status": ["open"]}])
        self.assertTrue(any("status: expected a string" in error for error in errors))
        self.assertFalse(any("unknown status" in error for error in errors))

    def test_non_string_owner_is_named(self):
        errors = validate([{**_good(), "owner": ["alice"]}])
        self.assertTrue(any("owner: expected a string" in error for error in errors))

    def test_non_string_title_is_named(self):
        errors = validate([{**_good(), "title": {"text": "x"}}])
        self.assertTrue(any("title: expected a string" in error for error in errors))

    def test_non_string_paths_are_named(self):
        errors = validate([{**_good(), "expected": ["ref.png"], "actual": {"a": 1}}])
        self.assertTrue(any("expected: expected a string" in error for error in errors))
        self.assertTrue(any("actual: expected a string" in error for error in errors))

    def test_non_string_paths_with_captures_do_not_crash(self):
        with _tmpdir() as root:
            errors = validate(
                [{**_good(), "expected": ["ref.png"], "actual": {"a": 1}}],
                captures_root=root,
            )
        self.assertTrue(any("expected: expected a string" in error for error in errors))
        self.assertTrue(any("actual: expected a string" in error for error in errors))

    def test_non_table_entry_is_named(self):
        errors = validate([["not", "a", "table"]])
        self.assertTrue(any("expected a table" in error for error in errors))


class EmptyFieldTest(unittest.TestCase):
    def test_empty_id_is_named(self):
        errors = validate([{**_good(), "id": ""}])
        self.assertTrue(any("id: must not be empty" in error for error in errors))

    def test_empty_title_is_named(self):
        errors = validate([{**_good(), "title": "   "}])
        self.assertTrue(any("title: must not be empty" in error for error in errors))

    def test_empty_paths_are_named_even_with_captures(self):
        with _tmpdir() as root:
            open(os.path.join(root, "a.png"), "w").close()
            open(os.path.join(root, "b.png"), "w").close()
            errors = validate(
                [{**_good(), "expected": "", "actual": "   "}],
                captures_root=root,
            )
        self.assertTrue(any("expected: must not be empty" in error for error in errors))
        self.assertTrue(any("actual: must not be empty" in error for error in errors))
        self.assertFalse(any("file not found" in error for error in errors))

    def test_empty_id_is_not_counted_as_a_duplicate(self):
        errors = validate([{**_good(), "id": ""}, {**_good(), "id": ""}])
        self.assertEqual(sum("must not be empty" in error for error in errors), 2)
        self.assertFalse(any("duplicate id" in error for error in errors))


class CapturesRootTest(unittest.TestCase):
    def test_directory_at_image_path_rejected_with_field_name(self):
        with _tmpdir() as root:
            entry = _good()
            os.makedirs(os.path.join(root, entry["expected"]))
            os.makedirs(os.path.join(root, entry["actual"]))
            errors = validate([entry], captures_root=root)
        self.assertEqual(len(errors), 2)
        self.assertTrue(any("expected" in error and "regular file" in error for error in errors))
        self.assertTrue(any("actual" in error and "regular file" in error for error in errors))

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


class PlanTest(unittest.TestCase):
    def test_empty_plan(self):
        self.assertEqual(build_plan([]), [])
        self.assertEqual(format_plan([]), "pairs: 0")

    def test_plan_preserves_list_order_and_fields(self):
        first = {**_good(), "id": "first"}
        second = {**_good(), "id": "second", "expected": "ref/second.png", "actual": "run/second.png"}
        plan = build_plan([first, second])
        self.assertEqual([item["id"] for item in plan], ["first", "second"])
        self.assertEqual(plan[0]["expected"], first["expected"])
        self.assertEqual(plan[1]["actual"], second["actual"])
        self.assertTrue(all(item["resolution"] == "1440p" for item in plan))

    def test_plan_resolution_override(self):
        self.assertEqual(build_plan([_good()], "1080p")[0]["resolution"], "1080p")

    def test_plan_text_is_stable(self):
        text = format_plan(build_plan([_good()]))
        self.assertIn("pairs: 1", text)
        self.assertIn("shadow-acne: resolution=1440p", text)
        self.assertIn("expected=ref/shadow-acne-ref.png", text)
        self.assertIn("actual=run/shadow-acne-actual.png", text)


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
