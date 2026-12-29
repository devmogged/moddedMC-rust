"""Static authored scope for the opt-in native Manager search fixture."""

import json
import re
from pathlib import Path
import unittest


SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/refinedstorage-manager-query-spaces/scene.txt"
VISIBLE = "Autocrafter Manager - Workshop Press (1/1)"
NONE = "Autocrafter Manager - No matching Autocrafters"
CLASS = "dev.moddedmc.companion.NativeInventoryScreen"
QUERIES = (
    ("\u00a0", False), (" ", True),
    ("\u2003", False), ("  oak  ", True),
    ("\u00a0oak\u00a0", False), (" ", True),
    ("\u2003oak\u2003", False), ("  oak  ", True),
)


class ManagerQuerySpacesFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def result(self, index, pointer, equals):
        self.assertTrue(self.lines[index].startswith("client assert_result "))
        self.assertEqual(json.loads(self.lines[index].removeprefix("client assert_result ")),
                         {"pointer": pointer, "equals": equals})

    def display(self, index, visible):
        self.assertEqual(json.loads(self.lines[index].removeprefix("client read_screen ")),
                         {"expected_class": CLASS, "include_item_properties": True})
        self.result(index + 1, "/title", VISIBLE if visible else NONE)
        self.result(index + 2, "/slots/50/properties/name", "Search All")
        self.result(index + 3, "/slots/3/count", int(visible))
        self.result(index + 4, "/slots/4/count", int(visible))
        self.result(index + 5, "/cursor/count", 0)
        if visible:
            self.result(index + 6, "/slots/3/properties/name", "Press A")
            self.result(index + 7, "/slots/4/properties/name", "Press B")

    def marker_locations(self):
        return [(i, line) for i, line in enumerate(self.lines)
                if line.startswith("cmd execute ") and " run say RSMGRTRIM_" in line]

    def test_actual_query_text_apply_and_fresh_interleaved_views(self):
        before, after, _, _ = [i for i, _ in self.marker_locations()]
        self.display(before - 9, True)
        edits = [i for i, line in enumerate(self.lines) if line.startswith("client type_text ")]
        self.assertEqual(len(edits), len(QUERIES))
        self.assertEqual(edits[0], before + 10)
        for ordinal, (i, (text, visible)) in enumerate(zip(edits, QUERIES)):
            with self.subTest(ordinal=ordinal, text=text):
                self.assertEqual(self.lines[i - 2:i], [
                    'client screen_click {"dx":-45,"dy":-65,"button":0}',
                    'client screen_key {"key":"select_all"}',
                ])
                self.assertEqual(json.loads(self.lines[i].removeprefix("client type_text ")),
                                 {"text": text})
                self.assertEqual(self.lines[i + 1], 'client read_screen {"include_focused_edit":true}')
                self.result(i + 2, "/focused_edit", text)
                self.assertEqual(self.lines[i + 3],
                                 'client-step 10 screen_click {"label":"Apply","button":0}')
                self.display(i + 4, visible)
                end = i + 4 + (8 if visible else 6)
                if ordinal + 1 < len(edits):
                    self.assertEqual(edits[ordinal + 1], end + 2)
                else:
                    self.assertEqual(after, end + 1)
        self.assertFalse(any(
            " slot_click " in line or " use " in line or " slot_drag " in line
            or line.startswith(("cmd data merge ", "cmd item replace ", "cmd clear "))
            for line in self.lines[before:after]
        ))

    def test_all_four_exact_typed_mapped_cards_provider_and_raw_controls(self):
        markers = self.marker_locations()
        self.assertEqual([line.split()[-1] for _, line in markers], [
            "RSMGRTRIM_BEFORE", "RSMGRTRIM_AFTER", "RSMGRTRIM_COLD_PRE", "RSMGRTRIM_COLD_FINAL",
        ])
        for i, line in markers:
            self.assertEqual(self.lines[i - 1], "completed-clock")
            self.assertEqual(self.lines[i + 1], r"expect \b" + line.split()[-1] + "$")
            for condition in (
                "if entity @a[name=TestClient,gamemode=survival]",
                "if block 0 150 0 refinedstorage:creative_controller",
                "if block -1 150 0 refinedstorage:autocrafter_manager",
                "if block 0 150 1 refinedstorage:autocrafter[facing=south]",
                'CustomName:{text:"Workshop Press"},refinedstorage_autocrafting:{patternSlots:[B;3b,4b]',
                'card:{id:"refinedstorage:pattern",count:1,components:{"minecraft:custom_name":"Press A","minecraft:custom_data":{PrintMark:11}}}',
                'card:{id:"refinedstorage:pattern",count:1,components:{"minecraft:custom_name":"Press B","minecraft:custom_data":{PrintMark:22}}}',
                "unless data block 0 150 1 refinedstorage_autocrafting.patterns[2]",
                "unless data block 0 150 1 refinedstorage_autocrafting.tasks[0]",
                'refinedstorage_storage_block:{tier:"1k",items:[{item:{id:"minecraft:oak_log",count:1},amount:2L}]}',
                "unless data block 0 150 -1 refinedstorage_storage_block.items[1]",
                "if data entity TestClient {SelectedItemSlot:0}",
                "unless data entity TestClient Inventory[{Slot:0b}]",
                'unless data entity TestClient Inventory[{id:"refinedstorage:pattern"}]',
            ):
                self.assertIn(condition, line)
            self.assertEqual(self.lines[i + 2:i + 8], [
                "cmd data get block 0 150 1 refinedstorage_autocrafting.patternSlots",
                r"expect following block data: \[B; 3b, 4b\]$",
                'cmd data get block 0 150 1 refinedstorage_autocrafting.patterns[0].card.components."minecraft:custom_data".PrintMark',
                "expect following block data: 11$",
                'cmd data get block 0 150 1 refinedstorage_autocrafting.patterns[1].card.components."minecraft:custom_data".PrintMark',
                "expect following block data: 22$",
            ])
        self.assertEqual([line for line in self.lines if line.startswith("cmd data merge block ")], [
            'cmd data merge block 0 150 1 {CustomName:{text:"Workshop Press"}}',
            'cmd data merge block 0 150 -1 {refinedstorage_storage_block:{tier:"1k",items:[{item:{id:"minecraft:oak_log",count:1},amount:2L}]}}',
        ])

    def test_normal_cold_no_stock_reconstruction_and_terminal_guards(self):
        before, _, cold_pre, cold_final = [i for i, _ in self.marker_locations()]
        restart = self.lines.index("restart")
        self.assertEqual(self.lines.count("start"), 1)
        self.assertEqual(self.lines.count("restart"), 1)
        self.assertEqual(self.lines.count("stop"), 1)
        self.assertEqual(self.lines[restart - 1:restart + 2], [
            "client disconnect", "restart", 'client reconnect {"timeout_ms":60000}',
        ])
        self.assertLess(restart, cold_pre)
        self.assertEqual(self.lines[cold_pre + 8], 'client-step 10 use {"ticks":1}')
        self.display(cold_pre + 9, True)
        self.assertEqual(cold_final, cold_pre + 18)
        self.assertFalse(any(
            line.startswith(("cmd fill ", "cmd setblock ", "cmd data merge ", "cmd item replace ", "cmd give ", "cmd clear "))
            or " slot_click " in line or " slot_drag " in line
            for line in self.lines[before:]
        ))
        self.assertFalse(any(line.startswith("cmd save-all") for line in self.lines))
        self.assertEqual(self.lines[-6:], [
            "client-step 10 close_screen",
            "client assert_no_render_errors",
            "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|content is disabled|\[bot\] error",
            "reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))",
            "stop",
        ])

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
