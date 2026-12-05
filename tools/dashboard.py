#!/usr/bin/env python3
"""Refresh the marked 7-day dashboard block in README.md.

Uses the GitHub search API. Reads GITHUB_TOKEN/GH_TOKEN, or asks `gh auth token`
when run locally. Only the text between the dashboard markers is replaced.
"""
import argparse
import datetime as dt
import json
import os
import re
import subprocess
from pathlib import Path
import sys
import urllib.error
import urllib.parse
import urllib.request

START = "<!-- dashboard:start -->"
END = "<!-- dashboard:end -->"
API = "https://api.github.com/search/issues"


def token() -> str:
    for name in ("GITHUB_TOKEN", "GH_TOKEN"):
        value = os.environ.get(name)
        if value:
            return value
    try:
        return subprocess.check_output(
            ["gh", "auth", "token"], text=True, stderr=subprocess.DEVNULL
        ).strip()
    except (OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"error: no GitHub token and `gh auth token` failed: {error}")


def search(token_value: str, query: str) -> tuple[int, list[dict]]:
    url = f"{API}?q={urllib.parse.quote_plus(query)}&per_page=100"
    request = urllib.request.Request(
        url,
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token_value}",
            "User-Agent": "riptide-dashboard",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    try:
        with urllib.request.urlopen(request, timeout=30) as response:
            payload = json.load(response)
    except urllib.error.HTTPError as error:
        body = error.read().decode("utf-8", "replace")
        raise SystemExit(f"error: GitHub API {error.code}: {body}")
    except urllib.error.URLError as error:
        raise SystemExit(f"error: GitHub API unavailable: {error.reason}")
    items = payload.get("items")
    if not isinstance(items, list):
        raise SystemExit("error: GitHub API response has no items")
    return int(payload.get("total_count", len(items))), items


def title(item: dict) -> str:
    return str(item.get("title", "")).replace("[", "\\[").replace("]", "\\]")


def render(repo: str, token_value: str, days: int, limit: int) -> str:
    today = dt.datetime.now(dt.timezone.utc).date()
    start = today - dt.timedelta(days=days)
    merged_total, merged = search(
        token_value,
        f"repo:{repo} is:pr is:merged merged:>={start.isoformat()}",
    )
    closed_total, closed = search(
        token_value,
        f"repo:{repo} is:issue is:closed closed:>={start.isoformat()}",
    )
    merged.sort(key=lambda item: (item.get("closed_at", ""), item.get("number", 0)), reverse=True)
    closed.sort(key=lambda item: (item.get("closed_at", ""), item.get("number", 0)), reverse=True)

    lines = [
        f"### Last {days} days ({start.isoformat()}..{today.isoformat()})",
        "",
        f"**Merged PRs: {merged_total}** · **Closed issues: {closed_total}**",
        "",
    ]
    for label, total, items in (
        ("Merged PRs", merged_total, merged),
        ("Closed issues", closed_total, closed),
    ):
        lines.append(f"**{label}**")
        shown = items[:limit]
        for item in shown:
            lines.append(f"- [#{item['number']} {title(item)}]({item['html_url']})")
        remaining = max(total - len(shown), 0)
        if remaining:
            lines.append(f"- _... and {remaining} more._")
        if total == 0:
            lines.append("- _None._")
        lines.append("")
    return "\n".join(lines).rstrip()


def positive(value: str) -> int:
    number = int(value)
    if number <= 0:
        raise argparse.ArgumentTypeError(f"{value!r} must be a positive integer")
    return number


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default="Nixitov/Riptide-Native")
    parser.add_argument("--readme", default="README.md")
    parser.add_argument("--days", type=positive, default=7)
    parser.add_argument("--limit", type=positive, default=10)
    args = parser.parse_args()

    block = render(args.repo, token(), args.days, args.limit)
    path = Path(args.readme)
    text = path.read_text(encoding="utf-8")
    pattern = re.compile(re.escape(START) + r".*?" + re.escape(END), re.S)
    if not pattern.search(text):
        print(f"error: {args.readme} has no dashboard markers", file=sys.stderr)
        return 2
    updated = pattern.sub(lambda _: f"{START}\n{block}\n{END}", text, count=1)
    if updated != text:
        path.write_text(updated, encoding="utf-8")
    print(f"updated {args.readme}: {args.days} days, {len(block)} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
