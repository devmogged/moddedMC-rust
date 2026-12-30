"""Check exact archive paths, not the behavior of a feature implementation."""

import hashlib
import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path

from port_jar import Release
from port_worldgen_sources import main, select

ROOT = "example/neoforge/biome_modifier/display_name.json"
PLACED = "example/worldgen/placed_feature/outer.json"
CONFIG = "example/worldgen/configured_feature/inner.json"
LEGACY = "example/worldgen/feature/inner.json"
PLACED_SECOND = "example/worldgen/placed_feature/second.json"
CONFIG_SECOND = "example/worldgen/configured_feature/second_inner.json"
PLAIN = dict(type="neoforge:add_features", step="vegetal_decoration", features="example:outer",
             biomes="#example:suitable")
CUSTOM = dict(type="farmersdelight:add_features_by_filter", step="vegetal_decoration",
              features="example:outer", allowed_biomes="#minecraft:is_overworld",
              denied_biomes=["minecraft:lush_caves"], min_temperature=0.2, max_temperature=0.9)
MIDDLE = dict(feature="example:inner", placement=[{"type": "minecraft:in_square"},
                                                 {"type": "example:custom_gate", "setting": "late"}])
LEAF = dict(type="farmersdelight:wild_crop", config={"opaque": True})


class WorldgenSourcesTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.jar = Path(work.name) / "source.jar"

    def release(self, changes=None):
        data = {ROOT: PLAIN, PLACED: MIDDLE, CONFIG: LEAF} | (changes or {})
        with zipfile.ZipFile(self.jar, "w") as archive:
            for path, value in data.items():
                if value is not None:
                    archive.writestr("data/" + path, value if isinstance(value, bytes) else json.dumps(value))
        return Release(self.jar, normalize=False)

    def test_source_only_fingerprints_for_named_chain(self):
        release = self.release()
        row, = select(release)
        for node, path in (("modifier", ROOT), ("placed", PLACED), ("configured", CONFIG)):
            self.assertEqual(row[node], dict(path=path, sha256=hashlib.sha256(release.data[path][1]).hexdigest()))
        self.assertEqual(row["declarations"], {"biomes": "#example:suitable"})
        self.assertEqual(row["placed_id"], "example:outer")
        self.assertEqual(row["configured_id"], "example:inner")
        self.assertEqual(row["configured_type"], "farmersdelight:wild_crop")
        self.assertEqual(row["placement_types"], ["minecraft:in_square", "example:custom_gate"])
        self.assertEqual(row["status"], "source_only")
        self.assertEqual(row["generation_behavior"], "not_evaluated")
        self.assertEqual(row["biome_membership"], "not_evaluated")
        self.assertNotIn("declared_features", row)
        self.assertNotIn("feature_index", row)

    def test_ordered_direct_feature_list_keeps_all_three_exact_source_pins(self):
        declared = ["example:second", "example:outer"]
        release = self.release({
            ROOT: PLAIN | {"features": declared},
            PLACED_SECOND: dict(feature="example:second_inner", placement=[{"type": "minecraft:biome"}]),
            CONFIG_SECOND: dict(type="example:second_type", config={}),
        })
        rows = list(select(release))
        self.assertEqual([row["placed_id"] for row in rows], declared)
        self.assertEqual([row["feature_index"] for row in rows], [0, 1])
        for row, placed, configured in zip(rows, (PLACED_SECOND, PLACED), (CONFIG_SECOND, CONFIG)):
            self.assertEqual(row["declared_features"], declared)
            for node, path in (("modifier", ROOT), ("placed", placed), ("configured", configured)):
                self.assertEqual(row[node], dict(path=path, sha256=hashlib.sha256(release.data[path][1]).hexdigest()))
            self.assertEqual(row["declarations"], {"biomes": "#example:suitable"})
            self.assertEqual(row["status"], "source_only")
            self.assertEqual(row["biome_membership"], "not_evaluated")
            self.assertEqual(row["generation_behavior"], "not_evaluated")
        self.assertEqual(rows[0]["placement_types"], ["minecraft:biome"])
        self.assertEqual(rows[0]["configured_type"], "example:second_type")
        self.assertEqual(rows[1]["placement_types"], ["minecraft:in_square", "example:custom_gate"])
        self.assertEqual(rows[1]["configured_type"], "farmersdelight:wild_crop")
        before = self.jar.read_bytes()
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(main([str(self.jar)]), 0)
        self.assertEqual(json.loads(output.getvalue()),
                         dict(archive_sha256=release.sha256, sources=rows))
        self.assertEqual(self.jar.read_bytes(), before)
        self.assertEqual([self.jar], list(self.jar.parent.iterdir()))

    def test_singleton_list_keeps_its_shape_and_shared_configured_source_is_allowed(self):
        scalar, = select(self.release())
        singleton, = select(self.release({ROOT: PLAIN | {"features": ["example:outer"]}}))
        self.assertEqual(singleton["declared_features"], ["example:outer"])
        self.assertEqual(singleton["feature_index"], 0)
        for k in scalar.keys() - {"modifier"}:
            self.assertEqual(singleton[k], scalar[k])
        rows = list(select(self.release({
            ROOT: PLAIN | {"features": ["example:outer", "example:second"]},
            PLACED_SECOND: MIDDLE,
        })))
        self.assertEqual([row["placed_id"] for row in rows], ["example:outer", "example:second"])
        self.assertEqual(rows[0]["configured"], rows[1]["configured"])

    def test_direct_list_is_bounded_and_never_reports_only_a_valid_prefix(self):
        more = {f"example/worldgen/placed_feature/p{i}.json": MIDDLE for i in range(64)}
        ordered = [f"example:p{i}" for i in range(64)]
        rows = list(select(self.release(more | {ROOT: PLAIN | {"features": ordered}})))
        self.assertEqual([row["placed_id"] for row in rows], ordered)
        self.assertEqual([row["feature_index"] for row in rows], list(range(64)))
        self.assertEqual(list(select(self.release(
            more | {ROOT: PLAIN | {"features": ordered + ["example:outer"]}}))), [])

        for bad in ([], ["example:outer", "example:outer"], ["example:outer", "#example:tag"],
                    ["example:outer", "foreign:second"], ["example:outer", "example:missing"],
                    ["example:outer", 1], ["example:outer", ["example:second"]]):
            with self.subTest(bad=bad):
                self.assertEqual(list(select(self.release({ROOT: PLAIN | {"features": bad}}))), [])

        valid = {ROOT: PLAIN | {"features": ["example:outer", "example:second"]},
                 PLACED_SECOND: dict(feature="example:second_inner", placement=[{"type": "minecraft:biome"}]),
                 CONFIG_SECOND: LEAF}
        for bad in ({CONFIG_SECOND: None}, {PLACED_SECOND: MIDDLE | {"feature": "foreign:inner"}},
                    {PLACED_SECOND: MIDDLE | {"placement": []}},
                    {CONFIG_SECOND: b'{"type":"example:one","type":"example:two","config":{}}'},
                    {"example/worldgen/feature/second_inner.json": LEAF}):
            with self.subTest(bad=bad):
                self.assertEqual(list(select(self.release(valid | bad))), [])
        release = self.release(valid)
        release.hashes["data", CONFIG_SECOND] = "0" * 64
        self.assertEqual(list(select(release)), [])

    def test_exact_custom_declarations_and_unambiguous_legacy_form(self):
        release = self.release({ROOT: CUSTOM, CONFIG: None, LEGACY: LEAF})
        row, = select(release)
        self.assertEqual(row["modifier_type"], "farmersdelight:add_features_by_filter")
        self.assertEqual(row["configured"]["path"], LEGACY)
        self.assertEqual(row["declarations"], {k: v for k, v in CUSTOM.items() if k not in {"type", "features", "step"}})

    def test_unreadable_resources_aliases_and_unrecognized_roots_fail_closed(self):
        for changes in (
            {ROOT: PLAIN | {"step": "underground_ores"}}, {ROOT: PLAIN | {"neoforge:conditions": []}},
            {ROOT: CUSTOM | {"features": ["example:outer"]}}, {ROOT: PLAIN | {"features": "foreign:outer"}},
            {ROOT: PLAIN | {"biomes": "#example:a/../b"}}, {ROOT: CUSTOM | {"min_temperature": True}},
            {ROOT: CUSTOM | {"min_temperature": 1.0}}, {ROOT: CUSTOM | {"type": "other:filter"}},
            {PLACED: MIDDLE | {"feature": "other:inner"}}, {PLACED: MIDDLE | {"feature": LEAF}},
            {CONFIG: None}, {LEGACY: LEAF}, {CONFIG: b'{"type":"example:one","type":"example:two","config":{}}'},
        ):
            with self.subTest(changes=changes):
                self.assertEqual(list(select(self.release(changes))), [])
        release = self.release()
        release.hashes["data", CONFIG] = "0" * 64
        self.assertEqual(list(select(release)), [])

    def test_cli_is_read_only_and_has_no_spawn_or_native_promotion(self):
        self.release({ROOT: CUSTOM})
        before = self.jar.read_bytes()
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(main([str(self.jar)]), 0)
        result = json.loads(output.getvalue())
        self.assertEqual(result["archive_sha256"], hashlib.sha256(before).hexdigest())
        row, = result["sources"]
        self.assertNotIn("eligible", row)
        self.assertNotIn("states", row)
        self.assertEqual(before, self.jar.read_bytes())
        self.assertEqual([self.jar], list(self.jar.parent.iterdir()))


if __name__ == "__main__":
    unittest.main()
