"""An ordinary-item interaction must prove the physical hand and the world decision."""

import tomllib
import unittest
from pathlib import Path

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
FIXTURE = TESTS / "fixtures/quark-water-sponge.toml"


class UseItemTest(unittest.TestCase):
    def setUp(self):
        self.case = tomllib.loads(FIXTURE.read_text())
        self.use = self.case["use_item"]

    def test_paid_and_disabled_cases_share_the_aim_but_not_the_debit(self):
        self.assertFalse(port_recovery.generate(FIXTURE, TESTS / "scenarios", False))
        cases = port_recovery.render(self.case)
        self.assertEqual(len(cases), 6)
        for path, raw in cases.items():
            steps = raw.decode()
            self.assertEqual(steps.count("bot use-item main"), 1)
            self.assertIn("bot look 0 39\nbot use-item main", steps)
            if path.endswith("-off.txt"):
                self.assertIn("config-file ../fixtures/", steps)
                self.assertNotIn("start-crash", steps)
                self.assertNotIn("minecraft:wet_sponge", steps)
                self.assertEqual(steps.count('minecraft:custom_data":{Marker:42}'), 2)
                continue
            self.assertNotIn("config-file", steps)
            before = path.endswith("-before-transfer-commit.txt")
            for check in steps.rsplit("\nstart\n", 2)[1:]:
                self.assertIn("minecraft:water[level=0]" if before else "minecraft:wet_sponge", check)
                self.assertIn("count:3,components" if before else "count:2,components", check)
                self.assertIn("Marker:42", check)
                self.assertIn("unless entity @e[type=minecraft:item", check)

    def test_last_item_from_offhand_empties_the_exact_slot(self):
        self.use.update(slot=-106, item="minecraft:lily_pad", count=1)
        steps = port_recovery.render(self.case)["quark-water-sponge-normal.txt"].decode()
        self.assertIn("weapon.offhand with minecraft:lily_pad", steps)
        self.assertIn("bot use-item off", steps)
        self.assertEqual(steps.count("unless data entity tester Inventory[{Slot:-106b}]"), 3)

    def test_bad_hands_aims_controls_and_setup_are_refused(self):
        for bad in (dict(slot=9), dict(slot=True), dict(count=0), dict(marker=False),
                    dict(aim=[0, 0, 0, 0, float("nan")]), dict(aim=[0, 0, 0, 0, 91]),
                    dict(aim=[0, 0, 0, 190, 0]), dict(item="minecraft:air"),
                    dict(disabled=["normal"]), dict(disabled=["off", "off"]), dict(disabled=["../x"]),
                    dict(config="../config.json"), dict(config="aux.json"), dict(arbitrary=True)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_recovery.render(dict(self.case, use_item=dict(self.use, **bad)))
        for field in ("prepare", "load"):
            with self.assertRaisesRegex(ValueError, "boot and injection"):
                port_recovery.render(dict(self.case, **{field: "cmd say setup\nstart-crash x"}))
