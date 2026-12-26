"""Regression tests for the explicit Fortune-only cutting-board trial."""

import copy
import hashlib
import json
from pathlib import Path
import re
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import zipfile

import port_board
import port_board_fortune as fortune


def release(*recipes):
    return SimpleNamespace(issues={}, data={
        f"fixture/recipe/{i}.json": (value, None) for i, value in enumerate(recipes)
    })


def recipe(source="example:root", chance=0.5):
    return dict(type=port_board.TYPE, ingredients=[{"item": source}], tool={"tag": "c:tools/knife"},
                result=[{"item": {"id": "example:seed"}}, {"chance": chance, "item": {"id": "example:dye", "count": 2}}])


TAGS = {"c:tools/knife": "farmersdelight:flint_knife"}


class FortuneBoard(unittest.TestCase):
    def test_preserves_chances_and_the_normal_board_gate(self):
        value = recipe()
        original = copy.deepcopy(value)
        with self.assertRaisesRegex(ValueError, "chance cutting output"):
            port_board.case_for(value, TAGS, {})
        result = fortune.examples(release(value, recipe("example:plain", 1),
                                          dict(recipe("example:conditional"), **{"neoforge:conditions": []})), TAGS)
        self.assertEqual(value, original)
        self.assertEqual(result["ordinary"], ["fixture/recipe/1.json"])
        self.assertEqual(result["conditional"], ["fixture/recipe/2.json"])
        self.assertEqual(len(result["cases"]), 1)
        case = result["cases"][0]
        self.assertEqual(case["chances"], [1, 0.5])
        self.assertEqual(case["products"], [dict(id="example:seed", count=1), dict(id="example:dye", count=2)])
        plain = list(port_board.board_steps([case]))
        self.assertEqual(plain, list(port_board.board_steps([case], forced_fortune=False)))
        self.assertNotIn("fortune", "\n".join(plain))
        forced = "\n".join(port_board.board_steps([case], forced_fortune=True))
        self.assertEqual(forced.count("[minecraft:enchantments={fortune:1}]"), 1)
        self.assertIn('Inventory[{Slot:2b}].components."minecraft:enchantments"."minecraft:fortune"', forced)
        self.assertIn('Item:{id:"example:dye",count:2},OnGround:1b', forced)
        self.assertIn("This tool doesn't work", forced)
        self.assertIn('components."minecraft:damage"', forced)
        self.assertIn("clear crafter example:dye 0", forced)

    def test_later_explicit_alternatives_cannot_hide_a_competing_recipe(self):
        provider = release()
        source = release(recipe())
        ordinary = recipe("example:other", 1)
        ordinary["ingredients"] = [[{"item": "example:other"}, {"item": "example:root"}]]
        ordinary["tool"] = [{"item": "example:other_knife"}, {"item": "farmersdelight:flint_knife"}]
        provider.data["provider/recipe/board.json"] = (ordinary, None)

        with self.assertRaisesRegex(ValueError, "shared cutting input and tool with provider/recipe/board.json"):
            fortune.examples(source, TAGS, provider)
        ordinary["tool"].pop()
        result = fortune.examples(source, TAGS, provider)
        self.assertEqual(len(result["cases"]), 1)
        self.assertEqual(result["cases"][0]["input"], "example:root")
        self.assertEqual(fortune.explicit_items([{"tag": "example:roots"}, "#example:knives",
                                                {"type": "farmersdelight:item_ability", "action": "knife_cut"}]),
                         set())

    def test_known_tag_alternatives_and_overrides_preserve_overlap_checks(self):
        source = release(recipe())
        ordinary = recipe("example:other", 1)
        ordinary["ingredients"] = [{"tag": "example:roots"}]
        provider = release(ordinary)
        observed = dict(TAGS, **{"example:roots": ["example:other", "#example:nested"],
                                 "example:nested": ["example:root"]})
        selected = dict(observed, **{"example:roots": "example:other"})
        with self.assertRaisesRegex(ValueError, "shared cutting input and tool"):
            fortune.examples(source, selected, provider, collision_tags=observed)
        ordinary["neoforge:conditions"] = []
        with self.assertRaisesRegex(ValueError, "possible conditional cutting collision"):
            fortune.examples(source, selected, provider, collision_tags=observed)
        self.assertEqual(len(fortune.examples(source, selected, provider)["cases"]), 1)
        self.assertEqual(fortune.explicit_items({"type": "neoforge:difference",
                                                "base": {"tag": "example:roots"},
                                                "subtracted": {"item": "example:root"}}, observed),
                         {"example:other", "example:root"})
        with self.assertRaisesRegex(ValueError, "recursive cutting tag"):
            fortune.explicit_items("#example:loop", {"example:loop": "#example:loop"})
        with self.assertRaisesRegex(ValueError, "review budget"):
            fortune.explicit_items(["example:root"] * 4097)

    def test_forced_mode_does_not_accept_statistical_sampling(self):
        value = recipe(chance=0.5)
        value['result'][1]['item']['count'] = 1
        sampled = port_board.case_for(value, TAGS, {}, random_outputs=True)
        sampled["path"] = "fixture/recipe/one.json"
        with self.assertRaisesRegex(ValueError, "forced Fortune requires deterministic"):
            list(port_board.board_steps([sampled], forced_fortune=True))
        self.assertIn("rolls", sampled)
        self.assertNotIn("enchantments={fortune:1}", "\n".join(port_board.board_steps([sampled])))
        single = fortune.examples(release(value), TAGS)["cases"][0]
        with self.assertRaisesRegex(ValueError, "more than 512 forced Fortune"):
            list(port_board.board_steps([single] * 513, forced_fortune=True))

    def test_literal_conditional_competitor_cannot_claim_pinned_gravel_case(self):
        # 1.3.4 source dd8b9b0b: generated farmersdelight/recipe/cutting/gravel.json.
        gravel = json.loads("{\"type\":\"farmersdelight:cutting\",\"ingredients\":[{\"item\":\"minecraft:gravel\"}],\"result\":[{\"item\":{\"count\":1,\"id\":\"minecraft:gravel\"}},{\"chance\":0.1,\"item\":{\"count\":1,\"id\":\"minecraft:flint\"}}],\"tool\":[{\"type\":\"farmersdelight:item_ability\",\"action\":\"shovel_dig\"},{\"tag\":\"minecraft:shovels\"}]}")
        tags = {"minecraft:shovels": "minecraft:iron_shovel"}
        source = release(gravel)
        possible = recipe("minecraft:gravel", 1)
        possible["tool"] = [{"item": "minecraft:wooden_shovel"}, {"item": "minecraft:iron_shovel"}]
        possible["neoforge:conditions"] = [{"type": "neoforge:mod_loaded", "modid": "example"}]
        provider = release(possible)

        with self.assertRaisesRegex(ValueError, "possible conditional cutting collision"):
            fortune.examples(source, tags, provider)
        possible["tool"].pop()
        result = fortune.examples(source, tags, provider)
        self.assertEqual(result["cases"][0]["chances"], [1, 0.1])
        self.assertEqual(result["provider_conditional"], ["fixture/recipe/0.json"])

    def test_compares_against_provider_and_separates_its_conditionals(self):
        addon = release(recipe("addon:root"), dict(recipe(), **{"forge:conditions": []}))
        provider = release(dict(recipe("base:conditional"), **{"neoforge:conditions": []}), recipe("base:root"))
        result = fortune.examples(addon, TAGS, provider)
        self.assertEqual(result["conditional"], ["fixture/recipe/1.json"])
        self.assertEqual(result["provider_conditional"], ["fixture/recipe/0.json"])
        self.assertEqual([c["input"] for c in result["cases"]], ["addon:root"])
        addon.issues["fixture/recipe/0.json"] = "conflicting plural and singular resources"
        with self.assertRaisesRegex(ValueError, "unresolved recipe"):
            fortune.examples(addon, TAGS, provider)

    def test_rejects_ambiguous_invalid_and_unsupported_recipes(self):
        for invalid in [0, -0.1, 1.1, False, "0.5", None, float("nan"), float("inf")]:
            with self.subTest(chance=invalid), self.assertRaisesRegex(ValueError, "cutting chance"):
                fortune.examples(release(recipe(chance=invalid)), TAGS)
        for value in [dict(recipe(), unexpected=True), dict(recipe(), group=3),
                      dict(recipe(), tool={"type": "farmersdelight:item_ability",
                                                  "action": "knife_dig"}),
                      dict(recipe(), result=[{"item": {"id": "example:seed"}, "chance": 0.5, "nbt": {}}])]:
            with self.subTest(value=value), self.assertRaises(ValueError):
                fortune.examples(release(value), TAGS)
        with self.assertRaisesRegex(ValueError, "shared cutting input"):
            fortune.examples(release(recipe()), TAGS, release(recipe(chance=1)))
        with self.assertRaisesRegex(ValueError, "shared cutting input"):
            fortune.examples(release(recipe(), recipe(chance=1)), TAGS)
        with self.assertRaisesRegex(ValueError, "no unconditional"):
            fortune.examples(release(recipe(chance=1)), TAGS)

    def test_fixture_is_required_configured_and_staged_before_boot(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            fd = root / "mods/farmersdelight"
            fd.mkdir(parents=True)
            config = root / "tests/fixtures/farmersdelight-release-config/common.json"
            config.parent.mkdir(parents=True)
            jar = root / "mock.jar"
            with zipfile.ZipFile(jar, "w") as z:
                z.writestr("data/fixture/recipe/root.json", json.dumps(recipe()))
            lock = fd / "module-lock.json"
            lock.write_text(json.dumps({"sha256": hashlib.sha256(jar.read_bytes()).hexdigest()}))
            out = root / "cache/trial/board.txt"
            args = SimpleNamespace(provider=jar, out=out, addon=None, package=None, ingredient=["c:tools/knife=demo:blade"])
            with patch.object(fortune, "__file__", str(root / "scripts/port_board_fortune.py")):
                for bad in [0.1, True]:
                    config.write_text(json.dumps({"crafting": {"cuttingBoardFortuneBonus": bad}}))
                    with self.assertRaisesRegex(ValueError, "cuttingBoardFortuneBonus"):
                        fortune.generate(args)
                    self.assertFalse(out.exists())
                config.write_text('{"crafting":{"cuttingBoardFortuneBonus":0.1,"cuttingBoardFortuneBonus":1}}')
                with self.assertRaisesRegex(ValueError, "duplicate key"):
                    fortune.generate(args)
                config.write_text(json.dumps({"crafting": {"cuttingBoardFortuneBonus": 1.0}}))
                args.ingredient.append("c:tools/knife=demo:other")
                with self.assertRaisesRegex(ValueError, "duplicate tag"):
                    fortune.generate(args)
                args.ingredient.pop()
                with self.assertRaisesRegex(ValueError, "supply --addon"):
                    fortune.generate(SimpleNamespace(**{**vars(args), "addon": jar}))
                result = fortune.generate(args)
                self.assertEqual(result["scenario_sha256"], hashlib.sha256(out.read_bytes()).hexdigest())
                self.assertEqual(out.read_text().splitlines()[:3], [
                    "mods target/mods/farmersdelight.mmc",
                    "config-file ../../tests/fixtures/farmersdelight-release-config/common.json farmersdelight/common.json",
                    "start",
                ])
                self.assertEqual(out.read_text().splitlines()[-3:], [
                    "bot quit", "stop", r"reject-log (?i)panicked|\btrapped\b|failed to register|\[bot\] error",
                ])
                reject = out.read_text().splitlines()[-1].removeprefix("reject-log ")
                self.assertTrue(re.search(reject, "mod trapped while ticking"))
                self.assertTrue(re.search(reject, "[bot] error: disconnected"))
                self.assertFalse(re.search(reject, "picked up minecraft:trapped_chest"))
                with self.assertRaisesRegex(ValueError, "new .txt"):
                    fortune.generate(args)
                args.out = root / "tests/tempting.txt"
                with self.assertRaisesRegex(ValueError, "new .txt"):
                    fortune.generate(args)
                args.out = root / "cache/other.txt"
                lock.write_text(json.dumps({"sha256": "0" * 64}))
                with self.assertRaisesRegex(ValueError, "pinned"):
                    fortune.generate(args)
                self.assertFalse(args.out.exists())


if __name__ == "__main__":
    unittest.main()
