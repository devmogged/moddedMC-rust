"""No original source, texture or audio is embedded in these tests."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import test_port_alexs_mobs_coats as common

stage = common.staging


class VariantRigs(unittest.TestCase):
    def setup_inputs(self, root, *, bad=None):
        jar = common.MoosePack().make_inputs(root)
        site = root / stage.SOURCE_MODELS
        renderer = site.parent / "render"
        renderer.mkdir()
        names = ("root", "body", "tail", "tail2", "antenna_left", "antenna_right",
                 "legs_left", "legs_right", "arm_left", "arm_right", "hand_left", "hand_right")
        model = ('public ModelLobster() {texWidth = 16; texHeight = 16;\n' +
                 '\n'.join(f'{n} = new AdvancedModelBox(this, "{n}");' for n in names) + '\n' +
                 '\n'.join(f'root.addChild({n});' for n in names[1:]) + '\n' +
                 'body.setTextureOffset(0, 0).addBox(0,0,0,1,2,1,0,false);}')
        source = 'test-only synthetic rendered variant lookup\n'
        # The production manifest binds these roles to reviewed source Git objects. The unit test
        # supplies its own identities; changing a byte after qualification must invalidate it.
        (site / "ModelLobster.java").write_bytes((model + ('altered' if bad == 'model' else '')).replace('\n', '\r\n').encode())
        (renderer / "RenderLobster.java").write_text(source + ("altered" if bad == "renderer" else ""))
        spec = stage.REVIEWED_VARIANT_RIGS["lobster"]
        rows = []
        with ZipFile(jar, "a") as archive:
            for label, stem, _ in spec["textures"]:
                data = ("synthetic-" + label).encode()
                rows.append((label, stem, stage.git_blob_id(data)))
                if bad == "missing" and label == "red":
                    continue
                archive.writestr(stage.PREFIX + f"textures/entity/{stem}.png",
                                 b"wrong release" if bad == "texture" and label == "white" else data)
        return jar, dict(model=stage.git_blob_id(model.encode()),
                         renderer=stage.git_blob_id(source.encode()), textures=tuple(rows))

    def test_every_lobster_color_points_to_one_packaged_texture(self):
        for full in (False, True):
            with self.subTest(full=full), TemporaryDirectory() as temp:
                root = Path(temp)
                jar, reviewed = self.setup_inputs(root)
                dest = root / "packed.zip"
                with patch.dict(stage.REVIEWED_VARIANT_RIGS["lobster"], reviewed):
                    stage.stage(jar, dest, root, all_assets=full)
                with ZipFile(dest) as z:
                    data = json.loads(z.read(stage.PREFIX + "moddedmc/mob_models/lobster.json"))
                    self.assertEqual(data["shadow_radius"], 0.25)
                    self.assertEqual(data["textures"][0], "alexsmobs:textures/entity/lobster_red.png")
                    self.assertEqual(len(data["parts"]), 12)
                    self.assertEqual(len(data["cycles"]), 11)
                    self.assertEqual(sum(row["clock"] == "entity" for row in data["cycles"]), 4)
                    self.assertEqual(set(data["variant_textures"]),
                                     {"red", "blue", "yellow", "redblue", "black", "white"})
                    for label, resource in data["variant_textures"].items():
                        file = "assets/" + resource.replace(":", "/")
                        self.assertEqual(z.namelist().count(file), 1)
                        self.assertEqual(z.read(file), ("synthetic-" + label).encode())

    def test_bad_renderer_bad_texture_and_missing_texture_preserve_the_existing_pack(self):
        for bad, error in (("model", ValueError), ("renderer", ValueError),
                           ("texture", ValueError), ("missing", KeyError)):
            for full in (False, True):
                with self.subTest(bad=bad, full=full), TemporaryDirectory() as temp:
                    root = Path(temp)
                    jar, reviewed = self.setup_inputs(root, bad=bad)
                    dest = root / "packed.zip"
                    dest.write_bytes(b"working pack")
                    with patch.dict(stage.REVIEWED_VARIANT_RIGS["lobster"], reviewed):
                        with self.assertRaises(error):
                            stage.stage(jar, dest, root, all_assets=full)
                    self.assertEqual(dest.read_bytes(), b"working pack")


if __name__ == "__main__":
    unittest.main()
