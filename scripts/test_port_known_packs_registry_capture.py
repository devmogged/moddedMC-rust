"""Run the adopted-registry receipt's synthetic controls in ordinary Scripts CI."""

from pathlib import Path
import subprocess
import sys
import unittest


class KnownPacksRegistryReceiptTest(unittest.TestCase):
    def test_offline_receipt_controls(self):
        fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/known-packs-registry-capture"
        result = subprocess.run(
            [sys.executable, "-E", "-B", str(fixture / "test_verify.py")],
            cwd=fixture,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        report = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, report)
        self.assertRegex(report, r"(?m)^Ran 5 tests in ")
        self.assertRegex(report, r"(?m)^OK$")


if __name__ == "__main__":
    unittest.main()
