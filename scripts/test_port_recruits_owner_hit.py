"""The two-owner gameplay receipt must observe real damage, not just a sent packet."""
import unittest

from recruits_owner_hit_health import QUERY, read_pairs


def reading(value: str) -> str:
    return f"{QUERY}\n> await 10 health\n  ok: Villager has the following entity data: {value}f\n"


HIT = "  ok: [bot] did: attack villager 1034.5 101 1025.5\n"


class OwnerHitReceiptTest(unittest.TestCase):
    def test_multiple_real_decreases(self):
        trial = reading("24.5") + HIT + reading("23.5")
        self.assertEqual(read_pairs(trial * 4, 4), [(24.5, 23.5)] * 4)

    def test_missing_unsuccessful_or_misordered_witness(self):
        for trial in (
            reading("20") + HIT + reading("20"),
            reading("20") + HIT + reading("20.5"),
            reading("20") + reading("18") + HIT,
            reading("20") + "> bot attack villager 1034.5 101 1025.5\n" + reading("18"),
            reading("20") + HIT + "  ok: Villager has the following entity data: 18.0f\n",
            reading("20") + HIT + QUERY + "\n> cmd say other\n",
        ):
            with self.subTest(trial=trial), self.assertRaises(ValueError):
                read_pairs(trial, 1)
