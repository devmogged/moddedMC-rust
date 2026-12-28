"""Static checks for the held direct colony maturity/cold scene; no launch."""

import hashlib
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


BROWN = "farmersdelight:brown_mushroom_colony"
RED = "farmersdelight:red_mushroom_colony"
FLOORS = ("1024 105 1027", "1026 105 1027")
TARGETS = ("1024 106 1027", "1026 106 1027")
TAG = "#minecraft:mushroom_grow_block"


def predicates(brown, red, bc, rc, selected, pose):
    conditions = []
    if pose:
        conditions.append("positioned 1025.5 105 1025.5 if entity @a[name=tester,distance=..0.25]")
    for floor, target, item, mature in zip(FLOORS, TARGETS, (BROWN, RED), (brown, red), strict=True):
        block = item + "[age=3]" if mature else "minecraft:air"
        conditions.append(
            f"if loaded {floor} if loaded {target} if block {floor} farmersdelight:rich_soil "
            f"if block {floor} {TAG} if block {target} {block}"
        )
    selected_nbt = "" if selected is None else f"SelectedItemSlot:{selected},"
    conditions.append(
        f'if entity @a[name=tester,nbt={{{selected_nbt}Inventory:'
        f'[{{Slot:0b,id:"{BROWN}",count:{bc}}},{{Slot:1b,id:"{RED}",count:{rc}}}]}}]'
    )
    return " ".join(conditions)


