"""Offline fixtures for staging Small Ships assets; no original assets are stored here."""

from datetime import datetime
import hashlib
import importlib.util
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zipfile


SPEC = importlib.util.spec_from_file_location(
    "small_ships_stage", Path(__file__).with_name("stage-small-ships-assets.py")
)
stage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stage)


class SmallShipsStaging(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory(prefix="small-ships-stage-")
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.release = self.root / "synthetic.jar"
        self.subtitle = "subtitles.smallships.sail_move"
        self.definitions = json.dumps({
            event: {"sounds": [{"name": f"smallships:{name}"} for name in names]}
            for event, names in stage.EVENTS.items()
        }).encode()
        self.original = {
            stage.PREFIX + "sounds.json": self.definitions,
            **{
                stage.PREFIX + f"sounds/{name}.ogg": b"OggS" + name.encode()
                for names in stage.EVENTS.values() for name in names
            },
        }
        self.image = f"{stage.PREFIX}textures/item/fixture.png"
        items = {
            f"{stage.PREFIX}models/item/{item}.json":
                b'{"parent":"minecraft:item/generated","textures":{"layer0":"smallships:item/fixture"}}'
            for item in stage.ITEMS
        }
        self.art = {**items, self.image: b"\x89PNG\r\n\x1a\nsynthetic"}
        with zipfile.ZipFile(self.release, "w") as jar:
            jar.writestr("fabric.mod.json", '{"id":"smallships","version":"2.0.2"}')
            jar.writestr(stage.PREFIX + "lang/en_us.json",
                         json.dumps({self.subtitle: "Sail moves", "unused": "ignored"}))
            for name, data in {**self.original, **self.art}.items():
                jar.writestr(name, data)
        self.pin = hashlib.sha512(self.release.read_bytes()).hexdigest()
        self.expected = {
            **self.original,
            stage.PREFIX + "lang/en_us.json": json.dumps({self.subtitle: "Sail moves"}).encode(),
        }

    def run_stage(self, output, item_art=False):
        with patch.object(stage, "RELEASE_SHA512", self.pin):
            stage.stage(self.release, output, item_art=item_art)

    def assert_assets(self, output, expected):
        with zipfile.ZipFile(output) as staged:
            self.assertEqual(staged.namelist(), sorted(expected))
            self.assertEqual({item: staged.read(item) for item in staged.namelist()}, expected)
            self.assertTrue(all(item.compress_type == zipfile.ZIP_DEFLATED for item in staged.infolist()))

    def test_synthetic_release_stages_exact_audio_subtitles_and_optional_item_art(self):
        plain = self.root / "audio.zip"
        self.run_stage(plain)
        self.assert_assets(plain, self.expected)
        full = self.root / "item-art.zip"
        self.run_stage(full, item_art=True)
        self.assert_assets(full, {**self.expected, **self.art})

    def test_unpinned_input_does_not_replace_existing_output(self):
        output = self.root / "existing.zip"
        output.write_bytes(b"keep prior output")
        with self.assertRaisesRegex(ValueError, "Expected the exact Modrinth"):
            stage.stage(self.release, output, item_art=True)
        self.assertEqual(output.read_bytes(), b"keep prior output")

    def test_same_inputs_have_identical_zip_bytes_across_wall_clock_changes(self):
        outputs = [self.root / "first.zip", self.root / "second.zip"]
        moments = [datetime(2021, 3, 2, 8, 13, 22), datetime(2037, 9, 7, 19, 0, 42)]
        for output, moment in zip(outputs, moments, strict=True):
            with patch.object(zipfile.time, "localtime", return_value=moment.timetuple()):
                self.run_stage(output, item_art=True)
            self.assert_assets(output, {**self.expected, **self.art})
        self.assertEqual(outputs[0].read_bytes(), outputs[1].read_bytes(),
                         "identical member paths and bytes must not depend on ZIP wall-clock timestamps")
