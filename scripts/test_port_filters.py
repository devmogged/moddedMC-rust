"""Prove the same release gates drive isolated selection and generated native filters."""

import contextlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_conditions as conditions
import port_filter_probe
import port_filters
import port_jar
import port_project
import port_suite

ADDON = {"type": "neoforge:mod_loaded", "modid": "addon"}
DEMO = dict(ADDON, modid="demo")
PAPER = {"type": "minecraft:crafting_shapeless", "ingredients": ["stick"], "result": {"id": "paper"}}


def recipe(rule):
    return dict(PAPER, **{"neoforge:conditions": [rule]})


class FilterTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()

    def archive(self, path, data):
        with zipfile.ZipFile(path, "w") as out:
            for p, value in data.items():
                out.writestr(p, json.dumps(value))
        return path

    def test_cross_loader_agreement_and_strict_nested_rules(self):
        both = recipe({"type": "neoforge:and", "values": [ADDON, DEMO]})
        both["fabric:load_conditions"] = [{"condition": "fabric:all_mods_loaded", "values": ["demo", "addon"]}]
        self.assertTrue(conditions.enabled(both, {"demo", "addon"}))
        self.assertFalse(conditions.enabled(both, {"demo"}))
        both["fabric:load_conditions"][0]["values"].pop()
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            conditions.enabled(both, {"demo", "addon"})
        either = recipe({"type": "neoforge:or", "values": [DEMO, {"type": "neoforge:not", "value": ADDON}]})
        self.assertTrue(conditions.enabled(either, set()))
        self.assertFalse(conditions.enabled(either, {"addon"}))
        either["neoforge:conditions"][0]["values"].append({"type": "other:flag"})
        with self.assertRaisesRegex(ValueError, "other:flag"):
            conditions.enabled(either, {"demo"})
        with self.assertRaisesRegex(ValueError, "invalid loader condition list"):
            conditions.enabled(recipe({"type": "neoforge:and", "values": [DEMO] * 129}), set())

    def test_live_conditions_distinguish_an_item_tag_from_a_fluid_tag(self):
        positive = recipe({"type": "neoforge:not", "value": {"type":"neoforge:tag_empty", "tag": "c:dusts/diamond"}})
        fluid = recipe({"type":"createaddition:has_fluid_tag","fluidTag":"c:biodiesel"})
        # Old probes cannot guess either rule from the list of mods.
        for raw in (positive, fluid):
            with self.assertRaises(ValueError):
                conditions.predicate(raw)
        rule = conditions.predicate(positive, live_tags=True)
        self.assertEqual(rule, ("tag", "item", "c:dusts/diamond"))
        self.assertEqual(conditions.bind(rule, {"c":"not-a-package"}), rule)
        with self.assertRaisesRegex(ValueError, "loaded registry"):
            conditions.evaluate(rule, {"create"})
        live = lambda registry, key: (registry, key) == ("fluid", "c:biodiesel")
        self.assertFalse(conditions.evaluate(rule, {"create"}, tag_present=live))
        self.assertTrue(conditions.evaluate(conditions.predicate(fluid, live_tags=True), set(), tag_present=live))

    def test_native_switches_and_retry_share_the_same_untouched_release(self):
        jar = self.archive(self.root / "demo.jar", {
            "fabric.mod.json": {"id": "demo"},
            "data/demo/recipe/default.json": recipe({"type": "neoforge:not", "value": ADDON}),
            "data/demo/recipe/alt.json": recipe({"type": "neoforge:and", "values": [DEMO, ADDON]}),
            "data/demo/recipe/unknown.json": recipe({"type": "demo:flag"}),
            "data/demo/recipe/loader.json": recipe(dict(ADDON, modid="forge")),
        })
        (_, pair), = port_suite.analyze([{"jar": str(jar)}])
        addon = self.archive(self.root / "addon.mmc", {"mod.json": {"id": "addon"}})
        for directory, deps, active, expr in [
            ("without", [], "default", 'if present("addon")?'),
            ("with", [addon], "alt", 'if !(present("addon")? && present("generated-demo")?)'),
        ]:
            case = self.root / directory
            case.mkdir()
            report, trial = port_project.generate(case, pair, deps)
            path = f"demo/recipe/{active}.json"
            self.assertEqual(list(trial.resources), [path])
            self.assertNotIn("neoforge:conditions", json.loads(trial.resources[path]))
            self.assertIn("neoforge:conditions", pair[1].data[path][0])
            self.assertEqual(len(report["conditions"]), 2)
            self.assertEqual({r["path"] for r in report["review"]},
                             {"demo/recipe/unknown.json", "demo/recipe/loader.json"})
            row = {}
            port_suite.summarize(row, report)
            self.assertEqual((row["guarded"], row["inactive"]), (1, 1))
            crate = case / "crates/generated-demo"
            rust = (crate / port_filters.OUTPUT).read_text()
            self.assertIn(expr, rust)
            self.assertIn(f'demo:recipe/{active}.json', rust)
            self.assertIn("release_conditions::register(registry)", (crate / "src/lib.rs").read_text())

    def test_inactive_recipe_does_not_turn_an_addon_into_a_tag_only_success(self):
        jar = self.archive(self.root / "demo.jar", {
            "data/demo/recipe/optional.json": recipe(ADDON),
            "data/demo/tags/item/test.json": {"values": ["minecraft:stick"]},
        })
        (_, pair), = port_suite.analyze([{"jar": str(jar)}])
        report, trial = port_project.generate(self.root, pair, [])
        self.assertIsNone(trial)
        self.assertFalse(report["conditions"]["demo/recipe/optional.json"]["active"])

    def test_live_probe_distinguishes_disabled_from_never_packaged(self):
        entries = {"data/demo/recipe/on.json": recipe(DEMO), "data/demo/recipe/off.json": recipe(ADDON)}
        self.archive(self.root / "demo.mmc", entries)
        jar = self.archive(self.root / "demo.jar", {**entries, "data/demo/recipe/missing.json": recipe(ADDON)})
        case = self.root / "case"
        case.mkdir()
        reports, queries = port_filter_probe.prepare([dict(jar=str(jar), port="demo")], case, self.root, [],
                                                     mods={"demo"})
        self.assertEqual(reports[0]["review"], [{"path": "demo/recipe/missing.json",
                                                 "reason": "no packaged recipe to switch"}])
        port_filter_probe.apply_results("  ok: port_filters 0 NY\n", queries)
        self.assertEqual([c["status"] for c in reports[0]["checks"]], ["disabled", "enabled"])
        port_filter_probe.apply_results("  ok: port_filters 0 YN\n", queries)
        self.assertEqual([c["status"] for c in reports[0]["checks"]], ["unexpected recipe", "missing recipe"])

    def test_stage_and_update_a_switch_and_its_recipe_as_one_selection(self):
        name = "demo/recipe/paper.json"
        old = self.archive(self.root / "old.jar", {"data/" + name: recipe(ADDON)})
        new = self.archive(self.root / "new.jar", {"data/" + name: dict(recipe(DEMO), ingredients=["feather"])})
        args = ["--port", str(self.root), "--include", name]
        data = self.root / "resources/data" / name
        rust = self.root / port_filters.OUTPUT
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_filters.main([str(old), *args, "--include", "demo/recipe/no.json", "--write"]), 2)
            self.assertFalse(data.exists() or rust.exists())
            self.assertEqual(port_filters.main([str(old), *args, "--write"]), 0)
            self.assertEqual(json.loads(data.read_bytes())["ingredients"], ["minecraft:stick"])
            self.assertIn('present("addon")', rust.read_text())
            previous = data.read_bytes()
            data.write_bytes(previous + b" ")
            update = [str(new), *args, "--against", str(old), "--write"]
            self.assertEqual(port_filters.main(update), 2)
            self.assertIn('present("addon")', rust.read_text())
            data.write_bytes(previous)
            self.assertEqual(port_filters.main(update), 0)
            self.assertIn('present("demo")', rust.read_text())
            self.assertEqual(json.loads(data.read_bytes())["ingredients"], ["minecraft:feather"])
            self.assertEqual(port_filters.main([str(new), *args, "--check"]), 0)

    def test_scenario_needs_an_active_condition_and_does_not_install_a_specialized_recipe(self):
        (self.root / "Cargo.toml").touch()
        name = "demo/recipe/paper.json"
        jar = self.archive(self.root / "demo.jar", {"data/" + name: recipe(ADDON)})
        out = self.root / "craft.txt"
        args = [str(jar), "--port", str(self.root), "--select", name, "--craft", str(out)]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            for extra in ([], ["--loaded-mods", "minecraft"]):
                self.assertEqual(port_jar.main([*args, *extra]), 2)
                self.assertFalse(out.exists())
            self.assertEqual(port_jar.main([*args, "--loaded-mods", "minecraft,addon"]), 0)
        self.assertIn("minecraft:paper", out.read_text())
        self.assertFalse((self.root / "resources").exists())

    def test_required_package_is_not_a_guess_about_a_deferred_config(self):
        config = {"type": "demo:enabled", "item": "demo:upgrade"}
        together = dict(recipe(ADDON), **{"neoforge:conditions": [ADDON, config]})
        self.assertEqual(port_filters.packaged_prerequisites(together, {"demo:enabled"}), ("mod", "addon"))
        self.assertIsNone(port_filters.packaged_prerequisites(recipe(config), {"demo:enabled"}))
        for group in [{"type": "neoforge:or", "values": [ADDON, config]},
                      {"type": "neoforge:not", "value": config}]:
            with self.assertRaises(ValueError):
                port_filters.packaged_prerequisites(recipe(group), {"demo:enabled"})
        together["fabric:load_conditions"] = [{"condition": "fabric:all_mods_loaded", "values": ["addon"]}]
        with self.assertRaisesRegex(ValueError, "different loader"):
            port_filters.packaged_prerequisites(together, {"demo:enabled"})

    def test_prerequisite_update_recovers_removed_paths_but_never_writes_over_an_edited_gate(self):
        old_path, new_path = "data/demo/recipe/old.json", "data/demo/recipe/new.json"
        old = self.archive(self.root / "old.jar", {old_path: recipe(ADDON)})
        new = self.archive(self.root / "new.jar", {new_path: recipe(DEMO)})
        local = self.root / "resources" / old_path
        local.parent.mkdir(parents=True)
        local.write_text(json.dumps(PAPER))
        args = ["--port", str(self.root), "--package-prerequisites"]
        rust = self.root / port_filters.OUTPUT
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_filters.main([str(old), *args, "--write"]), 0)
            previous = rust.read_bytes()
            local.rename(self.root / "resources" / new_path)
            update = [str(new), *args, "--against", str(old), "--write"]
            rust.write_bytes(previous.replace(b'present("addon")', b'present("wrong")'))
            self.assertEqual(port_filters.main(update), 2)
            rust.write_bytes(previous)
            self.assertEqual(port_filters.main(update), 0)
            self.assertIn('present("demo")', rust.read_text())
            self.assertNotIn('recipe/old.json', rust.read_text())
            self.assertIn('recipe/new.json', rust.read_text())

    def test_package_prerequisite_requires_a_real_serializer_identity(self):
        path = "data/demo/recipe/serializer.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        missing = object()
        for serializer in (missing, None, [], {}, True, 1, ""):
            for retained in (False, True):
                with self.subTest(serializer=serializer, retained=retained):
                    raw = recipe(ADDON)
                    if serializer is missing:
                        raw.pop("type")
                    else:
                        raw["type"] = serializer
                    native = dict(raw)
                    if not retained:
                        native.pop("neoforge:conditions")
                    jar = self.archive(self.root / "serializer.jar", {path: raw})
                    local.write_text(json.dumps(native))
                    release = port_jar.Release(jar, normalize=False)
                    with self.assertRaisesRegex(ValueError, "invalid release and port recipe serializer"):
                        port_filters.prerequisite_paths(release, self.root, set())

        # Ordinary valid and custom identities retain the existing gate rules.
        for serializer in ("minecraft:crafting_shapeless", "demo:custom_crafting"):
            raw = dict(recipe(ADDON), type=serializer)
            jar = self.archive(self.root / "serializer.jar", {path: raw})
            release = port_jar.Release(jar, normalize=False)
            for retained in (False, True):
                native = dict(raw)
                if not retained:
                    native.pop("neoforge:conditions")
                local.write_text(json.dumps(native))
                self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)
            local.write_text(json.dumps(dict(native, type="demo:different")))
            with self.assertRaisesRegex(ValueError, "release and port recipe serializers differ"):
                port_filters.prerequisite_paths(release, self.root, set())

    def test_invalid_equal_serializer_refuses_generated_package_gate_write(self):
        path = "data/demo/recipe/serializer.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        jar = self.archive(self.root / "serializer.jar", {path: recipe(ADDON)})
        local.write_text(json.dumps(PAPER))
        args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_filters.main(args), 0)
        rust = self.root / port_filters.OUTPUT
        prior = rust.read_bytes()
        self.archive(jar, {path: dict(recipe(ADDON), type=None)})
        local.write_text(json.dumps(dict(PAPER, type=None)))
        local_prior = local.read_bytes()
        jar_prior = jar.read_bytes()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(port_filters.main(args), 2)
        self.assertIn("invalid release and port recipe serializer", errors.getvalue())
        self.assertEqual(rust.read_bytes(), prior)
        self.assertEqual(local.read_bytes(), local_prior)
        self.assertEqual(jar.read_bytes(), jar_prior)

    def test_stripped_crafting_prerequisite_requires_same_reviewed_output_count(self):
        path = "data/demo/recipe/counted.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        rust = self.root / port_filters.OUTPUT
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        missing = object()

        def result(count):
            return {"id": "paper"} if count is missing else {"id": "paper", "count": count}

        cases = [(missing, missing, None), (missing, 1, None), (1, missing, None),
                 (2, 2, None), (99, 99, None), (2, 1, "differs from release"),
                 (missing, 2, "differs from release")]
        for invalid in (None, True, 2.0, "2", 0, -1, 100):
            cases.extend([(invalid, 1, "invalid migrated crafting result count"),
                          (1, invalid, "invalid migrated crafting result count")])
        for kind in ("crafting_shaped", "crafting_shapeless"):
            shape = ({"pattern": ["S"], "key": {"S": "stick"}} if kind == "crafting_shaped"
                     else {"ingredients": ["stick"]})
            for serializer in (kind, "minecraft:" + kind):
                for original, current, error in cases:
                    with self.subTest(serializer=serializer, original=original, current=current):
                        raw = dict(shape, type=serializer, result=result(original))
                        jar = self.archive(self.root / "counted.jar", {path: dict(
                            raw, **{"neoforge:conditions": [ADDON]})})
                        native = dict(shape, type=serializer, result=result(current))
                        local.write_text(json.dumps(native))
                        release = port_jar.Release(jar, normalize=False)
                        if error:
                            with self.assertRaisesRegex(ValueError, error):
                                port_filters.prerequisite_paths(release, self.root, set())
                        else:
                            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

                # Exercise the actual CLI write path with a valid existing
                # output, then refuse changed quantity without touching either file.
                raw = dict(shape, type=serializer, result=result(2))
                jar = self.archive(self.root / "counted.jar", {path: dict(
                    raw, **{"neoforge:conditions": [ADDON]})})
                args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
                local.write_text(json.dumps(raw))
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                    self.assertEqual(port_filters.main(args), 0)
                prior = rust.read_bytes()
                local.write_text(json.dumps(dict(raw, result=result(3))))
                local_prior = local.read_bytes()
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                    self.assertEqual(port_filters.main(args), 2)
                self.assertIn("migrated crafting result count differs from release", errors.getvalue())
                self.assertEqual(rust.read_bytes(), prior)
                self.assertEqual(local.read_bytes(), local_prior)

    def test_result_count_guard_does_not_change_other_prerequisite_routes(self):
        path = "data/demo/recipe/counted.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        for serializer, retained in (("minecraft:crafting_shapeless", True),
                                     ("demo:custom_crafting", False),
                                     ("minecraft:stonecutting", False)):
            shape = ({"ingredient": "stick"} if serializer == "minecraft:stonecutting"
                     else {"ingredients": ["stick"]})
            raw = dict(shape, type=serializer, result={"id": "paper", "count": 2},
                       **{"neoforge:conditions": [ADDON]})
            jar = self.archive(self.root / "counted.jar", {path: raw})
            native = dict(raw, result={"id": "paper", "count": 3})
            if not retained:
                native.pop("neoforge:conditions")
            local.write_text(json.dumps(native))
            release = port_jar.Release(jar, normalize=False)
            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

    def test_stripped_shapeless_prerequisite_requires_same_ingredient_slot_count(self):
        path = "data/demo/recipe/inputs.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        rust = self.root / port_filters.OUTPUT
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        missing = object()

        def value(serializer, inputs, retained=False):
            raw = dict(PAPER, type=serializer)
            if inputs is missing:
                raw.pop("ingredients")
            else:
                raw["ingredients"] = inputs
            if retained:
                raw["neoforge:conditions"] = [ADDON]
            return raw

        cases = [(["stick"], [{"item": "feather"}], None),
                 (["stick"] * 9, ["#demo:items"] * 9, None),
                 (["stick", "feather"], ["feather", "stick"], None),
                 (["stick"], ["stick", "feather"], "slot count differs from release"),
                 (["stick", "feather"], ["stick"], "slot count differs from release")]
        for invalid in (missing, None, {}, "stick", True, 1, [], ["stick"] * 10):
            cases.extend([(invalid, ["stick"], "invalid migrated shapeless ingredient slots"),
                          (["stick"], invalid, "invalid migrated shapeless ingredient slots"),
                          (invalid, invalid, "invalid migrated shapeless ingredient slots")])
        for serializer in ("minecraft:crafting_shapeless", "crafting_shapeless"):
            for original, current, error in cases:
                with self.subTest(serializer=serializer, original=original, current=current):
                    jar = self.archive(self.root / "inputs.jar", {path: value(serializer, original, True)})
                    local.write_text(json.dumps(value(serializer, current)))
                    release = port_jar.Release(jar, normalize=False)
                    if error:
                        with self.assertRaisesRegex(ValueError, error):
                            port_filters.prerequisite_paths(release, self.root, set())
                    else:
                        self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

            jar = self.archive(self.root / "inputs.jar", {path: value(serializer, ["stick"], True)})
            args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
            local.write_text(json.dumps(value(serializer, ["feather"])))
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(port_filters.main(args), 0)
            prior = rust.read_bytes()
            for changed, error in ((["stick", "feather"], "slot count differs from release"),
                                   (missing, "invalid migrated shapeless ingredient slots")):
                local.write_text(json.dumps(value(serializer, changed)))
                local_prior = local.read_bytes()
                jar_prior = jar.read_bytes()
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                    self.assertEqual(port_filters.main(args), 2)
                self.assertIn(error, errors.getvalue())
                self.assertEqual(rust.read_bytes(), prior)
                self.assertEqual(local.read_bytes(), local_prior)
                self.assertEqual(jar.read_bytes(), jar_prior)

    def test_shapeless_slot_guard_does_not_change_other_prerequisite_routes(self):
        path = "data/demo/recipe/inputs.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        for serializer, retained in (("minecraft:crafting_shapeless", True),
                                     ("minecraft:crafting_shaped", False),
                                     ("demo:custom_crafting", False)):
            raw = dict(recipe(ADDON), type=serializer, ingredients=["stick"])
            if serializer == "minecraft:crafting_shaped":
                raw.pop("ingredients")
                raw.update(pattern=["S"], key={"S": "stick"})
                native = dict(raw, pattern=[" S"])
            else:
                native = dict(raw, ingredients=["stick", "feather"])
            jar = self.archive(self.root / "inputs.jar", {path: raw})
            if not retained:
                native.pop("neoforge:conditions")
            local.write_text(json.dumps(native))
            release = port_jar.Release(jar, normalize=False)
            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)


    def test_stripped_shaped_prerequisite_requires_same_occupied_slot_count(self):
        path = "data/demo/recipe/shaped_inputs.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        rust = self.root / port_filters.OUTPUT
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        missing = object()

        def value(serializer, pattern, ingredient, retained=False):
            raw = {"type": serializer, "key": {"S": ingredient}, "result": {"id": "paper"}}
            if pattern is not missing:
                raw["pattern"] = pattern
                if isinstance(pattern, list) and all(isinstance(row, str) for row in pattern):
                    raw["key"] = {symbol: ingredient for symbol in sorted(set("".join(pattern)) - {" "})}
            if retained:
                raw["neoforge:conditions"] = [ADDON]
            return raw

        cases = [(["S"], [" T "], None),
                 (["SS"], ["T", "T"], None),
                 (["S S", " S "], ["TTT"], None),
                 ([" S ", "   ", " T "], ["ST"], None),
                 (["SSS"] * 3, ["TTT"] * 3, None),
                 (["S"], ["TT"], "slot count differs from release"),
                 (["SS"], ["T"], "slot count differs from release")]
        for invalid in (missing, None, {}, "S", True, 1, [], ["S"] * 4, [""],
                        ["SSSS"], ["S", "SS"], ["  "], ["S", 1]):
            cases.extend([(invalid, ["S"], "invalid migrated shaped ingredient slots"),
                          (["S"], invalid, "invalid migrated shaped ingredient slots"),
                          (invalid, invalid, "invalid migrated shaped ingredient slots")])
        for serializer in ("minecraft:crafting_shaped", "crafting_shaped"):
            for original, current, error in cases:
                with self.subTest(serializer=serializer, original=original, current=current):
                    jar = self.archive(self.root / "shaped_inputs.jar",
                                       {path: value(serializer, original, "stick", True)})
                    local.write_text(json.dumps(value(serializer, current, "feather")))
                    release = port_jar.Release(jar, normalize=False)
                    if error:
                        with self.assertRaisesRegex(ValueError, error):
                            port_filters.prerequisite_paths(release, self.root, set())
                    else:
                        self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

            jar = self.archive(self.root / "shaped_inputs.jar",
                               {path: value(serializer, ["S"], "stick", True)})
            args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
            local.write_text(json.dumps(value(serializer, [" T"], "feather")))
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(port_filters.main(args), 0)
            prior = rust.read_bytes()
            for changed, error in ((["TT"], "slot count differs from release"),
                                   (["T", "TT"], "invalid migrated shaped ingredient slots")):
                local.write_text(json.dumps(value(serializer, changed, "feather")))
                local_prior = local.read_bytes()
                jar_prior = jar.read_bytes()
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                    self.assertEqual(port_filters.main(args), 2)
                self.assertIn(error, errors.getvalue())
                self.assertEqual(rust.read_bytes(), prior)
                self.assertEqual(local.read_bytes(), local_prior)
                self.assertEqual(jar.read_bytes(), jar_prior)

    def test_stripped_shaped_native_first_retained_row_has_single_byte_symbols(self):
        path = "data/demo/recipe/shaped_width.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        rust = self.root / port_filters.OUTPUT
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        error = "migrated native shaped first row has multibyte symbols"

        def value(serializer, pattern, retained=False):
            raw = {"type": serializer, "pattern": pattern,
                   "key": {symbol: "stick" for symbol in sorted(set("".join(pattern)) - {" "})},
                   "result": {"id": "paper"}}
            if retained:
                raw["neoforge:conditions"] = [ADDON]
            return raw

        for serializer in ("minecraft:crafting_shaped", "crafting_shaped"):
            for original, current, invalid in (
                    (["S"], ["é"], True),
                    (["S"], ["   ", " é ", "   "], True),
                    (["SS"], [" é ", " T "], True),
                    (["é"], [" T "], False),  # source symbols can be migrated
                    (["SS"], [" T ", " é "], False),  # only first native row determines width
                    (["S"], ["   ", " T ", "   "], False)):
                with self.subTest(serializer=serializer, original=original, current=current):
                    jar = self.archive(self.root / "shaped_width.jar",
                                       {path: value(serializer, original, True)})
                    local.write_text(json.dumps(value(serializer, current)))
                    release = port_jar.Release(jar, normalize=False)
                    if invalid:
                        with self.assertRaisesRegex(ValueError, error):
                            port_filters.prerequisite_paths(release, self.root, set())
                    else:
                        self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

            jar = self.archive(self.root / "shaped_width.jar",
                               {path: value(serializer, ["é"], True)})
            args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
            local.write_text(json.dumps(value(serializer, [" T "])))
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(port_filters.main(args), 0)
            prior = rust.read_bytes()
            local.write_text(json.dumps(value(serializer, ["   ", " é ", "   "])))
            local_prior = local.read_bytes()
            jar_prior = jar.read_bytes()
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                self.assertEqual(port_filters.main(args), 2)
            self.assertIn(error, errors.getvalue())
            self.assertEqual(rust.read_bytes(), prior)
            self.assertEqual(local.read_bytes(), local_prior)
            self.assertEqual(jar.read_bytes(), jar_prior)

        # Retained conditions and unrelated serializers are not this migrated
        # ordinary-shaped admission route.
        for serializer, retained in (("minecraft:crafting_shaped", True),
                                     ("demo:custom_crafting", False)):
            raw = value(serializer, ["S"], True)
            jar = self.archive(self.root / "shaped_width.jar", {path: raw})
            local.write_text(json.dumps(value(serializer, ["é"], retained)))
            release = port_jar.Release(jar, normalize=False)
            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

    def test_stripped_shaped_native_symbols_resolve_in_first_character_key_map(self):
        path = "data/demo/recipe/shaped_keys.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        rust = self.root / port_filters.OUTPUT
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        malformed = "invalid migrated native shaped key map"
        unbound = "migrated native shaped symbol is missing its key"
        missing = object()

        def value(serializer, pattern, keys, retained=False):
            raw = {"type": serializer, "pattern": pattern, "result": {"id": "paper"}}
            if keys is not missing:
                raw["key"] = keys
            if retained:
                raw["neoforge:conditions"] = [ADDON]
            return raw

        for serializer in ("minecraft:crafting_shaped", "crafting_shaped"):
            cases = [(["S"], ["T"], keys, malformed)
                     for keys in (missing, None, [], False, 1, "T", {"": "stick", "T": "stick"})]
            cases.extend([
                (["S"], ["T"], {}, unbound),
                (["S"], ["T"], {"S": "stick"}, unbound),
                (["SS"], ["T", "B"], {"T": "stick"}, unbound),
                (["S"], [" T "], {"T": {"item": "stick"}}, None),
                (["S"], ["T"], {"Tall": "stick", "Unused": "feather"}, None),
                (["SS"], ["T", "é"], {"T": "stick", "é": "feather", "Q": "paper"}, None),
            ])
            for original, current, keys, error in cases:
                with self.subTest(serializer=serializer, original=original, current=current, keys=keys):
                    jar = self.archive(self.root / "shaped_keys.jar",
                                       {path: value(serializer, original, {"S": "stick"}, True)})
                    local.write_text(json.dumps(value(serializer, current, keys)))
                    release = port_jar.Release(jar, normalize=False)
                    if error:
                        with self.assertRaisesRegex(ValueError, error):
                            port_filters.prerequisite_paths(release, self.root, set())
                    else:
                        self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

            jar = self.archive(self.root / "shaped_keys.jar",
                               {path: value(serializer, ["S"], {"S": "stick"}, True)})
            args = [str(jar), "--port", str(self.root), "--package-prerequisites", "--write"]
            local.write_text(json.dumps(value(serializer, [" T "], {"Tall": "stick"})))
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                self.assertEqual(port_filters.main(args), 0)
            prior = rust.read_bytes()
            for keys, error in ((missing, malformed), ({"": "stick", "T": "stick"}, malformed),
                                ({"S": "stick"}, unbound)):
                local.write_text(json.dumps(value(serializer, ["T"], keys)))
                local_prior = local.read_bytes()
                jar_prior = jar.read_bytes()
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as errors:
                    self.assertEqual(port_filters.main(args), 2)
                self.assertIn(error, errors.getvalue())
                self.assertEqual(rust.read_bytes(), prior)
                self.assertEqual(local.read_bytes(), local_prior)
                self.assertEqual(jar.read_bytes(), jar_prior)

        for serializer, retained in (("minecraft:crafting_shaped", True),
                                     ("demo:custom_crafting", False)):
            raw = value(serializer, ["S"], {"S": "stick"}, True)
            jar = self.archive(self.root / "shaped_keys.jar", {path: raw})
            local.write_text(json.dumps(value(serializer, ["T"], missing, retained)))
            release = port_jar.Release(jar, normalize=False)
            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

    def test_shaped_slot_guard_does_not_change_other_prerequisite_routes(self):
        path = "data/demo/recipe/shaped_inputs.json"
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        expected = {path.removeprefix("data/"): ("mod", "addon")}
        for serializer, retained in (("minecraft:crafting_shaped", True),
                                     ("minecraft:crafting_shapeless", False),
                                     ("demo:custom_crafting", False)):
            raw = dict(recipe(ADDON), type=serializer, pattern=["S"], key={"S": "stick"})
            if serializer == "minecraft:crafting_shaped":
                raw.pop("ingredients")
            jar = self.archive(self.root / "shaped_inputs.jar", {path: raw})
            native = dict(raw, pattern=["SS"])
            if not retained:
                native.pop("neoforge:conditions")
            local.write_text(json.dumps(native))
            release = port_jar.Release(jar, normalize=False)
            self.assertEqual(port_filters.prerequisite_paths(release, self.root, set()), expected)

    def test_alias_change_requires_matching_previous_native_manifests(self):
        def port(root, slug, *java):
            folder = root / slug
            folder.mkdir(parents=True)
            (folder / "module-lock.json").write_text(json.dumps({"mods": list(java)}))
            (folder / "Cargo.toml").write_text(f'[package]\nname = "{slug}"\n')
        old, new = self.root / "previous", self.root / "mods"
        port(old, "back-packs", "backpacks")
        port(new, "back-packs", "backpacks")
        dest = self.root / "shared/recipe-conditions/src/release_aliases.rs"
        args = ["--aliases", str(new)]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(port_filters.main([*args, "--write"]), 0)
            port(new, "new-age", "new_age")
            self.assertEqual(port_filters.main([*args, "--write"]), 2)
            self.assertEqual(port_filters.main([*args, "--against", str(old), "--write"]), 0)
            self.assertIn('"new_age" => "new-age"', dest.read_text())
            self.assertEqual(port_filters.main([*args, "--check"]), 0)
            dest.write_text("// edited locally")
            self.assertEqual(port_filters.main([*args, "--against", str(old), "--write"]), 2)
            self.assertEqual(dest.read_text(), "// edited locally")
            port(new, "other", "backpacks")
            self.assertEqual(port_filters.main([*args, "--check"]), 2)

    def test_staged_gates_require_matching_source_and_protect_edits(self):
        path = "data/demo/recipe/paper.json"
        other = "data/demo/recipe/absent.json"
        jar = self.archive(self.root / "demo.jar", {path: recipe(ADDON), other: recipe(DEMO)})
        local = self.root / "resources" / path
        local.parent.mkdir(parents=True)
        local.write_text(json.dumps(dict(recipe(ADDON), ingredients=["minecraft:stick"])))
        release = port_jar.Release(jar, normalize=False)
        selected, absent = port_filters.staged(release, self.root)
        self.assertEqual(absent, [other[5:]])
        self.assertEqual(list(selected), [path[5:]])
        args = [str(jar), "--port", str(self.root)]
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_filters.main([*args, "--write"]), 0)
            self.assertEqual(port_filters.main([*args, "--check"]), 0)
        output = self.root / port_filters.OUTPUT
        output.write_text("// edited\n")
        with contextlib.redirect_stderr(io.StringIO()) as errors:
            self.assertEqual(port_filters.main([*args, "--write", "--against", str(jar)]), 2)
        self.assertIn("edited", errors.getvalue())
        self.assertEqual(output.read_text(), "// edited\n")
        local.write_text(json.dumps(PAPER))
        with self.assertRaisesRegex(ValueError, "staged conditions differ"):
            port_filters.staged(release, self.root)
