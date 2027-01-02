"""No release media or Java source is embedded in these tests."""

import copy
import json
import math
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

import alexs_mobs_aerial_rigs as aerial
import test_port_alexs_mobs_variant_rigs as existing

stage = existing.stage


class AerialRigs(unittest.TestCase):
    def test_registration_is_additive(self):
        self.assertEqual(len(aerial.AERIAL_RIGS), 12)
        self.assertIn("moose", stage.REVIEWED_SOURCE_RIGS)
        self.assertIn("lobster", stage.REVIEWED_VARIANT_RIGS)
        for name in aerial.AERIAL_RIGS:
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[name], aerial.AERIAL_RIGS[name])
            self.assertIs(stage.REVIEWED_VARIANT_RIGS[name], aerial.AERIAL_RIGS[name])
        source = {"fly": {}}
        variants = {"existing": {}}
        with self.assertRaises(ValueError):
            aerial.register(source, variants, {})
        self.assertEqual(variants, {"existing": {}})

    def test_external_identity_manifest(self):
        for kind, spec in aerial.AERIAL_RIGS.items():
            with self.subTest(kind=kind):
                for digest in (spec["model"], spec["renderer"]):
                    self.assertRegex(digest, r"^[a-f0-9]{40}$")
                for _, stem, digest in spec["textures"]:
                    self.assertRegex(stem, r"^[a-z0-9_]+(?:/[a-z0-9_]+)*$")
                    self.assertRegex(digest, r"^[a-f0-9]{40}$")

    def test_source_equations(self):
        d = {"keyframes": {}}
        aerial.fly(d, "")
        airborne = d["keyframes"]["fly"]
        for t in (1, 7, 13, 31, 45):
            rows = airborne[t-1]["transforms"]
            self.assertAlmostEqual(rows[0]["value"][2], -(.8*math.cos(1.82*t)+.2))
            self.assertAlmostEqual(rows[1]["value"][2], .8*math.cos(1.82*t)+.2)
            self.assertAlmostEqual(rows[2]["value"][0], .16*math.cos(.28*t+1)+.2)
        self.assertEqual(d["loop_poses"], ["fly"])
        self.assertEqual(d["hold_final_poses"], ["rest"])

    def test_static_keyframe_expansion(self):
        body = (
            "animator.startKeyframe(5);"
            "animator.rotate(head, Maths.rad(20), 0, 0);"
            "animator.endKeyframe();"
            "animator.setStaticKeyframe(3);"
        )
        # Emu has exactly five reviewed static holds.
        text = aerial.normalize("emu", body * 5)
        self.assertEqual(text.count("animator.startKeyframe(3);"), 5)
        self.assertEqual(text.count("animator.rotate(head,"), 10)
        with self.assertRaises(ValueError):
            aerial.normalize("emu", body)

    def test_unknown_progress_alias_fails(self):
        with self.assertRaises(ValueError):
            aerial.progress("not a Java model", {"flyProgress"})

    def test_corrupt_joint_and_duplicate_channels_rejected(self):
        spec = aerial.AERIAL_RIGS["fly"]
        d = {
            "parts": [
                {"name": "root", "cubes": []},
                *[
                    {"name": n, "parent": "root", "cubes": [{}]}
                    for n in ("body", "mouth", "legs", "left_wing", "right_wing")
                ],
            ],
            "textures": ["alexsmobs:textures/entity/fly.png"],
            "keyframes": {},
        }
        aerial.fly(d, "")
        aerial.validate("fly", d)
        broken = copy.deepcopy(d)
        broken["cycles"].append(broken["cycles"][0])
        with self.assertRaises(ValueError):
            aerial.validate("fly", broken)
        broken = copy.deepcopy(d)
        broken["keyframes"]["fly"][0]["transforms"][0]["part"] = "missing"
        with self.assertRaises(ValueError):
            aerial.validate("fly", broken)
        self.assertEqual(spec["shape"], (6, 5))

    @unittest.skipUnless(os.environ.get("ALEX_AERIAL_SOURCE"), "authorized source checkout")
    def test_real_source_only_and_tamper(self):
        root = Path(os.environ["ALEX_AERIAL_SOURCE"]).resolve(strict=True)
        with TemporaryDirectory() as tmp:
            for kind, spec in aerial.AERIAL_RIGS.items():
                with self.subTest(kind=kind):
                    out = Path(tmp) / f"{kind}.zip"
                    stage.stage_source_rig(root, out, kind)
                    descriptor = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                    expected = {
                        stage.PREFIX + f"textures/entity/{stem}.png"
                        for _, stem, _ in spec["textures"]
                    } | {descriptor}
                    with ZipFile(out) as archive:
                        self.assertEqual(set(archive.namelist()), expected)
                        self.assertEqual(len(archive.namelist()), len(expected))
                        data = json.loads(archive.read(descriptor))
                        aerial.validate(kind, data)
                        for _, stem, digest in spec["textures"]:
                            name = stage.PREFIX + f"textures/entity/{stem}.png"
                            self.assertEqual(stage.git_blob_id(archive.read(name)), digest)
                    before = out.read_bytes()
                    original = spec["renderer"]
                    try:
                        spec["renderer"] = "0" * 40
                        with self.assertRaises(ValueError):
                            stage.stage_source_rig(root, out, kind)
                    finally:
                        spec["renderer"] = original
                    self.assertEqual(out.read_bytes(), before)


if __name__ == "__main__":
    unittest.main()
