"""Cave rig regression tests. Set ALEXSMOBS_SOURCE to the 1.22.9 checkout."""

import importlib.util
import io
import json
import os
from pathlib import Path
import shutil
import tempfile
import unittest
from zipfile import ZipFile

from alexs_mobs_cave_rigs import (
    CAVE_RIGS, JAVA_ROOT, PREFIX, TEXTURE_PINS, _leg_cycles, _path, stage_cave_rigs,
)


def stager():
    path = Path(__file__).with_name("stage-alexs-mobs-assets.py")
    spec = importlib.util.spec_from_file_location("alexs_mobs_cave_stager", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CaveMotionTests(unittest.TestCase):
    def test_segment_phasing_and_inversion(self):
        first = _leg_cycles("", False, 1)
        second = _leg_cycles("", False, 2)
        self.assertEqual(len(first), 8)
        self.assertAlmostEqual(second[0]["phase"] - first[0]["phase"], 1.57079632679)
        self.assertTrue(first[0]["inverted"])
        self.assertFalse(first[4]["inverted"])
        self.assertEqual(first[1]["axis"], "roll")
        self.assertEqual(first[1]["amplitude"], 0.425)
        self.assertEqual(len(_leg_cycles("", True, 1)), 12)

    def test_owned_kinds(self):
        self.assertEqual(set(CAVE_RIGS), {
            "centipede_head", "centipede_body", "centipede_tail", "skreecher",
            "underminer", "murmur", "murmur_head",
        })


@unittest.skipUnless(os.environ.get("ALEXSMOBS_SOURCE"), "requires original 1.22.9 checkout")
class CaveReleaseTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(os.environ["ALEXSMOBS_SOURCE"]).resolve(strict=True)
        cls.stage = stager()
        cls.tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.tmp.cleanup)
        cls.models = {}
        for kind, (_, stems) in CAVE_RIGS.items():
            out = Path(cls.tmp.name) / (kind + ".zip")
            cls.stage.stage_source_rig(cls.root, out, kind)
            with ZipFile(out) as archive:
                target = PREFIX + f"moddedmc/mob_models/{kind}.json"
                expected = {target, *(_path(stem) for stem in stems)}
                if set(archive.namelist()) != expected or len(archive.namelist()) != len(expected):
                    raise AssertionError(f"unexpected source-only members for {kind}")
                cls.models[kind] = json.loads(archive.read(target))
                for stem in stems:
                    raw = archive.read(_path(stem))
                    if cls.stage.git_blob_id(raw) != TEXTURE_PINS[stem]:
                        raise AssertionError(f"wrong release PNG for {stem}")

    def test_geometry(self):
        def bones(kind):
            return {p["name"]: p for p in self.models[kind]["parts"]}

        head = bones("centipede_head")
        self.assertEqual(head["head"]["cubes"][0]["size"], [14, 7, 13])
        self.assertEqual(head["fangs"]["pivot"][2], -6.2)
        self.assertEqual(head["segment7_body"]["parent"], "segment7_root")
        self.assertAlmostEqual(head["segment7_root"]["pivot"][2], 21 + 7 * 14.4)
        self.assertEqual(len(bones("centipede_body")), 10)
        self.assertEqual(len(bones("centipede_tail")), 14)
        self.assertEqual(bones("skreecher")["leftHand"]["parent"], "leftArm")
        self.assertEqual(bones("skreecher")["leftLeg"]["cubes"][0]["size"][0], 0)
        self.assertEqual(bones("underminer")["helmet"]["parent"], "head")
        self.assertEqual(bones("underminer")["miner_head"]["cubes"][0]["size"], [16] * 3)
        self.assertEqual(bones("murmur")["arms"]["rotation"][0], 0.4363)
        self.assertEqual(bones("murmur_head")["link_neck"]["cubes"][0]["size"], [4, 16, 4])
        self.assertEqual(bones("murmur_head")["backHair"]["parent"], "head")

    def test_materials_and_variants(self):
        m = self.models
        self.assertEqual(m["centipede_head"]["materials"]["eyes"]["mode"], "emissive")
        self.assertNotIn("materials", m["centipede_body"])
        self.assertEqual(m["centipede_head"]["variant_hidden"]["segments_5"],
                         ["segment5_root", "segment6_root", "segment7_root"])
        self.assertEqual(m["centipede_head"]["variant_hidden"]["segments_8"], [])
        self.assertEqual(m["skreecher"]["materials"]["glow"]["texture"],
                         "alexsmobs:textures/entity/skreecher_glow.png")
        self.assertEqual(m["underminer"]["variant_hidden"]["dwarf"], ["miner_root"])
        self.assertEqual(m["underminer"]["variant_hidden"]["herobrine"], ["body"])
        for variant, stem in (("dwarf", "underminer_dwarf"), ("miner", "underminer_0"),
                              ("herobrine", "underminer_1")):
            self.assertEqual(m["underminer"]["variant_textures"][variant],
                             f"alexsmobs:textures/entity/{stem}.png")
        for kind in ("murmur", "murmur_head"):
            self.assertEqual(m[kind]["variant_textures"]["angry"],
                             "alexsmobs:textures/entity/murmur_angry.png")
        self.assertEqual(m["murmur"]["variant_hidden"]["linked"], ["fake_root", "short_root"])

    def test_motion_and_shadows(self):
        radii = {
            "centipede_head": 0.5, "centipede_body": 0.5, "centipede_tail": 0.5,
            "skreecher": 0.35, "underminer": 0.54, "murmur": 0.5, "murmur_head": 0.3,
        }
        for kind, data in self.models.items():
            self.assertEqual(data["shadow_radius"], radii[kind])
            self.assertEqual(data["scale"] if "scale" in data else 1,
                             0.925 if kind == "underminer" else
                             0.85 if kind.startswith("murmur") else 1)
            names = {part["name"] for part in data["parts"]}
            channels = {(c["part"], c["axis"], c["clock"]) for c in data["cycles"]}
            self.assertEqual(len(channels), len(data["cycles"]))
            self.assertLessEqual(len(channels), 64)
            self.assertTrue(channels)
            self.assertTrue(all(row[0] in names for row in channels))
        self.assertEqual(self.models["skreecher"]["loop_poses"], ["clap"])
        self.assertEqual(len(self.models["skreecher"]["keyframes"]["clap"]), 8)
        self.assertEqual(self.models["murmur"]["cycles"][0]["axis"], "bounce_y")

    def test_shared_textures_in_archive_modes(self):
        source_bytes = io.BytesIO()
        with ZipFile(source_bytes, "w") as release:
            for stem in TEXTURE_PINS:
                path = _path(stem)
                release.writestr(path, (self.root / "src/main/resources" / path).read_bytes())
        for full in (False, True):
            result = io.BytesIO()
            with ZipFile(source_bytes) as source, ZipFile(result, "w") as output:
                if full:
                    for path in source.namelist():
                        output.writestr(path, source.read(path))
                stage_cave_rigs(source, output, set(source.namelist()), self.root, full,
                                self.stage.model_data, self.stage.checked_java,
                                self.stage.git_blob_id, self.stage.read_asset)
            with ZipFile(result) as archive:
                self.assertEqual(len(archive.namelist()), len(set(archive.namelist())))
                self.assertEqual(len(archive.namelist()), len(CAVE_RIGS) + len(TEXTURE_PINS))

    def test_wrong_source_or_texture_preserves_destination(self):
        small = Path(self.tmp.name) / "damaged"
        java, stems = CAVE_RIGS["skreecher"]
        paths = [JAVA_ROOT / role for role in java] + [
            Path("src/main/resources") / _path(stem) for stem in stems
        ]
        for role in paths:
            dest = small / role
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(self.root / role, dest)
        output = Path(self.tmp.name) / "protected.zip"
        output.write_bytes(b"original")
        for role in (paths[0], paths[-1]):
            dest = small / role
            original = dest.read_bytes()
            dest.write_bytes(original + b"x")
            with self.assertRaises(ValueError):
                self.stage.stage_source_rig(small, output, "skreecher")
            self.assertEqual(output.read_bytes(), b"original")
            dest.write_bytes(original)


if __name__ == "__main__":
    unittest.main()
