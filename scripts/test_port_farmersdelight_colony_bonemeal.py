"""Static checks for the held colony paid-range/cold fixture; no server launch."""

from pathlib import Path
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
        self.assertEqual(len(queries), 11)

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

            if phase == "CapReady":
                continue
            self.assertEqual(
                steps[index + 1], f"bot expect inventory-within 8 slot 36 {ITEM} {count}"
            )
            command, wire = assertion(steps[index + 2])
            self.assertIsNone(command)
            matches(
                wire, f"[bot] expect inventory ok slot 36 bone_meal {count}",
                f"[bot] expect inventory ok slot 36 bone_meal {count + 1}",
                f"[bot] expect inventory ok slot 37 bone_meal {count}",
                f"[bot] expect inventory ok slot 36 wheat {count}",
            )
            command, total = assertion(steps[index + 3])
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

        self.assertLess(positions["Before"] + 3, uses[0])
        cap_setup = (
            f"cmd execute if block {POS} {COLONY}[age=1] "
            f"run setblock {POS} {COLONY}[age=2]"
        )
        self.assertEqual(steps[positions["Range"] + 4], cap_setup)
        self.assertEqual(positions["CapReady"], steps.index(cap_setup) + 1)
        self.assertEqual(uses[1], positions["CapReady"] + 1)
        self.assertLess(positions["Capped"] + 3, uses[2])
        self.assertEqual(steps[positions["MatureNoDebit"] + 4:stop], ["bot quit"])
        self.assertLess(stop, cold)
        self.assertLess(cold, positions["Cold"])
        self.assertLess(positions["Cold"] + 3, end)
        self.assertEqual(steps[positions["Cold"] + 4:end], ["bot quit"])
        self.assertEqual(
            [step for step in steps[cold + 1:end] if step.startswith("cmd ")],
            ["cmd forceload add 1020 1020 1030 1030"],
        )
        self.assertFalse(any(step.startswith(("bot use ", "bot hotbar ")) for step in steps[cold:end]))
        self.assertEqual(
            steps[-2:],
            ["stop", r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error"],
        )
        self.assertEqual(fast_scenario._trailing_reject_start(steps), len(steps) - 1)


if __name__ == "__main__":
    unittest.main()
