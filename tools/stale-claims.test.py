"""Self-tests for tools/stale-claims.py. Run with python tools/stale-claims.test.py.

The fixtures are the real claim shapes from 2026-12-05. #933 stayed open after
its parent #914 closed; #963's parent #962 is still open; #962 cites the nine
claims that were closed by hand; #921 names #909 in prose. A synthetic claim
with no `#N` at all is the UNKNOWN case. No test touches the network: the fake
client returns the payloads below and the reference states.
"""

import contextlib
import importlib.util
import io
import json
import os
import sys
import unittest

_TOOLS = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location(
    "stale_claims", os.path.join(_TOOLS, "stale-claims.py")
)
_mod = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = _mod
_spec.loader.exec_module(_mod)

REPO = "Nixitov/Riptide-Native"

# The real #933 shape: the title names #914, which closed when the slice landed.
CLAIM_STALE = {
    "number": 933,
    "title": "[claim] cover acphal shape-context error paths (#914)",
    "body": "Owner: @AltewamaPrime\nStatus: active\n\n## Related\n- #914\n",
    "labels": [{"name": "claim"}],
}
# The real #963 shape: its parent #962 is still open.
CLAIM_OK = {
    "number": 963,
    "title": "[claim] flag claim issues whose parent issue is already closed (#962)",
    "body": "Owner: @AltewamaPrime\nStatus: active\n",
    "labels": [{"name": "claim"}],
}
# A claim with no `#N` anywhere: the only UNKNOWN-by-absence case.
CLAIM_UNKNOWN = {
    "number": 921,
    "title": "[claim] mark N3 typed-load writer plan historical",
    "body": "Owner: @ashishdhillon\nStatus: active\n",
    "labels": [{"name": "claim"}],
}
# The real #962 shape after the maintainer added the claim label: the body
# cites the nine claim issues that were closed by hand on 2026-12-05.
HISTORY_NUMBERS = (933, 934, 940, 945, 946, 949, 952, 956, 959)
CLAIM_HISTORY = {
    "number": 962,
    "title": "tools: flag claim issues whose parent issue is already closed",
    "body": (
        "In one day they were not, and each one had to be found and closed by "
        "hand: #933, #934, #940, #945, #946, #949, #952, #956, #959.\n"
    ),
    "labels": [{"name": "good first issue"}, {"name": "claim"}, {"name": "tooling"}],
}
# A label-only claim whose parent is a body field, and string labels.
CLAIM_BODY_PARENT = {
    "number": 700,
    "title": "[claim] tidy the tool index",
    "body": "Owner: @someone\nParent: #699\nStatus: active\n",
    "labels": ["claim"],
}
# A claim signalled only by the label, with no parent reference.
CLAIM_LABEL_ONLY = {
    "number": 950,
    "title": "docs(github): add a pull-request template",
    "body": "Owner: unassigned\nStatus: available\n",
    "labels": [{"name": "claim"}],
}
# A claim signalled only by the title prefix, with no `claim` label.
CLAIM_TITLE_ONLY = {
    "number": 701,
    "title": "[claim] title-only claim",
    "body": "Owner: @someone\nStatus: active\n",
    "labels": [{"name": "documentation"}],
}
# A claim signalled only by its assignee, with a parent in the body.
CLAIM_ASSIGNEE_ONLY = {
    "number": 702,
    "title": "tidy the tool index",
    "body": "Owner: @someone\nParent: #699\nStatus: active\n",
    "labels": [{"name": "documentation"}],
    "assignees": [{"login": "someone"}],
}
# Not a claim: no label, title prefix or assignee.
ISSUE_NOT_CLAIM = {
    "number": 12,
    "title": "Work board: claim before you start",
    "body": "Owner: unassigned\n",
    "labels": [{"name": "process"}],
}

STATES = {914: "closed", 962: "open", 699: "closed", 909: "open"}


class FakeClient:
    """A GitHub client with the fixture payloads and no network."""

    def __init__(self, claims, states):
        self._claims = {claim["number"]: claim for claim in claims}
        self._states = dict(states)
        self.open_calls = 0
        self.lookups = []

    def open_issues(self):
        self.open_calls += 1
        return [self._claims[number] for number in sorted(self._claims)]

    def reference_state(self, number):
        self.lookups.append(number)
        return self._states.get(number, "unknown")


