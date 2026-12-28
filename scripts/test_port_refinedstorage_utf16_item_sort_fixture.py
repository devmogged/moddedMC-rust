"""Static authored-scope controls for the opt-in UTF-16 item-grid sort fixture."""

import json
from pathlib import Path
import unittest


SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/refinedstorage-utf16-item-sort/query.txt"
ROWS = [
    ("minecraft:dirt", "A\\uE000", "A\uE000", 2),
    ("minecraft:oak_log", "0", "0", 3),
    ("minecraft:stone", "A\\U0001F642", "A\U0001F642", 2),
    ("minecraft:iron_ingot", "A", "A", 2),
    ("minecraft:sand", "A\\u2003", "A\u2003", 2),
]


def record(row):
    item, snbt, _, amount = row
    return (
        '{item:{id:"' + item + '",count:1,components:{"minecraft:custom_name":"'
        + snbt + '"}},amount:' + str(amount) + 'L}'
    )


class Utf16ItemSortFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_exact_three_distinct_ordered_views(self):
        name_ascending = sorted(range(len(ROWS)), key=lambda i: ROWS[i][2].encode("utf-16-be"))
        quantity_ascending = sorted(
            range(len(ROWS)), key=lambda i: (ROWS[i][3], ROWS[i][2].encode("utf-16-be"))
        )
        self.assertEqual(quantity_ascending, [3, 4, 2, 0, 1])
        self.assertEqual(name_ascending, [1, 3, 4, 2, 0])
        self.assertNotEqual(name_ascending, sorted(range(len(ROWS)), key=lambda i: ROWS[i][2]))
        reads = [i for i, line in enumerate(self.lines) if line.startswith("client read_screen ")]
        self.assertEqual(len(reads), 3)
        phases = [
            ('client-step 12 use {"ticks":1}', "minecraft:hopper", "minecraft:lime_dye", quantity_ascending),
            ('client-step 10 slot_click {"slot":51,"button":0,"mode":"pickup"}',
             "minecraft:name_tag", "minecraft:lime_dye", name_ascending),
            ('client-step 10 slot_click {"slot":52,"button":0,"mode":"pickup"}',
             "minecraft:name_tag", "minecraft:red_dye", list(reversed(name_ascending))),
        ]
        for index, (action, sort, direction, order) in zip(reads, phases):
            with self.subTest(sort=sort, direction=direction):
                self.assertEqual(self.lines[index - 1], action)
                self.assertEqual(json.loads(self.lines[index].removeprefix("client read_screen ")), {
                    "expected_class": "dev.moddedmc.companion.SearchScreen",
                    "include_item_properties": True,
                })
                expected = [
                    {"pointer": "/slots/51/item", "equals": sort},
                    {"pointer": "/slots/52/item", "equals": direction},
                ]
                for slot, row in enumerate(order):
                    item, _, name, amount = ROWS[row]
                    expected.extend([
                        {"pointer": f"/slots/{slot}/item", "equals": item},
                        {"pointer": f"/slots/{slot}/count", "equals": amount},
                        {"pointer": f"/slots/{slot}/properties/name", "equals": name},
                    ])
                expected.append({"pointer": "/slots/5/count", "equals": 0})
                self.assertEqual([
                    json.loads(line.removeprefix("client assert_result "))
                    for line in self.lines[index + 1:index + 1 + len(expected)]
                ], expected)
        self.assertEqual([line for line in self.lines if " slot_click " in line], [
            phases[1][0], phases[2][0]
        ])

    def test_typed_stock_and_terminal_preimages(self):
        expected = (
            'cmd data merge block 2 150 0 {refinedstorage_storage_block:{tier:"1k",items:['
            + ",".join(map(record, ROWS)) + ']}}'
        )
        self.assertEqual([line for line in self.lines if line.startswith("cmd data merge ")], [expected])
        witness = (
            "cmd execute "
            + " ".join("if data block 2 150 0 refinedstorage_storage_block.items[" + record(row) + "]"
                       for row in ROWS)
            + " unless data block 2 150 0 refinedstorage_storage_block.items[5]"
            + " unless data entity TestClient Inventory[0] run say "
        )
        receipts = [(i, line) for i, line in enumerate(self.lines) if line.startswith("cmd execute ")]
        self.assertEqual([line for _, line in receipts], [witness + "RSUTF16_PRE", witness + "RSUTF16_POST"])
        for i, line in receipts:
            self.assertEqual(self.lines[i - 1], "completed-clock")
            self.assertEqual(self.lines[i + 1], r"expect \b" + line.split()[-1] + "$")
        pre, post = (i for i, _ in receipts)
        self.assertFalse(any(line.startswith("cmd ") for line in self.lines[pre + 1:post]))
        self.assertEqual(self.lines.count("cmd clear TestClient"), 1)
        self.assertEqual(self.lines[-4:], [
            "client assert_no_render_errors",
            "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|content is disabled|\[bot\] error",
            "stop",
        ])


if __name__ == "__main__":
    unittest.main()
