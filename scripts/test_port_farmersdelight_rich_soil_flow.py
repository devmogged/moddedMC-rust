"""Static complete-scan/cold checks for the held hydration fixture; no launch."""

import hashlib
from pathlib import Path
import struct
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario


FARMLAND = "farmersdelight:rich_soil_farmland"
STONE = "minecraft:stone"
AIR = "minecraft:air"
SOURCE = "minecraft:water[level=0]"
FLOW = "minecraft:water[level=1]"
BASE_Y, BASE_Z = 105, 1025
CONTROLS = (
    ("Flow", 1025, 0, 7),
    ("Source", 1041, 0, 7),
    ("Dry", 1057, 7, 0),
)
PHASES = ("Before", "After", "Cold")


def location(x, y, z):
    return f"{x} {y} {z}"


def block(x, y, z, state):
    return f"if block {location(x, y, z)} {state}"


def loaded(x, y, z):
    return f"if loaded {location(x, y, z)}"


def selected_state(control, phase, dx, dy, dz):
    name, _, initial, final = control
    if (dx, dy, dz) == (0, 0, 0):
        return f"{FARMLAND}[moisture={initial if phase == 'Before' else final}]"
    if (dx, dy, dz) == (0, 1, 0):
        return AIR
    if (dx, dy, dz) == (4, 0, 0):
        if name == "Flow":
            return FLOW
        if name == "Source":
            return SOURCE
    return STONE


def row_conditions(control, phase, dy, dz):
    _, center, _, _ = control
    y, z = BASE_Y + dy, BASE_Z + dz
    clauses = [loaded(center - 4, y, z), loaded(center + 4, y, z)]
    for dx in range(-4, 5):
        clauses.append(block(center + dx, y, z, selected_state(control, phase, dx, dy, dz)))
    return " ".join(clauses)


def boundary_conditions(control):
    name, center, _, _ = control
    cells = (
        (center, 104, 1025, STONE),
        (center, 107, 1025, STONE),
        (center + 5, 105, 1025, SOURCE if name == "Flow" else STONE),
        (center + 6, 105, 1025, STONE),
        (center + 5, 104, 1025, STONE),
        (center + 5, 106, 1025, STONE),
        (center + 5, 105, 1024, STONE),
        (center + 5, 105, 1026, STONE),
        (center + 4, 104, 1025, STONE),
    )
    return " ".join(
        f"{loaded(x, y, z)} {block(x, y, z, state)}" for x, y, z, state in cells
    )


