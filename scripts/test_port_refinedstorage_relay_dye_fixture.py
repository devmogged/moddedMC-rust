"""Static controls for the opt-in Relay dye fixture; never start a server or bot."""
import hashlib
from pathlib import Path
import re
import struct
import unittest

import fast_scenario


ROOT = Path(__file__).resolve().parents[1]
SCENE = ROOT / "tests/fixtures/refinedstorage-relay-dye/scene.txt"
SITE = "1026 100 1025"
USE = "bot use " + SITE + " north"
PROOF = "{rm:2,RelayDyeProof:{Token:731,Keep:1b}}"
ACK = r"await 10 ^\[bot\] block ack "
UUID = r"await-cmd 8 \balice has the following entity data: \[I; 1089854291, -1535495186, -1309222130, 551476948\]$ && data get entity alice UUID"
CLOSED = ["bot menu-mark closed", r"await 10 ^\[bot\] menu mark ok closed generation \d+$"]
STOP_GUARD = "reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))"


def marked(item, count, token, slot=0):
    return (f'Slot:{slot}b,id:"minecraft:{item}",count:{count},'
            f'components:{{"minecraft:custom_data":{{RelayDyeToken:{token}}}}}')


class RelayDyeFixtureTests(unittest.TestCase):
    def setUp(self):
        self.steps, _ = fast_scenario.read_strict_scenario(SCENE)

    def test_existing_geometry_and_exact_ordered_markers(self):
        steps = self.steps
        original, _ = fast_scenario.read_strict_scenario(
            ROOT / "tests/scenarios/refinedstorage-relay-restart.txt")
        prior_dyes, _ = fast_scenario.read_strict_scenario(
            ROOT / "tests/scenarios/refinedstorage-world-dyes.txt")
        for line in [
            "cmd setblock 1025 100 1025 refinedstorage:creative_controller",
            "cmd setblock 1027 100 1025 refinedstorage:1k_storage_block",
            "cmd setblock 1026 101 1025 minecraft:redstone_block",
        ]:
            self.assertIn(line, original)
            self.assertIn(line, steps)
        for line in ["bot input sneak", "cmd gamemode creative alice", "bot input none"]:
            self.assertIn(line, prior_dyes)
            self.assertIn(line, steps)
        self.assertIn("cmd setblock " + SITE +
                      " refinedstorage:relay[active=false,direction=east]", steps)
        self.assertEqual(steps.count("cmd data merge block " + SITE + " " + PROOF), 1)

        expected = [
            ("INITIAL", "relay", True, None),
            ("RED_FUNDS", "relay", True, ("red_dye", 2, 11)),
            ("PAID_RED", "red_relay", True, ("red_dye", 1, 11)),
            ("NOOP_RED", "red_relay", True, ("red_dye", 1, 11)),
            ("OFFHAND_FUNDS", "red_relay", True, ("red_dye", 1, 11)),
            ("OFFHAND_PASS", "red_relay", True, ("red_dye", 1, 11)),
            ("BLOCK_FUNDS", "red_relay", True, ("polished_andesite", 2, 21)),
            ("ORDINARY_PLACED", "red_relay", True, ("polished_andesite", 1, 21)),
            ("ORDINARY_MENU_PRE", "red_relay", True, ("polished_andesite", 1, 21)),
            ("ORDINARY_MENU", "red_relay", True, ("polished_andesite", 1, 21)),
            ("LOW_OFF", "red_relay", False, None),
            ("BLUE_FUNDS", "red_relay", False, ("blue_dye", 2, 31)),
            ("PAID_BLUE", "blue_relay", False, ("blue_dye", 1, 31)),
            ("DEFAULT_FUNDS", "blue_relay", False, ("light_blue_dye", 3, 41)),
            ("CREATIVE_DEFAULT", "relay", False, ("light_blue_dye", 3, 41)),
            ("ACTIVE_AGAIN", "relay", True, None),
            ("FINAL_FUNDS", "relay", True, ("red_dye", 2, 51)),
            ("FINAL_RED", "red_relay", True, ("red_dye", 1, 51)),
            ("COLD_RED", "red_relay", True, ("red_dye", 1, 51)),
        ]
        markers = [(i, line) for i, line in enumerate(steps) if "run say RELAY_DYE_" in line]
        self.assertEqual(len(markers), len(expected))
        by_name = {}
        for (pos, line), (name, block, active, item) in zip(markers, expected):
            marker = "RELAY_DYE_" + name
            by_name[name] = pos
            self.assertEqual(line.rsplit("run say ", 1)[1], marker)
            self.assertIn(marker + "$ && execute if block " + SITE +
                          f" refinedstorage:{block}[active={str(active).lower()},direction=east]", line)
            self.assertIn("if data block " + SITE + " " + PROOF, line)
            if item is not None:
                self.assertIn(marked(*item), line)
                selected = 8 if name.startswith(("OFFHAND_", "ORDINARY_MENU")) else 0
                self.assertIn(f"if data entity alice {{SelectedItemSlot:{selected}}}", line)
        for name in ("OFFHAND_FUNDS", "OFFHAND_PASS"):
            line = steps[by_name[name]]
            self.assertIn(marked("stick", 2, 16, -106), line)
            self.assertIn("unless data entity alice Inventory[{Slot:8b}]", line)
            self.assertIn("unless data entity alice Inventory[2]", line)
        selected8 = ("OFFHAND_FUNDS", "OFFHAND_PASS", "ORDINARY_MENU_PRE", "ORDINARY_MENU")
        selected0 = ("RED_FUNDS", "BLOCK_FUNDS", "BLUE_FUNDS", "DEFAULT_FUNDS", "FINAL_FUNDS")
        for name, slot in [(name, 8) for name in selected8] + [(name, 0) for name in selected0]:
            offset = 4 if name == "OFFHAND_PASS" else 1
            self.assertEqual(
                steps[by_name[name] + offset],
                f"await-cmd 8 following entity data: {slot}$ && data get entity alice SelectedItemSlot",
            )
        for name in ("ORDINARY_MENU_PRE", "ORDINARY_MENU"):
            self.assertIn("unless data entity alice Inventory[{Slot:8b}]", steps[by_name[name]])
        menu_use = next(i for i, line in enumerate(steps)
                        if line == "bot expect inventory-within 12 menu-after 90")
        self.assertLess(by_name["ORDINARY_MENU_PRE"], menu_use)
        self.assertGreater(by_name["ORDINARY_MENU"], menu_use)

        self.assertIn("if block 1026 100 1024 minecraft:polished_andesite",
                      steps[by_name["ORDINARY_PLACED"]])
        self.assertLess(by_name["ORDINARY_PLACED"],
                        steps.index("cmd setblock 1026 100 1024 minecraft:air"))
        for name in ("PAID_RED", "NOOP_RED", "OFFHAND_PASS", "ORDINARY_PLACED",
                     "PAID_BLUE", "CREATIVE_DEFAULT", "FINAL_RED", "COLD_RED"):
            i = by_name[name]
            self.assertEqual(steps[i + 1:i + 4], [
                "await-cmd 8 following block data: 2$ && data get block " + SITE + " rm",
                "await-cmd 8 following block data: 731$ && data get block " + SITE + " RelayDyeProof.Token",
                "await-cmd 8 following block data: 1b$ && data get block " + SITE + " RelayDyeProof.Keep",
            ])

    def test_real_uses_hand_and_cold_fences(self):
        steps = self.steps
        uses = [i for i, line in enumerate(steps) if line.startswith(USE)]
        self.assertEqual(len(uses), 8)
        for sequence, pos in enumerate(uses, 1):
            self.assertEqual(steps[pos], USE + (" main" if sequence == 3 else ""))
            self.assertEqual(steps[pos + 1], ACK + str(sequence) + "$")
        for sequence in (2, 3, 4):
            pos = uses[sequence - 1]
            self.assertEqual(steps[pos + 2:pos + 4], CLOSED)
        menu = uses[4]
        self.assertEqual(steps[menu + 2:menu + 7], [
            "bot expect inventory-within 12 menu-after 90",
            r"await 15 ^\[bot\] expect inventory ok menu 90 after generation \d+: window \d+ generation \d+$",
            "bot expect inventory-within 12 slot 45 minecraft:redstone 1",
            r"await 15 ^\[bot\] expect inventory ok slot 45 minecraft:redstone 1$",
            "bot inventory-close",
        ])
        offhand = "cmd item replace entity alice weapon.offhand with minecraft:stick[minecraft:custom_data={RelayDyeToken:16}] 2"
        self.assertLess(steps.index(offhand), uses[2])
        self.assertGreater(steps.index("cmd item replace entity alice weapon.offhand with minecraft:air"),
                           uses[2])
        self.assertLess(steps.index("cmd gamemode creative alice"), uses[6])
        self.assertEqual(steps.count("cmd gamemode survival alice"), 2)
        self.assertGreater(max(i for i, line in enumerate(steps) if line == "cmd gamemode survival alice"),
                           uses[6])
        funds = [line for line in steps if line.startswith("cmd item replace ")]
        self.assertEqual(funds, [
            "cmd item replace entity alice hotbar.0 with minecraft:red_dye[minecraft:custom_data={RelayDyeToken:11}] 2",
            offhand,
            "cmd item replace entity alice weapon.offhand with minecraft:air",
            "cmd item replace entity alice hotbar.0 with minecraft:polished_andesite[minecraft:custom_data={RelayDyeToken:21}] 2",
            "cmd item replace entity alice hotbar.0 with minecraft:blue_dye[minecraft:custom_data={RelayDyeToken:31}] 2",
            "cmd item replace entity alice hotbar.0 with minecraft:light_blue_dye[minecraft:custom_data={RelayDyeToken:41}] 3",
            "cmd item replace entity alice hotbar.0 with minecraft:red_dye[minecraft:custom_data={RelayDyeToken:51}] 2",
        ])
        self.assertFalse(any(line.startswith("cmd give ") for line in steps))

        starts = [i for i, line in enumerate(steps) if line == "start"]
        stops = [i for i, line in enumerate(steps) if line == "stop"]
        self.assertEqual((len(starts), len(stops)), (2, 2))
        self.assertLess(uses[-1], stops[0])
        self.assertLess(stops[0], starts[1])
        self.assertEqual(steps.count("botstart alice"), 2)
        self.assertEqual(steps.count(UUID), 3)
        cold = steps[starts[1]:]
        self.assertEqual(cold.count(UUID), 1)
        self.assertFalse(any(line.startswith(("cmd setblock ", "cmd item replace ", "cmd data merge ",
                                              "cmd tp ", "cmd gamemode ", "cmd clear ", "bot use "))
                             for line in cold))
        for stop in stops:
            self.assertEqual(steps[stop - 3:stop + 2], [
                "cmd save-all flush", "await 15 Saved the game", "bot quit", "stop", STOP_GUARD,
            ])
        self.assertTrue(steps[-1].startswith("reject-log (?i)panicked"))
        self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 2)

    def test_exact_native_shutdown_diagnostics_and_offline_actor(self):
        storage = re.compile(STOP_GUARD.removeprefix("reject-log "))
        for message in (
            "Failed to save maps: denied",
            "Failed flushing chunk data: denied",
            "Failed flushing entity data: denied",
            "Failed flushing due regions: denied",
            "Failed syncing idle regions: denied",
            "Failed writing Chunk to disk denied",
            "Failed writing region file: denied",
            "Failed to join map save task: denied",
            "Failed to join map save task during shutdown: denied",
        ):
            self.assertIsNotNone(storage.search("WARN " + message))
        for message in (
            "Failed to flush packet for client 1: closed",
            "Failed to flush packets for client 1: closed",
            "failed writing Chunk to disk",
            "Failed to join map save tasking",
        ):
            self.assertIsNone(storage.search("WARN " + message))
        digest = bytearray(hashlib.md5(b"OfflinePlayer:alice").digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        words = ", ".join(map(str, struct.unpack(">4i", digest)))
        receipt = re.compile(UUID.removeprefix("await-cmd 8 ").split(" && ", 1)[0])
        statement = f"alice has the following entity data: [I; {words}]"
        self.assertIsNotNone(receipt.search(statement))
        self.assertIsNone(receipt.search(statement.replace("alice", "bob")))
        self.assertIsNone(receipt.search(statement.replace("alice", "malice")))
        self.assertIsNone(receipt.search(statement.replace("1089854291", "1089854292")))


if __name__ == "__main__":
    unittest.main()
