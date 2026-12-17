"""Offline checks for the two retained Nullscape starts. No server or pack needed."""
import unittest
from unittest.mock import patch

import nullscape_skeleton as skeleton


class NullscapeSkeletonTests(unittest.TestCase):
    def test_positional_rule_uses_java_int_before_long(self):
        # JDK Random.nextFloat()*2^24, including both sides of X overflow.
        for pos, numerator in [
            ((0, 0, 0), 12263604), ((-6234, 138, -1319), 3247547),
            ((1810, 125, -300), 7720594), ((685, 20, 0), 7632907),
            ((687, 20, 0), 9625504), ((-687, 20, 0), 6063611),
        ]:
            self.assertEqual(skeleton.sample(pos), numerator / (1 << 24))

    def test_rotation_changes_direction_but_not_vertical_axis(self):
        rotate = skeleton.rotate
        self.assertEqual(rotate((2, 3, 4), "x", "CLOCKWISE_180"), ((-2, 3, -4), "x"))
        for old, new in [("x", "z"), ("y", "y"), ("z", "x")]:
            self.assertEqual(rotate((2, 3, 4), old, "COUNTERCLOCKWISE_90"), ((4, 3, -2), new))
        with self.assertRaises(ValueError):
            rotate((2, 3, 4), "x", "NONE")

    def test_start_rejects_a_changed_processor_or_second_piece(self):
        part = {
            "PosX": 1808, "PosY": 116, "PosZ": -288, "id": "minecraft:jigsaw",
            "rotation": "COUNTERCLOCKWISE_90", "BB": (1808, 116, -331, 1851, 162, -288),
            "pool_element": {"projection": "rigid", "location": "nullscape:skeleton/2",
                             "processors": "nullscape:disintegrate_80"},
        }
        key = "nullscape:dragon_skeleton"
        start = {"id": key, "ChunkX": 113, "ChunkZ": -18, "Children": [part]}
        record = {"structures": {"starts": {key: start}}}
        self.assertEqual(skeleton.start(record, "east"), part["BB"])
        start["Children"].append(part)
        with self.assertRaises(ValueError):
            skeleton.start(record, "east")
        start["Children"].pop()
        part["pool_element"]["processors"] = "nullscape:disintegrate_50"
        with self.assertRaises(ValueError):
            skeleton.start(record, "east")

    def test_axis_and_extra_bones_checked_across_negative_chunk_seam(self):
        air = "minecraft:air"
        bone = {"id": skeleton.BONE, "properties": {"axis": "z"}}

        def fake_chunk(folder, cx, cz):
            self.assertIn((cx, cz), [(-1, -1), (0, -1)])
            # All air except X=-1, 0 and 1 at Y=16, Z=-1.
            bits = (1 << 60) if cx < 0 else 17
            words = (0,) * 15 + (bits,) + (0,) * 240
            return {"sections": [{"Y": y, "block_states": {"palette": [air, bone], "data": words}}
                                 for y in range(24)]}

        expected = {(-1, 16, -1): "z", (0, 16, -1): "x", (2, 16, -1): "air"}
        with patch.object(skeleton.saved, "chunk", fake_chunk):
            result = skeleton.observe(None, (-1, 16, -1, 2, 16, -1), expected)
        self.assertEqual(skeleton.problems(expected, result),
                         {(0, 16, -1): ("x", "z"), (1, 16, -1): ("not a bone", "z")})
        with self.assertRaises(ValueError):
            skeleton.problems(expected, {})
        with self.assertRaises(ValueError):
            skeleton.problems({}, {})


if __name__ == "__main__":
    unittest.main()
