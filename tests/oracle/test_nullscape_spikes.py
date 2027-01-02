from collections import Counter
import unittest

import nullscape_spikes as towers


class SpikeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.native = towers.model(0)
        cls.java = towers.model(towers.SEED)

    def test_fixed_seam_and_cages(self):
        self.assertEqual(list(towers.layout(0))[1], (33, 24, 3, 91, False))
        self.assertEqual(list(towers.layout(towers.SEED))[1], (33, 24, 5, 103, False))
        self.assertEqual(self.java[-34, 79, -25], (towers.BEDROCK, ()))
        self.assertEqual(self.java[-36, 79, -27], (towers.BARS, (
            ("east", "true"), ("north", "false"), ("south", "true"),
            ("waterlogged", "false"), ("west", "false"))))
        self.assertEqual(self.java[33, 83, -25], (towers.FIRE, ()))
        self.assertNotIn((33, 84, -25), self.java)

    def test_equal_totals_do_not_prove_equal_layout(self):
        for blocks in self.native, self.java:
            self.assertEqual(Counter(v[0] for v in blocks.values()), {
                towers.OBSIDIAN: 40499, towers.BARS: 146, towers.BEDROCK: 10, towers.FIRE: 10})
        self.assertEqual(towers.identify(self.native, self.java), (0, {
            "minecraft:full": 2156, "minecraft:spawn": 14203, "minecraft:light": 6712}))
        self.assertEqual(towers.identify(self.java, self.java), (towers.SEED, {}))

    def test_missing_extra_wrong_face_and_wrong_reference_are_not_evidence(self):
        missing = self.native.copy()
        del missing[42, 94, 0]
        extra = {**self.native, (0, 0, 0): (towers.OBSIDIAN, ())}
        face = {**self.native, (10, 79, 37): self.native[14, 79, 41]}
        fire = {**self.native, (42, 95, 0): (towers.FIRE, (("age", "1"),))}
        for broken in (missing, extra, face, fire):
            with self.assertRaises(ValueError):
                towers.identify(broken, self.java)
        with self.assertRaises(ValueError):
            towers.identify(self.native, self.native)


if __name__ == "__main__":
    unittest.main()
