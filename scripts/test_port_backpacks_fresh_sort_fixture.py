"""Static authored scope for the opt-in Backpacks fresh sorting scene."""

import json
from pathlib import Path
import unittest

SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/sophisticated-backpacks-fresh-sort-default/scene.txt"


class FreshBackpackSortFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_real_menu_actions_and_observed_order(self):
        clicks = [
            json.loads(line.split("slot_click ", 1)[1])
            for line in self.lines if " slot_click " in line
        ]
        self.assertEqual([entry["slot"] for entry in clicks],
                         [82, 0, 83, 1, 52, 51, 49, 49, 45, 52, 0, 82, 1, 83])
        self.assertTrue(all(entry["mode"] == "pickup" and entry["button"] == 0
                            for entry in clicks))
        events = []
        for line in self.lines:
            if line.startswith("client read_screen "):
                events.append("read")
            elif " slot_click " in line:
                events.append(json.loads(line.split("slot_click ", 1)[1])["slot"])
            elif line.startswith("client-step ") and " use " in line:
                events.append("use")
            elif line.startswith("client-step ") and line.endswith(" close_screen"):
                events.append("close")
            elif line == "restart":
                events.append("restart")
        self.assertEqual(events, [
            "use", "read", 82, 0, 83, 1, "read", 52, "read",
            51, "read", 49, "read", 49, "read", 45, "read", 52, "read",
            "close", "restart", "use", "read", 0, 82, 1, 83, "read", "close",
        ])
        reads = []
        for i, line in enumerate(self.lines):
            if not line.startswith("client read_screen "):
                continue
            self.assertEqual(json.loads(line.removeprefix("client read_screen ")), {
                "expected_class": "dev.moddedmc.companion.NativeInventoryScreen",
                "include_item_properties": True,
            })
            observations = {}
            for following in self.lines[i + 1:]:
                if not following.startswith("client assert_result "):
                    break
                assertion = json.loads(following.removeprefix("client assert_result "))
                self.assertNotIn(assertion["pointer"], observations)
                observations[assertion["pointer"]] = assertion["equals"]
            reads.append(observations)
        self.assertEqual(len(reads), 10)
        self.assertEqual([
            obs.get("/slots/52/properties/name", obs.get("/slots/49/properties/name"))
            for obs in reads
        ], [
            "Sort by Name", "Sort by Name", "Sort by Name",
            "Sort by Name - click to change", "Sort by Mod - click to change",
            "Sort by Count - click to change", "Sort by Count", "Sort by Count",
            "Sort by Count", "Sort by Count",
        ])
        names = {"Z": ("Zulu", "minecraft:gold_ingot", 7),
                 "A": ("Alpha", "minecraft:iron_ingot", 2)}
        for i, order in [(1, "ZA"), (2, "AZ"), (6, "AZ"), (7, "ZA"), (8, "ZA")]:
            for slot, key in enumerate(order):
                name, item, count = names[key]
                self.assertEqual(reads[i][f"/slots/{slot}/properties/name"], name)
                self.assertEqual(reads[i][f"/slots/{slot}/item"], item)
                self.assertEqual(reads[i][f"/slots/{slot}/count"], count)
            self.assertEqual(reads[i]["/slots/2/count"], 0)
            self.assertEqual(reads[i]["/cursor/count"], 0)
        for i in (0, 9):
            for slot, key in [(82, "Z"), (83, "A")]:
                name, item, count = names[key]
                self.assertEqual(reads[i][f"/slots/{slot}/properties/name"], name)
                self.assertEqual(reads[i][f"/slots/{slot}/item"], item)
                self.assertEqual(reads[i][f"/slots/{slot}/count"], count)
            self.assertEqual(reads[i]["/slots/0/count"], 0)
            self.assertEqual(reads[i]["/slots/1/count"], 0)
            self.assertEqual(reads[i]["/cursor/count"], 0)

    def test_marked_actor_fresh_bound_cold_and_return_receipts(self):
        markers = [(i, line) for i, line in enumerate(self.lines)
                   if line.startswith("cmd execute ") and " run say SBFS_" in line]
        self.assertEqual([line.split()[-1] for _, line in markers], [
            "SBFS_FRESH_PRE", "SBFS_WARM_COUNT", "SBFS_COLD_PRE", "SBFS_COLD_FINAL",
        ])
        identity = 'Inventory[{Slot:0b}].components."minecraft:custom_data"."moddedmc:data"'
        for ordinal, (i, line) in enumerate(markers):
            self.assertEqual(self.lines[i - 1], "completed-clock")
            self.assertEqual(self.lines[i + 1], r"expect \b" + line.split()[-1] + "$")
            self.assertIn("if entity @a[name=TestClient,gamemode=survival]", line)
            self.assertIn("if data entity TestClient {SelectedItemSlot:0}", line)
            self.assertIn('Inventory[{Slot:0b,id:"sophisticatedbackpacks:netherite_backpack",'
                          'count:1,components:{"minecraft:custom_data":{FreshSortProbe:5778}}}]',
                          line)
            if ordinal == 0:
                self.assertIn("unless data entity TestClient " + identity, line)
            else:
                self.assertIn("if data entity TestClient " + identity, line)
                self.assertEqual(self.lines[i + 2], "cmd data get entity TestClient " + identity)
                self.assertEqual(self.lines[i + 3],
                                 r"expect following entity data: \[B; -?[0-9]+b(?:, -?[0-9]+b){7}\]$")
            if ordinal in (0, 3):
                self.assertIn('Slot:1b,id:"minecraft:gold_ingot",count:7,components:'
                              '{"minecraft:custom_name":"Zulu","minecraft:custom_data":'
                              '{FreshSortCargo:11}}', line)
                self.assertIn('Slot:2b,id:"minecraft:iron_ingot",count:2,components:'
                              '{"minecraft:custom_name":"Alpha","minecraft:custom_data":'
                              '{FreshSortCargo:22}}', line)
                self.assertIn("unless data entity TestClient Inventory[3]", line)
            else:
                self.assertIn('unless data entity TestClient Inventory[{id:"minecraft:gold_ingot"}]',
                              line)
                self.assertIn('unless data entity TestClient Inventory[{id:"minecraft:iron_ingot"}]',
                              line)
                self.assertIn("unless data entity TestClient Inventory[1]", line)
        self.assertEqual(sum(line.startswith("cmd item replace entity ") for line in self.lines), 3)
        self.assertEqual(sum(line.startswith("cmd data get entity ") for line in self.lines), 3)

    def test_normal_cold_and_terminal_receipts(self):
        restart = self.lines.index("restart")
        self.assertEqual(self.lines[restart - 1:restart + 2],
                         ["client disconnect", "restart", "client reconnect"])
        self.assertFalse(any(line.startswith(("cmd fill ", "cmd setblock ", "cmd data merge ",
                                              "cmd item replace ", "cmd clear ", "cmd give "))
                             for line in self.lines[restart:]))
        self.assertEqual(self.lines.count("restart"), 1)
        self.assertEqual(self.lines.count("stop"), 1)
        self.assertFalse(any(line.startswith("cmd save-all") for line in self.lines))
        self.assertEqual(self.lines[-5:], [
            "client assert_no_render_errors", "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|content is disabled|\[bot\] error",
            "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)",
            "stop",
        ])


if __name__ == "__main__":
    unittest.main()
