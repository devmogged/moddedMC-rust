"""Require a positive and a negative full-hunger native gameplay guard."""

import unittest

from port_native import eating_steps


def food(always, *, bottle=None, duration=1.6, effects=()):
    components = {
        "minecraft:food": {"nutrition": 4, "saturation": 2.0, "can_always_eat": always},
        "minecraft:consumable": {"consume_seconds": duration, "on_consume_effects": effects},
    }
    if bottle:
        components["minecraft:use_remainder"] = {"id": bottle, "count": 1}
    return {"components": components}


class FoodUseTest(unittest.TestCase):
    def guard(self, items):
        script = list(eating_steps(items))
        return script[:script.index("cmd tick rate 100")]

    def test_full_hunger_guard_precedes_the_hungry_positive_control(self):
        guard = self.guard({
            "fixture:cooked": food(False, bottle="minecraft:bowl", duration=2.4),
            "fixture:stew": food(True, bottle="minecraft:bowl"),
        })
        self.assertIn("cmd tick rate 20", guard)
        self.assertEqual(guard.count("bot use-item main"), 2)
        self.assertEqual(sum("data get entity tester foodLevel" in step for step in guard), 3)
        refusal = guard.index("cmd item replace entity tester hotbar.0 with fixture:cooked 1")
        acceptance = guard.index("cmd item replace entity tester hotbar.0 with fixture:stew 1")
        self.assertIn("wait 3.40", guard[refusal:acceptance])
        self.assertIn("await-cmd 3 Found 1 matching item && clear tester * 0", guard[refusal:acceptance])
        self.assertTrue(any('Slot:0b,id:"minecraft:bowl",count:1' in step for step in guard[acceptance:]))

    def test_samples_are_bounded_and_prefer_a_returning_container(self):
        guard = self.guard({
            "a:plain": food(False),
            "a:boxed": food(False, bottle="minecraft:bowl"),
            "b:plain": food(True),
            "b:bottled": food(True, bottle="minecraft:glass_bottle"),
        })
        self.assertEqual(guard.count("bot use-item main"), 2)
        self.assertEqual(sum("cmd item replace" in step for step in guard), 2)
        self.assertIn("cmd item replace entity tester hotbar.0 with a:boxed 1", guard)
        self.assertIn("cmd item replace entity tester hotbar.0 with b:bottled 1", guard)

    def test_nonfood_adds_no_use_phase_and_empty_return_is_checked(self):
        self.assertEqual(list(eating_steps({"fixture:widget": {"components": {}}})), [])
        guard = self.guard({"fixture:plain": food(True)})
        self.assertIn("await-cmd 5 ^Test passed$ && execute unless data entity tester Inventory[{Slot:0b}]", guard)
        self.assertIn("await-cmd 3 ^No items were found on player tester && clear tester * 0", guard)

    def test_full_hunger_matches_every_guaranteed_effect_and_denies_effect_leaks(self):
        effects = [
            {"type": "apply_effects", "probability": 1.0, "effects": [
                {"id": "minecraft:night_vision", "duration": 400},
                {"id": "minecraft:regeneration", "duration": 100},
                {"id": "minecraft:speed", "duration": 20},
            ]},
            {"type": "apply_effects", "probability": 0.3, "effects": [
                {"id": "minecraft:hunger", "duration": 400},
            ]},
        ]
        guard = self.guard({"fixture:normal": food(False, effects=effects),
                            "fixture:always": food(True, effects=effects)})
        for condition in ("if", "unless"):
            command = ("await-cmd 3 ^Test passed$ && execute "
                       f'{condition} data entity tester active_effects[{{id:"minecraft:night_vision"}}] '
                       f'{condition} data entity tester active_effects[{{id:"minecraft:regeneration"}}]')
            self.assertIn(command, guard)
        self.assertFalse(any("minecraft:speed" in line or "minecraft:hunger\"" in line for line in guard))
