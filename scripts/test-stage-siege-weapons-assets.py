"""Synthetic resource fixtures for the local release importer."""
import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "stage", Path(__file__).with_name("stage-siege-weapons-assets.py"))
stage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage)


class StageTests(unittest.TestCase):
    def fixture(self, jar, missing=None, malformed=False):
        events = {event: {"sounds": [{"name": "siegeweapons:" + stage.AUDIO + name}
                                     for name in names],
                          "subtitle": "subtitles.siegeweapons." + event}
                  for event, names in stage.EVENTS.items()}
        if malformed:
            events["catapult_shot"]["sounds"][0]["name"] = "siegeweapons:../escape"
        with ZipFile(jar, "w") as source:
            source.writestr(stage.PREFIX + "sounds.json", json.dumps(events))
            for variants in stage.EVENTS.values():
                for name in variants:
                    if name != missing:
                        source.writestr(stage.PREFIX + "sounds/" + stage.AUDIO + name + ".ogg",
                                        b"OggSsynthetic")
            source.writestr(stage.PREFIX + "lang/en_us.json", json.dumps({
                "subtitles.siegeweapons.catapult_shot": "Shot", "unrelated": "omit"}))
            source.writestr(stage.PREFIX + "sounds/purchase_license.txt", b"private")
            source.writestr(stage.PREFIX + "models/block/siege_table_block.json",
                            b'{"parent":"minecraft:block/cube"}')
            source.writestr(stage.PREFIX + "textures/entity/catapult.png",
                            bytes.fromhex("89504e470d0a1a0a") + b"synthetic")
            source.writestr("unrelated.class", b"omit")
        return hashlib.sha512(jar.read_bytes()).hexdigest()

    def test_pinned_registry_variants_fallback_and_privacy(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar, output = root / "source.jar", root / "pack.zip"
            digest = self.fixture(jar)
            stage.stage(jar, output, digest)
            with ZipFile(output) as pack:
                events = json.loads(pack.read(stage.PREFIX + "sounds.json"))
                self.assertEqual(len(events), 24)
                self.assertEqual(len(events["catapult_loaded"]["sounds"]), 4)
                self.assertEqual(events["trebuchet_shot"]["sounds"][0]["type"], "event")
                self.assertEqual(len([name for name in pack.namelist() if name.endswith(".ogg")]), 28)
                self.assertEqual(len(pack.namelist()), 30)
                self.assertNotIn("unrelated.class", pack.namelist())
                self.assertEqual(json.loads(pack.read(stage.PREFIX + "lang/en_us.json")),
                                 {"subtitles.siegeweapons.catapult_shot": "Shot"})

    def test_client_art_preserves_models_textures_and_full_locales(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar, output = root / "source.jar", root / "pack.zip"
            digest = self.fixture(jar)
            with patch.object(stage.RIGS, "stage_rigs") as rigs:
                stage.stage(jar, output, digest, client_art=True)
                rigs.assert_called_once()
            with ZipFile(jar) as release, ZipFile(output) as pack:
                for name in ("models/block/siege_table_block.json",
                             "textures/entity/catapult.png", "lang/en_us.json"):
                    path = stage.PREFIX + name
                    self.assertEqual(pack.read(path), release.read(path))
                self.assertNotIn(stage.PREFIX + "sounds/purchase_license.txt", pack.namelist())

    def test_invalid_input_leaves_previous_output_untouched(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar, output = root / "source.jar", root / "pack.zip"
            output.write_bytes(b"previous")
            self.fixture(jar)
            with self.assertRaises(ValueError):
                stage.stage(jar, output)
            for options in ({"missing": "catapult_loaded_3"}, {"malformed": True}):
                digest = self.fixture(jar, **options)
                with self.assertRaises(ValueError):
                    stage.stage(jar, output, digest)
                self.assertEqual(output.read_bytes(), b"previous")


if __name__ == "__main__":
    unittest.main()
