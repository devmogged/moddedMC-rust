"""Guard the complete modifier -> placement -> ore chain across release changes."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path

import port_batch
import port_ores

ROOT = "demo/neoforge/biome_modifier/add_metal.json"
PLACED = "demo/worldgen/placed_feature/metal.json"
SOURCE = "demo/worldgen/configured_feature/vein.json"
TARGET = "demo/worldgen/feature/vein.json"


class OreImportTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.port = Path(tmp.name).resolve()
        (self.port / "Cargo.toml").touch()
        self.output = self.port / "resources/data"
        self.modifier = dict(type="neoforge:add_features", biomes="#minecraft:is_overworld",
                             features="demo:metal", step="underground_ores")
        height = dict(type="minecraft:uniform", min_inclusive=dict(absolute=-40), max_inclusive=dict(absolute=30))
        self.steps = [dict(type="minecraft:count", count=3), dict(type="minecraft:in_square"),
                      dict(type="minecraft:height_range", height=height), dict(type="minecraft:biome")]
        self.target = dict(target=dict(predicate_type="minecraft:tag_match", tag="minecraft:stone_ore_replaceables"),
                           state=dict(Name="demo:metal"))
        self.config = dict(size=5, targets=[self.target], discard_chance_on_air_exposure=0.25)
        self.data = {ROOT: self.modifier, PLACED: dict(feature="demo:vein", placement=self.steps),
                     SOURCE: dict(type="minecraft:ore", config=self.config)}

    def jar(self, name="release.jar"):
        path = self.port / name
        with zipfile.ZipFile(path, "w") as archive:
            for key, value in self.data.items():
                archive.writestr("data/" + key, json.dumps(value) if isinstance(value, dict) else value)
            archive.writestr("assets/demo/blockstates/metal.json", "{}")
        return str(path)

    def run_import(self, *args, select="demo/neoforge/biome_modifier/*", status=0):
        out = io.StringIO()
        with redirect_stdout(out):
            code = port_ores.main([self.jar(), "--port", str(self.port), "--json", "--select", select, *args])
        self.assertEqual(code, status, out.getvalue())
        return json.loads(out.getvalue())

    def test_update_follows_unchanged_links_and_does_not_overwrite_an_edit(self):
        old = self.jar("before.jar")
        self.assertEqual(self.run_import("--write")["pending"], 3)
        self.assertFalse((self.output / SOURCE).exists())
        self.assertEqual(self.run_import("--check")["pending"], 0)
        self.config["size"] = 12
        self.assertEqual(self.run_import("--check", "--against", old, status=1)["pending"], 1)
        updated = self.run_import("--write", "--against", old)
        self.assertEqual(updated["ores"][0]["status"][TARGET], "update")
        self.assertEqual(json.loads((self.output / TARGET).read_bytes())["config"]["size"], 12)
        previous = self.jar("second.jar")
        (self.output / TARGET).write_text("{}")
        self.steps[0]["count"] = 2
        report = self.run_import("--write", "--against", previous, status=1)
        self.assertEqual(report["ores"][0]["status"][TARGET], "local edit")
        self.assertEqual(json.loads((self.output / PLACED).read_bytes())["placement"][0]["count"], 3)
        self.assertEqual((self.output / TARGET).read_text(), "{}")
        del self.data[ROOT]
        retired = self.run_import("--write", "--against", previous, select=ROOT, status=1)
        self.assertIn("retired", retired["ores"][0]["review"])
        self.assertTrue((self.output / ROOT).is_file())

    def test_bad_sibling_shared_placement_and_custom_filter_need_review(self):
        other = ROOT.replace("metal", "second")
        self.data[other] = b"{"
        self.run_import("--write", status=1)
        self.data[other] = dict(self.modifier)
        self.assertIn("select all", self.run_import("--write", select=ROOT, status=1)["ores"][0]["review"])
        self.steps[-1]["type"] = "demo:enabled"
        self.assertIn("filter", self.run_import("--write", status=1)["ores"][0]["review"])
        self.assertFalse(self.output.exists())
        self.assertEqual(self.run_import("--write", "--placement-filter", "demo:enabled")["pending"], 4)

    def test_unsafe_shapes_have_no_partial_writes(self):
        for mapping, key, value in [
            (self.data, SOURCE, None),
            (self.data, TARGET, self.data[SOURCE]),
            (self.target, "state", dict(Name="demo:unknown")),
            (self.target, "state", dict(Name="other:block")),
            (self.data[PLACED], "placement", self.steps[::-1]),
            (self.config, "size", True),
            (self.modifier, "features", "demo:../other"),
            (self.modifier, "biomes", "#demo:custom"),
        ]:
            with self.subTest(key=key, value=value):
                prior = mapping.pop(key, None)
                if value is not None:
                    mapping[key] = value
                self.assertIn("review", self.run_import("--write", status=1)["ores"][0])
                self.assertFalse(self.output.exists())
                mapping.pop(key, None)
                if prior is not None:
                    mapping[key] = prior

    def test_pack_scan_reports_the_native_feature_path_and_leaf_drift(self):
        entry = dict(port=str(self.port), jar=self.jar())
        plan = port_batch.inspect(entry, set())
        self.assertEqual(plan["ores"][0]["paths"][TARGET], SOURCE)
        self.assertEqual(plan["ores"][0]["heights"], [-40, 30])
        self.run_import("--write")
        self.assertEqual(port_batch.inspect(entry, set())["candidates"], [])
        previous = self.jar("previous.jar")
        self.config["size"] = 8
        plan = port_batch.inspect(dict(entry, jar=self.jar(), against=previous), set())
        self.assertEqual(plan["ores"][0]["status"][TARGET], "update")
