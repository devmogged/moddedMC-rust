"""Static checks for the held colony paid-range/cold fixture; no server launch."""

import hashlib
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


POS = "1026 106 1027"
FLOOR = "1026 105 1027"
COLONY = "farmersdelight:brown_mushroom_colony"
ITEM = "minecraft:bone_meal"
PHASES = (
    ("Before", "0", 4),
    ("Range", "immature", 3),
    ("CapReady", "2", 3),
    ("Capped", "3", 2),
    ("MatureNoDebit", "3", 2),
    ("Cold", "3", 2),
)


def paid_query(phase, age, count):
    if age == "immature":
        state = (
            f"if block {POS} {COLONY} unless block {POS} {COLONY}[age=0] "
            f"unless block {POS} {COLONY}[age=3]"
        )
    else:
        state = f"if block {POS} {COLONY}[age={age}]"
    nbt = (
        f'{{SelectedItemSlot:0,Inventory:[{{Slot:0b,id:"{ITEM}",count:{count}}}]}}'
    )
    return (
        f"execute if loaded {FLOOR} if loaded {POS} "
        f"if block {FLOOR} farmersdelight:rich_soil {state} "
        f"if entity @a[name=tester,nbt={nbt}] run say FD5733{phase}"
    )


class ColonyBonemealFixtureTest(unittest.TestCase):
    def test_strict_colony_receipts_require_ack_then_paid_observations_and_cold(self):
        path = fast_scenario.ROOT / "tests/scenarios/farmersdelight-colony-bonemeal-custody.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        lifecycle = [(i, step) for i, step in enumerate(steps) if step in ("start", "stop")]
        self.assertEqual([step for _, step in lifecycle], ["start", "stop", "start", "stop"])
        first, stop, cold, end = [i for i, _ in lifecycle]
        self.assertEqual(steps[0], r"mods target\mods\farmersdelight.mmc")
        self.assertEqual(
            [step for step in steps if step.startswith("botstart ")], ["botstart tester"] * 2
        )
        self.assertIn("cmd gamerule minecraft:random_tick_speed 0", steps[first:stop])
        self.assertIn("cmd gamemode survival tester", steps[first:stop])
        self.assertEqual(
            [step for step in steps if step.startswith("cmd item replace ")],
            [f"cmd item replace entity tester hotbar.0 with {ITEM} 4"],
        )

        def assertion(step):
            verb, arg = step.split(None, 1)
            waiting, seconds, command, patterns, compiled = fast_scenario.parse_assertion(verb, arg)
            self.assertTrue(waiting)
            self.assertGreater(seconds, 0)
            self.assertEqual(len(patterns), 1)
            return command, compiled[0]

        def matches(pattern, correct, *wrong):
            self.assertIsNotNone(pattern.search(correct))
            for value in wrong:
                with self.subTest(correct=correct, wrong=value):
                    self.assertIsNone(pattern.search(value))

        queries = []
        for i, step in enumerate(steps):
            if step.startswith("await-cmd "):
                command, pattern = assertion(step)
                queries.append((i, command, pattern))
        self.assertEqual(len(queries), 23)

        # Match the exact offline Java identity derived by the pinned engine,
        # not merely a UUID-shaped reply. Raw inventory remains a separate
        # receipt from the more precise typed phase predicate.
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        uuid_ints = struct.unpack(">4i", digest)
        self.assertEqual(uuid_ints, (-578668020, -1186318689, -1395204654, -2015160306))
        uuid_text = ", ".join(str(value) for value in uuid_ints)

        positions = {}
        for phase, age, count in PHASES:
            command = paid_query(phase, age, count)
            records = [(i, regex) for i, query, regex in queries if query == command]
            self.assertEqual(len(records), 1, phase)
            index, regex = records[0]
            positions[phase] = index
            marker = "FD5733" + phase
            matches(
                regex, f"[Server] {marker}", f"[Server] {marker.lower()}",
                f"[Server] {marker} extra", f"[Server] x{marker}", "[Server] FD5733Other",
            )

            command, uuid = assertion(steps[index + 1])
            self.assertEqual(command, "data get entity tester UUID")
            matches(
                uuid, f"tester has the following entity data: [I; {uuid_text}]",
                "tester has the following entity data: [I; 0, 0, 0, 0]",
                f"tester has the following entity data: [I; {uuid_text} extra]",
            )
            command, inventory = assertion(steps[index + 2])
            self.assertEqual(command, "data get entity tester Inventory")
            matches(
                inventory, f'tester has the following entity data: [{{id:"{ITEM}",count:{count},Slot:0b}}]',
                "tester has the following entity data: []",
                f"tester has the following entity data: [I; {uuid_text}]",
                f"tester has the following entity data: {count}",
            )

            if phase == "CapReady":
                continue
            self.assertEqual(
                steps[index + 3], f"bot expect inventory-within 8 slot 36 {ITEM} {count}"
            )
            command, wire = assertion(steps[index + 4])
            self.assertIsNone(command)
            matches(
                wire, f"[bot] expect inventory ok slot 36 bone_meal {count}",
                f"[bot] expect inventory ok slot 36 bone_meal {count + 1}",
                f"[bot] expect inventory ok slot 37 bone_meal {count}",
                f"[bot] expect inventory ok slot 36 wheat {count}",
            )
            command, total = assertion(steps[index + 5])
            self.assertEqual(command, f"clear tester {ITEM} 0")
            matches(
                total, f"Found {count} matching item(s) on player tester",
                f"Found {count + 1} matching items on player tester",
                f"Found {count} matching items on player other",
            )

        uses = [i for i, step in enumerate(steps) if step.startswith("bot use ")]
        self.assertEqual(len(uses), 3)
        for sequence, index, phase in zip(
            (1, 2, 3), uses, ("Range", "Capped", "MatureNoDebit"), strict=True
        ):
            self.assertEqual(steps[index], f"bot use {POS} north")
            command, ack = assertion(steps[index + 1])
            self.assertIsNone(command)
            matches(
                ack, f"[bot] block ack {sequence}", f"[bot] block ack {sequence + 1}",
                f"[bot] block ack {sequence} extra",
            )
            self.assertEqual(positions[phase], index + 2)

        self.assertLess(positions["Before"] + 5, uses[0])
        cap_setup = (
            f"cmd execute if block {POS} {COLONY}[age=1] "
            f"run setblock {POS} {COLONY}[age=2]"
        )
        self.assertEqual(steps[positions["Range"] + 6], cap_setup)
        self.assertEqual(positions["CapReady"], steps.index(cap_setup) + 1)
        self.assertEqual(uses[1], positions["CapReady"] + 3)
        self.assertLess(positions["Capped"] + 5, uses[2])
        save = positions["MatureNoDebit"] + 6
        self.assertEqual(steps[save], "cmd save-all flush")
        self.assertEqual(steps.count("cmd save-all flush"), 1)
        command, saved = assertion(steps[save + 1])
        self.assertIsNone(command)
        matches(saved, "Saved the game", "Saving the game", "Saved the game extra")
        self.assertEqual(steps[save + 2:stop], ["bot quit"])
        self.assertEqual(steps[stop + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
        self.assertEqual(cold, stop + 2)
        self.assertLess(cold, positions["Cold"])
        self.assertLess(positions["Cold"] + 5, end)
        self.assertEqual(steps[positions["Cold"] + 6:end], ["bot quit"])
        self.assertEqual(
            [step for step in steps[cold + 1:end] if step.startswith("cmd ")],
            ["cmd forceload add 1020 1020 1030 1030"],
        )
        self.assertFalse(any(step.startswith(("bot use ", "bot hotbar ")) for step in steps[cold:end]))
        self.assertEqual(
            steps[-4:],
            ["stop", r"expect ^\[scenario\] normal-stop exit-code=0$",
             r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error",
             r"reject-log (?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file|Failed to join map save task(?::| during shutdown:))"],
        )
        self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 2)
        failures = fast_scenario._compile_rx(steps[-1].split(None, 1)[1])
        for line in ("Failed to save server data", "Failed flushing chunk data",
                     "Failed flushing entity data", "Failed flushing due regions",
                     "Failed syncing idle regions", "Failed writing Chunk to disk",
                     "Failed writing region file", "Failed to join map save task: cancelled",
                     "Failed to join map save task during shutdown: cancelled"):
            self.assertIsNotNone(failures.search(line))
        self.assertIsNone(failures.search("Saved the game"))
        self.assertIsNone(failures.search("Failed to flush client connection"))


if __name__ == "__main__":
    unittest.main()
