"""Selection and evidence for isolated client trials."""

import argparse
import contextlib
import io
import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import importer_cohort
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

    def test_warm_compatibility_refuses_persistent_or_cold_client_state(self):
        scene = self.tests / "warm.txt"
        good = ("area 0 0 0 1 1 1\nstart\nclient join\nclient wait_resource_pack\n"
                'client assert_model {"pos":[0,0,0]}\nclient assert_no_render_errors\nclient disconnect\nstop\n')
        scene.write_text(good, encoding="utf-8")
        self.assertIsNone(port_clients.warm_fixture_reason(scene))
        for old, new in (
            ("client assert_model", "client bind_key"),
            ('{"pos":[0,0,0]}', '{"since_tick":0}'),
            ("client assert_model", "client\tset_hud_hidden"),
            ("client wait_resource_pack\n", ""),
            ("client wait_resource_pack", 'client wait_resource_pack {"required":false}'),
            ("client assert_model", "client open_screen"),
            ('client assert_model {"pos":[0,0,0]}', 'client key_press {"mapping":"key.togglePerspective"}'),
            ("client assert_no_render_errors\n", ""),
            ("client disconnect\n", ""),
            ("start\n", "start\nrestart\n"),
            ("start\n", "client-config-file options.txt options.txt\nstart\n"),
            ("start\n", "world-file known.dat level.dat\nstart\n"),
        ):
            with self.subTest(new=new):
                scene.write_text(good.replace(old, new), encoding="utf-8")
                self.assertIsNotNone(port_clients.warm_fixture_reason(scene))

    def test_actual_batch_envelope_and_reused_launcher_cannot_invent_passes(self):
        import hashlib
        trial = self.root / "runs"
        origin_mods = self.root / "mods"
        origin_mods.mkdir()
        (origin_mods / "sample.mmc").write_bytes(b"demo")
        kit = {"mods_directory": str(origin_mods), "packages": {
            "sample.mmc": hashlib.sha256(b"demo").hexdigest()}}
        scenarios, reports = [], []
        actual_results = {"join": {"connected": True, "username": "TestClient", "native_window_unfocused": True},
                          "wait_resource_pack": {"loaded": True, "reload_completed": True, "pack_ids": ["current"]},
                          "assert_no_render_errors": {"errors": []}, "disconnect": {"connected": False}}
        raw = ("INFO moddedmc: loaded sample 1 from mods/sample.mmc\nINFO moddedmc: loaded 1 mods in 1ms\n"
               "Started server; took 0s\nINFO pumpkin_core: Completed save!\n")
        first = trial / "case-0"
        for index in range(2):
            scene = self.tests / f"warm-{index}.txt"
            commands = ["start", "client join", "client wait_resource_pack",
                        "client assert_no_render_errors", "client disconnect", "stop"]
            scene.write_text("\n".join(commands) + "\n", encoding="utf-8")
            run = trial / f"case-{index}"
            (run / "server/mods").mkdir(parents=True)
            (run / "server/mods/sample.mmc").write_bytes(b"demo")
            (run / "server/console.log").write_text(raw, encoding="utf-8")
            (run / "client").mkdir()
            (run / "client/companion-build.json").write_text(json.dumps({"jar_sha256": "a" * 64}), encoding="utf-8")
            files = ["server/console.log", "client/companion-build.json"]
            if index == 0:
                (run / "launcher.log").write_text("actual launcher\n", encoding="utf-8")
                files.append("launcher.log")
            report = dict(status="PASS", error=None, directory=str(run), scenario=str(scene),
                          artifacts=files, client_launch={"origin": str(first), "pid": 123, "reused": bool(index)},
                          steps=[dict(line=i, step=line, status="PASS", result=actual_results.get(line.removeprefix("client ")))
                                 for i, line in enumerate(commands, 1)])
            scenarios.append(scene)
            reports.append(report)

        def save():
            for report in reports:
                (Path(report["directory"]) / "report.json").write_text(json.dumps(report), encoding="utf-8")

        def verify(code=0, companion="a" * 64, linux_natives=None, headless_audio=None):
            save()
            return port_clients.batch_outcomes(reports, code, scenarios, trial, kit,
                                               companion_sha256=companion, linux_natives=linux_natives,
                                               headless_audio=headless_audio)

        data = verify()
        self.assertEqual([item["verified_package_boots"] for item in data], [1, 1])
        self.assertEqual([item["client_launch"]["reused"] for item in data], [False, True])
        pin = importer_cohort.LINUX_NATIVE_MIRROR_SHA256
        mirror = {"sha256": pin}
        with self.assertRaisesRegex(ValueError, "did not verify"):
            verify(linux_natives=mirror)
        (first / "launcher.log").write_text("actual launcher\n[stock-runtime] native-mirror-sha256=" + pin
                                            + " files=34\n", encoding="utf-8")
        self.assertEqual([item["verified_linux_native_mirror"] for item in verify(linux_natives=mirror)], [pin, pin])
        self.assertFalse((trial / "case-1/launcher.log").exists())
        self.assertFalse((first / "client/ready.json").exists())
        with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
            verify(headless_audio="pulse")
        with (first / "launcher.log").open("a", encoding="utf-8") as log:
            log.write("[stock-audio] backend=pulse sink=mmc_stock stream=1 game-pid=123 "
                      "mixer=unmuted-uncorked capture=none\n")
        self.assertEqual([item["verified_headless_audio"] for item in verify(headless_audio="pulse")],
                         ["pulse", "pulse"])
        origin_log = first / "launcher.log"
        valid_log = origin_log.read_text(encoding="utf-8")
        origin_log.write_text(valid_log.replace("game-pid=123", "game-pid=124"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
            verify(headless_audio="pulse")
        origin_log.write_text(valid_log, encoding="utf-8")
        self.assertFalse((trial / "case-1/launcher.log").exists())
        with self.assertRaisesRegex(ValueError, "aggregate exit"):
            verify(code=1)
        with self.assertRaisesRegex(ValueError, "different Companion"):
            verify(companion="b" * 64)
        reports[1]["client_launch"]["pid"] = 124
        with self.assertRaisesRegex(ValueError, "launch provenance"):
            verify()
        reports[1]["client_launch"]["pid"] = 123
        reports[1]["steps"][2]["result"] = {"loaded": False}
        with self.assertRaisesRegex(ValueError, "active resource pack"):
            verify()
        reports[1]["steps"][2]["result"] = actual_results["wait_resource_pack"]
        (Path(reports[1]["directory"]) / "server/console-1.log").write_text(raw, encoding="utf-8")
        reports[1]["artifacts"].append("server/console-1.log")
        with self.assertRaisesRegex(ValueError, "per-boot console"):
            verify()
        (Path(reports[1]["directory"]) / "server/console-1.log").unlink()
        reports[1]["artifacts"].remove("server/console-1.log")
        reports[1]["status"] = reports[1]["steps"][2]["status"] = "FAIL"
        data = verify(code=1)
        self.assertEqual([item["status"] for item in data], ["passed", "failed"])
        self.assertNotIn("client_launch", data[1])
        with self.assertRaisesRegex(ValueError, "aggregate exit"):
            verify(code=2)
        rows = [dict(scenario=scene.stem, sha256=port_clients.port_server.digest(scene),
                     status="pending", rigs=False) for scene in scenarios]
        def launch(command, *, stdout, **kwargs):
            self.assertIn("client-batch", command)
            stdout.write(json.dumps(reports).encode())
            return argparse.Namespace(returncode=1)
        with patch.object(port_clients.subprocess, "run", side_effect=launch):
            port_clients.run_batch(rows, self.root, Path("server"), Path("bot"), self.jar,
                                   {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1"}, 25565)
        self.assertEqual([row["status"] for row in rows], ["passed", "failed"])
        self.assertEqual(rows[0]["verified_package_boots"], 1)
        self.assertFalse(rows[0]["client_launch"]["reused"])
        blocked = [dict(rows[0], status="pending", rigs=True)]
        with patch.object(port_clients.subprocess, "run") as launch:
            port_clients.run_batch(blocked, self.root, Path("server"), Path("bot"), self.jar,
                                   {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1"}, 25565)
        launch.assert_not_called()
        self.assertEqual(blocked[0]["status"], "failed")
        self.assertIn("without rigs", blocked[0]["first"]["reason"])

    def test_explicit_headless_audio_plan_and_actual_jvm_marker(self):
        key = "MMC_CLIENT_HEADLESS_AUDIO"
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_headless_audio({}), {})
            self.assertEqual(importer_cohort.stock_headless_audio({"headless_audio": "pulse"}), {key: "pulse"})
            with self.assertRaisesRegex(ValueError, "invalid or ambient"):
                importer_cohort.stock_headless_audio({"headless_audio": "null"})
            with patch.dict(os.environ, {key: "pulse"}):
                with self.assertRaisesRegex(ValueError, "explicit rig mode"):
                    importer_cohort.stock_headless_audio({})
            for env in ({"PULSE_SERVER": "unix:/foreign"}, {"ALSOFT_DRIVERS": "null"},
                        {"MMC_CLIENT_GRADLE_DAEMON": "1"}):
                with patch.dict(os.environ, env), self.assertRaisesRegex(ValueError, "ambient override"):
                    importer_cohort.stock_headless_audio({"headless_audio": "pulse"})
        origin = self.root / "audio-origin"
        (origin / "client").mkdir(parents=True)
        self.assertFalse((origin / "client/ready.json").exists())
        log = origin / "launcher.log"
        marker = "[stock-audio] backend=pulse sink=mmc_stock stream=1 game-pid=123 mixer=unmuted-uncorked capture=none\n"
        for raw in ("", marker.replace("pid=123", "pid=0"), marker.replace("unmuted", "muted"), marker + marker):
            log.write_text(raw, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
                port_clients.stock_headless_audio_receipt(origin, "pulse")
        log.write_text("normal startup\n" + marker, encoding="utf-8")
        port_clients.stock_headless_audio_receipt(origin, "pulse")
        port_clients.stock_headless_audio_receipt(origin, "pulse", 123)
        with self.assertRaisesRegex(ValueError, "actual JVM software audio stream"):
            port_clients.stock_headless_audio_receipt(origin, "pulse", 124)
        self.assertFalse((origin / "client/ready.json").exists())
        port_clients.stock_headless_audio_receipt(origin, None)

    def test_explicit_linux_native_mirror_pin_and_actual_launcher_receipt(self):
        mirror = self.root / "native-mirror"
        mirror.mkdir()
        pin = importer_cohort.LINUX_NATIVE_MIRROR_SHA256
        names = importer_cohort.LINUX_NATIVE_MIRROR_VARS
        rig = {"linux_natives": {"path": str(mirror), "sha256": pin}}
        selected = dict(zip(names, (str(mirror), pin), strict=True))
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(importer_cohort.stock_native_mirror({}), {})
            self.assertEqual(importer_cohort.stock_native_mirror(rig), selected)
            for spec in ({"path": str(mirror), "sha256": "0" * 64},
                         {"path": str(mirror) + "/.", "sha256": pin},
                         {"path": "relative", "sha256": pin}):
                with self.subTest(spec=spec), self.assertRaises(ValueError):
                    importer_cohort.stock_native_mirror({"linux_natives": spec})
            with patch.dict(os.environ, selected):
                self.assertEqual(importer_cohort.stock_native_mirror(rig), selected)
                with self.assertRaisesRegex(ValueError, "explicit rig pin"):
                    importer_cohort.stock_native_mirror({})
            with patch.dict(os.environ, {names[0]: str(self.root)}):
                with self.assertRaisesRegex(ValueError, "ambient Linux"):
                    importer_cohort.stock_native_mirror(rig)
        log = self.root / "launcher.log"
        expected = "[stock-runtime] native-mirror-sha256=" + pin + " files=34\n"
        for value in ("", "unrelated\n", expected.replace("files=34", "files=33"),
                      expected + expected.replace(pin, "0" * 64)):
            log.write_text(value, encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "did not verify"):
                importer_cohort.stock_native_mirror_receipt(log, rig["linux_natives"])
        log.write_text("normal startup\n" + expected, encoding="utf-8")
        importer_cohort.stock_native_mirror_receipt(log, rig["linux_natives"])
        importer_cohort.stock_native_mirror_receipt(log, None)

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