def run_main(argv, client):
    output = io.StringIO()
    with contextlib.redirect_stdout(output):
        code = _mod.main(argv, client=client)
    return code, output.getvalue().splitlines()


class ParsingTests(unittest.TestCase):
    def test_title_parent_is_the_number_in_parentheses(self):
        self.assertEqual(
            _mod.parse_references(CLAIM_STALE["title"], CLAIM_STALE["body"]),
            (914,),
        )

    def test_title_reference_without_parentheses_also_counts(self):
        self.assertEqual(_mod.parse_references("[claim] flag #42", ""), (42,))

    def test_body_parent_field_counts(self):
        self.assertEqual(
            _mod.parse_references("tidy", "Parent: #699\nStatus: active"),
            (699,),
        )

    def test_body_parent_field_accepts_a_list(self):
        self.assertEqual(
            _mod.parse_references("tidy", "Parent issue: #699, #700"),
            (699, 700),
        )

    def test_closes_and_refs_keywords_count(self):
        self.assertEqual(
            _mod.parse_references("[claim] tidy", "Closes #12\nRefs #13"),
            (12, 13),
        )

    def test_bare_references_in_prose_and_related_count(self):
        self.assertEqual(
            _mod.parse_references(
                "[claim] Remove the 0x5c8f990 int3 registration bridge",
                "Related: #13 (closed), #45, ADR 0023, #12",
            ),
            (13, 45, 12),
        )

    def test_other_repository_reference_is_not_local(self):
        self.assertEqual(
            _mod.parse_references("[claim] port other/repo#8", "See also #9"),
            (9,),
        )

    def test_slash_separated_references_all_count(self):
        self.assertEqual(
            _mod.parse_references("", "Conflicts with #31/#34/#37"),
            (31, 34, 37),
        )

    def test_deduplicates_and_keeps_title_references_first(self):
        self.assertEqual(
            _mod.parse_references("[claim] work (#7)", "Parent: #8\n#7"),
            (7, 8),
        )

    def test_no_reference_is_empty(self):
        self.assertEqual(_mod.parse_references("[claim] tidy", "Owner: @x"), ())


class CodeFenceTests(unittest.TestCase):
    """A reference inside quoted code is an example, not a parent."""

    def test_backtick_fence_reference_is_not_a_parent(self):
        body = "Parent: #1001\n\nExample:\n```text\n#950\n```\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_tilde_fence_reference_is_not_a_parent(self):
        body = "Parent: #1001\n\n~~~text\n#950\n~~~\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_inline_code_reference_is_not_a_parent(self):
        body = "Parent: #1001\n\nThe example `#950` is not a parent.\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_title_inline_code_reference_is_not_a_parent(self):
        self.assertEqual(
            _mod.parse_references("[claim] quote `#950` (#1001)", ""),
            (1001,),
        )

    def test_real_reference_after_a_fenced_example_still_counts(self):
        body = "Example:\n```\n#950\n```\n\nParent: #1001\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_unterminated_fence_does_not_leak_into_the_scan(self):
        body = "Parent: #1001\n\n```text\n#950\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_blockquote_fence_reference_is_not_a_parent(self):
        body = "> ~~~\n> #950\n> ~~~\n\nParent: #1001\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_blockquote_fence_ends_with_its_container(self):
        body = "> ```\n> #950\n\nParent: #1001\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))

    def test_fenced_only_body_has_no_parent(self):
        self.assertEqual(
            _mod.parse_references("[claim] example", "```\n#950\n```\n"),
            (),
        )

    def test_reference_outside_inline_code_still_counts(self):
        body = "The example `#950` is not a parent; the real parent is #1001.\n"
        self.assertEqual(_mod.parse_references("[claim] example", body), (1001,))


class ClaimTests(unittest.TestCase):
    def test_label_title_prefix_or_assignee_marks_a_claim(self):
        self.assertTrue(_mod.is_claim(_mod.claim_from_payload(CLAIM_STALE)))
        self.assertTrue(_mod.is_claim(_mod.claim_from_payload(CLAIM_BODY_PARENT)))
        self.assertTrue(_mod.is_claim(_mod.claim_from_payload(CLAIM_TITLE_ONLY)))
        self.assertTrue(_mod.is_claim(_mod.claim_from_payload(CLAIM_ASSIGNEE_ONLY)))
        self.assertFalse(_mod.is_claim(_mod.claim_from_payload(ISSUE_NOT_CLAIM)))

    def test_payload_accepts_string_and_object_labels(self):
        claim = _mod.claim_from_payload(CLAIM_BODY_PARENT)
        self.assertEqual(claim.labels, ("claim",))
        self.assertEqual(claim.number, 700)


