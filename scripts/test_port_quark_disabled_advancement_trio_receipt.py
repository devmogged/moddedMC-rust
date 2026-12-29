"""Inert receipt checks for the authored, unrun three-module fixture."""
from __future__ import annotations

import hashlib
import importlib.util
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-disabled-advancement-trio"
SPEC = importlib.util.spec_from_file_location("trio_receipt", FIXTURE / "verify.py")
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)

ARCHIVE = b"authored inert package stand-in, not a native library"
SHA = hashlib.sha256(ARCHIVE).hexdigest()
MODES = {
    "ENABLED": (True, True, True),
    "DISABLED": (False, False, False),
    "SELECTIVE": (True, False, True),
}
MODS = (
    ("GOLD", "gold_bars", "building/crafting/gold_bars",
     "recipes/building_blocks/building/crafting/gold_bars", 32, "gold-bars.json"),
    ("CHUTE", "chute", "automation/crafting/chute",
     "recipes/redstone/automation/crafting/chute", 2, "chute.json"),
    ("RANDOMIZER", "redstone_randomizer", "automation/crafting/redstone_randomizer",
     "recipes/redstone/automation/crafting/redstone_randomizer", 12, "redstone-randomizer.json"),
)


def synthetic(mode: str) -> str:
    lines = []
    for number, phase in ((1, "FIRST"), (2, "COLD")):
        stem = f"QA_{mode}_{phase}"

        def mark(key):
            lines.append(f"[Server] {stem}_{key}")

        lines.extend((f"[mods] SHA256 {SHA} quark.mmc",
                      f"[scenario] packaged-assets-only=1 boot={number}"))
        for (_, item, _, _, states, _), on in zip(MODS, MODES[mode]):
            if on:
                lines.append(f"moddedmc: registered content block quark:{item} ({states} states)")
        lines.append("Started server; took synthetic")
        mark("READY")
        for (label, item, recipe, advancement, _, _), on in zip(MODS, MODES[mode]):
            if not on:
                lines.append(f"Unknown advancement 'quark:{advancement}'")
            mark(f"{label}_ADV")
            lines.append("Unlocked 1 recipe(s) for tester" if on else
                         f"Unknown recipe 'quark:{recipe}'")
            mark(f"{label}_RECIPE")
            if on:
                if number == 1:
                    lines.append(f"Gave 1 synthetic {item} to tester")
                lines.append("Found 1 matching item(s) on player tester")
            else:
                lines.append(f"Unknown item 'quark:{item}'")
            mark(f"{label}_ITEM")
        lines.append("Unlocked 1 recipe(s) for tester")
        mark("CONTROL_RECIPE")
        if number == 1:
            lines.append("Gave 1 synthetic stick to tester")
        lines.append("Found 1 matching item(s) on player tester")
        mark("CONTROL_ITEM")
        mark("END")
        lines.extend(("Saved the game", "[scenario] normal-stop exit-code=0"))
    return "\n".join(lines) + "\n"


def retained(directory: Path, mode: str) -> Path:
    run = directory / mode
    (run / "config/quark").mkdir(parents=True)
    (run / "mods").mkdir()
    (run / "mods/quark.mmc").write_bytes(ARCHIVE)
    for i, ((_, _, _, _, _, destination), on) in enumerate(zip(MODS, MODES[mode])):
        name = ("gold-" if i == 0 else "") + ("enabled" if on else "disabled") + ".json"
        (run / "config/quark" / destination).write_bytes((FIXTURE / name).read_bytes())
    (run / "config/quark/grate.json").write_bytes((FIXTURE / "enabled.json").read_bytes())
    (run / "scenario.log").write_text(synthetic(mode), encoding="utf-8")
    return run


