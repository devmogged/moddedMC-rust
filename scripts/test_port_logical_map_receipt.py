"""Pure version-specific neutral map receipt controls; no world/client run."""
import contextlib
import importlib.util
import io
from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[1]
CHECKER = ROOT / "tests/fixtures/host-logical-map-colors/check_map.py"
LEGACY = ROOT / "tests/scenarios/host-logical-map-colors.txt"
CURRENT = ROOT / "tests/scenarios/host-logical-map-colors-26.4.1.txt"

spec = importlib.util.spec_from_file_location("logical_map_receipt", CHECKER)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)


class LogicalMapReceiptProfiles(unittest.TestCase):
    def test_actual_checker_runs_both_exact_profiles_and_refuses_mixture(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            checker.self_test()
        self.assertIn("Neutral map receipt synthetic checks passed", output.getvalue())
        self.assertEqual(checker.profile("26.3"), (5023, 52))
        self.assertEqual(checker.profile("26.4.1"), (5141, 53))

    def test_current_scene_preserves_every_non_version_line(self):
        old = LEGACY.read_bytes()
        new = CURRENT.read_bytes()
        old_header = b"# MODDEDMC_BOT_BENCH=1 allows actual packet-52 traffic observations."
        new_header = b"# Minecraft 26.4.1 only; MODDEDMC_BOT_BENCH=1 allows actual packet-53 traffic observations."
        self.assertEqual(old.count(old_header), 1)
        self.assertEqual(old.count(b'"52":'), 2)
        self.assertEqual(new.count(new_header), 1)
        self.assertEqual(new.count(b'"53":'), 2)
        self.assertEqual(new, old.replace(old_header, new_header).replace(b'"52":', b'"53":'))
        self.assertEqual(new.replace(new_header, old_header).replace(b'"53":', b'"52":'), old)


if __name__ == "__main__":
    unittest.main()
