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

class BlockComponentTest(unittest.TestCase):
    block = "demo:device"
    fields = {"minecraft:custom_name": "CustomName"}

    def table(self):
        return {"type": "minecraft:block", "pools": [{"rolls": 1, "entries": [
            {"type": "minecraft:item", "name": self.block}]}]}

    def test_legacy_entry_and_new_pool_and_table_scopes(self):
        for scope, discriminator, operation in [
                ("entry", "function", {"function": "minecraft:copy_name", "source": "block_entity"}),
                ("pool", "type", {"type": "minecraft:copy_components", "source": "block_entity",
                                  "include": ["minecraft:custom_name"]}),
                ("table", "function", {"function": "minecraft:copy_components", "source": "block_entity",
                                        "include": ["minecraft:custom_name"]})]:
            with self.subTest(scope=scope):
                table = self.table()
                pool, = table["pools"]
                if scope == "pool":
                    pool["rolls"] = {"type": "minecraft:uniform", "min": 1, "max": 1}
                owner = {"entry": pool["entries"][0], "pool": pool, "table": table}[scope]
                native = {discriminator: "demo:native_inventory"}
                owner["modifier" if scope == "pool" else "functions"] = [native, operation]
                loot.selected_components(table, self.block, self.fields, [native])
                with self.assertRaises(ValueError):
                    loot.selected_components(table, self.block, self.fields, [])

    def test_does_not_turn_conditional_or_unrelated_drops_into_portable_data(self):
        for problem in ("wrong_item", "many_entries", "condition", "unknown_field", "other_source",
                        "roll", "multi_pool", "duplicate", "absent"):
            with self.subTest(problem=problem):
                table = self.table()
                pool, = table["pools"]
                op = {"function": "minecraft:copy_components", "include": ["minecraft:custom_name"],
                      "source": "block_entity"}
                table["functions"] = [op]
                if problem == "wrong_item":
                    pool["entries"][0]["name"] = "demo:byproduct"
                elif problem == "many_entries":
                    pool["entries"] *= 2
                elif problem == "condition":
                    op["conditions"] = [{"condition": "minecraft:match_tool"}]
                elif problem == "unknown_field":
                    op["include"].append("demo:inventory")
                elif problem == "other_source":
                    op["source"] = "attacker"
                elif problem == "roll":
                    pool["rolls"] = True
                elif problem == "multi_pool":
                    table["pools"] *= 2
                elif problem == "duplicate":
                    table["functions"] *= 2
                else:
                    del table["functions"]
                with self.assertRaises(ValueError):
                    loot.selected_components(table, self.block, self.fields, [])

    def test_emit_only_pinned_named_self_drops_from_unique_resource(self):
        import hashlib

        with tempfile.TemporaryDirectory() as root:
            jar = Path(root) / "demo.jar"
            table = self.table()
            table["functions"] = [{"function": "minecraft:copy_name", "source": "block_entity"}]
            path = "data/demo/loot_table/blocks/device.json"
            with zipfile.ZipFile(jar, "w") as z:
                z.writestr(path, json.dumps(table))
            rules = dict(namespace="demo", fields=self.fields, sha256=hashlib.sha256(jar.read_bytes()).hexdigest(),
                         groups=[dict(templates=["{}"], values=["device"])], native_functions=[])
            rust = loot.block_projection(jar, rules)
            self.assertIn('"demo:device",', rust)
            self.assertIn('("minecraft:custom_name", "CustomName")', rust)
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                loot.block_projection(jar, dict(rules, sha256="0" * 64))
            with zipfile.ZipFile(jar, "a") as z:
                z.writestr(path.replace("/loot_table/", "/loot_tables/"), json.dumps(table))
            with self.assertRaisesRegex(ValueError, "duplicated"):
                loot.block_projection(jar, dict(rules, sha256=hashlib.sha256(jar.read_bytes()).hexdigest()))
