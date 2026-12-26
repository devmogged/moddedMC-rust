"""The two-owner gameplay receipt must observe real damage, not just a sent packet."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from recruits_owner_hit_health import QUERY, read_pairs


def reading(value: str) -> str:
    return f"{QUERY}\n> await 10 health\n  ok: Villager has the following entity data: {value}f\n"


HIT = "  ok: [bot] did: attack villager 1034.5 101 1025.5\n"


class OwnerHitReceiptTest(unittest.TestCase):
    def test_multiple_real_decreases(self):
        trial = reading("24.5") + HIT + reading("23.5")
        self.assertEqual(read_pairs(trial * 4, 4), [(24.5, 23.5)] * 4)

    def test_two_strike_clear_command_line_receipt(self):
        script = Path(__file__).with_name("recruits_owner_hit_health.py")
        with tempfile.TemporaryDirectory() as root:
            log = Path(root) / "scenario.log"
            first = reading("24.5") + HIT + reading("23.5")
            for after, success in (("19.5", True), ("20.5", False)):
                with self.subTest(after=after):
                    log.write_text(first + reading("20.5") + HIT + reading(after), encoding="utf-8")
                    result = subprocess.run(
                        [sys.executable, str(script), str(log), "2"],
                        capture_output=True, text=True, check=False)
                    self.assertEqual(result.returncode == 0, success)
                    if success:
                        self.assertIn("Confirmed owner hit 2: victim health 20.5 -> 19.5", result.stdout)
                    else:
                        self.assertIn("did not demonstrably lower health", result.stderr)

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
