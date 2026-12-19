"""A declared tag link does not become an eligible native spawn pool."""

import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_spawns
from port_jar import Release
from port_spawn_tag_sources import select

TAG = "example/tags/worldgen/biome/habitat/river.json"
MOD = "example/neoforge/biome_modifier/external_name.json"
BODY = dict(type="example:real_id", minCount=1, maxCount=3, weight=7)
MODIFIER = dict(type="neoforge:add_spawns", spawners=BODY, biomes="#example:habitat/river")
MEMBERS = ["#minecraft:is_river", {"id": "other:future", "required": False}, "example:bay", "example:bay"]
DEFINITION = dict(values=MEMBERS)


class SpawnTagSources(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)

    def release(self, modifier=MODIFIER, tag=DEFINITION, path=MOD, tag_path=TAG):
        archive = self.work / "fixture.jar"
        with zipfile.ZipFile(archive, "w") as zipped:
            for source, value in ((path, modifier), (tag_path, tag)):
                if value is not None:
                    raw = value if isinstance(value, bytes) else json.dumps(value).encode()
                    zipped.writestr("data/" + source, raw)
        return Release(archive, normalize=False)

    def test_exact_hashes_and_unflattened_nested_optional_duplicate_members(self):
        release = self.release()
        row, = select(release)
        self.assertEqual(row["selector"], "#example:habitat/river")
        self.assertEqual(row["status"], "source_only")
        self.assertEqual(row["effective_membership"], "not_evaluated")
        self.assertEqual(row["spawners"], [dict(mob="example:real_id", min_count=1, max_count=3, weight=7)])
        self.assertEqual(row["modifier"], dict(path=MOD, sha256=hashlib.sha256(release.data[MOD][1]).hexdigest()))
        self.assertEqual(row["tag_definition"], dict(
            path=TAG, sha256=hashlib.sha256(release.data[TAG][1]).hexdigest(), replace=False,
            declared=[dict(id="#minecraft:is_river", required=True), dict(id="other:future", required=False),
                      dict(id="example:bay", required=True), dict(id="example:bay", required=True)],
        ))

    def test_forge_exact_loader_and_multiple_named_spawners(self):
        mod = MODIFIER | dict(type="forge:add_spawns", spawners=[BODY, BODY | {"type": "example:another"}])
        release = self.release(modifier=mod, path=MOD.replace("/neoforge/", "/forge/"),
                               tag=dict(values=["minecraft:river"], replace=True))
        row, = select(release)
        self.assertEqual(row["loader"], "forge")
        self.assertTrue(row["tag_definition"]["replace"])
        self.assertEqual([s["mob"] for s in row["spawners"]], ["example:real_id", "example:another"])

    def test_path_type_shape_and_source_identity_reject_unknown_or_ambiguous(self):
        for change in (dict(type="forge:add_spawns"), dict(type="neoforge:add_features"),
                       dict(biomes=["#example:habitat/river"]), dict(biomes="#elsewhere:habitat/river"),
                       dict(biomes="#example:../river"), dict(biomes="example:habitat/river"),
                       dict(spawners=[BODY, BODY]), dict(spawners=BODY | {"weight": True}),
                       dict(spawners=BODY | {"type": "other:real_id"}), {"neoforge:conditions": []}):
            with self.subTest(change=change):
                self.assertEqual(select(self.release(modifier=MODIFIER | change)), [])
        for tag in (None, b'{"replace":true,"replace":false,"values":[]}', dict(replace=1, values=[]),
                    dict(values=["#example:../bad"]), dict(values=[{"id": "example:bay", "required": "no"}]),
                    dict(values=["example:bay"], unknown=[])):
            with self.subTest(tag=tag):
                self.assertEqual(select(self.release(tag=tag)), [])
        release = self.release()
        for source in (MOD, TAG):
            saved = release.hashes["data", source]
            release.hashes["data", source] = "0" * 64
            self.assertEqual(select(release), [])
            release.hashes["data", source] = saved

    def test_source_only_stays_visible_without_native_entity_or_predicate(self):
        release = self.release()
        report = port_spawns.candidates(release, dict(
            placements={}, suggestions={}, review={}, unresolved=[], categories={}))
        self.assertEqual(report["pool_tag_sources"], select(release))
        self.assertFalse(report["suggestions"])
        with self.assertRaisesRegex(ValueError, "no supported placement"):
            port_spawns.resolve({"example:real_id": {"from_release": True}}, report)
        with self.assertRaisesRegex(ValueError, "biome tag or selector"):
            port_spawns.extract(release, {"example:real_id": {"location": "unrestricted"}},
                                {"example:real_id": "creature"})


if __name__ == "__main__":
    unittest.main()
