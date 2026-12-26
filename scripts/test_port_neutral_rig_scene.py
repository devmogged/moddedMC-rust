"""Source/package readiness for one opt-in synthetic scene, not graphical acceptance."""
import binascii
import importlib.util
import json
from pathlib import Path
import re
import struct
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import zlib
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/neutral-rig-scene"
SPEC = importlib.util.spec_from_file_location("neutral_rig_packer", FIXTURE / "pack.py")
PACKER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(PACKER)
VERIFY_SPEC = importlib.util.spec_from_file_location("neutral_rig_verifier", FIXTURE / "verify_pack.py")
VERIFY = importlib.util.module_from_spec(VERIFY_SPEC)
VERIFY_SPEC.loader.exec_module(VERIFY)


class NeutralRigScene(unittest.TestCase):
    def test_package_is_authored_checker_and_exact_negative_controls(self):
        native, member = PACKER.native_names()
        with TemporaryDirectory() as directory:
            root = Path(directory)
            library = root / native
            library.write_bytes(b"synthetic package test only; never executed")
            output = PACKER.pack(library, root / "mods")
            prefix = "assets/neutral_rig_scene/moddedmc/mob_models/"
            with ZipFile(output) as archive:
                self.assertEqual(set(archive.namelist()), {
                    "mod.json", member, PACKER.TEXTURE_MEMBER, *(prefix + name + ".json"
                                          for name in ("rigged", "plain", "marker", "legacy")),
                })
                self.assertEqual(archive.read(member), library.read_bytes())
                self.assertEqual(archive.read(PACKER.TEXTURE_MEMBER), PACKER.checker_png())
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
                    self.assertEqual(model["textures"], [PACKER.TEXTURE])
                    self.assertTrue(all(value["texture"] == PACKER.TEXTURE
                                        for value in model.get("materials", {}).values()))
            with self.assertRaises(FileExistsError):
                PACKER.pack(library, root / "mods")

    def test_own_checker_png_has_exact_opaque_geometric_pixels(self):
        data = PACKER.checker_png()
        self.assertEqual(data[:8], b"\x89PNG\r\n\x1a\n")
        self.assertEqual(data, PACKER.checker_png())
        offset = 8
        chunks = {}
        while offset < len(data):
            size = struct.unpack_from(">I", data, offset)[0]
            start = offset + 4
            kind = data[start:start + 4]
            raw = data[start + 4:start + 4 + size]
            crc = struct.unpack_from(">I", data, start + 4 + size)[0]
            self.assertEqual(crc, binascii.crc32(kind + raw))
            self.assertNotIn(kind, chunks)
            chunks[kind] = raw
            offset = start + 8 + size
        self.assertEqual(offset, len(data))
        self.assertEqual(list(chunks), [b"IHDR", b"IDAT", b"IEND"])
        self.assertEqual(struct.unpack(">IIBBBBB", chunks[b"IHDR"]), (64, 32, 8, 6, 0, 0, 0))
        self.assertEqual(chunks[b"IEND"], b"")
        pixels = zlib.decompress(chunks[b"IDAT"])
        stride = 1 + 64 * 4
        self.assertEqual(len(pixels), 32 * stride)
        for y in range(32):
            self.assertEqual(pixels[y * stride], 0)
            for x in range(64):
                expected = PACKER.LIGHT if (x // 8 + y // 8) % 2 == 0 else PACKER.DARK
                start = y * stride + 1 + x * 4
                self.assertEqual(pixels[start:start + 4], expected)

    def test_living_delivery_requires_exact_bytes_and_keeps_actor_gap_explicit(self):
        native, member = PACKER.native_names()
        with TemporaryDirectory() as directory:
            root = Path(directory)
            library = root / native
            library.write_bytes(b"synthetic package test only; never executed")
            package = PACKER.pack(library, root / "mods")
            models = [VERIFY.PREFIX + name + ".json" for name in (*VERIFY.LIVING, *VERIFY.ACTORS)]
            with ZipFile(package) as archive:
                packaged = {name: archive.read(name) for name in archive.namelist()}
                authored = {name: packaged[name] for name in (*models, PACKER.TEXTURE_MEMBER)}
            living = {name: data for name, data in authored.items() if name not in models[2:]}

            def make(name, entries):
                result = root / (name + ".zip")
                with ZipFile(result, "x") as archive:
                    for path, data in entries.items():
                        archive.writestr(path, data)
                return result

            observed = VERIFY.verify(package, make("living", living), library, member)
            self.assertEqual(observed["living_delivered"], list(VERIFY.LIVING))
            self.assertEqual(observed["actor_delivered"], [])
            self.assertEqual(observed["actor_missing"], list(VERIFY.ACTORS))
            full = VERIFY.verify(package, make("full", authored), library, member)
            self.assertEqual(full["actor_delivered"], list(VERIFY.ACTORS))
            self.assertEqual(full["actor_missing"], [])
            for index, missing in enumerate((models[0], PACKER.TEXTURE_MEMBER)):
                with self.assertRaises(ValueError):
                    VERIFY.verify(package, make(f"missing{index}", {k: v for k, v in living.items() if k != missing}),
                                  library, member)
            for index, wrong in enumerate((models[1], models[2], PACKER.TEXTURE_MEMBER)):
                with self.assertRaises(ValueError):
                    VERIFY.verify(package, make(f"changed{index}", dict(authored, **{wrong: b"changed"})),
                                  library, member)
            # Both archives agreeing is not enough: require the authored checker.
            with patch.object(PACKER, "LIGHT", bytes((16, 32, 48, 255))):
                substituted = PACKER.checker_png()
            self.assertNotEqual(substituted, PACKER.checker_png())
            for index, wrong_texture in enumerate((substituted, PACKER.checker_png()[:8])):
                wrong_package = make(f"wrong_package{index}", dict(packaged, **{PACKER.TEXTURE_MEMBER: wrong_texture}))
                wrong_served = make(f"wrong_served{index}", dict(authored, **{PACKER.TEXTURE_MEMBER: wrong_texture}))
                with self.assertRaisesRegex(ValueError, "packaged texture differs from the authored checker"):
                    VERIFY.verify(wrong_package, wrong_served, library, member)
            duplicate = make("duplicate", living)
            with self.assertWarns(UserWarning), ZipFile(duplicate, "a") as archive:
                archive.writestr(models[0], living[models[0]])
            with self.assertRaises(ValueError):
                VERIFY.verify(package, duplicate, library, member)

    def test_native_scene_keeps_one_owned_world_and_no_actor_phase_or_gui_proof(self):
        lines = (FIXTURE / "native-scene.txt").read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(sum(line.startswith("cmd summon ") for line in lines), 6)
        self.assertEqual(lines.count("cmd neutral_rig_scene_hold"), 2)
        self.assertEqual(sum(line.startswith("bot expect entity-within ") for line in lines), 12)
        self.assertTrue(all(not line.startswith(("client ", "bot use-entity ", "mods ")) for line in lines))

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
                self.assertEqual(args["expected"]["texture"], PACKER.TEXTURE)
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
