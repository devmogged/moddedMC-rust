import unittest
from pathlib import Path

from port_spawn_habitat import darkness_habitat

CASES = {
    "magnetic": ((7036, -32, -2288), ("alexscaves:teletor", "alexscaves:boundroid")),
    "toxic": ((2524, -32, 2224), ("alexscaves:brainiac", "alexscaves:nucleeper")),
}


class SpawnHabitatTests(unittest.TestCase):
    def test_canonical_habitats(self):
        root = Path(__file__).resolve().parents[1]
        for key, (center, species) in CASES.items():
            scenario = root / f"tests/scenarios/alexscaves-{key}-grounded-spawns.txt"
            self.assertEqual(darkness_habitat("alexscaves", "alexscaves:" + key + "_caves", center, species),
                             scenario.read_text())

    def test_invalid_and_ambiguous_controls(self):
        for center, species in (
            ((0, 311, 0), ("example:mob",)),
            ((0, 0, 0), ("example:mob", "example:mob")),
            ((0, 0, 0), ("foreign:mob",)),
            ((0, 0, 0), ("example:mob\nstop",)),
        ):
            with self.subTest(center=center, species=species), self.assertRaises(ValueError):
                darkness_habitat("example", "example:biome", center, species)
