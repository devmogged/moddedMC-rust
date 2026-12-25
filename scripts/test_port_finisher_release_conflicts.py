"""Do not choose either side of a conflicting canonical finisher recipe."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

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
