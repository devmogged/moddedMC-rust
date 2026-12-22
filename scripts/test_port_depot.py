"""Exercise release conversion, case selection and shared machine checks."""

import json
from pathlib import Path
import unittest

import port_depot
import port_jar
import port_pack


TOOL = dict(type="create:deploying", ingredients=[{"item": "minecraft:copper_block"}, {"tag": "demo:tools"}],
            keepHeldItem=True, results=[{"item": "minecraft:waxed_copper_block"}])
SAW = dict(type="create:cutting", ingredients=["minecraft:oak_log"], processingTime=80,
           results=[{"item": {"id": "minecraft:oak_planks", "count": 6}}])


class DepotTest(unittest.TestCase):
    def test_sequenced_assembly_preserves_weights_guards_and_external_steps(self):
        output = {"item": "demo:wheel", "count": 2, "chance": 120}
        mid = {"item": "demo:workpiece", "components": {"minecraft:custom_data": {"serial": 4}}}
        step = dict(type="create:deploying", ingredients=[{"item": "demo:workpiece"},
                    [{"item": "minecraft:iron_nugget"}, {"tag": "c:nuggets/zinc"}]],
                    keepHeldItem=True, results=[{"item": "demo:workpiece"}])
        external = dict(type="create_new_age:energising", energy_needed=500,
                        ingredients=[{"item": "demo:workpiece"}], results=[{"id": "demo:workpiece"}])
        condition = [{"type": "forge:mod_loaded", "modid": "test_port"}]
        source = dict(type="create:sequenced_assembly", ingredient={"tag": "c:plates/iron"},
                      conditions=condition, loops=3, transitionalItem=mid,
                      sequence=[step, external], results=[output, {"item": "demo:scrap"}])
        result = port_jar.target_recipe(source)
        self.assertEqual(result["results"], [{"id": "demo:wheel", "count": 2, "chance": 120}, {"id": "demo:scrap"}])
        self.assertEqual(result["transitional_item"], {"id": "demo:workpiece", "components": mid["components"]})
        self.assertEqual((result["loops"], result["conditions"]), (3, condition))
        self.assertEqual(result["sequence"][0]["ingredients"], step["ingredients"])
        self.assertIs(result["sequence"][0]["keep_held_item"], True)
        self.assertEqual(result["sequence"][1], external)
        self.assertEqual(result, port_jar.target_recipe(result))
        zero = {key: value for key, value in external.items() if key != "energy_needed"}
        tesla = dict(zero, type="createaddition:charging", energy=0, max_charge_rate=0)
        self.assertEqual(port_jar.target_recipe(dict(source, sequence=[zero, tesla]))["sequence"], [zero, tesla])
        for bad in (dict(source, transitional_item=mid), dict(source, loops=0),
                    dict(source, results=[output, dict(output, chance=0)]),
                    dict(source, transitionalItem=dict(mid, nbt="{}")),
                    dict(source, sequence=[dict(step, type="unknown:processor")]),
                    dict(source, sequence=[dict(step, keep_held_item=True)]),
                    dict(source, sequence=[dict(external, energy_needed=-1)]), dict(source, sequence=[dict(tesla, max_charge_rate=None)])):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_jar.target_recipe(bad)

    def test_explicit_empty_pool_imports_real_create_and_energy_assembly_fixtures(self):
        fixtures = Path(__file__).resolve().parents[1] / "tests" / "fixtures"
        examples = (
            ("create-sequenced-completion", "spent_pressure", "create:pressing"),
            ("create-external-sequence-empty", "spent_charge", "createaddition:charging"),
            ("create-external-sequence-empty", "spent_energising", "create_new_age:energising"),
        )
        for suite, name, processor in examples:
            with self.subTest(processor=processor):
                path = fixtures / suite / "data" / "assembly_test" / "recipe" / f"{name}.json"
                source = json.loads(path.read_text(encoding="utf-8"))
                result = port_jar.target_recipe(source)
                self.assertEqual(result, source)
                self.assertEqual(result["sequence"][-1]["type"], processor)
                self.assertEqual(result["results"], [])
                missing = {key: value for key, value in source.items() if key != "results"}
                bad_stage = [*source["sequence"][:-1], dict(source["sequence"][-1], results=[])]
                for bad in (missing, dict(source, results=None), dict(source, sequence=bad_stage)):
                    with self.assertRaises(ValueError):
                        port_jar.target_recipe(bad)

    def test_wrapped_saw_stack_and_filter(self):
        value = port_jar.target_recipe(SAW)
        self.assertEqual(value["processing_time"], 80)
        self.assertNotIn("processingTime", value)
        self.assertEqual(value["results"], [{"id": "minecraft:oak_planks", "count": 6}])
        case = port_depot.case_for(value, {})
        lines = list(port_depot.depot_steps([dict(path="demo/recipe/saw.json", **case)]))
        self.assertLess(lines.index("bot use 2 152 5 up main 0.6875 0.75 0.5"),
                        next(i for i, s in enumerate(lines) if "summon minecraft:item" in s))
        self.assertIn('id:"minecraft:oak_planks",count:6', "\n".join(lines))

    def test_retained_and_consumed_tools(self):
        value = port_jar.target_recipe(TOOL)
        self.assertTrue(value["keep_held_item"])
        self.assertNotIn("keepHeldItem", value)
        with self.assertRaisesRegex(ValueError, "supply --ingredient"):
            port_depot.case_for(value, {})
        keep = port_depot.case_for(value, {"demo:tools": "minecraft:wooden_axe"})
        consume = port_depot.case_for(dict(value, keep_held_item=False), {"demo:tools": "minecraft:honeycomb"})
        lines = "\n".join(port_depot.depot_steps([dict(path="one", **keep), dict(path="two", **consume)]))
        self.assertIn('if data block 2 154 5 {Deployer:{HeldItem:{id:"minecraft:wooden_axe",count:1}}}', lines)
        self.assertIn("unless data block 5 154 5 Deployer.HeldItem unless data block 5 156 5 Items[0]", lines)

    def test_conflicts_follow_the_machine_selector(self):
        one = dict(path="one", **port_depot.case_for(TOOL, {"demo:tools": "minecraft:honeycomb"}))
        two = dict(one, machine="create:item_application", path="two")
        saw = dict(path="saw", **port_depot.case_for(SAW, {}))
        reports = {"alpha": {"cases": [one, saw]}, "beta": {"cases": [
            two, dict(two, path="different", tool="minecraft:iron_axe"),
            dict(saw, path="alternate", output="minecraft:stripped_oak_log")]}}
        self.assertEqual(set(port_pack.machine_conflicts(reports)), {"one", "two"})

    def test_in_world_application_checks_shared_properties_and_cost(self):
        value = dict(TOOL, type="create:item_application")
        case = dict(path="one", **port_depot.case_for(value, {"demo:tools": "minecraft:honeycomb"}))
        props = "facing=west,waterlogged=true"
        lines = "\n".join(port_depot.application_steps([case], props))
        self.assertIn(f'{case["input"]}[{props}]', lines)
        self.assertIn(f'if block 4 152 4 {case["output"]}[{props}]', lines)
        self.assertIn("clear crafter minecraft:honeycomb 0", lines)
        self.assertIn("unless data entity crafter Inventory[{Slot:0b}]",
                      "\n".join(port_depot.application_steps([dict(case, keep=False)], None)))
        for bad in ("facing=north,facing=east", "axis=y]\nstop", ""):
            with self.assertRaisesRegex(ValueError, "unique shared"):
                list(port_depot.application_steps([case], bad))

    def test_uncertain_or_ambiguous_recipes_are_not_simplified(self):
        for recipe in (dict(TOOL, keep_held_item=False), dict(TOOL, keepHeldItem=1), dict(TOOL, wear_held_item=True),
                       dict(SAW, processing_time=30), dict(SAW, processingTime=-1), dict(SAW, ingredients=[]),
                       dict(SAW, results=[{"item": "minecraft:stick", "chance": 0.8}]),
                       dict(SAW, results=SAW["results"] * 2), dict(SAW, results=[{"id": "minecraft:oak_log"}]),
                       dict(SAW, results=[{"item": "minecraft:apple", "components": {}}])):
            with self.subTest(recipe=recipe), self.assertRaises(ValueError):
                port_depot.case_for(recipe, {"demo:tools": "minecraft:honeycomb"})