class FarmlandHydrationFixtureTest(unittest.TestCase):
    def steps(self):
        path = fast_scenario.ROOT / "tests/scenarios/farmersdelight-rich-soil-flowing-water.txt"
        steps, _ = fast_scenario.read_strict_scenario(path)
        return steps

    def assertion(self, step):
        verb, arg = step.split(None, 1)
        _, _, command, _, compiled = fast_scenario.parse_assertion(verb, arg)
        self.assertEqual(len(compiled), 1)
        return command, compiled[0]

    def matches(self, regex, positive, *negative):
        self.assertIsNotNone(regex.search(positive), positive)
        for value in negative:
            self.assertIsNone(regex.search(value), value)

    def marker(self, step, name, clauses):
        command, regex = self.assertion(step)
        full = "FD5762" + name
        self.assertEqual(command, f"execute {clauses} run say {full}")
        self.matches(
            regex, f"[Server] {full}", f"[Server] x{full}",
            f"[Server] {full.lower()}", f"[Server] {full} suffix",
        )

    def matrix(self, steps, start, phase):
        positions = set()
        index = start
        for control in CONTROLS:
            name, center, _, _ = control
            self.marker(steps[index], f"{phase}{name}Boundary", boundary_conditions(control))
            index += 1
            local = set()
            for dy in (0, 1):
                for dz in range(-4, 5):
                    self.marker(
                        steps[index], f"{phase}{name}Y{dy}Z{dz + 4}",
                        row_conditions(control, phase, dy, dz),
                    )
                    index += 1
                    local.update((center + dx, BASE_Y + dy, BASE_Z + dz) for dx in range(-4, 5))
            self.assertEqual(len(local), 162)
            # The source for the flow discriminator is explicitly outside
            # this complete scan, while its flowing cell is inside.
            self.assertNotIn((center + 5, BASE_Y, BASE_Z), local)
            self.assertIn((center + 4, BASE_Y, BASE_Z), local)
            self.assertFalse(positions & local)
            positions.update(local)
        self.assertEqual(len(positions), 486)
        self.assertEqual(index, start + 57)
        return index

    def rule_ack(self, steps, i, name, value):
        self.assertEqual(steps[i], f"cmd gamerule minecraft:{name} {value}")
        command, pattern = self.assertion(steps[i + 1])
        self.assertIsNone(command)
        self.matches(
            pattern, f"Game rule {name} is now set to {value}",
            f"Game rule {name} is now set to other", f"Game rule other is now set to {value}",
        )

    def rule_query(self, step, name, value):
        command, pattern = self.assertion(step)
        self.assertEqual(command, f"gamerule minecraft:{name}")
        self.matches(
            pattern, f"Game rule {name} is currently set to {value}",
            f"Game rule {name} is currently set to other",
            f"Game rule other is currently set to {value}",
        )

    def identity(self, step):
        digest = bytearray(hashlib.md5(b"OfflinePlayer:tester", usedforsecurity=False).digest())
        digest[6] = (digest[6] & 0x0f) | 0x30
        digest[8] = (digest[8] & 0x3f) | 0x80
        ints = struct.unpack(">4i", digest)
        self.assertEqual(ints, (-578668020, -1186318689, -1395204654, -2015160306))
        command, regex = self.assertion(step)
        self.assertEqual(command, "data get entity tester UUID")
        self.matches(
            regex, "tester has the following entity data: [I; " + ", ".join(map(str, ints)) + "]",
            "tester has the following entity data: [I; 0, 0, 0, 0]",
        )

    def test_complete_source_flow_dry_scan_and_observed_moisture_transition(self):
        steps = self.steps()
        self.assertEqual(steps[0], r"mods target\mods\farmersdelight.mmc")
        self.assertEqual(steps[1], "start")
        for index, (name, value) in enumerate((
            ("spawn_mobs", "false"), ("random_tick_speed", "0"),
            ("advance_weather", "false"), ("water_source_conversion", "false"),
        )):
            self.rule_ack(steps, 3 + index * 2, name, value)
        self.assertEqual(steps[11], "cmd weather clear 10000t")
        command, regex = self.assertion(steps[12])
        self.assertIsNone(command)
        self.matches(regex, "Set the weather to clear", "Set the weather to rain")
        self.assertEqual(steps[13], "cmd forceload add 1021 1021 1063 1029")

        setup = []
        for _, center, initial, _ in CONTROLS:
            setup.extend([
                f"cmd fill {center - 4} 104 1021 {center + 6} 107 1029 {STONE}",
                f"cmd setblock {center} 106 1025 {AIR}",
                f"cmd setblock {center} 105 1025 {FARMLAND}[moisture={initial}]",
            ])
        setup.extend([
            f"cmd setblock 1029 105 1025 {AIR}",
            f"cmd setblock 1030 105 1025 {SOURCE}",
            f"cmd setblock 1045 105 1025 {SOURCE}",
        ])
        self.assertEqual([s for s in steps if s.startswith(("cmd fill ", "cmd setblock "))], setup)
        self.assertEqual([s for s in steps if s.startswith("botstart ")], ["botstart tester"] * 2)
        self.assertEqual([s for s in steps if s.startswith("cmd tp ")], ["cmd tp tester 1041.5 108 1025.5"])
        observer = next(i for i, s in enumerate(steps) if s.endswith("run say FD5762ObserverReady"))
        self.marker(steps[observer], "ObserverReady", "positioned 1041.5 108 1025.5 if entity @a[name=tester,distance=..0.25]")
        self.identity(steps[observer + 1])
        self.marker(
            steps[observer + 2], "FlowEstablished",
            f"{loaded(1029, 105, 1025)} {block(1029, 105, 1025, FLOW)} "
            f"{loaded(1030, 105, 1025)} {block(1030, 105, 1025, SOURCE)}",
        )

        before_end = self.matrix(steps, observer + 3, "Before")
        self.rule_ack(steps, before_end, "random_tick_speed", "4096")
        self.assertEqual(steps[before_end + 2], "cmd tick sprint 320")
        self.assertEqual(steps[before_end + 3], r"await 240 commands\.tick\.sprint\.report")
        self.rule_ack(steps, before_end + 4, "random_tick_speed", "0")
        self.rule_query(steps[before_end + 6], "advance_weather", "false")
        self.rule_query(steps[before_end + 7], "water_source_conversion", "false")
        after_end = self.matrix(steps, before_end + 8, "After")
        self.identity(steps[after_end])
        self.assertEqual(steps[after_end + 1], "cmd save-all flush")
        self.assertEqual([s for s in steps if s.startswith("cmd tick sprint ")], ["cmd tick sprint 320"])
        self.assertEqual([s for s in steps if s.startswith("cmd weather ")], ["cmd weather clear 10000t"])
        self.assertFalse(any(s.startswith(("cmd item replace ", "cmd give ", "bot use ")) for s in steps))

    def test_cold_geometry_moisture_and_saved_rule_witnesses_without_mutation(self):
        steps = self.steps()
        lifecycle = [(i, s) for i, s in enumerate(steps) if s in ("start", "stop")]
        self.assertEqual([s for _, s in lifecycle], ["start", "stop", "start", "stop"])
        _, stop, cold, end = [i for i, _ in lifecycle]
        self.assertEqual(steps.count("cmd save-all flush"), 1)
        self.assertEqual(steps[stop - 3], "cmd save-all flush")
        _, pattern = self.assertion(steps[stop - 2])
        self.matches(pattern, "Saved the game", "saved the game", "Saved the game later")
        self.assertEqual(steps[stop - 1], "bot quit")
        self.assertEqual(steps[stop + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
        self.assertEqual(cold, stop + 2)
        self.assertEqual(steps[cold + 1], "cmd forceload add 1021 1021 1063 1029")
        self.assertEqual(steps[cold + 2], "botstart tester")
        for index, (name, value) in enumerate((
            ("random_tick_speed", "0"), ("advance_weather", "false"), ("water_source_conversion", "false"),
        )):
            self.rule_query(steps[cold + 4 + index], name, value)
        self.identity(steps[cold + 7])
        cold_end = self.matrix(steps, cold + 8, "Cold")
        self.assertEqual(end, cold_end + 1)
        self.assertEqual(steps[cold_end], "bot quit")
        self.assertEqual([s for s in steps[cold + 1:end] if s.startswith("cmd ")],
                         ["cmd forceload add 1021 1021 1063 1029"])
        self.assertEqual(steps[end + 1], r"expect ^\[scenario\] normal-stop exit-code=0$")
        self.assertEqual(steps[end + 2], r"reject-log (?i)panicked|trapped|failed to register|invalid definition|\[bot\] error")
        self.assertEqual(steps[end + 3], r"reject-log (?-i:Failed to save|Failed to flush|Failed to write chunk|Failed to write region)")
        self.assertEqual(len(steps), end + 4)
        self.assertEqual(fast_scenario._trailing_reject_start(steps), end + 2)
        for index in (stop + 1, end + 1):
            _, receipt = self.assertion(steps[index])
            self.matches(receipt, "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=1")
        _, error = self.assertion(steps[end + 3])
        for text in ("Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region"):
            self.assertIsNotNone(error.search("WARN " + text + " details"))
        self.assertIsNone(error.search("[scenario] normal-stop exit-code=0"))


if __name__ == "__main__":
    unittest.main()
