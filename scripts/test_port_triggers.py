"""Keep native event and stat bindings pinned across advancement updates."""

import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_features
import port_modules
import port_plan
import port_triggers
from port_jar import Release, changed_files, write_files


class TriggerTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_modules, "ROOT", self.root))
        self.port = self.root / "mods/demo"
        self.port.mkdir(parents=True)
        (self.port / "Cargo.toml").write_text('[package]\nname="demo"\n')
        self.bindings = dict(START="demo:start", TOTAL=dict(
            advancement="demo:many", trigger="library:stat", stat="demo:jobs"))
        self.stat = dict(type="minecraft:custom", value="demo:jobs", bounds={"min": 5})
        self.many = dict(parent="demo:start", requirements=[["jobs"]], criteria=dict(
            jobs=dict(trigger="library:stat", conditions=self.stat)))
        self.start = dict(criteria=dict(start=dict(trigger="demo:start")), display=dict(
            title={"translate": "demo.title"}, description="Begin", icon={"item": "demo:press"}))

    def release(self, name="demo", lang='{"demo.title":"First job"}'):
        (self.port / port_triggers.RULES).write_text(json.dumps(self.bindings))
        jar = self.root / f"{name}.jar"
        with zipfile.ZipFile(jar, "w") as z:
            z.writestr("fabric.mod.json", '{"id":"demo"}')
            z.writestr("assets/demo/lang/en_us.json", lang)
            z.writestr("data/demo/advancements/start.json", json.dumps(self.start))
            z.writestr("data/demo/advancement/many.json", json.dumps(self.many))
        return str(jar)

    def test_update_tracks_criteria_rust_and_resources_and_refuses_local_edits(self):
        old = self.release()
        files = port_triggers.generate(old, self.port)
        write_files(files)
        path = self.port / "resources/data/demo/advancement"
        event = json.loads((path / "start.json").read_bytes())
        self.assertEqual(event["display"]["icon"], {"id": "demo:press"})
        self.assertEqual(event["display"]["title"]["fallback"], "First job")
        self.assertEqual(event["criteria"], self.start["criteria"])
        self.assertIn(b"register_custom_stat(registry, TOTAL)", files[self.port / port_triggers.OUTPUT])
        port_modules.refresh([dict(jar=old, port=str(self.port))], ["trigger"], write=True, explicit=True)
        self.stat["bounds"] = dict(min=7, max=10)
        new = self.release("update")
        entry = dict(jar=new, port=str(self.port), sha256=Release(new).sha256)
        row, = port_plan.generated(entry, {})
        self.assertEqual((row["status"], row["advancements"]), ("differs", 2))
        change = [dict(jar=new, port=str(self.port), against=old)]
        target = path / "many.json"
        prior = target.read_bytes()
        target.write_text("{}")
        with self.assertRaisesRegex(ValueError, "edited"):
            changed_files(port_triggers.generate(new, self.port), files, True)
        with self.assertRaisesRegex(ValueError, "locally edited"):
            port_modules.refresh(change, [], write=True)
        target.write_bytes(prior)
        port_modules.refresh(change, [], write=True)
        criterion = json.loads(target.read_bytes())["criteria"]["jobs"]
        self.assertEqual(criterion, dict(trigger="demo:jobs", conditions=self.stat))
        self.assertEqual(next(port_plan.generated(entry, {}))["status"], "matches")

    def test_changes_outside_the_binding_stay_in_review(self):
        cases = [
            (self.many, dict(rewards={"experience": 2}), "without rewards"),
            (self.many, dict(parent="demo:missing"), "missing advancement parent"),
            (self.start, dict(parent="demo:many"), "cyclic"),
            (self.many, dict(requirements=[["other"]]), "criterion"),
            (self.start["criteria"]["start"], dict(trigger="demo:other"), "trigger"),
            (self.start["criteria"]["start"], dict(conditions={}), "event without arguments"),
            (self.stat, dict(value="demo:other"), "stat binding"),
            (self.stat, dict(bounds={"min": True}), "bounds"),
            (self.stat, dict(bounds={"min": 3, "max": 1}), "bounds"),
            (self.bindings["TOTAL"], dict(stat="foreign:jobs"), "namespace"),
            (self.bindings["TOTAL"], dict(stat="../jobs"), "namespaced"),
        ]
        for node, edit, message in cases:
            with self.subTest(edit=edit), patch.dict(node, edit), self.assertRaisesRegex(ValueError, message):
                port_triggers.generate(self.release(), self.port)
        with self.assertRaisesRegex(ValueError, "ambiguous translation"):
            port_triggers.generate(self.release(lang='{"demo.title":"a","demo.title":"b"}'), self.port)

    def test_config_gate_cannot_change_or_disappear(self):
        self.bindings["TOTAL"]["feature"] = "demo:legacy"
        with self.assertRaisesRegex(ValueError, "removed feature"):
            port_triggers.generate(self.release(), self.port)
        gate = dict(type=port_features.FEATURE, feature="demo:legacy")
        self.many["conditions"] = [gate]
        with patch.object(port_features, "bindings", return_value={"demo:legacy": ("config", "legacy")}):
            files = port_triggers.generate(self.release(), self.port)
            module = files[self.port / port_triggers.OUTPUT]
            self.assertIn(b"if !crate::legacy::enabled()", module)
            self.assertIn(b'"demo:advancement/many.json"', module)
            gate["feature"] = "demo:changed"
            with self.assertRaisesRegex(ValueError, "unsupported"):
                port_triggers.generate(self.release(), self.port)
