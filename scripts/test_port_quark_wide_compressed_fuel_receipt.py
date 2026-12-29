"""Synthetic controls for the opt-in Quark wide-fuel frozen receipt."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-wide-compressed-fuel"
SCENARIO = ROOT / "tests/scenarios/quark-wide-compressed-fuel.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]


def synthetic_log(normal_after=71901, fast_after=74911):
    sha = "A" * 64
    return "\n".join([
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        "[Server] WF_NORMAL_READY",
        "[Server] WF_NORMAL_PAID",
        "[Server] WF_FAST_READY",
        "[Server] WF_FAST_PAID",
        "[Server] WF_ZERO_READY",
        "[Server] WF_ZERO_REFUSED",
        "[Server] WF_FIRST_OUTPUT",
        "Completed overworld game time 401: 220 tick(s)",
        "[Server] WF_BEFORE_BEGIN",
        "1026, 200, 1027 has the following block data: 71901",
        "1029, 200, 1027 has the following block data: 74911",
        "[Server] WF_BEFORE_END",
        "Saved the game",
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=2",
        "12:01:10 INFO Started server; took 2s",
        "Completed overworld game time 402: 220 tick(s)",
        "[Server] WF_COLD_ITEMS",
        "[Server] WF_AFTER_BEGIN",
        f"1026, 200, 1027 has the following block data: {normal_after}",
        f"1029, 200, 1027 has the following block data: {fast_after}",
        "[Server] WF_AFTER_END",
        "[Server] WF_EMPTY_INPUT_SLOT",
        "[Server] WF_NEW_SMELT",
        "[Server] WF_COLLECTED",
    ])


class WideCompressedFuelReceipt(unittest.TestCase):
    def test_equal_wide_counters_in_two_ordered_boots(self):
        self.assertEqual(
            verify(synthetic_log()),
            {"1026, 200, 1027": 71901, "1029, 200, 1027": 74911},
        )

    def test_refuses_changed_short_narrow_and_ambiguous_readouts(self):
        log = synthetic_log()
        examples = [
            synthetic_log(normal_after=71900),
            synthetic_log(fast_after=75001),
            log.replace("71901", "65535"),
            log.replace("74911", "9375s"),
            log.replace(
                "1026, 200, 1027 has the following block data: 71901",
                "1026, 200, 1027 has the following block data: 71901\n"
                "1026, 200, 1027 has the following block data: 71901",
                1,
            ),
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_requires_package_boot_fences_and_paid_refusal_controls(self):
        log = synthetic_log()
        examples = [
            log.replace("boot=2", "boot=1"),
            log.replace(
                f"Saved the game\n[mods] SHA256 {'A' * 64}",
                f"Saved the game\n[mods] SHA256 {'B' * 64}",
            ),
            log.replace("Completed overworld game time 402: 220 tick(s)\n", ""),
            log.replace("[Server] WF_ZERO_REFUSED\n", ""),
            log.replace("[Server] WF_NEW_SMELT", "[Server] WF_COLLECTED"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_retained_config_must_be_the_exact_authored_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/compressed-blocks.json"
            config.parent.mkdir(parents=True)
            expected = (FIXTURE / "config.json").read_bytes()
            config.write_bytes(expected)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run)["1026, 200, 1027"], 71901)
            config.write_bytes(expected + b"\n")
            with self.assertRaisesRegex(ValueError, "configuration bytes"):
                verify_run(run)

    def test_authored_scenario_uses_real_menu_and_cold_fence_controls(self):
        self.assertEqual(
            json.loads((FIXTURE / "config.json").read_text(encoding="utf-8")),
            {
                "burnsForever": False,
                "charcoalBlockFuelTime": 72000,
                "blazeLanternFuelTime": 150000,
                "stickBlockFuelTime": 0,
            },
        )
        lines = SCENARIO.read_text(encoding="utf-8").splitlines()
        self.assertIn(
            "config-file ../fixtures/quark-wide-compressed-fuel/config.json "
            "quark/compressed-blocks.json",
            lines,
        )
        self.assertEqual([line for line in lines if line.startswith("start")],
                         ["start", "start frozen"])
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("cmd data get block 1026 200 1027 lit_time_remaining"), 2)
        self.assertEqual(lines.count("cmd data get block 1029 200 1027 lit_time_remaining"), 2)
        for slot in (31, 33, 35):
            self.assertIn(f"bot inventory-click {slot} shift-left", lines)
        for nonce in ("401", "402"):
            self.assertTrue(any(line.endswith(f"&& tick query completed {nonce}") for line in lines))
        self.assertNotIn("cmd data merge block", "\n".join(lines))
        self.assertNotIn("cmd item replace block", "\n".join(lines))


if __name__ == "__main__":
    unittest.main()
