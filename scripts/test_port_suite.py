"""Exercise the batch workflow using small archives without launching a Minecraft server."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_project
import port_suite
import port_depot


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
        source = port_project.identity(pairs[0][0], pairs[0][1][1])
        self.assertEqual(port_project.package_id(pairs[0][0], source), "generated-sample")
        report, trial = port_project.generate(self.directory, pairs[2][1], [])
        self.assertIsNone(trial)
        self.assertFalse((self.directory / "crates").exists())

    def test_project_identity_uses_verified_metadata_not_reopened_declarations(self):
        from port_jar import Release

        source = self.archive("identity.jar", {"fabric.mod.json": {"id": "first"},
                                               "data/sample/recipe/paper.json": CRAFT})
        release = Release(source)
        entry = {"jar": str(source)}
        self.assertEqual(port_project.identity(entry, release), {"mods": ["first"]})
        self.archive("identity.jar", {"fabric.mod.json": {"id": "replacement"},
                                     "data/sample/recipe/paper.json": CRAFT})
        with self.assertRaisesRegex(ValueError, "metadata bytes changed since release analysis"):
            port_project.identity(entry, release)

        metadata_less = self.archive("data.zip", {"data/sample/recipe/paper.json": CRAFT})
        self.assertEqual(port_project.identity({"jar": str(metadata_less)}, Release(metadata_less)),
                         {"namespaces": ["sample"]})

    def test_shared_port_stage_does_not_admit_replaced_mod_identity(self):
        import port_probe
        from port_jar import Release

        packages = self.root / "packages"
        packages.mkdir()
        port = self.root / "sample"
        port.mkdir()
        # Owned stand-in bytes: stage_releases only copies and hashes them.
        package = packages / "sample.mmc"
        package.write_bytes(b"synthetic native package fixture")
        first = self.archive("first.jar", {"fabric.mod.json": {"id": "first"}})
        second = self.archive("second.jar", {"fabric.mod.json": {"id": "second"},
                                             "data/sample/recipe/paper.json": CRAFT})
        entries = [{"jar": str(path), "port": str(port)} for path in (first, second)]

        def staged(name, releases):
            directory = self.root / name
            directory.mkdir()
            return directory, port_probe.stage_releases(
                entries, directory, packages, "probe", [(release, None) for release in releases])

        distinct = [Release(first), Release(second)]
        directory, stream = staged("distinct", distinct)
        reports = list(stream)
        self.assertEqual([report["sha256"] for report, _, _ in reports], [release.sha256 for release in distinct])
        self.assertEqual(reports[0][0]["package_sha256"], reports[1][0]["package_sha256"])
        self.assertEqual((directory / "mods/sample.mmc").read_bytes(), package.read_bytes())

        self.archive("second.jar", {"fabric.mod.json": {"id": "first"},
                                    "data/sample/recipe/paper.json": CRAFT})
        duplicate = [Release(first), Release(second)]
        self.assertNotEqual(duplicate[0].sha256, duplicate[1].sha256)
        _, stream = staged("duplicate", duplicate)
        next(stream)
        with self.assertRaisesRegex(ValueError, "multiple releases of Java mod first"):
            next(stream)

        # The preverified second source was a duplicate, even though its
        # reopened metadata now advertises a distinct ID.
        self.archive("second.jar", {"fabric.mod.json": {"id": "replacement"},
                                    "data/sample/recipe/paper.json": CRAFT})
        _, stream = staged("substituted", duplicate)
        first_report, _, _ = next(stream)
        self.assertEqual(first_report["sha256"], duplicate[0].sha256)
        with self.assertRaisesRegex(ValueError, "metadata bytes changed since release analysis"):
            next(stream)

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
                         {"requires registered items from elsewhere", "live check: no match", "invalid loader condition list"})
        checks = (self.directory / "checks.txt").read_text()
        self.assertRegex(checks, r"await-all 30 .*registered command /port_check_tags")
        self.assertLess(checks.index("registered command /port_check_tags"), checks.index("cmd port_check_recipes"))
        self.assertIn("cmd port_check_tags", checks)
        gameplay = (self.directory / "gameplay.txt").read_text()
        self.assertNotIn("probe", gameplay)
        self.assertIn("bot inventory-click 0 left", gameplay)
        self.assertIn("minecraft:campfire", gameplay)
        self.assertIn("tick sprint 9t", gameplay)

    def test_item_maps_reach_the_generated_package_and_trials_without_claiming_custom_items(self):
        jar = self.archive("map.jar", {
            "fabric.mod.json": {"id": "demo"},
            "data/neoforge/data_maps/item/compostables.json": {"values": {
                "demo:apple": {"chance": 0.65}, "demo:custom": 1.0,
                "demo:other": {"chance": 0.5, "can_villager_compost": True},
            }},
            "data/neoforge/data_maps/item/furnace_fuels.json": {"values": {
                "demo:apple": {"burn_time": 160}, "demo:other": 2147483647,
            }},
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        original = pair[2]["items"][0]
        for key in ("apple", "other"):
            original["demo:" + key] = dict(label=key.title(), model=f"demo:item/{key}", components={})
        report, trial = port_project.generate(self.directory, pair, [])
        row = {}
        port_suite.summarize(row, report)
        self.assertEqual((row["fuels"], row["compostables"]), (1, 1))
        self.assertEqual({r["item"] for r in report["review"]}, {"demo:custom", "demo:other"})
        self.assertEqual(len(report["review"]), 3)
        self.assertEqual(original["demo:apple"]["components"], {})
        self.assertFalse(trial.resources)
        rust = self.directory / "crates/generated-demo/src"
        code = (rust / "lib.rs").read_text()
        self.assertLess(code.index("release_items::register("), code.index("release_item_maps::register("))
        self.assertIn('("demo:apple", 0.65)', (rust / "release_item_maps.rs").read_text())
        self.assertIn('"minecraft:cooking_fuel": {"burn_time": 160}', (rust / "release_items.rs").read_text())
        script = (self.directory / "gameplay.txt").read_text()
        self.assertIn("minecraft:composter[level=1]", script)
        self.assertIn("lit_total_time:160s", script)

    def test_ingredient_alternatives_are_extra_checks_not_extra_recipes(self):
        jar = self.archive("choices.jar", {
            "data/demo/recipe/parts.json": dict(CRAFT, ingredients=[["stick", "coal"], "#demo:pieces"]),
            "data/demo/recipe/special.json": dict(CRAFT, custom_rule=True),
            "data/demo/tags/item/pieces.json": {"values": ["minecraft:stone", "minecraft:cobblestone"]},
        })
        report, trial = self.generate(jar)
        row = {}
        port_suite.summarize(row, report)
        self.assertEqual((row["recipes"], row["matcher_checks"]), (1, 5))
        self.assertEqual(len(trial.checks["recipes"]), 5)
        self.assertEqual({c["variation"]["choice"] for c in report["recipes"] if c["variation"]},
                         {"minecraft:stick", "minecraft:coal", "minecraft:stone", "minecraft:cobblestone"})
        self.assertIn("custom_rule", report["review"][0]["reason"])

    def test_optional_item_checks_need_independent_live_registration_evidence(self):
        jar = self.archive("mixed.jar", {
            "data/demo/recipe/parts.json": dict(CRAFT, ingredients=["#demo:parts"] * 2),
            "data/demo/tags/item/parts.json": {"values": [
                "minecraft:stone", {"id": "#demo:extra", "required": False}]},
            "data/demo/tags/item/extra.json": {"values": [{"id": "other:part", "required": False}]},
        })
        report, trial = self.generate(jar)
        self.assertEqual(len(report["recipes"]), 3)
        self.assertFalse(report["ingredient_review"])
        variant = report["recipes"][-1]
        self.assertEqual(variant["inputs"][:2], ("other:part", "other:part"))
        self.assertTrue(variant["variation"]["optional"])
        # The child tag comes first, then the literal and the nested tag.
        def run(recipe_codes, tags):
            log = f"  ok: port_recipes 0 {recipe_codes}\n  ok: port_tags 0 {tags}\n"
            return port_suite.discrepancies(report, trial.checks, log)

        path = "demo/recipe/parts.json"
        self.assertEqual(run("YYU", "UYR"), {})
        self.assertEqual(variant["status"], "optional absent")
        self.assertEqual(run("YYU", "YYY"), {path: "unknown input"})
        self.assertEqual(run("YYW", "YYY"), {path: "wrong result"})
        self.assertEqual(run("YYY", "YYY"), {})
        self.assertIn("demo/tags/item/extra.json", run("YYY", "NYY"))
        self.assertEqual(run("TYU", "UYR")[path], "unresolved ingredient tag")

    def test_required_leaf_is_not_excused_by_an_optional_occurrence(self):
        jar = self.archive("overlapping-tags.jar", {
            "data/demo/recipe/parts.json": dict(CRAFT, ingredients=["#demo:parts"]),
            "data/demo/tags/item/parts.json": {"values": [
                "minecraft:stone", "#demo:required", {"id": "#demo:optional", "required": False}]},
            "data/demo/tags/item/required.json": {"values": ["minecraft:paper"]},
            "data/demo/tags/item/optional.json": {"values": [
                {"id": "minecraft:paper", "required": False},
                {"id": "other:bonus", "required": False}]},
        })
        report, trial = self.generate(jar)
        self.assertFalse(report["ingredient_review"])
        variants = {c["variation"]["choice"]: c for c in report["recipes"] if c["variation"]}
        self.assertEqual(set(variants), {"minecraft:stone", "minecraft:paper", "other:bonus"})
        self.assertNotIn("optional", variants["minecraft:paper"]["variation"])
        self.assertTrue(variants["other:bonus"]["variation"]["optional"])

        # A genuine optional absence can be excused, but the same evidence
        # from an optional occurrence does not make a required witness optional.
        missing = {"minecraft:paper", "other:bonus"}
        recipe_codes = "".join(
            "U" if c["variation"] and c["variation"]["choice"] in missing else "Y"
            for c in report["recipes"])
        tag_codes = "".join("Y" if group[0]["member"] == "minecraft:stone"
                            else "R" if group[0]["member"].startswith("#")
                            else "U" for group in trial.checks["tags"])
        log = f"  ok: port_recipes 0 {recipe_codes}\n  ok: port_tags 0 {tag_codes}\n"
        issues = port_suite.discrepancies(report, trial.checks, log)
        self.assertEqual(variants["minecraft:paper"]["status"], "unknown input")
        self.assertEqual(variants["other:bonus"]["status"], "optional absent")
        self.assertEqual(issues["demo/recipe/parts.json"], "unknown input")
        self.assertEqual(issues["demo/tags/item/required.json"], "unknown member")

    def test_required_provenance_does_not_change_explicit_union_tag_branches(self):
        # The same ID appears with two requirements in the authored local
        # tags. Intentionally optional synthetic union tag branches still
        # retain their independent unresolved-tag witness.
        from types import SimpleNamespace

        source = SimpleNamespace(data={
            "demo/tags/item/first.json": ({"values": ["other:part", {
                "id": "other:part", "required": False}]}, b""),
            "demo/tags/item/second.json": ({"values": [
                {"id": "other:part", "required": False},
                {"id": "other:bonus", "required": False}]}, b""),
        }, issues={})
        spec = "#demo:first,#demo:second"
        flags, review = {}, []
        choices = dict(port_project.matcher.ingredient_choices(
            (spec,), source, "demo/recipe/parts.json", review, live_optional=flags,
            union_options={frozenset(spec.split(","))}))
        self.assertFalse(review)
        self.assertEqual(set(choices[spec]), {"#demo:first", "#demo:second", "other:part", "other:bonus"})
        self.assertEqual(flags[spec], {"#demo:first", "#demo:second", "other:bonus"})

    def test_external_groups_use_the_live_tag_and_keep_local_examples(self):
        jar = self.archive("external.jar", {
            "data/demo/recipe/parts.json": dict(CRAFT, ingredients=["#demo:parts"]),
            "data/demo/tags/item/parts.json": {"values": [
                "minecraft:red_dye", {"id": "#c:dyes/red", "required": False}]},
        })
        report, trial = self.generate(jar)
        self.assertEqual([r["inputs"][0] for r in report["recipes"]],
                         ["#demo:parts", "#c:dyes/red", "minecraft:red_dye"])
        absent = "  ok: port_recipes 0 YTY\n  ok: port_tags 0 YU\n"
        self.assertEqual(port_suite.discrepancies(report, trial.checks, absent), {})
        present = "  ok: port_recipes 0 YNY\n  ok: port_tags 0 YY\n"
        self.assertEqual(port_suite.discrepancies(report, trial.checks, present),
                         {"demo/recipe/parts.json": "no match"})

    def test_no_provider_for_an_entire_ingredient_stays_out_of_the_artifact(self):
        jar = self.archive("only.jar", {
            "data/demo/recipe/parts.json": dict(CRAFT, ingredients=["#demo:parts"]),
            "data/demo/tags/item/parts.json": {"values": [{"id": "other:part", "required": False}]},
        })
        report, trial = self.generate(jar)
        log = "  ok: port_recipes 0 TU\n  ok: port_tags 0 U\n"
        path = "demo/recipe/parts.json"
        self.assertEqual(port_suite.discrepancies(report, trial.checks, log), {path: port_suite.NO_OPTIONAL_INPUT})
        self.assertEqual(report["unavailable"], {path: ["#demo:parts"]})
        report["unpackaged"] = [path]
        self.assertEqual(port_suite.discrepancies(report, trial.checks, log), {path: "missing packaged recipe"})
        report["recipes"][0]["inputs"] = ["#demo:parts,minecraft:stick"]
        self.assertFalse(port_suite.optional_inputs(report))

    def test_saw_visits_matching_stonecutting_outputs_before_the_create_recipe(self):
        case = dict(machine="create:cutting", path="demo/recipe/cut.json", input="minecraft:dripstone_block",
                    output="minecraft:pointed_dripstone", ticks=500, count=2)
        row = dict(type="minecraft:stonecutting", inputs=[case["input"]], output=case["output"],
                   path="other/recipe/recover.json", count=3)
        port_depot.saw_cycles([case], [row, row, dict(row, inputs=["#other:materials"]),
                                       dict(row, output="minecraft:flint", path="other/recipe/flint.json")])
        script = "\n".join(port_depot.depot_steps([case]))
        self.assertEqual(script.count("create:mechanical_saw["), 1)
        self.assertEqual(script.count('Item:{id:"minecraft:dripstone_block",count:1}'), 2)
        prior = script.index('Item:{id:"minecraft:pointed_dripstone",count:3}')
        fresh = script.index("cmd setblock 2 152 4 create:depot", prior)
        self.assertLess(fresh, script.index('Item:{id:"minecraft:pointed_dripstone",count:2}'))

    def test_only_isolated_absent_machine_products_can_be_set_aside(self):
        path = "demo/recipe/crushing.json"
        cases = [{"path": path}]
        command = "cmd execute if score #hit1_0 port_hits matches 1.."
        wait = "await 3 ^Test passed$"
        failure = "  FAIL: no line matches /^Test passed$/"
        script = f"# {path} minecraft:dirt\n{command}\n{wait}\n"
        log = f"> {command}\n> {wait}\n{failure}\n> stop\n1 check(s) failed; log: here\n"
        self.assertEqual(port_suite.missing_products(script, log, cases),
                         {path: "no observed machine output for minecraft:dirt"})
        for broken in (log.replace(command, "cmd tick sprint 20t"), log + "crash\n",
                       log.replace("1 check", "2 check"), failure + "\n" + log):
            self.assertFalse(port_suite.missing_products(script, broken, cases))
        self.assertFalse(port_suite.missing_products(script, log, []))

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

    def test_smithing_uses_template_base_addition_and_checks_consumption(self):
        source = self.archive("smithing.zip", {
            "data/sample/recipe/up.json": dict(type="minecraft:smithing_transform",
                                               template="minecraft:netherite_upgrade_smithing_template",
                                               base="minecraft:diamond_pickaxe", addition="minecraft:netherite_ingot",
                                               result=dict(id="minecraft:netherite_pickaxe")),
        })
        report, trial = self.generate(source)
        self.assertEqual(len(trial.checks["recipes"]), 1)
        script = (self.directory / "gameplay.txt").read_text()
        self.assertIn("minecraft:smithing_table", script)
        for slot, item in enumerate(("netherite_upgrade_smithing_template", "diamond_pickaxe", "netherite_ingot")):
            self.assertIn(f"inventory.{slot} with minecraft:{item}", script)
            self.assertIn(f"slot {slot} minecraft:air 0", script)
        self.assertIn('Slot:18b,id:"minecraft:netherite_pickaxe",count:1', script)
        self.assertFalse(report["sample_review"])

    def test_matcher_only_recipe_stays_in_the_work_list_even_when_selected(self):
        source = self.archive("smelting.zip", {
            "data/sample/recipe/up.json": dict(type="minecraft:smelting", ingredient="#outside:sand",
                                               result=dict(id="minecraft:glass")),
        })
        report, trial = self.generate(source)
        self.assertEqual(len(trial.checks["recipes"]), 1)
        row = dict(jar=str(source), attempts=["case"], status="generated")
        port_suite.summarize(row, report)
        self.assertEqual((row["recipes"], row["station_recipes"], row["matcher_only"], row["unselected"]),
                         (1, 0, 1, 0))
        port_suite.save(self.directory / "evidence.json", report)
        port_suite.follow_up(self.root, [row])
        self.assertIn("outside:sand", json.loads((self.root / "work.json").read_bytes())[0]["reason"])
        self.assertTrue((self.root / "plan.json").is_file())

    def test_stonecutter_checks_the_resolved_stack_for_tag_inputs(self):
        cut = dict(type="minecraft:stonecutting", ingredient="#sample:boards", result=dict(id="minecraft:chest"))
        source = self.archive("cut.zip", {
            "data/sample/tags/item/boards.json": {"values": ["minecraft:spruce_planks"]},
            "data/sample/recipe/chest.json": cut,
        })
        report, _ = self.generate(source)
        self.assertEqual(report["examples"][0]["input"], "minecraft:spruce_planks")
        self.assertIn("bot stonecut minecraft:chest 1", (self.directory / "gameplay.txt").read_text())

    def test_handoff_keeps_failures_separate_from_review_and_ranks_shared_work(self):
        results = [dict(jar="broken.jar", status="failed")]
        for package in ("first", "second"):
            gaps = [dict(kind="recipe", reason="requires mod", path="x.json")]
            if package == "first":
                gaps += [dict(kind="item", reason="custom", path=str(i)) for i in range(4)]
            results.append(dict(jar=package + ".jar", package="generated-" + package, attempts=[package],
                                status="generated", java_files=0, review=len(gaps), other_data=0, ingredient_review=0))
            port_suite.save(self.root / package / "evidence.json", dict(review=gaps))
        port_suite.follow_up(self.root, results)
        self.assertEqual(port_suite.inputs([self.root / "retry.json"]), [{"jar": "broken.jar"}])
        self.assertEqual([r["port"] for r in port_suite.inputs([self.root / "plan.json"])],
                         ["mods/first", "mods/second"])
        jobs = json.loads((self.root / "work.json").read_bytes())
        self.assertEqual([j["reason"] for j in jobs], ["requires mod", "custom"])

    def test_installed_replays_generated_tests_without_replacing_or_building_the_port(self):
        condition = {"type": "neoforge:mod_loaded", "modid": "other"}
        resources = {
            "data/demo/recipe/default.json": CRAFT,
            "data/demo/recipe/missing.json": CRAFT,
            "data/demo/recipe/compat.json": dict(CRAFT, **{"neoforge:conditions": [condition]}),
        }
        jar = self.archive("add-on.jar", resources)
        package = self.archive("own.mmc", {"mod.json": {"id": "own"},
                                          **{p: r for p, r in resources.items() if "missing" not in p}})
        original = package.read_bytes()
        (_, pair), = port_suite.analyze([dict(port="mods/own", jar=str(jar))])
        report, trial = port_project.generate(self.directory, pair, [], installed=self.root)
        self.assertEqual(report["unpackaged"], ["demo/recipe/missing.json"])
        self.assertEqual([c["expected"] for c in report["filters"]], [True, True, False])
        self.assertNotIn("generated", report)
        self.assertFalse((self.directory / "crates/own").exists())
        self.assertEqual(package.read_bytes(), original)
        self.assertEqual((self.directory / "mods/own.mmc").read_bytes(), original)
        self.assertEqual(trial.packages[0], "own")
        self.assertIn("cmd port_check_filters", (self.directory / "checks.txt").read_text())
        game = (self.directory / "gameplay.txt").read_text()
        self.assertIn("mods target/mods/own.mmc\n", game)
        self.assertNotIn("probe", game)

    def test_release_never_selects_a_native_library(self):
        for entry in ({}, {"port": "mods/.."}, {"port": "mods/aux"}, {"port": "bad name"}):
            with self.assertRaises(ValueError):
                port_project.installed_name(entry)
        jar = self.archive("demo.jar", {"data/demo/recipe/paper.json": CRAFT})
        self.archive("own.mmc", {"mod.json": {"id": "someone"}})
        (_, pair), = port_suite.analyze([dict(port="mods/own", jar=str(jar))])
        with self.assertRaisesRegex(ValueError, "package ID"):
            port_project.generate(self.directory, pair, [], installed=self.root)

    def test_machine_inputs_use_required_nested_tags_from_actual_dependencies(self):
        dependency = self.archive("machine.mmc", {
            "mod.json": {"id": "machine"},
            "data/machine/tags/items/bricks.json": {
                "values": [{"id": "missing:brick", "required": False}, "#machine:common"]},
            "data/machine/tags/items/common.json": {"values": ["minecraft:brick"]},
        })
        jar = self.archive("addon.jar", {
            "data/addon/recipe/bricks.json": dict(CRAFT, ingredients=["#machine:bricks"]),
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        report, trial = port_project.generate(self.directory, pair, [dependency])
        self.assertFalse(report["sample_review"])
        self.assertIn("minecraft:brick", (self.directory / "gameplay.txt").read_text())
        self.assertEqual(list(trial.resources), ["addon/recipe/bricks.json"])

    def test_pot_trial_needs_native_provider_and_preserves_repeated_slots_and_time(self):
        dep = self.archive("farmersdelight.mmc", {"mod.json": {"id": "farmersdelight"},
                           "data/demo/tags/item/fruit.json": {"values": ["minecraft:apple", "minecraft:melon_slice"]}})
        recipe = dict(type="farmersdelight:cooking", ingredients=[
            {"type": "neoforge:difference", "base": {"tag": "demo:fruit"}, "subtracted": {"item": "minecraft:apple"}},
            {"type": "neoforge:compound", "children": [{"tag": "demo:missing"}, {"item": "minecraft:melon_slice"}]}],
            container={"id": "minecraft:bowl"}, result={"id": "minecraft:mushroom_stew"}, cookingtime=17)
        jar = self.archive("addon.jar", {
            "data/addon/recipe/good.json": recipe,
            "data/addon/recipe/extra.json": dict(recipe, ingredients=["minecraft:stick"] * 7),
            "data/addon/recipe/missing.json": dict(recipe, container={"id": "addon:missing"}),
            "data/addon/recipe/data.json": dict(recipe, result={"id": "minecraft:apple", "components": {}}),
            "data/addon/recipe/instant.json": dict(recipe, cookingtime=0),
            "data/addon/recipe/custom.json": dict(recipe, ingredients=[{"type": "demo:custom"}]),
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        (self.directory / "missing").mkdir()
        empty, _ = port_project.generate(self.directory / "missing", pair, [])
        self.assertEqual({r["reason"] for r in empty["review"]}, {"requires farmersdelight.mmc"})
        report, trial = port_project.generate(self.directory, pair, [dep])
        self.assertEqual(len(report["review"]), 5)
        self.assertEqual(set(trial.resources), {"addon/recipe/good.json"})
        self.assertEqual(json.loads(trial.resources["addon/recipe/good.json"]), recipe)
        script = (self.directory / "gameplay.txt").read_text()
        for slot in (0, 1):
            self.assertIn(f'Slot:{slot}L,id:"minecraft:melon_slice",count:1', script)
        self.assertIn('Slot:7L,id:"minecraft:bowl",count:1', script)
        self.assertLess(script.index("cmd tick sprint 16t"), script.index("CookTime:16,CookTimeTotal:17"))
        self.assertLess(script.index("cmd tick sprint 1t"), script.index('RecipesUsed:{"addon:good":1}'))
        self.assertIn('Slot:8L,id:"minecraft:mushroom_stew",count:1', script)
        self.assertIn("unless data block 3 153 3 Inventory.Items[1]", script)

    def test_board_checks_a_singleton_tool_and_identifies_a_competing_dependency_recipe(self):
        tag = {"tag": "demo:tools"}
        ability = {"type": "farmersdelight:item_ability", "action": "axe_strip"}
        recipe = dict(type="farmersdelight:cutting", ingredients=[{"item": "minecraft:oak_log"}],
                      tool=tag, result=[{"item": {"id": "minecraft:stick", "count": 4}}])
        dep = self.archive("farmersdelight.mmc", {
            "mod.json": {"id": "farmersdelight"},
            "data/demo/tags/item/tools.json": {"values": ["minecraft:iron_axe"]},
            "data/demo/recipe/bark.json": dict(recipe, ingredients=[{"item": "minecraft:birch_log"}],
                                                tool=[ability, tag]),
        })
        jar = self.archive("addon.jar", {
            "data/addon/recipe/good.json": recipe,
            "data/addon/recipe/also_bark.json": dict(recipe, ingredients=[{"item": "minecraft:birch_log"}]),
            "data/addon/recipe/ability.json": dict(recipe, tool=ability),
            "data/addon/recipe/unknown.json": dict(recipe, tool={"item": "addon:unknown"}),
            "data/addon/recipe/roll.json": dict(recipe, result=[dict(recipe["result"][0], chance=0.5)]),
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        report, trial = port_project.generate(self.directory, pair, [dep])
        self.assertEqual(len(report["cases"]), 1)
        issues = {r["path"]: r["reason"] for r in report["review"]}
        self.assertIn("demo/recipe/bark.json", issues["addon/recipe/also_bark.json"])
        self.assertEqual(set(trial.resources), {"addon/recipe/good.json"})
        self.assertEqual(json.loads(trial.resources["addon/recipe/good.json"]), recipe)
        self.assertEqual(len(report["review"]), 4)
        script = (self.directory / "gameplay.txt").read_text()
        self.assertIn("with minecraft:iron_axe", script)
        self.assertNotIn("with minecraft:stick", script)
        self.assertLess(script.index("This tool doesn't work"), script.index("minecraft:damage"))
        self.assertIn("Found 4 matching item && clear crafter minecraft:stick 0", script)

    def test_legacy_board_outputs_are_migrated_only_under_a_known_active_condition(self):
        gate = {"fabric:load_conditions": [{"condition": "fabric:all_mods_loaded", "values": ["farmersdelight"]}]}
        recipe = dict(gate, type="farmersdelight:cutting", ingredients=[{"item": "minecraft:melon"}],
                      tool={"tag": "c:tools/knives"}, result=[{"item": "minecraft:melon_slice", "count": 4}])
        dep = self.archive("farmersdelight.mmc", {
            "mod.json": {"id": "farmersdelight"},
            "data/c/tags/item/tools/knives.json": {"values": ["minecraft:iron_axe"]},
        })
        jar = self.archive("addon.jar", {
            "data/addon/recipes/slice.json": recipe,
            "data/addon/recipes/nbt.json": dict(recipe, result=[dict(recipe["result"][0], nbt="{}")]),
            "data/addon/recipes/count.json": dict(recipe, result=[dict(recipe["result"][0], count=True)]),
            "data/addon/recipes/roll.json": dict(recipe, result=[dict(recipe["result"][0], chance=0.25)]),
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        path = "addon/recipe/slice.json"
        self.assertEqual(pair[1].data[path][0], recipe)
        report, trial = port_project.generate(self.directory, pair, [dep])
        self.assertEqual(set(trial.resources), {path})
        self.assertEqual(json.loads(trial.resources[path])["result"],
                         [{"item": {"id": "minecraft:melon_slice", "count": 4}}])
        self.assertEqual(len(report["review"]), 3)
        self.assertIn("Found 4 matching item", (self.directory / "gameplay.txt").read_text())

    def test_include_only_depot_jobs_with_available_inputs_and_outputs(self):
        dep = self.archive("create.mmc", {"mod.json": {"id": "create"},
                                        "data/create/tags/item/tools.json": {"values": ["minecraft:honeycomb"]}})
        recipe = dict(type="create:deploying", ingredients=["minecraft:copper_block", "#create:tools"],
                      results=[{"item": "minecraft:waxed_copper_block"}])
        jar = self.archive("addon.jar", {
            "data/addon/recipe/good.json": recipe,
            "data/addon/recipe/tool.json": dict(recipe, ingredients=["minecraft:paper", "addon:custom"]),
            "data/addon/recipe/result.json": dict(recipe, results=[{"item": "missing:result"}]),
        })
        (_, pair), = port_suite.analyze([dict(jar=str(jar))])
        report, trial = port_project.generate(self.directory, pair, [dep])
        self.assertEqual([case["tool"] for case in report["cases"]], ["minecraft:honeycomb"])
        self.assertEqual(set(trial.resources), {"addon/recipe/good.json"})
        self.assertEqual({r["path"] for r in report["review"]}, {"addon/recipe/tool.json", "addon/recipe/result.json"})
        self.assertIn("create:deployer", (self.directory / "gameplay.txt").read_text())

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
