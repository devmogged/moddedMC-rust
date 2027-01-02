"""Original art is needed only for the explicitly enabled private-source test."""

import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

import alexs_mobs_primate_rigs as rigs
import test_port_alexs_mobs_variant_rigs as fixture

stage = fixture.stage


class PrimateRigs(unittest.TestCase):
    def test_reviewed_registry_roles(self):
        self.assertEqual(set(rigs.RIGS), {
            "capuchin_monkey", "gorilla", "gelada_monkey", "rhinoceros",
            "dropbear", "farseer", "bunfungus", "jerboa",
        })
        self.assertIn("lobster", stage.REVIEWED_VARIANT_RIGS)
        self.assertIn("moose", stage.REVIEWED_SOURCE_RIGS)
        for kind, rig in rigs.RIGS.items():
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[kind], rig)
            self.assertIs(stage.REVIEWED_VARIANT_RIGS[kind], rig)
            for digest in (rig["model"], rig["renderer"], *(t[2] for t in rig["textures"])):
                self.assertRegex(digest, r"^[0-9a-f]{40}$")
            self.assertEqual(len({t[1] for t in rig["textures"]}), len(rig["textures"]))

    def test_static_keyframe_preserves_previous_target(self):
        source = (
            "public void animate(IAnimatedEntity entity) {"
            "animator.update(entity);animator.setAnimation(EntityTest.ANIMATION_BITE);"
            "animator.startKeyframe(3);animator.move(body, 1, 2, 3);"
            "animator.endKeyframe();animator.setStaticKeyframe(2);"
            "animator.resetKeyframe(1);}"
        )
        frames = stage.keyframes(rigs.prepare("dropbear", source), {"body": {}})["bite"]
        self.assertEqual([f["ticks"] for f in frames], [3, 2, 1])
        self.assertEqual(frames[0]["transforms"], frames[1]["transforms"])
        self.assertEqual(frames[2]["transforms"], [])

    def test_rejects_incomplete_reviewed_constructor(self):
        with self.assertRaises(ValueError):
            rigs.bind("gorilla", {"parts": [], "texture_size": [128, 128]}, "", stage.vector)

    def test_rejects_wrong_model_before_publication(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            rig = rigs.RIGS["jerboa"]
            model = root / stage.SOURCE_MODELS / "ModelJerboa.java"
            renderer = model.parent.parent / "render" / "RenderJerboa.java"
            for path in (model, renderer):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"synthetic invalid Java")
            for _, stem, _ in rig["textures"]:
                path = root / "src/main/resources/assets/alexsmobs/textures/entity" / (stem + ".png")
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(b"synthetic invalid texture")
            output = root / "output.zip"
            output.write_bytes(b"existing")
            with self.assertRaisesRegex(ValueError, "wrong release source"):
                stage.stage_source_rig(root, output, "jerboa")
            self.assertEqual(output.read_bytes(), b"existing")

    @unittest.skipUnless(os.environ.get("ALEX_MOBS_1229_SOURCE"), "private 1.22.9 source required")
    def test_private_release_geometry_and_roles(self):
        source = Path(os.environ["ALEX_MOBS_1229_SOURCE"])
        with TemporaryDirectory() as tmp:
            for kind, rig in rigs.RIGS.items():
                with self.subTest(kind=kind):
                    output = Path(tmp) / (kind + ".zip")
                    stage.stage_source_rig(source, output, kind)
                    descriptor = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                    with ZipFile(output) as archive:
                        expected = {descriptor}
                        for _, stem, digest in rig["textures"]:
                            name = stage.PREFIX + f"textures/entity/{stem}.png"
                            expected.add(name)
                            self.assertEqual(stage.git_blob_id(archive.read(name)), digest)
                        self.assertEqual(set(archive.namelist()), expected)
                        self.assertEqual(len(archive.namelist()), len(expected))
                        data = json.loads(archive.read(descriptor))
                    count, cubes, size = rigs.GEOMETRY[kind]
                    original = data["parts"][:count]
                    self.assertEqual(len(original), count)
                    self.assertEqual(sum(len(p["cubes"]) for p in original), cubes)
                    self.assertEqual(data["texture_size"], [size, size])
                    self.assertEqual(data["shadow_radius"], rig["shadow"])
                    self.assertEqual(data["scale"], rig["scale"])
                    names = {p["name"] for p in data["parts"]}
                    self.assertEqual(len(names), len(data["parts"]))
                    self.assertTrue(data["cycles"])
                    self.assertTrue(all(c["part"] in names for c in data["cycles"]))
                    self.assertTrue(set(data.get("baby_bone_scales", {})) <= names)
                    for name, duration in rigs.ANIMATIONS[kind].items():
                        sequence = data["keyframes"][name]
                        self.assertTrue(all(f["ticks"] > 0 for f in sequence))
                        self.assertEqual(sum(f["ticks"] for f in sequence), duration)
                    for name in rigs.HELD.get(kind, {}):
                        self.assertIn(name, data["hold_final_poses"])
                        self.assertTrue(data["keyframes"][name][0]["transforms"])
                    if kind == "gorilla":
                        self.assertEqual(data["baby_bone_scales"]["head"], [1.35] * 3)
                        self.assertEqual(data["baby_bone_scales"]["root"], [0.5] * 3)
                        self.assertEqual(set(data["variant_textures"]), {"dk", "funky", "silverback"})
                    if kind == "rhinoceros":
                        self.assertNotIn("potion", data["variant_textures"])
                        self.assertEqual(data["overlay_mode"], "cutout")
                        self.assertIn("horns", names)
                    if kind == "dropbear":
                        self.assertEqual(data["materials"]["eyes"]["mode"], "emissive")
                        self.assertNotIn("eyes", data["variant_textures"])
                    if kind == "farseer":
                        self.assertEqual(set(data["materials"]), {"eye", "scars"})
                        self.assertEqual(set(data["overlay_textures"]), {"claws"})
                        self.assertEqual(len(data["base_parts"]), 37)
                        self.assertFalse(set(data["base_parts"]) & set(data["materials"]["eye"]["parts"]))
                        self.assertEqual(data["variant_hidden"]["angry_scarred"], [])
                    if kind in ("jerboa", "bunfungus"):
                        self.assertTrue(data["variant_textures"]["sleeping"].endswith("_sleeping.png"))


if __name__ == "__main__":
    unittest.main()
