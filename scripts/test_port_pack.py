"""Joint native trials with independent release archives."""

import hashlib
import json
import tempfile
import unittest
import warnings
import zipfile
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_art
import port_catalog
import port_pack
import port_project
import port_recipe_choices
import port_suite
import port_tags


def recipe(item="minecraft:stick", count=1, *, requires=None):
    data = dict(type="minecraft:crafting_shapeless", ingredients=[item], result=dict(id="minecraft:paper", count=count))
    if requires:
        data["neoforge:conditions"] = [dict(type="neoforge:mod_loaded", modid=requires)]
    return data


class PackTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.entries = []

    def add(self, name, resources, *, mod=None):
        archive = self.root / (name + ".jar")
        with zipfile.ZipFile(archive, "w") as jar:
            jar.writestr("fabric.mod.json", json.dumps({"id": mod or name}))
            for path, value in resources.items():
                jar.writestr("data/" + path + ".json", json.dumps(value))
        self.entries.append(dict(port="mods/" + name, jar=str(archive)))

    def test_cross_mod_predicates_and_exact_native_declarations(self):
        self.add("addon", {"addon/recipe/one": recipe("materials:sheet", requires="materials"),
                           "addon/recipe/two": recipe("materials:missing")})
        self.add("provider", {}, mod="materials")
        releases = port_pack.catalog(self.entries, None)
        declarations = releases["generated-provider"][1][2]
        declarations["items"][0]["materials:sheet"] = dict(label="Sheet", model="materials:item/sheet", components={})
        directory, reports, members, shared, trial = port_pack.generate(self.root, releases, [], {})
        self.assertEqual(len(members), 2)
        self.assertEqual(shared["recipes"][0]["inputs"][0], "materials:sheet")
        self.assertEqual(reports["generated-addon"]["review"][0]["path"], "addon/recipe/two.json")
        source = directory / "crates/generated-addon/src/release_conditions.rs"
        self.assertIn('present("generated-provider")?', source.read_text())
        gameplay = (directory / "gameplay.txt").read_text()
        self.assertIn("materials:sheet", gameplay)
        self.assertIn("generated-provider.mmc", gameplay)
        self.assertNotIn("probe", gameplay)
        self.assertIn("recipes", trial.checks)

    def test_tag_choices_keep_all_members_while_the_probe_tests_the_release_inputs(self):
        path = "addon/recipe/snack.json"
        choices = [{"tag": "provider:greens"}, "#addon:berries", {"tag": "addon:missing"},
                   {"item": "minecraft:beetroot"}]
        self.add("addon", {"addon/recipe/snack": recipe(choices), "addon/tags/item/berries": {
            "values": ["minecraft:sweet_berries"]
        }})
        self.add("provider", {"provider/tags/item/greens": {"values": ["minecraft:carrot"]}})
        releases = port_pack.catalog(self.entries, None)
        directory, reports, members, shared, _ = port_pack.generate(self.root, releases, [], {})
        _, resources = members["generated-addon"]
        normalized = json.loads(resources[path])
        self.assertEqual((directory / "crates/generated-addon/resources/data" / path).read_bytes(),
                         resources[path])
        union, = normalized["ingredients"]
        self.assertTrue(union.startswith("#addon:moddedmc/recipe_union/"))
        group = "addon/tags/item/" + union.split(":", 1)[1] + ".json"
        self.assertEqual(json.loads(resources[group])["values"], [
            {"id": "#addon:berries", "required": False},
            {"id": "#addon:missing", "required": False},
            {"id": "#provider:greens", "required": False},
            "minecraft:beetroot",
        ])
        self.assertEqual(reports["generated-addon"]["recipe_unions"], {path: [group]})
        base, = (r for r in shared["recipes"] if r["path"] == path and not r.get("variation"))
        self.assertEqual(base["inputs"][0], "#provider:greens,#addon:berries,#addon:missing,minecraft:beetroot")
        variants = {r["inputs"][0]: r["variation"] for r in shared["recipes"]
                    if r["path"] == path and r.get("variation")}
        self.assertTrue(variants["#addon:missing"]["optional"])
        self.assertTrue(variants["#provider:greens"]["optional"])
        self.assertIn("minecraft:sweet_berries", variants)
        self.assertIn("minecraft:beetroot", variants)
        self.assertNotIn(union, variants)

    def test_union_normalization_folds_duplicates_without_rewriting_unrelated_slots(self):
        choices = [{"tag": "demo:branches"}, "#demo:branches"]
        shaped = {"type": "minecraft:crafting_shaped", "pattern": ["AB"],
                  "key": {"A": choices, "B": [{"item": "minecraft:oak_planks"}, "minecraft:birch_planks"]},
                  "result": {"id": "minecraft:paper", "count": 3}}
        target, additions = port_recipe_choices.lower("demo/recipe/one.json", shaped)
        self.assertFalse(additions)
        self.assertEqual(target["key"]["A"], "#demo:branches")
        self.assertEqual(target["key"]["B"], shaped["key"]["B"])
        self.assertIs(shaped["key"]["A"], choices)
        self.assertEqual(target["result"], shaped["result"])
        self.assertIs(port_recipe_choices.lower("demo/recipe/one.json", target)[0], target)
        shapeless = recipe(["#demo:branches", "minecraft:stick"])
        path = "demo/recipe/two.json"
        target, additions = port_recipe_choices.lower(path, shapeless)
        self.assertEqual(len(additions), 1)
        self.assertEqual(port_recipe_choices.lower(path, recipe(["minecraft:stick", "#demo:branches"])),
                         (target, additions))

    def test_literal_item_wrapper_cannot_create_a_live_recipe_union(self):
        good = "addon/recipe/vegetable.json"
        bad = "addon/recipe/malformed.json"
        tag = "addon/tags/item/greens.json"
        valid = recipe([{"tag": "addon:greens"}, "minecraft:beetroot"])
        malformed = recipe(["minecraft:beetroot", {"item": "#addon:greens"}], count=2)
        for invalid in (malformed, recipe([{"item": "#addon:greens"}])):
            with self.assertRaises(ValueError):
                port_recipe_choices.lower(bad, invalid)
        self.add("addon", {good[:-5]: valid, bad[:-5]: malformed,
                           tag[:-5]: {"values": ["minecraft:carrot"]}})
        _, reports, members, shared, _ = port_pack.generate(
            self.root, port_pack.catalog(self.entries, None), [], {})
        resources = members["generated-addon"][1]
        self.assertIn(good, resources)
        self.assertIn(tag, resources)
        self.assertNotIn(bad, resources)
        unions = reports["generated-addon"]["recipe_unions"]
        self.assertEqual(set(unions), {good})
        self.assertEqual(shared["recipe_unions"], unions)
        self.assertEqual(set(resources), {good, tag, *unions[good]})
        row, = (r for r in reports["generated-addon"]["review"] if r["path"] == bad)
        self.assertIn("expected a namespaced item", row["reason"])
        self.assertIn("#addon:greens", row["reason"])
        self.assertNotIn(bad, [r["path"] for r in shared["recipes"]])

    def test_refuse_a_generated_union_if_a_sibling_already_declares_the_path(self):
        path = "addon/recipe/snack.json"
        source = recipe(["#leaves:green", "minecraft:beetroot"])
        _, tags = port_recipe_choices.lower(path, source)
        conflict, = tags
        self.add("addon", {path[:-5]: source, "addon/recipe/plain": recipe()})
        self.add("leaves", {conflict[:-5]: {"values": ["minecraft:stone"]}})
        _, reports, members, shared, _ = port_pack.generate(
            self.root, port_pack.catalog(self.entries, None), [], {})
        self.assertNotIn(path, members["generated-addon"][1])
        self.assertFalse(shared["recipe_unions"])
        row, = (r for r in reports["generated-addon"]["review"] if r["path"] == path)
        self.assertIn("collides", row["reason"])
        self.assertIn(conflict, row["reason"])
        self.assertEqual(json.loads(members["generated-leaves"][1][conflict]), {"values": ["minecraft:stone"]})

    def test_union_failure_is_not_silently_recreated_on_retry(self):
        path = "addon/recipe/snack.json"
        source = recipe(["#addon:green", "minecraft:beetroot"])
        _, tags = port_recipe_choices.lower(path, source)
        rejected, = tags
        self.add("addon", {path[:-5]: source, "addon/recipe/plain": recipe()})
        _, reports, members, shared, _ = port_pack.generate(
            self.root, port_pack.catalog(self.entries, None), [],
            {"generated-addon": {rejected: "live tag drift"}})
        self.assertEqual(set(members["generated-addon"][1]), {"addon/recipe/plain.json"})
        self.assertFalse(shared["recipe_unions"])
        row, = (r for r in reports["generated-addon"]["review"] if r["path"] == path)
        self.assertIn("live recipe tag check failed", row["reason"])

    def test_wrong_item_defaults_block_a_pack_even_with_successful_registration(self):
        self.add("demo", {})
        releases = port_pack.catalog(self.entries, None)
        releases["generated-demo"][1][2]["items"][0]["demo:cup"] = dict(
            label="Cup", model="demo:item/cup", components={}, crafting_remainder="minecraft:bowl")
        directory, _, members, shared, trial = port_pack.generate(self.root, releases, [], {})
        self.assertIn("port_check_items", (directory / "checks.txt").read_text())
        self.assertNotIn("probe", (directory / "gameplay.txt").read_text())
        self.assertEqual(port_suite.discrepancies(shared, trial.checks, "  ok: port_items 0 RYYY"), {})
        issues = port_suite.discrepancies(shared, trial.checks, "  ok: port_items 0 RYYV")
        with self.assertRaisesRegex(ValueError, "demo:cup crafting_remainder: different value"):
            port_pack.exclude_failed(directory, members, shared, issues, {})
        with self.assertRaisesRegex(ValueError, "incomplete items probe"):
            port_suite.discrepancies(shared, trial.checks, "")

    def test_mod_stonecutter_menu_checks_the_model_and_the_logical_result(self):
        self.add("addon", {"addon/recipe/sheet": dict(
            type="minecraft:stonecutting", ingredient="demo:plate", result={"id": "demo:sheet", "count": 2})})
        self.add("demo", {})
        releases = port_pack.catalog(self.entries, None)
        declarations = releases["generated-demo"][1][2]
        for item in ("plate", "sheet"):
            declarations["items"][0]["demo:" + item] = dict(
                label=item, model="demo:item/" + item, components={})
        directory, reports, _, _, _ = port_pack.generate(self.root, releases, [], {})
        self.assertFalse(reports["generated-addon"]["sample_review"])
        gameplay = (directory / "gameplay.txt").read_text()
        self.assertIn("slot 0 demo:plate 1", gameplay)
        self.assertIn("bot stonecut demo:sheet 2", gameplay)
        self.assertIn('Slot:9b,id:"demo:sheet",count:2', gameplay)

    def test_creative_catalog_uses_namespaces_and_only_generated_declarations(self):
        self.add("first", {}, mod="zinc")
        self.add("second", {}, mod="copper")
        releases = port_pack.catalog(self.entries, None)
        for package, namespace in (("first", "zinc"), ("second", "copper")):
            generated, skipped = releases["generated-" + package][1][2]["items"]
            for path in ("plate", "foil"):
                generated[f"{namespace}:{path}"] = dict(label=path, model=f"{namespace}:item/{path}", components={})
            skipped[f"{namespace}:coil"] = "custom item"
        plain = port_pack.generate(self.root, releases, [], {})[0]
        self.assertFalse(list(plain.rglob("creative.json")))
        directory, reports, _, _, _ = port_pack.generate(self.root, releases, [], {}, creative=True)
        path = "resources/assets/zinc/moddedmc/creative.json"
        self.assertIn(path, reports["generated-first"]["generated"])
        self.assertEqual(json.loads((directory / "crates/generated-first" / path).read_bytes()), ["plate", "foil"])
        script = (directory / "client-creative.txt").read_text()
        line = next(row for row in script.splitlines() if row.startswith("client assert_result "))
        self.assertEqual(json.loads(line.split(" ", 2)[2])["equals"],
                         ["copper:plate", "copper:foil", "zinc:plate", "zinc:foil"])
        with self.assertRaisesRegex(ValueError, "duplicate creative catalog"):
            port_catalog.entries({self.root / port / path: b"[]" for port in ("one", "two")}, {})
        with self.assertRaisesRegex(ValueError, "4096"):
            port_catalog.entries({self.root / path: json.dumps(list(range(4097))).encode()}, {})

    def test_headless_catalog_matches_both_registry_and_player_stack(self):
        package = self.root / "two-items.mmc"
        member = "assets/demo/moddedmc/creative.json"

        def pack(value, duplicate_member=False):
            with zipfile.ZipFile(package, "w") as archive:
                archive.writestr(member, json.dumps(value))
                if duplicate_member:
                    with warnings.catch_warnings():
                        warnings.simplefilter("ignore", UserWarning)
                        archive.writestr(member, "[]")
            return hashlib.sha256(package.read_bytes()).hexdigest()

        digest = pack(["b", "group/a.b"])
        body = port_catalog.registration_scenario(package, digest, "demo").decode()
        self.assertEqual(body.count("bot expect inventory-within 15 slot 36"), 2)
        self.assertLess(body.index("with demo:b"), body.index("with demo:group/a.b"))
        self.assertIn("clear tabqa demo:group/a.b 0", body)
        self.assertIn(r"expect inventory ok slot 36 demo:group/a\.b 1", body)
        self.assertIn("mods target/mods/two-items.mmc", body)
        for sha, ns, why in [("0" * 64, "demo", "differs"), ("00", "demo", "complete"),
                             (digest, "missing", "one bounded"), (digest, "minecraft", "namespace")]:
            with self.subTest(why=why), self.assertRaisesRegex(ValueError, why):
                port_catalog.registration_scenario(package, sha, ns)
        for value, why in [([], "4096"), (["a"] * 4097, "4096"), (["a", "a"], "duplicate Creative"),
                           ([{"item": "a", "components": {}}], "separate fixture"),
                           (["a/../b"], "plain item"), (["a b"], "plain item")]:
            with self.subTest(value=str(value)[:12]), self.assertRaisesRegex(ValueError, why):
                port_catalog.registration_scenario(package, pack(value), "demo")
        for value, duplicate in [(["a"], True), (["a" * (512 * 1024)], False)]:
            with self.assertRaisesRegex(ValueError, "one bounded"):
                port_catalog.registration_scenario(package, pack(value, duplicate), "demo")

    def test_use_the_final_server_pack_to_select_client_blocks(self):
        cache = self.root / "cache/moddedmc"
        cache.mkdir(parents=True)
        registry = ["demo:oak", "demo:pine", "demo:willow", "demo:wall"]
        report = {"blocks": {key: dict(kind="wall" if key.endswith("wall") else "slab",
                                      variants=[["" if key.endswith("wall") else "type=bottom",
                                                 "demo:block/wood", 0, 0]]) for key in registry}}
        with zipfile.ZipFile(cache / "resource-pack-test.zip", "w") as archive:
            archive.writestr("assets/moddedmc/moddedmc/creative-v1.bin", b"catalog")
            for key in registry:
                archive.writestr("assets/demo/items/" + key.split(":")[1] + ".json", "{}")
            archive.writestr("assets/demo/models/block/wood.json", "{}")
            archive.writestr("assets/demo/items/moddedmc/multipart/wall.json", "{}")
            archive.writestr("assets/demo/items/moddedmc/display/pine/0.json", "{}")
        port_catalog.capture(self.root, self.root, registry, report)
        scenario = (self.root / port_catalog.SCENARIO).read_text()
        self.assertIn("demo:oak[type=bottom,waterlogged=false]", scenario)
        self.assertIn('"expected": "demo:block/wood"', scenario)
        self.assertIn('"model": "demo:moddedmc/display/pine/0"', scenario)
        self.assertIn('"model": "demo:moddedmc/multipart/wall"', scenario)
        self.assertEqual(scenario.count("cmd setblock "), 3)
        self.assertEqual(report["client"]["entries"], 4)
        with self.assertRaisesRegex(ValueError, "missing packaged item"):
            port_catalog.capture(self.root, self.root, [*registry, "demo:missing"], report)
        report["blocks"]["demo:oak"]["variants"].append(["type=top", "demo:block/missing", 0, 0])
        with self.assertRaisesRegex(ValueError, "missing packaged model"):
            port_catalog.capture(self.root, self.root, registry, report)
        with zipfile.ZipFile(cache / "resource-pack-test.zip", "a") as archive:
            archive.writestr("assets/demo/models/item/oak.json", '{"parent":"moddedmc:block/placeholder"}')
        with self.assertRaisesRegex(ValueError, "placeholder.*oak"):
            port_catalog.capture(self.root, self.root, registry, report)

    def test_follow_model_parents_to_local_art_without_guessing_a_version(self):
        report = dict(items={"demo:plate": {}}, blocks={})
        source = self.root / "mod.jar"
        with zipfile.ZipFile(source, "w") as archive:
            archive.writestr("assets/demo/models/item/plate.json", '{"parent":"common:item/food"}')
        parent = self.root / "parent.jar"
        with zipfile.ZipFile(parent, "w") as archive:
            archive.writestr("assets/common/models/item/food.json", json.dumps({
                "parent": "minecraft:item/generated", "textures": {"layer0": "kitchen:item/plate", "other": "#layer0"}
            }))
        variants = [self.root / name for name in ("art.jar", "older.jar")]
        for variant in variants:
            with zipfile.ZipFile(variant, "w") as archive:
                archive.writestr("assets/kitchen/textures/item/plate.png", variant.name)
        with self.assertRaisesRegex(ValueError, "missing assets/kitchen/textures/item/plate.png"):
            port_art.resolve(report, [source], [], [parent])
        self.assertEqual(port_art.resolve(report, [source], [], [*variants[:1], parent]), [parent, variants[0]])
        with self.assertRaisesRegex(ValueError, "multiple archives supply kitchen"):
            port_art.resolve(report, [source], [], [parent, *variants])
        self.assertEqual(port_art.resolve(report, [source, variants[1]], [], [parent, *variants]), [parent])
        self.assertEqual(port_art.resolve(report, [source], [variants[1]], [parent]), [parent])

    def test_review_only_jar_cannot_enable_a_recipe(self):
        self.add("unported", {})
        self.add("addon", {"addon/recipe/plain": recipe(), "addon/recipe/optional": recipe(requires="unported")})
        directory, reports, members, _, _ = port_pack.generate(
            self.root, port_pack.catalog(self.entries, None), [], {})
        self.assertEqual(list(members), ["generated-addon"])
        self.assertFalse(reports["generated-addon"]["conditions"]["addon/recipe/optional.json"]["active"])
        self.assertNotIn("generated-unported", (directory / "Cargo.toml").read_text())

    def test_all_stations_keeps_the_same_pack_but_visits_every_supported_recipe(self):
        colors = ["red", "orange", "yellow", "lime", "green", "blue", "purple", "white", "black"]
        recipes = {f"addon/recipe/{color}_{kind}": recipe(f"minecraft:{color}_{kind}")
                   for color in colors for kind in ("wool", "concrete")}
        recipes["addon/recipe/optional"] = recipe(requires="missing")
        recipes["addon/recipe/unknown"] = recipe("missing:thing")
        self.add("addon", recipes)
        releases = port_pack.catalog(self.entries, None)
        _, reports, _, _, sampled = port_pack.generate(self.root, releases, [], {})
        sample = reports["generated-addon"]
        self.assertEqual(len(sample["examples"]), 2)
        self.assertEqual(len(sample["sample_review"]), 16)
        directory, reports, _, _, full = port_pack.generate(self.root, releases, [], {}, all_stations=True)
        report = reports["generated-addon"]
        self.assertEqual(full.resources, sampled.resources)
        self.assertEqual(report["active_data"], 19)
        self.assertEqual(report["unselected"], ["addon/recipe/unknown.json"])
        self.assertEqual({case["path"] for case in report["examples"]}, full.resources.keys())
        self.assertFalse(report["sample_review"])
        self.assertEqual((directory / "gameplay.txt").read_text().count("bot inventory-click 0 left"), 18)

    def test_no_winner_on_overlap_but_unrelated_data_still_runs(self):
        path = "minecraft/recipe/bone_meal"
        tag = "c/tags/item/parts"
        self.add("one", {path: recipe(count=2), "one/recipe/plain": recipe(),
                         tag: {"values": ["minecraft:stick"]}})
        self.add("two", {path: recipe(count=3), tag: {"values": [
            {"id": "minecraft:stick", "required": False}, "minecraft:stone"]},
                         "two/recipe/plain": recipe("minecraft:stone")})
        _, reports, members, shared, _ = port_pack.generate(self.root, port_pack.catalog(self.entries, None), [], {})
        self.assertEqual(len(members), 2)
        for report in reports.values():
            self.assertIn("review resource shared by", report["review"][0]["reason"])
            self.assertNotIn(path + ".json", report["resources"])
        self.assertEqual({r["member"]: r["required"] for r in shared["tags"]},
                         {"minecraft:stick": True, "minecraft:stone": True})
        second = json.loads(members["generated-two"][1][tag + ".json"])
        self.assertFalse(second["values"][0]["required"])

    def test_shared_tag_retry_preserves_unaffected_port_and_optional_declarations(self):
        tag = "minecraft/tags/block/logs_that_burn"
        key = "#one:branches"
        self.add("one", {tag: {"values": [key]}, "one/recipe/plain": recipe()})
        self.add("two", {tag: {"values": ["minecraft:oak_log", {"id": key, "required": False}]},
                         "two/recipe/plain": recipe("minecraft:stone")})
        releases = port_pack.catalog(self.entries, None)
        directory, _, members, shared, _ = port_pack.generate(self.root, releases, [], {})
        self.assertEqual(shared["tag_preflight"]["missing"][0]["provider"], "one/tags/block/branches.json")
        for check in shared["tags"]:
            check["status"] = "unknown member" if check["member"] == key else "present"
        exclusions = {}
        issues = {tag + ".json": "unknown member"}
        port_pack.exclude_failed(directory, members, shared, issues, exclusions)
        self.assertEqual(set(exclusions), {"generated-one"})
        _, reports, kept, retry, _ = port_pack.generate(self.root, releases, [], exclusions)
        self.assertEqual(retry["tag_preflight"]["missing"], [])
        self.assertEqual(len(kept), 2)
        self.assertIn(key, reports["generated-one"]["review"][0]["reason"])
        self.assertEqual({r["member"]: r["required"] for r in retry["tags"]},
                         {key: False, "minecraft:oak_log": True})
        with self.assertRaisesRegex(ValueError, "review"):
            port_pack.exclude_failed(directory, members, {}, issues, {})

    def test_tag_preflight_checks_only_unsatisfied_slots_and_cites_failed_providers(self):
        self.add("wood", {"wood/tags/block/poles": {"values": ["minecraft:oak_log"]},
                          "wood/tags/item/poles": {"values": ["wood:custom"]},
                          "wood/tags/item/boards": {"values": ["minecraft:stick"]}})
        self.add("addon", {"addon/recipe/wand": recipe("#wood:poles"),
                           "addon/recipe/tool": recipe(["#wood:poles", "minecraft:stick"]),
                           "addon/recipe/extra": recipe(["#wood:poles", "#wood:boards"]),
                           "addon/recipe/plain": recipe("#c:planks"),
                           "addon/recipe/handle": recipe("#support:handles"),
                           "addon/tags/block/fences": {"values": ["#wood:poles"]},
                           "addon/tags/item/fences": {"values": ["#wood:poles", "#minecraft:planks"]}})
        dependency = self.root / "support.mmc"
        with zipfile.ZipFile(dependency, "w") as archive:
            archive.writestr("mod.json", '{"id":"support"}')
            archive.writestr("data/support/tags/item/handles.json", '{"values":["minecraft:stick"]}')
        with patch.object(port_tags, "builtin_tags", return_value={"c/tags/item/planks.json",
                                                                   "minecraft/tags/item/planks.json"}):
            _, reports, _, checks, _ = port_pack.generate(self.root, port_pack.catalog(self.entries, None),
                                                         [dependency], {})
        missing, = checks["tag_preflight"]["missing"]
        self.assertEqual(missing["provider"], "wood/tags/item/poles.json")
        self.assertEqual(missing["consumers"], ["addon/recipe/wand.json", "addon/tags/item/fences.json"])
        self.assertEqual(missing["skipped"][0]["missing_item"], "wood:custom")
        self.assertIn("addon/recipe/wand.json", reports["generated-addon"]["resources"])
        self.assertEqual(port_tags.compare_preflight(checks["tag_preflight"], {
            "addon/recipe/wand.json": "unresolved ingredient tag", "other": "changed material"}),
            dict(matched=1, extra=["addon/tags/item/fences.json"], missed=["other"]))

    def test_joint_retry_records_failed_inputs_even_after_a_smaller_pack_passes(self):
        self.add("demo", {"demo/recipe/plain": recipe(), "demo/recipe/missing": recipe("#other:sticks")})
        path = "demo/recipe/missing.json"
        args = SimpleNamespace(dependency=[], all_stations=False, catalog=False, verify=True)

        def check(directory, report, trial, args, *, members):
            log = "[mods] SHA256 " + "a" * 64 + " generated-demo.mmc\n"
            (directory / "scenario.log").write_text(log)
            play = directory / (directory.name + "-play")
            play.mkdir()
            (play / "scenario.log").write_text(log)
            return {path: "unresolved ingredient tag"} if path in trial.resources else {}

        with patch.object(port_pack.port_server, "pin", return_value={}), patch.object(
                port_suite, "checked_issues", side_effect=check):
            port_pack.assemble(self.root, port_pack.catalog(self.entries, None), args)
        first, second = json.loads((self.root / "attempts.json").read_bytes())
        self.assertEqual(first["first"]["path"], path)
        self.assertEqual(first["packages"]["generated-demo"], "a" * 64)
        self.assertEqual(second["excluded"]["generated-demo"], [path])
        self.assertEqual(second["status"], "verified subset")
        self.assertEqual(first["resources"]["generated-demo"], 2)
        self.assertEqual(second["resources"]["generated-demo"], 1)

    def test_single_release_machine_script_survives_switching_between_trial_modes(self):
        self.add("demo", {"demo/recipe/campfire": dict(
            type="minecraft:campfire_cooking", ingredient="minecraft:rotten_flesh",
            cookingtime=100, result={"id": "minecraft:leather"})})
        releases = port_pack.catalog(self.entries, None)
        directory, _, _, shared, _ = port_pack.generate(self.root, releases, [], {})
        single = self.root / "single"
        single.mkdir()
        report, _ = port_project.generate(single, releases["generated-demo"][1], [])
        self.assertIn("minecraft:campfire", (directory / "gameplay.txt").read_text())
        self.assertEqual(report["gameplay_sha256"], shared["gameplay_sha256"])

    def test_verified_directory_is_published_only_after_all_gameplay_hashes_match(self):
        mods = self.root / "mods"
        mods.mkdir()
        members = {name: (dict(sha256="a" * 64), {}) for name in ("one", "two")}
        for name in members:
            (mods / f"{name}.mmc").write_bytes(name.encode())
        played = {n: port_pack.port_server.digest(mods / f"{n}.mmc") for n in members}
        shared = dict(played=played, dependencies={}, gameplay_sha256="b" * 64)
        (mods / "two.mmc").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "two differs"):
            port_pack.artifacts(self.root, self.root, members, shared)
        self.assertFalse((self.root / "verified").exists())
        (mods / "two.mmc").write_bytes(b"two")
        port_pack.artifacts(self.root, self.root, members, shared)
        pack = json.loads((self.root / "verified/pack.json").read_bytes())
        self.assertEqual({n: p["sha256"] for n, p in pack["packages"].items()}, played)

    def test_pot_conflicts_ignore_order_and_container_but_keep_ingredient_multiplicity(self):
        dep = self.root / "farmersdelight.mmc"
        with zipfile.ZipFile(dep, "w") as package:
            package.writestr("mod.json", '{"id":"farmersdelight"}')
        inputs = ["minecraft:apple", "minecraft:sugar"]
        pot = dict(type="farmersdelight:cooking", ingredients=inputs, result=dict(id="minecraft:bread"))
        self.add("early", {"early/recipe/a": pot, "early/recipe/b": dict(pot, ingredients=inputs * 2)})
        self.add("late", {"late/recipe/c": dict(pot, ingredients=inputs[::-1], container={"id": "minecraft:bowl"}),
                          "late/recipe/d": recipe()})
        directory, reports, _, shared, _ = port_pack.generate(self.root, port_pack.catalog(self.entries, None), [dep], {})
        self.assertEqual([r["path"] for r in shared["cases"]], ["early/recipe/b.json"])
        for report in reports.values():
            self.assertIn("review shared farmersdelight:cooking inputs", report["review"][0]["reason"])
        self.assertIn('RecipesUsed:{"early:b":1}', (directory / "gameplay.txt").read_text())

    def test_competing_campfire_inputs_are_reported_without_dropping_other_cases(self):
        def campfire(result, ticks):
            return dict(type="minecraft:campfire_cooking", ingredient="minecraft:rotten_flesh",
                        cookingtime=ticks, result={"id": result})

        self.add("early", {"early/recipe/campfire": campfire("minecraft:leather", 100),
                           "early/recipe/plain": recipe()})
        self.add("late", {"late/recipe/campfire": campfire("minecraft:rabbit_hide", 600),
                          "late/recipe/plain": recipe("minecraft:coal")})
        _, reports, members, shared, _ = port_pack.generate(self.root, port_pack.catalog(self.entries, None), [], {})
        self.assertEqual(len(members), 2)
        self.assertEqual(shared["cases"], [])
        for report in reports.values():
            self.assertIn("review shared campfire inputs", report["review"][0]["reason"])
            self.assertEqual(len(report["resources"]), 1)

    def test_separate_fan_addons_use_distinct_result_counters(self):
        sample = dict(machine="create:haunting", products=[dict(id="minecraft:ink_sac", min=1, max=1)], stacks=[1])
        scripts = list(port_pack.machines([dict(sample, input=f"minecraft:{dye}_dye", path=f"demo/recipe/{dye}.json")
                                           for dye in ("black", "gray")]))
        self.assertEqual(len(scripts), 1)
        self.assertIn("#fixed0_0_0 port_fan matches 1", scripts[0])
        self.assertIn("#fixed1_1_0 port_fan matches 1", scripts[0])

    def test_duplicate_crate_output_and_ambiguous_ids_are_rejected(self):
        self.add("acme-test", {})
        self.add("acme_test", {})
        with self.assertRaisesRegex(ValueError, "duplicate native library"):
            port_pack.catalog(self.entries, None)
        self.entries.pop()
        self.add("different", {}, mod="acme-test")
        with self.assertRaisesRegex(ValueError, "ambiguous provider"):
            port_pack.generate(self.root, port_pack.catalog(self.entries, None), [], {})
