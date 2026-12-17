"""Keep the consumable gate probe honest about state carried through restart."""

import unittest

from port_food_gate import scenario


class FoodGateScenarioTest(unittest.TestCase):
    def setUp(self):
        self.packages = ["sample-provider", "sample-foods"]
        self.item = "foods:bowl_stew"
        self.effect = "provider:fed"
        self.remainder = "minecraft:bowl"

    def test_post_restart_use_neither_reissues_inventory_nor_regrants_gate(self):
        text = scenario(self.packages, self.item, self.effect, self.remainder)
        header, before, after = text.split("\nstart\n")
        self.assertEqual(header, "mods target/mods/sample-provider.mmc target/mods/sample-foods.mmc")
        self.assertIn(f"item replace entity tester hotbar.0 with {self.item} 2", before)
        self.assertIn(f"item replace entity tester hotbar.1 with {self.item} 1", before)
        self.assertIn("bot quit\nstop\n", before)
        self.assertNotIn("item replace ", after)
        self.assertNotIn("effect give ", after)
        persisted, consume, refused = after.split("bot use-item main\n")
        self.assertIn(f'execute if data entity tester active_effects[{{id:"{self.effect}"}}]', persisted)
        self.assertIn(f'id:"{self.item}",count:2', persisted)
        self.assertIn("foodLevel", persisted)
        self.assertIn(f'id:"{self.item}",count:1', consume)
        self.assertIn(f"Found 1 matching item && clear tester {self.remainder} 0", consume)
        self.assertIn(f"effect clear tester {self.effect}", consume)
        self.assertIn(f'id:"{self.item}",count:1', refused)
        self.assertIn(f"Found 1 matching item && clear tester {self.remainder} 0", refused)
        self.assertEqual(text.count("wait 2.60\n"), 2)

    def test_use_duration_covers_the_complete_refusal_window(self):
        text = scenario(self.packages, self.item, self.effect, self.remainder, 5.0)
        self.assertEqual(text.count("wait 6.00\n"), 2)
        self.assertNotIn("@WAIT@", text)

    def test_invalid_or_self_conflicting_inputs_are_not_put_in_commands(self):
        cases = [(["sample-provider", "sample-provider"], self.item, self.effect, self.remainder, 1.6),
                 (["sample-provider\ncmd stop"], self.item, self.effect, self.remainder, 1.6),
                 (self.packages, "foods:../other", self.effect, self.remainder, 1.6),
                 (self.packages, self.item, "minecraft:saturation", self.remainder, 1.6),
                 (self.packages, self.item, self.effect, self.item, 1.6),
                 (self.packages, self.item, self.effect, self.remainder, float("nan"))]
        for args in cases:
            with self.subTest(args=args), self.assertRaises(ValueError):
                scenario(*args)
