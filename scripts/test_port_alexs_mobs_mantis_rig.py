"""Synthetic release-role inputs only. No upstream artwork."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import test_port_alexs_mobs_coats as common

stage = common.staging


class MantisRig(unittest.TestCase):
    def test_selected_full_and_source_only_agree(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            jar = common.MoosePack().make_inputs(root)
            cls = root / stage.SOURCE_MODELS
            renderer = cls.parent / "render" / "RenderMantisShrimp.java"
            renderer.parent.mkdir()
            renderer.write_bytes(b"synthetic renderer")
            names = ("root", "body", "head", "tail", "legs_front", "legs_back",
                     "arm_left", "arm_right", "fist_left", "fist_right",
                     "whisker_left", "whisker_right", "flapper_left", "flapper_right",
                     "eye_left", "eye_right")
            text = "public ModelMantisShrimp() {texWidth = 128; texHeight = 128;"
            text += "".join(f'{n} = new AdvancedModelBox(this, "{n}");' for n in names)
            text += "".join(f"root.addChild({n});" for n in names[1:])
            text += "body.setTextureOffset(0, 0).addBox(0,0,0,1,1,1,0,false);}"
            model = cls / "ModelMantisShrimp.java"
            model.write_bytes(text.encode())
            spec = stage.REVIEWED_VARIANT_RIGS["mantis_shrimp"]
            roles = []
            images = {}
            with ZipFile(jar, "a") as z:
                for label, stem, _ in spec["textures"]:
                    name = stage.PREFIX + f"textures/entity/{stem}.png"
                    data = ("synthetic-" + label).encode()
                    z.writestr(name, data)
                    image = root / "src/main/resources" / name
                    image.parent.mkdir(parents=True, exist_ok=True)
                    image.write_bytes(data)
                    images[name] = image
                    roles.append((label, stem, stage.git_blob_id(data)))
            pins = dict(model=stage.git_blob_id(model.read_bytes()),
                        renderer=stage.git_blob_id(renderer.read_bytes()), textures=roles)
            key = stage.PREFIX + "moddedmc/mob_models/mantis_shrimp.json"
            out = root / "output.zip"
            with patch.dict(spec, pins):
                stage.stage_source_rig(root, out, "mantis_shrimp")
                with ZipFile(out) as z:
                    self.assertEqual(set(z.namelist()), set(images) | {key})
                    reference = json.loads(z.read(key))
                self.assertEqual(reference["scale"], .8)
                self.assertEqual(reference["shadow_radius"], .6)
                self.assertEqual(reference["baby_bone_scales"],
                                 {"eye_left": [1.15]*3, "eye_right": [1.15]*3})
                self.assertEqual(reference["variant_textures"], {
                    str(i): f"alexsmobs:textures/entity/mantis_shrimp_{i}.png"
                    for i in range(4)})
                rows = reference["cycles"]
                self.assertEqual(len(rows), 12)
                self.assertEqual(sum(r["clock"] == "entity" for r in rows), 8)
                self.assertEqual(len({(r["part"], r["axis"], r["clock"])
                                      for r in rows}), 12)
                for full in (False, True):
                    stage.stage(jar, out, root, all_assets=full)
                    with ZipFile(out) as z:
                        self.assertEqual(json.loads(z.read(key)), reference)
                        for name, image in images.items():
                            self.assertEqual(z.namelist().count(name), 1)
                            self.assertEqual(z.read(name), image.read_bytes())
                good = out.read_bytes()
                for path in (model, renderer, *images.values()):
                    with self.subTest(file=path.name):
                        original = path.read_bytes()
                        path.write_bytes(original + b"changed")
                        with self.assertRaisesRegex(ValueError, "wrong release"):
                            stage.stage_source_rig(root, out, "mantis_shrimp")
                        self.assertEqual(out.read_bytes(), good)
                        path.write_bytes(original)


if __name__ == "__main__":
    unittest.main()
