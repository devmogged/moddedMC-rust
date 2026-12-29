"""Source-only and explicitly synthetic checks for the held #2700 client fixture."""
import copy
import itertools
import json
import re
import unittest

import check_backpacks_sleeping_jei as receipt


def synthetic_grid(order):
    slots = [{"index": index, "item": "minecraft:air", "count": 0}
             for index in range(46)]
    for index, item in enumerate(order, 1):
        slots[index].update(item=item, count=1)
    for index, model in ((0, receipt.UPGRADE), (5, receipt.BASE), (38, receipt.UPGRADE)):
        slots[index].update(item="minecraft:paper", count=1, properties={"model": model})
    return {"class": receipt.CRAFTING_SCREEN, "slots": slots,
            "cursor": {"item": "minecraft:air", "count": 0}}


def synthetic_report(scene, order):
    rows, at = receipt.authored_rows(scene)
    steps = []
    for number, line in rows:
        result = None
        for marker in receipt.MARKERS:
            if line == "expect \\b" + marker + "$":
                result = {"line": "[synthetic console] " + marker}
        if line.startswith("reject-log "):
            result = {"checked_server_console_logs": ["console.log"]}
        steps.append({"line": number, "step": line, "status": "PASS",
                      "detail": None, "result": result})
    steps[at]["result"] = {"handled": True}
    steps[at + 1]["result"] = True
    steps[at + 2]["result"] = synthetic_grid(order)
    return {"status": "PASS", "error": None, "steps": steps,
            "artifacts": ["server/console.log"]}, at


