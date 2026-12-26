"""Synthetic parser negatives; not actual gameplay."""
import unittest
from qualify_ticking_mixed_receipt import COOK, FUEL, check


def row(command, value):
    return f"> await-cmd 10 exact regex && {command}\n  ok: The block has the following block data: {value}s\n"


def receipt(before=20, after=21, lit=1578, remaining=1577):
    return row(COOK, before) + row(FUEL, lit) + "> cmd tm_live_ore\n  ok: queued\n" + row(COOK, after) + row(FUEL, remaining)


class TimerReceiptTest(unittest.TestCase):
    def test_exact_native_tick_delta(self):
        self.assertEqual(check(receipt()), ([20, 21], [1578, 1577]))

    def test_rejects_reset_wrong_delta_wrong_command_duplicate_or_missing_ack(self):
        bad = [
            receipt(after=0), receipt(after=22), receipt(remaining=1578),
            receipt().replace(COOK, COOK + "_other", 1),
            receipt() + row(COOK, 22),
            receipt().replace("  ok: The block has the following block data: 20s\n", ""),
            receipt().replace("20s", "20"),
        ]
        for text in bad:
            with self.subTest(text=text[:60]), self.assertRaises(ValueError):
                check(text)


if __name__ == "__main__":
    unittest.main()
