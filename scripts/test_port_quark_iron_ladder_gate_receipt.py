"""Synthetic-only checks for the isolated Iron Ladder gate receipt."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-iron-ladder-recipe-gates"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_all = CHECKER["verify_all"]
SCENES = {
    "DEFAULT": ROOT / "tests/scenarios/quark-iron-ladder-recipe-default.txt",
    "LADDER_OFF": ROOT / "tests/scenarios/quark-iron-ladder-recipe-ladder-off.txt",
    "MODULE_OFF": ROOT / "tests/scenarios/quark-iron-ladder-recipe-module-off.txt",
}


def synthetic_log(mode, sha="A" * 64):
    prefix = "[Server] IL_"
    unlocked = "Unlocked 1 recipe(s) for tester"
    admit = [unlocked] if mode == "DEFAULT" else [
        "Unknown recipe 'quark:building/crafting/iron_ladder'",
        "Unknown advancement 'quark:recipes/building_blocks/building/crafting/iron_ladder'",
    ]
    admit.append(unlocked)  # wood is independent of Industrial Palette
    if mode != "MODULE_OFF":
        admit.append(unlocked)  # existing plate display control

    def counts(values):
        return [f"Found {n} matching item(s)" if n else "No items were found" for n in values]

    def boot(number):
        return [
            f"[mods] SHA256 {sha} quark.mmc",
            f"[scenario] packaged-assets-only=1 boot={number}",
            "moddedmc: registered content block quark:spruce_ladder (8 states)",
            "moddedmc: registered content block quark:iron_ladder (8 states)",
            f"12:0{number}:00 INFO Started server; took 2s",
        ]

    iron = [0, 0, 3] if mode == "DEFAULT" else [6, 1, 0]
    lines = [
        *boot(1), prefix + mode + "_READY", *admit, prefix + "ADMITTED",
        prefix + "WOOD_BEGIN", *counts([0, 0, 4]), prefix + "WOOD_END",
        prefix + "IRON_BEGIN", *counts(iron), prefix + "IRON_END",
        "Saved the game",
        *boot(2), prefix + "COLD_BEGIN", *admit, *counts(iron),
        prefix + "COLD_END",
    ]
    return "\n".join(lines)


class IronLadderGateReceipt(unittest.TestCase):

    def test_registered_trapped_chest_is_not_a_runtime_trap(self):
        normal = "12:20:46  INFO moddedmc: registered content block quark:trapped_acacia_chest (24 states)"
        failures = (
            "runtime trapped",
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
            "tests/scenarios/quark-iron-ladder-recipe-default.txt",
            "tests/scenarios/quark-iron-ladder-recipe-ladder-off.txt",
            "tests/scenarios/quark-iron-ladder-recipe-module-off.txt",
        ):
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
            guards = [line[len("reject-log (?i)"):] for line in lines
                      if line.startswith("reject-log (?i)") and "panicked" in line]
            self.assertEqual(guards, [checker.pattern], path)
        self.assertIsNone(checker.search(normal))
        for failure in failures:
            with self.subTest(failure=failure):
                self.assertIsNotNone(checker.search(failure))

    def test_all_independent_cases(self):
        for mode in SCENES:
            self.assertEqual(verify(synthetic_log(mode), mode), "a" * 64)

    def test_refuses_wrong_recipe_advancement_registration_and_counts(self):
        log = synthetic_log("LADDER_OFF")
        examples = [
            log.replace("Unknown recipe 'quark:building/crafting/iron_ladder'",
                        "Unknown recipe 'quark:building/crafting/iron_plate'", 1),
            log.replace("Unknown advancement 'quark:recipes/building_blocks/building/crafting/iron_ladder'\n", "", 1),
            log.replace("Unlocked 1 recipe(s) for tester", "Unlocked 2 recipe(s) for tester", 1),
            log.replace("registered content block quark:iron_ladder (8 states)", "iron ladder omitted", 1),
            log.replace("registered content block quark:spruce_ladder (8 states)", "wood ladder omitted", 1),
            log.replace("Found 4 matching item(s)", "Found 3 matching item(s)", 1),
            log.replace("Found 6 matching item(s)", "Found 5 matching item(s)", 1),
            log.replace("No items were found", "Found 1 matching item(s)", 1),
            log.replace("IL_WOOD_END", "IL_IRON_END"),
            log.replace("Saved the game\n", ""),
            log.replace("boot=2", "boot=1"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad, "LADDER_OFF")
        active = synthetic_log("DEFAULT")
        with self.assertRaises(ValueError):
            verify(active.replace("Found 3 matching item(s)", "Found 2 matching item(s)", 1), "DEFAULT")
        module_off = synthetic_log("MODULE_OFF")
        with self.assertRaises(ValueError):
            verify(module_off.replace("Unlocked 1 recipe(s) for tester",
                                      "Unlocked 1 recipe(s) for tester\nUnlocked 1 recipe(s) for tester", 1),
                   "MODULE_OFF")

    def test_exact_retained_configs_and_three_distinct_matched_runs(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            runs = {}
            for mode, (name, config) in CHECKER["CASES"].items():
                run = root / mode
                runs[mode] = run
                dest = run / "config/quark/industrial-palette.json"
                dest.parent.mkdir(parents=True)
                expected = (FIXTURE / name).read_bytes()
                self.assertEqual(json.loads(expected), config)
                dest.write_bytes(expected)
                (run / "scenario.log").write_text(synthetic_log(mode), encoding="utf-8")
            self.assertEqual(verify_all(runs["DEFAULT"], runs["LADDER_OFF"], runs["MODULE_OFF"]), "a" * 64)
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all(runs["DEFAULT"], runs["DEFAULT"], runs["MODULE_OFF"])
            (runs["MODULE_OFF"] / "scenario.log").write_text(synthetic_log("MODULE_OFF", "B" * 64), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "same matched package"):
                verify_all(runs["DEFAULT"], runs["LADDER_OFF"], runs["MODULE_OFF"])
            (runs["MODULE_OFF"] / "scenario.log").write_text(synthetic_log("MODULE_OFF"), encoding="utf-8")
            (runs["LADDER_OFF"] / "config/quark/industrial-palette.json").write_bytes((FIXTURE / "default.json").read_bytes())
            with self.assertRaisesRegex(ValueError, "config bytes"):
                verify_all(runs["DEFAULT"], runs["LADDER_OFF"], runs["MODULE_OFF"])

    def test_authored_cases_use_real_matrices_and_no_config_switch(self):
        for mode, path in SCENES.items():
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertEqual(lines.count("start"), 2)
            self.assertEqual(lines.count("stop"), 2)
            self.assertEqual(sum(line.startswith("config-file ") for line in lines), 1)
            self.assertFalse(any(line.startswith("config-update ") for line in lines))
            self.assertEqual(lines.count("bot use 2110 105 2110 north"), 2)
            self.assertEqual(sum(line.startswith("expect-all registered content block quark:spruce_ladder ")
                                 and "quark:iron_ladder" in line for line in lines), 2)
            for slot in (1, 3, 4, 6, 7, 9):
                self.assertEqual(lines.count(f"bot inventory-click {slot} right"), 2)
            self.assertEqual(lines.count("bot inventory-click 5 left"), 2)
            self.assertIn("bot expect inventory-within 5 slot 5 minecraft:spruce_planks 1", lines)
            self.assertIn("bot expect inventory-within 5 slot 5 minecraft:iron_ingot 1", lines)
            self.assertIn("cmd item replace entity tester hotbar.0 with minecraft:stick 6", lines)
            self.assertIn("cmd item replace entity tester hotbar.0 with minecraft:iron_nugget 6", lines)
            self.assertNotIn("cmd give tester quark:iron_ladder", "\n".join(lines))
            self.assertNotIn("cmd give tester quark:spruce_ladder", "\n".join(lines))
            self.assertNotIn("cmd data merge entity tester", "\n".join(lines))
            self.assertEqual(lines.count("bot inventory-click 0 shift-left"), 2)
            self.assertEqual(lines.count("bot expect inventory-within 5 slot 0 minecraft:air 0"),
                             0 if mode == "DEFAULT" else 2)
            self.assertEqual(lines.count("cmd clear tester quark:iron_ladder 0"), 2)
            self.assertEqual(lines.count("cmd recipe give tester quark:building/crafting/iron_plate"),
                             0 if mode == "MODULE_OFF" else 2)
            cold = lines.index("start", lines.index("stop") + 1)
            self.assertFalse(any(line == "cmd clear tester" or
                                 line.startswith("cmd item replace entity tester")
                                 for line in lines[cold:]))


if __name__ == "__main__":
    unittest.main()
