"""Source/package readiness for one opt-in synthetic scene, not graphical acceptance."""
import importlib.util
import json
from pathlib import Path
import re
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/neutral-rig-scene"
SPEC = importlib.util.spec_from_file_location("neutral_rig_packer", FIXTURE / "pack.py")
PACKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKER)


class NeutralRigScene(unittest.TestCase):
    def test_package_is_neutral_stock_references_and_exact_negative_controls(self):
        native, member = PACKER.native_names()
        with TemporaryDirectory() as directory:
            root = Path(directory)
            library = root / native
            library.write_bytes(b"synthetic package test only; never executed")
            output = PACKER.pack(library, root / "mods")
            prefix = "assets/neutral_rig_scene/moddedmc/mob_models/"
            with ZipFile(output) as archive:
                self.assertEqual(set(archive.namelist()), {
                    "mod.json", member, *(prefix + name + ".json"
                                          for name in ("rigged", "plain", "marker", "legacy")),
                })
                self.assertEqual(archive.read(member), library.read_bytes())
                manifest = json.loads(archive.read("mod.json"))
                self.assertEqual(manifest, {"id": "neutral_rig_scene", "version": "0.1.0", "abi": 1})
                models = {name: json.loads(archive.read(prefix + name + ".json"))
                          for name in ("rigged", "plain", "marker", "legacy")}
                self.assertEqual(models["rigged"], json.loads((FIXTURE / "living.json").read_text()))
                self.assertEqual(models["plain"], {key: value for key, value in models["rigged"].items()
                                                    if key not in {"cycles", "baby_bone_scales"}})
                self.assertEqual(models["marker"], models["legacy"])
                self.assertEqual(models["marker"], json.loads((FIXTURE / "actor.json").read_text()))
                for model in models.values():
                    self.assertEqual(model["textures"], [PACKER.STOCK])
                    self.assertTrue(all(value["texture"] == PACKER.STOCK
                                        for value in model.get("materials", {}).values()))
            with self.assertRaises(FileExistsError):
                PACKER.pack(library, root / "mods")

    def test_scene_uses_supported_observations_and_no_fake_actor_render_probe(self):
        scene = (FIXTURE / "client-scene.txt").read_text(encoding="utf-8")
        living = {"00000000-0000-0000-0000-0000000069d3",
                  "00000000-0000-0000-0000-0000000069d4",
                  "00000000-0000-0000-0000-0000000069d5"}
        actors = {"00000000-0000-0000-0000-0000000069d6", "00000000-0000-0000-0000-0000000069d7"}
        presentations = []
        bounds = []
        picks = []
        screenshots = set()
        for line in scene.splitlines():
            match = re.fullmatch(r"client(?:-step \d+)? (\w+)(?: (\{.*\}))?", line)
            if not match:
                continue
            command, raw = match.groups()
            args = json.loads(raw) if raw else {}
            self.assertNotEqual(command, "assert_renderer")
            if command == "entity_presentation":
                self.assertIn(args["entity"], living)
                self.assertEqual(args["expected"]["texture"], PACKER.STOCK)
                self.assertEqual(args["expected"]["model_pass.accent.mode"], "CUTOUT")
                self.assertTrue(args["expected"]["model_pass.accent.correct_type"])
                self.assertTrue(all(not key.startswith("part_pose.") for key in args["ranges"]))
                presentations.append(args)
            elif command == "entity_bounds":
                bounds.append(args)
            elif command == "assert_pick":
                picks.append(args["expected"]["entity"])
            elif command == "screenshot":
                self.assertNotIn(args["name"], screenshots)
                screenshots.add(args["name"])
        self.assertEqual({item["entity"] for item in presentations}, living)
        self.assertEqual({item["entity"] for item in bounds}, living | actors)
        adult, baby, plain = sorted(living)
        for item in presentations:
            expected = item["expected"]
            self.assertEqual(expected["part_pose.scale_bone"][7], 1.5 if item["entity"] == baby else 0.75)
            self.assertEqual(expected["part_pose.idle_constant"][4], 0.25 if item["entity"] == plain else 0.75)
            self.assertEqual(expected["part_pose.stride_indicator"][5], 0)
            self.assertEqual("part_pose.idle_swing" in expected, item["entity"] == plain)
        self.assertEqual({item["entity"] for item in bounds if item["expected"].get("baby") is False}, {adult})
        self.assertEqual({item["entity"] for item in bounds if item["expected"].get("baby") is True}, {baby, plain})
        self.assertEqual(picks, ["00000000-0000-0000-0000-0000000069d6"] * 4)
        self.assertTrue({"neutral_baby", "neutral_baby_idle_later", "neutral_baby_reload",
                         "neutral_baby_cold", "neutral_actor_0_motion_opaque_tinted",
                         "neutral_actor_4_turned_low_alpha", "neutral_actor_4_cold"} <= screenshots)


if __name__ == "__main__":
    unittest.main()
