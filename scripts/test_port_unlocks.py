"""Check recipe rewards and inventory pickup witnesses on small release archives."""

import contextlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_jar
import port_project
import port_suite
import port_unlock_batch
import port_unlocks

PATH = "sample/advancement/recipes/paper.json"
RECIPE = "sample/recipe/paper.json"
PAPER = {"type": "minecraft:crafting_shapeless", "ingredients": ["stick"], "result": {"id": "paper"}}


def unlock(item):
    return {
        "parent": "minecraft:recipes/root",
        "criteria": {
            "ingredient": {"trigger": "minecraft:inventory_changed", "conditions": {"items": [item]}},
            "known": {"trigger": "minecraft:recipe_unlocked", "conditions": {"recipe": "sample:paper"}},
        },
        "requirements": [["known", "ingredient"]],
        "rewards": {"recipes": ["sample:paper"]},
    }


class UnlockTest(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.chdir(self.enterContext(tempfile.TemporaryDirectory())))
        self.jar = Path("test.jar")
        self.port = Path("mods/sample")
        self.port.mkdir(parents=True)
        (self.port / "Cargo.toml").touch()

    def archive(self, data):
        with zipfile.ZipFile(self.jar, "w") as archive:
            for path, value in data.items():
                archive.writestr("data/" + path, json.dumps(value))
        (_, pair), = port_suite.analyze([dict(port=str(self.port), jar=str(self.jar))])
        return pair

    def test_inventory_progression_preserves_simultaneous_items_and_count(self):
        path = "sample/advancement/child.json"
        root = "sample/advancement/root.json"
        display = {"title": {"translate": "sample.title"}, "description": {"text": "A"}, "icon": {"item": "sample:a"}}
        criteria = {"physical": {"trigger": "minecraft:inventory_changed", "conditions": {"items": [
            {"tag": "sample:parts"}, {"items": ["sample:a", "sample:b"], "count": {"min": 8, "max": 64}}]}}}
        child = {"display": display, "parent": "sample:root", "criteria": criteria, "requirements": [["physical"]]}
        self.archive({root: {"display": display, "criteria": {"start": {"trigger": "minecraft:inventory_changed"}}},
                      path: child})
        args = [str(self.jar), "--port", str(self.port), "--select", path, "--write"]
        dest = self.port / "resources/data" / path
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_jar.main(args), 1)
            self.assertEqual(port_jar.main([*args, "--inventory-progression"]), 1)
            self.assertFalse(dest.exists())
            self.assertEqual(port_jar.main([*args, "--inventory-progression", "--select", root]), 0)
        landed = json.loads(dest.read_bytes())
        self.assertEqual(landed["requirements"], [["physical"]])
        self.assertEqual(landed["criteria"]["physical"]["conditions"]["items"], [
            {"items": "#sample:parts"}, {"items": ["sample:a", "sample:b"], "count": {"min": 8, "max": 64}}])
        self.assertEqual(landed["display"]["icon"], {"id": "sample:a"})

    def test_scalar_inventory_count_is_exact_and_never_coerced(self):
        path = "sample/advancement/exact_stack.json"
        display = {"title": "Exact stack", "description": "Fixture", "icon": {"id": "minecraft:stick"}}
        def node(count):
            return {"display": display, "criteria": {"picked": {"trigger": "minecraft:inventory_changed",
                    "conditions": {"items": [{"items": "minecraft:stick", "count": count}]}}}}
        self.archive({path: node(8)})
        dest = self.port / "resources/data" / path
        args = [str(self.jar), "--port", str(self.port), "--select", path, "--write"]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_jar.main(args), 1)
            self.assertFalse(dest.exists())
            self.assertEqual(port_jar.main([*args, "--inventory-progression"]), 0)
        self.assertEqual(json.loads(dest.read_bytes()),
                         node({"min": 8, "max": 8}))
        self.assertEqual(port_unlocks.progress_data(path, node({"min": 8})), node({"min": 8}))
        for boundary in (0, 2**31 - 1):
            with self.subTest(boundary=boundary):
                self.assertEqual(port_unlocks.progress_data(path, node(boundary)),
                                 node({"min": boundary, "max": boundary}))
        for invalid in (True, False, -1, 2**31, 8.0, "8", None, {}, {"min":8, "max":7}):
            with self.subTest(value=invalid), self.assertRaisesRegex(ValueError, "invalid inventory stack count"):
                port_unlocks.progress_data(path, node(invalid))

    def test_progression_rejects_noninventory_conditions_and_broken_parents(self):
        p = "sample/advancement/child.json"
        icon = {"title": "A", "description": "B", "icon": {"id": "minecraft:stick"}}
        def node(entry):
            return {"display": icon, "criteria": {"a": {"trigger": "minecraft:inventory_changed",
                    "conditions": {"items": [entry]}}}}
        for bad in ({"items": "sample:a", "count": {"max": -1}}, {"items": "sample:b", "nbt": "opaque"},
                    {"items": "sample:a", "count": {"min": 2, "max": 1}}, {"tag": "sample:x", "items": "sample:a"}):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                port_unlocks.progress_data(p, node(bad))
        good = node({"items": "sample:a"})
        for bad in (dict(good, rewards={"experience": 100}), dict(good, requirements=[["missing"]]),
                    dict(good, **{"neoforge:conditions": []})):
            with self.assertRaises(ValueError):
                port_unlocks.progress_data(p, bad)
        self.assertIn("cyclic", port_unlocks.progress_parent(p, dict(good, parent="sample:child"),
                                                           lambda _: good, lambda _: None))
        unknown = dict(good, criteria={"x": {"trigger": "sample:custom"}})
        self.assertIn("custom", port_unlocks.progress_parent(p, dict(good, parent="sample:root"),
                                                         lambda _: unknown, lambda _: None))

    def test_legacy_tag_is_migrated_and_replayed_before_the_station(self):
        data = {PATH: unlock({"tag": "sample:parts"}), RECIPE: PAPER,
                "sample/tags/item/parts.json": {"values": ["minecraft:stick"]}}
        pair = self.archive(data)
        case = Path("case")
        case.mkdir()
        report, trial = port_project.generate(case, pair, [])
        value = json.loads(trial.resources[PATH])
        self.assertEqual(value["criteria"]["ingredient"]["conditions"]["items"], [{"items": "#sample:parts"}])
        self.assertEqual(report["unlocks"], [dict(path=PATH, advancement="sample:recipes/paper",
                                                  recipes=["sample:paper"], items=["minecraft:stick"])])
        script = (case / "gameplay.txt").read_text()
        self.assertLess(script.index("sample:recipes/paper=false"), script.index("cmd summon minecraft:item"))
        self.assertLess(script.index("sample:recipes/paper=true"), script.index("bot inventory-click"))

    def test_existing_port_requires_a_staged_reward_and_preserves_local_edits(self):
        self.archive({PATH: unlock({"items": ["minecraft:compass"]}), RECIPE: PAPER})
        args = [str(self.jar), "--port", str(self.port), "--select", PATH]
        local = self.port / "resources/data" / PATH
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_jar.main([*args, "--write"]), 1)
            self.assertFalse(local.exists())
            self.assertEqual(port_jar.main([*args, "--select", RECIPE, "--write"]), 0)
            self.assertEqual(port_jar.main([*args, "--check"]), 0)
            local.write_text("{}")
            self.assertEqual(port_jar.main([*args, "--write"]), 1)
            self.assertEqual(local.read_text(), "{}")

    def test_multiple_rewards_require_every_recipe_on_disk_and_in_the_trial(self):
        state = unlock({"items": "minecraft:stick"})
        recipes = ["sample:paper", "sample:book"]
        state["rewards"]["recipes"] = recipes
        state["criteria"]["known"]["conditions"] = {"recipes": recipes}
        book = "sample/recipe/book.json"
        pair = self.archive({PATH: state, RECIPE: PAPER, book: dict(PAPER, result={"id": "book"})})
        args = [str(self.jar), "--port", str(self.port), "--select", PATH, "--select", RECIPE]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_jar.main([*args, "--write"]), 1)
            self.assertFalse((self.port / "resources/data" / PATH).exists())
            self.assertEqual(port_jar.main([*args, "--select", book, "--write"]), 0)
            (self.port / "resources/data" / book).unlink()
            self.assertEqual(port_jar.main([*args, "--check"]), 1)
        case = Path("case")
        case.mkdir()
        report, trial = port_project.generate(case, pair, [], {book: "unavailable"})
        self.assertNotIn(PATH, trial.resources)
        self.assertEqual(report["unlocks"], [])
        self.assertIn("recipe outside verified selection", [r["reason"] for r in report["review"]])

    def test_all_required_inventory_predicates_are_picked_up_together(self):
        state = unlock({"items": "minecraft:stick"})
        criteria = state["criteria"]
        criteria["paper"] = dict(trigger="inventory_changed",
                                 conditions={"items": [{"items": "paper"}, {"tag": "logs"}]})
        criteria["other"] = dict(trigger="minecraft:inventory_changed",
                                 conditions={"items": [{"items": "#sample:unknown"}]})
        state["requirements"] = [["ingredient", "known"], ["other", "paper"]]
        state["rewards"]["recipes"].append("sample:book")
        tags = {"minecraft:logs": "minecraft:oak_log"}
        case = port_unlocks.example(PATH, state, tags)
        self.assertEqual(case["recipes"], ["sample:paper", "sample:book"])
        self.assertEqual(case["items"], ["minecraft:stick", "minecraft:paper", "minecraft:oak_log"])
        text = port_unlocks.steps([case])
        before, after = text.split("sample:recipes/paper=true")
        self.assertEqual(before.count("cmd summon minecraft:item"), 3)
        self.assertNotIn("cmd clear", before.split("sample:recipes/paper=false")[1])
        self.assertIn("cmd clear", after)
        del state["requirements"], criteria["known"], criteria["other"]
        self.assertEqual(port_unlocks.example(PATH, state, tags), case)

    def test_malformed_groups_external_triggers_and_incomplete_rewards_are_refused(self):
        state = unlock({"items": "minecraft:stick"})
        for groups in [[], [[]], [["ingredient"]], [["known", "known", "ingredient"]],
                       [["ingredient", "missing"]], [["ingredient", {}]], [None]]:
            with self.assertRaises(ValueError):
                port_unlocks.target(PATH, dict(state, requirements=groups))
        for rewards in [[], ["sample:paper"] * 2, ["sample:paper", ""], ["sample:paper", None],
                        ["sample:other"], [f"sample:r{i}" for i in range(257)]]:
            with self.assertRaises(ValueError):
                port_unlocks.target(PATH, dict(state, rewards={"recipes": rewards}))
        state["criteria"]["known"]["conditions"] = {"recipes": ["sample:paper", "sample:external"]}
        with self.assertRaisesRegex(ValueError, "alternate recipe"):
            port_unlocks.target(PATH, state)

    def test_shapeless_notification_only_accepts_the_host_default(self):
        port_project.validate_fields(dict(PAPER, show_notification=True))
        for flag in (False, 1, "true", None):
            with self.assertRaisesRegex(ValueError, "show_notification"):
                port_project.validate_fields(dict(PAPER, show_notification=flag))

    def test_batch_emits_one_scenario_and_never_replaces_local_edits(self):
        self.archive({PATH: unlock({"items": "minecraft:compass"}), RECIPE: PAPER})
        local = self.port / "resources/data" / RECIPE
        local.parent.mkdir(parents=True)
        local.write_text(json.dumps(PAPER))
        Path("ports.json").write_text(json.dumps([dict(port=str(self.port), jar=str(self.jar))]))
        with contextlib.redirect_stdout(io.StringIO()):
            run = port_unlock_batch.main
            self.assertEqual(run(["ports.json", "--check"]), 1)
            self.assertEqual(run(["ports.json", "--write", "--scenario", "unlock.txt"]), 0)
            self.assertEqual(run(["ports.json", "--check"]), 0)
            self.assertIn("sample:recipes/paper=true", Path("unlock.txt").read_text())
            local.unlink()
            self.assertEqual(run(["ports.json", "--check"]), 1)
            local.write_text(json.dumps(PAPER))
            path = self.port / "resources/data" / PATH
            path.write_text("{}")
            self.assertEqual(run(["ports.json", "--check"]), 1)
            self.assertEqual(run(["ports.json", "--write"]), 0)
            self.assertEqual(path.read_text(), "{}")

    def test_review_when_a_criterion_is_unknown_or_a_reward_is_removed(self):
        state = unlock({"items": "minecraft:compass"})
        for value in [dict(state, requirements=[["ingredient"], ["known"]]),
                      dict(state, rewards=dict(state["rewards"], experience=1)),
                      dict(state, conditions=[]), unlock({"items": "minecraft:book", "count": 4}),
                      unlock({"items": "minecraft:paper\ncmd stop"})]:
            with self.assertRaises(ValueError):
                port_unlocks.target(PATH, value)
        with self.assertRaisesRegex(ValueError, "minecraft advancement"):
            port_unlocks.target("minecraft/advancement/recipes/test.json", state)
        pair = self.archive({PATH: state, RECIPE: PAPER})
        case = Path("case")
        case.mkdir()
        report, trial = port_project.generate(case, pair, [], {RECIPE: "no match"})
        self.assertIsNone(trial)
        self.assertEqual(report["unlocks"], [])
        self.assertIn("recipe outside verified selection", [r["reason"] for r in report["review"]])
