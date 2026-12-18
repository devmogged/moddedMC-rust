"""Exercise the served-pie checks without a downloaded mod, client or game assets."""

import hashlib
from io import BytesIO
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from stage_release_assets import PIES, PREFIX, SUFFIXES, TEXTURES, preflight, verify


class PieAssetsTest(unittest.TestCase):
    def setUp(self):
        self.files = {name: face.encode() for face, name in TEXTURES.items()}
        self.models = {
            PREFIX + f"models/block/{pie}{suffix}.json":
                {face: f"farmersdelight:block/pie_{face}" for face in TEXTURES}
            for pie in PIES for suffix in SUFFIXES
        }

    def pack(self, files):
        data = BytesIO()
        with ZipFile(data, "w") as archive:
            for name, content in files.items():
                archive.writestr(name, content)
            for name, textures in self.models.items():
                archive.writestr(name, json.dumps({"textures": textures}))
        return data

    def test_preflight_checks_digest_then_all_declared_members(self):
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            jar.write_bytes(self.pack(self.files).getvalue())
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()
            preflight(jar, digest, TEXTURES.values())
            jar.write_bytes(self.pack({"unrelated.png": b"not a replacement"}).getvalue())
            with self.assertRaisesRegex(ValueError, "^release input does not match"):
                preflight(jar, digest, TEXTURES.values())
            with self.assertRaisesRegex(ValueError, "missing: .*pie_bottom.png, .*pie_side.png"):
                preflight(jar, hashlib.sha256(jar.read_bytes()).hexdigest(), TEXTURES.values())

    def test_preflight_rejects_empty_and_duplicate_members(self):
        from warnings import catch_warnings, simplefilter
        with TemporaryDirectory() as directory:
            jar = Path(directory) / "synthetic.jar"
            with catch_warnings(), ZipFile(jar, "w") as archive:
                simplefilter("ignore", UserWarning)
                archive.writestr(TEXTURES["bottom"], b"")
                archive.writestr(TEXTURES["side"], b"first")
                archive.writestr(TEXTURES["side"], b"second")
            digest = hashlib.sha256(jar.read_bytes()).hexdigest()
            with self.assertRaisesRegex(ValueError, "duplicate: .*pie_side.png; empty or oversized: .*pie_bottom.png"):
                preflight(jar, digest, TEXTURES.values())

    def test_requires_all_pie_and_slice_references(self):
        self.assertEqual(len(self.models), 16)
        verify(self.pack(self.files), self.files)
        self.models[PREFIX + "models/block/chocolate_pie_slice3.json"]["side"] = "moddedmc:block/placeholder"
        with self.assertRaisesRegex(ValueError, "substituted side"):
            verify(self.pack(self.files), self.files)

    def test_rejects_missing_and_replaced_art(self):
        with self.assertRaisesRegex(ValueError, "missing"):
            verify(self.pack({}), self.files)
        with self.assertRaisesRegex(ValueError, "wrong texture bytes"):
            verify(self.pack({**self.files, TEXTURES["bottom"]: b"changed"}), self.files)


if __name__ == "__main__":
    unittest.main()
