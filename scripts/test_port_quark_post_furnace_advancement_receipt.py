"""Synthetic tests for the unrun post/furnace resource-admission fixture."""
from __future__ import annotations

import hashlib
import importlib.util
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/quark-post-furnace-advancement-gates"
SPEC = importlib.util.spec_from_file_location("post_furnace_receipt", FIXTURE / "verify.py")
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)
ARCHIVE = b"inert test bytes, not an actual native library"
SHA = hashlib.sha256(ARCHIVE).hexdigest()

WOODS = ("acacia", "bamboo", "birch", "cherry", "crimson", "dark_oak", "jungle",
         "mangrove", "oak", "spruce", "warped", "ancient", "azalea", "blossom")
CUSTOM = {"ancient", "azalea", "blossom"}
CONFIG = {
    "ENABLED": ("enabled", "enabled", "enabled", "enabled", "enabled", "utility-enabled"),
    "DISABLED": ("disabled", "enabled", "enabled", "enabled", "disabled", "utility-enabled"),
    "SELECTIVE": ("enabled", "disabled", "enabled", "disabled", "enabled",
                  "utility-minecarts-disabled"),
}
DESTINATIONS = ("wooden-posts.json", "ancient-wood.json", "azalea-wood.json",
                "blossom-trees.json", "variant-furnaces.json", "utility-recipes.json")


def independent_rows():
    result = []
    for wood in WOODS:
        for name in (f"{wood}_post", f"stripped_{wood}_post"):
            path = (f"world/crafting/woodsets/{wood}/{name}" if wood in CUSTOM else
                    f"building/crafting/posts/{name}")
            result.append((name, f"quark:{name}", f"quark:{path}",
                           f"quark:recipes/building_blocks/{path}", wood, 4374))
    for name, item, states in (
        ("blackstone_furnace", "quark:blackstone_furnace", 16),
        ("deepslate_furnace", "quark:deepslate_furnace", 8),
        ("blackstone_minecarft_tweaked", None, 0),
        ("deepslate_minecarft_tweaked", None, 0),
    ):
        path = f"building/crafting/furnaces/{name}"
        result.append((name, item, f"quark:{path}", f"quark:recipes/misc/{path}", name, states))
    return result


ROWS = independent_rows()


def available(mode, kind):
    if mode == "ENABLED":
        return True
    if mode == "DISABLED":
        return False
    return kind not in {"ancient", "blossom", "blackstone_minecarft_tweaked",
                        "deepslate_minecarft_tweaked"}


def synthetic(mode):
    lines = []
    for boot, phase in ((1, "FIRST"), (2, "COLD")):
        prefix = f"QPF_{mode}_{phase}"

        def marker(key):
            lines.append(f"[Server] {prefix}_{key}")

        lines += [f"[mods] SHA256 {SHA} quark.mmc",
                  f"[scenario] packaged-assets-only=1 boot={boot}"]
        # Opposite authored listing models the real arbitrary registration order.
        for _, item, _, _, kind, states in reversed(ROWS):
            if item and available(mode, kind):
                lines.append(f"moddedmc: registered content block {item} ({states} states)")
        lines.append("Started server; took synthetic")
        marker("READY")
        for key, _, recipe, advancement, kind, _ in ROWS:
            if not available(mode, kind):
                lines.append(f"Unknown advancement '{advancement}'")
            marker(f"{key.upper()}_ADV")
            lines.append("Unlocked 1 recipe(s) for tester" if available(mode, kind)
                         else f"Unknown recipe '{recipe}'")
            marker(f"{key.upper()}_RECIPE")
        lines.append("Unlocked 1 recipe(s) for tester")
        marker("CONTROL")
        lines.extend(("Saved the game", "[scenario] normal-stop exit-code=0"))
    return "\n".join(lines) + "\n"


def retained(root, mode):
    run = root / mode
    (run / "config/quark").mkdir(parents=True)
    (run / "mods").mkdir()
    (run / "mods/quark.mmc").write_bytes(ARCHIVE)
    for destination, name in zip(DESTINATIONS, CONFIG[mode]):
        (run / "config/quark" / destination).write_bytes((FIXTURE / (name + ".json")).read_bytes())
    (run / "config/quark/grate.json").write_bytes((FIXTURE / "enabled.json").read_bytes())
    (run / "scenario.log").write_text(synthetic(mode), encoding="utf-8")
    return run


