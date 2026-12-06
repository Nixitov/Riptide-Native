"""Self-tests for tools/missing-cs.py. Run with python3 tools/missing-cs.test.py."""

import contextlib
import importlib.util
import io
import os
import tempfile
import unittest
from pathlib import Path

_TOOLS = os.path.dirname(os.path.abspath(__file__))
_spec = importlib.util.spec_from_file_location("missing_cs", os.path.join(_TOOLS, "missing-cs.py"))
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)

KEY_A = "a" * 64
KEY_B = "b" * 64

LOG = f"""\
D3D12-PSO compute call #0 root=0x1 cs=0x2 bytes=10 magic=[44, 58, 42, 43] blake3=aaaa1111 node_mask=0 flags=0x0
D3D12-PSO compute call #1 root=0x1 cs=0x3 bytes=20 magic=[44, 58, 42, 43] blake3=bbbb2222 node_mask=1 flags=0x0
SHADER-PREPARE native console shader: native container {KEY_A} is not in the translation pack: pipeline {KEY_A} (Cs) is not in the pack root=0x1 cs=0x2 bytes=10 magic=[44, 58, 42, 43] blake3=aaaa1111 -> E_FAIL
SHADER-PREPARE native console shader: native container {KEY_A} is not in the translation pack: pipeline {KEY_A} (Cs) is not in the pack root=0x1 cs=0x2 bytes=10 magic=[44, 58, 42, 43] blake3=aaaa1111 -> E_FAIL
SHADER-PREPARE native console shader: native container {KEY_B} is not in the translation pack: pipeline {KEY_B} (Cs) is not in the pack root=0x1 cs=0x3 bytes=20 magic=[44, 58, 42, 43] blake3=bbbb2222 -> E_FAIL
"""


