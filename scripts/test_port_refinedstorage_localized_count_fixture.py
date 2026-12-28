"""Static scope controls for the opt-in Refined Storage count-query scene."""

import json
from pathlib import Path
import unittest


SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/refinedstorage-localized-count/query.txt"


class LocalizedCountFixtureTests(unittest.TestCase):
    def setUp(self):
        self.lines = [
            line for line in SCENE.read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_exact_count_query_actions_and_results(self):
        cases = [
            ("=3", "minecraft:diamond", 3),
            ("=٣", "minecraft:diamond", 3),
            (">=१२", "minecraft:iron_ingot", 12),
            ("=١२", "minecraft:iron_ingot", 12),
            ("=１２", "minecraft:iron_ingot", 12),
            ("=१२.०", None, None),
            ("=٣x", None, None),
            ("=٩٢٢٣٣٧٢٠٣٦٨٥٤٧٧٥٨٠٨", None, None),
            ("=𝟛", None, None),
            ("=3", "minecraft:diamond", 3),
            ("#water @minecraft $water =162000", "minecraft:water_bucket", None),
            ("#water @minecraft $water =१६२०००", "minecraft:water_bucket", None),
            ("#water @minecraft $water >１６２０００", None, None),
            ("#water @minecraft $water =१६२०००x", None, None),
            ("#water @minecraft $water =𝟙62000", None, None),
            ("#water @minecraft $water =１６２０００", "minecraft:water_bucket", None),
        ]
        observed = [
            (i, json.loads(line.removeprefix("client type_text "))["text"])
            for i, line in enumerate(self.lines) if line.startswith("client type_text ")
        ]
        self.assertEqual([query for _, query in observed], [case[0] for case in cases])
        self.assertEqual(sum(line.startswith("client screen_click ") for line in self.lines), len(cases))
        for n, ((index, query), (_, item, count)) in enumerate(zip(observed, cases)):
            with self.subTest(query=query, ordinal=n):
                focus = {"dx": -50, "dy": -102}
                if n:
                    focus["button"] = 1
                clicks = [
                    i for i in range(index)
                    if self.lines[i].startswith("client screen_click ")
                ]
                click = clicks[-1]
                self.assertEqual(
                    json.loads(self.lines[click].removeprefix("client screen_click ")), focus
                )
                self.assertEqual(self.lines[click + 1:click + 3], [
                    'client wait_ticks {"ticks":10}', 'client read_screen {"include_focused_edit":true}'
                ])
                cleared = [{"pointer": "/focused_edit", "equals": ""}]
                rows = (
                    [("minecraft:water_bucket", 1), ("minecraft:diamond", 3), ("minecraft:iron_ingot", 12)]
                    if n < 10 else [("minecraft:lava_bucket", None), ("minecraft:water_bucket", None)]
                )
                for slot, (item_id, amount) in enumerate(rows):
                    cleared.append({"pointer": f"/slots/{slot}/item", "equals": item_id})
                    if amount is not None:
                        cleared.append({"pointer": f"/slots/{slot}/count", "equals": amount})
                cleared.append({"pointer": f"/slots/{len(rows)}/count", "equals": 0})
                self.assertEqual(
                    [
                        json.loads(line.removeprefix("client assert_result "))
                        for line in self.lines[click + 3:index]
                    ],
                    cleared,
                )
                self.assertEqual(
                    json.loads(self.lines[index + 1].removeprefix("client assert_result ")),
                    {"pointer": "/characters", "equals": len(query)},
                )
                self.assertEqual(self.lines[index + 2:index + 4], [
                    'client wait_ticks {"ticks":10}', 'client read_screen {"include_focused_edit":true}'
                ])
                expected = [{"pointer": "/focused_edit", "equals": query}]
                if item:
                    expected.append({"pointer": "/slots/0/item", "equals": item})
                if count is not None or item is None:
                    expected.append({"pointer": "/slots/0/count", "equals": count or 0})
                expected.append({"pointer": "/slots/1/count", "equals": 0})
                begin = index + 4
                self.assertEqual(
                    [
                        json.loads(line.removeprefix("client assert_result "))
                        for line in self.lines[begin:begin + len(expected)]
                    ],
                    expected,
                )
        toggles = [i for i, line in enumerate(self.lines) if line.startswith("client slot_click ")]
        self.assertEqual(len(toggles), 1)
        toggle = toggles[0]
        self.assertEqual(self.lines[toggle], 'client slot_click {"slot":48,"button":0}')
        self.assertLess(observed[9][0], toggle)
        self.assertLess(toggle, observed[10][0])

    def test_authored_stock_stays_read_only_and_terminal_guards_are_ordered(self):
        merges = [line for line in self.lines if line.startswith("cmd data merge ")]
        self.assertEqual(merges, [
            'cmd data merge block 2 150 0 {refinedstorage_storage_block:{tier:"64b",'
            'fluids:[{id:"minecraft:lava",amount:1000L},{id:"minecraft:water",amount:2000L}]}}',
            'cmd data merge block 1 150 1 {refinedstorage_storage_block:{tier:"1k",'
            'items:[{item:{id:"minecraft:water_bucket",count:1},amount:1L},'
            '{item:{id:"minecraft:diamond",count:1},amount:3L},'
            '{item:{id:"minecraft:iron_ingot",count:1},amount:12L}]}}',
        ])
        receipts = [
            (i, line) for i, line in enumerate(self.lines)
            if line.startswith("cmd execute ") and " run say RSLC_" in line
        ]
        self.assertEqual([line.split()[-1] for _, line in receipts], ["RSLC_PRE", "RSLC_POST"])
        self.assertEqual(receipts[0][1].removesuffix("PRE"), receipts[1][1].removesuffix("POST"))
        for i, line in receipts:
            self.assertEqual(self.lines[i - 1], "completed-clock")
            self.assertEqual(self.lines[i + 1], r"expect \b" + line.split()[-1] + "$")
            for predicate in (
                'items[{item:{id:"minecraft:water_bucket"},amount:1L}]',
                'items[{item:{id:"minecraft:diamond"},amount:3L}]',
                'items[{item:{id:"minecraft:iron_ingot"},amount:12L}]',
                'fluids[{id:"minecraft:lava",amount:1000L}]',
                'fluids[{id:"minecraft:water",amount:2000L}]',
                'unless data block 1 150 1 refinedstorage_storage_block.items[3]',
                'unless data block 2 150 0 refinedstorage_storage_block.fluids[2]',
                'unless data entity TestClient Inventory[0]',
            ):
                self.assertIn(predicate, line)
        pre, post = (i for i, _ in receipts)
        self.assertFalse(any(line.startswith("cmd ") for line in self.lines[pre + 1:post]))
        self.assertEqual(self.lines.count("cmd clear TestClient"), 1)
        self.assertEqual(
            [line for line in self.lines if line.startswith("client use ")],
            ['client use {"ticks":1}'],
        )
        self.assertFalse(any(
            line.startswith(("client slot_drag ", "client scroll ", "client use ", "client slot_click "))
            for line in self.lines[post + 1:]
        ))
        self.assertEqual(self.lines[post - 2], "freeze")
        self.assertEqual(self.lines[-4:], [
            "client assert_no_render_errors",
            "client disconnect",
            r"reject-log (?i)panicked|trapped|failed to register|content is disabled|\[bot\] error",
            "stop",
        ])


if __name__ == "__main__":
    unittest.main()