class PostFurnaceReceipt(unittest.TestCase):
    def test_exact_thirty_product_rows_plus_two_independent_utility_controls(self):
        self.assertEqual(len(CHECK.ROWS), 32)
        self.assertEqual(len({row[3] for row in CHECK.ROWS}), 32)
        self.assertEqual(len({row[1] for row in CHECK.ROWS if row[1]}), 30)
        self.assertEqual([(key.upper(), item, recipe, adv, states)
                          for key, item, recipe, adv, _, states in ROWS],
                         [(key, item, recipe, adv, states)
                          for key, item, recipe, adv, _, states in CHECK.ROWS])
        for mode in CONFIG:
            observed = [CHECK.enabled(mode, group) for _, _, _, _, group, _ in CHECK.ROWS]
            expected = [available(mode, kind) for _, _, _, _, kind, _ in ROWS]
            self.assertEqual(observed, expected)
            self.assertEqual(CHECK.verify(synthetic(mode), mode), SHA)

    def test_wrong_named_resource_config_registration_and_marker_refused(self):
        original = synthetic("SELECTIVE")
        bad = [
            original.replace("Unknown advancement 'quark:recipes/building_blocks/world/crafting/"
                             "woodsets/ancient/ancient_post'",
                             "Unknown advancement 'quark:recipes/building_blocks/world/crafting/"
                             "woodsets/ancient/ancient_post_extra'", 1),
            original.replace("Unknown recipe 'quark:building/crafting/furnaces/"
                             "blackstone_minecarft_tweaked'",
                             "Unlocked 1 recipe(s) for tester", 1),
            original.replace("registered content block quark:oak_post (4374 states)",
                             "registered content block quark:oak_post (4373 states)", 1),
            original.replace("Started server; took synthetic",
                             "moddedmc: registered content block quark:ancient_post (4374 states)\n"
                             "Started server; took synthetic", 1),
            original.replace("[Server] QPF_SELECTIVE_FIRST_AZALEA_POST_ADV\n", "", 1),
            original.replace("[Server] QPF_SELECTIVE_FIRST_AZALEA_POST_ADV",
                             "[Server] QPF_SELECTIVE_FIRST_AZALEA_POST_RECIPE", 1),
            original.replace(f"SHA256 {SHA}", "SHA256 " + "0" * 64, 1),
            original.replace("Saved the game", "wrong save", 1),
            original.replace("[scenario] normal-stop exit-code=0",
                             "[scenario] normal-stop exit-code=1", 1),
        ]
        for text in bad:
            with self.subTest(text=text[:100]), self.assertRaises(ValueError):
                CHECK.verify(text, "SELECTIVE")

    def test_retained_package_same_config_bytes_and_cache_refusal(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            runs = [retained(root, mode) for mode in CONFIG]
            (runs[1] / "mods/.cache").mkdir()
            (runs[1] / "mods/.cache/owned-inert-test").write_bytes(b"inert")
            self.assertEqual(CHECK.verify_all(*runs), SHA)
            with self.assertRaises(ValueError):
                CHECK.verify_all(runs[0], runs[0], runs[2])
            (runs[2] / "mods/quark.mmc").write_bytes(b"different")
            with self.assertRaises(ValueError):
                CHECK.verify_all(*runs)
            (runs[2] / "mods/quark.mmc").write_bytes(ARCHIVE)
            (runs[2] / "config/quark/utility-recipes.json").write_bytes(
                (FIXTURE / "utility-enabled.json").read_bytes())
            with self.assertRaises(ValueError):
                CHECK.verify_all(*runs)
            (runs[0] / "mods/.cache").write_bytes(b"not a directory")
            with self.assertRaises(ValueError):
                CHECK.verify_run(runs[0], "ENABLED")
        self.assertFalse(CHECK.ordinary_entry(SimpleNamespace(
            st_mode=0o120777, st_file_attributes=0), directory=True))
        self.assertFalse(CHECK.ordinary_entry(SimpleNamespace(
            st_mode=0o040755, st_file_attributes=0x400), directory=True))

    def test_storage_failures_either_boot_and_terminal_tail(self):
        original = synthetic("ENABLED")
        for error in ("Failed to save", "Failed to flush", "Failed to write chunk",
                      "Failed to write region", "Failed flushing chunk data",
                      "Failed flushing entity data", "Failed flushing due regions",
                      "Failed syncing idle regions", "Failed writing Chunk to disk",
                      "Failed writing region file", "Failed to join map save task during shutdown",
                      "Failed to join map save task:",
                      "thread panicked", "[bot] error"):
            for phase in ("FIRST", "COLD"):
                marker = f"[Server] QPF_ENABLED_{phase}_CONTROL"
                with self.subTest(error=error, phase=phase), self.assertRaises(ValueError):
                    CHECK.verify(original.replace(marker, marker + "\n" + error, 1), "ENABLED")
            with self.assertRaises(ValueError):
                CHECK.verify(original + error + "\n", "ENABLED")

    def test_all_authored_ids_both_boots_start_window_and_no_item_or_forced_positive_grants(self):
        for mode in CONFIG:
            path = ROOT / "tests/scenarios" / f"quark-post-furnace-advancement-gates-{mode.lower()}.txt"
            lines = path.read_text(encoding="utf-8").splitlines()
            expected_config = [
                f"config-file ../fixtures/quark-post-furnace-advancement-gates/{name}.json quark/{destination}"
                for destination, name in zip(DESTINATIONS, CONFIG[mode])]
            expected_config.append(
                "config-file ../fixtures/quark-post-furnace-advancement-gates/enabled.json quark/grate.json")
            self.assertEqual([line for line in lines if line.startswith("config-file ")], expected_config)
            starts = [i for i, line in enumerate(lines) if line == "start"]
            stops = [i for i, line in enumerate(lines) if line == "stop"]
            self.assertEqual(len(starts), 2)
            self.assertEqual(len(stops), 2)
            self.assertTrue(starts[0] < stops[0] < starts[1] < stops[1])
            for phase, s, e in (("FIRST", starts[0], stops[0]), ("COLD", starts[1], stops[1])):
                epoch = lines[s:e]
                rejects = [f"reject registered content block {item} \\("
                           for _, item, _, _, kind, _ in ROWS if item and not available(mode, kind)]
                positives = [f"registered content block {item} \\({states} states\\)"
                             for _, item, _, _, kind, states in ROWS if item and available(mode, kind)]
                expected_start = rejects + (["expect-all " + " && ".join(positives)] if positives else [])
                self.assertEqual(epoch[1:epoch.index("botstart tester")], expected_start)
                expected_recipes = [f"cmd recipe give tester {recipe}" for _, _, recipe, _, _, _ in ROWS]
                expected_recipes.append("cmd recipe give tester quark:building/crafting/grate")
                self.assertEqual([line for line in epoch if line.startswith("cmd recipe give ")],
                                 expected_recipes)
                for key, _, recipe, advancement, kind, _ in ROWS:
                    recipe_line = epoch.index(f"cmd recipe give tester {recipe}")
                    grant = f"cmd advancement grant tester only {advancement}"
                    if available(mode, kind):
                        natural = next(i for i, line in enumerate(epoch)
                                       if line.startswith("await-cmd ")
                                       and f"advancements={{{advancement}=true}}" in line
                                       and line.endswith(f"run say QPF_{mode}_{phase}_{key.upper()}_ADV"))
                        self.assertLess(natural, recipe_line)
                        self.assertNotIn(grant, epoch)
                    else:
                        self.assertLess(epoch.index(grant), recipe_line)
                        self.assertTrue(any(line.endswith(f"Unknown advancement '{advancement}'$")
                                            for line in epoch))
                        self.assertTrue(any(line.endswith(f"Unknown recipe '{recipe}'$") for line in epoch))
                self.assertFalse(any(line.startswith(("cmd give ", "cmd clear ", "bot use ",
                                                      "cmd item replace ")) for line in epoch))
                self.assertIn("cmd save-all flush", epoch)
            self.assertTrue(all(line.startswith("reject-log ") for line in lines[stops[1] + 1:]))


if __name__ == "__main__":
    unittest.main()
