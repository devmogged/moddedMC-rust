"""The Follow gaze comparison must not accept a missing sample or stationary guard."""
import contextlib
import io
import math
import unittest

from recruits_follow_gaze import AGE, QUERIES, read_samples, validate


def fixture(variant, move=0.2):
    rows = []
    data = [[222.62], [223.62], [1061.5, 222., 1027.5]]
    for i in range(1, 17):
        x = 1032 + move * i
        height = 223.62 if variant == "eyes" else 222.
        pitch = -math.degrees(math.atan2(height - 222.62, 1061.5 - x))
        data.extend((i, [x, 221., 1027.5], [-90., pitch if i > 1 else 0.]))
    for (query, (_, _, suffix)), values in zip(list(QUERIES.items())[:3], data[:3]):
        rows.extend(answer(query, values, suffix))
    for i in range(1, 17):
        query = ("> await-cmd 10 ^Test passed && execute if entity "
                 "@e[type=minecraft:item,tag=gaze_clock,nbt={Age:" + str(i) + "s}]")
        assert AGE.fullmatch(query)
        rows += [query, "  ok: Test passed. Count: 1"]
        for (key, (_, _, suffix)), vals in zip(list(QUERIES.items())[3:], data[3*i+1:3*i+3]):
            rows.extend(answer(key, vals, suffix))
    return "\n".join(rows)


def answer(query, values, suffix):
    parts = [str(v) + suffix for v in values]
    value = parts[0] if len(parts) == 1 else "[" + ", ".join(parts) + "]"
    return ["> cmd data get entity " + query, "> await 10 has the following entity data:",
            "  ok: Fixture has the following entity data: " + value]


class FollowGaze(unittest.TestCase):
    def check(self, text, variant):
        with contextlib.redirect_stdout(io.StringIO()):
            return validate(read_samples(text), variant)

    def test_opposite_angles_fail(self):
        for case, other in (("eyes", "feet"), ("feet", "eyes")):
            log = fixture(case)
            self.check(log, case)
            with self.assertRaises(ValueError):
                self.check(log, other)

    def test_only_two_correct_pitch_samples_are_not_enough(self):
        parsed = read_samples(fixture("eyes"))
        for tick in range(3, 16):
            parsed[5 + tick * 3][1] = 0.0
        with contextlib.redirect_stdout(io.StringIO()), self.assertRaises(ValueError):
            validate(parsed, "eyes")

    def test_missing_tick_or_movement_fails(self):
        with self.assertRaises(ValueError):
            self.check(fixture("eyes").replace("Age:9s", "Age:8s"), "eyes")
        with self.assertRaises(ValueError):
            self.check(fixture("eyes", 0), "eyes")
        with self.assertRaises(ValueError):
            self.check(fixture("eyes").rsplit("  ok:", 1)[0], "eyes")


if __name__ == "__main__":
    unittest.main()
