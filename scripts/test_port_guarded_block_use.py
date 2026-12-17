"""Guard tests must see the real hand and not let the console overtake a click."""

from copy import deepcopy
from pathlib import Path
import tomllib
import unittest

import port_recovery


TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/cmr-cooler-goggles-use.toml"


class GuardedBlockUseTest(unittest.TestCase):
    def setUp(self):
        self.fixture = tomllib.loads(SPEC.read_text())

    def test_generated_case_fences_every_click_and_checks_fields_separately(self):
        self.assertFalse(port_recovery.generate(SPEC, TESTS / "scenarios", False))
        output = port_recovery.render(self.fixture)["cmr-cooler-goggles-use.txt"].decode()
        self.assertEqual(output.count("\nbot use "), 3)
        self.assertEqual(output.count("\nbot cmd say "), 3)
        for title in ("repeat", "unrelated", "true-empty"):
            with self.subTest(title=title):
                case = output.split(f"# {title}:", 1)[1].split("\n# ", 1)[0]
                self.assertLess(case.index("-before-hand"), case.index("\nbot use "))
                self.assertLess(case.index("\nbot use "), case.index("executed command /say "))
                self.assertLess(case.index("executed command /say "), case.index("-after-hand"))
                self.assertIn("-after-field-goggles", case)
                self.assertIn("-after-field-guardtoken", case)
        self.assertIn('Slot:0b,id:"create:goggles",count:1,components:{"minecraft:custom_data":{Marker:3717}}', output)
        self.assertIn('Slot:0b,id:"minecraft:stick",count:2,components:{"minecraft:custom_data":{Marker:3718}}', output)
        self.assertIn("unless data entity tester Inventory[{Slot:1b}]", output)
        self.assertIn("unless data block 1039 200 1026 Goggles", output)
        self.assertNotIn("\nstart-crash", output)

    def test_refuses_unbounded_or_ambiguous_cases(self):
        valid = self.fixture["block_use_guard"][0]
        for bad in (
            {"name": "slash/name"}, {"slot": True}, {"slot": -106},
            {"aim": [0, 0, 0, 90, 0]}, {"aim": [0, 0, 0, 90, float("nan")]},
            {"face": "up\nbot quit"},
            {"item": {"id": "minecraft:air", "count": 1, "marker": 1}},
            {"item": {"id": "minecraft:stick", "count": 0, "marker": 1}},
            {"item": {"id": "minecraft:stick", "count": 1, "marker": True}},
            {"before": {"Goggles": True}}, {"state": "cmr:block[broken]"},
            {"after": dict(valid["after"], goggles=True)},
            {"after": dict(valid["after"], Goggles="true")},
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                fixture = deepcopy(self.fixture)
                fixture["block_use_guard"][0].update(bad)
                port_recovery.render(fixture)
        with self.assertRaises(ValueError):
            fixture = deepcopy(self.fixture)
            fixture["block_use_guard"].append(valid)
            port_recovery.render(fixture)
        with self.assertRaises(ValueError):
            port_recovery.render(dict(self.fixture, name="aux"))
