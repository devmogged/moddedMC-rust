import copy
import hashlib
import io
import json
import os
import tempfile
import unittest
from zipfile import ZipFile

from port_recipe_archive_check import checked_definitions, compare, definitions


class RecipeArchiveCheck(unittest.TestCase):
    def setUp(self):
        self.source = {
            "type": "minecraft:crafting_shaped",
            "pattern": [" A", " B"],
            "key": {
                "A": {"item": "minecraft:iron_ingot"},
                "B": {"tag": "minecraft:planks"},
            },
            "result": {"item": "demo:tool", "count": 2},
        }
        self.converted = {
            "type": "minecraft:crafting_shaped",
            "pattern": ["A", "B"],
            "key": {"A": "minecraft:iron_ingot", "B": "#minecraft:planks"},
            "result": {"id": "demo:tool", "count": 2},
        }

    def test_normalized_recipe_keeps_grid_and_exposes_extras(self):
        result = compare(
            {"tool": self.source}, {"tool": self.converted, "bonus": self.converted}
        )
        self.assertEqual(result["matched"], {"minecraft:crafting_shaped": 1})
        self.assertEqual(result["extra_in_package"], ["bonus"])

    def test_wrong_item_count_orientation_and_type_do_not_pass(self):
        for update in [
            {"pattern": ["B", "A"]},
            {"pattern": ["AB"]},
            {"result": {"id": "demo:tool"}},
            {"key": {"A": "#minecraft:iron_ingot", "B": "#minecraft:planks"}},
            {"group": "different"},
        ]:
            with self.subTest(update=update):
                self.assertEqual(
                    compare({"x": self.source}, {"x": self.converted | update})[
                        "different"
                    ],
                    ["x"],
                )
        self.assertEqual(compare({"x": self.source}, {})["missing"], ["x"])
        self.assertIn(
            "x",
            compare({"x": self.source}, {"x": {"type": "demo:other"}})["unverified"],
        )

    def test_cooking_time_xp_and_exact_custom_fields(self):
        cook = {
            "type": "minecraft:campfire_cooking",
            "ingredient": {"item": "demo:ore"},
            "result": "demo:metal",
            "cookingtime": 40,
            "experience": 0.25,
        }
        cooked = cook | {"ingredient": "demo:ore", "result": {"id": "demo:metal"}}
        other = {
            "type": "demo:crucible",
            "required_heat_level": 3,
            "processing_time": 100,
        }
        src = {"a": cook, "b": other}
        self.assertEqual(
            sum(
                compare(src, {"a": cooked, "b": other}, ["demo:crucible"])[
                    "matched"
                ].values()
            ),
            2,
        )
        for update in ({"cookingtime": 41}, {"experience": 0.125}):
            self.assertEqual(
                compare({"a": cook}, {"a": cooked | update})["different"], ["a"]
            )
        self.assertIn("b", compare(src, {"b": other})["unverified"])
        self.assertEqual(
            compare(src, {"b": other | {"required_heat_level": 2}}, ["demo:crucible"])[
                "different"
            ],
            ["b"],
        )

    def test_cannot_hide_changed_ingredient_component(self):
        value = copy.deepcopy(self.source)
        value["key"]["A"]["components"] = {"demo:charged": True}
        self.assertIn("x", compare({"x": value}, {"x": self.converted})["unverified"])

    def test_duplicate_id_and_wrong_exact_archive_are_rejected(self):
        z = io.BytesIO()
        with ZipFile(z, "w") as f:
            for family in ("recipes", "recipe"):
                f.writestr(f"data/demo/{family}/a.json", json.dumps(self.source))
        z.seek(0)
        with ZipFile(z) as f, self.assertRaisesRegex(ValueError, "duplicate recipe"):
            definitions(f, "demo")
        with tempfile.TemporaryDirectory() as folder:
            name = os.path.join(folder, "source.jar")
            with open(name, "wb") as f:
                f.write(z.getvalue())
            with self.assertRaisesRegex(ValueError, "wrong archive"):
                checked_definitions(name, "0" * 64, "demo")
            self.assertEqual(
                checked_definitions(
                    name, hashlib.sha256(z.getvalue()).hexdigest(), "elsewhere"
                ),
                {},
            )


if __name__ == "__main__":
    unittest.main()
