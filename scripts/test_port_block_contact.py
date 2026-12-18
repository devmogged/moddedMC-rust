import unittest
from pathlib import Path

from port_block_contact import conversion_and_neighbor_case

_ARGS = ("alexscaves", "alexscaves:acid", "minecraft:water", "minecraft:mud",
         "alexscaves:metal_barrel[facing=east]", "alexscaves:rusty_barrel[facing=east]",
         "alexscaves:metal_barrel[facing=north]", "minecraft:iron_block")


class BlockContactTests(unittest.TestCase):
    def test_generated_case_matches_checked_scenario(self):
        root = Path(__file__).resolve().parents[1]
        self.assertEqual(conversion_and_neighbor_case(*_ARGS),
                         (root / "tests/scenarios/alexscaves-acid-mix-corrosion.txt").read_text())

    def test_rejects_injected_or_ineffective_cases(self):
        for index, bad in ((0, "../evil"), (7, "minecraft:iron_block\nstop"),
                           (3, _ARGS[1]), (5, _ARGS[4])):
            args = list(_ARGS)
            args[index] = bad
            with self.subTest(index=index), self.assertRaises(ValueError):
                conversion_and_neighbor_case(*args)
