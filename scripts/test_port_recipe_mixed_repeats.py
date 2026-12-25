"""Keep replay defaults and add only a bounded opt-in mixed-cell witness."""

import inspect
import io
import json
import unittest
from contextlib import redirect_stderr
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import port_project as project
import port_recipe_probe as probe
import port_suite as suite

PATH = "demo/recipe/pattern.json"
TAG = "demo/tags/item/dyes.json"
INGREDIENT = "#demo:dyes"
RECIPE = {
    "type": "minecraft:crafting_shaped",
    "pattern": ["AA", "AB"],
    "key": {"A": INGREDIENT, "B": "minecraft:stick"},
    "result": {"id": "demo:palette"},
}
VALUES = {"values": ["demo:red", "demo:blue"]}


def data(values):
    return json.dumps(values).encode()


def rows(tags, *, mix=False, recipe=RECIPE, union_options=()):
    source = SimpleNamespace(data={path: (value, data(value)) for path, value in tags.items()}, issues={})
    options = {"live_tags": True, "union_options": union_options}
    # Run the actual old matcher on the test-first commit, so a failed comparison
    # shows the missing mixed row, not merely an unknown keyword.
    if mix and "mixed_repeats" in inspect.signature(probe.witnesses).parameters:
        options["mixed_repeats"] = True
    return list(probe.witnesses(probe.query(PATH, recipe), source, PATH, [], **options))


class MixedRepeatedRecipeTest(unittest.TestCase):
    def test_default_stays_homogeneous_and_opt_in_adds_one_mixed_row(self):
        ordinary = rows({TAG: VALUES})
        enabled = rows({TAG: VALUES}, mix=True)
        self.assertEqual(len(ordinary), 3)
        self.assertEqual(enabled[:len(ordinary)], ordinary)
        self.assertEqual(len(enabled), len(ordinary) + 1)
        query, variation = enabled[-1]
        self.assertEqual(query[:6], ordinary[0][0][:6])
        self.assertEqual(query[6:15], ("demo:red", "demo:blue", "", "demo:blue", "minecraft:stick", "", "", "", ""))
        self.assertEqual(variation, {
            "ingredient": INGREDIENT, "choice": "demo:red",
            "mixed_repeats": {"other": "demo:blue", "slot": 0, "slots": [0, 1, 3]},
        })
        reversed_members = {"values": list(reversed(VALUES["values"]))}
        self.assertEqual(rows({TAG: reversed_members}, mix=True), enabled)

    def test_unknown_or_optional_tag_paths_do_not_supply_a_mixed_row(self):
        optional_child = "demo/tags/item/optional.json"
        for values, extras in (
            ({"values": ["demo:blue", {"id": "demo:red", "required": False}]}, {}),
            ({"values": ["demo:blue", {"id": "#demo:optional", "required": False}]},
             {optional_child: {"values": ["demo:red"]}}),
            ({"values": ["demo:blue", "#demo:absent"]}, {}),
            ({"values": ["demo:blue", "demo:blue"]}, {}),
        ):
            with self.subTest(values=values):
                self.assertEqual(rows({TAG: values, **extras}, mix=True), rows({TAG: values, **extras}))

    def test_lowered_union_can_not_promote_its_optional_tag_branch(self):
        recipe = dict(RECIPE, key=dict(RECIPE["key"], A=[INGREDIENT, "demo:plain"]))
        union = (frozenset((INGREDIENT, "demo:plain")),)
        self.assertEqual(rows({TAG: VALUES}, mix=True, recipe=recipe, union_options=union),
                         rows({TAG: VALUES}, recipe=recipe, union_options=union))

    def test_project_routes_mixed_option_without_running_the_server(self):
        fields = probe.query(PATH, RECIPE)
        for enabled in (False, True):
            with self.subTest(enabled=enabled), patch.object(project.port_probe, "build_probe") as build, \
                    patch.object(project.port_tags, "build", return_value=[]) as tag_build:
                report = {}
                options = {"mixed_repeats": True} if enabled else {}
                _, checks = project.probes(Path("authored-fixture"), {TAG: data(VALUES)}, {PATH: fields},
                                           report, **options)
                self.assertEqual(len(checks["recipes"]), 4 if enabled else 3)
                self.assertEqual(build.call_count, 1)
                lines = build.call_args.args[3]
                self.assertEqual(len(lines), 4 if enabled else 3)
                self.assertEqual(tag_build.call_count, 1)

    def test_project_without_source_tags_keeps_its_baseline(self):
        fields = probe.query(PATH, RECIPE)
        with patch.object(project.port_probe, "build_probe"), patch.object(project.port_tags, "build") as tag_build:
            report = {}
            _, checks = project.probes(Path("authored-fixture"), {}, {PATH: fields}, report, mixed_repeats=True)
        self.assertEqual(len(checks["recipes"]), 1)
        self.assertIsNone(report["recipes"][0]["variation"])
        tag_build.assert_not_called()

    def test_flag_requires_recipe_tag_verification_mode(self):
        stderr = io.StringIO()
        with redirect_stderr(stderr), self.assertRaises(SystemExit) as fail, patch.object(suite, "run") as run:
            suite.main(["authored.jar", "--probe-mixed-repeats"])
        self.assertEqual(fail.exception.code, 2)
        run.assert_not_called()
        self.assertIn("--probe-mixed-repeats requires --verify or --verify-installed", stderr.getvalue())
        for mode in (["--verify"], ["--verify-installed", "authored-mods"]):
            with self.subTest(mode=mode), patch.object(suite, "run", return_value=0) as run:
                self.assertEqual(suite.main(["authored.jar", "--probe-mixed-repeats", *mode]), 0)
                self.assertTrue(run.call_args.args[0].probe_mixed_repeats)
