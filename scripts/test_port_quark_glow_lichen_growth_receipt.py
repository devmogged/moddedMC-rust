"""Synthetic-only tests for the opt-in Quark lichen growth receipt."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-glow-lichen-growth-proof"
SCENARIO = ROOT / "tests/scenarios/quark-glow-lichen-growth-proof.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]


def synthetic_log():
    sha = "A" * 64
    count = "tester has the following entity data: 1"
    return "\n".join([
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        "[Server] LG_PAID_READY",
        "[Server] LG_PAID_BEGIN", count, "[Server] LG_PAID_END",
        "[Server] LG_BLOCKED_BEGIN", count, "[Server] LG_BLOCKED_END",
        "[Server] LG_UNSUPPORTED_READY",
        "[Server] LG_UNSUPPORTED_BEGIN", count, "[Server] LG_UNSUPPORTED_END",
        "[Server] LG_CREATIVE_READY",
        "[Server] LG_CREATIVE_BEGIN", count, count, "[Server] LG_CREATIVE_END",
        "[Server] LG_FINAL_PAID", "[Server] LG_FINAL_UNSUPPORTED",
    ])


class GlowLichenGrowthReceipt(unittest.TestCase):

    def test_registered_trapped_chest_is_not_a_runtime_trap(self):
        normal = "12:20:46  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        failures = (
            "runtime trapped",
            "ERROR diagnostic quotes " + normal,
            normal.replace("INFO", "info"),
            normal.replace("trapped_acacia", "TRAPPED_ACACIA"),
            "prefix " + normal,
            "trapped before " + normal,
            normal + " trapped after",
            normal.replace("INFO", "ERROR"),
            normal.replace("quark:", "other:"),
            normal.replace("_chest ", "_chestplate "),
            normal.replace("24 states", "23 states"),
            "native code panicked",
            "quark failed to register",
            "[bot] error",
        )
        checker = CHECKER["FORBIDDEN"]
        for path in (
            "tests/scenarios/quark-glow-lichen-growth-proof.txt",
        ):
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
            guards = [line[len("reject-log (?i)"):] for line in lines
                      if line.startswith("reject-log (?i)") and "panicked" in line]
            self.assertEqual(guards, [checker.pattern], path)
        self.assertIsNone(checker.search(normal))
        for failure in failures:
            with self.subTest(failure=failure):
                self.assertIsNotNone(checker.search(failure))

    def test_complete_ordered_paid_and_refusal_and_creative_counts(self):
        self.assertEqual(verify(synthetic_log()), {
            "packageSha256": "a" * 64, "observedPaidStack": 1, "observedCreativeStack": 1,
        })

    def test_refuses_wrong_typed_duplicate_or_missing_count_and_source(self):
        log = synthetic_log()
        count = "tester has the following entity data: 1"
        examples = [
            log.replace(count, count[:-1] + "0", 1),
            log.replace(count, count + "s", 1),
            log.replace(count, count + "\n" + count, 1),
            log.replace(count + "\n", "", 1),
            log.replace("[Server] LG_UNSUPPORTED_BEGIN\n" + count,
                        "[Server] LG_UNSUPPORTED_BEGIN\n" + count.replace("tester", "other")),
            log.replace("[Server] LG_CREATIVE_BEGIN\n" + count + "\n" + count,
                        "[Server] LG_CREATIVE_BEGIN\n" + count),
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_requires_boot_and_every_conditioned_control_marker(self):
        log = synthetic_log()
        examples = [
            log.replace("boot=1", "boot=2"),
            log.replace("[Server] LG_BLOCKED_BEGIN\n", ""),
            log.replace("[Server] LG_UNSUPPORTED_READY\n", ""),
            log.replace("[Server] LG_CREATIVE_READY\n", ""),
            log.replace("LG_FINAL_UNSUPPORTED", "LG_FINAL_PAID"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_retained_config_and_authored_single_neighbor_geometry(self):
        expected = (FIXTURE / "config.json").read_bytes()
        self.assertEqual(json.loads(expected), {"enabled": True})
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/glimmering-weald.json"
            config.parent.mkdir(parents=True)
            config.write_bytes(expected)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run)["observedPaidStack"], 1)
            config.write_bytes(expected.replace(b"true", b"false"))
            with self.assertRaisesRegex(ValueError, "configuration"):
                verify_run(run)

        lines = SCENARIO.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 1)
        self.assertEqual(lines.count("stop"), 1)
        self.assertEqual(lines.count("bot use 1027 105 1027 up main 0.5 0.375 0.5"), 2)
        self.assertEqual(lines.count("bot use 1032 105 1027 up main 0.5 0.375 0.5"), 1)
        self.assertEqual(lines.count("bot use 1027 105 1033 up main 0.5 0.375 0.5"), 1)
        self.assertEqual(lines.count("cmd setblock 1032 104 1026 minecraft:air"), 1)
        self.assertEqual(sum(line.startswith("cmd item replace entity tester hotbar.0")
                             for line in lines), 1)
        self.assertEqual(sum(line.startswith("cmd item replace entity tester hotbar.1")
                             for line in lines), 1)

        def marker(name):
            return next(line for line in lines if line.endswith(f"run say LG_{name}"))

        for name in ("PAID_BEGIN", "BLOCKED_BEGIN", "FINAL_PAID"):
            line = marker(name)
            self.assertIn("1027 105 1026 quark:glow_lichen_growth", line)
            self.assertIn("1027 104 1026 minecraft:stone", line)
            self.assertIn("1026 105 1026 minecraft:air", line)
            self.assertIn("1027 106 1027 minecraft:air", line)
            self.assertIn("1028 105 1027 minecraft:stone", line)
            self.assertIn('Slot:0b,id:"minecraft:bone_meal",count:1', line)
            self.assertIn("GlowGrowth:73", line)
        for name in ("UNSUPPORTED_READY", "UNSUPPORTED_BEGIN", "FINAL_UNSUPPORTED"):
            line = marker(name)
            self.assertIn("1032 105 1026 minecraft:air", line)
            self.assertIn("1032 104 1026 minecraft:air", line)
            self.assertIn("1032 104 1027 minecraft:stone", line)
        self.assertIn("1027 105 1032 minecraft:air", marker("CREATIVE_READY"))
        creative = marker("CREATIVE_BEGIN")
        self.assertIn("1027 105 1032 quark:glow_lichen_growth", creative)
        self.assertIn('Slot:1b,id:"minecraft:bone_meal",count:1', creative)
        self.assertIn("GlowGrowth:74", creative)
        self.assertIn("SelectedItemSlot:1", creative)


if __name__ == "__main__":
    unittest.main()
