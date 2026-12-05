"""Offline self-tests for tools/dashboard.py. Run with python3 tools/dashboard.test.py."""

from contextlib import redirect_stderr
import io
import json
from pathlib import Path
import runpy
import sys
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

import dashboard

REPO = "test/project"
TOKEN = "synthetic-token"


def item(number, title, closed_at, kind):
    return {
        "number": number,
        "title": title,
        "closed_at": closed_at,
        "html_url": f"https://example.invalid/{kind}/{number}",
    }


SEARCH_RESULTS = {
    "is:pr": {
        "total_count": 6,
        "items": [
            item(39, "Oldest", "2026-01-01T12:00:00Z", "pull"),
            item(12, "Same time", "2026-01-02T12:00:00Z", "pull"),
            item(18, "Use [safe] defaults", "2026-01-02T12:00:00Z", "pull"),
        ],
    },
    "is:issue": {
        "total_count": 2,
        "items": [
            item(44, "Earlier issue", "2026-01-01T12:00:00Z", "issues"),
            item(3, "Latest issue", "2026-01-03T12:00:00Z", "issues"),
        ],
    },
}


def fake_urlopen(request, **_kwargs):
    query = parse_qs(urlsplit(request.full_url).query)["q"][0].split()
    for qualifier in query:
        if qualifier in SEARCH_RESULTS:
            return io.BytesIO(json.dumps(SEARCH_RESULTS[qualifier]).encode("utf-8"))
    raise AssertionError(f"Unexpected dashboard search: {query}")


class DashboardTest(unittest.TestCase):
    def setUp(self):
        urlopen = patch("urllib.request.urlopen", side_effect=fake_urlopen)
        urlopen.start()
        self.addCleanup(urlopen.stop)

    def test_render_shows_totals_and_newest_items_with_escaped_titles(self):
        output = dashboard.render(REPO, TOKEN, days=7, limit=2)
        _, _, body = output.partition("\n\n")
        self.assertEqual(
            body.splitlines(),
            [
                "**Merged PRs: 6** · **Closed issues: 2**",
                "",
                "**Merged PRs**",
                r"- [#18 Use \[safe\] defaults](https://example.invalid/pull/18)",
                "- [#12 Same time](https://example.invalid/pull/12)",
                "- _... and 4 more._",
                "",
                "**Closed issues**",
                "- [#3 Latest issue](https://example.invalid/issues/3)",
                "- [#44 Earlier issue](https://example.invalid/issues/44)",
            ],
        )

    def test_render_reports_overflow_beyond_the_first_page(self):
        page = [
            item(number, f"Pull {number}", "2026-01-01T12:00:00Z", "pull")
            for number in range(1, 101)
        ]
        with patch.object(dashboard, "search", side_effect=[(150, page), (0, [])]):
            output = dashboard.render(REPO, TOKEN, days=7, limit=200)

        self.assertEqual(output.count("- [#"), 100)
        self.assertIn("- _... and 50 more._", output)

    def test_cli_rejects_non_positive_days_and_limit(self):
        with tempfile.TemporaryDirectory() as temp:
            readme = Path(temp) / "README.md"
            readme.write_text(
                f"{dashboard.START}\nold\n{dashboard.END}\n", encoding="utf-8"
            )
            original = readme.read_bytes()
            for flag, value in (
                ("--days", "0"),
                ("--days", "-1"),
                ("--limit", "0"),
                ("--limit", "-1"),
            ):
                with self.subTest(flag=flag, value=value):
                    args = [
                        dashboard.__file__,
                        "--repo",
                        REPO,
                        "--readme",
                        str(readme),
                        flag,
                        value,
                    ]
                    stderr = io.StringIO()

                    with (
                        patch.dict("os.environ", {"GITHUB_TOKEN": TOKEN}, clear=True),
                        patch.object(sys, "argv", args),
                        redirect_stderr(stderr),
                        self.assertRaises(SystemExit) as caught,
                    ):
                        runpy.run_path(dashboard.__file__, run_name="__main__")

                    self.assertEqual(caught.exception.code, 2)
                    self.assertIn(flag, stderr.getvalue())
                    self.assertIn("positive", stderr.getvalue())
                    self.assertEqual(readme.read_bytes(), original)

    def test_cli_leaves_markerless_readme_byte_identical(self):
        with tempfile.TemporaryDirectory() as temp:
            readme = Path(temp) / "README.md"
            original = b"# Test dashboard\r\n\r\nNo markers.\r\n"
            readme.write_bytes(original)
            args = [dashboard.__file__, "--repo", REPO, "--readme", str(readme)]
            stderr = io.StringIO()

            with (
                patch.dict("os.environ", {"GITHUB_TOKEN": TOKEN}, clear=True),
                patch.object(sys, "argv", args),
                redirect_stderr(stderr),
                self.assertRaises(SystemExit) as caught,
            ):
                runpy.run_path(dashboard.__file__, run_name="__main__")

            self.assertEqual(caught.exception.code, 2)
            self.assertIn("has no dashboard markers", stderr.getvalue())
            self.assertEqual(readme.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
