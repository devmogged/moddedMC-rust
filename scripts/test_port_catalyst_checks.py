"""Generated Survival probes for a consumed input and a persistent catalyst."""

import json
from pathlib import Path
import tomllib
import unittest

import port_recovery


TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/cmr-fan-predicates.toml"


class CatalystProbeTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(SPEC.read_text(encoding="utf-8"))
        self.spec = self.row["machine"]["catalyst"]
        self.stations = self.spec["stations"]

    def render(self, **overrides):
        machine = {"catalyst": self.spec | overrides}
        cases = port_recovery.render(self.row | {"machine": machine})
        self.assertEqual(set(cases), {"cmr-fan-predicates-catalyst.txt"})
        return next(iter(cases.values())).decode()

    def test_survival_checkpoint_then_collect_and_boot_again(self):
        self.assertEqual(port_recovery.generate(SPEC, TESTS / "scenarios", False), [])
        first, replay = self.render().split("\ncmd save-all flush\nawait 30 Saved the game\ncrash\n")
        restored, saved = replay.split("\nbot quit\nstop\n\nstart\n")
        self.assertIn("cmd gamemode survival tester", first)
        self.assertEqual(first.count("\nbot use "), 6)
        self.assertEqual(restored.count("\nbot use "), 6)
        self.assertNotIn("bot use", saved)
        self.assertLess(first.index("catalyst-done-5 "), first.index("catalyst-done-1 "))
        for phase, text in (("ready", first), ("debit", first), ("done", first),
                            ("restored", restored), ("select", restored), ("take", restored),
                            ("saved", saved)):
            lines = [line for line in text.splitlines() if f":catalyst-{phase}-" in line]
            self.assertEqual(len(lines), 6)
            for line in lines:
                self.assertIn("campfire[lit=true]", line)
                self.assertIn("OutputBuffer.Items[0]", line)
                self.assertIn("unless entity @e[type=minecraft:item,", line)
                if phase in {"debit", "done", "restored"}:
                    self.assertIn("unless data entity tester Inventory[0]", line)
        for text in (first, restored, saved):
            self.assertIn('id:"minecraft:gold_ingot",count:4,components:{"minecraft:custom_data":{Marker:7201}}', text)
            self.assertIn('{Marker:9002,Detail:31}', text)
            self.assertIn('{Marker:9001},"minecraft:repair_cost":3', text)
        for text in (restored, saved):
            self.assertIn("Found 3 matching item && clear tester minecraft:potato 0", text)
            self.assertIn("Found 2 matching item && clear tester minecraft:soul_sand 0", text)
        self.assertIn("unless data entity tester Inventory[6]", saved)

    def test_unrelated_carrier_and_recipe(self):
        text = self.render(carrier="sample:table", held="In.Stack", buffer="Out",
                           datapack="annealing", stations=[{
                               "pos": [0, 65, -3], "site": [0, 65, -4], "block": "sample:coil",
                               "input": "sample:blank", "count": 7, "output": "sample:pin", "per_input": 3,
                           }])
        self.assertIn("datapack tests/fixtures/annealing annealing", text)
        self.assertIn("if block 0 65 -3 sample:table if block 0 65 -4 sample:coil", text)
        self.assertIn("unless data block 0 65 -3 Out[0]", text)
        self.assertIn('In.Stack{id:"sample:pin",count:21}', text)
        self.assertIn("Found 21 matching item && clear tester sample:pin 0", text)

    def test_reject_unobservable_or_overlapping_outcomes(self):
        head, *middle, tail = self.stations
        for overrides in [
            {"stations": []}, {"stations": self.stations * 2}, {"stations": [middle[0]]},
            {"stations": [head, tail | {"pos": head["site"]}]},
            {"stations": [head, tail | {"output": head["output"]}]},
            {"stations": [head | {"retain": True}]}, {"stations": [head | {"per_input": 0}]},
            {"stations": [tail | {"count": 50}]}, {"stations": [tail | {"per_input": True}]},
            {"stations": [tail | {"output": tail["input"]}]},
            {"stations": [head | {"detail": 7}]}, {"stations": [head | {"marker": False}]},
            {"stations": [head | {"repair": 0}]}, {"stations": [head | {"extra": "unknown"}]},
            {"stations": [head | {"site": [1, 0, True]}]}, {"buffer": "HeldItem.List"},
        ]:
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                self.render(**overrides)

    def test_no_commands_or_paths_in_probe_fields(self):
        station = self.stations[0]
        for overrides in [
            {"datapack": "../outside"}, {"datapack": "a\nstart"}, {"carrier": "minecraft:air"},
            {"held": "Contents run stop"}, {"buffer": "Data[0]"},
            {"stations": [station | {"input": "a:b\nstop"}]},
            {"stations": [station | {"block": "a:b[waterlogged=false] run stop"}]},
        ]:
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                self.render(**overrides)
        with self.assertRaises(ValueError):
            port_recovery.render(self.row | {"prepare": "cmd say test\ncrash"})
        with self.assertRaises(ValueError):
            port_recovery.render(self.row | {"machine": self.row["machine"] | {"checkpoint": {}}})


