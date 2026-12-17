"""Installed submenus exercise the same ownership cuts as a direct block list."""

import re
import tomllib
import unittest
from pathlib import Path

import port_recovery


class InstalledMenuTests(unittest.TestCase):
    def setUp(self):
        self.source = Path(__file__).resolve().parents[1] / "tests/fixtures/sophisticated-storage-jukebox-disc.toml"
        self.row = tomllib.loads(self.source.read_text(encoding="utf-8"))

    def test_saved_and_visible_slots_are_distinct_on_both_sides_of_each_cut(self):
        cases = port_recovery.render(self.row)
        self.assertEqual(len(cases), 8)
        for direction, slot in (("insert", 63), ("take", 9)):
            for point in ("before-transfer-commit", "after-transfer-commit", "before-transfer-retirement"):
                path = f"{self.row['name']}-{direction}-{point}.txt"
                body = cases[path].decode()
                trigger, *reboots = body.split("start-crash ")[1].split("\nstart\n")
                self.assertEqual(re.findall(r"bot inventory-click .*", trigger), ["bot inventory-click 33 left",
                                                                                 f"bot inventory-click {slot} shift-left"])
                self.assertIn("bot expect inventory-within 8 slot 1 minecraft:jukebox 1", trigger)
                self.assertEqual(len(reboots), 2)
                for reboot in reboots:
                    saved = (direction == "insert") == (point != "before-transfer-commit")
                    self.assertIn("Marker:703", reboot)
                    self.assertIn("Marker:704", reboot)
                    self.assertIn("unless data block 1025 100 1025 UpgradeItems[1]", reboot)
                    self.assertIn("unless entity @e[type=minecraft:item,distance=..4]", reboot)
                    nested = 'UpgradeItems[0].components."minecraft:custom_data"."sophisticatedstorage:jukebox".Items'
                    self.assertIn(nested + ('[{Slot:0b,id:"minecraft:music_disc_cat",count:1' if saved else '[0]'), reboot)
                    self.assertEqual(nested + "[1]" in reboot, saved)
                    self.assertEqual("if data entity tester Inventory" in reboot, not saved)
                    self.assertEqual("Found 1 matching item" in reboot, not saved)

    def test_holders_paths_markers_and_toolbar_reject_ambiguous_images(self):
        menu = self.row["menu"]
        for change in (dict(marker=704), dict(marker=True), dict(marker=2**31), dict(item=menu["item"]),
                       dict(item="minecraft:air"), dict(item="m:carrier\nstop"), dict(slot=-1), dict(saved_slot=128),
                       dict(ready=[9, "m:occupied"]), dict(ready=[36, "m:displaced"]), dict(open=[54, "m:item"]),
                       dict(open=[True, "m:empty"]), dict(open=["wrong"]), dict(path='name."extra"'),
                       dict(path='"a:b".Items[1]'), dict(path="Items\nbot quit"), dict(other=None)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                port_recovery.render(dict(self.row, menu=dict(menu, installed=menu["installed"] | change)))

    def test_reuse_with_unrelated_item_and_alternate_physical_slot(self):
        installed = dict(item="example:filter", marker=-1, slot=2, path="tokens", saved_slot=4,
                         open=[21, "minecraft:paper"], ready=[0, "minecraft:barrel"])
        menu = dict(self.row["menu"], block="example:machine", path="Sockets",
                    item="example:chip", installed=installed)
        body = port_recovery.render(dict(self.row, menu=menu, prepare="cmd setblock 1025 100 1025 example:machine"))
        case = next(iter(body.values())).decode()
        self.assertIn('Sockets:[{Slot:2b,id:"example:filter"', case)
        self.assertIn('Sockets[0].components."minecraft:custom_data".tokens[{Slot:4b,id:"example:chip"', case)
        self.assertIn("bot inventory-click 21 left", case)
        self.assertNotIn("sophisticatedstorage:", case)
