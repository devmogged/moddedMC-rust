"""Exercise the served-pie checks without a downloaded mod, client or game assets."""

from io import BytesIO
import json
from pathlib import Path
import sys
import unittest
from zipfile import ZipFile

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from stage_release_assets import PIES, PREFIX, SUFFIXES, TEXTURES, verify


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
