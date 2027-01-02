"""Exercise packaged Moose texture references with small, synthetic inputs."""
import importlib.util
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile


spec = importlib.util.spec_from_file_location(
    "alexs_mobs_staging", Path(__file__).with_name("stage-alexs-mobs-assets.py")
)
staging = importlib.util.module_from_spec(spec)
spec.loader.exec_module(staging)


class MoosePack(unittest.TestCase):
    def make_inputs(self, root, missing=None):
        source = root / staging.SOURCE_MODELS
        source.mkdir(parents=True, exist_ok=True)
        jar = root / staging.RELEASE
        with ZipFile(jar, "w") as archive:
            def asset(name, value):
                archive.writestr(staging.PREFIX + name, value)
            asset("sounds.json", json.dumps({event: {"sounds": ["alexsmobs:fixture"]}
                                              for event in staging.SOUND_EVENTS}))
            asset("sounds/fixture.ogg", b"synthetic test marker")
            for name in staging.PORTAL_PARTICLE + staging.BANNER_TEXTURES:
                asset(name, b"{}" if name.endswith(".json") else b"synthetic test marker")
            for class_name, textures in staging.SOURCE_RIGS.values():
                (source / f"Model{class_name}.java").write_text(
                    f'public Model{class_name}() {{texWidth = 16; texHeight = 16; '
                    'root = new AdvancedModelBox(this, "root");}', encoding="utf-8")
                for name in textures:
                    if name != missing:
                        asset(f"textures/entity/{name}.png", name.encode())
        return jar

    def test_release_and_selected_packs_keep_both_base_and_snow_layers(self):
        for full in (False, True):
            with self.subTest(full=full), TemporaryDirectory() as tmp:
                root = Path(tmp)
                output = root / "staged.zip"
                staging.stage(self.make_inputs(root), output, root, all_assets=full)
                with ZipFile(output) as pack:
                    model = json.loads(pack.read(staging.PREFIX + "moddedmc/mob_models/moose.json"))
                    expected = ["moose", "moose_antlered", "moose_snowy", "moose_snowy_antlered"]
                    ids = ["alexsmobs:textures/entity/" + name + ".png" for name in expected]
                    self.assertEqual(model["textures"], ids)
                    self.assertEqual(model["variant_textures"], {"antlered": ids[1]})
                    self.assertEqual(model["overlay_textures"], {"snowy": ids[2], "snowy_antlered": ids[3]})
                    self.assertEqual(model["overlay_mode"], "cutout")
                    self.assertNotIn("baby_bone_scales", model)  # unreviewed supplied model
                    self.assertEqual(model["shadow_radius"], 0.8)
                    for name in expected:
                        path = staging.PREFIX + "textures/entity/" + name + ".png"
                        self.assertEqual(pack.namelist().count(path), 1)
                        self.assertEqual(pack.read(path), name.encode())

    def test_missing_antlered_snow_layer_does_not_replace_existing_output(self):
        for full in (False, True):
            with self.subTest(full=full), TemporaryDirectory() as tmp:
                root = Path(tmp)
                output = root / "staged.zip"
                output.write_bytes(b"keep this previously good package")
                with self.assertRaisesRegex(KeyError, "moose_snowy_antlered"):
                    staging.stage(self.make_inputs(root, "moose_snowy_antlered"), output,
                                  root, all_assets=full)
                self.assertEqual(output.read_bytes(), b"keep this previously good package")
