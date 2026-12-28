"""Opt-in chain connection startup fixture; no server or bot launch."""
import hashlib
import math
from pathlib import Path
import struct
import tomllib
import unittest

import fast_scenario


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/create-chain-connection-limit"
ORIGINAL = ROOT / "tests/scenarios/create-logistics-chain-cost.txt"
SCENE = FIXTURE / "scene.txt"
A, B, C = "3090 100 3090", "3098 100 3090", "3098 100 3098"
POSITIONS = {
    A: ("3090.5", "100", "3092.5", "3090 100 3091"),
    B: ("3098.5", "100", "3092.5", "3098 100 3091"),
    C: ("3098.5", "100", "3100.5", "3098 100 3099"),
}
EMPTY = ((), (), ())
ONE = (((8, 0, 0),), ((-8, 0, 0),), ())
TWO = (((8, 0, 0),), ((-8, 0, 0), (0, 0, 8)), ((0, 0, -8),))
PHASES = (
    ("READY", A, 12, EMPTY),
    ("AB_PAID", B, 9, ONE),
    ("SOURCE_FULL", C, 9, ONE),
    ("TARGET_FULL", B, 9, ONE),
    ("UPDATED_STILL_FULL", C, 9, ONE),
    ("TWO_COLD", C, 9, ONE),
    ("BC_PAID", C, 6, TWO),
    ("LOWERED_COLD", C, 6, TWO),
    ("DIAGONAL_REFUSED", C, 6, TWO),
)
ACTIONS = (
    (A, 1, "selected"), (B, 2, "connected"),
    (B, 3, "selected"), (C, 4, "refused"),
    (C, 5, "selected"), (B, 6, "refused"),
    (B, 7, "selected"), (C, 8, "refused"),
    (B, 1, "selected"), (C, 2, "connected"),
    (A, 1, "selected"), (C, 2, "refused"),
)
MESSAGES = {
    "selected": "Chain Conveyor selected",
    "connected": "Chain Conveyors connected",
    "refused": "Invalid Chain Conveyor connection",
}
STOP_GUARD = "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)"


def assertion(line):
    verb, arg = line.split(None, 1)
    _, _, query, _, patterns = fast_scenario.parse_assertion(verb, arg)
    return query, patterns


def int_array_list(edges, *, spaces):
    separator = ", " if spaces else ","
    prefix = "[I; " if spaces else "[I;"
    return "[" + separator.join(prefix + separator.join(map(str, edge)) + "]"
                                  for edge in edges) + "]"


