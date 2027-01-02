"""Synthetic second station and the checked-in Saints matrix (no art/JAR in Git)."""

import json
import tempfile
import tomllib
import unittest
import zipfile
from pathlib import Path

import port_machine_grids as grids
from port_jar import Release


TESTS = Path(__file__).resolve().parents[1] / "tests"
SHAPED = {
    "type": "fixture:press", "pattern": [" A", "BA"], "required_heat_level": 2, "processing_time": 1800,
    "key": {"A": {"item": "fixture:plate"}, "B": {"item": "minecraft:stick"}},
    "result": {"item": "fixture:bracket", "count": 2},
}
SINGLE = {
    "type": "fixture:fire", "ingredient": {"item": "fixture:ore"}, "result": {"id": "fixture:ingot"},
    "required_heat_level": 3, "processing_time": 300,
}
RECIPE = "data/fixture/recipes/bracket.json"
THERMAL = "fixture/device/thermal.json"
SOURCE = {
    RECIPE: SHAPED, "data/fixture/recipes/metal.json": SINGLE,
    "data/fixture/recipes/other.json": {"type": "fixture:not_a_grid"},
    "data/" + THERMAL: {
        "level_1": {"charge_capacity": 6, "processing_cost": 2},
        "level_2": {"charge_capacity": 10, "processing_cost": 3},
        "level_3": {"charge_capacity": 20, "processing_cost": 4},
    },
    "data/fixture/tags/items/warm.json": {"values": ["minecraft:coal"]},
    "data/fixture/tags/items/hot.json": {"values": ["minecraft:blaze_rod"]},
}


class MachineGridTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.jar = self.root / "fixture.jar"
        self.spec = self.root / "fixture.toml"
        self.archive()

    def archive(self, data=SOURCE):
        with zipfile.ZipFile(self.jar, "w") as jar:
            for path, value in data.items():
                jar.writestr(path, json.dumps(value))
        self.release = Release(self.jar)
        self.spec.write_text(f"""
name="second-grid"
mod="fixture"
sha256="{self.release.sha256}"
station="fixture:machine"
shaped="fixture:press"
single="fixture:fire"
thermal="{THERMAL}"
rows=4
cells=[1,2,3,10,11,12,19,20,21]
start=16
output=7
fuel=5
[tiers.level_2]
tag="fixture:warm"
item="minecraft:coal"
[tiers.level_3]
tag="fixture:hot"
item="minecraft:blaze_rod"
""", encoding="utf-8")
        self.profile = tomllib.loads(self.spec.read_text(encoding="utf-8"))

    def test_offset_grid_and_single_heat_run_through_native_slots_across_one_restart(self):
        body = grids.render(self.profile, self.release).decode()
        before, after = body.split("stop\nstart\n")
        self.assertNotIn("not_a_grid", body)
        self.assertIn("inventory-click 37 left\nbot inventory-click 2 left", before)
        self.assertIn("inventory-click 39 left\nbot inventory-click 10 left", before)
        self.assertEqual(2, before.count("inventory-click 45 left\nbot inventory-click 5 left\n"
                                         "await 30 \\[bot\\] did: inventory-click 5 left\n"
                                         "await-cmd 10 following block data:"))
        self.assertEqual(3, before.count("bot inventory-click 16 left\n"
                                         "await 10 \\[bot\\] did: inventory-click 16 left"))
        self.assertIn('id: "fixture:plate") && data get block 1025 120 1027 input[1]', before)
        self.assertIn('job{cost:3,minimum_charge:6,required_heat_level:2L,'
                      'result:{id:"fixture:bracket",count:2},ticks:1800}', before)
        self.assertIn('job{cost:4,minimum_charge:10,required_heat_level:3L,'
                      'result:{id:"fixture:ingot",count:1},ticks:300}', before)
        self.assertIn("inventory-click 7 left\nbot inventory-click 36 left", after)
        self.assertIn("inventory-click 7 left\nbot inventory-click 37 left", after)
        self.assertIn("following block data: 7$", after)
        self.assertIn("following block data: 16$", after)
        self.assertIn('Inventory[{Slot:9b,id:"fixture:bracket",count:2}]', after)
        self.assertIn('Inventory[{Slot:10b,id:"fixture:ingot",count:1}]', after)
        self.assertIn("unless data entity maker Inventory[3]", after)

    def test_ambiguous_or_extended_inputs_never_generate_partial_jobs(self):
        for change in (dict(required_heat_level=True), dict(processing_time=0), dict(processing_time=1.5),
                       dict(key={"A": {"tag": "fixture:unknown"}, "B": {"item": "fixture:stick"}}),
                       dict(key={"A": ["fixture:plate"], "B": {"item": "fixture:stick"}}),
                       dict(pattern=["C"]), dict(result={"item": "a:b", "count": False}),
                       dict(catalyst="a:b"), dict(byproducts=[]), dict(conditions=[]), dict(priority=10),
                       dict(result={"item": "a:b", "components": {}}),
                       dict(result={"item": "a:b\ncmd stop"})):
            with self.subTest(change=change):
                self.archive(dict(SOURCE, **{RECIPE: dict(SHAPED, **change)}))
                with self.assertRaises(ValueError):
                    grids.generate(self.jar, self.spec, self.root, True)
                self.assertFalse((self.root / "second-grid.txt").exists())

    def test_ambiguous_legacy_resource_duplicate_job_and_unverified_fuel_are_refused(self):
        other = "data/fixture/recipes/another.json"
        warm = "data/fixture/tags/items/warm.json"
        for change in ({other: SHAPED},
                       {other: dict(SHAPED, pattern=["A  ", "AB "])},
                       {other: dict(SHAPED, pattern=["   ", "  A", " BA"])},
                       {warm: {"values": ["minecraft:coal", "minecraft:blaze_rod"]}}, {RECIPE.replace("recipes/", "recipe/"): dict(SHAPED, priority=1)},
                       {warm: {"values": ["#fixture:any"]}}, {warm: {"values": ["minecraft:stick"]}},
                       {warm: {"values": ["minecraft:coal"], "replace": True}},
                       {"data/" + THERMAL: dict(SOURCE["data/" + THERMAL],
                                               level_2={"charge_capacity": 7, "processing_cost": 3})}):
            with self.subTest(change=change):
                self.archive({**SOURCE, **change})
                with self.assertRaises(ValueError):
                    grids.render(self.profile, self.release)

    def test_profile_has_no_free_form_commands_or_overlapping_slots(self):
        for change in (dict(station="fixture:grid\nstop"), dict(name="../other"), dict(sha256="0" * 64),
                       dict(output=1), dict(output=36), dict(cells=[0] * 9), dict(start=True),
                       dict(rows=1), dict(mod="../bad"), dict(name="con"), dict(extra="cmd"), dict(shaped="fixture:fire"),
                       dict(thermal=123), dict(tiers={"level_2": self.profile["tiers"]["level_2"]})):
            with self.subTest(change=change), self.assertRaises(ValueError):
                grids.render(dict(self.profile, **change), self.release)

    def test_replay_is_deterministic_and_never_overwrites_manual_changes(self):
        path = self.root / "second-grid.txt"
        self.assertTrue(grids.generate(self.jar, self.spec, self.root, False))
        self.assertFalse(path.exists())
        self.assertTrue(grids.generate(self.jar, self.spec, self.root, True))
        self.assertFalse(grids.generate(self.jar, self.spec, self.root, False))
        path.write_bytes(path.read_bytes().replace(b"\n", b"\r\n"))
        self.assertFalse(grids.generate(self.jar, self.spec, self.root, False))
        path.write_bytes(path.read_bytes() + b"# manual\n")
        with self.assertRaisesRegex(ValueError, "manual"):
            grids.generate(self.jar, self.spec, self.root, True)
        self.assertTrue(path.read_bytes().endswith(b"# manual\n"))

    def test_only_world_preparation_suppresses_incidental_drops(self):
        body = grids.render(self.profile, self.release).decode()
        prep, live = body.split("cmd gamemode survival maker", 1)
        self.assertLess(prep.index("minecraft:block_drops false"), prep.index("cmd fill"))
        self.assertLess(prep.index("cmd kill @e[type=minecraft:item"), prep.index("minecraft:block_drops true"))
        self.assertLess(prep.index("unless entity @e[type=minecraft:item"), prep.index("minecraft:block_drops true"))
        self.assertLess(prep.index("minecraft:block_drops true"), prep.index("cmd tp maker"))
        self.assertNotIn("cmd kill @e[type=minecraft:item", live)
        self.assertNotIn("minecraft:block_drops", live)
        self.assertIn("unless data entity maker Inventory[1]", live)

    def test_checked_in_saints_scenario_is_pinned_and_covers_all_16_jobs(self):
        fixture = TESTS / "fixtures/saints-dragons-crucible.toml"
        profile = tomllib.loads(fixture.read_text(encoding="utf-8"))
        path = TESTS / "scenarios" / (profile["name"] + ".txt")
        header, body = path.read_bytes().replace(b"\r\n", b"\n").split(b"\n", 1)
        self.assertEqual(header, grids.header(body))
        self.assertIn(profile["sha256"].encode(), body)
        self.assertEqual(body.count(b" job{cost:"), 16)
        self.assertEqual(body.count(b"bot inventory-click 6 left\n"), 16)
        self.assertIn(b'output{id:"saintsdragons:dragonheart_alloy",count:2}', body)
        self.assertIn(b'output{id:"saintsdragons:worldroot_ingot",count:1}', body)
        self.assertIn(b'output{id:"saintsdragons:cooked_ignivorus_meat",count:1}', body)
        self.assertIn(b'job{cost:2,minimum_charge:5,required_heat_level:2L,'
                      b'result:{id:"saintsdragons:dragonbloom",count:1},ticks:200}', body)
        self.assertIn(b'output{id:"saintsdragons:dragonbloom",count:1}', body)


if __name__ == "__main__":
    unittest.main()
