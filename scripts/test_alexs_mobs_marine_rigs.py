"""Marine rig metadata tests and optional verified-source extraction tests."""

import importlib.util
import json
import os
from pathlib import Path
import shutil
import sys
import tempfile
import unittest
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import alexs_mobs_marine_rigs as marine

spec = importlib.util.spec_from_file_location(
    "alexs_mobs_marine_stage", HERE / "stage-alexs-mobs-assets.py"
)
stage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(stage)


class MarineMetadata(unittest.TestCase):
    def test_registry_is_additive(self):
        self.assertEqual(len(marine.RIGS), 8)
        for key, rig in marine.RIGS.items():
            self.assertEqual(stage.REVIEWED_SOURCE_RIGS[key], rig)
            self.assertEqual(stage.REVIEWED_VARIANT_RIGS[key], rig)
            self.assertTrue(0 < rig["shadow"] <= 32)
            self.assertTrue(0 < rig["scale"] <= 16)
            labels = {item[0] for item in rig["textures"]}
            self.assertTrue(set(marine.TEXTURES.get(key, ())) <= labels)
            self.assertTrue(set(marine.OVERLAYS.get(key, ())) <= labels)
        self.assertIn("lobster", stage.REVIEWED_VARIANT_RIGS)
        self.assertIn("moose", stage.REVIEWED_SOURCE_RIGS)

    def test_missing_motion_joints_fail_closed(self):
        for kind in marine.RIGS:
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                marine.cycles(kind, set())

    def test_unknown_mungus_constructor_rejected(self):
        with self.assertRaises(ValueError):
            list(marine.prepare("mungus", "", HERE / "RenderMungus.java",
                                stage.checked_java))

    def test_release_layers_pinned(self):
        self.assertEqual(
            set(marine.RIGS["seal"]["layers"]), {"LayerSealItem"}
        )
        self.assertEqual(
            set(marine.RIGS["cachalot_whale"]["layers"]),
            {"LayerCachalotWhaleCapturedSquid"},
        )


@unittest.skipUnless(os.environ.get("ALEXS_MOBS_SOURCE"),
                     "set ALEXS_MOBS_SOURCE to the private 1.22.9 checkout")
class MarineOriginals(unittest.TestCase):
    def setUp(self):
        self.source = Path(os.environ["ALEXS_MOBS_SOURCE"]).resolve(strict=True)

    def test_all_reviewed_originals(self):
        with tempfile.TemporaryDirectory() as directory:
            for kind, rig in marine.RIGS.items():
                with self.subTest(kind=kind):
                    output = Path(directory) / (kind + ".zip")
                    stage.stage_source_rig(self.source, output, kind)
                    with ZipFile(output) as archive:
                        paths = archive.namelist()
                        self.assertEqual(len(paths), len(set(paths)))
                        descriptor = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                        data = json.loads(archive.read(descriptor))
                        self.assertEqual(
                            (len(data["parts"]), sum(len(p["cubes"]) for p in data["parts"])),
                            rig["geometry"],
                        )
                        self.assertEqual(data["shadow_radius"], rig["shadow"])
                        self.assertEqual(data["scale"], rig["scale"])
                        self.assertTrue(0 < len(data["cycles"]) <= 64)
                        names = {p["name"] for p in data["parts"]}
                        channels = set()
                        for row in data["cycles"]:
                            self.assertIn(row["part"], names)
                            channel = row["part"], row["axis"], row["clock"]
                            self.assertNotIn(channel, channels)
                            channels.add(channel)
                        self.assertTrue(set(data.get("baby_bone_scales", {})) <= names)
                        for _, stem, digest in rig["textures"]:
                            raw = archive.read(stage.PREFIX + "textures/entity/" + stem + ".png")
                            self.assertEqual(stage.git_blob_id(raw), digest)
                        if kind == "orca":
                            self.assertEqual(
                                [f["ticks"] for f in data["keyframes"]["tailswing"]],
                                [5, 3, 12],
                            )
                            self.assertEqual(
                                data["keyframes"]["tailswing"][0]["transforms"],
                                data["keyframes"]["tailswing"][1]["transforms"],
                            )
                        if kind == "giant_squid":
                            self.assertEqual(
                                data["variant_textures"]["blue_depressurized"],
                                data["variant_textures"]["blue"],
                            )
                        if kind == "seal":
                            self.assertIn("arctic_baby", data["variant_textures"])
                            self.assertIn("crying", data["overlay_textures"])
                            self.assertNotIn("crying", data["variant_textures"])

    def test_changed_input_roles_rejected_without_replacing_output(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            rig = marine.RIGS["seal"]
            model = stage.SOURCE_MODELS / "ModelSeal.java"
            renderer = stage.SOURCE_MODELS.parent / "render" / "RenderSeal.java"
            layer = renderer.parent / "layer" / "LayerSealItem.java"
            originals = [model, renderer, layer]
            originals.extend(
                Path("src/main/resources") / stage.PREFIX / "textures/entity" / (stem + ".png")
                for _, stem, _ in rig["textures"]
            )
            for relative in originals:
                destination = work / relative
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(self.source / relative, destination)
            output = work / "result.zip"
            output.write_bytes(b"unchanged")
            for relative in (model, renderer, layer, originals[-1]):
                with self.subTest(path=str(relative)):
                    path = work / relative
                    original = path.read_bytes()
                    path.write_bytes(original + b"x")
                    try:
                        with self.assertRaises(ValueError):
                            stage.stage_source_rig(work, output, "seal")
                        self.assertEqual(output.read_bytes(), b"unchanged")
                    finally:
                        path.write_bytes(original)


if __name__ == "__main__":
    unittest.main()
