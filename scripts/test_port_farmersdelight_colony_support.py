"""Static receipts for the held colony support dev-DLL scene; never launch it."""

import hashlib
import re
import struct
import sys
from pathlib import Path
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


SCENE = fast_scenario.ROOT / "tests/fixtures/farmersdelight-colony-support/support.txt"
ITEM = "farmersdelight:brown_mushroom_colony"
TAG = "#minecraft:mushroom_grow_block"
CASES = (
    ("DarkStone", "1025 299 1025", "1025 300 1025", "minecraft:stone", False, False, True, 4, 3),
    ("DarkGlass", "1027 299 1025", "1027 300 1025", "minecraft:glass", False, False, False, 3, 3),
    ("BrightStone", "1031 299 1031", "1031 300 1031", "minecraft:stone", False, True, False, 3, 3),
    ("BrightTagged", "1033 299 1031", "1033 300 1031", "farmersdelight:rich_soil", True, True, True, 3, 2),
)


def read_steps():
    return [
        line.strip()
        for line in SCENE.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    ]


def predicate(case, placed):
    _, floor, target, block, tagged, *_ = case
    material = ITEM if placed else "minecraft:air"
    return (
        f"if loaded {floor} if loaded {target} if block {floor} {block} "
        f"{'if' if tagged else 'unless'} block {floor} {TAG} if block {target} {material}"
    )


def inventory(count):
    return f'if entity @a[name=tester,nbt={{SelectedItemSlot:0,Inventory:[{{Slot:0b,id:"{ITEM}",count:{count}}}]}}]'


