"""Do not mistake a resource file for a listed loot injection or a weighted entry."""

import copy
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_loot_injections as loot

MODIFIER = "demo:inject/glass"
ORPHAN = "demo:inject/unlisted"
TARGET = "minecraft:blocks/glass"
SUBTABLE = "demo:extra/glass"


def data():
    modifier = {"type": "neoforge:add_table", "table": SUBTABLE, "conditions": [
        {"condition": "neoforge:loot_table_id", "loot_table_id": TARGET}
    ]}
    guard = {"condition": "minecraft:inverted", "term": {"condition": "minecraft:match_tool",
             "predicate": {"predicates": {"minecraft:enchantments": [
                 {"enchantments": "minecraft:silk_touch", "levels": {"min": 1}}
             ]}}}}
    table = {"type": "minecraft:block", "neoforge:conditions": [{"type": "zeta:flag", "flag": "demo_glass"}],
             "pools": [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": "demo:shard", "conditions": [guard]}],
                        "functions": [
                            {"function": "minecraft:set_count", "count": {"type": "minecraft:uniform", "min": 2, "max": 4}},
                            {"function": "minecraft:apply_bonus", "formula": "minecraft:uniform_bonus_count",
                             "enchantment": "minecraft:fortune", "parameters": {"bonusMultiplier": 1}},
                            {"function": "minecraft:limit_count", "limit": {"min": 1, "max": 4}},
                            {"function": "minecraft:explosion_decay"},
                        ]}]}
    return {loot.LIST: {"replace": False, "entries": [MODIFIER]},
            loot.location(MODIFIER, "loot_modifiers"): modifier,
            loot.location(ORPHAN, "loot_modifiers"): copy.deepcopy(modifier),
            loot.location(SUBTABLE, "loot_table"): table}


def archive(path, resources):
    with zipfile.ZipFile(path, "w") as jar:
        for name, body in resources.items():
            jar.writestr("data/" + name, json.dumps(body))
    return loot.scan(path)


class AdditiveLootTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)

    def test_only_the_listed_additive_route_is_proven(self):
        resources = data()
        result = archive(self.root / "demo.jar", resources)
        self.assertEqual(result["listed"], [MODIFIER])
        self.assertEqual(result["unlisted"], [ORPHAN])
        self.assertFalse(result["review"])
        target, = result["routes"].values()
        self.assertEqual(target["target"], TARGET)
        self.assertEqual(target["subtable"], SUBTABLE)
        self.assertEqual(target["item"], "demo:shard")
        profile = result["profiles"][target["profile"]]
        self.assertEqual(profile, dict(flag="demo_glass",
                                      excludes_tool=dict(enchantment="minecraft:silk_touch", min_level=1),
                                      functions=[dict(op="set_count", range=[2, 4]),
                                                 dict(op="uniform_bonus_count", enchantment="minecraft:fortune", multiplier=1),
                                                 dict(op="limit_count", range=[1, 4]), dict(op="explosion_decay")]))
        del resources[loot.LIST]
        absent = archive(self.root / "unlisted.jar", resources)
        self.assertEqual(absent["unlisted"], sorted([MODIFIER, ORPHAN]))
        self.assertFalse(absent["routes"])

    def test_different_conditions_pool_rolls_and_function_order_are_not_proven(self):
        for edit in ("switch", "reverse", "bool", "type", "missing", "recursive"):
            with self.subTest(edit=edit):
                resources = data()
                payload = loot.location(SUBTABLE, "loot_table")
                modifier = loot.location(MODIFIER, "loot_modifiers")
                pool, = resources[payload]["pools"]
                if edit == "switch":
                    resources[payload]["neoforge:conditions"][0]["type"] = "external:mystery"
                elif edit == "reverse":
                    pool["functions"][1:3] = pool["functions"][1:3][::-1]
                elif edit == "bool":
                    pool["rolls"] = True
                elif edit == "type":
                    resources[modifier]["type"] = "external:weighted"
                elif edit == "missing":
                    del resources[payload]
                else:
                    resources[modifier]["conditions"][0]["loot_table_id"] = SUBTABLE
                report = archive(self.root / "unknown.jar", resources)
                self.assertIn(MODIFIER, report["review"])
                self.assertEqual(report["unlisted"], [ORPHAN])
                self.assertFalse(report["routes"])

    def test_global_order_and_native_shape_drift_are_checked(self):
        resources = data()
        report = archive(self.root / "original.jar", resources)
        for name, value in resources.items():
            target = self.root / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(json.dumps(value))
        loot.check_native(report, self.root)
        list_path = self.root / loot.LIST
        list_path.write_text(json.dumps({"replace": False, "entries": [ORPHAN, MODIFIER]}))
        with self.assertRaisesRegex(ValueError, "modifier list or order"):
            loot.check_native(report, self.root)
        list_path.write_text(json.dumps(resources[loot.LIST]))
        path = loot.location(SUBTABLE, "loot_table")
        resources[path]["pools"][0]["functions"][2]["limit"]["max"] = 5
        (self.root / path).write_text(json.dumps(resources[path]))
        with self.assertRaisesRegex(ValueError, "changed native modifier"):
            loot.check_native(report, self.root)
        for other in ({"replace": True, "entries": [MODIFIER]}, {"replace": False, "entries": [MODIFIER, MODIFIER]}):
            resources[loot.LIST] = other
            with self.assertRaises(ValueError):
                archive(self.root / "bad-list.jar", resources)
