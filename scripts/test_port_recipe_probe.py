"""Read-only release inputs, query framing and conservative condition handling."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

from types import SimpleNamespace
from unittest.mock import patch

from port_crafting import ingredient
from port_pot import example as pot_example
from port_recipes import family_cases

import port_recipe_probe as probe
import port_recipe_shapes as shapes

SHAPED = {
    "type": "minecraft:crafting_shaped", "pattern": [" A", "BA"],
    "key": {"A": {"tag": "demo:plates"}, "B": ["demo:gear", {"item": "demo:part"}]},
    "result": {"item": "demo:mill", "count": 2},
}


class RecipeProbeTest(unittest.TestCase):
    def test_generated_finisher_selectors_are_post_match_and_exact(self):
        nxt = shapes.NEXT
        conditional = [{"type":"sophisticatedcore:item_enabled", "itemRegistryName":"demo:magnet"}]
        row = {"type":nxt, "neoforge:conditions":conditional, "key":{"D":"#c:plates", "U":"demo:pickup"},
               "pattern":["DUD"], "result":{"id":"demo:magnet"}}
        policy = dict(source_sha256="pin", namespace="demo",recipe_namespace="demo-native",
                      serializers=[nxt],plain_sources=[])
        def read(recipe, rules=policy):
            rel = SimpleNamespace(sha256="pin",issues={},data={"demo/recipe/alternate.json":(recipe,None)})
            return shapes.finisher_rows(rel,rules)
        self.assertEqual(read(row),[("demo-native:alternate",nxt,["demo:pickup"],"demo:magnet",None)])
        for wrong in (dict(row,pattern=["UU"]),dict(row,key={"U":"demo:pickup","D":"demo:other"}),
                      dict(row,result={"id":"demo:magnet","count":2}),dict(row,**{"neoforge:conditions":[]}),
                      dict(row,**{"neoforge:conditions":[dict(conditional[0],itemRegistryName="demo:other")]})):
            with self.subTest(wrong=wrong),self.assertRaises(ValueError):
                read(wrong)
        with self.assertRaisesRegex(ValueError,"recorded gameplay"):
            read(row,dict(policy,source_sha256="different"))
        book={"type":shapes.BOOK,"enchantment":"demo:silk_touch","level":0,"result":{"id":"demo:target"}}
        out=read(book,dict(policy,serializers=[shapes.BOOK]))
        self.assertEqual(out[0][-1],("demo:silk_touch",0))
        with self.assertRaises(ValueError):
            read(dict(book,level=True),dict(policy,serializers=[shapes.BOOK]))
        key="demo/recipe/coloring/red_cabinet.json"
        rel=SimpleNamespace(sha256="pin",issues={},data={key:({"type":shapes.RECOLOR,"ingredient":"#demo:devices",
                         "color":"red","result":"demo:red_cabinet"},None)})
        rows=shapes.finisher_rows(rel,dict(policy,recipe_namespace="demo",serializers=[shapes.RECOLOR]))
        module=shapes.finisher_module(rows).decode()
        self.assertIn('"#demo:devices"; "red"',module)
        self.assertNotIn('"blue"',module)
        # A release's default tint can produce the base id; not every output is <color>_<family>.
        rel.data[key][0]["result"]="demo:cabinet"
        rows=shapes.finisher_rows(rel,dict(policy,recipe_namespace="demo",serializers=[shapes.RECOLOR]))
        self.assertIn('"demo:cabinet", K::Recolor', shapes.finisher_module(rows).decode())

    def test_release_slots_alternatives_and_machine_roles(self):
        path = "demo/recipe/sub/item.json"
        self.assertEqual(probe.query(path, SHAPED), (
            "minecraft:crafting_shaped", "demo:sub/item", "demo:mill", "2", "0", "0",
            "", "#demo:plates", "", "demo:gear,demo:part", "#demo:plates", "", "", "", ""))
        result = {"id": "demo:alloy"}
        blasting = dict(type="minecraft:blasting", result=result, ingredient="demo:ore", experience=1.5)
        self.assertEqual(probe.query(path, blasting)[4:], ("100", "1.5", "demo:ore"))
        smithing = dict(type="minecraft:smithing_transform", result=result, addition="demo:addition",
                        base="demo:base", template="demo:template")
        self.assertEqual(probe.query(path, smithing)[6:], ("demo:template", "demo:base", "demo:addition"))
        for invalid in (dict(blasting, experience=True), dict(blasting, cookingtime=0),
                        dict(blasting, ingredient={"tag": "demo:x", "count": 2}),
                        dict(blasting, ingredient="#demo:x\tother:foo"), dict(smithing, template=""),
                        dict(SHAPED, result=dict(result, components={"damage": 1}))):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                probe.query(path, invalid)

    def test_selected_witness_refuses_unqualified_union_in_every_position(self):
        supported = ["demo:plain", {"item": "demo:alternate"}, {"tag": "demo:unloaded"}]
        self.assertEqual(ingredient(supported, {}), "demo:plain")
        self.assertEqual(probe.alternatives(supported), "demo:plain,demo:alternate,#demo:unloaded")
        self.assertEqual(ingredient([{"tag": "demo:present"}, "demo:plain"],
                                    {"demo:present": "demo:tagged"}), "demo:tagged")
        self.assertEqual(ingredient(["demo:plain", "demo:alternate", {"tag": "demo:unloaded"}],
                                    {}, avoid={"demo:plain"}), "demo:alternate")
        self.assertEqual(ingredient("#demo:outer", {"demo:outer": supported}), "demo:plain")
        with self.assertRaisesRegex(ValueError, "supply --ingredient"):
            ingredient([{"tag": "demo:unloaded"}, "demo:plain"], {})

        for unknown in (
            {"type": "demo:custom_ingredient", "item": "demo:plain"},
            {"item": "demo:plain", "components": {"minecraft:damage": 1}},
            {"tag": "demo:invalid", "count": 2},
            ["demo:nested"],
            "#not_namespaced",
        ):
            for union in ([unknown, "demo:plain"], ["demo:plain", unknown],
                          ["demo:skip", unknown, "demo:plain"]):
                with self.subTest(union=union):
                    with self.assertRaises(ValueError):
                        probe.alternatives(union)
                    with self.assertRaises(ValueError):
                        ingredient(union, {})
                    with self.assertRaises(ValueError):
                        ingredient(union, {}, avoid={"demo:skip"})

    def test_literal_item_object_never_becomes_a_tag(self):
        # The old {"item": ...} object is a literal holder. A defined tag
        # with the same spelling cannot make the malformed object valid.
        malformed = {"item": "#demo:plates"}
        tags = {"demo:plates": ["minecraft:melon_slice", "minecraft:carrot"]}
        for good in ("#demo:plates", {"tag": "demo:plates"}):
            self.assertEqual(probe.alternatives(good), "#demo:plates")
            self.assertEqual(ingredient(good, tags), "minecraft:melon_slice")
        self.assertEqual(probe.alternatives({"item": "demo:plates"}), "demo:plates")
        self.assertEqual(ingredient({"item": "demo:plates"}, tags), "demo:plates")
        with self.assertRaises(ValueError):
            ingredient(malformed, tags)
        with self.assertRaises(ValueError):
            probe.alternatives(malformed)
        for choices in ([malformed], [malformed, "demo:part"], ["demo:part", malformed]):
            with self.subTest(choices=choices):
                with self.assertRaises(ValueError):
                    probe.alternatives(choices)
                with self.assertRaises(ValueError):
                    ingredient(choices, tags)
                with self.assertRaises(ValueError):
                    ingredient(choices, tags, avoid={"demo:part"})
        path = "demo/recipe/legacy.json"
        malformed_recipe = dict(SHAPED, key={"A": malformed, "B": "demo:part"})
        with self.assertRaises(ValueError):
            probe.query(path, malformed_recipe)

        # Farmer's Delight's explicit difference ingredient uses a vegetable
        # tag minus a literal melon slice. Retain that exact grammar and choice.
        valid_difference = {"type": "neoforge:difference", "base": {"tag": "demo:plates"},
                            "subtracted": {"item": "minecraft:melon_slice"}}
        self.assertEqual(pot_example(valid_difference, tags), "minecraft:carrot")
        with self.assertRaises(ValueError):
            pot_example(dict(valid_difference, base=malformed), tags)
        with self.assertRaises(ValueError):
            pot_example({"type": "neoforge:compound",
                         "children": ["demo:part", malformed]}, tags)

    def test_recipe_scenario_reports_unqualified_union_and_component_result(self):
        valid = dict(SHAPED, key={"A": "demo:part", "B": ["demo:gear", {"tag": "demo:unloaded"}]})
        invalid_union = dict(valid, key={"A": "demo:part", "B": [
            "demo:gear", {"type": "demo:custom_ingredient", "item": "demo:special"}]})
        bad_result = dict(valid, result={"id": "demo:mill", "components": {"minecraft:damage": 1}})
        literal_tag_union = dict(valid, key={"A": "demo:part", "B": [
            "demo:gear", {"item": "#demo:unloaded"}]})
        paths = {
            "demo/recipe/valid.json": valid,
            "demo/recipe/hidden_codec.json": invalid_union,
            "demo/recipe/component_result.json": bad_result,
            "demo/recipe/literal_tag_union.json": literal_tag_union,
        }
        release = SimpleNamespace(data={path: (value, None) for path, value in paths.items()}, issues={})
        with patch("port_crafting.tag_examples", return_value={}):
            script, cases, skipped, matched = family_cases(
                Path("authored-fixture"), {}, release, "craft", list(paths))
        self.assertEqual([entry["path"] for entry in cases], ["demo/recipe/valid.json"])
        self.assertEqual(cases[0]["inputs"], {1: "demo:part", 3: "demo:gear", 4: "demo:part"})
        self.assertEqual([entry["path"] for entry in skipped],
                         ["demo/recipe/hidden_codec.json", "demo/recipe/component_result.json",
                          "demo/recipe/literal_tag_union.json"])
        self.assertIn("unsupported ingredient union choice 2", skipped[0]["reason"])
        self.assertIn("without components", skipped[1]["reason"])
        self.assertIn("unsupported ingredient union choice 2", skipped[2]["reason"])
        self.assertNotIn("demo/recipe/hidden_codec.json", script)
        self.assertNotIn("demo/recipe/component_result.json", script)
        self.assertNotIn("demo/recipe/literal_tag_union.json", script)
        self.assertEqual(matched, [])

    def test_audited_wrappers_preserve_the_release_serializer_and_reject_drift(self):
        path = "demo/recipe/upgrade.json"
        wrapped = dict(SHAPED, type="sophisticatedcore:upgrade_next_tier")
        native = probe.query(path, SHAPED)
        self.assertEqual(probe.query(path, wrapped), (wrapped["type"], *native[1:]))
        color = dict(type="refinedstorage:recoloring", color="light_blue",
                     ingredient="#demo:boxes", result="demo:light_blue_box")
        self.assertEqual(probe.query(path, color)[6:8], ("#demo:boxes", "minecraft:light_blue_dye"))
        upgrade = dict(type="refinedstorage:storage_container_upgrade", part="demo:part",
                       sources=["demo:a", "demo:b"], result="demo:box")
        self.assertEqual(probe.query(path, upgrade)[6:8], ("demo:a,demo:b", "demo:part"))
        for invalid in (dict(color, color="blue_dye"), dict(wrapped, predicate=True),
                        dict(wrapped, type="sophisticatedstorage:double_chest_tier_upgrade"),
                        dict(upgrade, sources=[]), dict(upgrade, sources=["#demo:boxes"]),
                        dict(color, result={"id": "demo:x", "components": {}})):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                probe.query(path, invalid)

    def test_variations_keep_repeated_cells_together_and_report_optional_members(self):
        with tempfile.TemporaryDirectory() as temp:
            source = Path(temp) / "tags.jar"
            with zipfile.ZipFile(source, "w") as archive:
                for name, entries in {"plates": ["#demo:inner", "demo:b"], "inner": ["demo:a"],
                                      "uncertain": [{"id": "demo:a", "required": False}]}.items():
                    archive.writestr(f"data/demo/tags/item/{name}.json", json.dumps(dict(values=entries)))
            loader = probe.Release(source)
            review = []
            path = "demo/recipe/mill.json"
            row = probe.query(path, SHAPED)
            cases = list(probe.witnesses(row, loader, path, review))
            self.assertEqual(cases[0], (row, None))
            self.assertEqual([(r[7], r[9], r[10]) for r, _ in cases[1:]], [
                ("demo:a", "demo:gear,demo:part", "demo:a"),
                ("demo:b", "demo:gear,demo:part", "demo:b"),
                ("#demo:plates", "demo:gear", "#demo:plates"),
                ("#demo:plates", "demo:part", "#demo:plates"),
            ])
            self.assertFalse(review)
            uncertain = dict(SHAPED, key={"A": "#demo:uncertain", "B": "demo:part"})
            self.assertEqual(len(list(probe.witnesses(probe.query(path, uncertain), loader, path, review))), 1)
            self.assertEqual(review[0]["ingredient"], "#demo:uncertain")

    def test_only_distinct_outcomes_need_follow_up(self):
        base = dict(path="demo/recipe/widget.json", status="conditional matched")
        a = dict(ingredient="#demo:blocks", choice="demo:a")
        b = dict(a, choice="demo:b")
        checks = [base, dict(base, variation=a), dict(base, variation=b, status="conditional no match")]
        self.assertEqual(probe.changed_inputs(checks), [
            dict(b, path=base["path"], baseline=base["status"], status="conditional no match")])

    def test_one_query_can_have_different_condition_evidence_per_release(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            records = []
            for package in ("first", "second"):
                (root / f"{package}.mmc").write_bytes(b"fixture")
                jar = root / f"{package}.jar"
                with zipfile.ZipFile(jar, "w") as archive:
                    recipe = dict(SHAPED)
                    if package == "second":
                        recipe["conditions"] = [{"type": "demo:feature"}]
                    archive.writestr("data/demo/recipes/mill.json", json.dumps(recipe))
                    disabled = dict(SHAPED, conditions=[{"type": "forge:mod_loaded", "modid": "missing"}])
                    archive.writestr("data/demo/recipes/disabled.json", json.dumps(disabled))
                    archive.writestr("data/demo/recipes/bad.json", json.dumps(dict(SHAPED, result={})))
                records.append(dict(port=f"mods/{package}", jar=str(jar)))
            directory = root / "trial"
            directory.mkdir()
            reports, queries = probe.prepare(records, directory, root, [], mods={"demo"})
            self.assertEqual(len(queries), 1)
            data = (directory / "crates" / probe.PROBE / "src/recipes.tsv").read_text()
            self.assertEqual(data.count("\n"), 1)
            self.assertEqual(len(data.rstrip("\n").split("\t")), 15)
            probe.apply_results("  ok: port_recipes 0 C\n", queries)
            self.assertEqual([r["checks"][0]["status"] for r in reports],
                             ["selectable conflict", "conditional selectable conflict"])
            self.assertEqual(reports[0]["disabled"], ["demo/recipe/disabled.json"])
            self.assertEqual(reports[0]["review"][0]["path"], "demo/recipe/bad.json")
            with self.assertRaises(ValueError):
                probe.apply_results("  ok: port_recipes 0 YZ\n", queries)
