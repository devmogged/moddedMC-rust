"""Synthetic-only receipt checks for the Industrial Iron Plate gate."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-iron-plate-recipe-gates"
CHECKER = runpy.run_path(str(FIXTURE / "verify.py"))
verify = CHECKER["verify"]
verify_all = CHECKER["verify_all"]
RECIPES = CHECKER["RECIPES"]
ADVANCES = CHECKER["ADVANCES"]
PRESERVED = CHECKER["PRESERVED"]
SCENES = {
    "DEFAULT": ROOT / "tests/scenarios/quark-iron-plate-recipe-default.txt",
    "PLATE_OFF": ROOT / "tests/scenarios/quark-iron-plate-recipe-plate-off.txt",
    "MODULE_OFF": ROOT / "tests/scenarios/quark-iron-plate-recipe-module-off.txt",
}


def synthetic_log(mode, sha="A" * 64):
    prefix = "[Server] IP_"
    unlocked = "Unlocked 1 recipe(s) for tester"
    if mode == "DEFAULT":
        admit = [unlocked] * 17
    else:
        admit = [f"Unknown recipe '{recipe}'" for recipe in RECIPES]
        admit.extend(f"Unknown advancement '{advance}'" for advance in ADVANCES)
    admit.extend([unlocked, unlocked])

    def counts(values):
        return [f"Found {n} matching item(s)" if n else "No items were found" for n in values]

    def boot(number):
        return [
            f"[mods] SHA256 {sha} quark.mmc",
            f"[scenario] packaged-assets-only=1 boot={number}",
            *(f"moddedmc: registered content block {block} ({states} states)"
              for block, states in CHECKER["REGISTRATION"]),
            f"12:0{number}:00 INFO Started server; took 2s",
        ]

    craft = [0, 24] if mode == "DEFAULT" else [8, 0]
    stone = [0, 0, int(mode == "DEFAULT"), 2, 2]
    lines = [
        *boot(1), prefix + mode + "_READY", *admit, prefix + "ADMITTED",
        prefix + "CRAFT_BEGIN", *counts(craft), prefix + "CRAFT_END",
        prefix + "STONE_BEGIN", *counts(stone), prefix + "STONE_END",
        "Saved the game",
        *boot(2), prefix + "COLD_BEGIN", *admit, *counts(stone),
        prefix + "COLD_END",
    ]
    return "\n".join(lines)


class IronPlateGateReceipt(unittest.TestCase):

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
            "tests/scenarios/quark-iron-plate-recipe-default.txt",
            "tests/scenarios/quark-iron-plate-recipe-module-off.txt",
            "tests/scenarios/quark-iron-plate-recipe-plate-off.txt",
        ):
            lines = (ROOT / path).read_text(encoding="utf-8").splitlines()
            guards = [line[len("reject-log (?i)"):] for line in lines
                      if line.startswith("reject-log (?i)") and "panicked" in line]
            self.assertEqual(guards, [checker.pattern], path)
        self.assertIsNone(checker.search(normal))
        for failure in failures:
            with self.subTest(failure=failure):
                self.assertIsNotNone(checker.search(failure))

    def test_exact_fixture_id_scope(self):
        # Scripts intentionally uses a source-sparse checkout. The separate
        # Root industrial_recipe_tests exercise the real Rust list and each
        # corresponding JSON condition, including the omitted cutters.
        # Independently pin this fixture's complete expected names here.
        gated_recipes = (
            "building/crafting/iron_pillar",
            "building/crafting/iron_plate",
            "building/crafting/rusty_iron_plate",
            "building/crafting/rusty_iron_plate_from_iron_plate",
            "building/crafting/slabs/iron_plate_slab",
            "building/crafting/slabs/rusty_iron_plate_slab",
            "building/crafting/stairs/iron_plate_stairs",
            "building/crafting/stairs/rusty_iron_plate_stairs",
            "building/crafting/vertslabs/iron_plate_vertical_slab",
            "building/crafting/vertslabs/iron_plate_vertical_slab_revert",
            "building/crafting/vertslabs/rusty_iron_plate_vertical_slab",
            "building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert",
            "building/stonecutting/iron_pillar_stonecutter",
            "building/stonecutting/slabs/iron_plate_slab_stonecutter",
            "building/stonecutting/slabs/rusty_iron_plate_slab_stonecutter",
            "building/stonecutting/stairs/iron_plate_stairs_stonecutter",
            "building/stonecutting/stairs/rusty_iron_plate_stairs_stonecutter",
        )
        gated_advances = (
            "recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab",
            "recipes/building_blocks/building/crafting/vertslabs/iron_plate_vertical_slab_revert",
            "recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab",
            "recipes/building_blocks/building/crafting/vertslabs/rusty_iron_plate_vertical_slab_revert",
        )
        vertical_only = (
            "building/stonecutting/vertslabs/iron_plate_vertical_slab_stonecutter",
            "building/stonecutting/vertslabs/rusty_iron_plate_vertical_slab_stonecutter",
        )
        self.assertEqual(RECIPES, tuple(f"quark:{key}" for key in gated_recipes))
        self.assertEqual(ADVANCES, tuple(f"quark:{key}" for key in gated_advances))
        self.assertEqual(PRESERVED, tuple(f"quark:{key}" for key in vertical_only))
        self.assertEqual(len(set(RECIPES + ADVANCES)), 21)
        self.assertEqual(len(set(PRESERVED)), 2)
        self.assertFalse(set(PRESERVED) & set(RECIPES))

    def test_all_independent_cases(self):
        for mode in SCENES:
            self.assertEqual(verify(synthetic_log(mode), mode), "a" * 64)

    def test_refuses_wrong_recipe_advancement_registration_and_counts(self):
        log = synthetic_log("PLATE_OFF")
        examples = [
            log.replace(f"Unknown recipe '{RECIPES[0]}'", f"Unknown recipe '{PRESERVED[0]}'", 1),
            log.replace(f"Unknown advancement '{ADVANCES[0]}'\n", "", 1),
            log.replace("Unlocked 1 recipe(s) for tester", "Unlocked 2 recipe(s) for tester", 1),
            log.replace("registered content block quark:iron_plate (1 states)", "plate omitted", 1),
            log.replace("registered content block quark:rusty_iron_plate_vertical_slab (10 states)", "vertical omitted", 1),
            log.replace("Found 8 matching item(s)", "Found 7 matching item(s)", 1),
            log.replace("Found 2 matching item(s)", "Found 1 matching item(s)", 1),
            log.replace("No items were found", "Found 1 matching item(s)", 1),
            log.replace("IP_CRAFT_END", "IP_STONE_END"),
            log.replace("Saved the game\n", ""),
            log.replace("boot=2", "boot=1"),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                verify(bad, "PLATE_OFF")
        with self.assertRaises(ValueError):
            verify(synthetic_log("DEFAULT").replace("Found 24 matching item(s)", "Found 23 matching item(s)", 1),
                   "DEFAULT")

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
                (dest.parent / "vertical-slabs.json").write_bytes((FIXTURE / "vertical-enabled.json").read_bytes())
                (run / "scenario.log").write_text(synthetic_log(mode), encoding="utf-8")
            self.assertEqual(verify_all(runs["DEFAULT"], runs["PLATE_OFF"], runs["MODULE_OFF"]), "a" * 64)
            with self.assertRaisesRegex(ValueError, "distinct"):
                verify_all(runs["DEFAULT"], runs["DEFAULT"], runs["MODULE_OFF"])
            (runs["MODULE_OFF"] / "scenario.log").write_text(synthetic_log("MODULE_OFF", "B" * 64), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "same matched package"):
                verify_all(runs["DEFAULT"], runs["PLATE_OFF"], runs["MODULE_OFF"])
            (runs["MODULE_OFF"] / "scenario.log").write_text(synthetic_log("MODULE_OFF"), encoding="utf-8")
            (runs["PLATE_OFF"] / "config/quark/vertical-slabs.json").write_text('{"enabled":false}', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "vertical-slabs config bytes"):
                verify_all(runs["DEFAULT"], runs["PLATE_OFF"], runs["MODULE_OFF"])
            (runs["PLATE_OFF"] / "config/quark/vertical-slabs.json").write_bytes((FIXTURE / "vertical-enabled.json").read_bytes())
            (runs["PLATE_OFF"] / "config/quark/industrial-palette.json").write_bytes((FIXTURE / "default.json").read_bytes())
            with self.assertRaisesRegex(ValueError, "config bytes"):
                verify_all(runs["DEFAULT"], runs["PLATE_OFF"], runs["MODULE_OFF"])

    def test_authored_scenes_keep_exact_admissions_and_actual_matrices(self):
        for mode, path in SCENES.items():
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertEqual(lines.count("start"), 2)
            self.assertEqual(lines.count("stop"), 2)
            self.assertEqual(sum(line.startswith("config-file ") for line in lines), 2)
            self.assertFalse(any(line.startswith("config-update ") for line in lines))
            self.assertEqual([line.removeprefix("cmd recipe give tester ") for line in lines
                              if line.startswith("cmd recipe give tester ")], list(RECIPES + PRESERVED) * 2)
            self.assertEqual([line.removeprefix("cmd advancement grant tester only ") for line in lines
                              if line.startswith("cmd advancement grant tester only ")], list(ADVANCES) * 2)
            self.assertEqual(lines.count("bot use 1029 105 1030 north"), 1)
            for slot in (1, 2, 3, 4, 6, 7, 8, 9):
                self.assertEqual(lines.count(f"bot inventory-click {slot} right"), 1)
                self.assertIn(f"bot expect inventory-within 5 slot {slot} minecraft:iron_ingot 1", lines)
            self.assertEqual(lines.count("bot inventory-click 0 shift-left"), 1)
            self.assertIn("bot expect inventory-within 5 slot 5 minecraft:air 0", lines)
            self.assertEqual(lines.count("bot expect inventory-within 5 slot 0 quark:iron_plate 24"),
                             int(mode == "DEFAULT"))
            self.assertEqual(lines.count("bot use 1028 105 1027 north"), 1)
            self.assertIn("bot inventory-click 29 shift-left", lines)
            self.assertIn("bot inventory-click 30 shift-left", lines)
            self.assertEqual(lines.count("bot stonecut quark:iron_pillar 1"), int(mode == "DEFAULT"))
            self.assertEqual(lines.count("bot stonecut quark:iron_plate_vertical_slab 2"), 1)
            self.assertEqual(lines.count("bot stonecut quark:rusty_iron_plate_vertical_slab 2"), 1)
            self.assertNotIn("cmd give tester quark:iron_pillar", "\n".join(lines))
            self.assertNotIn("cmd give tester quark:iron_plate_vertical_slab", "\n".join(lines))
            self.assertNotIn("cmd give tester quark:rusty_iron_plate_vertical_slab", "\n".join(lines))
            self.assertNotIn("cmd data merge entity tester", "\n".join(lines))
            cold = lines.index("start", lines.index("stop") + 1)
            self.assertFalse(any(line == "cmd clear tester" or
                                 line.startswith("cmd item replace entity tester")
                                 for line in lines[cold:]))


if __name__ == "__main__":
    unittest.main()
