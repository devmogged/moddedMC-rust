"""Drift and rejected-input checks for sided machine recovery fixtures."""

from pathlib import Path
import tomllib
import unittest

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/cmr-smithing-automation.toml"


class SidedRecoveryTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(SPEC.read_text(encoding="utf-8"))

    def test_sided_machines_observe_both_banks_before_and_after_recovery(self):
        self.assertEqual(port_recovery.generate(SPEC, TESTS / "scenarios", False), [])
        cases = port_recovery.render(self.row)
        self.assertEqual(len(cases), 16)
        for route in ("push", "pull", "dropper", "cart"):
            for point in ("normal", "before-transfer-commit", "after-transfer-commit",
                          "before-transfer-retirement"):
                with self.subTest(route=route, point=point):
                    text = cases[f"{self.row['name']}-{route}-{point}.txt"].decode()
                    first, second = text.split("\nstart frozen\n")[1].split("\nstart\n")
                    saved, resumed = first.split("cmd tick unfreeze\n")
                    committed = point != "before-transfer-commit"
                    template = {"push": committed, "pull": not committed,
                                "dropper": True, "cart": not committed}
                    addition = {"push": False, "pull": False, "dropper": committed, "cart": True}
                    self.check_banks(saved, template[route], addition[route])
                    for boot in (resumed, second):
                        self.check_banks(boot, route == "dropper", route in ("dropper", "cart"))
                        self.assertIn("unless entity @e[type=minecraft:item,", boot)
                    if route == "dropper":
                        self.assertEqual('Items[{Slot:4b,' in saved, not committed)
                    if route == "cart":
                        self.assertEqual('limit=1] Items[{Slot:0b,' in saved, committed)
                        self.assertIn('limit=1] Items[{Slot:0b,', second)

    def check_banks(self, text, vertical, horizontal):
        for bank, full, marker in (("Template", vertical, 2688), ("Addition", horizontal, 2689)):
            self.assertIn(f"unless data block 136 150 136 {bank}.Items[{int(full)}]", text)
            match = f'{bank}.Items[{{Slot:0,id:"minecraft:paper",count:1,components:'
            match += f'{{"minecraft:custom_data":{{Marker:{marker}}}}}'
            self.assertEqual(match in text, full)

    def test_paths_and_slot_types_are_explicit_and_validated(self):
        hopper = self.row["hopper"]
        sides = hopper["sides"]

        def render(value):
            return port_recovery.render(self.row | {"hopper": hopper | {"sides": value}})

        for value in (None, [], {}, sides | {"extra": 1}, sides | {"vertical": "Addition.Items"},
                      sides | {"horizontal": "Template"}, sides | {"vertical": "Addition.Items.List"},
                      sides | {"horizontal": "Items[0]"}, sides | {"horizontal": "a\nstop"},
                      sides | {"slot_type": 0}, sides | {"slot_type": "double"}):
            with self.subTest(value=value), self.assertRaises(ValueError):
                render(value)
        alternate = render({"vertical": "Up.List", "horizontal": "West", "slot_type": "byte"})
        self.assertIn("Up.List[{Slot:0b,", next(iter(alternate.values())).decode())
        for field in ("block", "item"):
            with self.assertRaises(ValueError):
                port_recovery.render(self.row | {"hopper": hopper | {field: "minecraft:air"}})
