"""Synthetic staging transaction tests. No original mod, model, image or sound data."""

import hashlib
import importlib.util
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

SPEC = importlib.util.spec_from_file_location(
    "legendary_stage", Path(__file__).with_name("stage-legendary-monsters-assets.py")
)
stage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stage)


class LegendaryAssetStaging(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory(prefix="legendary-stage-test-")
        self.addCleanup(directory.cleanup)
        root = Path(directory.name)
        self.release = root / "synthetic-release.jar"
        self.client = root / "synthetic-client.jar"
        self.client.write_bytes(b"fixture client")
        self.output = root / "out" / "assets.zip"
        self.output.parent.mkdir()
        self.model = stage.PREFIX + "models/item/fixture_spawn_egg.json"
        self.egg = stage.PREFIX + "items/fixture_spawn_egg.json"
        self.template = "data/legendary_monsters/structure/fixture.nbt"
        with ZipFile(self.release, "w") as release:
            release.writestr(self.model, b"{}")
            release.writestr("assets/unrelated/models/item/unused.json", b"{}")

    def run_stage(self, templates):
        with (patch.object(stage, "CLIENT_SHA1", hashlib.sha1(self.client.read_bytes()).hexdigest()),
              patch.object(stage, "release_colors", return_value={"fixture_spawn_egg": (1, 2)}),
              patch.object(stage, "egg_assets", return_value={self.egg: b"{}"}),
              patch.object(stage.port_structures, "inspect", return_value=({"sets": []}, {})),
              patch.object(stage.port_structures, "templates", side_effect=templates)):
            stage.stage(self.release, self.client, self.output)

    def test_complete_zip_is_published_only_after_templates(self):
        def templates(*_):
            self.assertFalse(self.output.exists())
            yield self.template, b"authored fixture"
            self.assertFalse(self.output.exists())

        self.run_stage(templates)
        with ZipFile(self.output) as result:
            self.assertIsNone(result.testzip())
            self.assertEqual(set(result.namelist()), {self.model, self.egg, self.template})
            self.assertEqual(result.read(self.model), b"{}")
            self.assertEqual(result.read(self.egg), b"{}")
            self.assertEqual(result.read(self.template), b"authored fixture")
        self.assertEqual(list(self.output.parent.iterdir()), [self.output])

    def test_late_template_failure_leaves_no_final_or_temporary_archive(self):
        def templates(*_):
            yield self.template, b"authored fixture"
            raise ValueError("template receipt changed")

        with self.assertRaisesRegex(ValueError, "template receipt changed"):
            self.run_stage(templates)
        self.assertFalse(self.output.exists())
        self.assertEqual(list(self.output.parent.iterdir()), [])
        # A clean retry can use the unchanged output path.
        self.run_stage(lambda *_: iter([(self.template, b"retry fixture")]))
        with ZipFile(self.output) as result:
            self.assertEqual(result.read(self.template), b"retry fixture")

    def test_existing_output_is_not_overwritten(self):
        self.output.write_bytes(b"prior output")
        def templates(*_):
            self.fail("must not stage templates over an existing output")
        with self.assertRaises(FileExistsError):
            self.run_stage(templates)
        self.assertEqual(self.output.read_bytes(), b"prior output")
        self.assertEqual(list(self.output.parent.iterdir()), [self.output])

    def test_output_created_during_staging_is_not_replaced(self):
        def templates(*_):
            yield self.template, b"authored fixture"
            self.output.write_bytes(b"another process's output")

        with self.assertRaises(FileExistsError):
            self.run_stage(templates)
        self.assertEqual(self.output.read_bytes(), b"another process's output")
        self.assertEqual(list(self.output.parent.iterdir()), [self.output])
