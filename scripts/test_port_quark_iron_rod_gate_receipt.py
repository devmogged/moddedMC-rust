"""Synthetic-only checks for the isolated Iron Rod gate receipt."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-iron-rod-recipe-gates"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_all = CHECKER["verify_all"]
SCENES = {
    "DEFAULT": ROOT / "tests/scenarios/quark-iron-rod-recipe-default.txt",
    "PRE_END": ROOT / "tests/scenarios/quark-iron-rod-recipe-pre-end.txt",
    "DISABLED": ROOT / "tests/scenarios/quark-iron-rod-recipe-disabled.txt",
}


def synthetic_log(mode, sha="A" * 64):
    prefix = f"[Server] IR_{mode}_"
    refuse = ["DEFAULT", "PRE_END"] if mode == "DISABLED" else [
        "PRE_END" if mode == "DEFAULT" else "DEFAULT",
    ]
    admit = [] if mode == "DISABLED" else ["Unlocked 1 recipe(s) for tester"]
    for case in refuse:
        suffix = "iron_rod" if case == "DEFAULT" else "iron_rod_pre_end"
        admit.extend([
            f"Unknown recipe 'quark:automation/crafting/{suffix}'",
            f"Unknown advancement 'quark:recipes/redstone/automation/crafting/{suffix}'",
        ])

    def counts(values):
        return [f"Found {n} matching item(s)" if n else "No items were found" for n in values]

    lines = [
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=1",
        "12:01:00 INFO Started server; took 2s",
        prefix + "READY", *admit, prefix + "ADMITTED",
    ]
    for case in refuse:
        values = [2, 1] if case == "DEFAULT" else [3, 0]
        if mode != "DISABLED":
            values.append(0)
        lines.extend([prefix + f"REFUSE_{case}_BEGIN", *counts(values),
                      prefix + f"REFUSE_{case}_END"])
    if mode != "DISABLED":
        lines.extend([prefix + "PAID_BEGIN", *counts([0, 0, 1]), prefix + "PAID_END"])
    lines.extend([
        "Saved the game",
        f"[mods] SHA256 {sha} quark.mmc",
        "[scenario] packaged-assets-only=1 boot=2",
        "12:02:00 INFO Started server; took 2s",
        prefix + "COLD_BEGIN", *admit,
        *counts([3, 0] if mode == "DISABLED" else [0, 0, 1]),
        prefix + "COLD_END",
    ])
    return "\n".join(lines)


class IronRodGateReceipt(unittest.TestCase):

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
            "tests/scenarios/quark-iron-rod-recipe-default.txt",
            "tests/scenarios/quark-iron-rod-recipe-disabled.txt",
            "tests/scenarios/quark-iron-rod-recipe-pre-end.txt",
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

    def test_refuses_wrong_recipe_advancement_and_item_count_evidence(self):
        log = synthetic_log("DEFAULT")
        examples = [
            log.replace("Unknown recipe 'quark:automation/crafting/iron_rod_pre_end'",
                        "Unknown recipe 'quark:automation/crafting/iron_rod'", 1),
            log.replace("Unknown advancement 'quark:recipes/redstone/automation/crafting/iron_rod_pre_end'\n", "", 1),
            log.replace("Unlocked 1 recipe(s) for tester", "Unlocked 2 recipe(s) for tester", 1),
            log.replace("Found 3 matching item(s)", "Found 2 matching item(s)", 1),
            log.replace("Found 1 matching item(s)", "Found 2 matching item(s)", 1),
            log.replace("No items were found", "Found 1 matching item(s)", 1),
            log.replace("IR_DEFAULT_REFUSE_PRE_END_END", "IR_DEFAULT_PAID_END"),
            log.replace("Saved the game\n", ""),
            log.replace("boot=2", "boot=1"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad, "DEFAULT")
        disabled = synthetic_log("DISABLED")
        with self.assertRaises(ValueError):
            verify(disabled.replace("Unknown recipe 'quark:automation/crafting/iron_rod'",
                                    "Unlocked 1 recipe(s) for tester", 1), "DISABLED")

    def test_exact_retained_configs_and_three_distinct_matched_runs(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            runs = {}
            for mode, (name, config) in CHECKER["CASES"].items():
                run = root / mode
                runs[mode] = run
                dest = run / "config/quark/iron-rod.json"
                dest.parent.mkdir(parents=True)
                expected = (FIXTURE / name).read_bytes()
                self.assertEqual(json.loads(expected), config)
                dest.write_bytes(expected)
                (run / "scenario.log").write_text(synthetic_log(mode), encoding="utf-8")
            self.assertEqual(verify_all(runs["DEFAULT"], runs["PRE_END"], runs["DISABLED"]), "a" * 64)
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all(runs["DEFAULT"], runs["DEFAULT"], runs["DISABLED"])
            (runs["DISABLED"] / "scenario.log").write_text(synthetic_log("DISABLED", "B" * 64), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "same matched package"):
                verify_all(runs["DEFAULT"], runs["PRE_END"], runs["DISABLED"])
            (runs["DISABLED"] / "scenario.log").write_text(synthetic_log("DISABLED"), encoding="utf-8")
            (runs["PRE_END"] / "config/quark/iron-rod.json").write_bytes((FIXTURE / "default.json").read_bytes())
            with self.assertRaisesRegex(ValueError, "config bytes"):
                verify_all(runs["DEFAULT"], runs["PRE_END"], runs["DISABLED"])

    def test_authored_cases_use_real_matrix_and_no_config_switch(self):
        for mode, path in SCENES.items():
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertEqual(lines.count("start"), 2)
            self.assertEqual(lines.count("stop"), 2)
            self.assertEqual(sum(line.startswith("config-file ") for line in lines), 1)
            self.assertFalse(any(line.startswith("config-update ") for line in lines))
            self.assertEqual(lines.count("bot use 1029 105 1030 north"), 2)
            for slot in (2, 5, 8):
                self.assertEqual(lines.count(f"bot inventory-click {slot} right"), 2)
            self.assertIn("bot expect inventory-within 5 slot 8 minecraft:end_rod 1", lines)
            self.assertIn("bot expect inventory-within 5 slot 8 minecraft:iron_ingot 1", lines)
            self.assertIn("cmd item replace entity tester hotbar.0 with minecraft:iron_ingot 2", lines)
            self.assertIn("cmd item replace entity tester hotbar.0 with minecraft:iron_ingot 3", lines)
            self.assertNotIn("cmd give tester quark:iron_rod", "\n".join(lines))
            self.assertNotIn("cmd data merge entity tester", "\n".join(lines))
            self.assertEqual(lines.count("bot inventory-click 0 shift-left"), 2)
            self.assertEqual(lines.count("bot expect inventory-within 5 slot 0 minecraft:air 0"),
                             4 if mode == "DISABLED" else 2)
            self.assertEqual(lines.count("cmd clear tester quark:iron_rod 0"),
                             0 if mode == "DISABLED" else 3)
            cold = lines.index("start", lines.index("stop") + 1)
            self.assertFalse(any(line == "cmd clear tester" or
                                 line.startswith("cmd item replace entity tester")
                                 for line in lines[cold:]))


if __name__ == "__main__":
    unittest.main()
