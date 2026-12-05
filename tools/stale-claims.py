#!/usr/bin/env python3
"""Flag an open claim whose parent issue or PR is already closed or merged.

A claim is an open issue labelled `claim` or titled `[claim] ...`. Its parent is
the issue or PR it names in the title, or a `Parent:` field in the body. A
closed or merged parent makes the claim STALE: the slice landed but the claim
was left open. An open parent is OK. A claim with no parent, or a parent that
cannot be read, is UNKNOWN.

    python tools/stale-claims.py --check
    python tools/stale-claims.py --check --json

`--check` prints one row per claim/parent pair and exits 1 when any row is
STALE. It never closes an issue. GitHub access is `gh api`, like the other
tools. Parsing and the verdict are pure functions so the self-test needs no
network.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from dataclasses import dataclass

DEFAULT_REPO = "Nixitov/Riptide-Native"

# A title reference is any `#N`; titles are short and name the parent on
# purpose. A body reference counts only in an explicit `Parent:` field, so a
# historical mention under `Related` cannot flag a live claim.
REFERENCE_RE = re.compile(r"#([0-9]+)")
BODY_PARENT_RE = re.compile(
    r"(?im)^[ \t]*(?:[-*][ \t]+)?parent(?:[ \t]+issue)?[ \t]*:[ \t]*(.+?)[ \t]*$"
)


def _names(values) -> tuple[str, ...]:
    names = []
    for value in values or ():
        if isinstance(value, dict):
            value = value.get("name") or value.get("login") or ""
        value = str(value).strip().lstrip("@")
        if value:
            names.append(value)
    return tuple(names)


@dataclass(frozen=True)
class Claim:
    number: int
    title: str = ""
    body: str = ""
    labels: tuple[str, ...] = ()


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
        labels=_names(payload.get("labels")),
    )


def is_claim(claim: Claim) -> bool:
    labels = {label.casefold() for label in claim.labels}
    return "claim" in labels or claim.title.strip().casefold().startswith("[claim]")


def parse_references(title: str, body: str) -> tuple[int, ...]:
    """Return the claim's parent numbers, title references first."""
    numbers = []
    seen = set()

    def add(number: int) -> None:
        if number not in seen:
            seen.add(number)
            numbers.append(number)

    for match in REFERENCE_RE.finditer(title or ""):
        add(int(match.group(1)))
    for match in BODY_PARENT_RE.finditer(body or ""):
        for reference in REFERENCE_RE.finditer(match.group(1)):
            add(int(reference.group(1)))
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
