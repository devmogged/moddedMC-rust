"""Synthetic input checks. Optional local qualification uses reviewed files only."""
import json
import math
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import alexs_mobs_reptile_rigs as rigs
import test_port_alexs_mobs_coats as common

stage = common.staging


class ReptileRigs(unittest.TestCase):
    def test_disjoint_registry_and_pinned_roles(self):
        self.assertEqual(len(rigs.PROFILES), 8)
        self.assertFalse(set(rigs.PROFILES) & set(stage.REVIEWED_VARIANT_RIGS))
        self.assertFalse(set(rigs.PROFILES) & set(stage.SOURCE_RIGS))
        self.assertNotIn("rattlesnake", rigs.PROFILES)
        for kind, spec in rigs.PROFILES.items():
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[kind], spec)
            for digest in (spec["model"], spec["renderer"],
                           *(row[2] for row in spec["textures"])):
                self.assertRegex(digest, r"^[0-9a-f]{40}$")
            stems = [row[1] for row in spec["textures"]]
            self.assertEqual(len(stems), len(set(stems)))
            self.assertTrue(all(".." not in stem for stem in stems))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            rigs.register({"caiman": {}}, {}, {})

    def test_reviewed_constructor_rewrites_are_bounded(self):
        caiman = "\n".join(
            f"bone{i} = new AdvancedModelBox(this);" for i in range(16))
        normalized = rigs.normalize("caiman", caiman)
        self.assertIn('bone15 = new AdvancedModelBox(this, "bone15");', normalized)
        with self.assertRaises(ValueError):
            rigs.normalize("caiman", caiman.replace("bone0 =", ""))
        model = "public ModelKomodoDragon(float scale) {\n" + (
            "bone.setTextureOffset(0, 0).addBox(0,0,0,1,1,1, scale, false);\n" * 14
        ) + "}"
        normalized = rigs.normalize("komodo_dragon", model)
        self.assertIn("public ModelKomodoDragon()", normalized)
        self.assertNotIn(", scale,", normalized)
        with self.assertRaises(ValueError):
            rigs.normalize("komodo_dragon", model.replace("float scale", "float x"))

    def test_citadel_bias_and_inversion(self):
        spec = {"rain_frog": 1}
        source = (
            "public void setupAnim() {"
            "this.walk(left_arm, walkSpeed, walkDegree * 1.2F, "
            "true, -2.5F, 0.2F, limbSwing, limbSwingAmount);}")
        with patch.dict(rigs.EXPECTED_CYCLES, spec):
            channel, = rigs.cycles("rain_frog", source, {"left_arm"})
            self.assertEqual(channel["frequency"], 2.3)
            self.assertEqual(channel["amplitude"], 1.2)
            self.assertTrue(channel["inverted"])
            self.assertEqual(channel["bias"], .2)
            with self.assertRaises(ValueError):
                rigs.cycles("rain_frog", source, {"right_arm"})
        with self.assertRaises(ValueError):
            rigs.scalar("arbitrary()", {})

    def fixture(self, root):
        jar = common.MoosePack().make_inputs(root)
        spec = rigs.PROFILES["rain_frog"]
        site = root / stage.SOURCE_MODELS
        model = site / "ModelRainFrog.java"
        renderer = site.parent / "render" / "RenderRainFrog.java"
        renderer.parent.mkdir(exist_ok=True)
        model.write_bytes(b"synthetic reviewed model\n")
        renderer.write_bytes(b"synthetic reviewed renderer\n")
        files = [model, renderer]
        rows = []
        with ZipFile(jar, "a") as archive:
            for label, stem, _ in spec["textures"]:
                name = stage.PREFIX + f"textures/entity/{stem}.png"
                image = root / "src/main/resources" / name
                image.parent.mkdir(parents=True, exist_ok=True)
                data = ("synthetic-" + label).encode()
                image.write_bytes(data)
                archive.writestr(name, data)
                rows.append((label, stem, stage.git_blob_id(data)))
                files.append(image)
        return jar, files, {
            "model": stage.git_blob_id(model.read_bytes()),
            "renderer": stage.git_blob_id(renderer.read_bytes()),
            "textures": tuple(rows),
        }

    def test_source_and_archive_verify_every_role_before_replacement(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            jar, files, spec = self.fixture(root)
            target = root / "out.zip"
            rig = stage.PREFIX + "moddedmc/mob_models/rain_frog.json"
            with patch.dict(rigs.PROFILES["rain_frog"], spec), \
                    patch.object(rigs, "build", return_value={"synthetic": True}):
                stage.stage_source_rig(root, target, "rain_frog")
                with ZipFile(target) as z:
                    self.assertEqual(len(z.namelist()), 4)
                    self.assertEqual(z.namelist().count(rig), 1)
                original = target.read_bytes()
                for path in files:
                    with self.subTest(path=path.name):
                        old = path.read_bytes()
                        try:
                            path.write_bytes(old + b"changed")
                            with self.assertRaisesRegex(ValueError, "wrong release"):
                                stage.stage_source_rig(root, target, "rain_frog")
                            self.assertEqual(target.read_bytes(), original)
                        finally:
                            path.write_bytes(old)
                for all_assets in (False, True):
                    stage.stage(jar, target, root, all_assets=all_assets)
                    with ZipFile(target) as z:
                        entries = z.namelist()
                        self.assertEqual(entries.count(rig), 1)
                        self.assertEqual(len(entries), len(set(entries)))
                        for label, stem, _ in spec["textures"]:
                            path = stage.PREFIX + f"textures/entity/{stem}.png"
                            self.assertEqual(z.read(path), ("synthetic-" + label).encode())
                previous = target.read_bytes()
                files[1].write_bytes(b"wrong renderer")
                with self.assertRaisesRegex(ValueError, "wrong release"):
                    stage.stage(jar, target, root, all_assets=True)
                self.assertEqual(target.read_bytes(), previous)

    @unittest.skipUnless(os.environ.get("ALEXS_MOBS_REPTILE_SOURCE"),
                         "requires authorized original release source")
    def test_real_reviewed_descriptors(self):
        root = Path(os.environ["ALEXS_MOBS_REPTILE_SOURCE"])
        with TemporaryDirectory() as temp:
            for kind, spec in rigs.PROFILES.items():
                with self.subTest(kind=kind):
                    out = Path(temp) / f"{kind}.zip"
                    stage.stage_source_rig(root, out, kind)
                    with ZipFile(out) as archive:
                        names = archive.namelist()
                        self.assertEqual(len(names), len(set(names)))
                        self.assertEqual(len(names), 1 + len(spec["textures"]))
                        data = json.loads(archive.read(
                            stage.PREFIX + f"moddedmc/mob_models/{kind}.json"))
                        self.assertEqual(len(data["parts"]), spec["bones"])
                        self.assertEqual(sum(len(p["cubes"]) for p in data["parts"]),
                                         spec["cubes"])
                        self.assertEqual(len(data["cycles"]), rigs.EXPECTED_CYCLES[kind])
                        self.assertEqual(data["shadow_radius"], spec["shadow"])
                        self.assertTrue(all(math.isfinite(row["amplitude"])
                                            for row in data["cycles"]))
                        if kind == "crocodile":
                            self.assertEqual([f["ticks"] for f in data["keyframes"]["lunge"]],
                                             [2, 1, 5, 5, 10])
                        if kind == "guster":
                            self.assertEqual(data["loop_poses"], ["vortex"])


if __name__ == "__main__":
    unittest.main()
