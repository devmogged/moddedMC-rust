import unittest

from port_board import TYPE, case_for, board_steps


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
        self.assertGreater(case["rolls"], 1)
        self.assertEqual([p["id"] for p in case["products"]], ["example:seeds", "example:dye"])
        script = "\n".join(board_steps([case]))
        self.assertIn("Found 2 matching item && clear crafter example:seeds 0", script)
