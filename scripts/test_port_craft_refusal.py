"""Exercise the opt-in omission scenario without claiming a server run."""

import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from zipfile import ZipFile

import port_crafting as craft
import port_jar

RECIPE = dict(type="minecraft:crafting_shaped", pattern=["XXX", "O O", "I I"],
              key={"X": {"item": "minecraft:leather"}, "O": {"item": "minecraft:string"},
                   "I": {"item": "minecraft:iron_ingot"}}, result={"id": "minecraft:saddle"})


class CraftRefusal(unittest.TestCase):
    def test_omission_checks_every_present_cell_then_proves_no_output_and_no_debit(self):
        grid, result, _ = craft.recipe(RECIPE, {})
        report, steps = craft.missing_ingredient_steps("demo/recipe/saddle.json", grid, result, "minecraft:string")
        self.assertEqual(report["omitted"], 3)
        self.assertEqual(report["inputs"][5], "minecraft:string")
        self.assertNotIn(3, report["inputs"])
        self.assertEqual(report["inventory_after"], {"minecraft:leather": 3, "minecraft:string": 1,
                                                     "minecraft:iron_ingot": 2, "minecraft:saddle": 0})
        click = steps.index("bot inventory-click 0 left")
        self.assertIn("bot expect inventory-within 10 slot 4 minecraft:air 0", steps[:click])
        self.assertIn("bot expect inventory-within 10 slot 6 minecraft:string 1", steps[:click])
        self.assertIn("bot expect inventory-within 10 slot 0 minecraft:air 0", steps[:click])
        self.assertFalse(any(x.startswith("cmd item replace entity crafter inventory.3") for x in steps))
        last = steps.index("bot inventory-close")
        self.assertIn("No items were found.* && clear crafter minecraft:saddle 0", "\n".join(steps[last:]))
        self.assertIn("Found 1 matching item && clear crafter minecraft:string 0", "\n".join(steps[last:]))

    def test_cli_default_unchanged_and_missing_selector_fails_closed(self):
        with tempfile.TemporaryDirectory() as d:
            t = Path(d)
            jar = t / "demo.jar"
            with ZipFile(jar, "w") as release:
                release.writestr("data/demo/recipe/saddle.json", json.dumps(RECIPE))
            port = t / "demo"
            command = [str(jar), "--port", str(port), "--select", "demo/recipe/*"]
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(port_jar.main([*command, "--init", "--write"]), 0)
            for name, flags in (("plain.txt", []), ("missing.txt", ["--craft-missing", "minecraft:string"])):
                out = t / name
                with contextlib.redirect_stdout(io.StringIO()) as result:
                    self.assertEqual(port_jar.main([*command, "--craft", str(out), "--json", *flags]), 0)
                row, = json.loads(result.getvalue())["crafts"]
                body = out.read_text()
                self.assertIn("Found 1 matching item && clear crafter minecraft:saddle 0", body)
                self.assertEqual("missing_input_control" in row, bool(flags))
                self.assertEqual(body.count("missing minecraft:string from cell"), int(bool(flags)))
            with contextlib.redirect_stderr(io.StringIO()) as error:
                status = port_jar.main([*command, "--craft", str(t / "absent.txt"),
                                        "--craft-missing", "minecraft:diamond"])
            self.assertEqual(status, 2)
            self.assertIn("no selected stock recipe uses minecraft:diamond", error.getvalue())
            self.assertFalse((t / "absent.txt").exists())

    def test_reject_opaque_inputs_or_results_and_empty_grid(self):
        with self.assertRaisesRegex(ValueError, "distinct result"):
            craft.missing_ingredient_steps("demo", {0: "minecraft:string", 1: "demo:custom"}, "demo:out",
                                           "minecraft:string")
        with self.assertRaisesRegex(ValueError, "distinct result"):
            craft.missing_ingredient_steps("demo", {0: "minecraft:string", 1: "minecraft:stick"}, "minecraft:stick",
                                           "minecraft:string")
        with self.assertRaisesRegex(ValueError, "remaining"):
            craft.missing_ingredient_steps("demo", {0: "minecraft:string"}, "minecraft:saddle", "minecraft:string")

    def test_harness_barrier_cannot_be_an_ingredient_or_result(self):
        for grid, output in (({0: "minecraft:string", 1: craft.CRAFT_MARKER}, "minecraft:saddle"),
                             ({0: "minecraft:string", 1: "minecraft:leather"}, craft.CRAFT_MARKER)):
            with self.subTest(grid=grid, output=output):
                with self.assertRaisesRegex(ValueError, "harness marker"):
                    craft.missing_ingredient_steps("demo", grid, output, "minecraft:string")
