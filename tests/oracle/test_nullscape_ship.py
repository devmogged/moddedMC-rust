"""Offline controls for the Nullscape crashed-ship fixture."""
from copy import deepcopy
from pathlib import Path
from unittest import TestCase, main
from unittest.mock import patch

import nullscape_ship as ship


class NullscapeShipTests(TestCase):
    def test_compact_java_hull_states_only_expand_known_defaults(self):
        name = "minecraft:purpur_stairs"
        self.assertEqual(ship.hull_state((name, ())), (name, (
            ("facing", "north"), ("half", "bottom"), ("shape", "straight"), ("waterlogged", "false"))))
        self.assertEqual(ship.hull_state(("minecraft:purpur_pillar", ())),
                         ("minecraft:purpur_pillar", (("axis", "y"),)))
        for value in [(name, (("facing", "east"),)), ("minecraft:stone", ()),
                      ("minecraft:purpur_pillar", (("axis", "x"),))]:
            self.assertEqual(ship.hull_state(value), value)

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
        placed = deepcopy(frame) | {"Pos": [-0.5, 4.03125, 5.5], "Rotation": [0, -90]}
        ship.check_loot(children, [actual], [placed])
        ship.check_loot(children, [actual], [placed | {"Rotation": [360, -90]}])
        # The old native frame kept the rotated template yaw. It must not
        # qualify just because its item, location and visible item turns match.
        for rotation in ([180, -90], [-180, -90], [0, 90], [0, 0]):
            with self.subTest(rotation=rotation), self.assertRaisesRegex(ValueError, "frame rotation"):
                ship.check_loot(children, [actual], [placed | {"Rotation": rotation}])
        for frames in ([], [placed, placed], [placed | {"Item": {}}], [placed | {"ItemRotation": 2}],
                       [placed | {"Pos": [0.5, 4.03125, 5.5]}], [placed | {"Facing": 0}]):
            with self.assertRaises(ValueError):
                ship.check_loot(children, [actual], frames)
        actual["Items"][0]["Slot"] = 1
        with self.assertRaises(ValueError):
            ship.check_loot(children, [actual], [placed])

    def test_java_start_requires_the_same_hull_and_both_children(self):
        pieces = [
            ("side_down", "CLOCKWISE_90", (1, 2, 3, 8, 9, 10)),
            ("loot/elytra", "CLOCKWISE_180", (2, 3, 4, 2, 4, 4)),
            ("loot/brewing_stand_1", "CLOCKWISE_180", (3, 3, 4, 3, 4, 4)),
        ]
        coords = (211, -87)
        start = {"id": ship.SHIP, "ChunkX": 211, "ChunkZ": -87, "Children": [
            {"id": "minecraft:jigsaw", "rotation": turn, "BB": box,
             "pool_element": {"location": ship.SHIP + "/" + name}}
            for name, turn, box in pieces]}
        bounds = [pieces[0][2] + tuple(value for piece in pieces for value in piece[2])]
        ship.check_java_start(start, coords, bounds)
        del start["id"]
        ship.check_java_start(start, coords, bounds)
        with self.assertRaises(ValueError):
            ship.check_java_start(start | {"id": "minecraft:end_city"}, coords, bounds)
        ship.check_java_start(None, coords, [])
        for bad, boxes in [(None, bounds), (start, []), (start | {"ChunkX": 212}, bounds),
                           (start | {"Children": start["Children"][:-1]}, bounds)]:
            with self.assertRaises(ValueError):
                ship.check_java_start(bad, coords, boxes)
        start["Children"][-1]["pool_element"]["location"] = ship.SHIP + "/loot/empty"
        with self.assertRaises(ValueError):
            ship.check_java_start(start, coords, bounds)

    def test_ship_pair_checks_world_identity_and_jar_before_comparing_probes(self):
        left, right = Path("native"), Path("java")
        with patch.object(ship.saved, "check_matching_worlds") as identity, \
                patch.object(ship.saved, "check_jar") as jar, \
                patch.object(ship.terrain, "pinned_pack", return_value={}), \
                patch.object(ship.terrain, "read_run", side_effect=[{"far_frame": 1}, {"far_frame": 0}]):
            with self.assertRaisesRegex(ValueError, "differing probes"):
                ship.check(left, right)
            identity.assert_called_once_with(left, right)
            jar.assert_called_once_with(right)

    def test_missing_positive_observation_is_not_an_empty_control(self):
        values = {site + suffix: 0 for site in ship.SITES for suffix in ("_frame", "_restart_frame")}
        with patch.object(ship.saved, "saved_identity"), \
                patch.object(ship.terrain, "pinned_pack", return_value={}), \
                patch.object(ship.terrain, "read_run", return_value=values), \
                patch.object(ship, "SITES", {"far": (211, -87)}):
            with self.assertRaisesRegex(ValueError, "wrong frame count"):
                ship.check(None)


if __name__ == "__main__":
    main()
