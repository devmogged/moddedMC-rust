"""Synthetic staging transaction tests. No original mod, model, image or sound data."""

import hashlib
import importlib.util
import json
from contextlib import nullcontext
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import legacy_spawn_eggs

SPEC = importlib.util.spec_from_file_location(
    "legendary_stage", Path(__file__).with_name("stage-legendary-monsters-assets.py")
)
stage = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stage)


class LegendaryAssetStaging(unittest.TestCase):
    def setUp(self):
        directory = TemporaryDirectory(prefix="legendary-stage-test-")
        self.addCleanup(directory.cleanup)
        root = self.root = Path(directory.name)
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

    def run_stage(self, templates, *, palette_digest=None, inspect=None, eggs=None, real_eggs=False):
        receipt = {"fixture_spawn_egg": (1, 2)}, (
            palette_digest or hashlib.sha256(self.release.read_bytes()).hexdigest())
        egg_patch = (nullcontext() if real_eggs else patch.object(stage, "egg_assets",
                     side_effect=eggs, return_value={self.egg: b"{}"}))
        with (patch.object(stage, "CLIENT_SHA1", hashlib.sha1(self.client.read_bytes()).hexdigest()),
              patch.object(stage, "release_colors_with_digest", return_value=receipt), egg_patch,
              patch.object(stage.port_structures, "inspect", side_effect=inspect,
                           return_value=({"sets": []}, {})),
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
            self.assertCountEqual(result.namelist(), [self.model, self.egg, self.template])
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

    def test_generated_egg_cannot_replace_an_original_asset(self):
        with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
            self.run_stage(lambda *_: iter(()), eggs=lambda *_: {self.model: b"{}"})
        self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_duplicate_or_colliding_template_cannot_publish_ambiguous_archive(self):
        for rows in (
            [(self.template, b"first"), (self.template, b"second")],
            [(self.template, b"first"), (self.egg, b"collision")],
            [(self.template, b"first"), (self.model, b"collision")],
        ):
            with self.subTest(rows=rows):
                with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
                    self.run_stage(lambda *_: iter(rows))
                self.assertEqual(list(self.output.parent.iterdir()), [])
        self.run_stage(lambda *_: iter([(self.template, b"clean")]))
        with ZipFile(self.output) as archive:
            self.assertCountEqual(archive.namelist(), [self.model, self.egg, self.template])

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

    def test_palette_receipt_retains_verified_digest_and_legacy_wrapper(self):
        fake_module = self.root / "scripts" / "legacy_spawn_eggs.py"
        palette = self.root / "mods" / "legendary-monsters" / "release-egg-colors.json"
        palette.parent.mkdir(parents=True)
        digest = hashlib.sha256(self.release.read_bytes()).hexdigest()
        palette.write_text(json.dumps({"sha256": digest, "colors": {
            "legendary_monsters:fixture_spawn_egg": [1, 2]}}), encoding="utf-8")
        with patch.object(legacy_spawn_eggs, "__file__", str(fake_module)):
            colors, verified = legacy_spawn_eggs.release_colors_with_digest(
                "legendary-monsters", "legendary_monsters", self.release)
            self.assertEqual(verified, digest)
            self.assertEqual(colors, {"fixture_spawn_egg": [1, 2]})
            self.assertEqual(legacy_spawn_eggs.release_colors(
                "legendary-monsters", "legendary_monsters", self.release), colors)
            with ZipFile(self.release, "w") as replaced:
                replaced.writestr(self.model, b"changed")
            with self.assertRaisesRegex(ValueError, "does not match the generated"):
                legacy_spawn_eggs.release_colors_with_digest(
                    "legendary-monsters", "legendary_monsters", self.release)

    def test_release_cannot_change_between_palette_and_release_scan(self):
        with self.assertRaisesRegex(ValueError, "changed after the pinned egg palette"):
            self.run_stage(lambda *_: iter(()), palette_digest="0" * 64)
        self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_reopened_release_must_match_frozen_asset_membership_and_bytes(self):
        def replace_release(extra):
            def inspect(*_, **__):
                with ZipFile(self.release, "w") as replaced:
                    replaced.writestr(self.model, b'{"changed":true}' if not extra else b"{}")
                    if extra:
                        replaced.writestr(stage.PREFIX + "models/item/new.json", b"{}")
                return {"sets": []}, {}
            return inspect

        for extra, error in ((False, "asset changed before staging"), (True, "asset membership changed")):
            with self.subTest(extra=extra):
                with ZipFile(self.release, "w") as original:
                    original.writestr(self.model, b"{}")
                with self.assertRaisesRegex(ValueError, error):
                    self.run_stage(lambda *_: iter(()), inspect=replace_release(extra))
                self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_reopened_zip_cannot_hide_an_original_member_name_change(self):
        def inspect(*_, **__):
            # Write valid same-length ZIP names, then substitute a NUL in
            # both filename headers. ZipInfo.filename truncates it to the
            # prior eligible name; orig_filename keeps the exact bytes.
            altered = (self.model + "x").encode()
            with ZipFile(self.release, "w") as replaced:
                replaced.writestr(altered.decode(), b"{}")
            raw = self.release.read_bytes()
            self.assertEqual(raw.count(altered), 2)
            self.release.write_bytes(raw.replace(altered, self.model.encode() + b"\x00"))
            return {"sets": []}, {}

        with self.assertRaisesRegex(ValueError, "asset member name changed"):
            self.run_stage(lambda *_: iter(()), inspect=inspect)
        self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_real_egg_reader_uses_verified_open_synthetic_client(self):
        # These are synthetic byte markers, not game textures.
        with ZipFile(self.client, "w") as client:
            client.writestr("version.json", '{"id":"1.21.1"}')
            client.writestr("assets/minecraft/textures/item/spawn_egg.png", b"fixture base")
            client.writestr("assets/minecraft/textures/item/spawn_egg_overlay.png", b"fixture overlay")
        self.run_stage(lambda *_: iter(()), real_eggs=True)
        with ZipFile(self.output) as staged:
            for index, raw in enumerate((b"fixture base", b"fixture overlay")):
                self.assertEqual(staged.read(stage.PREFIX + f"textures/item/moddedmc/legacy_spawn_egg_{index}.png"), raw)

    def test_client_changed_during_egg_extraction_is_rejected(self):
        def eggs(namespace, colors, source, version):
            self.assertFalse(source.closed)
            self.assertEqual(source.read(), b"fixture client")
            self.client.write_bytes(b"changed client")
            return {self.egg: b"{}"}

        with self.assertRaisesRegex(ValueError, "client changed during egg extraction"):
            self.run_stage(lambda *_: iter(()), eggs=eggs)
        self.assertEqual(list(self.output.parent.iterdir()), [])