class FakeGitHub(_mod.GitHub):
    """The real reference_state logic over fixture issue and pull payloads."""

    def __init__(self, issues=None, pulls=None):
        super().__init__(REPO)
        self._issues = issues or {}
        self._pulls = pulls or {}

    def issue(self, number):
        return self._issues.get(number)

    def pull(self, number):
        return self._pulls.get(number)


class StateTests(unittest.TestCase):
    def test_issue_state(self):
        self.assertEqual(_mod.issue_state({"state": "open"}), "open")
        self.assertEqual(_mod.issue_state({"state": "closed"}), "closed")

    def test_pull_state_prefers_merged(self):
        self.assertEqual(
            _mod.pull_state({"state": "closed", "merged_at": "2026-12-05T20:00:00Z"}),
            "merged",
        )
        self.assertEqual(
            _mod.pull_state({"state": "closed", "merged": True}),
            "merged",
        )
        self.assertEqual(_mod.pull_state({"state": "open"}), "open")
        self.assertEqual(_mod.pull_state({"state": "closed"}), "closed")

    def test_unknown_state(self):
        self.assertEqual(_mod.issue_state({}), "unknown")

    def test_reference_state_resolves_a_merged_pull(self):
        client = FakeGitHub(
            issues={
                913: {
                    "number": 913,
                    "state": "closed",
                    "pull_request": {"url": "https://example.invalid/pull/913"},
                }
            },
            pulls={
                913: {
                    "number": 913,
                    "state": "closed",
                    "merged_at": "2026-12-05T20:00:00Z",
                }
            },
        )
        self.assertEqual(client.reference_state(913), "merged")

    def test_reference_state_resolves_an_open_issue(self):
        client = FakeGitHub(issues={962: {"number": 962, "state": "open"}})
        self.assertEqual(client.reference_state(962), "open")

    def test_reference_state_missing_is_unknown(self):
        self.assertEqual(FakeGitHub().reference_state(404), "unknown")


class ClientTests(unittest.TestCase):
    def test_open_issues_drops_pull_requests(self):
        class Client(_mod.GitHub):
            def _api(self, path, paginate=False, allow_missing=False):
                return [
                    {"number": 1, "title": "issue"},
                    {"number": 2, "title": "pull", "pull_request": {}},
                ]

        self.assertEqual(
            [item["number"] for item in Client(REPO).open_issues()],
            [1],
        )

    def test_decode_json_handles_paginated_pages(self):
        self.assertEqual(
            _mod.decode_json('[{"number": 1}]\n[{"number": 2}]', paginate=True),
            [{"number": 1}, {"number": 2}],
        )


