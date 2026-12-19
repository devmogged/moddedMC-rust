"""Check mechanical grids, recipe overlap and independent processing drops."""

import json
import unittest
from types import SimpleNamespace

import port_basin
import port_depot
import port_grinding
import port_jar
import port_mechanical
import port_pack
import port_processing
import port_recipes


PATTERN = {
    "type": "create:mechanical_crafting",
    "pattern": ["      ", "  A  B", "  B  B"],
    "key": {"A": {"item": "demo:gear"}, "B": {"tag": "demo:plates"}},
    "acceptMirrored": True,
    "result": {"item": "demo:shaft", "count": 2},
}
TAGS = {"demo:plates": "demo:sheet"}


class MechanicalTest(unittest.TestCase):
    def test_generated_fluid_files_follow_the_pinned_namespace_not_the_players_directory(self):
        source = {"type": "createaddition:liquid_burning", "ingredients": [
            {"type": "neoforge:single", "fluid": "lava"}], "burn_time": 90, "results": []}
        entry = source, json.dumps(source).encode()
        release = SimpleNamespace(inline_bucket=1000, issues={}, data={
            "demo/recipe/extra/subfolder.json": entry, "other/recipe/oil.json": entry,
            "demo/recipe/compat/legacy.json": ({"type": source["type"], "input": {}}, b"")})
        rule = {"fluid_recipes": {"namespace": "demo", "serializers": [source["type"]],
                                  "conditions": "preserve", "exclude_prefix": "compat/"}}
        files = port_recipes.machine_fluid_resources(release, rule)
        self.assertEqual(set(files), {"resources/data/demo/recipe/extra/subfolder.json"})
        self.assertEqual(json.loads(next(iter(files.values())))["ingredients"], [
            {"type": "neoforge:single", "fluid": "minecraft:lava", "amount": 1000}])
        rule["fluid_recipes"]["serializers"].append("create:filling")
        with self.assertRaisesRegex(ValueError, "no demo sized-fluid recipes for create:filling"):
            port_recipes.machine_fluid_resources(release, rule)
        rule["fluid_recipes"]["serializers"] = [source["type"], source["type"]]
        with self.assertRaisesRegex(ValueError, "supported fluid consumers"):
            port_recipes.machine_fluid_resources(release, rule)
        rule["fluid_recipes"]["serializers"] = [source["type"]]
        rule["fluid_recipes"].pop("exclude_prefix")
        with self.assertRaisesRegex(ValueError, "expected one sized fluid input"):
            port_recipes.machine_fluid_resources(release, rule)

    def test_sized_fluids_generate_for_mixing_spouting_and_fuel(self):
        water = {"type": "neoforge:single", "fluid": "water"}
        base = {"type": "create:mixing", "ingredients": [{"item": "demo:thorium"}, water],
                "results": [{"id": "demo:thorium", "count": 2}]}
        self.assertEqual(port_jar.target_recipe(base)["ingredients"][1], dict(water, fluid="minecraft:water", amount=1000))
        source = {"type": "neoforge:components", "fluids": ["water", "demo:tea"], "components": {}, "strict": True}
        spout = dict(base, type="create:filling", ingredients=[{"item": "demo:cup"}, source], results=[{"id": "demo:drink"}])
        self.assertEqual(port_jar.target_recipe(spout)["ingredients"][1], dict(source, fluids=["minecraft:water", "demo:tea"], amount=1000))
        gate = [{"type": "neoforge:tag_empty", "tag": "c:example"}]
        fuel = {"type": "createaddition:liquid_burning", "neoforge:conditions": gate, "burn_time": 10000,
                "ingredients": [{"type": "neoforge:tag", "tag": "c:fuel", "amount": 375}], "results": []}
        self.assertEqual(port_jar.target_recipe(fuel), fuel)
        for invalid in [0, -1, None, False, 1.5, 2**31]:
            with self.assertRaises(ValueError):
                port_jar.target_recipe(dict(base, ingredients=[dict(water, amount=invalid)]))
        for raw, output, bucket in [(water, False, 81000), ({"fluid": "water"}, False, 1000), ({"fluid": "water"}, True, 1000)]:
            with self.assertRaises(ValueError):
                port_basin.convert_fluid(raw, output, bucket)

    def test_an_asymmetric_grid_keeps_internal_gaps_and_both_orientations(self):
        recipe = port_jar.target_recipe(PATTERN)
        self.assertEqual(recipe["result"], {"id": "demo:shaft", "count": 2})
        self.assertTrue(recipe["accept_mirrored"])
        self.assertNotIn("acceptMirrored", recipe)
        case = dict(path="demo/recipe/shaft.json", **port_mechanical.case_for(recipe, TAGS))
        normal, reverse = port_mechanical.orientations(case)
        self.assertEqual(normal[0], ("demo:gear", None, None, "demo:sheet"))
        self.assertEqual(reverse[0], ("demo:sheet", None, None, "demo:gear"))
        steps = list(port_mechanical.mechanical_steps([case]))
        # The right edge facing north has the smaller world X. Hoppers above
        # one another would feed the bottom row first and corrupt the pattern.
        self.assertIn("cmd item replace block 10 153 4 container.0 with demo:gear 1", steps)
        self.assertIn("cmd item replace block 10 152 6 container.0 with demo:sheet 1", steps)
        self.assertIn("cmd item replace block 7 153 8 container.0 with demo:gear 1", steps)
        self.assertEqual(sum('id:"demo:shaft",count:2' in line for line in steps), 2)
        symmetric = port_mechanical.case_for(dict(recipe, pattern=["BABBAB"]), TAGS)
        self.assertEqual(len(list(port_mechanical.orientations(symmetric))), 1)

    def test_mirrored_competitors_are_reported_only_when_accepted(self):
        one = dict(path="one", **port_mechanical.case_for(PATTERN, TAGS))
        other = dict(one, path="two", grid=[r[::-1] for r in one["grid"]], accept_mirrored=False)
        reports = {"demo": {"cases": [one, other]}}
        self.assertEqual(set(port_pack.machine_conflicts(reports)), {"one", "two"})
        one["accept_mirrored"] = False
        self.assertFalse(port_pack.machine_conflicts(reports))

    def test_invalid_or_ambiguous_recipes_are_rejected(self):
        for recipe in (dict(PATTERN, pattern=["AB", "A"]), dict(PATTERN, pattern=["AB" * 5]),
                       dict(PATTERN, pattern=["A "]), dict(PATTERN, pattern=["BAA", "BCB"]),
                       dict(PATTERN, accept_mirrored=False), dict(PATTERN, acceptMirrored=1),
                       dict(PATTERN, key={"A": [{"item": "demo:gear"}, {"custom": 1}], "B": "demo:sheet"}),
                       dict(PATTERN, extra=1), dict(PATTERN, result={"item": "demo:shaft", "nbt": {}})):
            with self.subTest(recipe=recipe), self.assertRaises(ValueError):
                port_mechanical.normalize(recipe)
        with self.assertRaisesRegex(ValueError, "supply --ingredient"):
            port_mechanical.case_for(PATTERN, {})

    def test_polishing_requires_a_single_durability_loss(self):
        recipe = {"type": "create:sandpaper_polishing", "ingredients": [{"item": "demo:rough"}],
                  "results": [{"item": {"id": "demo:polished"}}]}
        case = dict(path="polish", **port_depot.case_for(recipe, {}))
        steps = "\n".join(port_depot.depot_steps([case]))
        self.assertIn('HeldItem:{id:"create:sand_paper",count:1}', steps)
        self.assertIn('Deployer.HeldItem.components."minecraft:damage"\nawait 3 block data: 1$', steps)
        competing = dict(case, path="deploy", machine="create:deploying")
        self.assertEqual(set(port_pack.machine_conflicts({"test": {"cases": [case, competing]}})),
                         {"polish", "deploy"})

    def test_basin_ingredients_can_draw_repeatedly_from_the_same_slot(self):
        recipe = dict(type="create:compacting", ingredients=["demo:core"] + ["demo:block"] * 10,
                      heat_requirement="superheated", results=[{"id": "demo:result"}])
        case = dict(path="charge", **port_basin.case_for(recipe, {}, {}, {}))
        self.assertEqual(case["items"], {"demo:core": 1, "demo:block": 10})
        self.assertIn('{"Slot":1,"id":"demo:block","count":10}', "\n".join(port_basin.basin_steps([case])))
        port_basin.normalize(dict(recipe, ingredients=["demo:block"] * 64))
        with self.assertRaisesRegex(ValueError, "basin input size"):
            port_basin.normalize(dict(recipe, ingredients=["demo:block"] * 65))
        with self.assertRaisesRegex(ValueError, "nine basin item slots"):
            port_basin.case_for(dict(recipe, ingredients=[f"demo:i{i}" for i in range(10)]), {}, {}, {})

    def test_independent_drops_of_the_same_item_need_unambiguous_counts(self):
        results = [{"id": "demo:dust", "chance": 0.2}, {"id": "demo:dust", "chance": 0.08, "count": 4}]
        recipe = dict(type="create:crushing", processing_time=250, ingredients=["demo:ore"], results=results)
        case = dict(path="dust", **port_processing.case_for(recipe, {}, fan=False))
        self.assertEqual(max(case["stacks"]), 3)
        self.assertLess(0.92 ** sum(case["stacks"]), 1e-10)
        self.assertIsNone(port_processing.roll_counts([1, 4], 4))
        self.assertIsNone(port_processing.roll_counts([1, 2, 3], 1))
        counts = port_processing.roll_counts([1, 4], 3)
        self.assertEqual([counts[k] for k in (0, 3, 4, 13)], [0, 1, 2, 3])
        steps = list(port_grinding.result_steps("1 2 3", "Inventory.Items", case["products"], 3, 0))
        for amount, flags in [(1, [0]), (4, [1]), (5, [0, 1])]:
            scores = [s.split("players add ")[1].split()[0] for s in steps if f"count:{amount}}}" in s]
            self.assertEqual(scores, [f"#hit0_0_{n}" for n in flags])
        self.assertLess(0.996 ** port_basin.sample_size(0.004), 1e-10)
        with self.assertRaises(ValueError):
            port_basin.sample_size(1e-300)
