"""Self-tests for tools/evidence-backfill.py. Run with python tools/evidence-backfill.test.py.

The fixtures are synthetic and live in a temporary directory. They cover the
cases the report must distinguish:

- a file whose body states its command, so the candidate is reported;
- a file that states nothing, so no candidate is invented;
- a file whose body date differs from its path date, so the date is reported
  as ambiguous and never proposed as a value;
- result sentences that state an outcome without a leading count;
- prose and code that must not become result or command candidates;
- a text fence whose data line starts with an executable name.

The last test runs the CLI and proves that --report writes nothing.
"""

import contextlib
import importlib.util
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path

_TOOLS = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "evidence_backfill", os.path.join(_TOOLS, "evidence-backfill.py")
)
_mod = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = _mod
_spec.loader.exec_module(_mod)

BODY_COMMAND = """\
# Body command

The run happened on 2026-12-06.

```sh
cargo test -p riptide-render
```

All 12 tests passed.
"""

STATES_NOTHING = """\
# Notes

Nothing was run. No machine is named.
"""

DATE_AMBIGUOUS = """\
# Run 93, 2026-12-05

The run happened on 2026-12-05.
"""

RESULT_FORMS = """\
# Outcome forms

Both tests passed in the final run.

```text
test synthetic_40_bit_layout_reports_mappings_holes_and_out_of_range_pages ... ok
```
"""

PROSE_AND_CODE = """\
# Not candidates

passed to the thread by `0x5caba6c`. The consumer can batch lists.

result = suite['run_scatter'](fixture.raw, rows)

```sh
result = suite['run_scatter'](fixture.raw, rows)
```
"""

TEXT_FENCE_NODE = """\
# Host table

```text
node mask           0                           0
```
"""

PROMPTED_TEXT_COMMAND = """\
# Transcript

```text
$ cargo test -p riptide-mem
```
"""

CONSOLE_RESULT = """\
# Console

```console
running 1 test
test console_output ... ok
```
"""


def _write(root, relative, text):
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")
    return path


class AnalyzeTextTests(unittest.TestCase):
    def test_body_command_is_reported_with_its_line(self):
        report = _mod.analyze_text(
            BODY_COMMAND, "docs/evidence/2026-12-06/body-command.md"
        )

        self.assertEqual(report.missing, ("command", "host", "result"))
        candidate = report.candidates["command"][0]
        self.assertEqual(candidate.value, "cargo test -p riptide-render")
        self.assertEqual(candidate.line, 6)
        self.assertIsNone(report.date_mismatch)

    def test_body_result_is_reported_with_its_line(self):
        report = _mod.analyze_text(
            BODY_COMMAND, "docs/evidence/2026-12-06/body-command.md"
        )

        candidate = report.candidates["result"][0]
        self.assertEqual(candidate.value, "All 12 tests passed.")
        self.assertEqual(candidate.line, 9)

    def test_env_prefixed_fenced_command_is_reported(self):
        text = """\
# Environment

```sh
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all cargo test -p riptide-render
```
"""

        report = _mod.analyze_text(
            text, "docs/evidence/2026-12-06/env-command.md"
        )

        candidate = report.candidates["command"][0]
        self.assertEqual(
            candidate.value,
            "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER=wine WINEDEBUG=-all "
            "cargo test -p riptide-render",
        )
        self.assertEqual(candidate.line, 4)

    def test_result_sentences_without_a_count_are_reported(self):
        report = _mod.analyze_text(
            RESULT_FORMS, "docs/evidence/2026-12-06/result-forms.md"
        )

        candidates = report.candidates["result"]
        self.assertEqual(
            [candidate.value for candidate in candidates],
            [
                "Both tests passed in the final run.",
                "test synthetic_40_bit_layout_reports_mappings_holes_and_out_of_range_pages ... ok",
            ],
        )
        self.assertEqual([candidate.line for candidate in candidates], [3, 6])

    def test_prose_and_code_are_not_result_candidates(self):
        report = _mod.analyze_text(
            PROSE_AND_CODE, "docs/evidence/2026-12-06/prose-and-code.md"
        )

        self.assertNotIn("result", report.candidates)
        self.assertNotIn("command", report.candidates)

    def test_text_fence_node_line_is_not_a_command(self):
        report = _mod.analyze_text(
            TEXT_FENCE_NODE, "docs/evidence/2026-12-06/text-fence-node.md"
        )

        self.assertNotIn("command", report.candidates)

    def test_prompted_command_in_a_text_fence_is_still_reported(self):
        report = _mod.analyze_text(
            PROMPTED_TEXT_COMMAND, "docs/evidence/2026-12-06/prompted-text-command.md"
        )

        candidate = report.candidates["command"][0]
        self.assertEqual(candidate.value, "cargo test -p riptide-mem")
        self.assertEqual(candidate.line, 4)

    def test_console_test_line_is_reported(self):
        report = _mod.analyze_text(
            CONSOLE_RESULT, "docs/evidence/2026-12-06/console-result.md"
        )

        candidate = report.candidates["result"][0]
        self.assertEqual(candidate.value, "test console_output ... ok")
        self.assertEqual(candidate.line, 5)

    def test_file_that_states_nothing_has_no_candidates(self):
        report = _mod.analyze_text(
            STATES_NOTHING, "docs/evidence/2026-12-06/states-nothing.md"
        )

        self.assertEqual(report.missing, ("command", "host", "result"))
        self.assertEqual(report.candidates, {})
        self.assertIsNone(report.date_mismatch)

    def test_body_date_that_differs_from_the_path_is_ambiguous_not_a_candidate(self):
        report = _mod.analyze_text(
            DATE_AMBIGUOUS, "docs/evidence/2026-12-06/date-ambiguous.md"
        )

        self.assertNotIn("date", report.missing)
        self.assertNotIn("date", report.candidates)
        self.assertIsNotNone(report.date_mismatch)
        self.assertEqual(report.date_mismatch.value, "2026-12-05")
        self.assertEqual(report.date_mismatch.line, 1)
        self.assertEqual(report.date_mismatch.note, "path date is 2026-12-06")


