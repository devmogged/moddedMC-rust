"""Synthetic Fabric ore alternatives. No upstream binaries or assets are required."""

import copy
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path

import port_jar
import port_loot_enchantments as loot

ORE = "example/loot_table/blocks/crystal.json"
SECOND = "example/loot_table/blocks/geode.json"
META = {"schemaVersion": 1, "depends": {"minecraft": "1.20.1"}}


def sample():
    rule = {"enchantment": "other:tools/crystal", "levels": {"min": 1, "max": 3}}
    trigger = {"condition": "minecraft:match_tool", "predicate": {"enchantments": [rule]}}
    ore = {"type": "minecraft:item", "name": "example:crystal", "conditions": [trigger]}
    drop = {"type": "minecraft:item", "name": "example:fragment", "functions": [
        {"function": "minecraft:apply_bonus", "enchantment": "minecraft:fortune",
         "formula": "minecraft:ore_drops"},
        {"function": "minecraft:explosion_decay"},
    ]}
    tree = {"type": "minecraft:alternatives", "children": [ore, drop]}
    return {"type": "minecraft:block", "pools": [{"rolls": 1, "bonus_rolls": 0, "entries": [tree]}]}


def children(table):
    return table["pools"][0]["entries"][0]["children"]


def clause(table):
    return children(table)[0]["conditions"][0]


class ConversionTest(unittest.TestCase):
    def test_only_rewrites_the_tool_predicate(self):
        original = sample()
        expected = sample()
        clause(expected)["predicate"] = {"predicates": {"minecraft:enchantments": [
            {"enchantments": "other:tools/crystal", "levels": {"min": 1, "max": 3}}]}}
        self.assertEqual(loot.convert(original), expected)
        self.assertEqual(original, sample())

    def test_mixed_schemas_wrong_fields_and_unreviewed_functions_stop(self):
        for key in ("predicates", "components", "items", "unrelated"):
            with self.subTest(key=key), self.assertRaises(ValueError):
                table = sample()
                clause(table)["predicate"][key] = {}
                loot.convert(table)
        for field, value in (("levels", {"min": True}), ("levels", {"min": 3, "max": 1}),
                             ("levels", {"max": 256}), ("levels", {}), ("enchantment", "#other:tag"),
                             ("enchantment", "unqualified"), ("enchantments", "other:extra")):
            with self.subTest(field=field, value=value), self.assertRaises(ValueError):
                table = sample()
                clause(table)["predicate"]["enchantments"][0][field] = value
                loot.convert(table)
        for change in (
            lambda t: children(t).reverse(),
            lambda t: children(t)[0]["conditions"].append(copy.deepcopy(clause(t))),
            lambda t: children(t)[1]["functions"][0].update(conditions=[clause(t)]),
            lambda t: t["pools"][0].update(rolls=True),
            lambda t: t.update({"fabric:load_conditions": []}),
            lambda t: clause(t).update(condition="minecraft:inverted"),
            lambda t: clause(t)["predicate"]["enchantments"].clear(),
        ):
            table = sample()
            change(table)
            with self.assertRaises(ValueError):
                loot.convert(table)

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.jar = self.root / "release.jar"
        self.port = self.root / "example"
        self.data = self.port / "resources/data"
        (self.data / ORE).parent.mkdir(parents=True)
        (self.port / "Cargo.toml").write_text('[package]\nname = "example"\n', encoding="utf-8")
        for path in (ORE, SECOND):
            (self.data / path).write_text(json.dumps(sample()), encoding="utf-8")

    def release(self, metadata=META, second=None):
        with zipfile.ZipFile(self.jar, "w") as jar:
            if metadata is not None:
                jar.writestr("fabric.mod.json", json.dumps(metadata))
            for path, doc in ((ORE, sample()), (SECOND, second if second is not None else sample())):
                jar.writestr("data/" + path.replace("/loot_table/", "/loot_tables/"), json.dumps(doc))

    def test_approved_paths_only_and_clean_second_run(self):
        self.release()
        args = [str(self.jar), "--port", str(self.port), "--select", ORE]
        with redirect_stdout(StringIO()):
            self.assertEqual(loot.main([*args, "--check"]), 1)
            self.assertEqual(loot.main([*args, "--write"]), 0)
            self.assertEqual(loot.main([*args, "--check"]), 0)
        self.assertEqual(json.loads((self.data / ORE).read_bytes()), loot.convert(sample()))
        self.assertEqual(json.loads((self.data / SECOND).read_bytes()), sample())
        self.assertEqual(port_jar.Release(self.jar).data[ORE][0], sample())

    def test_wrong_version_alias_wildcard_and_local_drift_do_not_write(self):
        for metadata in (None, {}, {"schemaVersion": True, "depends": META["depends"]},
                         dict(META, depends={"minecraft": ">=1.20.1"})):
            self.release(metadata)
            with self.assertRaises(ValueError):
                loot.prepare(self.jar, self.port, [ORE])
        self.release()
        for ids in ([], [ORE, ORE], ["example/loot_table/blocks/*"], [ORE.replace("table", "tables")]):
            with self.assertRaises(ValueError):
                loot.prepare(self.jar, self.port, ids)
        # No partial update even when the first table can be converted.
        changed = sample()
        children(changed)[1]["name"] = "example:local"
        (self.data / SECOND).write_text(json.dumps(changed), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "local edit"):
            loot.prepare(self.jar, self.port, [ORE, SECOND])
        self.assertEqual(json.loads((self.data / ORE).read_bytes()), sample())


if __name__ == "__main__":
    unittest.main()