class TrioReceipt(unittest.TestCase):
    def test_all_three_modes_and_retained_hashes(self):
        for mode in MODES:
            self.assertEqual(CHECK.verify(synthetic(mode), mode), SHA)
        with tempfile.TemporaryDirectory() as directory:
            runs = [retained(Path(directory), mode) for mode in MODES]
            (runs[1] / "mods/.cache").mkdir()
            # The host cache is deliberately not traversed.
            (runs[1] / "mods/.cache/owned-inert-test").write_bytes(b"unused")
            self.assertEqual(CHECK.verify_all(*runs), SHA)
            with self.assertRaises(ValueError):
                CHECK.verify_all(runs[0], runs[0], runs[2])
            (runs[2] / "mods/quark.mmc").write_bytes(b"changed")
            with self.assertRaises(ValueError):
                CHECK.verify_all(*runs)
            (runs[2] / "mods/quark.mmc").write_bytes(ARCHIVE)
            (runs[1] / "config/quark/chute.json").write_bytes(b'{"enabled":true}\n')
            with self.assertRaises(ValueError):
                CHECK.verify_all(*runs)

    def test_wrong_named_unknowns_or_counts_and_order_are_refused(self):
        text = synthetic("SELECTIVE")
        rejected = [
            text.replace("Unknown advancement 'quark:recipes/redstone/automation/crafting/chute'",
                         "Unknown advancement 'quark:recipes/redstone/automation/crafting/chute_extra'", 1),
            text.replace("Unknown recipe 'quark:automation/crafting/chute'",
                         "Unknown recipe 'quark:automation/crafting/redstone_randomizer'", 1),
            text.replace("Unknown item 'quark:chute'", "Unknown item 'quark:chute_extra'", 1),
            text.replace("Found 1 matching item(s) on player tester",
                         "Found 2 matching item(s) on player tester", 1),
            text.replace("[Server] QA_SELECTIVE_FIRST_GOLD_ADV\n", "", 1),
            text.replace("[Server] QA_SELECTIVE_FIRST_CHUTE_ADV",
                         "[Server] QA_SELECTIVE_FIRST_CHUTE_RECIPE", 1),
            text.replace("moddedmc: registered content block quark:gold_bars (32 states)",
                         "moddedmc: registered content block quark:gold_bars (31 states)", 1),
            text.replace("Started server; took synthetic",
                         "moddedmc: registered content block quark:chute (2 states)\n"
                         "Started server; took synthetic", 1),
            text.replace("Saved the game", "not a save receipt", 1),
            text.replace("[scenario] normal-stop exit-code=0",
                         "[scenario] normal-stop exit-code=1", 1),
        ]
        for candidate in rejected:
            with self.subTest(candidate=candidate[:90]), self.assertRaises(ValueError):
                CHECK.verify(candidate, "SELECTIVE")
        wrong_hash = text.replace(f"SHA256 {SHA}", "SHA256 " + "0" * 64, 1)
        with self.assertRaises(ValueError):
            CHECK.verify(wrong_hash, "SELECTIVE")

    def test_failures_in_either_boot_and_after_stop(self):
        original = synthetic("ENABLED")
        errors = ("Failed to save", "Failed to flush", "Failed to write chunk",
                  "Failed to write region", "Failed flushing chunk data",
                  "Failed flushing entity data", "Failed flushing due regions",
                  "Failed syncing idle regions", "Failed writing Chunk to disk",
                  "Failed writing region file", "Failed to join map save task during shutdown",
                  "Failed to join map save task:",
                  "thread panicked", "[bot] error")
        for error in errors:
            for phase in ("FIRST", "COLD"):
                marker = f"[Server] QA_ENABLED_{phase}_END"
                changed = original.replace(marker, marker + "\n" + error, 1)
                with self.subTest(error=error, phase=phase), self.assertRaises(ValueError):
                    CHECK.verify(changed, "ENABLED")
            with self.assertRaises(ValueError):
                CHECK.verify(original + error + "\n", "ENABLED")

    def test_cache_must_be_an_ordinary_directory(self):
        with tempfile.TemporaryDirectory() as directory:
            run = retained(Path(directory), "DISABLED")
            (run / "mods/.cache").write_bytes(b"not a directory")
            with self.assertRaises(ValueError):
                CHECK.verify_run(run, "DISABLED")
        self.assertFalse(CHECK.ordinary_entry(SimpleNamespace(
            st_mode=0o120777, st_file_attributes=0), directory=True))
        self.assertFalse(CHECK.ordinary_entry(SimpleNamespace(
            st_mode=0o040755, st_file_attributes=0x400), directory=True))

    def test_start_registration_checks_share_one_order_independent_window(self):
        for mode, flags in MODES.items():
            path = ROOT / "tests/scenarios" / f"quark-disabled-advancement-trio-{mode.lower()}.txt"
            lines = path.read_text(encoding="utf-8").splitlines()
            for start in (i for i, line in enumerate(lines) if line == "start"):
                end = lines.index("botstart tester", start)
                expected = [f"reject registered content block quark:{item} \\("
                            for (_, item, _, _, _, _), on in zip(MODS, flags) if not on]
                positives = [f"registered content block quark:{item} \\({states} states\\)"
                             for (_, item, _, _, states, _), on in zip(MODS, flags) if on]
                if positives:
                    expected.append("expect-all " + " && ".join(positives))
                self.assertEqual(lines[start + 1:end], expected)

    def test_authored_scenes_natural_selection_precedes_named_recipe_and_no_cold_regrant(self):
        for mode, flags in MODES.items():
            path = ROOT / "tests/scenarios" / f"quark-disabled-advancement-trio-{mode.lower()}.txt"
            lines = path.read_text(encoding="utf-8").splitlines()
            starts = [i for i, line in enumerate(lines) if line == "start"]
            stops = [i for i, line in enumerate(lines) if line == "stop"]
            self.assertEqual(len(starts), 2)
            self.assertEqual(len(stops), 2)
            self.assertTrue(starts[0] < stops[0] < starts[1] < stops[1])
            for phase, s, e in (("FIRST", starts[0], stops[0]), ("COLD", starts[1], stops[1])):
                epoch = lines[s:e]
                for (label, item, recipe, adv, _, _), on in zip(MODS, flags):
                    recipe_command = f"cmd recipe give tester quark:{recipe}"
                    if on:
                        natural = next(i for i, line in enumerate(epoch)
                                       if line.startswith("await-cmd ")
                                       and f"advancements={{quark:{adv}=true}}" in line
                                       and line.endswith(f"run say QA_{mode}_{phase}_{label}_ADV"))
                        self.assertLess(natural, epoch.index(recipe_command))
                        self.assertNotIn(f"cmd advancement grant tester only quark:{adv}", epoch)
                        self.assertEqual(epoch.count(f"cmd give tester quark:{item}"), phase == "FIRST")
                        self.assertIn(f"cmd clear tester quark:{item} 0", epoch)
                    else:
                        self.assertLess(epoch.index(f"cmd advancement grant tester only quark:{adv}"),
                                        epoch.index(recipe_command))
                        self.assertIn(f"cmd give tester quark:{item}", epoch)
                        self.assertNotIn(f"cmd clear tester quark:{item} 0", epoch)
                self.assertIn("cmd recipe give tester quark:building/crafting/grate", epoch)
                self.assertEqual(epoch.count("cmd give tester minecraft:stick"), phase == "FIRST")
                self.assertIn("cmd clear tester minecraft:stick 0", epoch)
                self.assertIn("cmd save-all flush", epoch)


if __name__ == "__main__":
    unittest.main()