class CompositeFanProbeTest(unittest.TestCase):
    def test_nested_component_inputs_keep_distinct_ownership_and_refusal_witnesses(self):
        fixture = TESTS / "fixtures/cmr-fan-composite-inputs.toml"
        row = tomllib.loads(fixture.read_text(encoding="utf-8"))
        self.assertEqual(port_recovery.generate(fixture, TESTS / "scenarios", False), [])
        case, = port_recovery.render(row).values()
        text = case.decode()
        guards = {
            0: ('minecraft:sand', 1, 'Marker:7701', 'minecraft:repair_cost":4'),
            1: ('minecraft:red_sand', 1, 'Marker:7709', None),
            2: ('minecraft:potato', 1, 'Marker:7702', 'minecraft:repair_cost":3'),
            3: ('minecraft:gravel', 1, None, None),
            4: ('minecraft:gold_ingot', 4, 'Marker:7802', None),
            5: ('minecraft:diamond', 4, 'Marker:7801', None),
        }
        for phase in ("done", "restored", "take", "saved"):
            for index, (item, count, marker, extra) in guards.items():
                line = next(l for l in text.splitlines() if f":catalyst-{phase}-{index} " in l)
                self.assertIn(f'id:"{item}",count:{count}', line)
                self.assertIn("OutputBuffer.Items[0]", line)
                if marker:
                    self.assertIn(marker, line)
                if extra:
                    self.assertIn(extra, line)
        self.assertLess(text.index(":catalyst-done-5 "), text.index(":catalyst-done-0 "))
        self.assertEqual(text.count("\ncrash\n"), 1)
        self.assertEqual(text.count("\nstart\n"), 3)
        self.assertNotIn("start-crash", text)

    def test_fixture_binds_native_ingredient_codecs_and_one_unknown_exclusion(self):
        recipes = TESTS / "fixtures/cmr-fan-composite-inputs/data/cmr_test/recipe"
        guards = {
            p.stem: json.loads(p.read_text(encoding="utf-8"))["ingredients"][0]
            for p in recipes.glob("*.json")
        }
        diff = guards["exclusion"]
        self.assertEqual(diff["type"], "neoforge:difference")
        self.assertEqual(diff["base"]["type"], "neoforge:intersection")
        self.assertEqual(diff["base"]["children"][1]["components"], {"minecraft:custom_data": {"Marker": 7701}})
        self.assertEqual(diff["subtracted"]["components"], {"minecraft:repair_cost": 4})
        self.assertEqual(guards["union"]["type"], "neoforge:compound")
        self.assertTrue(guards["union"]["ingredients"][1]["strict"])
        self.assertEqual(guards["unhandled_exclusion"]["subtracted"]["type"], "cmr_test:unknown_guard")
