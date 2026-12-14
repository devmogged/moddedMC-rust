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
                                                  recipe="sample:paper", item="minecraft:stick")])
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
