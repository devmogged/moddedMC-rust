"""Synthetic checks plus explicit, optional verification of private release inputs."""
import json
import sys
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZipFile

import alexs_mobs_aquatic_rigs as water
from test_port_alexs_mobs_coats import staging as stage


class AquaticRigs(unittest.TestCase):
    def test_manifest_admission_and_exact_roles(self):
        for kind, rig in water.AQUATIC_RIGS.items():
            self.assertIs(stage.REVIEWED_SOURCE_RIGS[kind], rig)
            self.assertIs(stage.REVIEWED_VARIANT_RIGS[kind], rig)
            hashes = [rig["model"], rig["renderer"]]
            hashes.extend(row[2] for row in rig["textures"])
            hashes.extend(row[2] for row in rig.get("additional_models", ()))
            for digest in hashes:
                self.assertRegex(digest, "^[0-9a-f]{40}$")
        self.assertEqual(
            [r[0] for r in water.AQUATIC_RIGS["catfish"]["textures"]],
            ["small", "medium", "large", "small_spit", "medium_spit", "large_spit"])
        self.assertEqual(water.AQUATIC_RIGS["catfish"]["renderer_class"], "Catfish")
        self.assertEqual(water.AQUATIC_RIGS["blobfish"]["textures"][0][1], "blobfish")

    def test_signed_degree_preserves_bias_and_rejects_unknown_bones(self):
        source = """public void setupAnim() {
        float swimDegree = 0.75F;
        this.flap(this.fin, 0.8F, -swimDegree, true, 3, 0.1F, limbSwing, limbSwingAmount);
        this.flap(this.fin, 0.8F, swimDegree, true, 3, 0.1F, ageInTicks, landProgress * 0.2F);
        }"""
        rows = water.direct_cycles(source, [{"name": "fin"}])
        self.assertEqual(len(rows), 1)
        self.assertEqual(rows[0], dict(part="fin", axis="roll", clock="stride",
                                       frequency=0.8, amplitude=0.75, phase=3.0,
                                       bias=-0.1, inverted=False))
        with self.assertRaises(ValueError):
            water.direct_cycles(source, [])
        with self.assertRaises(ValueError):
            water.direct_cycles(source.replace("-swimDegree", "unreviewed"),
                                [{"name": "fin"}])

    def test_static_hold_repeats_previous_transform(self):
        source = """public void animate() {
        animator.update(entity);
        animator.setAnimation(EntityTest.ANIMATION_STAB);
        animator.startKeyframe(3);
        animator.move(body, 0, 0, 2);
        animator.endKeyframe();
        animator.setStaticKeyframe(2);
        animator.resetKeyframe(3);
        }"""
        frames = stage.keyframes(water.aquatic_source("skelewag", source),
                                 {"body": {}})["stab"]
        self.assertEqual([row["ticks"] for row in frames], [3, 2, 3])
        self.assertEqual(frames[0]["transforms"], frames[1]["transforms"])
        self.assertFalse(frames[2]["transforms"])

    def test_composite_uvs_dimensions_and_exclusive_roots(self):
        def shape(size):
            return dict(texture_size=[size, size], keyframes={}, cycles=[], parts=[
                dict(name="root", pivot=[0, 24, 0], cubes=[]),
                dict(name="body", parent="root", pivot=[1, -2, 3], cubes=[
                    dict(uv=[2, 3], origin=[-1, 0, 0], size=[1, 2, 3], inflate=0.1)
                ])
            ])
        small = shape(32)
        small["variant_textures"] = dict(small="a", large="b", small_spit="c")
        water.combine_shapes(small, [("small", small), ("large", shape(64))],
                             ("swim", "spit"))
        self.assertEqual(small["texture_size"], [64, 64])
        self.assertEqual(small["parts"][0]["pivot"], [0, 24, 0])
        self.assertEqual(small["parts"][1]["pivot"], [2, -4, 6])
        self.assertEqual(small["parts"][1]["cubes"][0]["uv"], [4, 6])
        self.assertEqual(small["parts"][1]["cubes"][0]["size"], [2, 4, 6])
        self.assertEqual(small["variant_hidden"]["small_spit"], ["large_root"])
        self.assertEqual(small["variant_hidden"]["large"], ["small_root"])
        self.assertEqual(small["loop_poses"], ["swim", "spit"])
        for pose in small["loop_poses"]:
            correction = small["keyframes"][pose][0]["transforms"][0]
            self.assertEqual(correction["part"], "small_root")
            self.assertEqual(correction["value"], [0.5] * 3)


def verify_release(root):
    """Explicit private source check. Fail on any missing or changed input."""
    expected = {
        "cosmic_cod": (7, 7, 7), "triops": (10, 11, 11),
        "devils_hole_pupfish": (7, 6, 6), "flying_fish": (8, 9, 4),
        "frilled_shark": (10, 11, 5), "skelewag": (8, 19, 5),
        "sea_bear": (11, 15, 15), "blobfish": (14, 12, 8),
        "catfish": (33, 36, 25),
    }
    check = unittest.TestCase()
    with TemporaryDirectory() as temp:
        for kind, rig in water.AQUATIC_RIGS.items():
            out = Path(temp) / f"{kind}.zip"
            stage.stage_source_rig(root, out, kind)
            with ZipFile(out) as archive:
                model = stage.PREFIX + f"moddedmc/mob_models/{kind}.json"
                data = json.loads(archive.read(model))
                paths = {stage.PREFIX + f"textures/entity/{stem}.png"
                         for _, stem, _ in rig["textures"]}
                check.assertEqual(set(archive.namelist()), paths | {model})
                check.assertEqual(len(archive.namelist()), len(paths) + 1)
                for _, stem, digest in rig["textures"]:
                    path = stage.PREFIX + f"textures/entity/{stem}.png"
                    check.assertEqual(stage.git_blob_id(archive.read(path)), digest)
                check.assertEqual(
                    (len(data["parts"]), sum(len(p["cubes"]) for p in data["parts"]),
                     len(data["cycles"])), expected[kind], kind)
                check.assertEqual(data["shadow_radius"], rig["shadow"])
                names = {p["name"] for p in data["parts"]}
                check.assertEqual(len(names), len(data["parts"]))
                channels = {(r["part"], r["axis"], r["clock"]) for r in data["cycles"]}
                check.assertEqual(len(channels), len(data["cycles"]))
                check.assertTrue(all(part in names for part, _, _ in channels))
                if "glow" in rig:
                    check.assertNotIn(rig["glow"], data["variant_textures"])
                    check.assertEqual(data["materials"][rig["glow"]]["mode"], "emissive")
                if kind in ("catfish", "blobfish"):
                    for label, hidden in data["variant_hidden"].items():
                        roots = {p["name"] for p in data["parts"] if "parent" not in p}
                        check.assertEqual(roots - set(hidden),
                                          {label.removesuffix("_spit") + "_root"})
                if kind == "skelewag":
                    check.assertEqual([f["ticks"] for f in data["keyframes"]["stab"]],
                                      [3, 2, 2, 3])
                if kind == "sea_bear":
                    check.assertEqual([f["ticks"] for f in data["keyframes"]["point"]],
                                      [3, 2, 5, 5, 5, 5])
                print(kind, expected[kind], "verified")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--source":
        verify_release(Path(sys.argv[2]))
    else:
        unittest.main()
