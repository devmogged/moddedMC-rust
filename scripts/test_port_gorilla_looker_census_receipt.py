"""Synthetic-only Gorilla census receipt controls; never launch a game."""
from pathlib import Path
import runpy
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "tests/fixtures/alexs-mobs-gorilla-looker-census"
CHECK = runpy.run_path(str(FIXTURE / "verify.py"))
verify_fixture = CHECK["verify_fixture"]
verify_all = CHECK["verify_all"]
InvalidFixture = CHECK["InvalidFixture"]
SelectionMismatch = CHECK["SelectionMismatch"]
SCENES = {
    "BASELINE": ROOT / "tests/scenarios/alexs-mobs-gorilla-looker-baseline.txt",
    "CROWD": ROOT / "tests/scenarios/alexs-mobs-gorilla-looker-crowd.txt",
    "NEGATIVE": ROOT / "tests/scenarios/alexs-mobs-gorilla-looker-negative.txt",
}
UUIDS = {
    "NEAR": (-2147483648, 16909060, -5, 9),
    "FAR": (6, -1234567, 8, 9),
    "SPECTATOR": (15, 16, 17, -18),
    "LOOKAWAY": (19, 20, 21, 22),
}
ACTOR = (100, -101, 102, -103)
DELAY = (137).to_bytes(8, "little", signed=True)
DEFAULT = object()


def raw_byte_array(value):
    return "[B; " + ", ".join(f"{item if item < 128 else item - 256}b" for item in value) + "]"


def raw_uuid(value):
    return "[I; " + ", ".join(str(item) for item in value) + "]"


def uuid_bytes(name):
    return b"".join(item.to_bytes(4, "big", signed=True) for item in UUIDS[name])


def datum(value):
    return "tester has the following entity data: " + value


def synthetic_log(case, sha="A" * 64, selected=DEFAULT):
    if selected is DEFAULT:
        selected = None if case == "NEGATIVE" else "NEAR"
    prefix = "[Server] GM_"

    def boot(number):
        return [f"[mods] SHA256 {sha} alexs-mobs.mmc",
                f"[scenario] packaged-assets-only=1 boot={number}",
                f"12:0{number}:00 INFO Started server; took 2s"]

    def clock(nonce, game_time):
        return f"Completed overworld game time {nonce}: {game_time} tick(s)"

    def census(stage):
        counts = ["Test passed. Count: 257", "Test passed. Count: 257", "Test passed. Count: 258", "Test passed. Count: 4"] \
            if case == "CROWD" else ["Test passed", "Test passed. Count: 1", "Test passed. Count: 4"]
        return [prefix + f"CROWD_{stage}_BEGIN", *counts, prefix + f"CROWD_{stage}_END"]

    def players(stage):
        lines = []
        for name, (position, yaw, pitch, mode) in CHECK["PLAYERS"].items():
            if case == "NEGATIVE":
                yaw = {"NEAR": 0.0, "FAR": -90.0}.get(name, yaw)
            pos = "[" + ", ".join(f"{value:g}d" for value in position) + "]"
            rot = f"[{yaw:g}f, {pitch:g}f]"
            lines.extend([prefix + f"{stage}_{name}_BEGIN", datum(raw_uuid(UUIDS[name])),
                          datum(pos), datum(rot), datum(str(mode)), prefix + f"{stage}_{name}_END"])
        return lines

    def choice(stage):
        if selected is None:
            return [prefix + stage + "_BEGIN", prefix + stage + "_ABSENT", prefix + stage + "_END"]
        return [prefix + stage + "_BEGIN", prefix + stage + "_PRESENT",
                datum(raw_byte_array(uuid_bytes(selected))), prefix + stage + "_END"]

    lines = [
        *boot(1), prefix + case + "_READY",
        prefix + "WARM_BEGIN", clock(701, 100), clock(702, 102), prefix + "WARM_END",
        *census("PRE"),
        prefix + "ACTOR_BEGIN", datum(raw_uuid(ACTOR)), datum("[1028.5d, 105d, 1028.5d]"),
        datum("0"), datum("1b"), datum("1b"), datum("[B; 1b]"), prefix + "ACTOR_END",
        *players("PRE"), prefix + "RAYS_CLEAR",
        prefix + "SCAN_ACTOR_BEGIN", datum("[1028.5d, 105d, 1028.5d]"), datum("[B; 1b]"),
        datum("1b"), prefix + "SCAN_ACTOR_END",
        prefix + "SCAN_BEGIN", clock(703, 102), clock(704, 104), datum(raw_byte_array(DELAY)),
        prefix + "SCAN_END", *choice("CHOICE"), *players("POST"), *census("POST"),
        "Saved the game",
        *boot(2), prefix + "COLD_BEGIN", clock(705, 104), datum(raw_uuid(ACTOR)),
        datum(raw_uuid(UUIDS["NEAR"])), datum(raw_byte_array(DELAY)), datum("[B; 1b]"),
        *choice("COLD_CHOICE"), clock(706, 104), prefix + "COLD_END",
    ]
    return "\n".join(lines)


