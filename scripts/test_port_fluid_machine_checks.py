"""Prove each phase of a fluid-fed block recipe and its idle controls."""

import json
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


class FluidBlockPropertiesTest(unittest.TestCase):
    def setUp(self):
        self.spec = TESTS / "fixtures/cmr-block-spout-properties.toml"
        self.row = tomllib.loads(self.spec.read_text(encoding="utf-8"))
        self.machine = self.row["machine"]
        self.recipe = self.machine["fluid_recipe"]

    def render(self, **fields):
        machine = self.machine | {"fluid_recipe": self.recipe | fields}
        return next(iter(port_recovery.render(self.row | {"machine": machine}).values())).decode()

    def test_exact_state_keeps_base_id_matching_and_survives_saved_checkpoint(self):
        self.assertEqual(port_recovery.generate(self.spec, TESTS / "scenarios", False), [])
        source, other, idle = self.recipe["stations"]
        text = self.render()
        for phase in ("ready", "partial", "restored", "done", "reloaded"):
            prefix = f"^Storage moddedmc:fluid-{phase}-"
            checks = [line for line in text.splitlines() if prefix in line]
            self.assertEqual(len(checks), 3)
            finished = phase in {"done", "reloaded"}
            for index, station in enumerate((source, other, idle)):
                expected = station["result"] if finished and station is not idle else station["block"]
                self.assertIn(f"if block {' '.join(map(str, station['target']))} {expected} ", checks[index])
                self.assertEqual("amount:500" in checks[index], finished and station is source)
                self.assertEqual("unless data block" in checks[index], finished and station is other)
        self.assertLess(text.index("cmd save-all flush"), text.index("\ncrash\n"))

    def test_state_expectations_do_not_change_the_recipe_or_step_language(self):
        station = self.recipe["stations"][0]
        for mutation in (
            {"block": "minecraft:oak_trapdoor[facing=east,facing=west]"},
            {"block": "minecraft:oak_trapdoor[open=true] run stop"},
            {"block": "minecraft:oak_trapdoor[]"},
            {"result": "minecraft:oak_stairs[facing=east]"},
            {"result": "minecraft:spruce_stairs[waterlogged=true]\nstart"},
            {"result": "minecraft:spruce_stairs[facing=east", "amount": 249},
            {"amount": 249}, {"fluid": "minecraft:lava"},
        ):
            with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                self.render(stations=[station | mutation])

    def test_incompatible_domain_fixture_keeps_the_declared_default(self):
        path = TESTS / "fixtures/cmr-block-spout-property-domains.toml"
        self.assertEqual(port_recovery.generate(path, TESTS / "scenarios", False), [])
        row = tomllib.loads(path.read_text(encoding="utf-8"))
        text = next(iter(port_recovery.render(row).values())).decode()
        for phase in ("done", "reloaded"):
            for index in (0, 1):
                witness = next(line for line in text.splitlines() if f"fluid-{phase}-{index} " in line)
                self.assertIn("minecraft:spruce_stairs[facing=north,half=bottom,shape=straight,waterlogged=false]", witness)


class DefaultBlockInputsFixtureTest(unittest.TestCase):
    def setUp(self):
        self.spec = TESTS / "fixtures/cmr-block-spout-default-inputs.toml"
        self.row = tomllib.loads(self.spec.read_text(encoding="utf-8"))

    def test_seeded_checkpoint_tracks_default_input_guards_and_exact_debit(self):
        self.assertEqual(port_recovery.generate(self.spec, TESTS / "scenarios", False), [])
        raw, = port_recovery.render(self.row).values()
        text = raw.decode()
        self.assertEqual(text.count("# -Seed 1798114744109725866"), 1)
        self.assertLess(text.index("typed-spout-fresh"), text.index("fluid-ready-0"))
        ready = next(line for line in text.splitlines() if "typed-spout-fresh" in line)
        self.assertEqual(ready.count("{ProcessingTicks:-1}"), 6)
        self.assertIn("cmd save-all flush\nawait 30 Saved the game\ncrash\n\nstart frozen", text)
        stations = self.row["machine"]["fluid_recipe"]["stations"]
        for phase in ("ready", "partial", "restored", "done", "reloaded"):
            rows = [line for line in text.splitlines() if f"fluid-{phase}-" in line]
            self.assertEqual(len(rows), 6)
            for index, (step, station) in enumerate(zip(rows, stations)):
                # Keep the full input state and charge at all pre-completion
                # checkpoints and for every guard, not just absence of output.
                done = phase in {"done", "reloaded"} and index < 2
                block = station["result"] if done else station["block"]
                self.assertIn(f"if block {' '.join(map(str, station['target']))} {block} ", step)
                amount = station["amount"] - (250 if done else 0)
                if amount:
                    fluid = station.get("fluid", "minecraft:water")
                    self.assertIn(f'{{id:"{fluid}",amount:{amount}}}', step)
                else:
                    self.assertIn("unless data block", step)
                if phase != "ready":
                    clock = 76 if index < 2 and not done else -1
                    self.assertIn(f"{{ProcessingTicks:{clock}}}", step)
                self.assertIn("unless entity @e[type=minecraft:item,", step)

    def test_datapack_distinguishes_default_matches_from_unrepresentable_guards(self):
        root = TESTS / "fixtures/cmr-block-spout-default-inputs/data/cmr_test/recipe"
        recipes = {p.stem: json.loads(p.read_text(encoding="utf-8"))["ingredients"]
                   for p in root.glob("*.json")}
        item, fluid = recipes["default_size"]
        self.assertEqual(item["type"], "neoforge:intersection")
        self.assertEqual(item["children"][1]["components"], {"minecraft:max_stack_size": 64})
        self.assertEqual(fluid["type"], "neoforge:single")
        fluid, excluded = recipes["exclude_defaults"]
        self.assertEqual(fluid["type"], "neoforge:tag")
        self.assertEqual(excluded["subtracted"]["components"], {"minecraft:max_stack_size": 64})
        self.assertEqual(recipes["absent_custom_payload"][0]["components"], {"minecraft:custom_data": {"Permit": 1}})
        self.assertEqual(recipes["unknown_negative_codec"][0]["subtracted"]["type"], "cmr_test:unimplemented_guard")
