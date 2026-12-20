"""Controls for loader-extension fields that cannot be inferred from loaded mods."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from types import SimpleNamespace

from port_conditions import enabled, predicate
from port_jar import Release, plan, reason, target_recipe
from port_recipes import machine_fluid_resources, machine_recipe_policy, resolve_conditions


NEO = "neoforge:conditions"
BOOKSHELF = "bookshelf:load_conditions"
MOD_LOADED = {"type": "neoforge:mod_loaded", "modid": "botanypots"}
BLOCK_EXISTS = {"type": "bookshelf:block_exists", "values": ["veggiesdelight:bellpepper_crop"]}
NAME = "veggiesdelight/recipe/integration/botany/bellpepper.json"
UNSUPPORTED = f"unsupported loader condition field: {BOOKSHELF}"


class SecondaryConditionTest(unittest.TestCase):
    def test_opaque_extension_is_not_resolved_by_either_mod_set(self):
        recipe = {NEO: [MOD_LOADED], BOOKSHELF: [BLOCK_EXISTS]}
        for mods in ({"botanypots"}, set()):
            with self.subTest(mods=mods), self.assertRaises(ValueError) as error:
                enabled(recipe, mods)
            self.assertEqual(str(error.exception), UNSUPPORTED)
        with self.assertRaisesRegex(ValueError, "bookshelf:load_conditions"):
            predicate(recipe, live_tags=True)

    def test_extension_rejection_is_not_tied_to_one_namespace_or_body(self):
        for key in (BOOKSHELF, "another:load_conditions"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, key):
                predicate({key: []})

    def test_cross_loader_equivalence_and_unrelated_metadata_are_preserved(self):
        recipe = {NEO: [MOD_LOADED], "fabric:load_conditions": [
            {"condition": "fabric:all_mods_loaded", "values": ["botanypots"]}],
            "bookshelf:load_conditions_note": "not a loader gate"}
        self.assertTrue(enabled(recipe, {"botanypots"}))
        self.assertFalse(enabled(recipe, set()))

    def test_trial_does_not_strip_or_activate_an_opaque_recipe(self):
        # Shape of the two gates on the pinned Veggies Delight 1.9.3 recipe.
        for gates in ({NEO: [MOD_LOADED], BOOKSHELF: [BLOCK_EXISTS]}, {BOOKSHELF: [BLOCK_EXISTS]}):
            value = {"type": "botanypots:block_derived_crop", "block": "veggiesdelight:bellpepper_crop",
                     "input": {"item": "veggiesdelight:bellpepper_seeds"}, **gates}
            original = (value, b"source sentinel")
            release = SimpleNamespace(data={NAME: original}, issues={}, converted={}, inline_bucket=1000)
            with self.subTest(gates=list(gates)):
                self.assertEqual(resolve_conditions(release, [NAME], {"botanypots"}, None), {})
                self.assertIs(release.data[NAME], original)
                self.assertEqual(release.issues, {NAME: UNSUPPORTED})
                self.assertEqual(release.converted, {})

    def test_supported_crafting_type_is_held_at_direct_release_intake(self):
        plain = {"type": "minecraft:crafting_shapeless", "ingredients": ["carrot"],
                 "result": {"id": "minecraft:golden_carrot"}}
        held = dict(plain, **{BOOKSHELF: [BLOCK_EXISTS]})
        stem = "example/recipe/"
        normal_name, held_name = stem + "normal.json", stem + "held.json"
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "sample.jar"
            original_bytes = json.dumps(held, separators=(",", ":")).encode()
            with zipfile.ZipFile(path, "w") as out:
                out.writestr("data/" + normal_name, json.dumps(plain))
                out.writestr("data/" + held_name, original_bytes)
            for normalize in (True, False):
                with self.subTest(normalize=normalize):
                    release = Release(path, normalize=normalize)
                    rows = dict((row["path"], row["status"]) for row, _ in plan(
                        release, None, None, [normal_name, held_name], set()))
                    self.assertEqual(rows, {normal_name: "add", held_name: UNSUPPORTED})
                    self.assertEqual(release.data[held_name], (held, original_bytes))
                    self.assertNotIn(held_name, release.converted)
            self.assertIsNone(reason(normal_name, plain, set()))
            self.assertEqual(reason(held_name, held, set()), UNSUPPORTED)
            self.assertIs(target_recipe(held), held)
            self.assertEqual(target_recipe(plain)["ingredients"], ["minecraft:carrot"])

    def test_supported_machine_family_rejects_sole_opaque_root(self):
        name = "example/recipe/mix.json"
        recipe = {"type": "create:mixing", BOOKSHELF: [BLOCK_EXISTS]}
        release = SimpleNamespace(data={name: (recipe, b"source")}, issues={})
        rules = {"codec": "create_processing", "loader": "native", "return_generation": False,
                 "types": ["create:mixing"], "rust_module": "recipes", "book": "Book"}
        with self.assertRaisesRegex(ValueError, f"{name}: unsupported machine"):
            machine_recipe_policy(release, rules)

    def test_fluid_resources_hold_opaque_root_for_either_policy(self):
        name = "example/recipe/spout.json"
        recipe = {"type": "create:filling", BOOKSHELF: [BLOCK_EXISTS]}
        release = SimpleNamespace(data={name: (recipe, b"source")}, issues={})
        rules = {"fluid_recipes": {"namespace": "example", "serializers": ["create:filling"],
                                  "conditions": "preserve"}}
        with self.assertRaisesRegex(ValueError, UNSUPPORTED):
            machine_fluid_resources(release, rules)
        rules["fluid_recipes"]["conditions"] = "unconditional"
        with self.assertRaisesRegex(ValueError, "no example sized-fluid recipes"):
            machine_fluid_resources(release, rules)

    def test_fluid_rewrite_keeps_the_source_order_for_known_gates(self):
        name = "example/recipe/burn.json"
        fabric = "fabric:load_conditions"
        source = {NEO: [MOD_LOADED], fabric: [
            {"condition": "fabric:all_mods_loaded", "values": ["botanypots"]}]}
        rules = {"fluid_recipes": {"namespace": "example", "serializers": ["createaddition:liquid_burning"],
                                  "conditions": "preserve"}}
        for order in ((NEO, fabric), (fabric, NEO)):
            with self.subTest(order=order):
                recipe = {"type": "createaddition:liquid_burning",
                          "ingredients": [{"fluid": "minecraft:lava", "amount": 1000}],
                          **{k: source[k] for k in order}}
                release = SimpleNamespace(data={name: (recipe, b"source")}, issues={}, inline_bucket=1000)
                result = json.loads(machine_fluid_resources(release, rules)["resources/data/" + name])
                self.assertEqual([k for k in result if k in source], list(order))
                self.assertEqual({k: result[k] for k in order}, source)
                self.assertEqual(result["ingredients"], [
                    {"type": "fluid_stack", "fluid": "minecraft:lava", "amount": 1000}])
