"""Synthetic negative controls for the Colossus actual UUID transcript reader."""

import unittest

from check_legendary_colossus_identity import verify


QUERY = (
    "> await-cmd 8 following entity data: \\[I; -?\\d+, -?\\d+, -?\\d+, -?\\d+\\]$"
    " && data get entity @e[tag=sleeper,limit=1] UUID\n"
)
VALUE = "  ok: Iron Golem has the following entity data: [I; -7, 3, -2147483648, 9]\n"
BOOT = "> start\n" + QUERY + VALUE + "> stop\n"


class ColossusIdentityTest(unittest.TestCase):
    def test_exact_four_boot_identity(self):
        self.assertEqual(verify(BOOT * 4), (-7, 3, -2147483648, 9))

    def test_missing_changed_and_invalid_identity(self):
        for corrupt in (
            BOOT.replace(VALUE, ""),
            BOOT.replace("-7, 3", "-8, 3"),
            BOOT.replace("-2147483648", "-2147483649"),
            BOOT.replace("-7, 3, -2147483648, 9", "0, 0, 0, 0"),
        ):
            with self.assertRaises(ValueError):
                verify(BOOT * 3 + corrupt)

    def test_duplicate_or_unassociated_receipt_and_incomplete_boot(self):
        for corrupt in (
            BOOT.replace(QUERY, QUERY + VALUE + QUERY),
            BOOT.replace(VALUE, VALUE + VALUE),
            BOOT.replace("> stop\n", ""),
            BOOT.replace(QUERY, "> cmd data get entity @e[tag=other,limit=1] UUID\n"),
        ):
            with self.assertRaises(ValueError):
                verify(BOOT * 3 + corrupt)

    def test_only_four_complete_boots(self):
        with self.assertRaises(ValueError):
            verify(BOOT * 3)
        with self.assertRaises(ValueError):
            verify(BOOT * 5)


if __name__ == "__main__":
    unittest.main()
