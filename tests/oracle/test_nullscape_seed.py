"""JDK java.util.Random draws; no server, pack download, or world needed."""
import unittest

import nullscape_seed as seed


class NullscapeSeedTests(unittest.TestCase):
    def test_next_long_includes_signed_low_word_and_overflow(self):
        for number, expected in [
            (12345, (6674089274190705457, -1236052134575208584)),
            (0, (-4962768465676381896, 4437113781045784766)),
            (247775869193412, (9223372034707292160, -9205194719319534514)),
        ]:
            rng = seed.LegacyRandom(number)
            self.assertEqual((rng.next_long(), rng.next_long()), expected)

    def test_bounded_uses_int_rejection_and_power_of_two_path(self):
        rng = seed.LegacyRandom(12345)
        self.assertEqual([rng.bounded(n) for n in (1073741825, 1073741825, 4, 2, 112)],
                         [776966251, 80902084, 1, 0, 13])
        for bad in (0, -1, 1 << 31):
            with self.assertRaises(ValueError):
                rng.bounded(bad)

    def test_both_skeleton_candidates_and_piece_draws(self):
        placement = {"spacing": 22, "separation": 12, "type": "minecraft:random_spread",
                     "spread_type": "linear", "salt": 461798080}
        for cell, coords, expected in [
            ((-18, -4), (-387, -82), (119, 2, 48)),
            ((5, -1), (113, -18), (116, 3, 85)),
        ]:
            self.assertEqual(seed.candidate(placement, *cell), coords)
            rng = seed.feature_random(*coords)
            self.assertEqual((19 + rng.bounded(221), rng.bounded(4), rng.bounded(112)), expected)

    def test_ship_grid_uses_triangular_draws_and_narrowed_salt(self):
        placement = {"spacing": 50, "separation": 30, "type": "minecraft:random_spread",
                     "spread_type": "triangular", "salt": 5615891543}
        self.assertEqual(seed.candidate(placement, 2, -1), (110, -39))
        self.assertEqual(seed.candidate(placement, -2, 0), (-88, 8))
        self.assertEqual(seed.candidate(placement, 3, 0), (160, 10))
        for change in ({"spread_type": "unknown"}, {"separation": 50}, {"salt": -1}):
            with self.assertRaises(ValueError):
                seed.candidate(placement | change, 0, 0)


if __name__ == "__main__":
    unittest.main()
