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

    def run_stage(self, templates, *, palette_digest=None, version_digest=None,
                  inspect=None, eggs=None, real_eggs=False, models=()):
        release_digest = hashlib.sha256(self.release.read_bytes()).hexdigest()
        receipt = {"fixture_spawn_egg": (1, 2)}, (palette_digest or release_digest)
        egg_patch = (nullcontext() if real_eggs else patch.object(stage, "egg_assets",
                     side_effect=eggs, return_value={self.egg: b"{}"}))
        with (patch.object(stage, "CLIENT_SHA1", hashlib.sha1(self.client.read_bytes()).hexdigest()),
              patch.object(stage, "RELEASE_SHA256", version_digest or release_digest),
              patch.object(stage, "release_colors_with_digest", return_value=receipt), egg_patch,
              patch.object(stage.port_structures, "inspect", side_effect=inspect,
                           return_value=({"sets": []}, {})),
              patch.object(stage, "mob_models", return_value=models),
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
            self.assertCountEqual(result.namelist(), [self.model, self.egg, self.template, stage.NOTICE_PATH])
            self.assertEqual(result.read(self.model), b"{}")
            self.assertEqual(result.read(self.egg), b"{}")
            self.assertEqual(result.read(self.template), b"authored fixture")
            notice = result.read(stage.NOTICE_PATH)
            release_digest = hashlib.sha256(self.release.read_bytes()).hexdigest()
            client_digest = hashlib.sha1(self.client.read_bytes()).hexdigest()
            license_path = Path(__file__).resolve().parents[1] / "mods/legendary-monsters/LICENSE.md"
            self.assertIn(b"Legendary Monsters 2.2.4 local asset provenance\n", notice)
            self.assertIn(b"https://modrinth.com/mod/legendary-monsters/version/zkH9rSlF\n", notice)
            self.assertIn(f"Verified release SHA-256: {release_digest}\n".encode(), notice)
            self.assertIn(f"Verified Minecraft 1.21.1 client SHA-1 (egg layers): {client_digest}\n".encode(), notice)
            self.assertIn(b"this receipt grants no redistribution rights.", notice)
            self.assertTrue(notice.endswith(license_path.read_bytes()))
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

    def test_falling_cloud_items_keep_their_own_models_and_shared_sprite_reference(self):
        # In 2.2.4 ThrownItemRenderer uses the two item models. CloudRender
        # and SmallCloudRender use a different atlas for different entities.
        sprite = "legendary_monsters:item/falling_cloud_projectile"
        item_texture = stage.PREFIX + "textures/item/falling_cloud_projectile.png"
        originals = {
            stage.PREFIX + "textures/entity/falling_cloud.png": b"entity atlas",
            stage.PREFIX + "textures/entity/falling_cloud_angry.png": b"thunder atlas",
        }
        for item, scale in (("falling_cloud_projectile", 1.5), ("falling_cloud_small_projectile", 1)):
            originals[stage.PREFIX + f"models/item/{item}.json"] = json.dumps({
                "textures": {"1": sprite, "particle": sprite},
                "display": {"ground": {"scale": [scale] * 3}},
            }).encode()
        with ZipFile(self.release, "a") as release:
            for name, data in originals.items():
                release.writestr(name, data)
        self.run_stage(lambda *_: iter(()))
        with ZipFile(self.output) as staged:
            for name, data in originals.items():
                self.assertEqual(staged.read(name), data)
            self.assertNotIn(item_texture, staged.namelist())

    def test_rig_and_original_texture_reach_the_same_zip(self):
        texture = "legendary_monsters:textures/entity/fixture.png"
        path = stage.PREFIX + "textures/entity/fixture.png"
        model = {"textures": [texture], "parts": [{"name": "root"}]}
        with ZipFile(self.release, "a") as archive:
            archive.writestr(path, b"original texture")
        self.run_stage(lambda *_: iter(()), models=[("fixture", model)])
        with ZipFile(self.output) as result:
            self.assertEqual(result.read(path), b"original texture")
            name = stage.PREFIX + "moddedmc/mob_models/fixture.json"
            self.assertEqual(json.loads(result.read(name)), model)

    def test_rig_failure_does_not_publish_incomplete_art(self):
        good = ("fixture", {"textures": []})
        for models, reason in (
            ([good, good], "Duplicate staged path"),
            ([good, ("other", {"textures": ["legendary_monsters:textures/missing.png"]})],
             "Missing original model texture"),
            ([good, ("other", {"textures": [], "scale": float("nan")})], "JSON"),
        ):
            with self.subTest(reason=reason):
                with self.assertRaisesRegex(ValueError, reason):
                    self.run_stage(lambda *_: iter(()), models=models)
                self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_generated_egg_cannot_replace_an_original_asset(self):
        with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
            self.run_stage(lambda *_: iter(()), eggs=lambda *_: {self.model: b"{}"})
        self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_duplicate_or_colliding_template_cannot_publish_ambiguous_archive(self):
        for rows in (
            [(self.template, b"first"), (self.template, b"second")],
            [(self.template, b"first"), (self.egg, b"collision")],
            [(self.template, b"first"), (self.model, b"collision")],
            [(self.template, b"first"), (stage.NOTICE_PATH, b"collision")],
        ):
            with self.subTest(rows=rows):
                with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
                    self.run_stage(lambda *_: iter(rows))
                self.assertEqual(list(self.output.parent.iterdir()), [])
        self.run_stage(lambda *_: iter([(self.template, b"clean")]))
        with ZipFile(self.output) as archive:
            self.assertCountEqual(archive.namelist(), [self.model, self.egg, self.template, stage.NOTICE_PATH])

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

    def test_source_notice_requires_nonempty_bounded_regular_input(self):
        port = self.root / "port"
        port.mkdir()
        license_path = port / "LICENSE.md"
        for raw in (b"", b"x" * (stage.NOTICE_MAX + 1)):
            license_path.write_bytes(raw)
            with self.assertRaisesRegex(ValueError, "Missing, oversized or changed"):
                stage.source_notice(port, stage.RELEASE_SHA256)
        license_path.write_bytes(b"\xff\xfe")
        with self.assertRaisesRegex(ValueError, "must be UTF-8 text"):
            stage.source_notice(port, stage.RELEASE_SHA256)
        license_path.write_bytes(b"checked-in synthetic notice\n")
        self.assertTrue(stage.source_notice(port, stage.RELEASE_SHA256).endswith(license_path.read_bytes()))
        license_path.unlink()
        license_path.mkdir()
        with self.assertRaisesRegex(ValueError, "not a regular file"):
            stage.source_notice(port, stage.RELEASE_SHA256)

    def test_source_notice_refuses_linked_input(self):
        port = self.root / "port"
        port.mkdir()
        license_path = port / "LICENSE.md"
        target = self.root / "other-file.txt"
        target.write_bytes(b"unrelated synthetic fixture")
        try:
            license_path.symlink_to(target)
        except (OSError, NotImplementedError):
            self.skipTest("creating test symlinks is unavailable")
        with self.assertRaisesRegex(ValueError, "linked or indirect"):
            stage.source_notice(port, stage.RELEASE_SHA256)

    def test_receipt_digest_matches_the_checked_in_module_and_palette_pins(self):
        port = Path(__file__).resolve().parents[1] / "mods/legendary-monsters"
        for name in ("module-lock.json", "release-egg-colors.json"):
            with self.subTest(name=name):
                self.assertEqual(json.loads((port / name).read_text(encoding="utf-8"))["sha256"],
                                 stage.RELEASE_SHA256)

    def test_unknown_release_version_cannot_claim_the_224_receipt(self):
        with self.assertRaisesRegex(ValueError, "No source provenance defined"):
            self.run_stage(lambda *_: iter(()), version_digest="0" * 64)
        self.assertEqual(list(self.output.parent.iterdir()), [])

    def test_receipt_cannot_replace_an_existing_or_new_original_notice(self):
        # The original notice is a .txt, outside the selected media suffixes.
        # It must still not be silently replaced by the generated receipt.
        with ZipFile(self.release, "a") as release:
            release.writestr(stage.NOTICE_PATH, b"original supplied notice")
        with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
            self.run_stage(lambda *_: iter(()))
        self.assertEqual(list(self.output.parent.iterdir()), [])
        with ZipFile(self.release, "w") as release:
            release.writestr(self.model, b"{}")

        def insert_after_scan(*_, **__):
            with ZipFile(self.release, "a") as reopened:
                reopened.writestr(stage.NOTICE_PATH, b"new original notice")
            return {"sets": []}, {}

        with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
            self.run_stage(lambda *_: iter(()), inspect=insert_after_scan)
        self.assertEqual(list(self.output.parent.iterdir()), [])
        with ZipFile(self.release, "w") as release:
            release.writestr(self.model, b"{}")
        with self.assertRaisesRegex(ValueError, "Duplicate staged path"):
            self.run_stage(lambda *_: iter(()), eggs=lambda *_: {stage.NOTICE_PATH: b"wrong"})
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


def write_packer_fixture(output):
    """Use the real stager with synthetic inputs for the normal pack-mod test."""
    case = LegendaryAssetStaging("test_complete_zip_is_published_only_after_templates")
    try:
        case.setUp()
        case.output = output
        case.run_stage(lambda *_: iter(()))
    finally:
        case.doCleanups()


if __name__ == "__main__":
    import argparse

    parser = argparse.ArgumentParser(description="Write a synthetic Legendary asset ZIP for the packer test.")
    parser.add_argument("--packer-fixture", type=Path, required=True)
    write_packer_fixture(parser.parse_args().packer_fixture)