class ManifestTest(unittest.TestCase):
    def test_joins_missing_keys_with_compute_node_masks(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(LOG, encoding="utf-8")
            dump = root / "dump"
            dump.mkdir()
            (dump / "aaaa1111.bin").write_bytes(b"a")
            (dump / "bbbb2222.bin").write_bytes(b"b")
            rows, summary = _mod.build_manifest(log, dump)
            self.assertEqual(len(rows), 2)
            self.assertEqual(summary["missing_lines"], 3)
            self.assertEqual(summary["unique_keys"], 2)
            self.assertEqual(summary["dumps_present"], 2)
            self.assertEqual(summary["inferred_keys"], 0)
            by_key = {row["key"]: row for row in rows}
            self.assertEqual(by_key[KEY_A]["node_mask"], 0)
            self.assertEqual(by_key[KEY_A]["occurrences"], 2)
            self.assertEqual(by_key[KEY_B]["node_mask"], 1)
            self.assertTrue(by_key[KEY_B]["dump_present"])
            manifest = root / "pack.tsv"
            _mod.write_manifest(rows, manifest)
            lines = manifest.read_text(encoding="utf-8").splitlines()
            self.assertEqual(lines[0], "container\tnode_mask\tflags\tkey\tblake3\tbytes\tline")
            self.assertEqual(len(lines), 3)

    def test_graphics_manifest_joins_the_dump_key(self):
        log_text = (
            f"SHADER-GRAPHICS stage=Vs bytes=100 blake3=cccc3333 key={KEY_A}\n"
            f"D3D12-PSO graphics VS native console shader: native container {KEY_A} "
            f"is not in the translation pack: pipeline {KEY_A} (Vs) is not in the pack\n"
        )
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(log_text, encoding="utf-8")
            dump = root / "dump"
            dump.mkdir()
            (dump / "cccc3333.bin").write_bytes(b"vs")
            rows, summary = _mod.build_graphics_manifest(log, dump)
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]["stage"], "Vs")
            self.assertEqual(rows[0]["blake3"], "cccc3333")
            self.assertEqual(rows[0]["node_mask"], 0)
            self.assertTrue(rows[0]["dump_present"])
            self.assertEqual(summary["stages"], {"Vs": 1})

    def test_graphics_stage_is_case_insensitive(self):
        # The loader writes the mixed-case "Vs"; the regex must not require
        # "VS" or it silently reports zero graphics misses.
        log_text = (
            f"SHADER-GRAPHICS stage=Vs bytes=100 blake3=cccc3333 key={KEY_A}\n"
            f"D3D12-PSO graphics Vs native console shader: native container {KEY_A} "
            f"is not in the translation pack: pipeline {KEY_A} (Vs) is not in the pack\n"
        )
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(log_text, encoding="utf-8")
            dump = root / "dump"
            dump.mkdir()
            (dump / "cccc3333.bin").write_bytes(b"vs")
            rows, summary = _mod.build_graphics_manifest(log, dump)
            self.assertEqual(len(rows), 1)
            self.assertEqual(rows[0]["stage"], "Vs")
            self.assertEqual(summary["stages"], {"Vs": 1})

    def test_missing_compute_call_is_inferred(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(LOG.splitlines()[2] + "\n", encoding="utf-8")
            rows, summary = _mod.build_manifest(log, None)
            self.assertEqual(len(rows), 1)
            self.assertTrue(rows[0]["inferred"])
            self.assertEqual(rows[0]["node_mask"], 0)
            self.assertEqual(rows[0]["flags"], 0)
            self.assertEqual(summary["inferred_keys"], 1)


class MainTest(unittest.TestCase):
    def run_main(self, args):
        stdout = io.StringIO()
        stderr = io.StringIO()
        with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
            code = _mod.main(args)
        return code, stdout.getvalue(), stderr.getvalue()

    def write_log(self, root: Path) -> Path:
        log = root / "stderr.log"
        log.write_text(LOG, encoding="utf-8")
        return log

    def write_one_dump(self, root: Path, blake3: str) -> Path:
        dump = root / "dump"
        dump.mkdir()
        (dump / f"{blake3}.bin").write_bytes(b"x")
        return dump

    def test_manifest_requires_dump(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / "pack.tsv"
            code, _, stderr = self.run_main(
                ["--log", str(self.write_log(root)), "--manifest", str(manifest)]
            )
            self.assertEqual(code, 2)
            self.assertIn("manifest requires --dump", stderr)
            self.assertFalse(manifest.exists())

    def test_manifest_missing_dump_fails_closed_without_the_flag(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / "pack.tsv"
            dump = self.write_one_dump(root, "aaaa1111")
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(self.write_log(root)),
                    "--dump",
                    str(dump),
                    "--manifest",
                    str(manifest),
                ]
            )
            self.assertEqual(code, 2)
            self.assertIn("dumps_missing=1", stderr)
            self.assertFalse(manifest.exists())

    def test_require_dumps_names_the_missing_count(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / "pack.tsv"
            dump = self.write_one_dump(root, "aaaa1111")
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(self.write_log(root)),
                    "--dump",
                    str(dump),
                    "--manifest",
                    str(manifest),
                    "--require-dumps",
                ]
            )
            self.assertEqual(code, 2)
            self.assertIn("dumps_missing=1", stderr)
            self.assertFalse(manifest.exists())

    def test_require_dumps_fails_report_only_runs(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            report = root / "report.json"
            dump = self.write_one_dump(root, "aaaa1111")
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(self.write_log(root)),
                    "--dump",
                    str(dump),
                    "--json",
                    str(report),
                    "--require-dumps",
                ]
            )
            self.assertEqual(code, 2)
            self.assertIn("dumps_missing=1", stderr)
            self.assertFalse(report.exists())

    def test_graphics_miss_without_a_dump_fails_closed(self):
        log_text = (
            f"SHADER-GRAPHICS stage=Vs bytes=100 blake3=dddd4444 key={KEY_B}\n"
            f"D3D12-PSO graphics VS native console shader: native container {KEY_A} "
            f"is not in the translation pack: pipeline {KEY_A} (Vs) is not in the pack\n"
        )
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(log_text, encoding="utf-8")
            dump = root / "dump"
            dump.mkdir()
            (dump / "dddd4444.bin").write_bytes(b"vs")
            manifest = root / "pack.tsv"
            code, stdout, stderr = self.run_main(
                [
                    "--log",
                    str(log),
                    "--graphics",
                    "--dump",
                    str(dump),
                    "--manifest",
                    str(manifest),
                ]
            )
            self.assertEqual(code, 2)
            self.assertIn("dumps_missing=1", stderr)
            self.assertIn("unique=2", stdout)
            self.assertFalse(manifest.exists())

    def test_graphics_placeholder_keeps_the_historical_dump_selection(self):
        log_text = (
            f"SHADER-GRAPHICS stage=Vs bytes=100 blake3=dddd4444 key={KEY_B}\n"
            f"D3D12-PSO graphics VS native console shader: native container {KEY_A} "
            f"is not in the translation pack: pipeline {KEY_A} (Vs) is not in the pack\n"
        )
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            log = root / "stderr.log"
            log.write_text(log_text, encoding="utf-8")
            manifest = root / "pack.tsv"
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(log),
                    "--graphics",
                    "--manifest",
                    str(manifest),
                    "--placeholder-containers",
                ]
            )
            self.assertEqual(code, 0, stderr)
            text = manifest.read_text(encoding="utf-8")
            self.assertEqual(len(text.splitlines()), 2)
            self.assertIn(KEY_B, text)
            self.assertNotIn(KEY_A, text)

    def test_placeholder_containers_writes_the_historical_empty_manifest(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            manifest = root / "pack.tsv"
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(self.write_log(root)),
                    "--manifest",
                    str(manifest),
                    "--placeholder-containers",
                ]
            )
            self.assertEqual(code, 0, stderr)
            expected = (
                "container\tnode_mask\tflags\tkey\tblake3\tbytes\tline\n"
                f"\t0\t0x0\t{KEY_A}\taaaa1111\t10\t3\n"
                f"\t1\t0x0\t{KEY_B}\tbbbb2222\t20\t5\n"
            )
            self.assertEqual(manifest.read_text(encoding="utf-8"), expected)

    def test_successful_manifest_output_is_unchanged(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            dump = root / "dump"
            dump.mkdir()
            (dump / "aaaa1111.bin").write_bytes(b"a")
            (dump / "bbbb2222.bin").write_bytes(b"b")
            manifest = root / "pack.tsv"
            code, _, stderr = self.run_main(
                [
                    "--log",
                    str(self.write_log(root)),
                    "--dump",
                    str(dump),
                    "--manifest",
                    str(manifest),
                ]
            )
            self.assertEqual(code, 0, stderr)
            expected = (
                "container\tnode_mask\tflags\tkey\tblake3\tbytes\tline\n"
                f"{dump / 'aaaa1111.bin'}\t0\t0x0\t{KEY_A}\taaaa1111\t10\t3\n"
                f"{dump / 'bbbb2222.bin'}\t1\t0x0\t{KEY_B}\tbbbb2222\t20\t5\n"
            )
            self.assertEqual(manifest.read_text(encoding="utf-8"), expected)


if __name__ == "__main__":
    unittest.main()
