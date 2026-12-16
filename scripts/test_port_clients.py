"""Selection and evidence for isolated client trials."""

import argparse
import contextlib
import io
import json
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import port_actions
import port_checks
import port_clients


class ClientTrials(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.enterContext(patch.object(port_actions, "TESTS", self.root))
        self.tests = self.root / "client"
        self.tests.mkdir()
        self.port = self.root / "garden-addon"
        for namespace in ("garden", "minecraft"):
            (self.port / "resources/assets" / namespace).mkdir(parents=True)
        self.jar = self.root / "release.jar"
        with zipfile.ZipFile(self.jar, "w") as jar:
            jar.writestr("tests/client/foreign.txt", "client join\ncmd give @a garden:leaf")
        self.entries = [dict(port=str(self.port), jar=str(self.jar))]
        self.args = argparse.Namespace(scenario=["*"], with_package=[], verify_client=self.root, release_art=False)

    def package(self, name, dependencies):
        with zipfile.ZipFile(self.root / f"{name}.mmc", "w") as mod:
            mod.writestr("mod.json", json.dumps(dict(id=name, dependencies=dependencies)))

    def test_selection_uses_commands_and_explicit_packages_only(self):
        self.package("garden-addon", ["base"])
        self.package("base", [])
        (self.tests / "foreign.txt").write_text("# garden:leaf\nclient join\ncmd give @a old_garden:leaf")
        (self.tests / "plain.txt").write_text("client join\ncmd give @a minecraft:paper")
        (self.tests / "leaf.txt").write_text(
            'client join\nclient assert_item_displays {"model":"garden:leaf","rig":true,"count":1}')
        with self.assertRaisesRegex(ValueError, "base by garden-addon"):
            port_clients.select(self.entries, self.args)
        self.args.with_package = ["base"]
        self.args.scenario = ["*", "leaf"]
        report = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in report["cases"]], ["leaf"])
        self.assertTrue(report["packaged_only"] and report["cases"][0]["rigs"])
        self.args.scenario = ["plain", "*"]
        self.assertEqual(len(port_clients.select(self.entries, self.args)["cases"]), 2)
        for name in ("../escape", "foreign*", "missing"):
            self.args.scenario = [name]
            with self.assertRaises(ValueError):
                port_clients.select(self.entries, self.args)

    def test_retry_never_adds_a_passive_client_scene_from_an_old_report(self):
        self.package("garden-addon", [])
        (self.tests / "plain.txt").write_text("client join\ncmd give @a minecraft:paper")
        (self.tests / "leaf.txt").write_text("client join\ncmd give @a garden:leaf")
        saved = self.root / "results.json"
        old = dict(status="failed", kind="client", releases=[dict(package="garden-addon")],
                   cases=[dict(scenario="plain", status="failed"), dict(scenario="leaf", status="passed")])
        saved.write_text(json.dumps(old))
        self.args.retry_from = saved
        self.args.list_scenarios = self.args.json = True
        with self.assertRaisesRegex(ValueError, "outside the current selection"):
            port_clients.verify(self.entries, self.args)
        self.args.scenario.append("plain")
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)
        self.assertEqual([r["scenario"] for r in json.loads(log.getvalue())["cases"]], ["plain"])
        old.pop("kind")
        saved.write_text(json.dumps(old))
        with self.assertRaisesRegex(ValueError, "same kind"):
            port_clients.verify(self.entries, self.args)

    def test_first_failed_step_and_launch_failure_are_distinct(self):
        data = dict(status="PASS", steps=[dict(step="start", status="PASS")])
        self.assertEqual(port_clients.outcome(data, 0)["status"], "failed")
        data["steps"].append(dict(step="client join", status="PASS"))
        self.assertEqual(port_clients.outcome(data, 0)["status"], "passed")
        self.assertIn("exited with 2", port_clients.outcome(data, 2)["first"]["reason"])
        data["steps"].append(dict(step="client assert_item_displays", status="FAIL", line=12, detail="missing rig"))
        data["steps"].append(dict(step="client screenshot", status="NOT_RUN"))
        row = port_clients.outcome(data, 0)
        self.assertEqual((row["steps"], row["total_steps"]), (2, 4))
        self.assertEqual((row["status"], row["first"]["line"], row["first"]["reason"]), ("failed", 12, "missing rig"))
        path = self.root / "results.json"
        path.write_text(json.dumps(dict(kind="client", status="client checks passed", cases=[row])))
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_checks.inspect(path, 1, True), 1)
