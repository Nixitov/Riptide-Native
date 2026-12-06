#!/usr/bin/env python3
"""Flag an open claim whose parent issue or PR is already closed or merged.

A claim is an open issue labelled `claim`, titled `[claim] ...`, or carrying an
assignee; `tools/claim_state.py` defines that rule. Its parent is
any issue or PR number it names in the title or body: `#123`, `Closes #123`,
`Refs #123` or a bare `#123` in prose. A closed or merged parent makes the
claim STALE: the slice landed but the claim was left open. An open parent is
OK. A claim that names no parent, or a parent that cannot be read, is UNKNOWN.
A number quoted in a fenced code block or an inline code span is an example,
not a parent.

    python tools/stale-claims.py --check
    python tools/stale-claims.py --check --json

`--check` prints one row per claim/parent pair and exits 1 when any row is
STALE. It never closes an issue. GitHub access is `gh api`, like the other
tools. Parsing and the verdict are pure functions so the self-test needs no
network.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass

from claim_state import is_claimed, normalize_names

DEFAULT_REPO = "Nixitov/Riptide-Native"


def _load_claim_conflicts():
    """Load the sibling tool that owns the fenced/inline stripper (#965)."""
    here = os.path.dirname(os.path.abspath(__file__))
    path = os.path.join(here, "claim-conflicts.py")
    spec = importlib.util.spec_from_file_location("claim_conflicts", path)
    if spec is None or spec.loader is None:
        raise ImportError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


_claim_conflicts = _load_claim_conflicts()

# A claim names its parent as `#N` anywhere in the title or body, including
# `Closes #N`, `Refs #N`, `Related:` and prose. Fenced and inline code are
# removed first, so a quoted example is not a parent. Every reference is
# resolved; a claim that names none is UNKNOWN rather than a silent OK. A
# qualified `other/repo#N` is not a local parent, so it is dropped before
# parsing.
REFERENCE_RE = re.compile(r"#([0-9]+)")
CROSS_REPO_RE = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+")


@dataclass(frozen=True)
class Claim:
    number: int
    title: str = ""
    body: str = ""
    labels: tuple[str, ...] = ()
    assignees: tuple[str, ...] = ()


@dataclass(frozen=True)
class Row:
    claim: int
    reference: int | None
    state: str
    verdict: str

    @property
    def failed(self) -> bool:
        return self.verdict == "STALE"

    def line(self) -> str:
        reference = f"#{self.reference}" if self.reference is not None else "-"
        return f"#{self.claim} -> {reference} {self.state} {self.verdict}"

    def as_dict(self) -> dict:
        return {
            "claim": self.claim,
            "reference": self.reference,
            "state": self.state,
            "verdict": self.verdict,
        }


def claim_from_payload(payload: dict) -> Claim:
    return Claim(
        number=int(payload["number"]),
        title=str(payload.get("title") or ""),
        body=str(payload.get("body") or ""),
        labels=normalize_names(payload.get("labels")),
        assignees=normalize_names(payload.get("assignees")),
    )


def is_claim(claim: Claim) -> bool:
    return is_claimed(claim.labels, claim.title, claim.assignees)


def _strip_code(text: str) -> str:
    """Remove fenced and inline code using the shared claim-conflicts parser."""
    return _claim_conflicts._strip_inline_code(_claim_conflicts._strip_fenced_code(text))


def parse_references(title: str, body: str) -> tuple[int, ...]:
    """Return every local issue or PR number the claim names, title first.

    A number quoted in fenced or inline code is an example, not a parent. The
    stripper is the one from `tools/claim-conflicts.py` (#965), so an
    unterminated fence is removed to the end of its container and cannot leak
    its content into the scan.
    """
    title = _strip_code(title or "")
    body = _strip_code(body or "")
    text = CROSS_REPO_RE.sub("", f"{title}\n{body}")
    numbers = []
    seen = set()
    for match in REFERENCE_RE.finditer(text):
        number = int(match.group(1))
        if number not in seen:
            seen.add(number)
            numbers.append(number)
    return tuple(numbers)


def issue_state(payload: dict) -> str:
    state = str(payload.get("state") or "").strip().casefold()
    return state if state in ("open", "closed") else "unknown"


def pull_state(payload: dict) -> str:
    if payload.get("merged_at") or payload.get("merged"):
        return "merged"
    return issue_state(payload)


def verdict_for(state: str) -> str:
    if state in ("closed", "merged"):
        return "STALE"
    if state == "open":
        return "OK"
    return "UNKNOWN"


def evaluate(claims, states) -> tuple[Row, ...]:
    """Build the rows for the given claim payloads and parent states."""
    normalized = {
        int(number): str(state).strip().casefold()
        for number, state in (states or {}).items()
    }
    rows = []
    ordered = sorted(
        claims,
        key=lambda claim: int(
            claim.get("number") if isinstance(claim, dict) else claim.number
        ),
    )
    for payload in ordered:
        claim = claim_from_payload(payload) if isinstance(payload, dict) else payload
        references = parse_references(claim.title, claim.body)
        if not references:
            rows.append(Row(claim.number, None, "none", "UNKNOWN"))
            continue
        for number in references:
            state = normalized.get(number, "unknown")
            rows.append(Row(claim.number, number, state, verdict_for(state)))
    return tuple(rows)


def decode_json(text: str, paginate: bool = False):
    """Decode one JSON value, or the concatenated pages `gh --paginate` emits."""
    text = (text or "").strip()
    if not text:
        return [] if paginate else None
    decoder = json.JSONDecoder()
    values = []
    index = 0
    while index < len(text):
        while index < len(text) and text[index].isspace():
            index += 1
        if index >= len(text):
            break
        value, index = decoder.raw_decode(text, index)
        values.append(value)
    if not values:
        return [] if paginate else None
    if not paginate:
        return values[-1]
    flattened = []
    for value in values:
        if isinstance(value, list):
            flattened.extend(value)
        else:
            flattened.append(value)
    return flattened


class GitHub:
    """The small `gh api` surface this tool needs."""

    def __init__(self, repo: str):
        self.repo = repo

    def open_issues(self) -> list[dict]:
        value = self._api(
            f"repos/{self.repo}/issues?state=open&per_page=100", paginate=True
        )
        if not isinstance(value, list):
            return []
        return [
            item
            for item in value
            if isinstance(item, dict) and "pull_request" not in item
        ]

    def issue(self, number: int) -> dict | None:
        return self._api(f"repos/{self.repo}/issues/{number}", allow_missing=True)

    def pull(self, number: int) -> dict | None:
        return self._api(f"repos/{self.repo}/pulls/{number}", allow_missing=True)

    def reference_state(self, number: int) -> str:
        payload = self.issue(number)
        if not isinstance(payload, dict):
            return "unknown"
        if payload.get("pull_request"):
            pull = self.pull(number)
            if isinstance(pull, dict):
                return pull_state(pull)
        return issue_state(payload)

    def _api(self, path: str, paginate: bool = False, allow_missing: bool = False):
        command = ["gh", "api"]
        if paginate:
            command.append("--paginate")
        command.append(path)
        try:
            completed = subprocess.run(
                command,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                check=False,
            )
        except OSError as error:
            raise SystemExit(f"error: cannot run gh: {error}")
        if completed.returncode != 0:
            detail = (completed.stderr or completed.stdout or "").strip()
            if allow_missing and ("HTTP 404" in detail or "Not Found" in detail):
                return None
            raise SystemExit(
                f"error: gh api {path} failed (exit {completed.returncode}): {detail}"
            )
        return decode_json(completed.stdout, paginate=paginate)


def main(argv=None, *, client=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--check",
        action="store_true",
        required=True,
        help="audit the open claim set and exit 1 on a stale claim",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="print the rows as JSON instead of one line per row",
    )
    parser.add_argument(
        "--repo",
        default=os.environ.get("GITHUB_REPOSITORY", DEFAULT_REPO),
        help=f"owner/repository (default: GITHUB_REPOSITORY or {DEFAULT_REPO})",
    )
    args = parser.parse_args(argv)
    github = client if client is not None else GitHub(args.repo)

    claims = []
    for payload in github.open_issues():
        claim = claim_from_payload(payload)
        if is_claim(claim):
            claims.append(claim)
    references = sorted(
        {
            number
            for claim in claims
            for number in parse_references(claim.title, claim.body)
        }
    )
    states = {number: github.reference_state(number) for number in references}
    rows = evaluate(claims, states)

    if args.json:
        print(json.dumps([row.as_dict() for row in rows], indent=2))
    else:
        for row in rows:
            print(row.line())
    return 1 if any(row.failed for row in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
