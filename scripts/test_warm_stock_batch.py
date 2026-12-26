import json
import tempfile
import unittest
from pathlib import Path

import importer_cohort as cohort


class WarmStockBatchOriginTests(unittest.TestCase):
    def test_warm_origin_receipt_verifies_exact_pid_and_rejects_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            trial = Path(tmp) / "trial"
            run1 = trial / "run-1"
            run2 = trial / "run-2"
            (run1).mkdir(parents=True)
            (run2 / "client").mkdir(parents=True)
            origin_log = run1 / "launcher.log"
            origin_log.write_text(
                "[stock-audio] backend=pulse sink=mmc_stock stream=7 game-pid=4242 mixer=unmuted-uncorked capture=none\n",
                encoding="utf-8",
            )
            (run2 / "client/warm-origin.json").write_text(
                json.dumps({"schema": 1, "origin_launcher_log": str(origin_log), "game_pid": 4242}),
                encoding="utf-8",
            )
            report = {"artifacts": ["client/warm-origin.json"]}
            origin, log_path, pid = cohort.stock_warm_origin_receipt(report, run2, trial)
            self.assertEqual(origin, run1.resolve())
            self.assertEqual(log_path, origin_log.resolve())
            self.assertEqual(pid, 4242)
            cohort.stock_headless_audio_receipt(origin, "pulse", expected_pid=pid)
            with self.assertRaisesRegex(ValueError, "software audio stream"):
                cohort.stock_headless_audio_receipt(origin, "pulse", expected_pid=9999)

    def test_warm_origin_rejects_log_outside_trial(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            trial = root / "trial"
            run2 = trial / "run-2"
            outside = root / "other"
            (run2 / "client").mkdir(parents=True)
            outside.mkdir()
            foreign_log = outside / "launcher.log"
            foreign_log.write_text("hi\n", encoding="utf-8")
            (run2 / "client/warm-origin.json").write_text(
                json.dumps({"schema": 1, "origin_launcher_log": str(foreign_log), "game_pid": 1234}),
                encoding="utf-8",
            )
            with self.assertRaisesRegex(ValueError, "outside this fresh run"):
                cohort.stock_warm_origin_receipt({"artifacts": ["client/warm-origin.json"]}, run2, trial)


if __name__ == "__main__":
    unittest.main()
