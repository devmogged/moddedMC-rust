"""Synthetic-only tests of the deterministic bare-tome receipt checker."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-bare-tome-loot"
SCENARIO = ROOT / "tests/scenarios/quark-bare-tome-loot.txt"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_run = CHECKER["verify_run"]
PACK_FILES = CHECKER["PACK_FILES"]


def synthetic_log():
    sha = "A" * 64
    target = [
        "128, 151, 132 has the following block data: 3",
        "128, 151, 132 has the following block data: 1",
        "128, 151, 132 has the following block data: 1",
    ]
    control = ["134, 151, 132 has the following block data: 1"]
    return "\n".join([
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        "[Server] QT_PENDING",
        "[Server] QT_TARGET_BEGIN", *target, "[Server] QT_TARGET_END",
        "[Server] QT_CONTROL_BEGIN", *control, "[Server] QT_CONTROL_END",
        "Saved the game",
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=2",
        "12:02:00 INFO Started server; took 2s",
        "[Server] QT_COLD_BEGIN", *target, *control, "[Server] QT_COLD_END",
    ])


class BareTomeReceipt(unittest.TestCase):
    def test_ordered_target_control_and_cold_raw_receipts(self):
        self.assertEqual(verify(synthetic_log()), {
            "packageSha256": "a" * 64, "fortuneLevel": 3,
            "targetTomeCount": 1, "targetStickCount": 1, "controlStickCount": 1,
        })

    def test_real_registration_line_is_not_a_runtime_trap(self):
        log = synthetic_log()
        line = "18:33:48  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        self.assertEqual(verify(log + "\n" + line), verify(log))
        reject = next(s for s in SCENARIO.read_text(encoding="utf-8").splitlines()
                      if s.startswith("reject-log "))
        self.assertEqual(reject.removeprefix("reject-log (?i)"), CHECKER["FORBIDDEN"].pattern)
        for bad in (
            "Wasm execution trapped",
            line + ": plugin trapped",
            "trapped while registering; " + line,
            line.replace(" INFO", " ERROR"),
            line.replace("quark:", "other:"),
            line.replace("_chest", "_chestplate"),
            line.replace("24 states", "bad"),
            line + " panicked",
            "failed to register " + line,
            "[bot] error: " + line,
        ):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "server or bot failure"):
                verify(log + "\n" + bad)

    def test_refuses_wrong_type_duplicate_missing_target_and_control_readouts(self):
        log = synthetic_log()
        target = "128, 151, 132 has the following block data: 3"
        control = "134, 151, 132 has the following block data: 1"
        examples = [
            log.replace(target, target[:-1] + "2"),
            log.replace(target, target + "s", 1),
            log.replace(target, target + "\n" + target, 1),
            log.replace(target + "\n", "", 1),
            log.replace(control, control[:-1] + "2"),
            log.replace(control, control.replace("134", "128"), 1),
            log.replace("[Server] QT_COLD_BEGIN\n" + target,
                        "[Server] QT_COLD_BEGIN\n" + target[:-1] + "1"),
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_requires_actual_ordered_control_markers_save_and_same_package(self):
        log = synthetic_log()
        for bad in (
            log.replace("boot=2", "boot=1"),
            log.replace("Saved the game\n", ""),
            log.replace(f"Saved the game\n[mods] SHA256 {'A' * 64}",
                        f"Saved the game\n[mods] SHA256 {'B' * 64}"),
            log.replace("[Server] QT_PENDING\n", ""),
            log.replace("[Server] QT_CONTROL_BEGIN\n", ""),
            log.replace("QT_COLD_BEGIN", "QT_CONTROL_BEGIN"),
            log + "\n[bot] error: fixture did not finish",
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_exact_retained_config_and_both_authored_data_tables(self):
        expected = (FIXTURE / "config.json").read_bytes()
        self.assertEqual(json.loads(expected), CHECKER["CONFIG"])
        for rel in PACK_FILES[1:]:
            self.assertEqual(json.loads((FIXTURE / "datapack" / rel).read_bytes()), CHECKER["TABLE"])
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/ancient-tomes.json"
            config.parent.mkdir(parents=True)
            config.write_bytes(expected)
            staged = run / "world/datapacks/quark-bare-tome-proof"
            for rel in PACK_FILES:
                target = staged / rel
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes((FIXTURE / "datapack" / rel).read_bytes())
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run)["fortuneLevel"], 3)
            config.write_bytes(expected.replace(b"fortune", b"looting"))
            with self.assertRaisesRegex(ValueError, "configuration"):
                verify_run(run)
            config.write_bytes(expected)
            changed = staged / PACK_FILES[1]
            changed.write_bytes(changed.read_bytes() + b"\n")
            with self.assertRaisesRegex(ValueError, "datapack bytes"):
                verify_run(run)

    def test_authored_scene_does_not_assume_slot_or_replace_loot_post_open(self):
        lines = SCENARIO.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("bot use 128 151 132 north"), 1)
        self.assertEqual(lines.count("bot use 134 151 132 north"), 1)
        self.assertEqual(sum(line.startswith("cmd setblock ") for line in lines), 2)
        self.assertFalse(any("inventory-click" in line or "cmd item replace" in line
                             or "cmd data merge block" in line for line in lines))
        self.assertEqual(sum(line.startswith("cmd data get block 128 151 132 ")
                             and '"minecraft:fortune"' in line for line in lines), 2)
        self.assertFalse(any(line.startswith("cmd data get block") and "Slot:" in line
                             for line in lines))

        def marker(name):
            return next(line for line in lines if line.endswith(f"run say QT_{name}"))

        target = marker("TARGET_BEGIN")
        cold = marker("COLD_BEGIN")
        control = marker("CONTROL_BEGIN")
        for line in (target, cold):
            self.assertIn("unless data block 128 151 132 LootTable", line)
            self.assertIn("if data block 128 151 132 Items[1]", line)
            self.assertIn("unless data block 128 151 132 Items[2]", line)
            self.assertIn('"minecraft:fortune":3', line)
        for line in (control, cold):
            self.assertIn("unless data block 134 151 132 LootTable", line)
            self.assertIn("unless data block 134 151 132 Items[1]", line)
            self.assertIn('unless data block 134 151 132 Items[{id:"quark:ancient_tome"}]', line)


if __name__ == "__main__":
    unittest.main()
