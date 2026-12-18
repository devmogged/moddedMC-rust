"""Regression checks for same-ID item payload and cell decisions."""

from pathlib import Path
import tomllib
import unittest

import port_recovery

TESTS = Path(__file__).resolve().parents[1] / "tests"
SPEC = TESTS / "fixtures/sophisticated-storage-cauldron.toml"


class CarriedResultTest(unittest.TestCase):
    def setUp(self):
        self.row = tomllib.loads(SPEC.read_text(encoding="utf-8"))
        self.cfg = self.row["carried_result"]

    def test_all_routes_and_both_recovery_boot_images(self):
        self.assertEqual(port_recovery.generate(SPEC, TESTS / "scenarios", False), [])
        cases = port_recovery.render(self.row)
        self.assertEqual(len(cases), 15)
        for mode in ("hand", "inventory", "overflow"):
            points = ["normal", *port_recovery.TRANSFER]
            if mode == "overflow":
                points.extend(port_recovery.DROP)
            for point in points:
                suffix = point.removeprefix("host_").replace("_", "-")
                key = f"sophisticated-storage-cauldron-{mode}-{suffix}.txt"
                with self.subTest(case=key):
                    text = cases[key].decode()
                    self.assertEqual(text.count("bot use "), 1)
                    if point != "normal":
                        self.assertIn(f"start-crash {point}", text)
                        self.assertIn(f"expect injected process termination at {point}", text)
                    first, second = text.rsplit("\nstart\n", 2)[1:]
                    for boot in (first, second):
                        self.assertIn('"Marker":2091', boot)
                        self.assertIn('"sophisticatedstorage:tank_item_mode":"collect_fluid"', boot)
                        if mode == "overflow":
                            self.assertIn("Found 2240 matching item", boot)
                        if point == "host_before_transfer_commit":
                            self.assertIn("minecraft:water_cauldron[level=2]", boot)
                            self.assertIn("moddedmc:carried-ready", boot)
                            self.assertNotIn('"amount":666', boot)
                            self.assertIn('unless data entity tester Inventory[{Slot:0b}]', boot)
                            self.assertIn("unless entity @e[", boot)
                        else:
                            self.assertIn("1027 100 1027 minecraft:cauldron", boot)
                            self.assertIn("moddedmc:carried-done", boot)
                            self.assertEqual(boot.count('"tankFluid":{"amount":666,"id":"minecraft:water"}'), 1)
                            if mode == "overflow":
                                self.assertIn('nbt={Item:{id:"sophisticatedstorage:tank",count:1,', boot)
                                self.assertIn(r"^Test passed\. Count: 1$", boot)
                            else:
                                self.assertIn("unless entity @e[", boot)
                            total = 2 if mode == "inventory" else 1
                            self.assertIn(f"Found {total} matching item && clear tester sophisticatedstorage:tank 0", boot)
                            self.assertEqual("Inventory[{Slot:1b," in boot, mode == "inventory")
                            self.assertEqual("unless data entity tester Inventory[{Slot:0b}]" in boot, mode != "hand")

    def test_nonfluid_payload_and_distinct_guard(self):
        cfg = dict(item="example:sample_kit", source={"Label": "probe"}, field="Sample",
                   value={"Material": "example:sand", "Mass": 4}, modes=["inventory"])
        cells = [dict(pos=[-1, 70, 2], before="example:ore", after="example:spent"),
                 dict(pos=[-1, 69, 2], before="example:support", after="example:support")]
        cases = port_recovery.render(dict(name="other", mods=["example"], prepare="cmd say prepare",
                                          trigger="bot use-item main", cells=cells, carried_result=cfg))
        self.assertEqual(len(cases), 4)
        body = cases["other-inventory-normal.txt"].decode()
        self.assertIn("cmd forceload add -1 2", body)
        self.assertIn('custom_data={"Label":"probe"}] 2', body)
        self.assertEqual(body.count('"Sample":{"Mass":4,"Material":"example:sand"}'), 3)
        self.assertEqual(body.count("-1 69 2 example:support"), 5)

    def test_offhand_uses_physical_slot_and_all_ordinary_inventory_space(self):
        fixture = TESTS / "fixtures/sophisticated-storage-held-source.toml"
        self.assertEqual(port_recovery.generate(fixture, TESTS / "scenarios", False), [])
        row = tomllib.loads(fixture.read_text(encoding="utf-8"))
        outputs = port_recovery.render(row)
        self.assertEqual(len(outputs), 7)
        for raw in outputs.values():
            body = raw.decode()
            self.assertIn("weapon.offhand with sophisticatedstorage:tank", body)
            self.assertNotIn("hotbar.0 with sophisticatedstorage:tank", body)
            self.assertIn("bot use-item off", body)
            self.assertIn("cmd give tester minecraft:cobblestone 2304", body)
            self.assertIn("Inventory[{Slot:-106b,", body)
            self.assertIn("Found 2304 matching item", body)
            self.assertNotIn("Found 2240 matching item", body)
        row["carried_result"]["modes"] = ["inventory", "hand"]
        outputs = port_recovery.render(row)
        for mode, slot in (("inventory", 0), ("hand", -106)):
            text = outputs[f"{row['name']}-{mode}-normal.txt"].decode()
            done = next(s for s in text.splitlines() if "carried-done" in s)
            self.assertIn(f"Slot:{slot}b,", done)
            self.assertIn('"amount":1000', done)
            self.assertNotIn("cmd give", text)
        for value in ("true", 1, None):
            row["carried_result"]["offhand"] = value
            with self.subTest(offhand=value), self.assertRaisesRegex(ValueError, "offhand"):
                port_recovery.render(row)

    def test_reject_ambiguity_or_commands_inside_data(self):
        for change in [
            dict(item="minecraft:cobblestone"), dict(item="minecraft:air"), dict(item="wrong\nstart"),
            dict(field="Marker"), dict(field="field]\nstop"), dict(value={}), dict(value=True),
            dict(value={"bad": 2**31}), dict(value={"nested": {"x": "line\nstop"}}),
            dict(source={}), dict(source=["bad"]), dict(source={"0": "x" * 257}),
            dict(modes=[]), dict(modes=["merge"]), dict(modes=["inventory", "inventory"]),
            dict(modes=[{}]), dict(extra=42),
        ]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(self.row | {"carried_result": self.cfg | change})
        for change in [dict(cells=[]), dict(cells=self.row["cells"] * 2), dict(mods=[]),
                       dict(name="../other"), dict(trigger="start-crash x"), dict(drop=False),
                       dict(prepare="cmd say x\nstop")]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(self.row | change)
