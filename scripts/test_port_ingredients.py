"""Regression cases for restoring release ingredients into existing ports."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_ingredients as ingredients
from port_jar import Release, write_files


class IngredientTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.port = self.root / "demo"
        self.data = self.port / "resources/data"
        self.name = "demo/recipe/widget.json"
        self.local = dict(type="minecraft:crafting_shaped", pattern=["MM", " A"],
                          key={"M": "minecraft:obsidian", "A": "demo:base"}, group="local",
                          result={"id": "demo:widget", "count": 1})
        self.release = dict(type="minecraft:crafting_shaped", pattern=["OO", " A"],
                            key={"O": "#c:stones", "A": "demo:base"}, result={"id": "demo:widget"},
                            conditions=[{"type": "demo:flag"}])
        self.tags = {"c/tags/item/stones.json": {"values": ["#c:dark", "minecraft:crying_obsidian"]},
                     "c/tags/item/dark.json": {"values": ["minecraft:obsidian"]}}
        self.put(self.name, self.local)

    def put(self, name, value):
        path = self.data / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding="utf-8")

    def plan(self, **options):
        def archive(name, files):
            path = self.root / name
            with zipfile.ZipFile(path, "w") as jar:
                for key, value in files.items():
                    jar.writestr("data/" + key, json.dumps(value))
            return Release(path)
        return ingredients.plan(archive("mod.jar", {self.name: self.release}),
                                archive("loader.jar", self.tags), self.port, [], **options)

    def test_restores_nested_tag_and_keeps_the_ports_output_and_settings(self):
        report, files = self.plan()
        self.assertEqual(report["new_tags"], sorted(self.tags))
        self.assertEqual(report["recipes"][0]["conditions"], ["conditions"])
        self.assertEqual(report["recipes"][0]["replacements"], [
            dict(symbol="M", old="minecraft:obsidian", new="#c:stones", alternatives=["minecraft:crying_obsidian"])])
        write_files(files)
        changed = json.loads((self.data / self.name).read_bytes())
        self.assertEqual(changed, dict(self.local, key={"M": "#c:stones", "A": "demo:base"}))
        self.assertEqual(self.plan()[1], {})

    def test_wrapped_upgrade_requires_an_explicit_namespace_alias(self):
        self.release["type"] = "sophisticatedcore:upgrade_next_tier"
        self.name = "original/recipe/widget.json"
        self.assertFalse(self.plan()[1])
        report, files = self.plan(alias="original=demo")
        self.assertEqual(report["recipes"][0]["target"], "demo/recipe/widget.json")
        updated = json.loads(files[self.data / "demo/recipe/widget.json"])
        self.assertEqual(updated, dict(self.local, key={"M": "#c:stones", "A": "demo:base"}))
        self.release["extra_predicate"] = True
        report, files = self.plan(alias="original=demo")
        self.assertFalse(files)
        self.assertTrue(report["review"])
        for alias in ("bad", "demo=../demo", "original=demo/name", "original=original"):
            with self.subTest(alias=alias), self.assertRaises(ValueError):
                self.plan(alias=alias)

    def test_local_extras_stay_and_omissions_block_the_whole_recipe(self):
        path = "c/tags/item/dark.json"
        self.put(path, {"values": ["minecraft:obsidian", "demo:extra"]})
        report, files = self.plan()
        self.assertEqual(report["new_tags"], ["c/tags/item/stones.json"])
        self.assertNotIn(self.data / path, files)
        self.put(path, {"values": ["demo:extra"]})
        report, files = self.plan()
        self.assertIn("omits loader members", report["review"][0]["reason"])
        self.assertFalse(files)

    def test_repeated_text_outside_ingredients_is_untouched(self):
        value = dict(self.local, group="minecraft:obsidian", metadata={"minecraft:obsidian": 1, "#c:stones": 2})
        self.put(self.name, value)
        _, files = self.plan()
        changed = json.loads(files[self.data / self.name])
        self.assertEqual(changed["group"], value["group"])
        self.assertEqual(changed["metadata"], value["metadata"])
        self.assertEqual(changed["key"]["M"], "#c:stones")

    def test_refuses_ambiguous_changes_and_broken_tag_graphs(self):
        for change in [dict(result={"id": "demo:widget", "count": 2}),
                       dict(pattern=["MM", "A "]), dict(pattern=["MA", " A"]),
                       dict(key={"M": "demo:other", "A": "demo:base"}),
                       dict(key={"M": "minecraft:obsidian", "A": {"type": "demo:custom"}})]:
            with self.subTest(change=change):
                self.put(self.name, dict(self.local, **change))
                report, files = self.plan()
                self.assertTrue(report["review"])
                self.assertFalse(files)
        self.put(self.name, self.local)
        for leaf in ["#c:stones", "#c:missing", {"id": "minecraft:obsidian", "required": False}]:
            with self.subTest(leaf=leaf):
                self.tags["c/tags/item/dark.json"] = {"values": [leaf]}
                report, files = self.plan()
                self.assertTrue(report["review"])
                self.assertFalse(files)
