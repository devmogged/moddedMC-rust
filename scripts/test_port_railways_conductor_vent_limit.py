"""Opt-in vent startup fixture checks; do not start a server or bot."""
from pathlib import Path
import tomllib
import unittest

import fast_scenario


ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/railways-conductor-vent-limit"
SCENE = FIXTURE / "scene.txt"
ORIGINAL = ROOT / "tests/scenarios/railways-conductor-vent.txt"
USE = "bot use 2309 100 2317 south"
ACK = r"await 10 ^\[bot\] block ack "
START = r"\[2309\.5d, 100d, 2319\.5d\]"
EXIT = r"\[2311\.5d, 100d, 2316\.5d\]"
UUID = r"await-cmd 8 entity data: \[I; -?\d+, -?\d+, -?\d+, -?\d+\]$ && data get entity tester UUID"
MATERIAL = 'await-cmd 8 block data: "minecraft:polished_andesite"$ && data get block 2309 100 2317 Material.Name'
CAP_INVENTORY = r"await-cmd 8 entity data: \[\{.*VentProof: 41.*\}\]$ && data get entity tester Inventory"
RETURN_INVENTORY = r"await-cmd 8 entity data: \[\{.*VentProof: 31.*\}\]$ && data get entity tester Inventory"
STOP_GUARD = "reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)"


class RailwaysVentStartupFixtureTest(unittest.TestCase):
    def test_exact_config_paths_and_existing_route(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        original, _ = fast_scenario.read_strict_scenario(ORIGINAL)
        for name, limit in (("limit-one.toml", 1), ("limit-two.toml", 2)):
            self.assertEqual(tomllib.loads((FIXTURE / name).read_text(encoding="utf-8")),
                             {"conductors": {"maxConductorVentLength": limit}})
        config_steps = [line for line in steps if line.startswith(("config-file ", "config-update "))]
        self.assertEqual(config_steps, [
            "config-file limit-one.toml railways-server.toml",
            "config-update limit-two.toml railways-server.toml",
        ])
        geometry = ("cmd fill ", "cmd setblock ", "cmd tp tester ")
        self.assertEqual([line for line in steps if line.startswith(geometry)],
                         [line for line in original if line.startswith(geometry)])
        self.assertEqual(steps.count(USE), 5)
        uses = [i for i, line in enumerate(steps) if line == USE]
        acknowledgements = [line for line in steps if line.startswith(ACK)]
        self.assertEqual(acknowledgements, [ACK + n + "$" for n in ("1", "2", "3", "1", "2")])
        for i, ack in zip(uses[:3], acknowledgements[:3]):
            self.assertEqual(steps[i + 1], ack)
        self.assertEqual(steps[uses[3] + 1:uses[3] + 3], [
            r"await 10 \[bot\] teleported to .*2311\.5.*2316\.5",
            acknowledgements[3],
        ])
        self.assertEqual(steps[uses[4] + 1], acknowledgements[4])

        boots = [i for i, line in enumerate(steps) if line == "start"]
        stops = [i for i, line in enumerate(steps) if line == "stop"]
        self.assertEqual(len(boots), 2)
        self.assertEqual(len(stops), 2)
        self.assertLess(steps.index(config_steps[0]), boots[0])
        self.assertLess(uses[1], steps.index(config_steps[1]))
        self.assertLess(steps.index(config_steps[1]), uses[2])
        self.assertLess(uses[2], stops[0])
        self.assertLess(stops[0], boots[1])
        self.assertLess(boots[1], uses[3])
        self.assertFalse(any(line.startswith(("cmd item replace ", "cmd tp ", "cmd fill ",
                                              "cmd setblock ", "config-update "))
                             for line in steps[boots[1]:uses[3]]))
        for stop in stops:
            self.assertEqual(steps[stop - 3:stop + 2], [
                "cmd save-all flush", "await 15 Saved the game", "bot quit", "stop", STOP_GUARD,
            ])
        self.assertTrue(steps[-1].startswith("reject-log (?i)panicked"))

    def test_actor_payment_and_restoration_controls_are_ordered(self):
        steps, _ = fast_scenario.read_strict_scenario(SCENE)
        names = (
            "VENT_LIMIT_READY", "VENT_LIMIT_ONE_REFUSED", "VENT_LIMIT_UPDATE_REFUSED",
            "VENT_LIMIT_COLD_READY", "VENT_LIMIT_TWO_ACCEPTED",
        )
        markers = [i for i, line in enumerate(steps) if "run say VENT_LIMIT_" in line]
        self.assertEqual([steps[i].rsplit("run say ", 1)[1] for i in markers], list(names))
        for i, name in zip(markers, names):
            accepted = name == "VENT_LIMIT_TWO_ACCEPTED"
            position = EXIT if accepted else START
            coords = "x=2311.5,y=100,z=2316.5" if accepted else "x=2309.5,y=100,z=2319.5"
            self.assertIn("@a[name=tester," + coords + ",distance=..0.1]", steps[i])
            self.assertIn('Slot:103b,id:"railways:blue_conductor_cap",count:1', steps[i])
            self.assertIn('{"minecraft:custom_data":{VentProof:41}}', steps[i])
            self.assertIn('unless data entity tester Inventory[{id:"minecraft:polished_andesite"}]', steps[i])
            self.assertEqual(steps[i + 1:i + 5], [
                "await-cmd 8 entity data: " + position + "$ && data get entity tester Pos", UUID, MATERIAL, CAP_INVENTORY,
            ])
        uses = [i for i, line in enumerate(steps) if line == USE]
        self.assertLess(markers[0], uses[1])
        self.assertEqual(markers[1], uses[1] + 2)
        self.assertLess(markers[1] + 4, steps.index("config-update limit-two.toml railways-server.toml"))
        self.assertEqual(markers[2], uses[2] + 2)
        self.assertLess(markers[3], uses[3])
        self.assertEqual(markers[4], uses[3] + 3)
        self.assertIn('Slot:0b,id:"minecraft:polished_andesite",count:1,components:{"minecraft:custom_data":{VentProof:31}}',
                      steps[uses[0] - 1])
        self.assertEqual(steps[uses[0] + 3],
                         "await-cmd 8 No items were found && clear tester minecraft:polished_andesite 0")
        self.assertIn("unless data entity tester Inventory[{Slot:1b}]", steps[uses[4] - 1])
        self.assertEqual(steps[uses[4] + 2],
                         "await-cmd 8 Found 1 matching item && clear tester minecraft:polished_andesite 0")
        self.assertIn('Slot:1b,id:"minecraft:polished_andesite",count:1,components:{"minecraft:custom_data":{VentProof:31}}',
                      steps[uses[4] + 3])
        self.assertIn('Slot:0b,id:"create:wrench",count:1', steps[uses[4] + 3])
        self.assertIn("unless data block 2309 100 2317 Material", steps[uses[4] + 3])
        self.assertEqual(steps[uses[4] + 4], RETURN_INVENTORY)
        self.assertEqual(steps.count(CAP_INVENTORY), len(names))
        self.assertEqual(steps.count(RETURN_INVENTORY), 1)
        self.assertEqual(steps.count(UUID), len(names))


if __name__ == "__main__":
    unittest.main()
