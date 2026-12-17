import unittest
from pathlib import Path

from port_fall_contact import reset_case


class FallContactTests(unittest.TestCase):
    def test_generated_case_matches_fixture(self):
        root = Path(__file__).resolve().parents[1]
        fixture = root / "tests/scenarios/alexscaves-purple-soda-living-fall.txt"
        self.assertEqual(reset_case("alexscaves", "alexscaves:purple_soda"), fixture.read_text())

    def test_rejects_unsafe_or_empty_input(self):
        for package, fluid in (("../example", "example:fluid"), ("example", "minecraft:air"),
                               ("example", "example:fluid\nstop")):
            with self.subTest(package=package, fluid=fluid), self.assertRaises(ValueError):
                reset_case(package, fluid)
