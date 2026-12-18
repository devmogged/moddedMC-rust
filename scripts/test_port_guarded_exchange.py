from pathlib import Path
import unittest

from port_guarded_exchange import vent_exchange

ARGS = ("alexscaves", "alexscaves:geothermal_vent_thin", "alexscaves:acid",
        "minecraft:glass_bottle", "alexscaves:radon_bottle")


class GuardedExchangeTests(unittest.TestCase):
    def test_canonical_fixture(self):
        root = Path(__file__).resolve().parents[1]
        self.assertEqual(vent_exchange(*ARGS),
                         (root / "tests/scenarios/alexscaves-vent-radon-exchange.txt").read_text())

    def test_rejects_unsafe_or_ineffective_data(self):
        for index, bad in ((0, "../evil"), (2, ARGS[1]), (3, "minecraft:air"), (4, "x:y\nstop")):
            args = list(ARGS)
            args[index] = bad
            with self.subTest(index=index), self.assertRaises(ValueError):
                vent_exchange(*args)
