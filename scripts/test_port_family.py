"""Check generation and release updates without shipping Java mod assets."""

import io
import json
import tempfile
import unittest
import zipfile
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace

import port_family


class FamilyTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        spec = {"namespace": "demo", "atlas": "chests", "variants": [
            {"block": "new_*", "source": "old_*", "tag": "other:storage",
             "sprites": ["chest/*/open"]},
            {"block": "locked_*", "source": "old_*"},
        ]}
        rules = self.root / "rules.json"
        rules.write_text(json.dumps(spec))
        template = self.root / "template"
        template.write_text("start\n# @each\nset {{source}} {{block}} {{index}}\n# @end\nstop\n")
        self.args = SimpleNamespace(
            port=self.root / "port", table=self.root / "compat.rs.in", rules=rules,
            jar=self.jar("first", ["oak"]), against=None, check=False, write=True,
            template=template, scenario=self.root / "all.txt")

    def jar(self, name, keys, missing=""):
        path = self.root / (name + ".jar")
        with zipfile.ZipFile(path, "w") as archive:
            labels = {}
            for key in keys:
                for prefix in ("old", "locked", "new"):
                    block = prefix + "_" + key
                    if block != missing:
                        archive.writestr(f"assets/demo/blockstates/{block}.json", "{}")
                    archive.writestr(f"assets/demo/models/item/{block}.json", "{}")
                    labels["block.demo." + block] = f'The "{key}" box'
                if missing != "sprite":
                    archive.writestr(f"assets/demo/textures/chest/{key}/open.png", name)
            archive.writestr("assets/demo/lang/en_us.json", json.dumps(labels))
        return path

    def generate(self):
        with redirect_stdout(io.StringIO()) as output:
            self.assertEqual(port_family.run(self.args), 0)
        return json.loads(output.getvalue())

    def test_unrelated_assets_survive_and_edits_block_the_whole_update(self):
        manifest = self.args.port / "resources/assets/demo/moddedmc/local_client_assets.json"
        manifest.parent.mkdir(parents=True)
        manifest.write_text('{"textures":["textures/other.png"],"translations":["demo.info"]}')
        self.generate()
        self.assertIn(r'The \"oak\" box', self.args.table.read_text())
        self.assertEqual(self.args.scenario.read_text().splitlines(),
                         ["start", "set demo:old_oak demo:new_oak 1", "set demo:old_oak demo:locked_oak 2", "stop"])
        self.args.scenario = None
        self.args.against = self.args.jar
        self.args.jar = self.jar("second", ["oak", "ash"])
        original = self.args.table.read_bytes()
        self.args.table.write_text("manual")
        with self.assertRaisesRegex(ValueError, "locally edited"):
            self.generate()
        self.assertNotIn("ash", manifest.read_text())
        self.args.table.write_bytes(original)
        report = self.generate()
        self.assertEqual(report["new"], ["demo:locked_ash", "demo:new_ash"])
        self.assertEqual([a["change"] for a in report["assets"] if "oak" in a["path"]], ["changed"])
        value = json.loads(manifest.read_text())
        self.assertEqual(value["translations"], ["demo.info"])
        self.assertIn("textures/other.png", value["textures"])
        self.assertEqual(len(value["atlas_sprites"]["chests"]), 2)
        self.assertEqual(self.generate()["changed"], [])

    def test_incomplete_family_or_retired_id_never_rewrites_a_port(self):
        self.args.jar = self.jar("incomplete", ["oak"], "sprite")
        with self.assertRaisesRegex(ValueError, "missing sprite"):
            self.generate()
        self.args.jar = self.jar("incomplete", ["oak", "ash"], "locked_ash")
        with self.assertRaisesRegex(ValueError, "unpaired"):
            self.generate()
        self.args.against = self.jar("prior", ["oak", "ash"])
        self.args.jar = self.jar("removed", ["oak"])
        with self.assertRaisesRegex(ValueError, "retired"):
            self.generate()
        self.assertFalse(self.args.table.exists())
        self.assertFalse(self.args.scenario.exists())

    def test_output_aliases_and_misspelled_rules_do_not_write(self):
        self.args.scenario = self.args.table
        with self.assertRaisesRegex(ValueError, "conflicting output"):
            self.generate()
        self.assertFalse(self.args.table.exists())
        self.args.scenario = None
        spec = json.loads(self.args.rules.read_text())
        rule = spec["variants"][0]
        rule["sprite"] = rule.pop("sprites")
        self.args.rules.write_text(json.dumps(spec))
        with self.assertRaisesRegex(ValueError, "invalid variant"):
            self.generate()
        self.assertFalse(self.args.table.exists())
