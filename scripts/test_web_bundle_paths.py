from __future__ import annotations

import importlib.util
import pathlib
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location(
    "rustudio_web_bundle",
    ROOT / "scripts" / "build-web-bundle.py",
)
assert SPEC is not None and SPEC.loader is not None
BUNDLE = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = BUNDLE
SPEC.loader.exec_module(BUNDLE)


class SafeExtractPathTests(unittest.TestCase):
    def test_file_then_nested_directory_collision_is_skipped(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "content"
            root.mkdir()
            BUNDLE._safe_extract_file(root, "avatar/abilities", b"file-entry")
            BUNDLE._safe_extract_file(root, "avatar/abilities/Jump.png", b"nested-entry")

            self.assertEqual((root / "avatar/abilities").read_bytes(), b"file-entry")
            self.assertFalse((root / "avatar/abilities/Jump.png").exists())

    def test_directory_then_file_collision_is_skipped(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "content"
            root.mkdir()
            BUNDLE._safe_extract_file(root, "avatar/abilities/Jump.png", b"nested-entry")
            BUNDLE._safe_extract_file(root, "avatar/abilities", b"file-entry")

            self.assertEqual((root / "avatar/abilities/Jump.png").read_bytes(), b"nested-entry")
            self.assertTrue((root / "avatar/abilities").is_dir())

    def test_parent_file_collision_does_not_abort_other_assets(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "content"
            root.mkdir()
            BUNDLE._safe_extract_file(root, "avatar/abilities", b"file-entry")
            BUNDLE._safe_extract_file(root, "avatar/face.png", b"face")
            self.assertEqual((root / "avatar/face.png").read_bytes(), b"face")

    def test_parent_traversal_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = pathlib.Path(temp) / "content"
            root.mkdir()
            BUNDLE._safe_extract_file(root, "../escape.txt", b"no")
            self.assertFalse((pathlib.Path(temp) / "escape.txt").exists())


if __name__ == "__main__":
    unittest.main()
