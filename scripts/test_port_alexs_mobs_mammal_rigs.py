"""Synthetic regression tests and optional exact-source integration checks."""

from copy import deepcopy
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import alexs_mobs_mammal_rigs as mammals
import check_alex_mammal_motion as observations
import test_port_alexs_mobs_coats as common

stage = common.staging


class MammalRigs(unittest.TestCase):
    def test_pins_are_complete_and_disjoint(self):
        self.assertEqual(set(mammals.PROFILES), set(observations.KINDS))
        self.assertFalse(mammals.PROFILES.keys() & stage.SOURCE_RIGS.keys())
        self.assertFalse(mammals.PROFILES.keys() & stage.REVIEWED_VARIANT_RIGS.keys())
        pins = [mammals.CALF_MODEL]
        stems = []
        for kind, rig in mammals.PROFILES.items():
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[kind], rig)
            self.assertEqual(rig["textures"][0][0], "base")
            pins.extend((rig["model"], rig["renderer"]))
            pins.extend(row[2] for row in rig["textures"])
            stems.extend(row[1] for row in rig["textures"])
        for digest in pins:
            self.assertRegex(digest, r"^[0-9a-f]{40}$")
        self.assertEqual(len(pins), len(set(pins)))
        self.assertEqual(len(stems), len(set(stems)))

    def test_numeric_language_rejects_code_and_nonfinite_input(self):
        self.assertAlmostEqual(mammals._literal("-degree * .3F", {"degree": .8}), -.24)
        for token in ("NaN", "Infinity", "x()", "a+b", "1/2", "__import__('os')"):
            with self.subTest(token=token), self.assertRaises(ValueError):
                mammals._literal(token, {})

    def test_static_endpoint_is_preserved_and_unknown_boundaries_fail(self):
        sample = (
            "animator.startKeyframe(5); animator.rotate(head, 0, 1, 0);"
            "animator.endKeyframe(); animator.setStaticKeyframe(2);"
        )
        result = mammals.normalize(sample, "Kangaroo")
        self.assertEqual(result.count("animator.rotate(head, 0, 1, 0);"), 2)
        self.assertIn("animator.startKeyframe(2);", result)
        with self.assertRaises(ValueError):
            mammals.normalize(sample + sample, "Kangaroo")

    def test_motion_preserves_signed_bias_and_rejects_unknown_bones(self):
        sample = (
            "float idleSpeed = 0.1F;\n"
            "this.flap(ear, idleSpeed, -0.15F, false, 1F, -0.1F, ageInTicks, 1);"
        )
        with patch.dict(mammals.MOTION_LINES, {"Synthetic": (2,)}):
            channel, = mammals.motion(sample, "Synthetic", [{"name": "ear"}])
            self.assertTrue(channel["inverted"])
            self.assertAlmostEqual(channel["amplitude"], .15)
            self.assertAlmostEqual(channel["bias"], .1)
            with self.assertRaises(ValueError):
                mammals.motion(sample, "Synthetic", [{"name": "other"}])
        with patch.dict(mammals.MOTION_LINES, {"Synthetic": (2, 2)}):
            with self.assertRaises(ValueError):
                mammals.motion(sample, "Synthetic", [{"name": "ear"}])

    def test_separate_calf_preserves_uv_geometry_and_animation_dimensions(self):
        adult = {"texture_size": [128, 128], "cycles": [], "parts": [], "keyframes": {}}
        calf = {
            "texture_size": [64, 64],
            "parts": [
                {"name": "root", "pivot": [0, 24, 0], "cubes": []},
                {"name": "body", "parent": "root", "pivot": [0, -8, 1],
                 "cubes": [{"uv": [5, 2], "origin": [-2, 0, 1],
                            "size": [4, 3, 2], "inflate": .25}]},
            ],
            "cycles": [{"axis": "bounce_y", "part": "body", "amplitude": .7}],
            "keyframes": {"eat": [{"ticks": 5, "transforms": [
                {"operation": "move", "part": "body", "value": [0, 1, 2]}]}]},
        }
        mammals.combine_calf(adult, deepcopy(calf))
        root, body = adult["parts"]
        self.assertEqual(root["pivot"], [0, 24, 0])
        self.assertEqual(body["parent"], "calf_root")
        self.assertEqual(body["pivot"], [0, -16, 2])
        self.assertEqual(body["cubes"][0]["uv"], [10, 4])
        self.assertEqual(body["cubes"][0]["size"], [8, 6, 4])
        self.assertEqual(body["cubes"][0]["inflate"], .5)
        self.assertEqual(adult["baby_bone_scales"]["calf_root"], [.5] * 3)
        self.assertEqual(adult["variant_hidden"]["calf"], ["root"])
        self.assertEqual(adult["variant_hidden"]["sheared"], ["calf_root"])
        self.assertEqual(adult["cycles"][0]["amplitude"], 1.4)
        self.assertEqual(adult["keyframes"]["calf_eat"][0]["transforms"][0]["value"], [0, 2, 4])

    def test_staging_is_atomic_and_rejects_every_changed_role(self):
        with TemporaryDirectory() as temp:
            base = Path(temp)
            root = base / "release"
            models = root / stage.SOURCE_MODELS
            renders = models.parent / "render"
            models.mkdir(parents=True)
            renders.mkdir()
            model = models / "ModelBison.java"
            renderer = renders / "RenderBison.java"
            calf = models / "ModelBisonBaby.java"
            model.write_bytes(b"synthetic adult\n")
            renderer.write_bytes(b"synthetic renderer\n")
            calf.write_bytes(b"synthetic calf\n")
            roles = []
            files = [model, renderer, calf]
            for label, stem, _ in mammals.PROFILES["bison"]["textures"]:
                path = root / "src/main/resources" / stage.PREFIX / f"textures/entity/{stem}.png"
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(("synthetic " + stem).encode())
                roles.append((label, stem, stage.git_blob_id(path.read_bytes())))
                files.append(path)
            out = base / "private.zip"
            rig = {
                "model": stage.git_blob_id(model.read_bytes()),
                "renderer": stage.git_blob_id(renderer.read_bytes()),
                "textures": tuple(roles),
            }
            with patch.dict(mammals.PROFILES["bison"], rig), \
                    patch.object(mammals, "CALF_MODEL", stage.git_blob_id(calf.read_bytes())), \
                    patch.object(mammals, "descriptor", return_value={"synthetic": True}):
                stage.stage_source_rig(root, out, "bison")
                good = out.read_bytes()
                with ZipFile(out) as archive:
                    self.assertEqual(len(archive.namelist()), 6)
                for path in files:
                    with self.subTest(path=path.name):
                        before = path.read_bytes()
                        path.write_bytes(before + b"changed")
                        with self.assertRaises(ValueError):
                            stage.stage_source_rig(root, out, "bison")
                        self.assertEqual(out.read_bytes(), good)
                        path.write_bytes(before)
                        with self.assertRaises(ValueError):
                            stage.stage_source_rig(root, path, "bison")
                        self.assertEqual(path.read_bytes(), before)
                calf.unlink()
                with self.assertRaises(OSError):
                    stage.stage_source_rig(root, out, "bison")
                self.assertEqual(out.read_bytes(), good)
                self.assertEqual(list(base.glob("private.zip.*")), [])

    def test_partial_archive_species_rejects_instead_of_skipping(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            jar = common.MoosePack().make_inputs(root)
            with ZipFile(jar, "a") as archive:
                archive.writestr(stage.PREFIX + "textures/entity/bison.png", b"unverified")
            out = root / "existing.zip"
            out.write_bytes(b"previously working")
            with self.assertRaises((OSError, ValueError, KeyError)):
                stage.stage(jar, out, root)
            self.assertEqual(out.read_bytes(), b"previously working")

    def test_receipt_checker_requires_actual_stationary_and_moving_frames(self):
        import math
        import uuid
        actor = str(uuid.UUID(int=38000))
        steps = []
        for age, amount in ((10, 0.), (20, 0.), (25, .6)):
            angle = .7 * math.cos(.7 * age) * amount
            steps.append({"result": {
                "entity": actor, "custom": True, "visible": True,
                "renderer": "alexsmobs:grizzly_bear", "pose": "idle",
                "entity_age": age, "stride_phase": age, "stride_amount": amount,
                "part_pose.left_leg": [0, 0, 0, angle, 0, 0, 1, 1, 1],
            }})
        report = {"status": "PASS", "steps": steps}
        self.assertEqual(observations.check(report, "grizzly_bear"), 3)
        steps[-1]["result"]["part_pose.left_leg"][3] += .2
        with self.assertRaises(ValueError):
            observations.check(report, "grizzly_bear")
        with self.assertRaises(ValueError):
            observations.check({"status": "FAIL", "steps": steps}, "grizzly_bear")

    @unittest.skipUnless(os.environ.get("ALEXSMOBS_RELEASE_SOURCE"), "private release source absent")
    def test_actual_pinned_release_through_original_extractor(self):
        root = Path(os.environ["ALEXSMOBS_RELEASE_SOURCE"])
        with TemporaryDirectory() as temp:
            for kind, profile in mammals.PROFILES.items():
                with self.subTest(kind=kind):
                    output = Path(temp) / (kind + ".zip")
                    stage.stage_source_rig(root, output, kind)
                    with ZipFile(output) as pack:
                        target = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                        data = json.loads(pack.read(target))
                        self.assertEqual(len(pack.namelist()), 1 + len(profile["textures"]))
                        self.assertEqual(len(data["parts"]),
                                         profile["parts"] + (11 if kind == "bison" else 0))
                        self.assertEqual(data["shadow_radius"], profile["shadow"])
                        self.assertTrue(data["keyframes"])
                        self.assertTrue(data["cycles"])
                        self.assertTrue(data["baby_bone_scales"])
                        names = {part["name"] for part in data["parts"]}
                        for channel in data["cycles"]:
                            self.assertIn(channel["part"], names)
                        for _, stem, digest in profile["textures"]:
                            path = stage.PREFIX + f"textures/entity/{stem}.png"
                            self.assertEqual(stage.git_blob_id(pack.read(path)), digest)
                        if kind == "bison":
                            self.assertIn("calf_head", names)
                            self.assertIn("calf_eat", data["keyframes"])
                        if kind == "elephant":
                            self.assertEqual(data["baby_bone_scales"]["trunk1"], [.75] * 3)
                        if kind == "kangaroo":
                            self.assertEqual({c["clock"] for c in data["cycles"]}, {"entity"})
                        else:
                            self.assertIn("stride", {c["clock"] for c in data["cycles"]})


if __name__ == "__main__":
    unittest.main()