class DirectColonyMatureFixtureTest(unittest.TestCase):
    def assertion(self, step):
        verb, arg = step.split(None, 1)
        _, _, command, _, compiled = fast_scenario.parse_assertion(verb, arg)
        self.assertEqual(len(compiled), 1)
        return command, compiled[0]

    def matches(self, regex, positive, *negative):
        self.assertIsNotNone(regex.search(positive), positive)
        for value in negative:
            self.assertIsNone(regex.search(value), value)

    def marker(self, step, name, brown, red, bc, rc, selected, pose=False):
        query, pattern = self.assertion(step)
        full_name = "FD5750" + name
        self.assertEqual(
            query,
            f"execute {predicates(brown, red, bc, rc, selected, pose)} run say {full_name}",
        )
        self.matches(
            pattern, f"[Server] {full_name}", f"[Server] x{full_name}",
            f"[Server] {full_name.lower()}", f"[Server] {full_name} extra",
        )

    def paid(self, steps, start, bc, rc):
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        ints = struct.unpack(">4i", digest)
        self.assertEqual(ints, (-578668020, -1186318689, -1395204654, -2015160306))
        uuid = ", ".join(map(str, ints))
        query, pattern = self.assertion(steps[start])
        self.assertEqual(query, "data get entity tester UUID")
        self.matches(
            pattern, f"tester has the following entity data: [I; {uuid}]",
            "tester has the following entity data: [I; 0, 0, 0, 0]",
        )
        query, pattern = self.assertion(steps[start + 1])
        self.assertEqual(query, "data get entity tester Inventory")
        self.matches(
            pattern,
            f'tester has the following entity data: [{{id:"{BROWN}",count:{bc},Slot:0b}},'
            f'{{id:"{RED}",count:{rc},Slot:1b}}]',
            "tester has the following entity data: []", "tester has the following entity data: 0",
        )
        for offset, item, slot, count in zip(
            (2, 5), (BROWN, RED), (36, 37), (bc, rc), strict=True
        ):
            self.assertEqual(
                steps[start + offset], f"bot expect inventory-within 8 slot {slot} {item} {count}"
            )
            query, pattern = self.assertion(steps[start + offset + 1])
            self.assertIsNone(query)
            self.matches(
                pattern, f"[bot] expect inventory ok slot {slot} {item} {count}",
                f"[bot] expect inventory ok slot {slot} {item} {count + 1}",
                f"[bot] expect inventory ok slot {slot + 2} {item} {count}",
                f"[bot] expect inventory ok slot {slot} minecraft:air {count}",
            )
            query, pattern = self.assertion(steps[start + offset + 2])
            self.assertEqual(query, f"clear tester {item} 0")
            self.matches(
                pattern, f"Found {count} matching item(s) on player tester",
                f"Found {count + 1} matching item(s) on player tester",
                f"Found {count} matching item(s) on player other",
            )

    def test_both_direct_uses_require_mature_same_kind_and_exact_single_debit(self):
        path = fast_scenario.ROOT / "tests/scenarios/farmersdelight-colony-item-mature.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        self.assertEqual(steps[0], r"mods target\mods\farmersdelight.mmc")
        self.assertIn("cmd gamerule minecraft:random_tick_speed 0", steps)
        self.assertIn("cmd gamemode survival tester", steps)
        self.assertEqual(
            [s for s in steps if s.startswith("cmd setblock ")],
            [f"cmd setblock {floor} farmersdelight:rich_soil" for floor in FLOORS],
        )
        self.assertEqual(
            [s for s in steps if s.startswith("cmd item replace ")],
            [f"cmd item replace entity tester hotbar.0 with {BROWN} 2",
             f"cmd item replace entity tester hotbar.1 with {RED} 2"],
        )
        uses = [i for i, step in enumerate(steps) if step.startswith("bot use ")]
        self.assertEqual(len(uses), 2)
        brown, red = uses
        before = steps.index("bot hotbar 0") + 1
        self.marker(steps[before], "BrownBefore", False, False, 2, 2, 0, True)
        self.paid(steps, before + 1, 2, 2)
        self.assertEqual(brown, before + 9)
        for sequence, use, floor in zip((1, 2), uses, FLOORS, strict=True):
            self.assertEqual(steps[use], f"bot use {floor} up")
            query, pattern = self.assertion(steps[use + 1])
            self.assertIsNone(query)
            self.matches(
                pattern, f"[bot] block ack {sequence}", f"[bot] block ack {sequence + 1}",
                f"[bot] block ack {sequence} extra",
            )
        self.marker(steps[brown + 2], "BrownMature", True, False, 1, 2, 0)
        self.paid(steps, brown + 3, 1, 2)
        self.assertEqual(steps[brown + 11], "bot hotbar 1")
        self.marker(steps[red - 1], "RedBefore", True, False, 1, 2, 1, True)
        self.assertEqual(red, brown + 13)
        self.marker(steps[red + 2], "RedMature", True, True, 1, 1, 1)
        self.paid(steps, red + 3, 1, 1)
        self.assertEqual(steps[red + 11], "cmd save-all flush")

    def test_cold_same_saved_two_items_and_both_ages_terminal_guards(self):
        path = fast_scenario.ROOT / "tests/scenarios/farmersdelight-colony-item-mature.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        lifecycle = [(i, step) for i, step in enumerate(steps) if step in ("start", "stop")]
        self.assertEqual([step for _, step in lifecycle], ["start", "stop", "start", "stop"])
        _, stop, cold, end = [i for i, _ in lifecycle]
        self.assertEqual([s for s in steps if s.startswith("botstart ")], ["botstart tester"] * 2)
        self.assertEqual(steps.count("cmd save-all flush"), 1)
        self.assertEqual(steps[stop - 3], "cmd save-all flush")
        query, pattern = self.assertion(steps[stop - 2])
        self.assertIsNone(query)
        self.matches(pattern, "Saved the game", "saved the game", "Saved the game later")
        self.assertEqual(steps[stop - 1], "bot quit")
        self.assertEqual(cold, stop + 2)
        self.assertEqual(steps[cold + 1], "cmd forceload add 1020 1020 1030 1030")
        self.assertEqual(steps[cold + 2], "botstart tester")
        self.marker(steps[cold + 4], "Cold", True, True, 1, 1, None)
        self.paid(steps, cold + 5, 1, 1)
        self.assertEqual(end, cold + 14)
        self.assertEqual(steps[end - 1], "bot quit")
        self.assertFalse(any(
            s.startswith(("cmd setblock ", "cmd fill ", "cmd item replace ", "cmd give ", "bot use "))
            for s in steps[cold + 1:end]
        ))
        for i in (stop, end):
            self.assertEqual(steps[i + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
            query, regex = self.assertion(steps[i + 1])
            self.assertIsNone(query)
            self.matches(regex, "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1")
        self.assertEqual(steps[end + 2], r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error")
        self.assertEqual(steps[end + 3], r"reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)")
        self.assertEqual(len(steps), end + 4)
        self.assertEqual(fast_scenario._trailing_reject_start(steps), end + 2)
        _, regex = self.assertion(steps[end + 3])
        for error in ("Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region"):
            self.assertIsNotNone(regex.search("WARN " + error + " details"))
        self.assertIsNone(regex.search("[scenario] normal-stop exit-code=0"))


if __name__ == "__main__":
    unittest.main()
