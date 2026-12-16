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
import port_trial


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

    def test_named_suites_keep_separate_reports_and_retry_names(self):
        self.package("garden-addon", [])
        for folder in ("", "doors", "shelves"):
            directory = self.tests / folder
            directory.mkdir(exist_ok=True)
            (directory / "open.txt").write_text(f"client join\ncmd give @a garden:{folder or 'leaf'}")
        (self.tests / "doors/plain.txt").write_text("client join\ncmd give @a other:hinge")
        flat = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in flat["cases"]], ["open"])
        self.args.scenario.extend(["doors/*", "doors/open", "shelves/o*"])
        batch = port_clients.select(self.entries, self.args)
        self.assertEqual([r["scenario"] for r in batch["cases"]], ["open", "doors/open", "shelves/open"])
        trial = self.root / "batch"

        def play(command, *, stdout, **kwargs):
            data = dict(status="PASS", steps=[dict(step="client join", status="PASS")])
            stdout.write(json.dumps(data).encode())
            return argparse.Namespace(returncode=0)

        with patch.object(port_clients.subprocess, "run", side_effect=play) as launch:
            for row in batch["cases"]:
                port_clients.run(row, trial, Path("server"), Path("bot"), self.jar, {}, 25565)
                self.assertEqual(row["status"], "passed", row)
                self.assertIn(self.tests / (row["scenario"] + ".txt"), launch.call_args.args[0])
                self.assertTrue(Path(row["directory"]).is_file())
        self.assertEqual(len({r["directory"] for r in batch["cases"]}), 3)
        saved = self.root / "results.json"
        for row in batch["cases"]:
            row["status"] = "failed" if row["scenario"] == "doors/open" else "passed"
        saved.write_text(json.dumps(dict(batch, status="failed")))
        retry = port_clients.select(self.entries, self.args)
        port_checks.retry_cases(retry, saved)
        self.assertEqual([r["scenario"] for r in retry["cases"]], ["doors/open"])
        for bad in ("doors//open", "doors/../open", "./open", "/open", "*/open", r"doors\open", "c:/open"):
            with self.subTest(bad=bad), self.assertRaisesRegex(ValueError, "expected client scenario"):
                port_clients.scenes([bad], {"garden"})

    def test_selection_refuses_an_indirect_suite_before_scanning(self):
        outside = self.root / "outside"
        outside.mkdir()
        (outside / "open.txt").write_text("client join\ncmd give @a garden:leaf")
        try:
            (self.tests / "linked").symlink_to(outside, target_is_directory=True)
        except OSError as error:
            self.skipTest(f"directory symlinks unavailable: {error}")
        with self.assertRaisesRegex(ValueError, "linked or indirect"):
            port_clients.scenes(["linked/*"], {"garden"})

    def test_missing_setup_provider_blocks_only_the_dependent_scene_before_launch(self):
        self.package("garden-addon", [])
        self.package("rain-tanks", [])
        self.enterContext(patch.object(port_trial, "ROOT", self.root))
        tank = self.root / "mods/rain-tanks"
        (tank / "resources/assets/raintanks").mkdir(parents=True)
        (tank / "Cargo.toml").write_text('[package]\nname = "rain-tanks"\n')
        (self.tests / "tank.txt").write_text(
            "# Set up both ports\ncmd give @a garden:leaf\ncmd setblock 2 150 0 raintanks:tank[facing=south]\n"
            "client join\ncmd give @a raintanks:bucket 2\n")
        (self.tests / "leaf.txt").write_text(
            "# cmd setblock 1 2 3 raintanks:tank\nclient join\ncmd give @a garden:leaf\n"
            "cmd execute if block 2 150 0 raintanks:tank run say optional\n")
        self.args.list_scenarios = self.args.json = True
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
        report = json.loads(log.getvalue())
        self.assertEqual(report["counts"], {"pending": 1, "blocked": 1})
        blocked = report["cases"][1]
        self.assertEqual(blocked["missing"], {"rain-tanks": {"line": 3, "resource": "raintanks:tank"}})
        self.assertIn("--with-package rain-tanks", blocked["reason"])
        self.assertNotIn("rain-tanks", report["dependencies"])
        self.args.list_scenarios = False
        self.args.scenario = ["tank"]
        with patch.object(port_trial, "binaries") as binaries, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_clients.verify(self.entries, self.args), 1)
            binaries.assert_not_called()
        self.args.retry_from, = (self.root / "cache/port-trials").glob("client-*/results.json")
        self.args.list_scenarios = True
        self.args.with_package = ["rain-tanks"]
        with contextlib.redirect_stdout(io.StringIO()) as log:
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)
        self.assertEqual(json.loads(log.getvalue())["cases"][0]["retry_of"]["status"], "blocked")
        self.args.with_package = []
        with zipfile.ZipFile(self.root / "garden-addon.mmc", "a") as bundle:
            bundle.writestr("assets/raintanks/items/tank.json", "{}")
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(port_clients.verify(self.entries, self.args), 0)

    def test_only_client_bindings_can_name_local_subdirectories(self):
        (self.tests / "doors").mkdir()
        (self.tests / "doors/open.txt").touch()
        row = dict(port=str(self.port), hooks=[dict(owner="demo/Door", method="open()V")])
        rules = self.port / "hook-checks.json"
        for kind, name in (("client", "doors/open"), ("client", "../open"), ("scenarios", "doors/open")):
            rules.write_text(json.dumps({"demo/Door.open()V": {"review": "door", kind: [name]}}))
            if kind == "client" and name == "doors/open":
                port_actions.bind(row)
                self.assertNotIn("stale", row)
            else:
                with self.assertRaisesRegex(ValueError, f"invalid {kind}"):
                    port_actions.bind(row)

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
