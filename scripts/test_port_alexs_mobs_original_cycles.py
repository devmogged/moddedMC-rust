"""Synthetic original-four rig motion regression tests."""
from math import cos, sin, pi, radians, isfinite
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import Mock
import unittest

import alexs_mobs_original_cycles as rig


BONES = {
    "gazelle": "body neck head tail frontlegR frontlegL backlegR backlegL",
    "rattlesnake": "body neck1 neck2 tail1 tail2 head tongue",
    "moose": "body neck head beard left_ear right_ear left_arm right_arm left_leg right_leg",
    "roadrunner": (
        "body neck tail left_leg right_leg left_knee right_knee "
        "left_foot right_foot left_wing right_wing left_spin right_spin"
    ),
}


def parts(kind):
    return [{"name": n, "rotation": [0., 0., 0.]}
            for n in BONES[kind].split()]


def sample(rows, bone, axis, age, stride, amount):
    result = 0
    for row in rows:
        if (row["part"], row["axis"]) != (bone, axis):
            continue
        entity = row["clock"] == "entity"
        t = age if entity else stride
        weight = 1 if entity else amount
        wave = sin if row["axis"] == "sine_y" else cos
        delta = (wave(t * row["frequency"] + row["phase"])
                 * row["amplitude"] + row["bias"]) * weight
        result += -delta if row["inverted"] else delta
    return result


