"""Exercise the batch workflow using small archives without launching a Minecraft server."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_project
import port_suite


CRAFT = {"type": "minecraft:crafting_shapeless", "ingredients": ["stick", "stick"],
         "result": {"id": "minecraft:paper", "count": 2}}


class SuiteTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.directory = self.root / "case"
        self.directory.mkdir()

    def archive(self, name, resources):
        jar = self.root / name
        with zipfile.ZipFile(jar, "w") as out:
            for key, value in resources.items():
                out.writestr(key, json.dumps(value))
        return jar

    def generate(self, source, excluded=None):
        entries = port_suite.inputs([source])
        (_, pair), = port_suite.analyze(entries)
        return port_project.generate(self.directory, pair, [], excluded)

    def test_bad_archives_cannot_hide_other_projects(self):
        good = self.archive("one.zip", {"data/sample/recipe/paper.json": CRAFT})
        (self.root / "two.jar").write_bytes(b"bad")
        other = self.archive("zzz.jar", {"fabric.mod.json": {"id": "demo"}})
        pairs = list(port_suite.analyze(port_suite.inputs([self.root])))
        self.assertEqual([e["jar"] for e, _ in pairs], [str(good), str(self.root / "two.jar"), str(other)])
        self.assertIsInstance(pairs[1][1], zipfile.BadZipFile)
        self.assertEqual(port_project.package_id(pairs[0][0], pairs[0][1][1]), "generated-sample")
        report, trial = port_project.generate(self.directory, pairs[2][1], [])
        self.assertIsNone(trial)
        self.assertFalse((self.directory / "crates").exists())

    def test_generate_separates_disposable_probes_and_player_checks(self):
        source = self.archive("mod.jar", {
            "fabric.mod.json": {"id": "demo"},
            "data/sample/recipes/paper.json": CRAFT,
            "data/sample/tags/items/parts.json": {"values": ["minecraft:stick"]},
            "data/sample/recipe/conditional.json": dict(CRAFT, **{"neoforge:conditions": []}),
            "data/sample/recipe/requires.json": dict(CRAFT, ingredients=["elsewhere:part"]),
            "data/sample/recipe/rejected.json": CRAFT,
            "data/sample/recipe/fire.json": {"type": "minecraft:campfire_cooking", "ingredient": "stick",
                                             "cookingtime": 10, "result": "minecraft:coal"},
        })
        report, trial = self.generate(source, {"sample/recipe/rejected.json": "live check: no match"})
        resources = trial.resources
        self.assertEqual(set(resources), {"sample/recipe/paper.json", "sample/recipe/fire.json",
                                          "sample/tags/item/parts.json"})
        self.assertEqual(json.loads(resources["sample/recipe/paper.json"])["ingredients"], ["minecraft:stick"] * 2)
        self.assertEqual({r["reason"] for r in report["review"]},
                         {"requires registered items from elsewhere", "live check: no match", "loader conditions"})
        checks = (self.directory / "checks.txt").read_text()
        self.assertRegex(checks, r"await-all 30 .*registered command /port_check_tags")
        self.assertLess(checks.index("registered command /port_check_tags"), checks.index("cmd port_check_recipes"))
        self.assertIn("cmd port_check_tags", checks)
        gameplay = (self.directory / "gameplay.txt").read_text()
        self.assertNotIn("probe", gameplay)
        self.assertIn("bot inventory-click 0 left", gameplay)
        self.assertIn("minecraft:campfire", gameplay)
        self.assertIn("tick sprint 9t", gameplay)

    def test_unavailable_mod_cannot_pass_on_auxiliary_tags(self):
        source = self.archive("mod.jar", {
            "fabric.mod.json": {"id": "demo"},
            "data/sample/recipe/needs.json": dict(CRAFT, ingredients=[["minecraft:stick", "absent:part"]]),
            "data/sample/tags/items/parts.json": {"values": ["minecraft:stick"]},
        })
        report, trial = self.generate(source)
        self.assertIsNone(trial)
        self.assertEqual(report["review"][0]["reason"], "requires registered items from absent")
        self.assertFalse((self.directory / "crates/generated-demo/Cargo.toml").exists())

    def test_manifest_is_a_name_hint_and_generated_archive_cannot_escape(self):
        jar = self.archive("mix.zip", {"data/first/recipe/a.json": CRAFT, "data/second/recipe/b.json": CRAFT})
        with self.assertRaisesRegex(ValueError, "explicit port"):
            self.generate(jar)
        manifest = self.root / "ports.json"
        existing = self.root / "original"
        existing.mkdir()
        (existing / "lib.rs").write_text("custom")
        manifest.write_text(json.dumps([{"jar": str(jar), "port": str(existing)}]))
        report, _ = self.generate(manifest)
        self.assertEqual(report["package"], "generated-original")
        self.assertEqual([file.name for file in existing.iterdir()], ["lib.rs"])
        self.assertEqual((existing / "lib.rs").read_text(), "custom")
        unsafe = self.archive("unsafe.jar", {"fabric.mod.json": {"id": "../escape"}})
        with self.assertRaisesRegex(ValueError, "invalid id"):
            self.generate(unsafe)
