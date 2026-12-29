import unittest

from port_tick_receipt import check_countdown, observations


class TickReceiptTest(unittest.TestCase):
    command = 'data get entity @e[tag=subject,limit=1] data."demo:timer".ticks'

    def receipt(self, values):
        other = self.command.replace("subject", "control")
        return "\n".join(
            f"> await-cmd 8 ^.*$ && {other}\n  ok: Entity has the following entity data: 999\n"
            f"> await-cmd 8 ^.*$ && {self.command}\n  ok: Entity has the following entity data: {value}"
            for value in values
        )

    def test_exact_observations_and_countdown(self):
        values = observations(self.receipt([597, 577, 570, 0]), self.command)
        self.assertEqual(check_countdown(values, 20), [597, 577, 570, 0])
        colored = self.receipt([597, 577, 570, 0]).replace("  ok:", "\x1b[32m  ok:\x1b[0m")
        self.assertEqual(observations(colored, self.command), values)
        frozen = observations(self.receipt([600, 600, 600, 600]), self.command)
        self.assertEqual(check_countdown(frozen, 20, unchanged=True), frozen)

    def test_missing_out_of_order_and_non_integer_results_are_not_reused(self):
        for receipt in (
            f"> await-cmd 8 ^.*$ && {self.command}\n> cmd tick sprint 20t\n  ok: Entity has the following entity data: 580",
            f"> await-cmd 8 ^.*$ && {self.command}\n  ok: Entity has the following entity data: 580f",
            f"> await-cmd 8 ^.*$ && {self.command}",
        ):
            with self.subTest(receipt=receipt), self.assertRaises(ValueError):
                observations(receipt, self.command)

    def test_tolerance_windows_do_not_prove_exact_delta_or_preservation(self):
        for values in ([600, 575, 570, 0], [595, 580, 580, 0],
                       [600, 580, 600, 0], [600, 580, 570, 1],
                       [600, 580, 0, 0], [600, 580, 0]):
            with self.subTest(values=values), self.assertRaises(ValueError):
                check_countdown(list(values), 20)
        with self.assertRaises(ValueError):
            check_countdown([600, 600, 599, 600], 20, unchanged=True)


if __name__ == "__main__":
    unittest.main()