class ColonySupportFixtureTest(unittest.TestCase):
    def assertion(self, step):
        # Shared assertion grammar only. Do not read this raw-DLL dev scene
        # as a strict packaged scenario or launch a process from these tests.
        verb, arg = step.split(None, 1)
        _, _, command, _, compiled = fast_scenario.parse_assertion(verb, arg)
        self.assertEqual(len(compiled), 1)
        return command, compiled[0]

    def matches(self, regex, positive, *negative):
        self.assertIsNotNone(regex.search(positive), positive)
        for value in negative:
            self.assertIsNone(regex.search(value), value)

    def marker(self, step, label, expected):
        query, pattern = self.assertion(step)
        self.assertEqual(query, f"execute {expected} run say FD5739{label}")
        name = f"FD5739{label}"
        self.matches(
            pattern, f"[Server] {name}", f"[Server] x{name}",
            f"[Server] {name.lower()}", f"[Server] {name} extra",
        )

    def light(self, step, target, bright):
        query, pattern = self.assertion(step)
        self.assertEqual(query, f"execute in minecraft:overworld run abi_light_sample {target}")
        values = (13, 14, 15) if bright else tuple(range(13))
        prefix = f"abi light sample {target} sky=Some(15)"
        for raw in values:
            self.assertIsNotNone(pattern.search(f"{prefix} raw=Some({raw})"))
        for raw in set(range(17)) - set(values):
            self.assertIsNone(pattern.search(f"{prefix} raw=Some({raw})"))
        self.matches(
            pattern, f"abi light sample {target} sky=Some(0) raw=Some({values[0]})",
            f"{prefix} raw=None", f"abi light sample {target} sky=None raw=Some({values[0]})",
            f"abi light sample {target} sky=Some(16) raw=Some({values[0]})",
            f"abi light sample 0 0 0 sky=Some(15) raw=Some({values[0]})",
            f"{prefix} raw=Some({values[0]}) extra",
        )

    def paid(self, steps, i, count):
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        ints = struct.unpack(">4i", digest)
        self.assertEqual(ints, (-578668020, -1186318689, -1395204654, -2015160306))
        text = ", ".join(map(str, ints))
        query, pattern = self.assertion(steps[i])
        self.assertEqual(query, "data get entity tester UUID")
        self.matches(
            pattern, f"tester has the following entity data: [I; {text}]",
            "tester has the following entity data: [I; 0, 0, 0, 0]",
        )
        query, pattern = self.assertion(steps[i + 1])
        self.assertEqual(query, "data get entity tester Inventory")
        self.matches(
            pattern, f'tester has the following entity data: [{{id:"{ITEM}",count:{count},Slot:0b}}]',
            "tester has the following entity data: []", "tester has the following entity data: 0",
        )
        self.assertEqual(steps[i + 2], f"bot expect inventory-within 8 slot 36 {ITEM} {count}")
        query, pattern = self.assertion(steps[i + 3])
        self.assertIsNone(query)
        self.matches(
            pattern, f"[bot] expect inventory ok slot 36 {ITEM} {count}",
            f"[bot] expect inventory ok slot 36 {ITEM} {count + 1}",
            f"[bot] expect inventory ok slot 37 {ITEM} {count}",
            f"[bot] expect inventory ok slot 36 minecraft:air {count}",
        )
        query, pattern = self.assertion(steps[i + 4])
        self.assertEqual(query, f"clear tester {ITEM} 0")
        self.matches(
            pattern, f"Found {count} matching item(s) on player tester",
            f"Found {count + 1} matching item(s) on player tester",
            f"Found {count} matching item(s) on player other",
        )

    def test_loaded_support_matrix_requires_light_ack_and_exact_debit(self):
        steps = read_steps()
        self.assertEqual(steps[0], r"mods target\mods\farmersdelight.mmc target\fixtures\host_sky_light_fixture.dll")
        self.assertIn("cmd gamerule minecraft:random_tick_speed 0", steps)
        self.assertIn("cmd gamemode survival tester", steps)
        self.assertIn("cmd fill 1022 298 1022 1029 304 1028 minecraft:stone", steps)
        self.assertIn("cmd fill 1023 300 1023 1028 303 1027 minecraft:air", steps)
        self.assertIn("cmd setblock 1027 299 1025 minecraft:glass", steps)
        self.assertIn("cmd fill 1030 300 1028 1034 319 1033 minecraft:air", steps)
        self.assertEqual([s for s in steps if s.startswith("cmd item replace ")], [
            f"cmd item replace entity tester hotbar.0 with {ITEM} 4"
        ])
        self.paid(steps, steps.index("bot hotbar 0") + 1, 4)

        uses = [i for i, step in enumerate(steps) if step.startswith("bot use ")]
        self.assertEqual(len(uses), 4)
        for sequence, use, case in zip(range(1, 5), uses, CASES, strict=True):
            name, floor, target, _, _, bright, placed, before, after = case
            position = "1032.5 300 1029.5" if bright else "1026.5 300 1023.5"
            self.marker(
                steps[use - 2], name + "Before",
                f"positioned {position} if entity @a[name=tester,distance=..0.25] "
                + predicate(case, False) + " " + inventory(before),
            )
            self.light(steps[use - 1], target, bright)
            self.assertEqual(steps[use], f"bot use {floor} up")
            query, pattern = self.assertion(steps[use + 1])
            self.assertIsNone(query)
            self.matches(
                pattern, f"[bot] block ack {sequence}", f"[bot] block ack {sequence + 1}",
                f"[bot] block ack {sequence} extra",
            )
            self.marker(steps[use + 2], name + "After", predicate(case, placed) + " " + inventory(after))
            self.paid(steps, use + 3, after)
        self.assertFalse(any("[age=" in step for step in steps))

    def test_cold_reloads_same_support_outcomes_and_terminal_receipts(self):
        steps = read_steps()
        life = [(i, step) for i, step in enumerate(steps) if step in ("start", "stop")]
        self.assertEqual([step for _, step in life], ["start", "stop", "start", "stop"])
        first, stop, cold, end = [i for i, _ in life]
        self.assertEqual([s for s in steps if s.startswith("botstart ")], ["botstart tester"] * 2)
        self.assertEqual(steps.count("cmd save-all flush"), 1)
        self.assertEqual(steps[stop - 3], "cmd save-all flush")
        query, saved = self.assertion(steps[stop - 2])
        self.assertIsNone(query)
        self.matches(saved, "Saved the game", "saved the game", "Saved the game later")
        self.assertEqual(steps[stop - 1], "bot quit")
        self.assertEqual(steps[stop + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
        self.assertEqual(cold, stop + 2)
        self.assertEqual(steps[cold + 1], "cmd forceload add 1022 1022 1036 1034")
        self.assertEqual(steps[cold + 2], "botstart tester")
        for index, case in enumerate(CASES):
            self.light(steps[cold + 4 + index], case[2], case[5])
        marker = cold + 8
        self.marker(
            steps[marker], "Cold",
            " ".join(predicate(case, case[6]) for case in CASES) + " " + inventory(2),
        )
        self.paid(steps, marker + 1, 2)
        self.assertEqual(end, marker + 7)
        self.assertEqual(steps[end - 1], "bot quit")
        self.assertFalse(any(
            s.startswith(("cmd fill ", "cmd setblock ", "cmd item replace ", "cmd give ", "bot use "))
            for s in steps[cold + 1:end]
        ))
        self.assertEqual(steps[end + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
        self.assertEqual(steps[end + 2], r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error")
        self.assertEqual(steps[end + 3], r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))")
        self.assertEqual(len(steps), end + 4)
        stop_regex = re.compile(steps[end + 1].split(None, 1)[1])
        self.matches(stop_regex, "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1")
        error_regex = re.compile(steps[end + 3].split(None, 1)[1])
        for error in ("Failed to save server data", "Failed flushing chunk data",
                     "Failed flushing entity data", "Failed flushing due regions",
                     "Failed syncing idle regions", "Failed writing Chunk to disk",
                     "Failed writing region file", "Failed to join map save task: cancelled",
                     "Failed to join map save task during shutdown: cancelled"):
            self.assertIsNotNone(error_regex.search("WARN " + error + " details"))
        self.assertIsNone(error_regex.search("[scenario] normal-stop exit-code=0"))
        self.assertIsNone(error_regex.search("Failed to flush client connection"))
        self.assertLess(first, stop)


if __name__ == "__main__":
    unittest.main()
