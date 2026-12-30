import contextlib
import copy
import hashlib
import io
import json
import stat
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch
from zipfile import ZipFile, ZipInfo

from port_recipe_archive_check import checked_definitions, compare, definitions, main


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

    def test_shapeless_reordering_preserves_every_declared_ingredient(self):
        # The registered Farmer's Delight fruit salad uses two melon slices
        # and two live berry ingredients. Sorting slots must keep both counts.
        source = {
            "type": "minecraft:crafting_shapeless",
            "category": "misc",
            "ingredients": [
                {"item": "minecraft:apple"},
                {"item": "minecraft:melon_slice"},
                {"item": "minecraft:melon_slice"},
                {"tag": "c:foods/berry"},
                {"tag": "c:foods/berry"},
                {"item": "farmersdelight:pumpkin_slice"},
                {"item": "minecraft:bowl"},
            ],
            "result": {"item": "farmersdelight:fruit_salad", "count": 1},
        }
        target = source | {
            "ingredients": [
                "#c:foods/berry", "minecraft:bowl", "minecraft:melon_slice",
                "farmersdelight:pumpkin_slice", "minecraft:apple",
                "#c:foods/berry", "minecraft:melon_slice",
            ],
            "result": {"id": "farmersdelight:fruit_salad"},
        }
        kind = source["type"]
        self.assertEqual(compare({"salad": source}, {"salad": source})["matched"], {kind: 1})
        self.assertEqual(compare({"salad": source}, {"salad": target})["matched"], {kind: 1})
        # Removing one identical ingredient, changing its multiplicity, or
        # replacing a live tag with a literal must not count as coverage.
        for changes in (
            {"ingredients": target["ingredients"][:-1]},
            {"ingredients": target["ingredients"][:-1] + ["minecraft:bowl"]},
            {"ingredients": target["ingredients"][:-2] + ["c:foods/berry", "minecraft:melon_slice"]},
            {"result": {"id": "farmersdelight:fruit_salad", "count": 2}},
            {"category": "food"},
        ):
            with self.subTest(changes=changes):
                self.assertEqual(compare({"salad": source}, {"salad": target | changes})["different"], ["salad"])
        self.assertEqual(compare({"salad": source | {"show_notification": True}},
                                 {"salad": target | {"show_notification": 1}})["different"], ["salad"])

    def test_shapeless_choices_keep_groups_and_refuse_unsupported_layouts(self):
        source = {
            "type": "minecraft:crafting_shapeless",
            "ingredients": [[{"item": "minecraft:apple"}, {"tag": "c:foods/berry"}],
                            {"item": "minecraft:bowl"}],
            "result": {"id": "farmersdelight:fruit_salad"},
        }
        target = source | {"ingredients": ["minecraft:bowl", ["minecraft:apple", "#c:foods/berry"]]}
        self.assertEqual(compare({"x": source}, {"x": target})["matched"], {source["type"]: 1})
        flattened = target | {"ingredients": ["minecraft:bowl", "minecraft:apple", "#c:foods/berry"]}
        self.assertEqual(compare({"x": source}, {"x": flattened})["different"], ["x"])
        for inputs in (
            [], ["minecraft:apple"] * 10,
            [[{"item": "minecraft:apple"}, {"type": "demo:custom"}], "minecraft:bowl"],
            [{"item": "minecraft:apple", "components": {"demo:marked": True}}, "minecraft:bowl"],
        ):
            with self.subTest(inputs=inputs):
                self.assertIn("x", compare({"x": source}, {"x": target | {"ingredients": inputs}})["unverified"])
        # Explicit opaque comparisons retain their existing exact JSON path.
        self.assertEqual(compare({"x": source}, {"x": target}, [source["type"]])["different"], ["x"])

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
            name = Path(folder).resolve() / "source.jar"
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


    def test_source_coverage_exit_keeps_package_extras_advisory(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            source, package = root / "source.jar", root / "package.mmc"
            with ZipFile(source, "w") as z:
                z.writestr("data/demo/recipes/tool.json", json.dumps(self.source))
            with ZipFile(package, "w") as z:
                z.writestr("data/demo/recipe/tool.json", json.dumps(self.converted))
                z.writestr("data/demo/recipe/extra.json", json.dumps(self.converted))
            args = ["recipes", str(source), str(package), "demo",
                    "--source-sha256", hashlib.sha256(source.read_bytes()).hexdigest(),
                    "--package-sha256", hashlib.sha256(package.read_bytes()).hexdigest()]
            with patch.object(sys, "argv", args), contextlib.redirect_stdout(io.StringIO()) as out:
                self.assertFalse(main())
            self.assertEqual(json.loads(out.getvalue())["extra_in_package"], ["extra"])

    def test_nontranslated_fields_are_typed_and_precise(self):
        self.assertEqual(compare({"a": self.source | {"show_notification": True}},
                                 {"a": self.converted | {"show_notification": 1}})["different"], ["a"])
        opaque = {"type": "demo:custom", "enabled": True}
        self.assertEqual(compare({"a": opaque}, {"a": opaque | {"enabled": 1}},
                                 ["demo:custom"])["different"], ["a"])
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            rows = []
            for i, number in enumerate(("0.12500000000000001", "0.12500000000000002",
                                         "0.125000000000000010")):
                path = root / f"{i}.jar"
                with ZipFile(path, "w") as z:
                    z.writestr("data/demo/recipe/a.json",
                               '{"type":"minecraft:smelting","ingredient":"demo:ore",'
                               '"result":{"id":"demo:metal"},"experience":' + number + '}')
                rows.append(checked_definitions(path, hashlib.sha256(path.read_bytes()).hexdigest(), "demo"))
            self.assertEqual(compare(rows[0], rows[1])["different"], ["a"])
            self.assertEqual(compare(rows[0], rows[2])["matched"], {"minecraft:smelting": 1})

    def test_pinned_selected_archive_reads_and_refusals(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            path = root / "sample.jar"
            name = "data/demo/recipe/a.json"
            raw = json.dumps(self.source)
            with ZipFile(path, "w") as z:
                z.writestr(name, raw)
                z.writestr("assets/demo/irrelevant.txt", "synthetic")
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            opened = []
            original = ZipFile.open

            def record(archive, member, *args, **kwargs):
                opened.append(member.filename if isinstance(member, ZipInfo) else member)
                return original(archive, member, *args, **kwargs)

            with patch.object(ZipFile, "open", record):
                self.assertEqual(list(checked_definitions(path, digest, "demo")), ["a"])
            self.assertEqual(opened, [name])
            with patch("port_recipe_archive_check._release_stamp", side_effect=[(1,), (1,), (2,)]):
                with self.assertRaisesRegex(ValueError, "changed during analysis"):
                    checked_definitions(path, digest, "demo")
            for key, limit in (("MAX_ENTRIES", 1), ("MAX_TOTAL", len(raw.encode())),
                               ("MAX_RECIPE_JSON_BYTES", len(raw.encode()) - 1)):
                with self.subTest(key=key), patch("port_recipe_archive_check." + key, limit):
                    with self.assertRaisesRegex(ValueError, "archive limit|recipe JSON"):
                        checked_definitions(path, digest, "demo")
            for value in ('{"type":"a","type":"b"}', '{"type":"demo:x","n":NaN}'):
                with ZipFile(path, "w") as z:
                    z.writestr(name, value)
                with self.assertRaises(ValueError):
                    checked_definitions(path, hashlib.sha256(path.read_bytes()).hexdigest(), "demo")
            info = ZipInfo(name)
            info.create_system = 3
            info.external_attr = (stat.S_IFLNK | 0o777) << 16
            with ZipFile(path, "w") as z:
                z.writestr(info, raw)
            with self.assertRaisesRegex(ValueError, "nonregular recipe"):
                checked_definitions(path, hashlib.sha256(path.read_bytes()).hexdigest(), "demo")


if __name__ == "__main__":
    unittest.main()
