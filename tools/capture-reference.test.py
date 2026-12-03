"""Self-tests for tools/capture-reference.py. Run with python3 tools/capture-reference.test.py."""

import hashlib
import importlib.util
import json
import os
import struct
import tempfile
import unittest
import zlib


_TOOLS_DIR = os.path.dirname(os.path.abspath(__file__))
_MODULE_PATH = os.path.join(_TOOLS_DIR, "capture-reference.py")
_spec = importlib.util.spec_from_file_location("capture_reference", _MODULE_PATH)
_mod = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_mod)


def _png(rgb=(0, 0, 0)):
    def chunk(kind, payload):
        body = kind + payload
        return struct.pack(">I", len(payload)) + body + struct.pack(">I", zlib.crc32(body) & 0xFFFFFFFF)
    header = struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0)
    scanline = b"\x00" + bytes(rgb)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(scanline)) + chunk(b"IEND", b"")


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


def _compare(root, exact=True, psnr=None, width=1, height=1):
    payload = {
        "width": width,
        "height": height,
        "exact": exact,
        "psnr_db": psnr,
        "differing_pixels": 0 if exact else 1,
        "bbox": None if exact else [0, 0, 1, 1],
        "threshold_db": None if exact else 35.0,
        "pass": exact or psnr is not None and psnr >= 35.0,
    }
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
            passed, errors = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=35.0)])
            failed, errors2 = _mod.build_manifest(root, [_entry(mode="psnr", threshold_db=45.0)])
        self.assertEqual(errors, [])
        self.assertEqual(errors2, [])
        self.assertTrue(passed["captures"][0]["pass"])
        self.assertFalse(failed["captures"][0]["pass"])
        self.assertIn("40.00 dB < 45.00 dB", failed["captures"][0]["reason"])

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

    def test_malformed_compare_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            _images(root)
            path = os.path.join(root, "run/menu-idle-1440p.compare.json")
            with open(path, "w", encoding="utf-8") as handle:
                handle.write('{"exact": "yes"}')
            _, errors = _mod.build_manifest(root, [_entry()])
        self.assertEqual(len(errors), 1)
        self.assertIn("width must be a positive integer", errors[0])


class ListTest(unittest.TestCase):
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
