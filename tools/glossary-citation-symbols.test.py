#!/usr/bin/env python3
"""Self-test for tools/glossary-citation-symbols.py."""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SCOPE = "crates/riptide-loader/src/hle/d3d12_xs.rs"


def load_checker():
    spec = importlib.util.spec_from_file_location(
        "glossary_citation_symbols", HERE / "glossary-citation-symbols.py"
    )
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class GlossaryCitationSymbolsTest(unittest.TestCase):
    def setUp(self):
        self.checker = load_checker()
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        (self.root / "docs").mkdir()
        (self.root / "crates" / "riptide-loader" / "src" / "hle").mkdir(parents=True)
        self.source = self.root / SCOPE
        self.source.write_text(
            "fn moved() {}\nfn target() {}\nfn other() {}\nfn second() {}\n",
            encoding="utf-8",
        )
        self.glossary = self.root / "docs" / "glossary.md"
        self.glossary.write_text(f"**Source.** `{SCOPE}:2` (target).\n", encoding="utf-8")
        self.manifest = self.root / "manifest.json"
        self.write_manifest([self.row("fn target(")])

    def tearDown(self):
        self.temp.cleanup()

    def row(self, marker, parts="2", doc_line=1):
        return {
            "doc_line": doc_line,
            "path": SCOPE,
            "parts": parts,
            "symbol": "target",
            "marker": marker,
        }

    def write_manifest(self, rows):
        self.manifest.write_text(json.dumps(rows), encoding="utf-8")

    def test_matching_citation_passes(self):
        self.assertEqual(self.checker.check(self.root, self.manifest), [])

    def test_moved_symbol_fails(self):
        self.source.write_text("fn target() {}\nfn moved() {}\n", encoding="utf-8")
        problems = self.checker.check(self.root, self.manifest)
        self.assertEqual(len(problems), 1)
        self.assertIn("does not contain", problems[0])

    def test_unmapped_citation_fails(self):
        self.write_manifest([])
        problems = self.checker.check(self.root, self.manifest)
        self.assertEqual(len(problems), 1)
        self.assertIn("not in the symbol manifest", problems[0])

    def test_stale_manifest_row_fails(self):
        extra = self.row("fn moved(", doc_line=2)
        self.write_manifest([self.row("fn target("), extra])
        problems = self.checker.check(self.root, self.manifest)
        self.assertEqual(len(problems), 1)
        self.assertIn("stale manifest row", problems[0])

    def test_multi_range_markers_check_each_range(self):
        self.glossary.write_text(
            f"**Source.** `{SCOPE}:2,4` (target and second).\n", encoding="utf-8"
        )
        self.write_manifest(
            [
                {
                    "doc_line": 1,
                    "path": SCOPE,
                    "parts": "2,4",
                    "symbol": "target and second",
                    "markers": ["fn target(", "fn second("],
                }
            ]
        )
        self.assertEqual(self.checker.check(self.root, self.manifest), [])
        self.source.write_text(
            "fn moved() {}\nfn target() {}\nfn other() {}\nfn changed() {}\n",
            encoding="utf-8",
        )
        problems = self.checker.check(self.root, self.manifest)
        self.assertEqual(len(problems), 1)
        self.assertIn(":4 does not contain", problems[0])

    def test_bare_continuation_keeps_the_explicit_path(self):
        self.glossary.write_text(
            f"**Source.** `{SCOPE}:2`, `:4` (target and second).\n", encoding="utf-8"
        )
        self.write_manifest(
            [
                self.row("fn target(", parts="2"),
                self.row("fn second(", parts="4"),
            ]
        )
        self.assertEqual(self.checker.check(self.root, self.manifest), [])


if __name__ == "__main__":
    unittest.main()
