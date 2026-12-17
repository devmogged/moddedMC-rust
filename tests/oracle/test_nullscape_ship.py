"""Offline controls for the Nullscape crashed-ship fixture."""
from copy import deepcopy
from unittest import TestCase, main
from unittest.mock import patch

import nullscape_ship as ship


class NullscapeShipTests(TestCase):
    def test_clockwise_facing_axis_and_pane_connections(self):
        def properties(fields):
            return dict(ship.clockwise({"Name": "test", "Properties": fields})[1])

        self.assertEqual(properties({"facing": "up"}), {"facing": "up"})
        self.assertEqual(properties({"facing": "west", "half": "top", "shape": "outer_left"}),
                         {"facing": "north", "half": "top", "shape": "outer_left"})
        self.assertEqual(properties({"axis": "x"}), {"axis": "z"})
        self.assertEqual(properties({"axis": "y"}), {"axis": "y"})
        self.assertEqual(properties({"west": "true", "north": "false"}),
                         {"north": "true", "east": "false"})

    def test_far_site_uses_both_child_draws(self):
        # Independent JDK Random + Collections.shuffle over the release pool order.
        rng = ship.seed.feature_random(211, -87)
        self.assertEqual((rng.bounded(4), rng.bounded(2)), (1, 1))
        self.assertEqual(ship.shuffled(("frame", "stand"), rng), ["frame", "stand"])
        self.assertEqual(ship.shuffled(("elytra", "empty"), rng)[0], "elytra")
        self.assertEqual(ship.shuffled(range(4), rng)[0], 2)
        self.assertEqual(ship.shuffled(("air", "empty", "potion"), rng)[0], "potion")
        self.assertEqual(ship.shuffled(range(4), rng)[0], 2)

    def test_frame_and_stand_are_unique_and_keep_their_items(self):
        potion = {"Slot": 0, "id": "test:potion", "components": {"key": "expected"}}
        stand = {"id": "test:stand", "BrewTime": 0, "Fuel": 0, "Items": [potion]}
        frame = {"id": "test:frame", "Facing": 1, "ItemRotation": 3, "Rotation": [0, -90],
                 "Item": {"id": "test:wings", "components": {"damage": 590}},
                 "Fixed": 0, "Invisible": 0, "ItemDropChance": 1.0}
        piece = {"entities": [{"pos": [0.5, 0.03125, 0.5], "nbt": frame}]}
        children = {"brewing_stand": ((-4, 3, 9), {}, {"nbt": stand}, 0),
                    "elytra": ((-1, 4, 5), piece, {}, 2)}
        actual = deepcopy(stand) | {"x": -4, "y": 3, "z": 9}
        placed = deepcopy(frame) | {"Pos": [-0.5, 4.03125, 5.5], "Rotation": [-180, -90]}
        ship.check_loot(children, [actual], [placed])
        for frames in ([], [placed, placed], [placed | {"Item": {}}], [placed | {"ItemRotation": 2}],
                       [placed | {"Pos": [0.5, 4.03125, 5.5]}], [placed | {"Rotation": [0, -90]}]):
            with self.assertRaises(ValueError):
                ship.check_loot(children, [actual], frames)
        actual["Items"][0]["Slot"] = 1
        with self.assertRaises(ValueError):
            ship.check_loot(children, [actual], [placed])

    def test_missing_positive_observation_is_not_an_empty_control(self):
        values = {site + suffix: 0 for site in ship.SITES for suffix in ("_frame", "_restart_frame")}
        with patch.object(ship.terrain, "pinned_pack", return_value={}), \
                patch.object(ship.terrain, "read_run", return_value=values), \
                patch.object(ship, "SITES", {"far": (211, -87)}):
            with self.assertRaisesRegex(ValueError, "wrong frame count"):
                ship.check(None)


if __name__ == "__main__":
    main()
