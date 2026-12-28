"""Ground-rig importer regressions and optional pinned-source acceptance."""
import json
import math
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

import test_port_alexs_mobs_variant_rigs as fixture
from alexs_mobs_ground_rigs import GROUND_RIGS, COUNTS, _product

stage = fixture.stage


class GroundRigs(unittest.TestCase):
    def test_reviewed_registration_and_selector_roles(self):
        self.assertEqual(set(GROUND_RIGS), set(COUNTS))
        for kind, rig in GROUND_RIGS.items():
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[kind], rig)
            self.assertIs(stage.REVIEWED_VARIANT_RIGS[kind], rig)
            roles = [row[0] for row in rig["textures"]]
            self.assertEqual(len(roles), len(set(roles)))
            for digest in [rig["model"], rig["renderer"],
                           *(row[2] for row in rig["textures"])]:
                self.assertRegex(digest, r"^[0-9a-f]{40}$")
        self.assertEqual([t[0] for t in GROUND_RIGS["toucan"]["textures"]],
                         ["0", "1", "2", "3", "gold", "sam"])
        self.assertEqual([t[0] for t in GROUND_RIGS["rocky_roller"]["textures"]],
                         ["base", "angry", "rolling"])

    def test_constant_products_cannot_execute_expressions(self):
        self.assertAlmostEqual(_product("walkDegree * -1.1F", {"walkDegree": .8}), -.88)
        for bad in ("ageInTicks", "Math.sin(0)", "0/0", "1+2", "Infinity"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                _product(bad, {})

    def test_static_keyframe_holds_previous_transform(self):
        prefix = ("public void animate(X entity) {"
                  "animator.setAnimation(X.ANIMATION_LAUNCH);")
        hold = "animator.setStaticKeyframe(5);"
        with self.assertRaises(ValueError):
            stage.keyframes(prefix + hold + "}", {})
        frames = stage.keyframes(
            prefix + "animator.startKeyframe(5);"
            "animator.rotate(body, Maths.rad(30), 0, 0);"
            "animator.endKeyframe();" + hold +
            "animator.resetKeyframe(5);}", {"body": {}})["launch"]
        self.assertEqual(frames[0]["transforms"], frames[1]["transforms"])
        self.assertAlmostEqual(frames[1]["transforms"][0]["value"][0], math.pi / 6)
        self.assertEqual(frames[2]["transforms"], [])

    def test_original_source_packs(self):
        source = Path(os.environ.get(
            "ALEXS_MOBS_SOURCE",
            Path(__file__).resolve().parents[1] / "cache/alexs-mobs-1.22.9-src"))
        if not source.is_dir():
            self.skipTest("requires authorized pinned 1.22.9 source checkout")
        sizes = {
            "straddler": (9, 8), "stradpole": (5, 4),
            "cockroach": (14, 13), "crow": (9, 8),
            "toucan": (11, 10), "rocky_roller": (14, 19),
            "maned_wolf": (14, 13), "skunk": (8, 9),
        }
        with TemporaryDirectory() as directory:
            for kind, rig in GROUND_RIGS.items():
                with self.subTest(kind=kind):
                    output = Path(directory) / (kind + ".zip")
                    stage.stage_source_rig(source, output, kind)
                    model = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                    with ZipFile(output) as archive:
                        expected = {model}
                        data = json.loads(archive.read(model))
                        self.assertEqual(data["scale"], rig["scale"])
                        self.assertEqual(data["shadow_radius"], rig["shadow"])
                        self.assertEqual(
                            (len(data["parts"]), sum(len(p["cubes"]) for p in data["parts"])),
                            sizes[kind])
                        names = {part["name"] for part in data["parts"]}
                        channels = set()
                        for row in data["cycles"]:
                            self.assertIn(row["part"], names)
                            key = row["part"], row["axis"], row["clock"]
                            self.assertNotIn(key, channels)
                            channels.add(key)
                        self.assertEqual(
                            tuple(sum(k[2] == clock for k in channels)
                                  for clock in ("entity", "stride")), COUNTS[kind])
                        for label, stem, digest in rig["textures"]:
                            path = stage.PREFIX + "textures/entity/" + stem + ".png"
                            expected.add(path)
                            self.assertEqual(stage.git_blob_id(archive.read(path)), digest)
                            self.assertEqual(data["variant_textures"][label],
                                             "alexsmobs:textures/entity/" + stem + ".png")
                        self.assertEqual(set(archive.namelist()), expected)
                        self.assertEqual(len(archive.namelist()), len(expected))
                        if kind == "straddler":
                            frames = data["keyframes"]["launch"]
                            self.assertEqual(sum(f["ticks"] for f in frames), 30)
                            self.assertEqual(frames[0]["transforms"], frames[1]["transforms"])
                        if kind == "cockroach":
                            self.assertIn("head", data["variant_hidden"]["headless"])
                            self.assertIn("left_wing", data["variant_hidden"]["baby"])
                        if kind == "maned_wolf":
                            right = next(r for r in data["cycles"]
                                         if r["part"] == "right_arm" and r["axis"] == "pitch")
                            self.assertTrue(right["inverted"])
                            self.assertAlmostEqual(right["amplitude"], .88)


if __name__ == "__main__":
    unittest.main()
