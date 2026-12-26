"""Exercise the future recipe-revision reader in ordinary Scripts CI, without a server."""

import subprocess
import sys
import unittest
from pathlib import Path


class RecipeBookRevisionTest(unittest.TestCase):
    def test_offline_receipt_controls(self):
        fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/recipe-book-revision"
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
        self.assertRegex(report, r"(?m)^Ran [1-9][0-9]* tests? in ")


if __name__ == "__main__":
    unittest.main()
