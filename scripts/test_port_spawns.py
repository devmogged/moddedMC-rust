"""Local JARs exercise the production biome importer without a game installation."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

import port_native
import port_spawns
from port_jar import Release


class SpawnImport(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.port = Path(temp.name)
        (self.port / "Cargo.toml").touch()
        self.policy = self.port / "rules.json"
        self.policy.write_text(json.dumps({
            "sample:eel": {"location": "unrestricted", "carrier_rules": False,
                           "fluids": ["sample:spring", "sample:flowing_spring"]},
            "sample:crab": {"location": "in_water", "carrier_rules": False,
                            "fluid_tag": "minecraft:water", "full_water": True,
                            "below_sea_level": 20, "no_sky": True},
        }))
        self.module = self.port / "src/release_spawns.rs"

    def release(self, filename="sample.jar", weight=12, second=True):
        path = self.port / filename
        with zipfile.ZipFile(path, "w") as jar:
            for biome in ("bay", "deep/trench") if second else ("bay",):
                data = json.dumps({"spawners": {
                    "water_ambient": [
                        {"type": "sample:eel", "weight": weight, "minCount": 2, "maxCount": 5},
                        {"type": "sample:crab", "weight": 3, "minCount": 1, "maxCount": 1}],
                    "sample:deep": [{"type": "sample:other"}],
                }})
                data = '{"effects":{"music":{"id":1},"music":{"id":1}},' + data[1:]
                jar.writestr(f"data/sample/worldgen/biome/{biome}.json", data)
        return path

    def invoke(self, path, *options):
        args = [str(path), "--port", str(self.port), "--spawns", str(self.policy), *options]
        with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
            return port_native.main(args)

    def test_production_regeneration_preserves_manual_work(self):
        old = self.release()
        current = self.release("current.jar", 16)
        self.assertEqual(self.invoke(old, "--write"), 0)
        self.assertEqual(self.invoke(old, "--check"), 0)
        source = self.module.read_text()
        self.assertIn('biomes: "sample:deep/trench"', source)
        self.assertIn("level.saturating_sub(20)", source)
        self.assertIn('"sample:spring" | "sample:flowing_spring"', source)
        self.assertNotIn("sample:other", source)
        self.assertEqual(self.invoke(current, "--check"), 1)
        self.assertEqual(self.invoke(current, "--write", "--against", str(old)), 0)
        self.assertIn("weight: 16,", self.module.read_text())
        retired = self.release("removed.jar", second=False)
        with self.assertRaises(SystemExit):
            self.invoke(retired, "--write", "--against", str(current))
        self.module.write_text("// handwritten\n")
        with self.assertRaises(SystemExit):
            self.invoke(old, "--write", "--against", str(current))
        self.assertEqual(self.module.read_text(), "// handwritten\n")

    def test_refuse_unknown_predicates_and_unsupported_categories(self):
        profile = port_spawns.rules(self.policy)
        release = Release(self.release())
        profile["sample:other"] = profile["sample:eel"]
        with self.assertRaisesRegex(ValueError, "unsupported"):
            port_spawns.extract(release, profile)
        for value in ({"unexpected": True}, {"fluids": ['x:y"']}, {"below_sea_level": True}, {"from_release": True},
                      {"fluid_tag": "minecraft:water"}, {"full_water": True}):
            self.policy.write_text(json.dumps({"sample:eel": profile["sample:eel"] | value}))
            with self.assertRaises(ValueError):
                port_spawns.rules(self.policy)

    def test_modifier_selection_declines_conditions_tags_and_duplicate_pools(self):
        profile = {"sample:duck": {"location": "in_water", "carrier_rules": False}}
        entry = dict(type="sample:duck", weight=2, minCount=1, maxCount=3)
        for change in ({"neoforge:conditions": []}, {"biomes": "#minecraft:is_river"},
                       {"biomes": ["sample:bay"] * 2}, {"spawners": [entry, entry]}):
            path = self.release()
            modifier = dict(type="neoforge:add_spawns", biomes="sample:bay", spawners=entry) | change
            with zipfile.ZipFile(path, "a") as jar:
                jar.writestr("data/sample/neoforge/biome_modifier/swimmers.json", json.dumps(modifier))
            release = Release(path)
            with self.assertRaisesRegex(ValueError, "unsupported"):
                port_spawns.extract(release, profile, {"sample:duck": "creature"})
            self.assertEqual(len(port_spawns.extract(release, port_spawns.rules(self.policy))[0]), 4)

    def test_refuse_ambiguous_or_conditional_spawns(self):
        for extra in ('"spawners":{},', '"neoforge:conditions":[],', '"effects":0,"effects":false,',
                      '"spawn_costs":{"sample:eel":{"charge":1}},'):
            path = self.release()
            raw = '{' + extra + '"spawners":{"water_ambient":[' \
                '{"type":"sample:eel","weight":1,"minCount":1,"maxCount":1}]}}'
            with zipfile.ZipFile(path, "a") as jar:
                jar.writestr("data/sample/worldgen/biome/brook.json", raw)
            with self.assertRaises(ValueError):
                port_spawns.extract(Release(path), port_spawns.rules(self.policy))
        for value in (False, 0, 1.25, 2**31):
            with self.assertRaisesRegex(ValueError, "bounds"):
                port_spawns.extract(Release(self.release(weight=value)), port_spawns.rules(self.policy))

    def test_reviews_spawn_cost_even_when_placement_is_already_opaque(self):
        path = self.release()
        mob = "sample:eel"
        row = dict(type=mob, weight=4, minCount=1, maxCount=2)
        with zipfile.ZipFile(path, "a") as jar:
            jar.writestr("data/sample/worldgen/biome/coast.json", json.dumps({
                "spawn_costs": {mob: {"charge": 0.4, "energy_budget": 0.1}},
                "spawners": {"sample:deep": [row]},
            }))
        release = Release(path)
        analysis = dict(categories={mob: "water_ambient"}, suggestions={}, placements={},
                        review={mob: "custom predicate"}, unresolved=[])
        result = port_spawns.candidates(release, analysis)
        self.assertEqual(result["review"][mob], "custom predicate")
        self.assertEqual(result["pool_review"][mob], [{
            "source": "sample/worldgen/biome/coast.json", "biome": "sample:coast",
            "category": "sample:deep", "reasons": ["spawn cost", "custom or unresolved category sample:deep"],
        }])
        self.assertFalse(result["suggestions"])
