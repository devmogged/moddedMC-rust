"""Check the optional sleeping-bag preview conversion without proprietary fixtures."""

from hashlib import sha256
import importlib.util
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile


SPEC = importlib.util.spec_from_file_location(
    "backpack_assets", Path(__file__).with_name("stage-sophisticated-backpacks-assets.py")
)
assets = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(assets)


class SleepingPreviewAssets(unittest.TestCase):
    def write_jar(self, root, tint="sophisticatedbackpacks:sleeping_bag"):
        jar = root / "authorized.jar"
        model = {"model": {"type": "minecraft:model", "model": assets.PREVIEW_MODEL,
                           "tints": [{"type": tint}]}}
        with ZipFile(jar, "w") as release:
            release.writestr(assets.PREFIX + "items/sleeping_bag_preview.json", json.dumps(model))
            release.writestr(assets.PREFIX + "models/item/sleeping_bag_preview.json", b"model")
            release.writestr(assets.PREVIEW_TEXTURE, b"texture")
            release.writestr(assets.PREFIX + "items/not_part_of_preview.json", b"unrelated")
        return jar

    def test_private_preview_uses_vanilla_tint_and_only_its_own_dependencies(self):
        with TemporaryDirectory() as directory:
            jar = self.write_jar(Path(directory))
            with patch.object(assets, "PREVIEW_SHA256", sha256(jar.read_bytes()).hexdigest()):
                result = assets.stage_preview(jar)
        geometry = assets.PREFIX + "models/item/sleeping_bag_preview.json"
        descriptor = assets.PREFIX + "moddedmc/item_definitions/sleeping_bag_preview.json"
        self.assertEqual(result.keys(), {geometry, descriptor, assets.PREVIEW_TEXTURE})
        self.assertEqual(result[geometry], b"model")
        self.assertEqual(result[assets.PREVIEW_TEXTURE], b"texture")
        self.assertEqual(json.loads(result[descriptor])["model"]["tints"], [
            {"type": "minecraft:custom_model_data", "index": 0, "default": -9468520},
        ])

    def test_wrong_jar_and_unrecognized_tint_fail_closed(self):
        with TemporaryDirectory() as directory:
            jar = self.write_jar(Path(directory), tint="minecraft:constant")
            with self.assertRaisesRegex(ValueError, "Expected Sophisticated Backpacks"):
                assets.stage_preview(jar)
            with patch.object(assets, "PREVIEW_SHA256", sha256(jar.read_bytes()).hexdigest()):
                with self.assertRaisesRegex(ValueError, "Unexpected sleeping bag preview model"):
                    assets.stage_preview(jar)


if __name__ == "__main__":
    unittest.main()
