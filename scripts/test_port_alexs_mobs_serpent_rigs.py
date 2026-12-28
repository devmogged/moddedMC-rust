"""Synthetic serpent extraction tests. Original artwork is never checked in."""
import copy
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import alexs_mobs_serpent_rigs as rigs
import test_port_alexs_mobs_coats as common

stage = common.staging


def fake_model(cls, size, joint):
    args = "float f" if cls.startswith("VoidWorm") else ""
    inflation = "f" if args else "0F"
    return (
        f'public Model{cls}({args}) {{ texWidth = {size}; texHeight = {size};'
        'root = new AdvancedModelBox(this, "root");'
        'root.setPos(0,24,0);'
        f'{joint} = new AdvancedModelBox(this, "{joint}");'
        f'root.addChild({joint}); {joint}.setPos(1,-3,2);'
        f'{joint}.setTextureOffset(1,2).addBox(-1,0,0,2,3,4,{inflation},false);'
        'this.updateDefaultPose();}'
    )


class SerpentRigs(unittest.TestCase):
    def test_body_tail_atlas_and_anchors(self):
        sources = {
            "client/model/ModelBoneSerpentBody": fake_model(
                "BoneSerpentBody", 128, "middle_section"),
            "client/model/ModelBoneSerpentTail": fake_model(
                "BoneSerpentTail", 64, "tail"),
        }
        data = rigs.descriptor("bone_serpent_part", sources, stage.model_data)
        by_name = {part["name"]: part for part in data["parts"]}
        self.assertEqual(data["texture_size"], [128, 128])
        self.assertEqual(set(data["hidden"]), {"body_anchor", "tail_anchor"})
        self.assertEqual(by_name["tail_tail"]["pivot"], [2, -6, 4])
        self.assertEqual(by_name["tail_tail"]["cubes"][0]["uv"], [2, 4])
        self.assertEqual(by_name["tail_tail"]["cubes"][0]["size"], [4, 6, 8])
        self.assertEqual(by_name["body_middle_section"]["pivot"], [1, -3, 2])
        self.assertEqual(by_name["tail_root"]["parent"], "tail_anchor")

    def test_void_glow_follows_the_authored_joint(self):
        sources = {
            "client/model/ModelVoidWormBody": fake_model("VoidWormBody", 128, "body"),
            "client/model/ModelVoidWormTail": fake_model("VoidWormTail", 256, "body"),
        }
        data = rigs.descriptor("void_worm_part", sources, stage.model_data)
        self.assertEqual(data["texture_size"], [256, 256])
        self.assertEqual(data["variant_hidden"]["tail_hurt"], ["tail_body_glow"])
        self.assertEqual(data["variant_hidden"]["body_hurt"], ["body_body_glow"])
        self.assertEqual(data["materials"]["tail_glow"]["mode"], "emissive")
        for role in ("body", "tail"):
            name = role + "_body_glow"
            part = next(p for p in data["parts"] if p["name"] == name)
            self.assertEqual(part["parent"], role + "_body")
            self.assertNotIn(name, data["base_parts"])

    def test_anaconda_constructor_selection(self):
        cases = "".join(
            'case ' + label + ' -> {'
            f'part.setTextureOffset({i},0).addBox(0,0,0,1,1,1,0,false);'
            + ('jaw = new AdvancedModelBox(this, "        jaw");'
               'part.addChild(jaw);' if label == "HEAD" else "")
            + "}"
            for i, label in enumerate(("HEAD", "NECK", "BODY", "TAIL"))
        )
        source = (
            'public ModelAnaconda(AnacondaPartIndex index) {'
            'texWidth = 128; texHeight = 128;'
            'part = new AdvancedModelBox(this, "part");'
            'root = new AdvancedModelBox(this, "root");'
            'root.setRotationPoint(0,21,0); switch (index) {'
            + cases + '} root.addChild(part); this.updateDefaultPose();}'
        )
        sources = {"client/model/ModelAnaconda": source}
        head = rigs.descriptor("anaconda", sources, stage.model_data)
        self.assertIn("jaw", {p["name"] for p in head["parts"]})
        body = rigs.descriptor("anaconda_part", sources, stage.model_data)
        self.assertEqual(len(body["variant_textures"]), 4)
        self.assertEqual(len(body["hidden"]), 3)
        self.assertEqual(
            [p["cubes"][0]["uv"][0] for p in body["parts"] if p["cubes"]],
            [1, 2, 3],
        )

    def test_source_only_and_atomic_rejection(self):
        with TemporaryDirectory() as temp:
            root = Path(temp) / "source"
            destination = Path(temp) / "private.zip"
            java = {}
            textures = {}
            kind = "bone_serpent_part"
            keys, stems = rigs.source_paths(kind)
            for key in keys:
                data = b"synthetic renderer"
                if key.endswith("Body"):
                    data = fake_model("BoneSerpentBody", 128, "middle_section").encode()
                elif key.endswith("Tail"):
                    data = fake_model("BoneSerpentTail", 64, "tail").encode()
                path = root / (rigs.JAVA + key + ".java")
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                java[key] = stage.git_blob_id(data)
            images = []
            for stem in stems:
                path = root / ("src/main/resources/" + rigs.ENTITY + stem + ".png")
                path.parent.mkdir(parents=True, exist_ok=True)
                data = ("synthetic " + stem).encode()
                path.write_bytes(data)
                textures[stem] = stage.git_blob_id(data)
                images.append(path)
            with patch.dict(rigs.JAVA_BLOBS, java), patch.dict(rigs.TEXTURE_BLOBS, textures):
                stage.stage_source_rig(root, destination, kind)
                with ZipFile(destination) as archive:
                    self.assertEqual(len(archive.namelist()), 3)
                    descriptor = json.loads(archive.read(
                        rigs.PREFIX + "moddedmc/mob_models/" + kind + ".json"))
                    self.assertEqual(len(descriptor["variant_textures"]), 2)
                prior = destination.read_bytes()
                images[1].write_bytes(b"wrong release")
                with self.assertRaisesRegex(ValueError, "wrong release"):
                    stage.stage_source_rig(root, destination, kind)
                self.assertEqual(prior, destination.read_bytes())
                with self.assertRaises(ValueError):
                    stage.stage_source_rig(root, images[0], kind)

    def test_unknown_constructor_rejected(self):
        with self.assertRaises(ValueError):
            rigs.normalize_constructor("public ModelAnaconda() {}", "Anaconda", "head")
        with self.assertRaises(ValueError):
            rigs.normalize_constructor("public ModelVoidWorm() {}", "VoidWorm", "")


if __name__ == "__main__":
    unittest.main()
