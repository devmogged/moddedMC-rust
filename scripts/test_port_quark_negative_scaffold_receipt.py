"""Synthetic-only checks for the opt-in negative scaffold route receipt."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-negative-scaffold-route"
SCENARIO = ROOT / "tests/scenarios/quark-negative-scaffold-route.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]


def synthetic_log():
    sha = "A" * 64
    return "\n".join([
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        "[Server] SC_ROUTE_READY",
        "[Server] SC_ROUTE_PAID",
        "Saved the game",
        "[scenario] normal-stop exit-code=0",
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=2",
        "12:02:00 INFO Started server; took 2s",
        "[Server] SC_COLD_MATCH",
        "[Server] SC_BORDER_READY",
        "[Server] SC_BORDER_REFUSED",
        "[Server] SC_FINAL",
        "[scenario] normal-stop exit-code=0",
    ])


class NegativeScaffoldReceipt(unittest.TestCase):
    def test_ordered_condition_markers_and_same_cold_package(self):
        self.assertEqual(verify(synthetic_log()), "a" * 64)

    def test_requires_save_two_boots_ordered_controls_and_no_failures(self):
        log = synthetic_log()
        examples = [
            log.replace("boot=2", "boot=1"),
            log.replace("Saved the game\n", ""),
            log.replace(f"[scenario] normal-stop exit-code=0\n[mods] SHA256 {'A' * 64}",
                        f"[scenario] normal-stop exit-code=0\n[mods] SHA256 {'B' * 64}"),
            log.replace("SC_BORDER_READY", "SC_COLD_MATCH"),
            log.replace("[Server] SC_BORDER_REFUSED\n", ""),
            log.replace("[Server] SC_ROUTE_PAID\nSaved the game",
                        "Saved the game"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_two_stops_bracket_their_own_paid_and_cold_evidence(self):
        log = synthetic_log()
        stop = "[scenario] normal-stop exit-code=0"
        before, after = log.split(stop, 1)
        early = before.replace("Saved the game", stop + "\nSaved the game") + after
        late = before + after.replace("[scenario] packaged-assets-only=1 boot=2",
                                      "[scenario] packaged-assets-only=1 boot=2\n" + stop)
        for bad in (before + after, log.rsplit(stop, 1)[0], log + "\n" + stop,
                    log.replace(stop, "[scenario] normal-stop exit-code=1", 1),
                    log.replace(stop, "[scenario] normal-stop exit-code=0x", 1),
                    early, late, log.replace("[Server] SC_FINAL\n" + stop, stop + "\n[Server] SC_FINAL")):
            with self.subTest(log=bad), self.assertRaises(ValueError):
                verify(bad)
        self.assertTrue({"Failed to flush", "Failed flushing entity data:",
                         "Failed to join map save task during shutdown:",
                         "Failed writing Chunk to disk "}.issubset(CHECKER["NATIVE_STOP_FAILURES"]))
        for marker in CHECKER["NATIVE_STOP_FAILURES"]:
            for bad in (before + marker + "\n" + stop + after, log + "\n" + marker):
                with self.subTest(marker=marker, log=bad), self.assertRaisesRegex(ValueError, "storage"):
                    verify(bad)

    def test_retained_signed_config_not_zero_or_default(self):
        expected = (FIXTURE / "config.json").read_bytes()
        self.assertEqual(json.loads(expected), {"maxBounces": -7})
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/replace-scaffolding.json"
            config.parent.mkdir(parents=True)
            config.write_bytes(expected)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run), "a" * 64)
            config.write_bytes(expected.replace(b"-7", b"0"))
            with self.assertRaisesRegex(ValueError, "configuration"):
                verify_run(run)

    def test_authored_paid_straight_route_cold_and_border_scope(self):
        lines = SCENARIO.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("cmd fill 1036 200 1027 1036 200 1031 minecraft:scaffolding"), 1)
        self.assertEqual(lines.count("cmd fill 1037 200 1031 1039 200 1031 minecraft:scaffolding"), 1)
        self.assertEqual(lines.count("bot use 1036 200 1027 north main 0.14 0.93 0"), 1)
        self.assertEqual(lines.count("bot use 1049 200 1027 north main 0.14 0.93 0"), 1)
        def marker(name):
            return next(line for line in lines if line.endswith(f"run say SC_{name}"))

        for name in ("ROUTE_PAID", "COLD_MATCH", "FINAL"):
            line = marker(name)
            self.assertIn("1036 200 1031 minecraft:oak_planks", line)
            for pos in ("1036 200 1027", "1036 200 1028", "1036 200 1029", "1036 200 1030",
                        "1037 200 1031", "1038 200 1031", "1039 200 1031"):
                self.assertIn(f"{pos} minecraft:scaffolding", line)
            self.assertIn('Slot:0b,id:"minecraft:oak_planks",count:1', line)
            self.assertIn("ScaffoldPay:4", line)
            self.assertIn('id:"minecraft:scaffolding",count:1', line)
        self.assertIn('Slot:0b,id:"minecraft:oak_planks",count:2', marker("ROUTE_READY"))
        refused = marker("BORDER_REFUSED")
        self.assertIn("1049 200 1031 minecraft:scaffolding", refused)
        self.assertIn('id:"minecraft:scaffolding",count:1', refused)
        self.assertNotIn("minecraft:bricks", refused)
        self.assertNotIn("1049 200 1027", refused)
        self.assertEqual(sum(line.startswith("cmd item replace entity scaffold_builder hotbar.0")
                             for line in lines), 1)
        for item in ("oak_planks", "scaffolding"):
            self.assertEqual(sum(line.endswith(f"clear scaffold_builder minecraft:{item} 0")
                                 for line in lines), 4)


if __name__ == "__main__":
    unittest.main()
