"""Self-tests for tools/citation-check.py. Run with python tools/citation-check.test.py."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TOOL = Path(__file__).resolve().with_name("citation-check.py")


class CitationCheckTest(unittest.TestCase):
    def setUp(self):
        self._temporary = tempfile.TemporaryDirectory()
        self.root = Path(self._temporary.name)
        (self.root / "docs").mkdir()

    def tearDown(self):
        self._temporary.cleanup()

    def write(self, relative, text):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path

    def run_check(self, *arguments):
        return subprocess.run(
            [sys.executable, str(TOOL), "--root", str(self.root), *arguments],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )

    def check_doc(self, text, target_text=None, target="docs/target.md"):
        if target_text is not None:
            self.write(target, target_text)
        self.write("docs/check.md", text)
        return self.run_check("--path", "docs/check.md")

    def assert_problem(self, result, code, reference, detail):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(f"docs/check.md:1: {reference}: {code}: {detail}", result.stderr)

    def test_valid_reference_passes(self):
        result = self.check_doc("See `docs/target.md:2`.\n", "one\ntwo\nthree\n")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("checked 1 citation(s) in 1 file(s); 0 problem(s)", result.stdout)
        self.assertNotIn("CITATION_CHECK_", result.stderr)

    def test_missing_file_is_named(self):
        result = self.check_doc("See `docs/missing.md:1`.\n")

        self.assert_problem(
            result,
            "CITATION_CHECK_MISSING",
            "docs/missing.md:1",
            "no such file",
        )

    def test_line_past_the_end_is_named(self):
        result = self.check_doc("See `docs/target.md:9`.\n", "one\ntwo\n")

        self.assert_problem(
            result,
            "CITATION_CHECK_RANGE",
            "docs/target.md:9",
            "line 9 exceeds the 2-line file",
        )

    def test_blank_line_target_is_named(self):
        result = self.check_doc("See `docs/target.md:2`.\n", "one\n\nthree\n")

        self.assert_problem(
            result,
            "CITATION_CHECK_BLANK",
            "docs/target.md:2",
            "line 2 is blank",
        )

    def test_range_with_a_bad_end_is_named(self):
        result = self.check_doc("See `docs/target.md:2-9`.\n", "one\ntwo\nthree\n")

        self.assert_problem(
            result,
            "CITATION_CHECK_RANGE",
            "docs/target.md:2-9",
            "range 2-9 exceeds the 3-line file",
        )

    def test_a_range_end_may_land_on_a_blank_line(self):
        result = self.check_doc("See `docs/target.md:1-2`.\n", "one\n\n")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("checked 1 citation(s) in 1 file(s); 0 problem(s)", result.stdout)

    def test_a_link_label_is_resolved_through_its_target(self):
        self.write("docs/target.rs", "one\ntwo\nthree\n")
        self.write(
            "docs/specs/check.md",
            "| row | [`target.rs:2`](../target.rs) |\n",
        )

        result = self.run_check("--path", "docs/specs/check.md")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("checked 1 citation(s) in 1 file(s); 0 problem(s)", result.stdout)

    def test_comma_separated_lines_are_checked(self):
        result = self.check_doc("See `docs/target.md:1,9`.\n", "one\ntwo\n")

        self.assert_problem(
            result,
            "CITATION_CHECK_RANGE",
            "docs/target.md:1,9",
            "line 9 exceeds the 2-line file",
        )

    def test_a_listed_problem_passes(self):
        self.write("docs/target.md", "one\ntwo\n")
        self.write("docs/check.md", "See `docs/target.md:9`.\n")
        self.write(
            "docs/citation-allowlist.txt",
            "docs/check.md:1: docs/target.md:9\n",
        )

        result = self.run_check("--path", "docs/check.md")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("CITATION_CHECK_", result.stderr)
        self.assertIn(
            "checked 1 citation(s) in 1 file(s); 0 problem(s); "
            "allowlist 1 entries, 0 stale",
            result.stdout,
        )

    def test_an_unlisted_problem_fails_with_an_allowlist(self):
        self.write("docs/target.md", "one\ntwo\n")
        self.write(
            "docs/check.md",
            "See `docs/target.md:9` and `docs/target.md:10`.\n",
        )
        self.write(
            "docs/citation-allowlist.txt",
            "docs/check.md:1: docs/target.md:9\n",
        )

        result = self.run_check("--path", "docs/check.md")

        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(
            "docs/check.md:1: docs/target.md:10: CITATION_CHECK_RANGE",
            result.stderr,
        )
        self.assertNotIn("docs/check.md:1: docs/target.md:9:", result.stderr)
        self.assertIn(
            "checked 2 citation(s) in 1 file(s); 1 problem(s); "
            "allowlist 1 entries, 0 stale",
            result.stdout,
        )

    def test_a_stale_allowlist_entry_fails(self):
        self.write("docs/target.md", "one\ntwo\n")
        self.write("docs/check.md", "See `docs/target.md:2`.\n")
        self.write(
            "docs/citation-allowlist.txt",
            "docs/check.md:1: docs/target.md:2\n",
        )

        result = self.run_check("--path", "docs/check.md")

        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(
            "docs/check.md:1: docs/target.md:2: "
            "CITATION_CHECK_STALE_ALLOWLIST: no such problem",
            result.stderr,
        )
        self.assertIn(
            "checked 1 citation(s) in 1 file(s); 1 problem(s); "
            "allowlist 1 entries, 1 stale",
            result.stdout,
        )

    def test_write_allowlist_reproduces_the_current_problems(self):
        self.write("docs/target.md", "one\ntwo\n")
        self.write(
            "docs/specs/instructions/INDEX.md",
            "See `docs/target.md:9` and `docs/target.md:10`.\n",
        )
        self.write("docs/glossary.md", "No citation here.\n")
        self.write("docs/plans/one.md", "No citation here.\n")

        result = self.run_check("--write-allowlist")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("wrote docs/citation-allowlist.txt (2 entries)", result.stdout)
        self.assertEqual(
            (self.root / "docs/citation-allowlist.txt").read_bytes(),
            (
                b"docs/specs/instructions/INDEX.md:1: docs/target.md:10\n"
                b"docs/specs/instructions/INDEX.md:1: docs/target.md:9\n"
            ),
        )

        check = self.run_check("--check")

        self.assertEqual(check.returncode, 0, check.stdout + check.stderr)
        self.assertIn(
            "checked 2 citation(s) in 3 file(s); 0 problem(s); "
            "allowlist 2 entries, 0 stale",
            check.stdout,
        )

    def test_a_bare_file_name_is_a_continuation(self):
        result = self.check_doc("See `target.rs:1`.\n")

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("checked 0 citation(s) in 1 file(s); 0 problem(s)", result.stdout)

    def test_default_targets_include_the_index_glossary_and_plans(self):
        self.write("docs/specs/instructions/INDEX.md", "See `docs/missing.md:1`.\n")
        self.write("docs/glossary.md", "No citation here.\n")
        self.write("docs/plans/one.md", "No citation here.\n")

        result = self.run_check()

        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("docs/missing.md:1: CITATION_CHECK_MISSING", result.stderr)
        self.assertIn("checked 1 citation(s) in 3 file(s); 1 problem(s)", result.stdout)


if __name__ == "__main__":
    unittest.main()
