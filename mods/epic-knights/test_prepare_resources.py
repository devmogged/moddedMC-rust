"""Regression checks for the local Epic Knights resource importer."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile


spec = importlib.util.spec_from_file_location(
    "prepare_resources", Path(__file__).with_name("prepare-resources.py")
)
prepare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(prepare)


class PrepareResourcesTest(unittest.TestCase):
    def test_equipment_targets_follow_registered_slots(self):
        resources = {}
        prepare.add_heraldry(resources, {
            "magistuarmory:iron_heatershield", "magistuarmory:stechhelm",
            "magistuarmory:knight_chestplate", "magistuarmory:knight_leggings",
        })
        for tag, slots in (
            ("heraldry", {"chest", "body"}),
            ("decoration", {"head", "chest"}),
            ("decoration_remove", {"head", "chest", "body", "legs", "feet"}),
        ):
            with self.subTest(tag=tag):
                values = resources[f"data/magistuarmory/tags/item/native_{tag}_targets.json"]["values"]
                self.assertEqual({v for v in values if v.startswith("#")},
                                 {f"#moddedmc:equippable/{slot}" for slot in slots})
        decoration = resources["data/magistuarmory/tags/item/native_decoration_targets.json"]["values"]
        self.assertIn("magistuarmory:stechhelm", decoration)
        self.assertIn("magistuarmory:knight_chestplate", decoration)
        self.assertNotIn("magistuarmory:knight_leggings", decoration)

    def test_creative_search_order_and_hidden_items(self):
        known = prepare.registered_ids()
        items = prepare.creative_items(known)
        self.assertEqual(len(items), 459)
        self.assertEqual(set(items), {key.split(":")[1] for key in known}
                         - {"medieval_bag", "cat_ears_decoration"})
        # Ordered paths from the original client's minecraft:search display items.
        self.assertEqual(hashlib.sha256("\n".join(items).encode()).hexdigest(),
                         "c9b5f7a52423d02964647e52bb4d0a795f0a2e2518ffbfdd3495e17b0abd1531")
        self.assertEqual(prepare.creative_items({"magistuarmory:armet", "magistuarmory:iron_target"}),
                         ["armet", "iron_target"])

    @unittest.skipUnless(os.environ.get("EPIC_KNIGHTS_RELEASE_JAR"), "requires the local release jar")
    def test_exact_release_recipes_and_loot_are_imported(self):
        jar = Path(os.environ["EPIC_KNIGHTS_RELEASE_JAR"])
        with ZipFile(jar) as archive:
            recipes = {path for path in archive.namelist()
                       if path.startswith("data/magistuarmory/recipe/") and path.endswith(".json")}
            originals = {path: json.loads(archive.read(path)) for path in recipes}
            loot = {path: json.loads(archive.read(path)) for path in archive.namelist()
                    if path.startswith("data/magistuarmory/loot_table/") and path.endswith(".json")}
        self.assertEqual(len(recipes), 453)
        self.assertEqual(len(loot), 8)
        # The three special recipes use native finishers under the .mmc module ID.
        for name in ("armor_decoration_recipes", "decoration_remove_recipes", "heraldry_recipes"):
            recipes.remove(f"data/magistuarmory/recipe/{name}.json")
            recipes.add(f"data/epic-knights/recipe/{name}.json")

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            with patch.object(prepare, "ROOT", root), patch.object(prepare, "pavise_assets"):
                self.assertEqual(len(prepare.registered_ids()), 461)
                prepare.main(jar)
            resources = root / "resources"
            actual = {path.relative_to(resources).as_posix()
                      for path in resources.glob("data/*/recipe/**/*.json")}
            self.assertEqual(actual, recipes)
            # Only the three native finishers replace the release recipe body.
            # Compare everything else, including shape, counts and ingredients.
            def release_form(value):
                if isinstance(value, list):
                    return [release_form(part) for part in value]
                if isinstance(value, dict):
                    if value.keys() == {"tag"}:
                        return "#" + value["tag"]
                    return {key: release_form(part) for key, part in value.items()}
                return value

            ordinary = recipes.intersection(originals)
            self.assertEqual(len(ordinary), 450)
            for path in sorted(ordinary):
                imported = json.loads((resources / path).read_bytes())
                self.assertEqual(release_form(imported), release_form(originals[path]), path)
            for metal in ("tin", "bronze", "silver"):
                recipe = resources / f"data/magistuarmory/recipe/{metal}_target.json"
                self.assertIn({"tag": f"c:ingots/{metal}"}, json.loads(recipe.read_bytes())["key"].values())
                # A named, empty tag is required on the wire. Only an external
                # provider can supply actual ingredients or repair materials.
                tag = resources / f"data/c/tags/item/ingots/{metal}.json"
                self.assertEqual(json.loads(tag.read_bytes()), {"replace": False, "values": []})
            for path, table in loot.items():
                self.assertEqual(json.loads((resources / path).read_text(encoding="utf-8")), table)

            assets = resources / "assets/magistuarmory"
            definitions = assets / "moddedmc/item_definitions"
            for item in ("steel_ingot", "knight_chestplate", "iron_pike", "medieval_bag", "lion1_pattern"):
                icon = json.loads((definitions / f"{item}.json").read_bytes())["model"]
                self.assertEqual(icon["tints"], [{"type": "minecraft:dye", "default": -1}], item)
            for item, color in (("big_plume_decoration", -10092544), ("lion_decoration", 0xfbc237 - 0x1000000)):
                icon = json.loads((definitions / f"{item}.json").read_bytes())["model"]
                self.assertEqual(icon["tints"], [{"type": "minecraft:dye", "default": color}], item)
            lance = json.loads((definitions / "iron_chivalrylance.json").read_text())["model"]
            self.assertEqual(lance["on_true"]["model"], "magistuarmory:item/iron_chivalrylance_raised")
            for helmet in ("armet", "ceremonialarmet"):
                model = json.loads((definitions / f"{helmet}.json").read_bytes())["model"]
                self.assertEqual(model["model"], f"magistuarmory:item/{helmet}_with_plume")
                self.assertEqual(model["tints"], [
                    {"type": "moddedmc:decoration", "decoration": "magistuarmory:big_plume"}
                ])
            bow = json.loads((definitions / "longbow.json").read_text())["model"]
            self.assertEqual(bow["on_true"]["property"], "moddedmc:configured_draw")
            crossbow = json.loads((definitions / "heavy_crossbow.json").read_text())["model"]
            self.assertEqual({case["when"] for case in crossbow["cases"]}, {"arrow", "rocket"})
            self.assertEqual(crossbow["fallback"]["on_true"]["property"], "minecraft:crossbow/pull")
            pack = json.loads((assets / "moddedmc/local_client_assets.json").read_text())
            with ZipFile(jar) as archive:
                original = json.loads(archive.read("assets/magistuarmory/lang/en_us.json"))
                languages = [name for name in archive.namelist()
                             if name.startswith("assets/magistuarmory/lang/") and name.endswith(".json")]
                self.assertEqual(len(languages), 7)
                for name in languages:
                    release = json.loads(archive.read(name))
                    prepared = json.loads((assets / "lang" / Path(name).name).read_bytes())
                    self.assertEqual({key: prepared[key] for key in release}, release)
                    for key in ("maxdamageblock", "kgweight", "lance.leftclick", "twohandedpenalty_1"):
                        self.assertEqual(prepared.get("magistuarmory." + key), release.get(key))
                        self.assertIn("magistuarmory." + key, pack["translations"])
                    self.assertEqual(prepared["effect.magistuarmory.laceration"], release["effect.laceration"])
                for name in ("mob_effect/laceration", "entity/banner/lion1", "entity/shield/lion1"):
                    texture = f"textures/{name}.png"
                    self.assertIn(texture, pack["textures"])
                    self.assertEqual((assets / texture).read_bytes(), archive.read(f"assets/magistuarmory/{texture}"))
            self.assertIn("effect.magistuarmory.laceration", pack["translations"])
            self.assertIn("magistuarmory.decorated", pack["translations"])
            language = json.loads((assets / "lang/en_us.json").read_bytes())
            self.assertTrue(pack["item_translations"])
            named_targets = {f"item.{name.replace(':', '.')}" for name in prepare.registered_ids()}
            missing = "item.magistuarmory.cat_ears_decoration"
            self.assertEqual(named_targets - original.keys(), {missing})
            self.assertEqual(len(named_targets & original.keys()), 460)
            self.assertEqual(language[missing], "Cat Ears Decoration")
            self.assertLessEqual(len(pack["translations"]), 256)
            for kind in ("surcoat", "caparison"):
                keys = {key for key in language if key.startswith(f"magistuarmory.with{kind}.")}
                self.assertEqual(len(keys), 16)
                self.assertTrue(keys.issubset(pack["translations"]))
            equipment = json.loads((assets / "moddedmc/local_equipment.json").read_text())
            self.assertIn("barding", equipment)
            self.assertIn("gambeson", equipment)
            self.assertTrue((assets / "textures/entity/equipment/horse_body/barding.png").is_file())

    @unittest.skipUnless(os.environ.get("EPIC_KNIGHTS_RELEASE_JAR"), "requires the local release jar")
    def test_release_geometry_and_overlay_assets(self):
        jar = Path(os.environ["EPIC_KNIGHTS_RELEASE_JAR"])
        self.assertEqual(hashlib.sha512(jar.read_bytes()).hexdigest(), prepare.SHA512)
        layers = prepare.export_layers(jar, prepare.client_cache())
        with tempfile.TemporaryDirectory() as directory, ZipFile(jar) as archive:
            root = Path(directory)
            textures = prepare.layered_assets(archive, root, prepare.registered_ids(), layers)
            assets = root / "assets/magistuarmory"
            definitions = list((assets / "moddedmc/item_definitions").glob("*.json"))
            self.assertEqual(len(definitions), 100)
            for path in definitions:
                self.assertLessEqual(path.stat().st_size, 16 * 1024)
                model = json.loads(path.read_bytes())["model"]
                self.assertEqual(model["property"], "minecraft:using_item")
                for pose in ("on_true", "on_false"):
                    entry = model[pose]
                    self.assertEqual(entry["model"]["type"], "moddedmc:layered_shield")
                    parts = entry["model"]["definition"]["mesh"]["root"]["children"]
                    self.assertEqual(set(parts), {"handle", "plate"})
                    self.assertTrue(parts["plate"]["cubes"])
                    base = entry["base"].removeprefix("magistuarmory:")
                    archive.getinfo(f"assets/magistuarmory/models/{base}.json")
            corrupted = json.loads((assets / "moddedmc/item_definitions/corruptedroundshield.json").read_bytes())["model"]
            self.assertEqual(corrupted["on_true"]["model"]["definition"]["mesh"], layers["item.TargeModel"])
            self.assertEqual(corrupted["on_false"]["model"]["definition"]["mesh"], layers["item.CorruptedRoundShieldModel"])
            equipment = json.loads((assets / "moddedmc/equipment_overlays.json").read_bytes())
            self.assertEqual(len(equipment["decorations"]), 29)
            self.assertEqual(len(equipment["armor"]), 70)
            self.assertEqual(equipment["armor"]["magistuarmory:wingedhussar_chestplate"],
                             "armor.WingedHussarChestplateModel")
            self.assertEqual(equipment["armor"]["magistuarmory:pantyhose"],
                             "armor.DefaultLeggingsModel")
            self.assertEqual(len(equipment["model_blocking_pose"]), 113)
            self.assertEqual(equipment["ranged_draw_ticks"],
                             {"magistuarmory:heavy_crossbow": 50, "magistuarmory:longbow": 36})
            self.assertNotIn("magistuarmory:iron_buckler", equipment["model_blocking_pose"])
            self.assertIn("lion1", equipment["humanoid"]["patterns"])
            self.assertIn("lion1", equipment["horse"]["patterns"])
            self.assertLessEqual(len(textures), 2048)
            for texture in textures:
                self.assertEqual((assets / texture).read_bytes(), archive.read(f"assets/magistuarmory/{texture}"))

    def test_pavise_assets_are_material_and_ordered_pattern_selectors(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "fixture.jar"
            prefix = "assets/magistuarmory/textures/entity/"
            with ZipFile(jar, "w") as archive:
                for name in ("iron_pavese_pattern", "iron_pavese_nopattern", "pavese/base", "pavese/lion1"):
                    archive.writestr(prefix + name + ".png", b"fixture")
            with ZipFile(jar) as archive:
                prepare.pavise_assets(archive, root)
            assets = root / "assets/magistuarmory"
            parts = json.loads((assets / "moddedmc/display_parts.json").read_text())
            models = parts["pavise"]["model"]["models"]
            self.assertEqual(len(models), 19)
            self.assertEqual(models[0]["cases"][0]["when"], "iron")
            geometry = json.loads((assets / "models/item/moddedmc/pavise/material_geometry.json").read_text())
            # The 31x32 main plate uses texOffs(0, 0), 1-pixel depth.
            # ModelPart.Cube and the placed renderer's Y/Z reversal select
            # these exact texture islands; preserve the reversed down V.
            plate = geometry["elements"][8]
            self.assertEqual(plate["faces"]["east"]["uv"], [8, .25, 8.25, 8.25])
            self.assertEqual(plate["faces"]["west"]["uv"], [0, .25, .25, 8.25])
            self.assertEqual(plate["faces"]["up"]["uv"], [.25, 0, 8, .25])
            self.assertEqual(plate["faces"]["down"]["uv"], [8, .25, 15.75, 0])
            # The release mirrors only the first support cuboid.
            mirrored, regular = geometry["elements"][9:11]
            for face in ("north", "south", "up", "down"):
                u0, v0, u1, v1 = regular["faces"][face]["uv"]
                self.assertEqual(mirrored["faces"][face]["uv"], [u1, v0, u0, v1])
            u0, v0, u1, v1 = regular["faces"]["west"]["uv"]
            self.assertEqual(mirrored["faces"]["east"]["uv"], [u1, v0, u0, v1])
            for index in range(1, 18):
                selection = models[index + 1]
                self.assertEqual(selection["index"], index)
                lion = next(case["model"] for case in selection["cases"] if case["when"] == "lion1")
                self.assertEqual(lion["tints"][0]["index"], index)
                path = lion["model"].split(":")[1]
                self.assertTrue((assets / "models" / (path + ".json")).is_file())
                self.assertIn("pavise/assets/layers/" + str(index) + "/lion1", parts)
            self.assertEqual((assets / "textures/block/moddedmc/pavise/patterns/lion1.png").read_bytes(), b"fixture")

    def test_banner_pattern_tag_uses_pattern_ids_not_item_ids(self):
        path = "data/magistuarmory/tags/banner_pattern/pattern_item/lion1.json"
        pattern = {"values": ["magistuarmory:lion1"]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "fixture.jar"
            with ZipFile(jar, "w") as archive:
                archive.writestr(path, json.dumps(pattern))
            with patch.multiple(
                prepare, ROOT=root, SHA512=hashlib.sha512(jar.read_bytes()).hexdigest()
            ), patch.object(prepare, "registered_ids", return_value=set()), patch.object(
                prepare, "add_heraldry"
            ):
                prepare.main(jar)
            self.assertEqual(json.loads((root / "resources" / path).read_text()), pattern)

    def test_damage_registry_survives_disabled_item_profiles(self):
        path = "data/magistuarmory/damage_type/additional.json"
        tag_path = "data/minecraft/tags/damage_type/example.json"
        definition = {"message_id": "additional", "exhaustion": 0.1, "scaling": "always"}
        tag = {"values": ["magistuarmory:additional"]}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "fixture.jar"
            with ZipFile(jar, "w") as archive:
                archive.writestr(path, json.dumps(definition).encode("utf-8-sig"))
                archive.writestr(tag_path, json.dumps(tag))
            with patch.multiple(
                prepare, ROOT=root, SHA512=hashlib.sha512(jar.read_bytes()).hexdigest()
            ), patch.object(prepare, "registered_ids", return_value=set()), patch.object(
                prepare, "add_heraldry"
            ):
                prepare.main(jar)
            self.assertEqual(json.loads((root / "resources" / path).read_text()), definition)
            self.assertEqual(json.loads((root / "resources" / tag_path).read_text()), tag)

    def test_empty_decoration_tag_removes_stale_generated_recipe(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "fixture.jar"
            with ZipFile(jar, "w"):
                pass
            recipe_path = root / "resources/data/epic-knights/recipe/armor_decoration_recipes.json"
            recipe_path.parent.mkdir(parents=True)
            recipe_path.write_text("{}")
            def empty_decoration(resources, known):
                resources["data/magistuarmory/tags/item/native_decoration_items.json"] = {
                    "values": []
                }
                resources["data/epic-knights/recipe/armor_decoration_recipes.json"] = {
                    "ingredients": [{"tag": "magistuarmory:native_decoration_items"}]
                }
            with patch.multiple(
                prepare, ROOT=root, SHA512=hashlib.sha512(jar.read_bytes()).hexdigest()
            ), patch.object(prepare, "registered_ids", return_value=set()), patch.object(
                prepare, "add_heraldry", side_effect=empty_decoration
            ):
                prepare.main(jar)
            self.assertFalse(recipe_path.exists())

    def test_disabled_loot_is_empty_with_original_weight(self):
        table = {"pools": [{"rolls": 3, "entries": [
            {"type": "minecraft:item", "name": "magistuarmory:barding", "weight": 3},
            {"type": "minecraft:item", "name": "magistuarmory:chainmail_horse_armor", "weight": 5},
            {"type": "empty", "weight": 92},
        ]}]}
        prepare.filter_loot(table, {"magistuarmory:chainmail_horse_armor"})
        pool = table["pools"][0]
        self.assertEqual(pool["rolls"], 3)
        self.assertEqual(pool["entries"], [
            {"type": "minecraft:empty", "weight": 3},
            {"type": "minecraft:item", "name": "magistuarmory:chainmail_horse_armor", "weight": 5},
            {"type": "empty", "weight": 92},
        ])

    def test_profile_family_and_exact_override(self):
        with tempfile.TemporaryDirectory() as directory:
            profiles = Path(directory) / "profiles.txt"
            profiles.write_text("pike.enabled=false\niron_pike.enabled=true\nchainmail.enabled=false\nheavy_crossbow.enabled=false\nrustedCrusader.enabled=false\nrustedgreathelm.enabled=true\nmaximilianHelmet.enabled=false\n")
            known = prepare.registered_ids(profiles)
            self.assertIn("magistuarmory:iron_pike", known)
            self.assertNotIn("magistuarmory:wood_pike", known)
            self.assertNotIn("magistuarmory:chainmail_helmet", known)
            self.assertNotIn("magistuarmory:heavy_crossbow", known)
            self.assertNotIn("magistuarmory:rustedcrusader_boots", known)
            self.assertIn("magistuarmory:rustedgreathelm", known)
            self.assertNotIn("magistuarmory:maximilian_helmet", known)
            self.assertIn("magistuarmory:maximilian_boots", known)
            self.assertIn("magistuarmory:medieval_bag", known)
            resources = {}
            prepare.add_heraldry(resources, known)
            for path, data in resources.items():
                if "/tags/item/" in path:
                    self.assertTrue(all(not item.startswith("magistuarmory:") or item in known
                                        for item in data["values"]))

    def test_release_weapon_and_shield_profile_keys(self):
        with tempfile.TemporaryDirectory() as directory:
            profiles = Path(directory) / "profiles.txt"
            profiles.write_text("stiletto.enabled=false\niron_stylet.enabled=true\npavise.enabled=false\nheavyCrossbow.enabled=false\n")
            known = prepare.registered_ids(profiles)
            self.assertNotIn("magistuarmory:wood_stylet", known)
            self.assertIn("magistuarmory:iron_stylet", known)
            self.assertNotIn("magistuarmory:iron_pavese", known)
            self.assertNotIn("magistuarmory:heavy_crossbow", known)

    def test_switching_profiles_removes_only_disabled_generated_definitions(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            profiles = root / "profiles.txt"
            profiles.write_text("heaterShield.enabled=false\niron_heatershield.enabled=true\n",
                                encoding="utf-8-sig")
            definitions = root / "resources/assets/magistuarmory/moddedmc/item_definitions"
            definitions.mkdir(parents=True)
            for name in ("wood_heatershield", "iron_heatershield", "local_item"):
                (definitions / f"{name}.json").write_text("{}")
            jar = root / "fixture.jar"
            with ZipFile(jar, "w"):
                pass
            with patch.multiple(prepare, ROOT=root, SHA512=hashlib.sha512(jar.read_bytes()).hexdigest()):
                prepare.main(jar, profiles)
            self.assertFalse((definitions / "wood_heatershield.json").exists())
            self.assertTrue((definitions / "iron_heatershield.json").exists())
            self.assertTrue((definitions / "local_item.json").exists())

    def test_iron_nugget_recipe_survives_without_forge_tags(self):
        # Synthetic recipe exercising the dependency in 10.18's
        # data/magistuarmory/recipe/messer_sword.json:8.
        recipe_path = "data/magistuarmory/recipe/messer_sword.json"
        recipe = {
            "type": "minecraft:crafting_shaped",
            "pattern": ["NT", "M "],
            "key": {
                "N": "#c:nuggets/iron",
                "T": "magistuarmory:iron_shortsword",
                "M": "#c:ingots/iron",
            },
            "result": {"id": "magistuarmory:messer_sword", "count": 1},
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            jar = root / "fixture.jar"
            with ZipFile(jar, "w") as archive:
                archive.writestr(recipe_path, json.dumps(recipe))
            with patch.multiple(
                prepare, ROOT=root, SHA512=hashlib.sha512(jar.read_bytes()).hexdigest()
            ), patch.object(
                prepare, "registered_ids",
                return_value={"magistuarmory:iron_shortsword", "magistuarmory:messer_sword"},
            ), patch.object(prepare, "add_heraldry"):
                prepare.main(jar)

            resources = root / "resources"
            alias = json.loads(
                (resources / "data/c/tags/item/nuggets/iron.json").read_text()
            )
            self.assertEqual(alias, {"replace": False, "values": ["minecraft:iron_nugget"]})
            imported = json.loads((resources / recipe_path).read_text())
            self.assertEqual(imported["key"]["N"], {"tag": "c:nuggets/iron"})
            self.assertEqual(imported["result"], recipe["result"])


if __name__ == "__main__":
    unittest.main()
