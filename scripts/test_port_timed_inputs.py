"""Inventory only: a timed-input declaration must never be a gameplay pass."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path

import port_timed_inputs as timed
from port_jar import Release

ROW = {"ingredients": [{"item": "test:fruit"}], "result": {"item": "test:juice"}, "time": 47}


def release(files):
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "fixture.zip"
        with zipfile.ZipFile(path, "w") as out:
            for key, value in files.items():
                out.writestr("data/" + key + ".json",
                             value if isinstance(value, bytes) else json.dumps(value))
        return Release(path, normalize=False)


class TimedInputTest(unittest.TestCase):
    def test_folder_and_nested_paths_are_opt_in_without_guessing_a_type(self):
        source = release({"a/infusion/fruit": ROW, "b/infusion/sub/fruit": ROW,
                          "a/recipes/fruit": ROW, "a/infusion_like/fruit": ROW})
        target = release({"a/infusion/fruit": dict(ROW, result={"item": "test:juice", "count": 1}),
                          "a/infusion/bottle": ROW})
        report = timed.compare(source, target, "infusion")
        self.assertEqual(report["counts"], {"matched": 1, "missing": 1, "additional": 1})
        self.assertEqual([r["path"] for r in report["records"]],
                         ["a/infusion/bottle.json", "a/infusion/fruit.json", "b/infusion/sub/fruit.json"])
        self.assertEqual(report["reference_sha256"], source.sha256)
        self.assertEqual(report["candidate_sha256"], target.sha256)
        self.assertIn("unobserved", report["scope"])

    def test_a_tag_is_not_a_literal_and_a_known_output_is_not_enough(self):
        for change in [dict(ingredients=[{"tag": "test:fruit"}]), dict(time=48),
                       dict(result={"item": "test:juice", "count": 2}),
                       dict(result={"item": "test:water"})]:
            with self.subTest(change=change):
                source = release({"a/infusion/x": ROW})
                target = release({"a/infusion/x": dict(ROW, **change)})
                report = timed.compare(source, target, "infusion")
                self.assertEqual(report["counts"], {"changed": 1})

    def test_reference_and_candidate_issues_are_not_matching_or_missing(self):
        plain = release({"a/infusion/x": ROW})
        bad = release({"a/infusion/x": b'{"time": 2,"time": 2}'})
        for left, right in [(plain, bad), (bad, plain)]:
            report = timed.compare(left, right, "infusion")
            self.assertEqual(report["counts"], {"review": 1})
            row = report["records"][0]
            issue = row["candidate" if right == bad else "reference"]["review"]
            self.assertIn("duplicate key", issue)

    def test_complex_or_malformed_rows_do_not_turn_into_matches(self):
        for value in [None, [], dict(ROW, result={"item": "test:juice", "nbt": "{x:1}"}),
                      dict(ROW, **{"forge:conditions": []}), dict(ROW, time=True),
                      dict(ROW, time=0), dict(ROW, time=2**31), dict(ROW, ingredients=[]),
                      dict(ROW, ingredients=ROW["ingredients"] * 2),
                      dict(ROW, ingredients=[{"item": "demo:x", "tag": "demo:t"}]),
                      dict(ROW, ingredients=[{"item": "../outside"}]),
                      dict(ROW, result={"item": "demo:x", "count": True}),
                      dict(ROW, result={"id": "demo:x"}), b'{"time":2,"time":4}']:
            with self.subTest(value=value):
                source = release({"a/infusion/x": value})
                report = timed.compare(source, source, "infusion")
                self.assertEqual(report["counts"], {"review": 1})

    def test_empty_or_standard_directories_do_not_pass_vacuously(self):
        source = release({"a/recipe/demo": ROW, "a/tags/demo": ROW})
        for folder in ["", "recipe", "tags", "recipes", "../infusion", "missing"]:
            with self.subTest(folder=folder), self.assertRaises(ValueError):
                timed.compare(source, source, folder)

    def test_emit_normalizes_only_reviewed_paths_and_preserves_tag_identity(self):
        source = release({"a/infusion/x": ROW,
                          "b/infusion/sub/x": dict(ROW, ingredients=[{"tag": "test:fruit"}]),
                          "a/recipe/ignored": ROW})
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp) / "staged"
            report = timed.emit_reviewed(source, "infusion", source.sha256, out)
            self.assertEqual(report["emitted"], ["a/infusion/x.json", "b/infusion/sub/x.json"])
            expected = dict(ROW, result={"item": "test:juice", "count": 1})
            self.assertEqual(json.loads((out / "data/a/infusion/x.json").read_text()), expected)
            tagged = json.loads((out / "data/b/infusion/sub/x.json").read_text())
            self.assertEqual(tagged["ingredients"], [{"tag": "test:fruit"}])
            self.assertFalse((out / "data/a/recipe").exists())
            self.assertIn("unobserved", report["scope"])
            with self.assertRaises(FileExistsError):
                timed.emit_reviewed(source, "infusion", source.sha256, out)

    def test_emit_requires_exact_pin_and_validates_all_rows_before_writing(self):
        with tempfile.TemporaryDirectory() as temp:
            out = Path(temp) / "staged"
            source = release({"a/infusion/valid": ROW})
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                timed.emit_reviewed(source, "infusion", "0" * 64, out)
            for bad in [dict(ROW, time=32767), dict(ROW, result={"item": "test:juice", "count": 65}),
                        dict(ROW, result={"item": "minecraft:air"}),
                        b'{"time":2,"time":8}']:
                mixed = release({"a/infusion/valid": ROW, "b/infusion/invalid": bad})
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    timed.emit_reviewed(mixed, "infusion", mixed.sha256, out)
                self.assertFalse(out.exists())
