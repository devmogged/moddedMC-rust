"""Run only synthetic portal receipt controls in ordinary Scripts discovery."""

import subprocess
import sys
import unittest
from pathlib import Path


class PortalPlatformSearchTest(unittest.TestCase):
    def test_offline_receipt_controls(self):
        fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/portal-platform-search"
        result = subprocess.run(
            [sys.executable, "-E", "-B", str(fixture / "test_receipt.py")],
            cwd=fixture,
            capture_output=True,
            text=True,
            timeout=30,
            check=False,
        )
        report = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, report)
        self.assertRegex(report, r"(?m)^Ran [1-9][0-9]* tests? in ")


if __name__ == "__main__":
    unittest.main()
