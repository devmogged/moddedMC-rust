"""Synthetic tests plus opt-in validation against a local 1.22.9 checkout."""
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from zipfile import ZipFile

import alexs_mobs_habitat_rigs as habitat
from test_port_alexs_mobs_coats import staging


class HabitatRigs(unittest.TestCase):
    def test_static_frame_retains_the_previous_target(self):
        source = """public void animate(Object entity) {
            animator.update(entity);
            animator.setAnimation(Example.ANIMATION_STRIKE);
            animator.startKeyframe(3);
            animator.rotate(head, Maths.rad(30), 0, 0);
            animator.move(head, 0, 1, 2);
            animator.endKeyframe();
            animator.setStaticKeyframe(4);
            animator.resetKeyframe(2);
        }"""
        frames = staging.keyframes(habitat.expand_holds(source), {"head": {}})["strike"]
        self.assertEqual([f["ticks"] for f in frames], [3, 4, 2])
        self.assertEqual(frames[0]["transforms"], frames[1]["transforms"])
        self.assertEqual(frames[2]["transforms"], [])
        with self.assertRaises(ValueError):
            habitat.expand_holds("animator.setStaticKeyframe(2);")

    def test_numeric_progress_endpoints(self):
        source = (
            "progressRotationPrev(head, biteProgress, Maths.rad(-30), 0, 0, 5F);"
            "progressPositionPrev(head, biteProgress, 1, 2, -3, 5f);"
        )
        moves = habitat.progress_targets(source, staging.vector, {"head"})["bite"]
        self.assertAlmostEqual(moves[0]["value"][0], -0.5235987755982988)
        self.assertEqual(moves[1]["value"], [1, 2, -3])
        with self.assertRaises(ValueError):
            habitat.progress_targets(source, staging.vector, {"arm"})

    def test_optional_materials_are_independent_and_inherit_the_joint(self):
        data = {
            "parts": [
                {"name": "root", "cubes": []},
                {"name": "head", "parent": "root", "cubes": [{"example": 1}]},
            ],
            "variant_textures": dict.fromkeys(("none", "a", "b", "both"), "base"),
        }
        habitat.material(data, "a", "a.png", "cutout", {"a", "both"})
        habitat.material(data, "b", "b.png", "emissive", {"b", "both"})
        self.assertEqual(data["base_parts"], ["root", "head"])
        self.assertEqual(data["variant_hidden"]["none"], ["a__head", "b__head"])
        self.assertEqual(data["variant_hidden"]["a"], ["b__head"])
        self.assertEqual(data["variant_hidden"]["b"], ["a__head"])
        self.assertNotIn("both", data["variant_hidden"])
        self.assertEqual(len(data["parts"]), 4)
        self.assertEqual(data["parts"][3]["parent"], "head")

    def test_flight_cycles_use_opposite_wing_phases(self):
        names = {"root", "spine", "tail", "wing_left", "wing_right"}
        rows = habitat.cycles("spectre", names)
        self.assertEqual(len(rows), 5)
        wings = [r for r in rows if r["part"].startswith("wing_")]
        self.assertEqual({r["inverted"] for r in wings}, {True, False})
        self.assertTrue(all(r["axis"] == "roll" and r["clock"] == "entity"
                            and r["amplitude"] == .51 for r in wings))
        with self.assertRaises(ValueError):
            habitat.cycles("spectre", names - {"tail"})

    def test_all_six_registrations_preserve_the_original_handler(self):
        self.assertEqual(set(habitat.RIGS), {
            "warped_toad", "spectre", "froststalker", "tusklin", "laviathan", "cosmaw",
        })
        original = object()
        registry = {"other": original}
        reviewed = {"other": original}
        sentinel = object()

        def fallback(*args, **kwargs):
            self.assertIs(kwargs["extra_paths"], sentinel)
            return 17

        emit = habitat.install(fallback, registry, reviewed, None, None, None, None)
        self.assertIs(registry["other"], original)
        self.assertIs(reviewed["other"], original)
        self.assertEqual(emit("other", original, None, None, None, (), None, False,
                              extra_paths=sentinel), 17)
        with self.assertRaises(ValueError):
            habitat.install(fallback, registry, reviewed, None, None, None, None)

    @unittest.skipUnless(os.environ.get("ALEXS_MOBS_SOURCE"), "local release checkout required")
    def test_each_reviewed_source_rig(self):
        source = Path(os.environ["ALEXS_MOBS_SOURCE"])
        with TemporaryDirectory() as temp:
            for kind, rig in habitat.RIGS.items():
                with self.subTest(kind=kind):
                    dest = Path(temp) / (kind + ".zip")
                    staging.stage_source_rig(source, dest, kind)
                    with ZipFile(dest) as archive:
                        path = staging.PREFIX + f"moddedmc/mob_models/{kind}.json"
                        data = json.loads(archive.read(path))
                        self.assertEqual(data["shadow_radius"], rig["shadow"])
                        self.assertEqual(data["scale"], rig["scale"])
                        self.assertEqual(len(archive.namelist()), len(rig["textures"]) + 1)
                        self.assertTrue(data["cycles"])
                        names = {p["name"] for p in data["parts"]}
                        self.assertTrue(all(r["part"] in names for r in data["cycles"]))
                        for role, stem, digest in rig["textures"]:
                            resource = staging.PREFIX + f"textures/entity/{stem}.png"
                            self.assertEqual(staging.git_blob_id(archive.read(resource)), digest)
                        if kind == "froststalker":
                            self.assertEqual(data["variant_hidden"]["calf"], ["horn"])
                            self.assertIn("attack_left", data["keyframes"])
                        if kind == "laviathan":
                            self.assertEqual(len(data["variant_textures"]), 8)
                            self.assertTrue(all(n.startswith("glow__") for n in
                                                data["variant_hidden"]["obsidian_both"]))


if __name__ == "__main__":
    unittest.main()
