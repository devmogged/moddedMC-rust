"""Synthetic receipt and static scene checks for Quark Resilience; never run a game."""
from pathlib import Path
import json
import re
import runpy
import tempfile
import unittest

import fast_scenario

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-resilience-no-brewing"
SCENE = ROOT / "tests/scenarios/quark-resilience-no-brewing.txt"
CHECK = runpy.run_path(str(FIXTURE / "verify.py"))
verify, verify_run = CHECK["verify"], CHECK["verify_run"]
STOP_FAILURES = CHECK["STOP_FAILURES"]


def synthetic_log():
    sha = "A" * 64
    attr = "The value of attribute Knockback Resistance for entity tester is "
    effect = 'tester has the following entity data: "quark:resilience"'
    shell = "Unknown item 'quark:crab_shell'"
    context = "... tester quark:crab_shell<--[HERE]"
    return "\n".join([
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        "[Server] QCR_BASE_BEGIN", attr + "0", "[Server] QCR_BASE_END",
        "[Server] QCR_SHELL_BEGIN", shell, context, "[Server] QCR_SHELL_END",
        "[Server] QCR_ACTIVE_BEGIN", effect, "tester has the following entity data: 11980",
        attr + "0.5", "[Server] QCR_ACTIVE_END",
        "Saved the game", "[scenario] normal-stop exit-code=0",
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=2",
        "12:02:00 INFO Started server; took 2s",
        "[Server] QCR_COLD_BEGIN", effect, "tester has the following entity data: 11800",
        attr + "0.5", "[Server] QCR_COLD_END",
        "[Server] QCR_COLD_SHELL_BEGIN", shell, context, "[Server] QCR_COLD_SHELL_END",
        "[Server] QCR_CLEAR_BEGIN", attr + "0", "[Server] QCR_CLEAR_END",
        "Saved the game", "[scenario] normal-stop exit-code=0",
    ])


