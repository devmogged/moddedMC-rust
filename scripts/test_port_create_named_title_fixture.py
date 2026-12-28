"""Validate the authored two-title train scenario without running the game."""

import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


class NamedTitleFixtureTests(unittest.TestCase):
    def test_strict_named_title_scene_has_two_ordered_boots_and_exact_rows(self):
        path = fast_scenario.ROOT / "tests" / "scenarios" / "create-train-named-title-wait.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        starts = [i for i, step in enumerate(steps) if step == "start"]
        stops = [i for i, step in enumerate(steps) if step == "stop"]
        self.assertEqual(2, len(starts))
        self.assertEqual(2, len(stops))
        self.assertLess(starts[0], stops[0])
        self.assertLess(stops[0], starts[1])
        self.assertLess(starts[1], stops[1])

        def title_rows(title, station):
            rows = []
            for index, step in enumerate(steps):
                if not step.startswith("await-cmd "):
                    continue
                _, _, command, patterns, compiled = fast_scenario.parse_assertion(
                    "await-cmd", step[len("await-cmd "):]
                )
                if command and command.startswith("traindisplay ") and title in patterns[0]:
                    self.assertIn(f'"destination":"{station}"', patterns[0])
                    self.assertEqual(1, len(patterns))
                    rows.append((index, compiled[0]))
            self.assertEqual(2, len(rows))
            return rows

        ore = title_rows("Local Service", "Ore West")
        depot = title_rows("Depot Express", "Depot North")
        rename_ore = steps.index("bot click create:mail_schedule/3/rename/Local Service")
        rename_depot = steps.index("bot click create:mail_schedule/7/rename/Depot Express")
        self.assertLess(rename_ore, rename_depot)
        self.assertLess(rename_depot, ore[0][0])
        self.assertLess(ore[0][0], ore[1][0])
        self.assertLess(ore[1][0], depot[0][0])
        self.assertLess(depot[0][0], stops[0])
        self.assertLess(starts[1], depot[1][0])
        self.assertLess(depot[1][0], stops[1])

        def empty_rows(command):
            return [
                i for i, step in enumerate(steps)
                if step.startswith("await-cmd ") and step.endswith(" && " + command)
                and r'"predictions":\[\]' in step
            ]

        ore_empty = empty_rows("traindisplay 2445 100 2450")
        depot_empty = empty_rows("traindisplay 2440 100 2450")
        self.assertEqual(1, len(ore_empty))
        self.assertEqual(3, len(depot_empty))
        self.assertLess(ore_empty[0], rename_ore)
        self.assertLess(depot_empty[0], rename_ore)
        self.assertLess(ore[0][0], depot_empty[1])
        wrong_signal = steps.index(
            "cmd setblock 2440 99 2450 minecraft:redstone_block", depot_empty[1]
        )
        correct_signal = steps.index(
            "cmd setblock 2445 99 2450 minecraft:redstone_block", wrong_signal
        )
        self.assertLess(depot_empty[1], wrong_signal)
        self.assertLess(wrong_signal, ore[1][0])
        self.assertLess(ore[1][0], correct_signal)
        self.assertLess(correct_signal, depot[0][0])
        self.assertLess(depot[1][0], depot_empty[2])
        reclaimed = steps.index("await 8 Reclaimed the Train Schedule", depot_empty[2])
        self.assertLess(depot_empty[2], reclaimed)
        self.assertTrue(any(
            step == "await-cmd 8 Found 1 matching item && clear tester create:schedule 0"
            for step in steps[reclaimed:stops[1]]
        ))

        for rows, station, title in (
            (ore, "Ore West", "Local Service"),
            (depot, "Depot North", "Depot Express"),
        ):
            def line(**changes):
                station_name = changes.pop("station", station)
                extra = changes.pop("extra", False)
                row = {"destination": station, "schedule_title": title, "ticks": 0,
                       "train_id": 1, "train_name": "Unnamed Train"}
                row.update(changes)
                record = {"observed": None, "predictions": [row] * (2 if extra else 1),
                          "present": None, "station": station_name}
                return "Train display: " + json.dumps(record, sort_keys=True, separators=(",", ":"))

            for _, pattern in rows:
                self.assertIsNotNone(pattern.search(line()))
                self.assertIsNone(pattern.search(line(schedule_title="Other Service")))
                self.assertIsNone(pattern.search(line(schedule_title=title.lower())))
                self.assertIsNone(pattern.search(line(destination="Other Station")))
                self.assertIsNone(pattern.search(line(destination=station.lower())))
                self.assertIsNone(pattern.search(line(ticks=1)))
                self.assertIsNone(pattern.search(line(train_id=2)))
                self.assertIsNone(pattern.search(line(train_name="Other Train")))
                self.assertIsNone(pattern.search(line(station="Other Station")))
                self.assertIsNone(pattern.search(line(station=station.lower())))
                self.assertIsNone(pattern.search(line(extra=True)))


if __name__ == "__main__":
    unittest.main()