class CreateChainConnectionLimitFixtureTest(unittest.TestCase):
    def test_authored_geometry_config_and_three_epoch_action_order(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        original, _ = fast_scenario.read_strict_scenario(ORIGINAL)
        for name, limit in (("limit-one.toml", 1), ("limit-two.toml", 2)):
            self.assertEqual(tomllib.loads((FIXTURE / name).read_text(encoding="utf-8")),
                             {"kinetics": {"maxChainConveyorConnections": limit}})
        configs = (
            "config-file limit-one.toml create/server.toml",
            "config-update limit-two.toml create/server.toml",
            "config-update limit-one.toml create/server.toml",
        )
        self.assertEqual([line for line in steps if line.startswith(("config-file ", "config-update "))],
                         list(configs))
        geometry = ("cmd fill ", "cmd setblock ")
        self.assertEqual([line for line in steps if line.startswith(geometry)],
                         [line for line in original if line.startswith(geometry)])
        self.assertEqual(steps.count("cmd gamemode survival tester"), 1)
        self.assertIn("cmd tp tester 3094.5 104 3094.5", original)
        self.assertIn("cmd tp tester 3094.5 104 3094.5", steps)
        for x, y, z, _ in POSITIONS.values():
            self.assertIn(f"cmd tp tester {x} {y} {z} 180 0", original)
            self.assertIn(f"cmd tp tester {x} {y} {z} 180 0", steps)
        self.assertEqual([line for line in steps if line.startswith("cmd item replace ")], [
            'cmd item replace entity tester hotbar.0 with minecraft:iron_chain[minecraft:custom_data={ChainLimitProof:61}] 12',
        ])
        self.assertEqual(steps.count("bot hotbar 0"), 1)
        self.assertFalse(any(line.startswith(("cmd clear ", "cmd give ", "cmd data modify ")) for line in steps))
        self.assertEqual(steps.count("await-cmd 12 ^Test passed$ && execute unless data entity tester Inventory[0]"), 1)

        boots = [i for i, line in enumerate(steps) if line == "start"]
        stops = [i for i, line in enumerate(steps) if line == "stop"]
        uses = [i for i, line in enumerate(steps) if line.startswith("bot use ")]
        marks = [i for i, line in enumerate(steps) if "run say CHAIN_LIMIT_" in line]
        self.assertEqual((len(boots), len(stops), len(uses), len(marks)), (3, 3, 12, 9))
        self.assertLess(steps.index(configs[0]), boots[0])
        self.assertLess(marks[0], uses[0])
        self.assertLess(marks[3] + 7, steps.index(configs[1]))
        self.assertLess(steps.index(configs[1]), uses[6])
        self.assertLess(marks[4] + 7, stops[0])
        self.assertLess(stops[0], boots[1])
        self.assertLess(boots[1], marks[5])
        self.assertLess(marks[5] + 7, uses[8])
        self.assertLess(marks[6] + 7, steps.index(configs[2]))
        self.assertLess(steps.index(configs[2]), stops[1])
        self.assertLess(stops[1], boots[2])
        self.assertLess(boots[2], marks[7])
        self.assertLess(marks[7] + 7, uses[10])
        self.assertLess(marks[8] + 7, stops[2])
        for boot, mark in ((boots[1], marks[5]), (boots[2], marks[7])):
            self.assertEqual(steps[boot + 1:mark], [
                "botstart tester", r"await 25 \[bot\] joined as tester",
            ])
        for stop in stops:
            self.assertEqual(steps[stop - 3:stop + 2], [
                "cmd save-all flush", r"await 30 \b(?-i:Saved the game)$", "bot quit", "stop", STOP_GUARD,
            ])
        self.assertTrue(steps[-1].startswith("reject-log (?i)panicked"))
        self.assertIn("cannot read local asset JAR", steps[-1])
        fail_rx = fast_scenario._compile_rx(STOP_GUARD.split(None, 1)[1])
        for failure in ("Failed to save data", "Failed to flush player", "Failed to write chunk", "Failed to write region"):
            self.assertIsNotNone(fail_rx.search(failure))
        self.assertIsNone(fail_rx.search("Saved the game"))
        self.assertIsNone(fail_rx.search("failed to save"))

        action_phases = (1, 2, 3, 4, 6, 8)
        for n, (i, (cell, ack, kind)) in enumerate(zip(uses, ACTIONS)):
            self.assertEqual(steps[i], f"bot use {cell} south main 0.5 0.5 1")
            self.assertIn(steps[i], original)
            self.assertTrue(steps[i + 1].startswith("await-all "))
            query, patterns = assertion(steps[i + 1])
            self.assertIsNone(query)
            self.assertEqual(len(patterns), 2)
            for message in MESSAGES.values():
                self.assertEqual(bool(patterns[0].search("[bot] chat: " + message)), message == MESSAGES[kind])
            self.assertIsNone(patterns[0].search("[bot] chat: " + MESSAGES[kind].lower()))
            self.assertIsNotNone(patterns[1].search(f"[bot] block ack {ack}"))
            self.assertIsNone(patterns[1].search(f"[bot] block ack {ack + 1}"))
            if n % 2:
                self.assertEqual(marks[action_phases[n // 2]], i + 2)

    def test_exact_signed_graph_and_actor_payment_receipts(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        marks = [i for i, line in enumerate(steps) if "run say CHAIN_LIMIT_" in line]
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        uuid = struct.unpack(">4i", digest)
        self.assertEqual(uuid, (-578668020, -1186318689, -1395204654, -2015160306))
        uuid_text = ", ".join(map(str, uuid))
        self.assertEqual((round(8 / 2.5), round(math.sqrt(128) / 2.5)), (3, 5))
        self.assertEqual(len(marks), len(PHASES))
        for index, (name, cell, count, edges) in zip(marks, PHASES):
            phase = "CHAIN_LIMIT_" + name
            x, y, z, _ = POSITIONS[cell]
            query, (rx,) = assertion(steps[index])
            self.assertTrue(query.endswith("run say " + phase))
            self.assertIn(f"@a[name=tester,x={x},y={y},z={z},distance=..0.1]", query)
            self.assertIn(f'SelectedItemSlot:0,Inventory:[{{Slot:0b,id:"minecraft:iron_chain",count:{count},components:{{"minecraft:custom_data":{{ChainLimitProof:61}}}}}}]', query)
            self.assertIn("unless data entity tester Inventory[1]", query)
            self.assertIsNotNone(rx.search("[Server] " + phase))
            self.assertIsNone(rx.search("[Server] " + phase.lower()))
            self.assertIsNone(rx.search("[Server] " + phase + " extra"))
            for pos, offsets in zip((A, B, C), edges):
                typed = int_array_list(offsets, spaces=False)
                self.assertIn(f"if loaded {pos} if block {pos} create:chain_conveyor", query)
                self.assertIn("if data block " + pos + " {Connections:" + typed + "}", query)
                self.assertIn(f"unless data block {pos} Connections[{len(offsets)}]", query)
                self.assertIn("if block " + POSITIONS[pos][3] + " minecraft:air", query)

            query, (rx,) = assertion(steps[index + 1])
            self.assertEqual(query, "data get entity tester Pos")
            self.assertIsNotNone(rx.search(f"entity data: [{x}d, {y}d, {z}d]"))
            self.assertIsNone(rx.search(f"entity data: [{x}d, 101d, {z}d]"))
            query, (rx,) = assertion(steps[index + 2])
            self.assertEqual(query, "data get entity tester UUID")
            self.assertIsNotNone(rx.search(f"entity data: [I; {uuid_text}]"))
            self.assertIsNone(rx.search("entity data: [I; 0, 0, 0, 0]"))
            query, (rx,) = assertion(steps[index + 3])
            self.assertEqual(query, "data get entity tester Inventory")
            self.assertIsNotNone(rx.search('entity data: [{id:"minecraft:iron_chain",components:{"minecraft:custom_data":{ChainLimitProof: 61}}}]'))
            self.assertIsNone(rx.search("entity data: []"))
            self.assertIsNone(rx.search("entity data: [{ChainLimitProof: 62}]"))
            query, (rx,) = assertion(steps[index + 4])
            self.assertEqual(query, "clear tester minecraft:iron_chain 0")
            self.assertIsNotNone(rx.search(f"Found {count} matching item(s) on player tester"))
            self.assertIsNone(rx.search(f"Found {count + 1} matching item(s) on player tester"))
            for off, (pos, offsets) in enumerate(zip((A, B, C), edges), 5):
                query, (rx,) = assertion(steps[index + off])
                self.assertEqual(query, f"data get block {pos} Connections")
                value = int_array_list(offsets, spaces=True)
                self.assertIsNotNone(rx.search("block data: " + value))
                self.assertIsNone(rx.search("block data: " + (int_array_list(((99, 0, 0),), spaces=True))))
                if offsets:
                    self.assertIsNone(rx.search("block data: []"))
                if len(offsets) > 1:
                    self.assertIsNone(rx.search("block data: " + int_array_list(tuple(reversed(offsets)), spaces=True)))


if __name__ == "__main__":
    unittest.main()
