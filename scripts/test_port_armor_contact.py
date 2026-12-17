import unittest
from pathlib import Path

from port_armor_contact import scenario


class ArmorContactTest(unittest.TestCase):
    def test_reviewed_case_matches_generator(self):
        root = Path(__file__).resolve().parents[1]
        source = root / "tests/scenarios/alexscaves-acid-player-armor.txt"
        self.assertEqual(source.read_text(encoding="utf-8"),
                         scenario("alexscaves", "alexscaves:acid", "minecraft:leather_boots"))

    def test_invalid_fixture_ids_are_rejected(self):
        for package, block, armor in [
            ("../bad", "demo:fluid", "minecraft:leather_boots"),
            ("demo", "demo:fluid\nstop", "minecraft:leather_boots"),
            ("demo", "demo:fluid", "minecraft:leather_boots[damage=1]"),
        ]:
            with self.subTest(package=package, block=block, armor=armor), self.assertRaises(ValueError):
                scenario(package, block, armor)
