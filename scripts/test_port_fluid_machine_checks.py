"""Prove each phase of a fluid-fed block recipe and its idle controls."""

from pathlib import Path
import tomllib
import unittest

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/cmr-block-spout-fluid.toml"
RESULTS = TESTS / "fixtures/cmr-block-spout-results.toml"


class FluidBlockCheckpointTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(SPEC.read_text(encoding="utf-8"))
        self.machine = self.row["machine"]
        self.recipe = self.machine["fluid_recipe"]

    def render(self, recipe):
        machine = self.machine | {"fluid_recipe": recipe}
        return port_recovery.render(self.row | {"machine": machine})

    def test_active_charge_and_three_idle_controls_across_a_real_kill(self):
        self.assertEqual(port_recovery.generate(SPEC, TESTS / "scenarios", False), [])
        cases = self.render(self.recipe)
        self.assertEqual(set(cases), {"cmr-block-spout-fluid-checkpoint.txt"})
        text = next(iter(cases.values())).decode()
        self.assertIn("cmd save-all flush\nawait 30 Saved the game\ncrash\n\nstart frozen", text)
        self.assertNotIn("start-crash", text)
        first, recovered = text.split("\ncrash\n")
        self.assertNotIn("cmd setblock", recovered)
        self.assertIn("cmd tick step 25", first)
        self.assertLess(recovered.index("fluid-restored-4"), recovered.index("cmd tick step 130"))
        for phase in ("ready", "partial", "restored", "done", "reloaded"):
            checks = [s for s in text.splitlines() if f"^Storage moddedmc:fluid-{phase}-" in s]
            self.assertEqual(len(checks), 5)
            for line in checks:
                self.assertIn("unless entity @e[type=minecraft:item", line)
                self.assertIn("cmr:block_spout", line)
            finished = phase in ("done", "reloaded")
            for line in checks[:2]:
                self.assertEqual("minecraft:grass_block" in line, finished)
                if phase != "ready":
                    self.assertIn("ProcessingTicks:-1" if finished else "ProcessingTicks:76", line)
            self.assertIn("amount:500" if finished else "amount:1000", checks[0])
            self.assertEqual("unless data block 1028 202 1025 Tanks[0].TankContent.Fluid" in checks[1], finished)
            for line in checks[2:]:
                self.assertNotIn("minecraft:grass_block", line)
                if phase != "ready":
                    self.assertIn("ProcessingTicks:-1", line)
            self.assertIn("amount:499", checks[2])
            self.assertIn('id:"minecraft:lava",amount:500', checks[3])
            self.assertIn("minecraft:stone", checks[4])

    def test_rule_is_not_tied_to_one_mod_or_block_offset(self):
        recipe = self.recipe | {
            "clock": "Remaining", "owner": "example:washer", "tank": "Container.Liquid",
            "cost": 25, "input": "example:ore", "output": "example:clean", "fluid": "example:wash",
            "stations": [{"pos": [1, 6, -1], "target": [3, 6, -1], "amount": 32}],
        }
        text = next(iter(self.render(recipe).values())).decode()
        self.assertIn("if block 1 6 -1 example:washer if block 3 6 -1 example:clean", text)
        self.assertIn('Container.Liquid{id:"example:wash",amount:7}', text)
        self.assertIn("{Remaining:76}", text)

    def test_incomplete_or_ambiguous_evidence_is_rejected(self):
        stations = self.recipe["stations"]
        for change in (dict(owner="not-an-id"), dict(tank="T[0]\nstop"), dict(clock="Tanks"),
                       dict(cost=True), dict(capacity=499), dict(output=self.recipe["input"]),
                       dict(stations=[]), dict(stations=stations[2:]), dict(stations=stations[:1] * 2),
                       dict(stations=[stations[0] | {"target": stations[0]["pos"]}]),
                       dict(stations=[stations[0] | {"amount": 1001}]),
                       dict(stations=[stations[0] | {"pos": [True, 0, 1]}])):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.render(self.recipe | change)
        for change in (dict(intermediate=-1), dict(ticks=[0, 150]), dict(idle=False)):
            machine = self.machine | {"checkpoint": self.machine["checkpoint"] | change}
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(self.row | {"machine": machine})
        with self.assertRaises(ValueError):
            port_recovery.render(self.row | {"prepare": "start-crash host_before_transfer_commit"})
        with self.assertRaises(ValueError):
            port_recovery.render(self.row | {"machine": self.machine | {"outputs": []}})


class FluidByproductTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(RESULTS.read_text(encoding="utf-8"))
        self.machine = self.row["machine"]
        self.recipe = self.machine["fluid_recipe"]

    def test_datapack_runs_once_and_observes_the_exact_marked_drops_twice(self):
        self.assertEqual(port_recovery.generate(RESULTS, TESTS / "scenarios", False), [])
        cases = port_recovery.render(self.row)
        text = cases["cmr-block-spout-results-checkpoint.txt"].decode()
        self.assertEqual(text.count("datapack tests/fixtures/cmr-block-spout-results cmr-block-spout-results"), 1)
        self.assertEqual(text.count('cmd datapack enable "file/cmr-block-spout-results"'), 1)
        self.assertLess(text.index("cmd datapack enable"), text.index("cmd setblock"))
        expected = 'nbt={Item:{id:"minecraft:gold_ingot",count:2,components:{"minecraft:custom_data":{Marker:2688}}}}]'
        self.assertEqual(text.count(expected), 4)
        self.assertEqual(text.count(r"^Test passed\. Count: 2$ && execute if entity @e[type=minecraft:item,nbt="), 2)
        self.assertEqual(text.count("x=1023,dx=27,y=197,dy=6,z=1023,dz=13,nbt=!{Item:"), 2)
        for phase in ("ready", "partial", "restored", "done", "reloaded"):
            checks = [s for s in text.splitlines() if f"^Storage moddedmc:fluid-{phase}-" in s]
            self.assertEqual(len(checks), 8)
            for i, line in enumerate(checks):
                self.assertEqual(line.count("{"), line.count("}"))
                finished = i < 2 and phase in ("done", "reloaded")
                self.assertEqual(expected in line, finished)
                self.assertEqual("unless entity @e[type=minecraft:item" in line, not finished)
                self.assertEqual("minecraft:smooth_stone" in line, finished)
                if i >= 2 and phase != "ready":
                    self.assertIn("ProcessingTicks:-1", line)

    def test_result_areas_and_datapack_names_are_unambiguous(self):
        stations = self.recipe["stations"]
        for drop in (None, {}, {"count": 1}, self.recipe["drop"] | {"marker": True},
                     self.recipe["drop"] | {"count": 0}, self.recipe["drop"] | {"item": "minecraft:air"}):
            with self.subTest(drop=drop), self.assertRaises(ValueError):
                machine = self.machine | {"fluid_recipe": self.recipe | {"drop": drop}}
                port_recovery.render(self.row | {"machine": machine})
        for pack in ("../../run", "", "pack\nstart", 8, "one two", "x/y"):
            with self.subTest(pack=pack), self.assertRaises(ValueError):
                machine = self.machine | {"checkpoint": self.machine["checkpoint"] | {"datapack": pack}}
                port_recovery.render(self.row | {"machine": machine})
        nearby = [stations[0], stations[1] | {"target": [1032, 200, 1026]}]
        with self.assertRaises(ValueError):
            machine = self.machine | {"fluid_recipe": self.recipe | {"stations": nearby}}
            port_recovery.render(self.row | {"machine": machine})
