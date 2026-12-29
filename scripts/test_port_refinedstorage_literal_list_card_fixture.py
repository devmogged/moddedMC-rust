"""Static authored scope for the opt-in Refined Storage list-name card receipt."""

import json
import re
from pathlib import Path
import unittest


SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/refinedstorage-literal-list-card/scene.txt"


class LiteralListCardFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_exact_authored_names_selected_cards_and_stock_markers(self):
        marker_names = [
            "RSLN_SOURCE_TITLE_PRE",
            "RSLN_BLANK_CAPTURE_PRE",
            "RSLN_CAPTURED",
            "RSLN_APPLY_PRE",
            "RSLN_APPLIED",
            "RSLN_TARGET_TITLE_PRE",
            "RSLN_MALFORMED_PRE",
            "RSLN_MALFORMED_REFUSED",
            "RSLN_COLD_TITLE_PRE",
            "RSLN_COLD_FINAL",
        ]
        markers = [
            (i, line) for i, line in enumerate(self.lines)
            if line.startswith("cmd execute ") and " run say RSLN_" in line
        ]
        self.assertEqual([line.split()[-1] for _, line in markers], marker_names)
        for ordinal, (i, line) in enumerate(markers):
            self.assertEqual(self.lines[i - 1], "completed-clock")
            self.assertEqual(self.lines[i + 1], r"expect \b" + line.split()[-1] + "$")
            self.assertIn('if entity @a[name=TestClient,gamemode=survival]', line)
            self.assertIn('if block 0 150 0 refinedstorage:grid', line)
            self.assertIn('if block 1 150 0 refinedstorage:creative_controller', line)
            self.assertIn('if block 2 150 0 refinedstorage:grid', line)
            self.assertIn('if block 1 150 1 refinedstorage:1k_storage_block', line)
            self.assertIn('if data block 0 150 0 {CustomName:["Ore ","","Hall"]}', line)
            self.assertIn('unless data block 0 150 0 CustomName[3]', line)
            self.assertIn('CardNameStock:5768}}},amount:7L', line)
            self.assertIn('unless data block 1 150 1 refinedstorage_storage_block.items[1]', line)
            self.assertIn('unless data entity TestClient Inventory[{id:"minecraft:diamond"}]', line)
            self.assertIn('unless data entity TestClient Inventory[2]', line)
            self.assertIn('CardNameMalformed:5767,"refinedstorage:configuration_card":'
                          '{v:1,kind:"refinedstorage:grid",config:{CustomName:[1]}}', line)
            if ordinal < 4:
                self.assertIn('if data block 2 150 0 {CustomName:"Old"}', line)
            else:
                self.assertIn('if data block 2 150 0 {CustomName:["Ore ","","Hall"]}', line)
                self.assertIn('unless data block 2 150 0 CustomName[3]', line)
            if ordinal < 2:
                self.assertIn('CardNameProbe:5766}}}', line)
                self.assertIn('unless data entity TestClient Inventory[{Slot:4b}].components.'
                              '"minecraft:custom_data"."refinedstorage:configuration_card"', line)
            else:
                self.assertIn('CardNameProbe:5766,"refinedstorage:configuration_card":'
                              '{v:1,kind:"refinedstorage:grid",config:{CustomName:["Ore ","","Hall"]}}', line)
        selected = [
            (int(json.loads(line.removeprefix("client hotbar_select "))["slot"]))
            for line in self.lines if line.startswith("client hotbar_select ")
        ]
        self.assertEqual(selected, [8, 4, 4, 8, 5, 8])
        for m, slot in zip((0, 1, 3, 5, 6, 8), selected):
            self.assertIn(f"SelectedItemSlot:{slot}", markers[m][1])
            if slot == 8:
                self.assertIn("unless data entity TestClient Inventory[{Slot:8b}]", markers[m][1])

    def test_actual_click_and_ordered_raw_observation_contracts(self):
        uses = [i for i, line in enumerate(self.lines) if line.startswith("client-step ") and " use " in line]
        self.assertEqual(len(uses), 6)
        expected = [
            ("title", "Ore Hall"), ("message", "Copied configuration: Grid"),
            ("message", "Applied configuration"), ("title", "Ore Hall"),
            ("message", "Invalid configuration card"), ("title", "Ore Hall"),
        ]
        for i, (kind, value) in zip(uses, expected):
            with self.subTest(kind=kind, value=value):
                if kind == "title":
                    self.assertEqual(self.lines[i + 1],
                                     'client read_screen {"expected_class":"dev.moddedmc.companion.SearchScreen"}')
                    self.assertEqual(json.loads(self.lines[i + 2].removeprefix("client assert_result ")),
                                     {"pointer": "/title", "equals": value})
                    self.assertEqual(self.lines[i + 3:i + 8], [
                        'client assert_result {"pointer":"/slots/0/item","equals":"minecraft:diamond"}',
                        'client assert_result {"pointer":"/slots/0/count","equals":7}',
                        'client assert_result {"pointer":"/slots/1/count","equals":0}',
                        'client assert_result {"pointer":"/cursor/count","equals":0}',
                        'client-step 10 close_screen',
                    ])
                else:
                    self.assertEqual(self.lines[i + 1:i + 3], [
                        'client read_screen {"expected_class":null}', "client read_action_bar",
                    ])
                    self.assertEqual(json.loads(self.lines[i + 3].removeprefix("client assert_result ")),
                                     {"pointer": "/message", "equals": value})
        raw = [(i, line) for i, line in enumerate(self.lines) if line.startswith("cmd data get ")]
        self.assertEqual(len(raw), 13)
        for i, line in raw:
            if line.startswith("cmd data get block "):
                expected_line = r'expect following block data: \["Ore ", "", "Hall"\]$'
            elif 'Inventory[{Slot:4b}]' in line:
                expected_line = r'expect following entity data: \["Ore ", "", "Hall"\]$'
            else:
                self.assertIn('Inventory[{Slot:5b}]', line)
                expected_line = r'expect following entity data: \[1\]$'
            self.assertEqual(self.lines[i + 1], expected_line)
        self.assertFalse(any(" slot_click " in line or " slot_drag " in line for line in self.lines))
        self.assertEqual(sum(line.startswith("cmd item replace entity ") for line in self.lines), 2)

    def test_cold_and_terminal_guards_remain_real(self):
        restart = self.lines.index("restart")
        self.assertEqual(self.lines[restart - 1:restart + 2], ["client disconnect", "restart", "client reconnect"])
        self.assertFalse(any(
            line.startswith(("cmd fill ", "cmd setblock ", "cmd data merge ", "cmd item replace ", "cmd clear "))
            for line in self.lines[restart:]
        ))
        self.assertEqual(self.lines.count("restart"), 1)
        self.assertEqual(self.lines.count("stop"), 1)
        self.assertEqual(self.lines[-5:], [
            "client assert_no_render_errors",
            "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|content is disabled|\[bot\] error",
            "reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))",
            "stop",
        ])
        self.assertFalse(any(line.startswith("cmd save-all") for line in self.lines))

    def test_terminal_storage_markers_are_specific(self):
        guard = next(line for line in self.lines if line.startswith("reject-log (?-i:"))
        matcher = re.compile(guard.removeprefix("reject-log "), re.IGNORECASE)
        for marker in (
            "Failed to save player data: disk", "Failed flushing chunk data: disk",
            "Failed flushing entity data: disk", "Failed flushing due regions: disk",
            "Failed syncing idle regions: disk", "Failed writing Chunk to disk: disk",
            "Failed writing region file: disk", "Failed to join map save task: disk",
            "Failed to join map save task during shutdown: disk",
        ):
            self.assertRegex(marker, matcher)
        for unrelated in ("Failed to flush network channel: timeout", "Failed flushing packets",
                          "failed writing region file: wrong severity spelling", "normal close"):
            self.assertNotRegex(unrelated, matcher)


if __name__ == "__main__":
    unittest.main()