class SleepingJeiFixture(unittest.TestCase):
    def setUp(self):
        self.scene = receipt.SCENE.read_text(encoding="utf-8")

    def test_exact_real_recipe_and_paid_search_anchor_source(self):
        recipe_path = receipt.ROOT / (
            "mods/sophisticated-backpacks/resources/data/sophisticated-backpacks/"
            "recipe/sleeping_upgrade.json"
        )
        recipe = json.loads(recipe_path.read_text(encoding="utf-8"))
        self.assertEqual(recipe["type"], "minecraft:crafting_shaped")
        self.assertEqual(recipe["pattern"], ["WWW", " B "])
        self.assertEqual(recipe["key"], {"W": "#minecraft:wool", "B": receipt.BASE})
        self.assertEqual(recipe["result"], {"id": receipt.UPGRADE, "count": 1})

        rows, at = receipt.authored_rows(self.scene)
        lines = [line for _, line in rows]
        funds = [line for line in lines if line.startswith("cmd item replace ")]
        self.assertEqual(funds, [
            "cmd item replace entity TestClient hotbar.1 with minecraft:red_wool 3",
            "cmd item replace entity TestClient hotbar.2 with " + receipt.BASE,
            "cmd item replace entity TestClient hotbar.2 with minecraft:red_wool",
            "cmd item replace entity TestClient hotbar.3 with minecraft:blue_wool",
            "cmd item replace entity TestClient hotbar.4 with minecraft:yellow_wool",
            "cmd item replace entity TestClient hotbar.5 with " + receipt.BASE,
        ])
        self.assertFalse(any(line.startswith("cmd give ") for line in lines))
        anchor = (receipt.ROOT / "tests/client/sophisticated-backpacks-sleeping-color-paid.txt"
                  ).read_text(encoding="utf-8").splitlines()
        original_clicks = [line for line in anchor if " slot_click " in line][:8]
        source_clicks = [line for line in lines[:at] if " slot_click " in line]
        self.assertEqual(source_clicks, original_clicks)
        matched = next(line for line in lines if line.endswith("run say SBJEI_MATCHED_PAID"))
        self.assertIn('Slot:1b,id:"' + receipt.UPGRADE + '",count:1', matched)
        self.assertIn('"sophisticatedbackpacks:sleeping_bag_color":11546150', matched)
        self.assertIn('unless data entity TestClient Inventory[1]', matched)
        search = 'client-step 12 screen_key {"key":"key.keyboard.r","slot":38}'
        self.assertLess(lines.index(matched), lines.index(search))
        self.assertLess(lines.index("cmd recipe give TestClient " + receipt.RECIPE), lines.index(search))
        self.assertLess(lines.index(search), at)
        self.assertIn('client read_screen {"jei_recipe":"' + receipt.RECIPE + '"}', lines)
        self.assertEqual(lines[at:at + 3], [receipt.TRANSFER, receipt.HANDLED, receipt.GRID_READ])
        final = next(line for line in lines if line.endswith("run say SBJEI_MIXED_PAID"))
        self.assertIn('Slot:1b,id:"' + receipt.UPGRADE + '",count:1', final)
        self.assertIn('Slot:2b,id:"' + receipt.UPGRADE + '",count:1', final)
        self.assertIn('unless data entity TestClient Inventory[{Slot:2b}].components.'
                      '"minecraft:custom_data"."sophisticatedbackpacks:sleeping_bag_color"', final)
        for item in (*receipt.WOOL, receipt.BASE):
            self.assertIn('unless data entity TestClient Inventory[{id:"' + item + '"}]', final)
        self.assertIn('unless data entity TestClient Inventory[2]', final)
        self.assertEqual(lines[-1], "stop")
        self.assertTrue(lines[-2].startswith("reject-log "))

    def test_deferred_complete_console_rejects_native_terminal_failures(self):
        rows, _ = receipt.authored_rows(self.scene)
        guard = re.compile(rows[-2][1].removeprefix("reject-log "))
        for marker in (
            "Failed to save",
            "Failed to join map save task:", "Failed to join map save task during shutdown:",
            "Failed flushing chunk data:", "Failed flushing entity data:",
            "Failed flushing due regions:", "Failed syncing idle regions:",
            "Failed writing Chunk to disk ", "Failed writing region file:",
        ):
            with self.subTest(marker=marker):
                self.assertIsNotNone(guard.search("12:00:00 ERROR " + marker))
                self.assertIsNotNone(guard.search("12:00:00 ERROR " + marker + " xyz"))
        for original in ("PANICKED", "Unknown recipe:", "Failed to load resource pack", "[bot] error:"):
            self.assertIsNotNone(guard.search(original))
        self.assertIsNone(guard.search("Failed to connect to test client"))
        self.assertIsNone(guard.search("Failed writing chunk to disk xyz"))
        for warning in ("Failed to flush packet for client 1: closed",
                        "Failed to flush packets for client 1: closed"):
            self.assertIsNone(guard.search(warning))

    def test_all_mixed_wool_permutations_are_accepted_without_guessing_order(self):
        for order in itertools.permutations(receipt.WOOL):
            with self.subTest(order=order):
                report, _ = synthetic_report(self.scene, order)
                self.assertEqual(receipt.verify(report, self.scene), receipt.WOOL)

    def test_wrong_raw_multiset_counts_models_or_grid_are_refused(self):
        base, at = synthetic_report(self.scene, receipt.WOOL)
        variants = [
            (1, {"item": receipt.WOOL[1]}),  # duplicated one wool
            (2, {"count": True}),  # bool is not an exact count receipt
            (2, {"index": 3}),
            (3, {"count": 2}),
            (5, {"properties": {"model": "other:base"}}),
            (0, {"properties": {"model": "other:output"}}),
            (4, {"count": 1}),
            (38, {"count": 0}),
            (39, {"count": 1}),
        ]
        for index, values in variants:
            with self.subTest(index=index, values=values):
                report = copy.deepcopy(base)
                report["steps"][at + 2]["result"]["slots"][index].update(values)
                with self.assertRaises(ValueError):
                    receipt.verify(report, self.scene)
        report = copy.deepcopy(base)
        report["steps"][at + 2]["result"]["cursor"]["count"] = 1
        with self.assertRaises(ValueError):
            receipt.verify(report, self.scene)

    def test_missing_click_receipt_marker_or_terminal_stop_is_refused(self):
        base, at = synthetic_report(self.scene, receipt.WOOL)
        variants = []
        report = copy.deepcopy(base)
        report["steps"][at]["result"] = {"handled": False}
        variants.append(report)
        report = copy.deepcopy(base)
        report["steps"][at + 1]["result"] = False
        variants.append(report)
        report = copy.deepcopy(base)
        report["steps"][at + 2]["status"] = "FAIL"
        variants.append(report)
        report = copy.deepcopy(base)
        report["steps"][at + 2]["line"] += 1
        variants.append(report)
        report = copy.deepcopy(base)
        row = next(step for step in report["steps"]
                   if step["step"] == "expect \\bSBJEI_MIXED_PAID$")
        row["result"] = {"line": "run say SBJEI_MIXED_PAID"}
        variants.append(report)
        report = copy.deepcopy(base)
        row = next(step for step in report["steps"]
                   if step["step"] == "expect \\bSBJEI_MIXED_PAID$")
        row["result"] = {"line": "garbageSBJEI_MIXED_PAID"}
        variants.append(report)
        report = copy.deepcopy(base)
        report["steps"][-2]["result"] = None
        variants.append(report)
        report = copy.deepcopy(base)
        report["steps"].pop()
        variants.append(report)
        report = copy.deepcopy(base)
        report["artifacts"] = []
        variants.append(report)
        for report in variants:
            with self.assertRaises(ValueError):
                receipt.verify(report, self.scene)
        changed = self.scene.replace(receipt.TRANSFER + "\n" + receipt.HANDLED,
                                     receipt.TRANSFER + "\nclient-step 12 slot_click {\"slot\":1,\"button\":0}\n" + receipt.HANDLED)
        with self.assertRaises(ValueError):
            receipt.authored_rows(changed)


if __name__ == "__main__":
    unittest.main()