class OriginalCycles(unittest.TestCase):
    def test_schema_clocks_bounds_and_unique_channels(self):
        expected = {
            "gazelle": (3, 7, 0, .4),
            "rattlesnake": (1, 5, 0, .2),
            "moose": (5, 7, 5, .8),
            "roadrunner": (2, 15, 3, .3),
        }
        fields = {"part", "axis", "clock", "frequency", "amplitude",
                  "phase", "bias", "inverted"}
        for kind, (idle, walk, vertical, shadow) in expected.items():
            self.assertEqual(rig.PINS[kind][2], shadow)
            for enabled in (False, True):
                rows = rig.cycles(kind, parts(kind), sine_y=enabled)
                self.assertEqual(len(rows), idle + walk + enabled * vertical)
                self.assertEqual(sum(r["clock"] == "entity" for r in rows), idle)
                self.assertEqual(sum(r["axis"] == "sine_y" for r in rows),
                                 enabled * vertical)
                self.assertEqual(len({(r["part"], r["axis"], r["clock"])
                                      for r in rows}), len(rows))
                self.assertLessEqual(len(rows), 64)
                for r in rows:
                    self.assertEqual(set(r), fields)
                    self.assertIn(r["part"], BONES[kind].split())
                    self.assertIn(r["axis"], ("pitch", "yaw", "roll", "sine_y"))
                    self.assertIn(r["clock"], ("entity", "stride"))
                    self.assertIs(type(r["inverted"]), bool)
                    for name, lo, hi in (
                        ("frequency", 0, 32), ("amplitude", 0, 16),
                        ("phase", -32, 32), ("bias", -16, 16),
                    ):
                        self.assertTrue(isfinite(r[name]) and lo <= r[name] <= hi)
                    if r["clock"] == "stride":
                        self.assertEqual(sample([r], r["part"], r["axis"],
                                                50, 3.2, 0), 0)

    def test_gazelle_and_moose_direct_java_equations(self):
        g = rig.cycles("gazelle", parts("gazelle"))
        m = rig.cycles("moose", parts("moose"), sine_y=True)
        for age, stride, amount in ((0, 0, 0), (13.7, 2.4, .37), (81, 8, 1)):
            def at(rows, part, axis="pitch"):
                return sample(rows, part, axis, age, stride, amount)
            self.assertAlmostEqual(at(g, "neck"),
                .1*cos(.05*age) - .2*cos(.7*stride+1)*amount)
            self.assertAlmostEqual(at(g, "head"),
                -.1*cos(.05*age+.5) + .2*cos(.7*stride+1)*amount)
            self.assertAlmostEqual(at(g, "tail", "roll"), .1*cos(.15*age+1))
            for limb, sign in (("frontlegR", -1), ("frontlegL", 1),
                               ("backlegR", 1), ("backlegL", -1)):
                self.assertAlmostEqual(at(g, limb), sign*.48*cos(.7*stride)*amount)
            self.assertAlmostEqual(at(m, "left_ear", "roll"), .1*cos(.1*age+1)-.2)
            self.assertAlmostEqual(at(m, "right_ear", "roll"), -.1*cos(.1*age+1)-.2)
            self.assertAlmostEqual(at(m, "beard", "roll"), .4*cos(.1*age))
            self.assertAlmostEqual(at(m, "neck") + at(m, "head"),
                                   .1*(cos(.1*age)-cos(.1*age+.5)))
            self.assertAlmostEqual(at(m, "body"), -.03*cos(.7*stride)*amount)
            for limb, sign in (("right_arm", -1), ("left_arm", 1),
                               ("right_leg", 1), ("left_leg", -1)):
                self.assertAlmostEqual(at(m, limb), sign*.66*cos(.7*stride)*amount)
            for bone in ("body", "left_arm", "right_arm", "left_leg", "right_leg"):
                self.assertAlmostEqual(at(m, bone, "sine_y"),
                                       .6*amount*(sin(.7*stride)-1))

    def test_snake_chain_order_and_no_idle_body_motion(self):
        rows = rig.cycles("rattlesnake", parts("rattlesnake"))
        for i, bone in enumerate(("neck1", "neck2", "body", "tail1", "tail2")):
            for stride in (0, .63, pi/2, 2*pi):
                self.assertAlmostEqual(sample(rows, bone, "yaw", 8, stride, .7),
                                       .4*.7*cos(stride-5*pi*i/10))
                self.assertEqual(sample(rows, bone, "yaw", 80, stride, 0), 0)
        self.assertAlmostEqual(sample(rows, "tongue", "pitch", 3, 0, 0),
                               .5*cos(4))

    def test_roadrunner_progress_feet_wings_and_vertical_motion(self):
        data = {"parts": parts("roadrunner"), "textures": ["plain", "meep"]}
        bones = {p["name"]: p for p in data["parts"]}
        for side in ("left", "right"):
            bones[side+"_leg"]["rotation"][0] = .5672
            bones[side+"_knee"]["rotation"][0] = -1.1781
            bones[side+"_foot"]["rotation"][0] = -.9599
        checked = Mock()
        rig.bind("roadrunner", data, "source", Path("unused"),
                 lambda _: rig.PINS["roadrunner"][0], checked)
        checked.assert_called_once_with(Path("unused"), rig.PINS["roadrunner"][1])
        self.assertEqual(data["shadow_radius"], .3)
        self.assertEqual(data["hidden"], ["left_spin", "right_spin"])
        self.assertEqual(data["variant_textures"], {"meep": "meep"})
        rows = rig.cycles("roadrunner", data["parts"], sine_y=True)
        for age, stride, q in ((0, 0, 0), (17, 3, .5), (60, 6.7, 1)):
            def at(b, axis="pitch"):
                return sample(rows, b, axis, age, stride, q)
            self.assertAlmostEqual(at("tail", "yaw"), .4*cos(.1*age))
            self.assertAlmostEqual(at("tail"),
                (.4*cos(.9*stride+2)-radians(10))*q)
            self.assertAlmostEqual(at("neck"),
                .08*cos(.1*age)-.1 + (.28*cos(.9*stride+1)-.2+radians(25))*q)
            self.assertAlmostEqual(at("body", "sine_y"),
                                   .8*q*(sin(1.8*stride)-1))
            for side, sign in (("right", 1), ("left", -1)):
                wing = side+"_wing"
                self.assertAlmostEqual(at(wing, "roll"),
                    sign*(.4*cos(.9*stride+2)+.1+radians(40))*q)
                self.assertAlmostEqual(at(wing, "yaw"), -sign*radians(30)*q)
                self.assertAlmostEqual(at(wing), -radians(10)*q)
                self.assertAlmostEqual(at(side+"_leg", "sine_y"),
                    .6*q*(-sign*sin(.9*stride+2)-1))
                chain = ("body", side+"_leg", side+"_knee", side+"_foot")
                self.assertAlmostEqual(
                    sum(bones[b]["rotation"][0]+at(b) for b in chain), -pi/2)

    def test_missing_duplicate_and_unrelated_bones(self):
        for kind in BONES:
            original = parts(kind)
            used = {r["part"] for r in rig.cycles(kind, original, sine_y=True)}
            for bone in used:
                with self.subTest(kind=kind, bone=bone):
                    with self.assertRaisesRegex(ValueError, "absent bone"):
                        rig.cycles(kind, [p for p in original if p["name"] != bone],
                                   sine_y=True)
            with self.assertRaisesRegex(ValueError, "duplicate"):
                rig.cycles(kind, original + original[:1])
        with self.assertRaisesRegex(ValueError, "unreviewed"):
            rig.cycles("lobster", [])
        untouched = {"cycles": [{"existing": True}]}
        rig.bind("mantis_shrimp", untouched, "", None, None, None)
        self.assertEqual(untouched, {"cycles": [{"existing": True}]})

    def test_provenance_and_preservation(self):
        for kind in BONES:
            data = {"parts": parts(kind), "textures": ["plain", "other"],
                    "baby_transform": {"sentinel": 1},
                    "keyframes": {"attack": []}}
            with TemporaryDirectory() as tmp:
                renderer = Path(tmp)/"renderer.java"
                rig.bind(kind, data, "synthetic", renderer, lambda _: "unknown", None)
                self.assertNotIn("cycles", data)
                bad = Mock(side_effect=ValueError("wrong release renderer"))
                with self.assertRaisesRegex(ValueError, "wrong release"):
                    rig.bind(kind, data, "real", renderer,
                             lambda _: rig.PINS[kind][0], bad)
                self.assertNotIn("cycles", data)
                renderer.write_bytes(b"correct renderer")
                with self.assertRaisesRegex(ValueError, "wrong release model"):
                    rig.bind(kind, data, "wrong", renderer,
                        lambda b: rig.PINS[kind][1] if b == b"correct renderer" else "wrong",
                        Mock())
                rig.bind(kind, data, "real", renderer,
                         lambda _: rig.PINS[kind][0], Mock())
                self.assertEqual(data["shadow_radius"], rig.PINS[kind][2])
                self.assertEqual(data["baby_transform"], {"sentinel": 1})
                self.assertEqual(data["keyframes"], {"attack": []})
                with self.assertRaisesRegex(ValueError, "existing original cycles"):
                    rig.bind(kind, data, "real", renderer,
                             lambda _: rig.PINS[kind][0], Mock())


if __name__ == "__main__":
    unittest.main()
