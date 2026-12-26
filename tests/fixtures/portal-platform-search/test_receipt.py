"""Synthetic and static geometry tests only, not a server run."""
import hashlib
import json
from pathlib import Path
import re
import unittest
from unittest.mock import patch

import receipt

HERE = Path(__file__).resolve().parent
CASES = (
    ("A", (0, 70, 0), (6, 70, 0), (1, 76, 0), 3),
    ("B", (96, 70, 0), (92, 70, 0), (100, 70, 0), 4),
    ("C", (191, 70, 0), (185, 70, 0), (190, 70, 0), 5),
)


def synthetic_lines():
    # Mimic real child bot log format. Commands and their echoed text are not receipts.
    return [
        "server preparation",
        *[
            line
            for name, markers in receipt.SESSIONS
            for line in (
                f"[bot] joined as {name} at Vector3 {{ x: 0.5, y: 70.0, z: 4.5 }}",
                *[f"[bot] chat: PORTAL615_{marker}" for marker in markers],
            )
        ],
        "normal server shutdown"
    ]


def encode(lines):
    return ("\n".join(lines) + "\n").encode("utf-8")


def squared(a, b):
    return sum((x - y) ** 2 for x, y in zip(a, b))


def contains(x, z):
    # Exact static #615 strict two-corner block admission for fresh diameter384.
    return -192 <= x < 192 and -192 <= x + 1 < 192 and -192 <= z < 192 and -192 <= z + 1 < 192


class PortalFixture(unittest.TestCase):
    def test_received_marker_order_and_integrity(self):
        data = encode(synthetic_lines())
        result = receipt.verify(data)
        self.assertEqual(result, {"sessions": 7, "markers": 18,
                                  "sha256": hashlib.sha256(data).hexdigest()})

    def test_missing_duplicate_wrong_player_and_malformed_receipts(self):
        lines = synthetic_lines()
        index = lines.index("[bot] chat: PORTAL615_B_ARRIVAL")
        for bad in (
            lines[:index] + lines[index + 1:],
            lines[:index] + [lines[index]] + lines[index:],
            lines[:index] + ["[bot] chat: PORTAL615_B_ARRIVAL_fake"] + lines[index + 1:],
            lines[:index] + ["cmd tellraw portal_b {text:PORTAL615_B_ARRIVAL}"] + lines[index + 1:],
            lines[:index] + [lines[index + 1], lines[index]] + lines[index + 2:],
            [x.replace("joined as portal_c", "joined as outsider") for x in lines],
            lines + ["[bot] error: interrupted"],
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                receipt.verify(encode(bad))
        for bad in (b"", b"\xff", b"\x00"):
            with self.assertRaises(ValueError):
                receipt.verify(bad)
        with patch.object(receipt, "MAX_BYTES", 2), self.assertRaises(ValueError):
            receipt.verify(encode(lines))

    def test_fixture_data_and_nearest_tie_border_discriminants(self):
        nether = json.loads((HERE / "datapack/data/minecraft/dimension/the_nether.json").read_text())
        self.assertEqual(nether["type"], "minecraft:the_nether")
        self.assertEqual(nether["generator"], {
            "type": "minecraft:flat", "settings": {
                "biome": "minecraft:nether_wastes", "features": False, "lakes": False,
                "structure_overrides": [], "layers": [{"block": "minecraft:netherrack", "height": 120}],
            }})
        _, target, winner, loser, _ = CASES[0]
        self.assertEqual((squared(target, winner), squared(target, loser)), (36, 37))
        self.assertGreater(abs(winner[0] - target[0]), abs(loser[0] - target[0]))
        _, target, winner, loser, _ = CASES[1]
        self.assertEqual((squared(target, winner), squared(target, loser)), (16, 16))
        self.assertLess(winner[0] - target[0], loser[0] - target[0])
        _, target, winner, loser, _ = CASES[2]
        self.assertEqual((squared(target, winner), squared(target, loser)), (36, 1))
        self.assertTrue(contains(loser[0], loser[2]))
        self.assertFalse(contains(loser[0] + 1, loser[2]))
        self.assertTrue(contains(winner[0], winner[2]) and contains(winner[0] + 1, winner[2]))

    def test_actual_scenario_has_bounded_candidate_geometry_and_no_direct_dim_tp(self):
        scenario = (HERE / "scenario.txt").read_text(encoding="utf-8")
        commands = scenario.splitlines()
        joins = re.findall(r"^botstart (\w+)$", scenario, re.M)
        markers = re.findall(r'^cmd execute in minecraft:\w+ .+? run tellraw \w+ \{"text":"(PORTAL615_[A-Z0-9_]+)"\}$', scenario, re.M)
        self.assertEqual(joins, [name for name, _ in receipt.SESSIONS])
        self.assertEqual(markers, [receipt.PREFIX + label for _, labels in receipt.SESSIONS for label in labels])
        # Console tp resolves the command source's dimension. Permit only
        # explicit same-world moves gated by the player's current dimension
        # and, for source contact/arrival clearance, actual prior position.
        expected_tp = []
        for name, target_x, corner in (
            ("portal_a", 0, CASES[0][2]), ("portal_b", 96, CASES[1][2]),
            ("portal_c", 192, CASES[2][2]), ("portal_reuse", 0, CASES[0][2]),
        ):
            source_x = 8 * target_x + 4.5
            x, y, z = corner
            expected_tp.extend((
                f"cmd execute in minecraft:overworld if entity @a[name={name},distance=0..] run tp {name} {source_x} 70 2.5 0 0",
                f"cmd execute in minecraft:overworld positioned {source_x} 70 2.5 if entity @a[name={name},distance=..0.18] run tp {name} {source_x} 70 4.5 0 0",
                f"cmd execute in minecraft:the_nether positioned {x+0.5} {y} {z+0.5} if entity @a[name={name},distance=..1.75] run tp {name} {x+0.5} {y} {z+1.5} 0 0",
            ))
        self.assertEqual([line for line in commands if re.search(r"^cmd .*\btp\b", line)], expected_tp)
        self.assertEqual(commands.count("start"), 2)
        self.assertEqual(commands.count("stop"), 2)
        self.assertEqual(commands.count("await 30 Successfully filled 48 blocks?"), 6)
        for code, _, winner, loser, count in CASES:
            section = scenario.split(f"# INITIAL {code}:", 1)[1].split("\n# ", 1)[0]
            for x,y,z in (winner, loser):
                self.assertIn(f"run fill {x-1} {y} {z-1} {x+2} {y+3} {z+1} minecraft:air", section)
                for yy in range(y-1, y+5):
                    block = "netherrack" if yy in (y-1, y+4) else "air"
                    for xx in range(x-1, x+3):
                        for zz in range(z-1, z+2):
                            self.assertIn(f"if block {xx} {yy} {zz} minecraft:{block}", section)
            cold = scenario.split(f"# COLD {code}:", 1)[1].split("\n# ", 1)[0]
            self.assertIn(f"count:{count}", cold)
        self.assertIn("run worldborder set 384", scenario)
        self.assertIn("run worldborder get", scenario)


if __name__ == "__main__":
    unittest.main()
