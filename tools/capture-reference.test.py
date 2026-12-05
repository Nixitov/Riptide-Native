"""Self-tests for tools/capture-reference.py. Run with python3 tools/capture-reference.test.py."""

import hashlib
import importlib.util
import json
import os
import struct
import subprocess
import sys
import tempfile
import unittest
import zlib
from decimal import Decimal


_TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
_MODULE_PATH = os.path.join(_TOOLS_DIR, "capture-reference.py")
_spec = importlib.util.spec_from_file_location("capture_reference", _MODULE_PATH)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)


def _png(rgb=(0, 0, 0), compression=6, *, width=1, height=1):
    def chunk(kind, payload):
        body = kind + payload
        return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    scanline = b"\x00" + bytes(rgb) * width
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(scanline * height, compression)) + chunk(b"IEND", b"")


def _entry(**overrides):
    entry = {
        "route": "menu",
        "frame": "idle",
        "resolution": "1440p",
        "reference": "ref/menu-idle-1440p.png",
        "actual": "run/menu-idle-1440p.png",
        "compare": "run/menu-idle-1440p.compare.json",
        "capture": "translator --route menu --frame idle --wait 10",
        "mode": "exact",
    }
    entry.update(overrides)
    return entry


def _compare(root, exact=True, psnr=None, width=1, height=1, report_id=None, *, differing_pixels=None):
    payload = {
        "width": width,
        "height": height,
        "exact": exact,
        "psnr_db": psnr,
        "differing_pixels": (0 if exact else 1) if differing_pixels is None else differing_pixels,
        "bbox": None if exact else [0, 0, width, height],
        "threshold_db": None if exact else 35.0,
        "pass": exact or psnr is not None and psnr >= 35.0,
    }
    if report_id is not None:
        payload["id"] = report_id
    path = os.path.join(root, "run/menu-idle-1440p.compare.json")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(payload, handle)
    return path


