"""Controls for loader-extension fields that cannot be inferred from loaded mods."""

import unittest
from types import SimpleNamespace

from port_conditions import enabled, predicate
from port_recipes import resolve_conditions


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