class SummaryTests(unittest.TestCase):
    def setUp(self):
        self.reports = [
            _mod.analyze_text(
                BODY_COMMAND, "docs/evidence/2026-12-06/body-command.md"
            ),
            _mod.analyze_text(
                STATES_NOTHING, "docs/evidence/2026-12-06/states-nothing.md"
            ),
            _mod.analyze_text(
                DATE_AMBIGUOUS, "docs/evidence/2026-12-06/date-ambiguous.md"
            ),
        ]
        self.summary = _mod.summarize(self.reports)

    def test_summary_counts_match_the_reports(self):
        self.assertEqual(self.summary["files"], 3)
        self.assertEqual(self.summary["fields"]["command"]["missing"], 3)
        self.assertEqual(self.summary["fields"]["command"]["candidate"], 1)
        self.assertEqual(self.summary["fields"]["command"]["without"], 2)
        self.assertEqual(self.summary["fields"]["host"]["missing"], 3)
        self.assertEqual(self.summary["fields"]["host"]["candidate"], 0)
        self.assertEqual(self.summary["fields"]["host"]["without"], 3)
        self.assertEqual(self.summary["fields"]["result"]["missing"], 3)
        self.assertEqual(self.summary["fields"]["result"]["candidate"], 1)
        self.assertEqual(self.summary["fields"]["result"]["without"], 2)
        self.assertEqual(self.summary["date_mismatch"], 1)
        self.assertEqual(self.summary["completable"], 0)

    def test_summary_lines_use_the_same_counts(self):
        text = _mod.format_summary(self.summary)

        self.assertIn("files scanned: 3", text)
        self.assertIn("command: 3 missing, 1 with a candidate, 2 without", text)
        self.assertIn("date: 0 missing, 0 with a candidate, 1 mismatch", text)
        self.assertIn("host: 3 missing, 0 with a candidate, 3 without", text)
        self.assertIn("result: 3 missing, 1 with a candidate, 2 without", text)
        self.assertIn("completable by header only: 0", text)

    def test_table_names_each_file_and_candidate_line(self):
        text = _mod.format_report(self.reports)

        self.assertIn("body-command.md", text)
        self.assertIn("command@L6", text)
        self.assertIn("result@L9", text)
        self.assertIn("states-nothing.md", text)
        self.assertIn("date-ambiguous.md", text)
        self.assertIn("date mismatch@L1", text)
        self.assertIn("path date is 2026-12-06", text)


class ReportCliTests(unittest.TestCase):
    def test_report_runs_offline_and_writes_nothing(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            _write(
                root,
                "docs/evidence/2026-12-06/body-command.md",
                BODY_COMMAND,
            )
            _write(
                root,
                "docs/evidence/2026-12-06/states-nothing.md",
                STATES_NOTHING,
            )
            _write(
                root,
                "docs/evidence/2026-12-06/date-ambiguous.md",
                DATE_AMBIGUOUS,
            )
            allowlist = _write(
                root,
                "docs/evidence/header-allowlist.txt",
                "\n".join(
                    [
                        "docs/evidence/2026-12-06/body-command.md",
                        "docs/evidence/2026-12-06/date-ambiguous.md",
                        "docs/evidence/2026-12-06/states-nothing.md",
                    ]
                )
                + "\n",
            )
            before = allowlist.read_bytes()

            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                status = _mod.main(
                    [
                        "--report",
                        "--root",
                        str(root),
                        "--allowlist",
                        str(allowlist),
                    ]
                )

            self.assertEqual(status, 0)
            self.assertEqual(allowlist.read_bytes(), before)
            self.assertEqual(
                sorted(path.name for path in (root / "docs/evidence").rglob("*") if path.is_file()),
                [
                    "body-command.md",
                    "date-ambiguous.md",
                    "header-allowlist.txt",
                    "states-nothing.md",
                ],
            )
            text = output.getvalue()
            self.assertIn("files scanned: 3", text)
            self.assertIn("command: 3 missing, 1 with a candidate, 2 without", text)


if __name__ == "__main__":
    unittest.main(verbosity=2)
