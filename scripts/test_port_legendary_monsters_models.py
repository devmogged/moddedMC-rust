"""Geometry decoding and release-only acceptance for the native model stager."""

import hashlib
import json
from io import BytesIO
from pathlib import Path
import unittest
from zipfile import ZipFile

from legendary_monsters_models import Code, RENDERERS, animations, appearance, cubes, methods, mob_models
from port_jar import Release


ROOT = Path(__file__).resolve().parents[1]
JAR = ROOT / "cache/port-jars/legendary_monsters-2.2.4 MC 1.21.1.jar"


class ModelReaderTest(unittest.TestCase):
    def test_mirror_resets_without_changing_previous_box(self):
        add = ["FLOAT -1", "FLOAT 2", "FLOAT 3", "FLOAT 4", "FLOAT 5", "FLOAT 6",
               "INVOKEVIRTUAL CubeListBuilder addBox (FFFFFF)LCubeListBuilder;"]
        code = Code(["INVOKESTATIC CubeListBuilder create ()LCubeListBuilder;",
                     "INT 10", "INT 12", "INVOKEVIRTUAL CubeListBuilder texOffs (II)LCubeListBuilder;",
                     "INVOKEVIRTUAL CubeListBuilder mirror ()LCubeListBuilder;", *add,
                     "INT 0", "INVOKEVIRTUAL CubeListBuilder mirror (Z)LCubeListBuilder;", *add,
                     "GETSTATIC PartPose ZERO LPartPose;"])
        left, right = cubes(code)
        self.assertTrue(left["mirror"])
        self.assertFalse(right["mirror"])
        self.assertEqual(left["origin"], [-1, 2, 3])
        self.assertEqual(right["size"], [4, 5, 6])
        self.assertEqual(right["uv"], [10, 12])
        code.finish("GETSTATIC PartPose ZERO LPartPose;")

    def test_refuses_unknown_builders_and_nonfinite_values(self):
        with self.assertRaises(ValueError):
            animations("Example", ["STATIC", "INVOKESTATIC Other fake ()V", "RETURN"])
        with self.assertRaises(ValueError):
            Code(["FLOAT NaN"]).number()

    def test_reopened_class_needs_the_frozen_bytes(self):
        data = BytesIO()
        with ZipFile(data, "w") as archive:
            archive.writestr("model/Owner.class", b"changed")
        digest = hashlib.sha256(b"original").hexdigest()
        with ZipFile(data) as archive:
            with self.assertRaisesRegex(ValueError, "Model class changed"):
                list(methods(archive, ["model/Owner"], {("class", "model/Owner.class"): digest}))

    def test_only_frostbitten_death_has_fixed_facing(self):
        from unittest.mock import Mock

        for kind in ("frostbitten_golem", "ancient_guardian", "mossy_golem"):
            with self.subTest(kind=kind):
                model = {"parts": [{"name": "root", "cubes": [{}]}]}
                appearance(Mock(spec=ZipFile), kind, model)
                if kind == "frostbitten_golem":
                    self.assertIs(model["custom_death_animation"], True)
                    self.assertEqual(model["death_yaw"], 0)
                else:
                    self.assertNotIn("death_yaw", model)

    def test_every_native_entity_has_one_binding(self):
        rules = json.loads((ROOT / "mods/legendary-monsters/entity-rules.json").read_text())
        self.assertEqual(set(rules), {"legendary_monsters:" + key for key in RENDERERS})
        self.assertEqual(len(RENDERERS), len({row[0] for row in RENDERERS.values()}))

    @unittest.skipUnless(JAR.is_file(), "requires the licensed 2.2.4 release in cache/port-jars")
    def test_pinned_release(self):
        with JAR.open("rb") as source:
            self.assertEqual(hashlib.file_digest(source, "sha256").hexdigest(),
                             "5a659453d7f439f36a1cdf0cb74eb29cfa98d2b6c693424157e2b67ecb16e136")
        with ZipFile(JAR) as jar:
            models = dict(mob_models(jar, Release.members(JAR).hashes))
        self.assertEqual(models.keys(), RENDERERS.keys())
        self.assertEqual({key for key, model in models.items() if "custom_death_animation" not in model},
                         {"bomber", "hovering_hurricane", "mossy_golem", "skeloraptor", "spiky_bug", "stratling"})
        self.assertEqual(sum(model.get("custom_death_animation") is True for model in models.values()), 28)
        self.assertEqual({key: model["death_yaw"] for key, model in models.items()
                          if "death_yaw" in model}, {"frostbitten_golem": 0})
        drifter = models["flame_drifter"]
        self.assertEqual(len(drifter["parts"]), 11)
        self.assertEqual(sum(len(p["cubes"]) for p in drifter["parts"]), 9)
        animation = drifter["vanilla_animations"]
        self.assertTrue(animation["clips"]["idle"]["loop"])
        self.assertEqual(animation["walk"], dict(clip="floatWalk", stride=1.5, intensity=4))
        self.assertEqual(set(animation["clips"]), {
            "floatWalk", "idle", "rightCannonShoot", "leftCannonShoot", "death", "spinChargeTeleport", "spin",
        })
        self.assertTrue(drifter["materials"]["eyes"]["texture"].endswith("/flame_drifter_glow.png"))
        self.assertEqual(drifter["materials"]["eyes"]["mode"], "additive")
        body = models["resurrected_knight"]["materials"]["ghost_body"]
        self.assertEqual((body["mode"], body["opacity"]), ("translucent_emissive", 0.5))
        self.assertEqual(body["pose_opacity"]["death"][-1], [59, 0])
        arm = models["beheaded_knight"]["materials"]["ghost_arm"]
        self.assertEqual(arm["opacity"], 0)
        self.assertEqual(set(arm["pose_opacity"]), {"headSlash_combo", "headUppercutTriple2", "synergy5"})
        apostle = models["fractured_apostle"]["materials"]
        self.assertEqual({name: layer["mode"] for name, layer in apostle.items()}, {
            "body": "translucent_emissive", "book": "additive", "knife": "translucent_emissive",
        })
        self.assertEqual(apostle["knife"]["pose_opacity"], {"attack": [[0, 1]]})
        ghost = models["fractured"]
        self.assertEqual(ghost["base_parts"], [])
        self.assertEqual(ghost["materials"]["body"]["texture"], ghost["textures"][0])
        for name, start in (("fractured", 2), ("fractured_apostle", 10)):
            layer = models[name]["materials"]["body"]
            self.assertEqual((layer["mode"], layer["opacity"]), ("translucent_emissive", 0.5))
            self.assertEqual(layer["pose_opacity"]["death"], [[start, 0.5], [start + 5, 0]])
        self.assertEqual(models["cloud_golem"]["materials"]["eyes"]["mode"], "additive")
        guardian = models["ancient_guardian"]
        self.assertEqual(guardian["health_variants"], [{"below": 0.5, "variant": "cracked"}])
        self.assertTrue(guardian["variant_textures"]["cracked"].endswith("/ancient_guardian_crack.png"))
        golem = models["frostbitten_golem"]
        self.assertEqual(golem["health_variants"],
                         [{"below": 0.25, "variant": "high"}, {"below": 0.5, "variant": "medium"}])
        for variant, index in (("medium", 2), ("high", 3)):
            self.assertTrue(golem["variant_textures"][variant].endswith(f"/frostbitten_golem_crack{index}.png"))
        self.assertNotIn("variant", golem["materials"]["eyes"])
        abomination = models["withered_abomination"]
        self.assertEqual(abomination["health_variants"],
                         [{"below": 0.25, "variant": "high"}, {"below": 0.5, "variant": "medium"}])
        for index, variant in enumerate(("medium", "high"), 1):
            self.assertTrue(abomination["variant_textures"][variant].endswith(f"_crack{index}.png"))
            eyes = abomination["materials"][f"eyes{index}"]
            self.assertEqual((eyes["variant"], eyes["mode"]), (variant, "additive"))
            self.assertTrue(eyes["texture"].endswith(f"_eyes{index}.png"))
        scales = {name: spec["root_scale"] for name, model in models.items()
                  if "root_scale" in (spec := model["vanilla_animations"])}
        self.assertEqual(len(scales), 10)
        self.assertEqual(scales["ambusher"], 1.25)
        self.assertEqual(scales["lava_eater"], 1.3)
        self.assertEqual(scales["withered_abomination"], 1.5)
        self.assertEqual(models["lava_eater"]["scale"], 1)
        look = models["skeletosaurus"]["vanilla_animations"]["look"]
        self.assertEqual((look["pitch_min"], look["pitch"]), (25, -25))
        stance = models["ancient_guardian"]["vanilla_animations"]["clips"]["sleep"]
        self.assertEqual(stance["length"], 0)
        self.assertFalse(stance["loop"])
        for mob, name, length in (("ancient_guardian", "jump3", 0.7917), ("withered_abomination", "run", 0.875)):
            clip = models[mob]["vanilla_animations"]["clips"][name]
            self.assertTrue(clip["loop"])
            self.assertAlmostEqual(clip["length"], length / 2)
            last = max(frame[0] for channel in clip["channels"] for frame in channel["frames"])
            self.assertAlmostEqual(last, length / 2)
        for knight in ("beheaded_knight", "resurrected_knight"):
            self.assertTrue(models[knight]["variant_textures"]["2"].endswith("_golden.png"))
            self.assertTrue(models[knight]["variant_textures"]["3"].endswith("_diamond.png"))
            clips = models[knight]["vanilla_animations"]["clips"]
            self.assertTrue({"idle", "sleep", "awaken", "death"} <= clips.keys())
        for model in models.values():
            names = {part["name"] for part in model["parts"]}
            for material in model.get("materials", {}).values():
                for name, keys in material.get("pose_opacity", {}).items():
                    self.assertIn(name, model["vanilla_animations"]["clips"])
                    self.assertTrue(all(0 <= weight <= 1 for _, weight in keys))
                    self.assertTrue(all(a[0] < b[0] for a, b in zip(keys, keys[1:])))
            for clip in model["vanilla_animations"]["clips"].values():
                self.assertFalse(clip["loop"] and clip["length"] == 0)
                for channel in clip["channels"]:
                    self.assertIn(channel["bone"], names)
                    frames = channel["frames"]
                    self.assertTrue(all(a[0] <= b[0] for a, b in zip(frames, frames[1:])))


if __name__ == "__main__":
    unittest.main()
