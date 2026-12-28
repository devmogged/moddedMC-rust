"""Static scope controls for the optional paired fortress command fixture."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/place-structure-fortress"
REFERENCE = ROOT / "tests/scenarios/worldgen-fortress-corridor-stairs.txt"
NETHER = "cmd execute in minecraft:the_nether"
PASS = r"expect ^(?:\[[^\r\n]+\]: System chat: )?Test passed$"
WITNESSES = (
    ("1060 68 352", "minecraft:nether_bricks"),
    ("1060 63 352", "minecraft:nether_brick_stairs"),
    ("1058 64 352", "minecraft:nether_brick_fence"),
    ("1052 61 364", "minecraft:nether_bricks"),
    ("1052 56 364", "minecraft:nether_brick_stairs"),
    ("1052 57 362", "minecraft:nether_brick_fence"),
)
CLEARED = tuple((pos, block) for pos, block in WITNESSES if not block.endswith("_fence"))
LOADED = ("1074 64 258", "1060 68 352", "1052 61 364")
PLACE = " ".join((
    NETHER,
    *(f"if loaded {pos}" for pos in LOADED),
    *(f"if block {pos} minecraft:air" for pos, _ in CLEARED),
    "positioned 1074 64 258 run place structure minecraft:fortress",
))


class FortressCommandFixture(unittest.TestCase):
    def steps(self):
        return [
            line for line in (FIXTURE / "probe.txt").read_text(encoding="utf-8").splitlines()
            if line and not line.startswith("#")
        ]

    def test_only_the_authored_witness_cells_are_cleared_then_the_real_command_runs(self):
        steps = self.steps()
        self.assertEqual(steps[:4], [
            "seed 20261120", "area 0 150 0 0 150 0",
            "gamerules deterministic", "start",
        ])
        self.assertEqual(steps[-1], "stop")
        self.assertEqual([line for line in steps if line.startswith("tick ")],
                         ["tick 200", "tick 20", "tick 20"])
        commands = [
            NETHER + " run seed",
            NETHER + " run forceload add 976 240 1151 383",
            *(f"{NETHER} if loaded {pos}" for pos in LOADED),
            *(f"{NETHER} if block {pos} {block} run setblock {pos} minecraft:air"
              for pos, block in CLEARED),
            *(f"{NETHER} if block {pos} minecraft:air" for pos, _ in CLEARED),
            PLACE,
            *(f"{NETHER} if block {pos} {block}" for pos, block in WITNESSES),
        ]
        self.assertEqual([line for line in steps if line.startswith("cmd ")], commands)
        for command in commands:
            if command.startswith(NETHER + " if ") and " run " not in command:
                self.assertEqual(steps[steps.index(command) + 1], PASS)
        self.assertEqual(steps[steps.index(PLACE) + 1:steps.index(PLACE) + 3],
                         ["expect [Pp]laced structure .*fortress", "tick 20"])
        last_pos, last_block = CLEARED[-1]
        last_clear = f"{NETHER} if block {last_pos} {last_block} run setblock {last_pos} minecraft:air"
        self.assertEqual(steps[steps.index(last_clear) + 1], "tick 20")
        self.assertEqual(steps[steps.index(NETHER + " run seed") + 1],
                         r"expect Seed: \[20261120\]$")
        self.assertEqual([line for line in steps if not line.startswith(("cmd ", "expect ", "tick "))],
                         steps[:4] + ["stop"])

    def test_existing_corridor_witnesses_are_within_the_two_bounded_saved_boxes(self):
        prior = REFERENCE.read_text(encoding="utf-8")
        readme = (FIXTURE / "README.md").read_text(encoding="utf-8")
        boxes = (
            ((1058, 55, 352), (1062, 68, 361)),
            ((1043, 48, 362), (1052, 61, 366)),
        )
        for pos, block in WITNESSES:
            self.assertIsNotNone(re.search(r"if block " + re.escape(f"{pos} {block}")
                                           + r"(?:\[|\s|$)", prior))
            point = tuple(map(int, pos.split()))
            self.assertEqual(sum(all(lo[i] <= point[i] <= hi[i] for i in range(3))
                                 for lo, hi in boxes), 1)
            self.assertTrue(976 <= point[0] <= 1151 and 240 <= point[2] <= 383)
        for lo, hi in boxes:
            self.assertEqual((hi[0] - lo[0] + 1) * (hi[1] - lo[1] + 1)
                             * (hi[2] - lo[2] + 1), 700)
            self.assertIn(" ".join(map(str, lo + hi)), readme)
        self.assertIn("**unrun**", readme)
        self.assertNotIn("tests/harness", str(FIXTURE.relative_to(ROOT)))


if __name__ == "__main__":
    unittest.main()