class GorillaLookerCensusReceipt(unittest.TestCase):
    def test_valid_baseline_crowd_and_no_eligible_geometry(self):
        for case in SCENES:
            evidence = verify_fixture(synthetic_log(case), case)
            self.assertEqual(evidence.package, "a" * 64)
            self.assertEqual(evidence.chosen, None if case == "NEGATIVE" else uuid_bytes("NEAR"))
            self.assertEqual(evidence.chosen, evidence.expected)
        self.assertEqual(CHECK["parse_uuid"](raw_uuid(UUIDS["NEAR"])), uuid_bytes("NEAR"))
        self.assertEqual(CHECK["parse_bytes"](raw_byte_array(DELAY), 8), DELAY)

    def test_invalid_fixture_is_not_a_selection_mismatch(self):
        log = synthetic_log("CROWD")
        examples = [
            log.replace("Test passed. Count: 257", "Test passed. Count: 256", 1),
            log.replace("Test passed. Count: 258", "Test passed. Count: 259", 1),
            log.replace(datum("[B; 1b]"), datum("[B; 0b]"), 1),
            log.replace(datum(raw_byte_array(DELAY)), datum(raw_byte_array(bytes(8))), 1),
            log.replace("Completed overworld game time 704: 104", "Completed overworld game time 704: 105", 1),
            log.replace(datum("[180f, 0f]"), datum("[0f, 0f]"), 1),
            log.replace(datum("3") + "\n[Server] GM_PRE_SPECTATOR_END",
                        datum("0") + "\n[Server] GM_PRE_SPECTATOR_END", 1),
            log.replace("[Server] GM_RAYS_CLEAR\n", "", 1),
            log.replace("[Server] GM_CHOICE_PRESENT", "[Server] GM_CHOICE_PRESENT\n[Server] GM_CHOICE_ABSENT", 1),
            log.replace(datum(raw_byte_array(uuid_bytes("NEAR"))), datum("[B; 1b]"), 1),
            log.replace("Saved the game\n", "", 1),
            log.replace("boot=2", "boot=1", 1),
            log + "\n[bot] error: fixture did not finish",
        ]
        for bad in examples:
            with self.subTest(bad=bad), self.assertRaises(InvalidFixture):
                verify_fixture(bad, "CROWD")
        cold = synthetic_log("BASELINE")
        self.assertRaises(InvalidFixture, verify_fixture,
                          cold.replace(datum(raw_uuid(ACTOR)) + "\n" + datum(raw_uuid(UUIDS["NEAR"])),
                                       datum(raw_uuid((1, 2, 3, 4))) + "\n" + datum(raw_uuid(UUIDS["NEAR"])), 1),
                          "BASELINE")

    def test_distinct_candidate_and_legacy_crowd_expectations(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            runs = {case: root / case for case in SCENES}
            for case, run in runs.items():
                run.mkdir()
                (run / "scenario.log").write_text(synthetic_log(case), encoding="utf-8")
            baseline, crowd, negative = (runs[case] for case in SCENES)
            self.assertEqual(verify_all(baseline, crowd, negative), "a" * 64)
            with self.assertRaises(InvalidFixture):
                verify_all(baseline, baseline, negative)
            with self.assertRaises(SelectionMismatch):
                verify_all(baseline, crowd, negative, legacy_crowd=True)
            (crowd / "scenario.log").write_text(synthetic_log("CROWD", selected=None), encoding="utf-8")
            self.assertEqual(verify_all(baseline, crowd, negative, legacy_crowd=True), "a" * 64)
            with self.assertRaises(SelectionMismatch):
                verify_all(baseline, crowd, negative)
            for name in ("FAR", "SPECTATOR", "LOOKAWAY"):
                (crowd / "scenario.log").write_text(synthetic_log("CROWD", selected=name), encoding="utf-8")
                with self.assertRaises(SelectionMismatch):
                    verify_all(baseline, crowd, negative)
            (crowd / "scenario.log").write_text(synthetic_log("CROWD", sha="B" * 64), encoding="utf-8")
            with self.assertRaisesRegex(InvalidFixture, "same matched package"):
                verify_all(baseline, crowd, negative)

    def test_authored_validity_controls_and_no_seeded_observation(self):
        for case, path in SCENES.items():
            lines = path.read_text(encoding="utf-8").splitlines()
            self.assertEqual(lines.count("start"), 1)
            self.assertEqual(lines.count("start frozen"), 1)
            self.assertEqual(lines.count("stop"), 2)
            self.assertEqual(lines.count("bot quit"), 5)
            self.assertEqual(lines.count("cmd tick freeze"), 1)
            self.assertEqual(lines.count("cmd tick step 2t"), 2)
            self.assertFalse(any("tick unfreeze" in line for line in lines))
            self.assertEqual(len([line for line in lines if line.startswith("botstart ")]), 5)
            self.assertEqual(len([line for line in lines if "summon minecraft:chicken" in line]),
                             10 if case == "CROWD" else 0)
            self.assertEqual(len([line for line in lines if line.startswith("cmd execute as @e[tag=gm_crowd]")]),
                             8 if case == "CROWD" else 0)
            self.assertIn("cmd gamemode spectator spectator", lines)
            self.assertIn("cmd tp near 1028.5 105 1036.5 " + ("0" if case == "NEGATIVE" else "180") + " 0", lines)
            self.assertIn("cmd tp far 1040.5 105 1028.5 " + ("-90" if case == "NEGATIVE" else "90") + " 0", lines)
            self.assertTrue(any("GM_RAYS_CLEAR" in line and line.count("minecraft:air") == 30 for line in lines))
            self.assertTrue(any("GM_SCAN_BEGIN" in line and
                                'unless data entity @e[tag=gm_gorilla,limit=1] NoAI' in line and
                                'gorilla_looker_delay' in line and 'gorilla_looker_starer' in line
                                for line in lines))
            self.assertFalse(any("data merge entity" in line and
                                 ("looker_delay" in line or "looker_starer" in line) for line in lines))
            self.assertFalse(any(line.startswith("cmd kill") for line in lines))
            self.assertEqual(sum("run say GM_CHOICE_" in line for line in lines), 2)
            cold = lines.index("start frozen")
            self.assertFalse(any("tick step" in line or "data merge entity" in line or
                                 "alexsmobs gorilla " in line or "summon minecraft:" in line
                                 for line in lines[cold:]))
            for name in ("near", "far", "spectator", "lookaway"):
                for field in ("UUID", "Pos", "Rotation", "playerGameType"):
                    expected = 3 if name == "near" and field == "UUID" else 2
                    self.assertEqual(lines.count(f"cmd data get entity {name} {field}"), expected)


if __name__ == "__main__":
    unittest.main()