class RowTests(unittest.TestCase):
    def test_closed_parent_is_stale_and_open_parent_is_ok(self):
        rows = _mod.evaluate(
            [CLAIM_STALE, CLAIM_OK],
            STATES,
        )
        self.assertEqual(
            [row.line() for row in rows],
            [
                "#933 -> #914 closed STALE",
                "#963 -> #962 open OK",
            ],
        )
        self.assertEqual([row.failed for row in rows], [True, False])

    def test_no_parent_is_unknown(self):
        rows = _mod.evaluate([CLAIM_UNKNOWN], STATES)
        self.assertEqual([row.line() for row in rows], ["#921 -> - none UNKNOWN"])
        self.assertFalse(rows[0].failed)

    def test_merged_parent_is_stale(self):
        rows = _mod.evaluate([CLAIM_STALE], {914: "merged"})
        self.assertEqual([row.line() for row in rows], ["#933 -> #914 merged STALE"])

    def test_missing_parent_is_unknown(self):
        rows = _mod.evaluate([CLAIM_STALE], {})
        self.assertEqual([row.line() for row in rows], ["#933 -> #914 unknown UNKNOWN"])
        self.assertFalse(rows[0].failed)

    def test_body_parent_is_evaluated(self):
        rows = _mod.evaluate([CLAIM_BODY_PARENT], STATES)
        self.assertEqual([row.line() for row in rows], ["#700 -> #699 closed STALE"])

    def test_assignee_only_claim_reference_is_evaluated(self):
        rows = _mod.evaluate([CLAIM_ASSIGNEE_ONLY], STATES)
        self.assertEqual([row.line() for row in rows], ["#702 -> #699 closed STALE"])

    def test_history_references_make_the_claim_stale(self):
        rows = _mod.evaluate(
            [CLAIM_HISTORY],
            {number: "closed" for number in HISTORY_NUMBERS},
        )
        self.assertEqual(len(rows), len(HISTORY_NUMBERS))
        self.assertTrue(all(row.failed for row in rows))
        self.assertEqual(rows[0].line(), "#962 -> #933 closed STALE")
        self.assertEqual(rows[-1].line(), "#962 -> #959 closed STALE")

    def test_rows_are_sorted_by_claim_number(self):
        rows = _mod.evaluate([CLAIM_OK, CLAIM_STALE], STATES)
        self.assertEqual([row.claim for row in rows], [933, 963])


class CliTests(unittest.TestCase):
    def client(self, claims, states=STATES):
        return FakeClient(claims, states)

    def test_check_exits_one_on_stale(self):
        code, lines = run_main(
            ["--check"],
            self.client([CLAIM_STALE, CLAIM_OK, CLAIM_UNKNOWN]),
        )
        self.assertEqual(code, 1)
        self.assertEqual(
            lines,
            [
                "#921 -> - none UNKNOWN",
                "#933 -> #914 closed STALE",
                "#963 -> #962 open OK",
            ],
        )

    def test_check_exits_one_on_history_references(self):
        code, lines = run_main(
            ["--check"],
            self.client([CLAIM_HISTORY], {number: "closed" for number in HISTORY_NUMBERS}),
        )
        self.assertEqual(code, 1)
        self.assertEqual(len(lines), len(HISTORY_NUMBERS))
        self.assertEqual(lines[0], "#962 -> #933 closed STALE")
        self.assertEqual(lines[-1], "#962 -> #959 closed STALE")

    def test_check_exits_zero_when_open_or_unknown(self):
        code, lines = run_main(
            ["--check"],
            self.client([CLAIM_OK, CLAIM_UNKNOWN]),
        )
        self.assertEqual(code, 0)
        self.assertEqual(
            lines,
            [
                "#921 -> - none UNKNOWN",
                "#963 -> #962 open OK",
            ],
        )

    def test_json_prints_rows_and_keeps_the_exit_code(self):
        code, lines = run_main(
            ["--check", "--json"],
            self.client([CLAIM_OK, CLAIM_STALE]),
        )
        self.assertEqual(code, 1)
        self.assertEqual(
            json.loads("\n".join(lines)),
            [
                {"claim": 933, "reference": 914, "state": "closed", "verdict": "STALE"},
                {"claim": 963, "reference": 962, "state": "open", "verdict": "OK"},
            ],
        )

    def test_label_only_claim_without_parent_is_unknown(self):
        code, lines = run_main(["--check"], self.client([CLAIM_LABEL_ONLY]))
        self.assertEqual(code, 0)
        self.assertEqual(lines, ["#950 -> - none UNKNOWN"])

    def test_assignee_only_claim_is_checked(self):
        code, lines = run_main(["--check"], self.client([CLAIM_ASSIGNEE_ONLY]))
        self.assertEqual(code, 1)
        self.assertEqual(lines, ["#702 -> #699 closed STALE"])

    def test_non_claim_issues_are_skipped(self):
        code, lines = run_main(
            ["--check"],
            self.client([CLAIM_OK, ISSUE_NOT_CLAIM]),
        )
        self.assertEqual(code, 0)
        self.assertEqual(lines, ["#963 -> #962 open OK"])

    def test_check_reads_every_open_issue_once(self):
        fake = self.client([CLAIM_OK, CLAIM_STALE])
        run_main(["--check"], fake)
        self.assertEqual(fake.open_calls, 1)
        self.assertEqual(fake.lookups, [914, 962])


if __name__ == "__main__":
    unittest.main()