class ResilienceNoBrewingReceipt(unittest.TestCase):
    def test_exact_identity_typed_duration_attribute_sequence_and_refusals(self):
        self.assertEqual(verify(synthetic_log()), {
            "packageSha256": "a" * 64, "effect": "quark:resilience",
            "activeDuration": 11980, "coldDuration": 11800,
            "attributeSequence": [0, 0.5, 0.5, 0], "shellRefusals": 2,
        })

    def test_wrong_or_missing_identity_duration_attribute_and_shell_fail(self):
        log = synthetic_log()
        identity = 'tester has the following entity data: "quark:resilience"'
        attr = "The value of attribute Knockback Resistance for entity tester is 0.5"
        for bad in (
            log.replace(identity, identity.replace("quark:resilience", "minecraft:resistance"), 1),
            log.replace(identity + "\n", "", 1),
            log.replace(identity, identity + "\n" + identity, 1),
            log.replace("11980", "11980s", 1),
            log.replace("11980", "12001", 1),
            log.replace("11800", "0", 1),
            log.replace("11800", "11981", 1),
            log.replace(attr, attr[:-1] + "0", 1),
            log.replace(attr, attr.replace("Knockback Resistance", "Movement Speed"), 1),
            log.replace("[Server] QCR_CLEAR_BEGIN\n", "[Server] QCR_COLD_BEGIN\n", 1),
            log.replace("Unknown item 'quark:crab_shell'\n", "", 1),
            log.replace("Unknown item 'quark:crab_shell'", "Unknown item 'quark:crab_leg'", 1),
            log.replace("Unknown item 'quark:crab_shell'", "Unknown item 'quark:crab_shell_extra'", 1),
            log.replace("Saved the game\n", "", 1),
            log.replace("boot=2", "boot=1", 1),
            log.replace("exit-code=0", "exit-code=1", 1),
            log.replace(f"Saved the game\n[scenario] normal-stop exit-code=0\n[mods] SHA256 {'A' * 64}",
                        f"Saved the game\n[scenario] normal-stop exit-code=0\n[mods] SHA256 {'B' * 64}"),
        ):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad)

    def test_only_exact_chest_registration_escapes_both_failure_guards(self):
        prefix = "12:34:56  INFO moddedmc: registered content block quark:"
        chest = prefix + "trapped_acacia_chest (24 states)"
        scene_guard = [line.removeprefix("reject-log ") for line in SCENE.read_text().splitlines()
                       if line.startswith("reject-log ") and "trapped" in line]
        self.assertEqual(len(scene_guard), 1)
        check_scene = re.compile(scene_guard[0])
        self.assertIsNone(check_scene.search(chest))
        self.assertEqual(verify(synthetic_log() + "\n" + chest)["shellRefusals"], 2)
        for bad in (
            "engine trapped", "ENGINE TRAPPED", "ERROR quoted: " + chest,
            "12:00:00 ERROR " + chest, " " + chest, chest + " ", chest + " trapped",
            chest.replace("INFO", "info"), chest.replace("INFO", "ERROR"),
            chest.replace("acacia", "Acacia"), chest.replace("quark:", "other:"),
            chest.replace("24 states", "2 states"), chest.replace("_chest ", "_chestplate "),
            chest + " [bot] error", chest.replace("acacia", "panicked"),
            "related mod failed to register", "carrier slots exhausted",
        ):
            with self.subTest(line=bad):
                self.assertIsNotNone(check_scene.search(bad))
                with self.assertRaisesRegex(ValueError, "server, bot or stop failure"):
                    verify(synthetic_log() + "\n" + bad)

    def test_all_native_stop_failures_rejected_in_either_epoch(self):
        normal = "[scenario] normal-stop exit-code=0"
        for bad in (*STOP_FAILURES, "thread panicked at worker", "[bot] error: quit failed"):
            for epoch in (0, 1):
                lines = synthetic_log().splitlines()
                stop = [i for i, line in enumerate(lines) if line == normal][epoch]
                lines.insert(stop, bad)
                with self.subTest(bad=bad, epoch=epoch), self.assertRaises(ValueError):
                    verify("\n".join(lines))

    def test_exact_retained_configuration_bytes(self):
        expected = (FIXTURE / "config.json").read_bytes()
        self.assertEqual(json.loads(expected), {"enabled": True, "enableBrewing": False})
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            config = run / "config/quark/crabs.json"
            config.parent.mkdir(parents=True)
            config.write_bytes(expected)
            (run / "scenario.log").write_text(synthetic_log(), encoding="utf-8")
            self.assertEqual(verify_run(run)["shellRefusals"], 2)
            config.write_bytes(b'{"enabled":true,"enableBrewing":true}')
            with self.assertRaisesRegex(ValueError, "Crabs config"):
                verify_run(run)

    def test_actual_static_parser_and_scene_conditioned_controls(self):
        lines, _ = fast_scenario.read_strict_scenario(SCENE)
        self.assertEqual(lines.count("start"), 2)
        self.assertEqual(lines.count("stop"), 2)
        self.assertEqual(lines.count("botstart tester"), 2)
        self.assertEqual(lines.count("cmd effect give tester quark:resilience 600 0 true"), 1)
        self.assertEqual(lines.count("cmd effect clear tester quark:resilience"), 1)
        self.assertEqual(lines.count("cmd give tester quark:crab_shell"), 2)
        self.assertEqual(lines.count("await 10 ^Unknown item 'quark:crab_shell'$"), 2)
        self.assertEqual(lines.count("cmd attribute tester minecraft:knockback_resistance get"), 4)
        self.assertFalse(any("inventory-click" in line or "cmd item replace" in line
                             or "cmd data merge" in line or "bot use-item" in line for line in lines))
        self.assertEqual(fast_scenario._trailing_reject_start(lines), len(lines) - 2)
        target = 'active_effects[{id:"quark:resilience"}]'
        self.assertEqual(lines.count(f"cmd data get entity tester {target}.id"), 2)
        self.assertEqual(lines.count(f"cmd data get entity tester {target}.duration"), 2)
        for name in ("BASE", "CLEAR"):
            begin = next(line for line in lines if line.endswith(f"run say QCR_{name}_BEGIN"))
            self.assertIn(f"unless data entity tester {target}", begin)
        for name in ("ACTIVE", "COLD"):
            begin = next(line for line in lines if line.endswith(f"run say QCR_{name}_BEGIN"))
            self.assertIn(f"if data entity tester {target}", begin)
            self.assertIn(f"unless data entity tester {target}.amplifier", begin)
        self.assertEqual(lines.count('await 15 ^tester has the following entity data: "quark:resilience"$'), 2)
        self.assertEqual(lines.count("await 15 ^tester has the following entity data: [1-9][0-9]*$"), 2)
        self.assertEqual(lines.count(r"await 15 ^The value of attribute Knockback Resistance for entity tester is 0\.5$"), 2)
        self.assertEqual(lines.count("await 15 ^The value of attribute Knockback Resistance for entity tester is 0$"), 2)
        cold_start = [i for i, line in enumerate(lines) if line == "start"][1]
        self.assertFalse(any(line.startswith("cmd effect give ") for line in lines[cold_start:]))
        self.assertIn("cmd save-all flush", lines[:cold_start])
        self.assertIn("cmd save-all flush", lines[cold_start:])


if __name__ == "__main__":
    unittest.main()
