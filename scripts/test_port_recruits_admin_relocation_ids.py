"""Synthetic receipt controls; no server launch."""
import unittest

from recruits_admin_relocation_ids import ROUNDS, TAGS, verify

ORIGINAL = {
    TAGS[0]: (1, -2, 3, 4),
    TAGS[1]: (5, 6, 7, -8),
    TAGS[2]: (9, 10, 11, 12),
}


def transcript(rounds=ROUNDS, change=None):
    output = []
    for index in range(rounds):
        for tag, value in ORIGINAL.items():
            if change:
                value = change(index, tag, value)
            words = ", ".join(map(str, value))
            output.extend((
                "> await-cmd 15 UUID && data get entity "
                f"@e[type=recruits:recruit,tag={tag},limit=1] UUID",
                f"  ok: Recruit has the following entity data: [I; {words}]",
            ))
    return "\n".join(output)


class AdminRelocationIdentities(unittest.TestCase):
    def test_four_exact_rounds(self):
        self.assertEqual(verify(transcript()), ORIGINAL)

    def test_replacement_and_duplicate(self):
        with self.assertRaises(ValueError):
            verify(transcript(change=lambda i, tag, value:
                              (99, 0, 0, 1) if i == 3 and tag == TAGS[1] else value))
        with self.assertRaises(ValueError):
            verify(transcript(change=lambda _i, _tag, _value: ORIGINAL[TAGS[0]]))

    def test_invalid_values(self):
        for invalid in ((0, 0, 0, 0), (2**31, 0, 0, 0), (2317, 2, 0, 102)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                verify(transcript(change=lambda _i, tag, value:
                                  invalid if tag == TAGS[0] else value))

    def test_missing_extra_and_unbound_receipt(self):
        for bad in (
            transcript(ROUNDS - 1),
            transcript(ROUNDS + 1),
            transcript().replace("  ok: Recruit has the following entity data: [I; 1, -2, 3, 4]\n", "", 1),
            transcript().replace("  ok: Recruit has the following entity data: [I; 1, -2, 3, 4]",
                                 "> cmd say unrelated", 1),
            transcript().replace(TAGS[0], TAGS[1], 1),
        ):
            with self.subTest(bad=bad[:60]), self.assertRaises(ValueError):
                verify(bad)


if __name__ == "__main__":
    unittest.main()
