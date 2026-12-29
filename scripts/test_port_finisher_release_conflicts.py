"""Do not choose either side of a conflicting canonical finisher recipe."""

import contextlib
import io
import json
import runpy
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_recipe_shapes as shapes
from port_jar import Release

STABLE = {"type": shapes.RECOLOR, "ingredient": "#demo:devices",
          "color": "green", "result": "demo:green_cabinet"}
RED = dict(STABLE, color="red", result="demo:red_cabinet")
BLUE = dict(STABLE, color="blue", result="demo:blue_cabinet")
ORDINARY = {"type": "minecraft:crafting_shapeless", "ingredients": ["demo:input"],
            "result": {"id": "demo:ordinary"}}
PREFIX = "data/demo"
SINGULAR = "recipe/coloring/choice.json"
PLURAL = "recipes/coloring/choice.json"
CANONICAL = f"demo/{SINGULAR}"


def next_tier(pattern):
    return {"type": shapes.NEXT, "pattern": pattern,
            "key": {"A": "demo:basic_upgrade", "B": "minecraft:stone"},
            "result": {"id": "demo:advanced_upgrade", "count": 1},
            "neoforge:conditions": [{"type": "sophisticatedcore:item_enabled",
                                     "itemRegistryName": "demo:advanced_upgrade"}]}


class FinisherReleaseConflicts(unittest.TestCase):
    def archive(self, members):
        with tempfile.TemporaryDirectory() as scratch:
            jar = Path(scratch) / "release.jar"
            with zipfile.ZipFile(jar, "w") as archive:
                for name, value in members:
                    archive.writestr(name, json.dumps(value))
            release = Release(jar, normalize=False)
        rules = dict(source_sha256=release.sha256, namespace="demo", recipe_namespace="demo",
                     serializers=[shapes.RECOLOR], plain_sources=[])
        return release, rules

    def test_next_tier_requires_rectangular_shaped_source(self):
        name = f"{PREFIX}/recipe/advanced.json"
        expected = [("demo:advanced", shapes.NEXT, ["demo:basic_upgrade"],
                     "demo:advanced_upgrade", None)]
        for pattern in (["AB"], [" A ", "BBB"], ["AB", "BB"]):
            with self.subTest(pattern=pattern):
                release, rules = self.archive([(name, next_tier(pattern))])
                rules["serializers"] = [shapes.NEXT]
                self.assertEqual(shapes.finisher_rows(release, rules), expected)
                self.assertEqual(shapes.finisher_module(shapes.finisher_rows(release, rules)),
                                 shapes.finisher_module(expected))
        for pattern in (["AB", "B"], ["A", "BB"], ["AB", "B", "BB"]):
            with self.subTest(pattern=pattern):
                release, rules = self.archive([(name, next_tier(pattern))])
                rules["serializers"] = [shapes.NEXT]
                with self.assertRaisesRegex(ValueError, "review next-tier ingredient selection"):
                    shapes.finisher_rows(release, rules)

    def test_ragged_next_tier_refuses_existing_generated_selector_write(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            jar, port = root / "release.jar", root / "port"
            port.mkdir()
            (port / "src").mkdir()
            output = port / shapes.FINISH_MODULE
            args = ["port_recipe_shapes", str(jar), "--port", str(port), "--write"]

            def fixture(pattern):
                with zipfile.ZipFile(jar, "w") as archive:
                    archive.writestr(f"{PREFIX}/recipe/advanced.json", json.dumps(next_tier(pattern)))
                release = Release(jar, normalize=False)
                rules = dict(source_sha256=release.sha256, namespace="demo", recipe_namespace="demo",
                             serializers=[shapes.NEXT], plain_sources=[])
                (port / "finish-rules.json").write_text(json.dumps(rules))

            def run():
                with patch("sys.argv", args), contextlib.redirect_stdout(io.StringIO()), \
                        contextlib.redirect_stderr(io.StringIO()) as errors:
                    with self.assertRaises(SystemExit) as stopped:
                        runpy.run_path(shapes.__file__, run_name="__main__")
                return stopped.exception.code, errors.getvalue()

            fixture(["AB", "BB"])
            self.assertEqual(run()[0], 0)
            prior = output.read_bytes()
            fixture(["AB", "B"])
            code, errors = run()
            self.assertEqual(code, 2)
            self.assertIn("review next-tier ingredient selection", errors)
            self.assertEqual(output.read_bytes(), prior)

    def test_canonical_conflict_refuses_either_selected_side_or_a_hidden_side(self):
        red = (f"{PREFIX}/{SINGULAR}", RED)
        for label, alternate in (("both finishers", BLUE), ("one non-finisher", ORDINARY)):
            blue = (f"{PREFIX}/{PLURAL}", alternate)
            for first, last in ((red, blue), (blue, red)):
                with self.subTest(case=label, last=last[0]):
                    release, rules = self.archive([
                        first, (f"{PREFIX}/recipe/coloring/stable.json", STABLE), last])
                    self.assertEqual(release.issues[CANONICAL], "conflicting plural and singular resources")
                    self.assertEqual(release.data[CANONICAL][0], last[1])
                    self.assertEqual(release.data["demo/recipe/coloring/stable.json"][0], STABLE)
                    with self.assertRaisesRegex(ValueError, r"demo/recipe/coloring/choice\.json: conflicting"):
                        shapes.finisher_rows(release, rules)

    def test_identical_aliases_and_other_namespaces_do_not_block_stable_finishers(self):
        release, rules = self.archive([
            (f"{PREFIX}/{SINGULAR}", RED),
            (f"{PREFIX}/{PLURAL}", dict(reversed(list(RED.items())))),
            (f"{PREFIX}/recipe/coloring/stable.json", STABLE),
            (f"data/other/{SINGULAR}", BLUE),
            (f"data/other/{PLURAL}", ORDINARY),
        ])
        self.assertNotIn(CANONICAL, release.issues)
        self.assertIn(f"other/{SINGULAR}", release.issues)
        self.assertEqual(shapes.finisher_rows(release, rules), [
            ("demo:coloring/choice", shapes.RECOLOR, ["#demo:devices"], "demo:red_cabinet", "red"),
            ("demo:coloring/stable", shapes.RECOLOR, ["#demo:devices"], "demo:green_cabinet", "green"),
        ])