def _images(root, reference=None, actual=None):
    reference = _png() if reference is None else reference
    actual = _png() if actual is None else actual
    for rel, payload in (("ref/menu-idle-1440p.png", reference), ("run/menu-idle-1440p.png", actual)):
        path = os.path.join(root, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as handle:
            handle.write(payload)


class ManifestTest(unittest.TestCase):
    def test_cli_psnr_accepts_exact_pixels_with_different_png_bytes(self):
        with tempfile.TemporaryDirectory() as root:
            reference = _png(compression=1)
            actual = _png(compression=9)
            self.assertNotEqual(reference, actual)
            _images(root, reference=reference, actual=actual)
            _compare(root, exact=True, psnr=None, report_id="menu-idle-1440p")
            list_path = os.path.join(root, "captures.toml")
            with open(list_path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/menu-idle-1440p.png"\nactual = "run/menu-idle-1440p.png"\ncompare = "run/menu-idle-1440p.compare.json"\ncapture = "x"\nmode = "psnr"\nthreshold_db = 35.0\n')
            out = os.path.join(root, "reference.json")
            result = subprocess.run(
                [sys.executable, _MODULE_PATH, "--captures", root, "--list", list_path, "--out", out],
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            with open(out, encoding="utf-8") as handle:
                record = json.load(handle)["captures"][0]
            self.assertTrue(record["pass"])
            self.assertIsNone(record["compare"]["psnr_db"])
            self.assertEqual(record["reason"], "exact pixels (PSNR is infinite; reported as null)")

    def test_psnr_null_is_missing_for_non_exact_comparison(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=None, report_id="menu-idle-1440p")
            manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
        self.assertEqual(errors, [])
        self.assertFalse(manifest["captures"][0]["pass"])
        self.assertEqual(manifest["captures"][0]["reason"], "PSNR missing")

    def test_exact_mode_still_rejects_different_png_encodings(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, reference=_png(compression=1), actual=_png(compression=9))
            _compare(root, exact=True, psnr=None)
            manifest, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(errors, [])
        self.assertFalse(manifest["captures"][0]["pass"])
        self.assertEqual(manifest["captures"][0]["reason"], "hash mismatch")

    def test_exact_hash_manifest_has_hashes_and_sizes(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            manifest, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(errors, [])
        self.assertTrue(manifest["captures"][0]["pass"])
        self.assertEqual(manifest["summary"], {"captures": 1, "passed": 1, "failed": 0, "errors": 0})
        self.assertEqual(manifest["captures"][0]["reference"]["sha256"], hashlib.sha256(_png()).hexdigest())
        self.assertEqual(manifest["captures"][0]["reference"]["bytes"], len(_png()))
        self.assertNotIn("base64", json.dumps(manifest))

    def test_exact_hash_mismatch_fails(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=99.0)
            manifest, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(errors, [])
        self.assertFalse(manifest["captures"][0]["pass"])
        self.assertEqual(manifest["captures"][0]["reason"], "hash mismatch")

    def test_psnr_rule_passes_and_fails_at_the_route_threshold(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=40.0)
            passed, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=40.0)])
            failed, errors2 = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=45.0)])
        self.assertEqual(errors, [])
        self.assertEqual(errors2, [])
        self.assertTrue(passed["captures"][0]["pass"])
        self.assertEqual(passed["captures"][0]["reason"], "PSNR 40.00 dB >= 40.00 dB")
        self.assertFalse(failed["captures"][0]["pass"])
        self.assertEqual(failed["captures"][0]["reason"], "PSNR 40.00 dB < 45.00 dB")

    def test_psnr_failure_reason_shows_the_order_of_close_values(self):
        for score, threshold in (
            (40.0, 40.00000000000001),
            (1_000_000_000_000_000_127, 1_000_000_000_000_000_128.0),
        ):
            with self.subTest(score=score, threshold=threshold), tempfile.TemporaryDirectory() as root:
                _images(root, actual=_png((255, 0, 0)))
                _compare(root, exact=False, psnr=score)
                manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=threshold)])
                self.assertEqual(errors, [])
                record = manifest["captures"][0]
                self.assertFalse(record["pass"])
                self.assertEqual(record["compare"]["psnr_db"], score)
                self.assertEqual(record["rule"]["threshold_db"], threshold)
                label, actual, unit1, relation, limit, unit2 = record["reason"].split()
                self.assertEqual((label, unit1, relation, unit2), ("PSNR", "dB", "<", "dB"))
                self.assertLess(Decimal(actual), Decimal(limit), record["reason"])

    def test_psnr_matching_id_passes(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=40.0, report_id="menu-idle-1440p")
            manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
        self.assertEqual(errors, [])
        self.assertTrue(manifest["captures"][0]["pass"])

    def test_psnr_mismatched_id_fails_with_both_ids(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=40.0, report_id="other-id")
            manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
        self.assertEqual(manifest["captures"], [])
        self.assertIn("expected 'menu-idle-1440p', actual 'other-id'", errors[0])

    def test_psnr_untagged_id_keeps_existing_behavior(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root, actual=_png((255, 0, 0)))
            _compare(root, exact=False, psnr=40.0)
            manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
        self.assertEqual(errors, [])
        self.assertTrue(manifest["captures"][0]["pass"])

    def test_missing_pair_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            os.unlink(os.path.join(root, "run/menu-idle-1440p.png"))
            manifest, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(manifest["captures"], [])
        self.assertEqual(manifest["summary"]["errors"], 1)
        self.assertIn("actual is missing", errors[0])

    def test_absolute_or_parent_path_is_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            _, errors = _mod.build_manifest(root, [_entry(actual="../outside.png")])
        self.assertEqual(len(errors), 1)
        self.assertIn("escapes the root", errors[0])

    def test_non_finite_psnr_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root, exact=False, psnr=float("nan"))
            _, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
        self.assertEqual(len(errors), 1)
        self.assertIn("psnr_db must be a finite number", errors[0])

    def test_manifest_is_strict_json(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            manifest, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(errors, [])
        json.dumps(manifest, allow_nan=False)

    def test_malformed_compare_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            path = os.path.join(root, "run/menu-idle-1440p.compare.json")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write('{"exact": "yes"}')
            _, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(len(errors), 1)
        self.assertIn("width must be a positive integer", errors[0])

    def test_differing_pixels_respect_image_area(self):
        width, height = 2, 3
        reference = _png(width=width, height=height)
        for count in (0, 6, 7):
            with self.subTest(count=count), tempfile.TemporaryDirectory() as root:
                exact = count == 0
                actual = (
                    _png(compression=9, width=width, height=height) if exact
                    else _png((4, 0, 0), width=width, height=height)
                )
                psnr = None if exact else 40.0
                _images(root, reference=reference, actual=actual)
                path = _compare(root, exact=exact, psnr=psnr, width=width, height=height, differing_pixels=count)
                manifest, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
                if count == 7:
                    self.assertEqual(errors, [
                        f"capture[0] (menu/idle): {path}: differing_pixels (7) exceeds image area (6)"
                    ])
                    self.assertEqual(manifest["captures"], [])
                else:
                    self.assertEqual(errors, [])
                    record = manifest["captures"][0]
                    self.assertEqual(record["compare"]["differing_pixels"], count)
                    self.assertTrue(record["pass"])


class ListTest(unittest.TestCase):
    def test_cli_refuses_output_over_any_input_without_changing_it(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            list_path = os.path.join(root, "captures.toml")
            with open(list_path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/menu-idle-1440p.png"\nactual = "run/menu-idle-1440p.png"\ncompare = "run/menu-idle-1440p.compare.json"\ncapture = "x"\n')
            input_paths = [
                list_path,
                os.path.join(root, "ref/menu-idle-1440p.png"),
                os.path.join(root, "run/menu-idle-1440p.png"),
                os.path.join(root, "run/menu-idle-1440p.compare.json"),
            ]
            def contents(paths):
                payloads = []
                for path in paths:
                    with open(path, "rb") as handle:
                        payloads.append(handle.read())
                return payloads

            originals = contents(input_paths)
            aliases = [os.path.join(root, "list-alias.toml"), *(
                os.path.join(root, f"alias-{index}") for index in range(3)
            )]
            for source, alias in zip(input_paths, aliases):
                os.link(source, alias)
            path_aliases = [os.path.join(root, ".", "captures.toml")]
            symlinks = [os.path.join(root, f"symlink-{index}") for index in range(4)]
            for source, alias in zip(input_paths, symlinks):
                try:
                    os.symlink(source, alias)
                except (NotImplementedError, OSError):
                    symlinks = []
                    break
            names = [list_path, "ref/menu-idle-1440p.png", "run/menu-idle-1440p.png",
                     "run/menu-idle-1440p.compare.json"]
            for output, named_input in zip([*input_paths, *path_aliases, *aliases, *symlinks],
                                           [*names, names[0], *names, *names]):
                result = subprocess.run(
                    [sys.executable, _MODULE_PATH, "--captures", root, "--list", list_path, "--out", output],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertNotEqual(result.returncode, 0, output)
                self.assertIn(named_input, result.stderr)
                self.assertEqual(contents(input_paths), originals)

    def test_cli_allows_distinct_output(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root)
            list_path = os.path.join(root, "captures.toml")
            with open(list_path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/menu-idle-1440p.png"\nactual = "run/menu-idle-1440p.png"\ncompare = "run/menu-idle-1440p.compare.json"\ncapture = "x"\n')
            out = os.path.join(root, "manifest.json")
            result = subprocess.run(
                [sys.executable, _MODULE_PATH, "--captures", root, "--list", list_path, "--out", out],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            with open(out, encoding="utf-8") as handle:
                self.assertEqual(json.load(handle)["summary"]["passed"], 1)

    def test_cli_writes_nothing_for_non_finite_threshold(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            _compare(root, exact=False, psnr=40.0)
            list_path = os.path.join(root, "captures.toml")
            out = os.path.join(root, "reference.json")
            with open(list_path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/menu-idle-1440p.png"\nactual = "run/menu-idle-1440p.png"\ncompare = "run/menu-idle-1440p.compare.json"\ncapture = "x"\nmode = "psnr"\nthreshold_db = inf\n')
            result = subprocess.run(
                [sys.executable, _MODULE_PATH, "--captures", root, "--list", list_path, "--out", out],
                capture_output=True,
                text=True,
                check=False,
            )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("threshold_db must be finite", result.stderr)
        self.assertFalse(os.path.exists(out))

    def test_load_list_rejects_non_finite_threshold(self):
        with tempfile.TemporaryDirectory() as root:
            path = os.path.join(root, "captures.toml")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/a.png"\nactual = "run/a.png"\ncompare = "run/a.compare.json"\ncapture = "x"\nmode = "psnr"\nthreshold_db = nan\n')
            with self.assertRaises(ValueError) as caught:
                _mod.load_list(path)
        self.assertIn("threshold_db must be finite", str(caught.exception))

    def test_load_list_requires_capture_command(self):
        with tempfile.TemporaryDirectory() as root:
            path = os.path.join(root, "captures.toml")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write('[[capture]]\nroute = "menu"\nframe = "idle"\nresolution = "1440p"\nreference = "ref/a.png"\nactual = "run/a.png"\ncompare = "run/a.compare.json"\n')
            with self.assertRaises(ValueError) as caught:
                _mod.load_list(path)
        self.assertIn("capture.capture", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
