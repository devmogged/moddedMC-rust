import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

import port_jar

from port_board import TYPE, board_steps, case_for


def recipe(*, chance=0.5):
    return dict(
        type=TYPE,
        ingredients=[{"item": "example:herb"}],
        tool={"item": "minecraft:iron_axe"},
        result=[
            {"item": {"id": "example:seeds", "count": 2}},
            {"item": {"id": "example:dye", "count": 1}, "chance": chance},
        ],
    )


class BoardRandomTests(unittest.TestCase):
    def test_review_default_and_opt_in_sample_cover_the_same_released_shape(self):
        value = recipe()
        with self.assertRaisesRegex(ValueError, "chance cutting output"):
            case_for(value, {}, {})
        case = case_for(value, {}, {}, random_outputs=True) | {"path": "example/recipe/herb.json"}
        self.assertEqual(case["rolls"], 34)
        self.assertEqual([p["id"] for p in case["products"]], ["example:seeds", "example:dye"])
        script = "\n".join(board_steps([case]))
        self.assertIn("Found 2 matching item && clear crafter example:seeds 0", script)
        self.assertEqual(script.count("cmd clear crafter example:dye 1"), 34)
        self.assertEqual(script.count("execute unless data entity crafter Inventory[0]"), 34)
        self.assertEqual(script.count('Inventory[{id:"example:dye",count:1}]'), 34)
        self.assertEqual(script.count("This tool doesn't work"), 1)
        self.assertEqual(script.count("has the following entity data: 1$"), 34)
        self.assertIn("if score #cut0_1 port_board matches 1..33", script)
        self.assertNotIn("if score #cut0_1 port_board matches 1..34", script)
        self.assertLess(script.index("execute unless entity @e[type=minecraft:item"),
                        script.index('Inventory[{id:"example:dye",count:1}]'))
        self.assertLess(script.index('Inventory[{id:"example:dye",count:1}]'),
                        script.index("cmd clear crafter example:dye 1"))

    def test_unsupported_payout_shapes_stay_in_review(self):
        fixed, bonus = recipe()["result"]
        for value, reason in (
            (recipe(chance=True), "chance cutting output"),
            (recipe(chance=0), "chance cutting output"),
            (recipe(chance=0.01), "sample exceeds"),
            (recipe(chance=0.99), "sample exceeds"),
            (recipe() | {"result": [bonus]}, "guaranteed cutting output"),
            (recipe() | {"result": [fixed, bonus | {"item": {"id": "example:dye", "count": 2}}]},
             "multi-item cutting bonus"),
            (recipe() | {"result": [fixed, bonus | {"item": {"id": "example:herb"}}]}, "ambiguous"),
            (recipe() | {"result": [fixed, bonus | {"item": {"id": "example:seeds"}}]}, "distinct"),
        ):
            with self.subTest(value=value), self.assertRaisesRegex(ValueError, reason):
                case_for(value, {}, {}, random_outputs=True)
        with self.assertRaisesRegex(ValueError, "shared cutting input"):
            case_for(recipe(), {}, {("example:herb", "minecraft:iron_axe"): ["other/recipe/competing.json"]},
                     random_outputs=True)

    def test_budget_checked_before_printing_partial_scenario(self):
        large = case_for(recipe(chance=0.1), {}, {}, random_outputs=True)
        self.assertEqual(large["rolls"], 219)
        with self.assertRaisesRegex(ValueError, "narrow the selection"):
            next(board_steps([large] * 3))

    def test_deterministic_board_remains_one_paid_cut_without_counters(self):
        value = recipe()
        value["result"].pop()
        ordinary = case_for(value, {}, {})
        self.assertEqual(ordinary, case_for(value, {}, {}, random_outputs=True))
        self.assertNotIn("rolls", ordinary)
        script = "\n".join(board_steps([ordinary | {"path": "example/recipe/herb.json"}]))
        self.assertNotIn("scoreboard", script)
        self.assertIn("Found 2 matching item && clear crafter example:seeds 0", script)

    def test_cli_opt_in_is_test_only(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            archive, port, output = root / "release.jar", root / "example", root / "board.txt"
            wire = json.dumps(recipe()).encode()
            port.mkdir()
            manifest = port / "Cargo.toml"
            manifest.write_text('[package]\nname = "example"\n')
            with zipfile.ZipFile(archive, "w") as jar:
                jar.writestr("data/example/recipe/herb.json", wire)
            args = [str(archive), "--port", str(port), "--select", "example/recipe/*", "--recipe-type", TYPE,
                    "--board", str(output), "--json"]
            with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()) as error:
                self.assertEqual(port_jar.main(args), 2)
                self.assertIn("review chance cutting output", error.getvalue())
            self.assertFalse(output.exists())
            with redirect_stdout(io.StringIO()) as printed, redirect_stderr(io.StringIO()) as error:
                self.assertEqual(port_jar.main([*args, "--board-random"]), 0, error.getvalue())
            row, = json.loads(printed.getvalue())["boards"]
            self.assertEqual(row["rolls"], 34)
            self.assertEqual(row["products"][1]["chance"], 0.5)
            self.assertIn("cmd clear crafter example:dye 1", output.read_text())
            self.assertEqual(list(port.iterdir()), [manifest])
            with zipfile.ZipFile(archive) as jar:
                self.assertEqual(jar.read("data/example/recipe/herb.json"), wire)
            with redirect_stderr(io.StringIO()) as error, self.assertRaises(SystemExit):
                port_jar.main([str(archive), "--board-random"])
            self.assertIn("--board-random requires --board", error.getvalue())
