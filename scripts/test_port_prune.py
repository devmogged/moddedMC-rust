import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import fast_scenario
import importer_cohort
import port_prune


class PortPruneTests(unittest.TestCase):
    def test_only_finished_direct_trials_lose_duplicate_payloads(self):
        with tempfile.TemporaryDirectory() as folder:
            ws = Path(folder)
            root = ws / "cache/port-trials"

            def put(path, data=b"keep"):
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                return path

            action = root / "actions-0a1b2c3d"
            case = dict(status="failed", directory="run-abcdefgh")
            report = dict(status="failed", cases=[case], runtime={})
            receipt = put(action / "results.json", json.dumps(report).encode())
            duplicate = put(action / case["directory"] / "mods/demo.mmc", b"A" * 1234)
            kept = [receipt, put(action / "mods/demo.mmc"), put(action / case["directory"] / "scenario.log"),
                    put(action / case["directory"] / "assets.jar"), put(action / "run-abcd9999/mods/unknown.mmc")]
            trial = root / "client-01234xyz"
            stock = dict(kind="client", status="client checks passed", cases=[dict(status="passed")], inputs={})
            kept += [put(trial / "results.json", json.dumps(stock).encode()), put(trial / "mods/demo.mmc"),
                     put(trial / "runs/one/report.json"), put(trial / "runs/one/screenshots/proof.png")]
            game = put(trial / "runs/one/client/game/mods/test.jar", b"B" * 256)
            for name, value in (("actions-11111111", dict(report, status="pending")),
                                ("actions-22222222", dict(report, cases=[dict(case, status="pending")])),
                                ("actions-33333333", dict(report, cases=[case, dict(case, directory="../other")])),
                                ("actions-44444444", {}), ("actions-55555555", report),
                                ("suite-33333333", report), ("joint-11111111", report)):
                kept += [put(root / name / "results.json", json.dumps(value).encode()),
                         put(root / name / case["directory"] / "mods/demo.mmc")]
            kept.append(put(root / "actions-55555555/process.json", b'{"pid":false}'))
            kept.append(put(ws / "run/native-batches/unconfirmed/server/world/saved.pump"))
            kept.append(put(ws / "run/scenario-active/.fast-scenario-owner"))
            kept.append(put(ws / "run/scenario-active/world/saved.pump"))
            kept.append(put(ws / "run/importer-cohorts/live/task/state.json"))
            kept.append(put(ws / "cache/importer-cohorts/live/task/server/world/region.pump"))
            for dry_run in (True, False):
                result = port_prune.prune_workspace(ws, full=True, keep_recent=0, min_age_minutes=0, dry_run=dry_run)
                self.assertEqual((result["reclaimed_bytes"], result["removed_items"]), (1490, 2))
                for file in kept:
                    self.assertTrue(file.is_file(), file)
                self.assertEqual((duplicate.exists(), game.exists()), (dry_run, dry_run))
            self.assertEqual(port_prune.prune_workspace(ws)["reclaimed_bytes"], 0)

    def test_live_process_check_is_read_only(self):
        # On Windows an os.kill(pid, 0) probe terminates its target.
        with subprocess.Popen([sys.executable, "-c", "import sys; sys.stdin.read()"], stdin=subprocess.PIPE) as child:
            try:
                self.assertTrue(port_prune._pid_alive(child.pid))
                self.assertIsNone(child.poll())
            finally:
                child.stdin.close()
                child.wait(timeout=10)
            self.assertFalse(port_prune._pid_alive(child.pid))

    def test_failed_removals_are_not_credited_and_linked_caches_are_ignored(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            direct = ws / "cache/importer-cohorts/old"
            world = direct / "server/world"
            world.mkdir(parents=True)
            (world / "a.pump").write_bytes(b"original")
            (direct / "result.json").write_bytes(b"{}")
            with patch.object(port_prune.shutil, "rmtree", side_effect=PermissionError):
                self.assertEqual(port_prune.prune_workspace(ws)["reclaimed_bytes"], 0)
            link = ws / "other/cache"
            link.parent.mkdir()
            try:
                link.symlink_to(ws / "cache", target_is_directory=True)
            except OSError:
                if os.name != "nt":
                    raise
                return
            self.assertEqual(port_prune.prune_workspace(link.parent, full=True, keep_recent=0)["removed_items"], 0)
            self.assertEqual((world / "a.pump").read_bytes(), b"original")

    def test_stock_cohort_keep_is_explicit_boolean_and_stock_scoped(self):
        row = dict(id="stock-paid", kind="stock", after=[], scenario="paid", port=3200,
                   kit={}, harness={}, rigs=False, rig={})

        def admitted(task):
            return importer_cohort.precheck(dict(version=1, revision="a" * 40, tasks=[task]), 1)

        for value in (None, False, True):
            task = row if value is None else dict(row, keep=value)
            tasks, ports = admitted(task)
            self.assertEqual(tasks[task["id"]], task)
            self.assertEqual(ports, {3200, 3201})

        batch = {k: v for k, v in row.items() if k != "scenario"}
        batch.update(scenarios=["paid-one", "paid-two"], keep=True)
        self.assertEqual(admitted(batch)[1], {3200, 3201, 3202, 3203})
        for invalid in (1, 0, "true", None, []):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "keep must be boolean"):
                admitted(dict(row, keep=invalid))
        for invalid in (dict(row, keep=True, unknown=True), dict(batch, scenario="extra"),
                        dict(batch, scenarios=["paid-one", "paid-one"]),
                        dict(row, keep=True, port=1)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                admitted(invalid)
        with self.assertRaises(ValueError):
            admitted(dict(id="check-paid", kind="check", after=[], package="demo", keep=True))
        native = dict(id="native-paid", kind="native", after=[], manifest={}, python=sys.executable,
                      jobs=1, keep=True)
        self.assertEqual(admitted(native)[0][native["id"]], native)

    def test_prepare_stock_only_pins_keep_when_explicit(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            root = base / "source"
            root.mkdir()
            kit = base / "kit"
            kit.mkdir()
            (kit / "demo.mmc").write_bytes(b"demo")
            home = base / "gradle"
            home.mkdir()
            companion = root / importer_cohort.COMPANION_JAR
            companion.parent.mkdir(parents=True)
            companion.write_bytes(b"test Companion")
            revision = "a" * 40
            names = ["paid-one", "paid-two", "paid-three"]
            fixture_preflight = ([root / (name + ".txt") for name in names], [], {})
            chunks = [[names[0]], names[1:]]
            for keep in (False, True):
                out = base / ("keep" if keep else "ordinary")
                argv = [str(out), "--scenario", names[0], "--scenario", names[1], "--scenario", names[2],
                        "--port-number", "3200", "--server", sys.executable, "--bot", sys.executable,
                        "--mods-directory", str(kit), "--harness", sys.executable,
                        "--gradle-home", str(home), "--java", sys.executable, "--pwsh", sys.executable]
                if keep:
                    argv.append("--keep")
                output = io.StringIO()
                with (patch.object(importer_cohort.nb, "ROOT", root),
                      patch.object(importer_cohort.nb, "git", return_value=(revision + "\n").encode()),
                      patch.object(importer_cohort, "privacy_gate"),
                      patch.object(importer_cohort, "clean"),
                      patch.object(importer_cohort, "preflight_stock_scenes", return_value=fixture_preflight),
                      patch.object(importer_cohort.port_screen_art, "check_screens"),
                      patch.object(importer_cohort, "stock_warm_chunks", return_value=chunks),
                      patch.object(importer_cohort, "stock_inputs") as inputs,
                      patch.object(importer_cohort.port_capacity, "snapshot", return_value={}),
                      patch.object(importer_cohort.port_capacity, "width", return_value=2),
                      redirect_stdout(output)):
                    self.assertEqual(importer_cohort.prepare_stock(argv), 0)
                inputs.assert_called_once()
                plan = json.loads((out / "cohort.json").read_text(encoding="utf-8"))
                summary = json.loads(output.getvalue())
                self.assertEqual(summary["sha256"], importer_cohort.nb.sha(out / "cohort.json"))
                self.assertEqual(plan["revision"], revision)
                self.assertEqual([task["port"] for task in plan["tasks"]], [3200, 3202])
                self.assertEqual(plan["tasks"][0]["scenario"], names[0])
                self.assertEqual(plan["tasks"][1]["scenarios"], names[1:])
                for task, reported in zip(plan["tasks"], summary["tasks"], strict=True):
                    self.assertEqual("keep" in task, keep)
                    self.assertEqual("keep" in reported, keep)
                    if keep:
                        self.assertIs(task["keep"], True)
                        self.assertIs(reported["keep"], True)
                self.assertEqual("keep" in inputs.call_args.args[0], keep)
                importer_cohort.precheck(plan, 1)

    def test_prune_stock_trial_removes_bulky_payloads_and_keeps_receipts(self):
        with tempfile.TemporaryDirectory() as tmp:
            trial = Path(tmp) / "trial"
            run = trial / "case-a" / "abc" / "run-1"
            (run / "server" / "world").mkdir(parents=True)
            (run / "server" / "mods").mkdir(parents=True)
            (run / "client" / "game").mkdir(parents=True)
            (run / "client" / "x11").mkdir(parents=True)
            (run / "server" / "world" / "r.0.0.pump").write_bytes(b"W" * 4096)
            generated = run / "server/world/datapacks/testclient_soph_templates/data/testclient_soph_templates/sophisticated_settingstemplates/reset_route.snbt"
            generated.parent.mkdir(parents=True)
            generated.write_bytes(b"{route:1b}\n")
            (run / "server" / "mods" / "sample.mmc").write_bytes(b"M" * 4096)
            (run / "client" / "game" / "shader.bin").write_bytes(b"G" * 4096)
            (run / "client" / "x11" / "X0").write_bytes(b"X" * 512)
            (run / "client" / "companion-copy.jar").write_bytes(b"J" * 2048)
            receipts = [
                run / "report.json",
                run / "launcher.log",
                run / "server" / "console.log",
                run / "client" / "companion-build.json",
                run / "client" / "warm-origin.json",
            ]
            for r in receipts:
                r.write_text("ok\n", encoding="utf-8")

            self.assertEqual(importer_cohort.prune_stock_trial(trial, keep=True), 0)
            self.assertTrue((run / "server" / "world").is_dir())
            self.assertEqual(generated.read_bytes(), b"{route:1b}\n")

            reclaimed = importer_cohort.prune_stock_trial(trial, keep=False)
            self.assertFalse(generated.exists())
            self.assertGreaterEqual(reclaimed, 4096 * 3 + 2048 + 512)
            for gone in (run / "server" / "world", run / "server" / "mods",
                         run / "client" / "game", run / "client" / "x11",
                         run / "client" / "companion-copy.jar"):
                self.assertFalse(gone.exists(), f"{gone} should be pruned")
            for kept in receipts:
                self.assertTrue(kept.is_file(), f"{kept} must be preserved")

    @staticmethod
    def _stock_report(run, artifacts, *, directory=None):
        report = dict(scenario="tests/client/paid.txt", directory=str(run if directory is None else directory),
                      status="FAIL", error=None, steps=[], artifacts=[str(Path(path)) for path in artifacts], metrics={})
        (run / "report.json").write_text(json.dumps(report), encoding="utf-8")

    def test_prune_stock_trial_keeps_only_validated_reported_client_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp).resolve()
            trial = ws / "cache/importer-cohorts/diagnostic"
            run = trial / "case" / ("a" * 32) / ("run-" + "1" * 16 + "-" + "2" * 32)
            def put(relative, data):
                path = run / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(data)
                return path
            kept = [put("client/game/logs/latest.log", b"latest"),
                    put("client/game/logs/debug.log", b"debug"),
                    put("client/game/crash-reports/nested/crash.txt", b"crash")]
            gone = [put("client/game/logs/other.log", b"L" * 23),
                    put("client/game/crash-reports/unlisted.txt", b"C" * 29),
                    put("client/game/crash-reports/mods/payload.jar", b"J" * 31),
                    put("client/game/world/region", b"W" * 37),
                    put("client/game/mods/demo.jar", b"M" * 41),
                    put("server/world/region", b"S" * 43)]
            self._stock_report(run, [p.relative_to(run) for p in kept]
                               + ["client/game/crash-reports/mods/payload.jar"])
            (trial / "result.json").write_text("{}", encoding="utf-8")
            before = {p: p.read_bytes() for p in kept}
            expected = sum(p.stat().st_size for p in gone)
            self.assertEqual(port_prune.prune_payloads(trial, dry_run=True)[0], expected)
            self.assertTrue(all(p.is_file() for p in kept + gone))
            self.assertEqual(importer_cohort.prune_stock_trial(trial), expected)
            self.assertTrue(all(not p.exists() for p in gone))
            self.assertEqual({p: p.read_bytes() for p in kept}, before)
            self.assertEqual(port_prune.prune_workspace(ws, min_age_minutes=0)["reclaimed_bytes"], 0)
            self.assertEqual({p: p.read_bytes() for p in kept}, before)
            self.assertTrue((run / "report.json").is_file())

    def test_prune_stock_trial_rejects_forged_report_and_linked_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp).resolve()
            trial = ws / "trial"
            outside = ws / "unrelated.log"
            outside.write_bytes(b"outside")
            for i, kind in enumerate(("wrong-directory", "unlisted", "escape", "linked", "hardlinked")):
                with self.subTest(kind=kind):
                    run = trial / ("a" * 32) / ("run-" + f"{i:016x}" + "-" + "b" * 32)
                    log = run / "client/game/logs/latest.log"
                    log.parent.mkdir(parents=True)
                    if kind in ("linked", "hardlinked"):
                        try:
                            if kind == "linked":
                                log.symlink_to(outside)
                            else:
                                if os.name == "nt":
                                    continue
                                os.link(outside, log)
                        except OSError:
                            if os.name != "nt":
                                raise
                            continue
                    else:
                        log.write_bytes(b"not trusted")
                    artifacts = ["client/game/logs/latest.log"]
                    if kind == "unlisted":
                        artifacts = []
                    elif kind == "escape":
                        artifacts = ["client/game/crash-reports/../../logs/latest.log", str(outside)]
                    self._stock_report(run, artifacts, directory=outside.parent if kind == "wrong-directory" else None)
                    port_prune.prune_payloads(run)
                    self.assertFalse((run / "client/game").exists())
                    self.assertEqual(outside.read_bytes(), b"outside")
                    self.assertTrue((run / "report.json").is_file())

    def test_fast_scenario_failure_prunes_world_and_mods_but_keeps_log(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            stub = root / "stub.py"
            stub.write_text(
                f"#!{sys.executable}\n"
                "import pathlib, sys\n"
                "if len(sys.argv) == 1:\n"
                "    w = pathlib.Path('world'); w.mkdir(exist_ok=True)\n"
                "    (w / 'region.pump').write_bytes(b'R' * 8192)\n"
                "    print('Started server; took 1ms', flush=True)\n"
                "    for line in sys.stdin:\n"
                "        if line.strip() == 'stop': break\n",
                encoding="utf-8",
            )
            stub.chmod(0o755)
            kit = root / "kit"
            kit.mkdir()
            (kit / "sample.mmc").write_bytes(b"P" * 4096)
            scene = root / "fail_case.txt"
            scene.write_text("start\nawait 0.1 NEVER_APPEARS\nstop\n", encoding="utf-8")
            run_dir = root / "run-fail"
            res = fast_scenario.run_scenario(
                scene,
                server_exe=stub,
                bot_exe=stub,
                mods_dir=kit,
                run_dir_override=run_dir,
                keep_run_dir=False,
                no_cache=True,
                quiet=True,
            )
            self.assertFalse(res.passed)
            self.assertTrue((run_dir / "scenario.log").is_file())
            self.assertFalse((run_dir / "world").exists())
            self.assertFalse((run_dir / "mods").exists())

    def test_prune_workspace_protects_active_and_caps_scenario_cache(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            done = ws / "cache" / "importer-cohorts" / "c1"
            (done / "task1" / "server" / "world").mkdir(parents=True)
            (done / "result.json").write_text("{}", encoding="utf-8")
            (done / "task1" / "server" / "world" / "a.pump").write_bytes(b"A" * 10240)
            active = ws / "cache" / "importer-cohorts" / "c2"
            (active / "task1" / "server" / "world").mkdir(parents=True)
            (active / "process.json").write_text(json.dumps({"pid": os.getpid()}), encoding="utf-8")
            (active / "task1" / "server" / "world" / "b.pump").write_bytes(b"B" * 10240)
            sc = ws / "cache" / "scenario-cache"
            sc.mkdir(parents=True)
            (sc / "old.json").write_bytes(b"C" * 4096)

            dry = port_prune.prune_workspace(ws, max_cache_mib=0, dry_run=True)
            self.assertEqual(dry["skipped_active"], 1)
            self.assertEqual(dry["reclaimed_bytes"], 10240 + 4096)
            self.assertTrue((done / "task1" / "server" / "world").exists())

            real = port_prune.prune_workspace(ws, max_cache_mib=0, dry_run=False)
            self.assertEqual(real["skipped_active"], 1)
            self.assertEqual(real["reclaimed_bytes"], 10240 + 4096)
            self.assertFalse((done / "task1" / "server" / "world").exists())
            self.assertTrue((active / "task1" / "server" / "world").exists())
            self.assertFalse((sc / "old.json").exists())

            proc = subprocess.run(
                [sys.executable, "-B", str(ROOT / "scripts" / "port_batch.py"),
                 "--prune", "--root", str(ws), "--full", "--keep-recent", "0", "--json"],
                capture_output=True, text=True, check=True,
            )
            out = json.loads(proc.stdout)
            self.assertEqual(out["skipped_active"], 1)
            self.assertFalse(done.exists())
            self.assertTrue(active.exists())


if __name__ == "__main__":
    unittest.main()
