import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fast_scenario
import port_trial


class TestFastScenario(unittest.TestCase):
    def test_line_stream_wakeup(self):
        stream = fast_scenario.LineStream()
        t0 = time.monotonic()
        th = threading.Thread(target=lambda: (time.sleep(0.03), stream.append("Started server; took 10ms")))
        th.start()
        n = stream.wait_for_update(0, timeout=2.0)
        th.join()
        self.assertEqual(n, 1)
        self.assertLess(time.monotonic() - t0, 0.5)

    def test_write_pumpkin_toml(self):
        with tempfile.TemporaryDirectory() as td:
            rd = Path(td)
            cfg = fast_scenario.write_pumpkin_toml(rd, 25565, seed="42", view_distance=6)
            self.assertIn('address = "127.0.0.1:25565"', cfg.read_text(encoding="utf-8"))
            fast_scenario.write_pumpkin_toml(rd, 31234, compression=True)
            updated = cfg.read_text(encoding="utf-8")
            self.assertIn('address = "127.0.0.1:31234"', updated)
            self.assertIn("enabled = true", updated)

    def test_port_pair_allocation_and_release(self):
        p = fast_scenario.find_free_port_pair()
        self.assertGreater(p, 1024)
        fast_scenario.release_port_pair(p)

    def test_mock_server_scenario(self):
        with tempfile.TemporaryDirectory() as td:
            td_path = Path(td)
            mock_srv = td_path / "mock_server.py"
            mock_srv.write_text(
                "#!/usr/bin/env python3\nimport sys\nprint('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    c = line.strip()\n"
                "    if c == 'ping': print('PONG_OK', flush=True)\n"
                "    elif c == 'count': print('Test passed. Count: 19', flush=True)\n"
                "    elif c == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(mock_srv, 0o755)
            scen = td_path / "sample.txt"
            scen.write_text("start\nawait-cmd 3 PONG_OK && ping\nprobe actors count\nexpect \\[probe\\] actors=19$\nreject BAD\nstop\n", encoding="utf-8")
            res = fast_scenario.run_scenario(scen, server_exe=mock_srv, bot_exe=mock_srv, quiet=True)
            self.assertTrue(res.passed, f"Unexpected failures: {res.failures}")


    def test_exact_repeated_bot_acknowledgements(self):
        cmd = "expect slot 0 minecraft:cookie 1"
        other = "expect riding ravager"
        lines = ["ok: unrelated", "PASS", "[bot] expect inventory", "[bot] did: " + cmd]
        self.assertEqual(fast_scenario.missing_bot_expects([cmd, cmd, other], lines), [cmd, other])
        self.assertEqual(fast_scenario.missing_bot_expects([cmd, other], lines + ["[bot] did: " + other]), [])
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\nprint('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n", encoding="utf-8")
            bot = root / "bot.py"
            bot.write_text(
                "#!/usr/bin/env python3\nimport sys\nseen = False\n"
                "for line in sys.stdin:\n    cmd = line.strip()\n    if cmd == 'quit': break\n"
                "    if cmd.startswith('expect '):\n"
                "        print('ok: unrelated', flush=True)\n"
                "        if not seen: print('[bot] did: ' + cmd, flush=True)\n"
                "        seen = True\n", encoding="utf-8")
            for path in (server, bot):
                path.chmod(0o755)
            scenario = root / "repeat.txt"
            scenario.write_text(f"start\nbotstart tester\nbot {cmd}\nbot {cmd}\nbot quit\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=bot, run_dir_override=root / "run", quiet=True)
            self.assertFalse(result.passed)
            self.assertEqual(result.failures.count("bot expect unacknowledged: " + cmd), 1)

    def test_normal_stop_does_not_accept_crash_or_timeout(self):
        for code, message, timeout in [
            ("import sys; sys.stdin.readline(); sys.exit(7)", "exit 7", 2.0),
            ("import sys,time; sys.stdin.readline(); time.sleep(10)", "before timeout", 0.3),
        ]:
            with self.subTest(message=message), subprocess.Popen(
                [sys.executable, "-c", code], stdin=subprocess.PIPE, text=True
            ) as proc:
                with self.assertRaisesRegex(RuntimeError, message):
                    fast_scenario.stop_process(proc, timeout, normal=True)
                self.assertIsNotNone(proc.poll())
        with subprocess.Popen(
            [sys.executable, "-c", "import sys; sys.stdin.readline()"], stdin=subprocess.PIPE, text=True
        ) as proc:
            self.assertEqual(fast_scenario.stop_process(proc, 2, normal=True), 0)
            with self.assertRaises(RuntimeError):
                fast_scenario.stop_process(proc, 2, normal=True)

    def test_boot_requires_every_actual_package_and_one_summary(self):
        paths = [Path("create.mmc"), Path("createaddition.mmc")]
        first = "moddedmc: loaded create 1 from mods/create.mmc"
        second = "moddedmc: loaded createaddition 1 from mods/createaddition.mmc"
        summary = "moddedmc: loaded 2 mods in 5ms"
        self.assertEqual(fast_scenario.assert_loaded_packages(paths, [first, second, summary], 2), summary)
        for lines in ([first, summary], [first, first, summary], [first, second], [first, second, summary, summary],
                      [first, second, "moddedmc: loaded 1 mods in 5ms"]):
            with self.assertRaises(RuntimeError):
                fast_scenario.assert_loaded_packages(paths, list(lines), 2)
        with self.assertRaises(RuntimeError):
            fast_scenario.assert_loaded_packages(paths, [first, second, summary], 1)
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep,
        }):
            root = Path(td)
            package = root / "create.mmc"
            package.write_bytes(b"mock package")
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\n"
                "print('moddedmc: loaded create 1 from mods/create.mmc', flush=True)\n"
                "print('moddedmc: loaded 1 mods in 5ms', flush=True)\n"
                "print('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n", encoding="utf-8")
            server.chmod(0o755)
            scenario = root / "two-boots.txt"
            scenario.write_text("start\nstop\nstart\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package],
                required_mmc_count=1, keep_run_dir=True, run_dir_override=root / "run", quiet=True)
            self.assertTrue(result.passed, result.failures)
            log = Path(result.log_path).read_text(encoding="utf-8")
            self.assertEqual(log.count("[mods] SHA256 "), 2)
            self.assertEqual(log.count("[scenario] normal-stop exit-code=0"), 2)
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package],
                required_mmc_count=2, run_dir_override=root / "bad", quiet=True)
            self.assertFalse(result.passed)
            server.write_text(server.read_text(encoding="utf-8") +
                              "print('moddedmc: create: registration failed', flush=True)\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods=[package],
                required_mmc_count=1, run_dir_override=root / "late", quiet=True)
            self.assertFalse(result.passed)
            self.assertTrue(any("registration failed" in message for message in result.failures))

    def test_explicit_kit_is_fully_staged_without_mods_directive(self):
        with tempfile.TemporaryDirectory() as td, patch.dict(os.environ, {
            "MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep,
        }):
            root = Path(td)
            kit = root / "kit"
            kit.mkdir()
            for name in ("create.mmc", "createaddition.mmc"):
                (kit / name).write_bytes(name.encode())
            server = root / "server.py"
            server.write_text(
                "#!/usr/bin/env python3\nimport sys\nfrom pathlib import Path\n"
                "packages = sorted(Path('mods').glob('*.mmc'))\n"
                "for package in packages: print(f'moddedmc: loaded {package.stem} 1 from {package}', flush=True)\n"
                "print(f'moddedmc: loaded {len(packages)} mods in 5ms', flush=True)\n"
                "print('Started server; took 5ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n",
                encoding="utf-8")
            server.chmod(0o755)
            scenario = root / "selected.txt"
            for i, declaration in enumerate(("", "mods target/mods/create.mmc\n",
                                             "mods target/mods/create.mmc target/mods/createaddition.mmc\n")):
                scenario.write_text(declaration + "start\nstop\n", encoding="utf-8")
                result = fast_scenario.run_scenario(
                    scenario, server_exe=server, bot_exe=server, mods_dir=kit, required_mmc_count=2,
                    keep_run_dir=True, run_dir_override=root / f"run-{i}", quiet=True)
                self.assertTrue(result.passed, result.failures)
                log = Path(result.log_path).read_text(encoding="utf-8")
                self.assertEqual(log.count("[mods] SHA256 "), 2)
                self.assertIn("moddedmc: loaded 2 mods in 5ms", log)
            scenario.write_text("mods target/mods/missing.mmc\nstart\nstop\n", encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods_dir=kit, run_dir_override=root / "missing", quiet=True)
            self.assertFalse(result.passed)
            self.assertFalse((root / "missing").exists())
            scenario.write_text("start\nstop\n", encoding="utf-8")
            server.write_text(server.read_text(encoding="utf-8") + "Path('mods/extra.mmc').write_bytes(b'late')\n",
                              encoding="utf-8")
            result = fast_scenario.run_scenario(
                scenario, server_exe=server, bot_exe=server, mods_dir=kit, run_dir_override=root / "extra", quiet=True)
            self.assertFalse(result.passed)
            self.assertIn("staged package set or bytes changed during gameplay", result.failures)
            self.assertEqual(sorted(p.name for p in kit.iterdir()), ["create.mmc", "createaddition.mmc"])

    def test_authored_defaults_and_unsupported_scenario(self):
        with tempfile.TemporaryDirectory() as td:
            scene = Path(td) / "settings.txt"
            scene.write_text("# ordinary -Seed -42 -ViewDistance 6 -SimulationDistance 8\nstart\nstop\n", encoding="utf-8")
            lines, authored = fast_scenario.read_normal_scenario(scene)
            self.assertEqual(lines, ["start", "stop"])
            self.assertEqual(fast_scenario.resolve_settings(authored, None, "12345", None, None, 4, None), ("-42", 6, 8))
            self.assertEqual(fast_scenario.resolve_settings(authored, "123", "12345", 5, 7, 4, None), ("123", 5, 7))
            self.assertEqual(fast_scenario.resolve_settings({}, None, "12345", None, None, 4, None), ("12345", 4, 4))
            for invalid in ("steps common\nstart\nstop\n", "config-file old.json config.json\nstart\nstop\n",
                            "datapack data test\nstart\nstop\n", "start-crash host_after_transfer_commit\nawait-crash\n",
                            "start\nstart\nstop\n", "start\nmods target/mods/create.mmc\nstop\n", "start\n",
                            "start\nexpect (?<name>dotnet)\nstop\n", "start\nawait-cmd 5 pattern && \nstop\n",
                            "start\nprobe only-name\nstop\n", "start\nwait nan\nstop\n"):
                scene.write_text(invalid, encoding="utf-8")
                with self.assertRaises(ValueError):
                    fast_scenario.read_normal_scenario(scene)
                self.assertIsNone(port_trial._translate_fast_cmd(
                    "scenario.ps1", ["-Scenario", scene, "-NoCache"],
                    {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep}))

    def test_no_shared_explicit_run_directory_or_port(self):
        for flag, value in (("--port", "30000"), ("--run-dir", "/tmp/one")):
            with self.assertRaises(SystemExit):
                fast_scenario.main(["a.txt", "b.txt", "--jobs", "2", flag, value])
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            scene = root / "simple.txt"
            scene.write_text("start\nstop\n", encoding="utf-8")
            run = root / "run"
            run.mkdir()
            sentinel = run / "existing"
            sentinel.write_text("keep", encoding="utf-8")
            result = fast_scenario.run_scenario(scene, server_exe=root / "missing", bot_exe=root / "missing",
                                                run_dir_override=run, quiet=True)
            self.assertFalse(result.passed)
            self.assertEqual(sentinel.read_text(encoding="utf-8"), "keep")
        p = fast_scenario.find_free_port_pair()
        try:
            with self.assertRaises(ValueError):
                fast_scenario.claim_explicit_port_pair(p)
        finally:
            fast_scenario.release_port_pair(p)

    def test_exclusive_claim_of_existing_empty_directory(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            run = root / "run"
            run.mkdir()
            barrier = threading.Barrier(2)
            claimed = threading.Event()
            loser_finished = threading.Event()

            def worker():
                barrier.wait(timeout=5)
                try:
                    claim = fast_scenario.claim_run_directory(run, "claim")
                except FileExistsError:
                    loser_finished.set()
                    return "denied"
                claimed.set()
                if not loser_finished.wait(timeout=5):
                    raise AssertionError("concurrent caller was not denied")
                claim.release()
                return "owned"

            with ThreadPoolExecutor(max_workers=2) as pool:
                results = [pool.submit(worker), pool.submit(worker)]
                self.assertEqual(sorted(f.result(timeout=7) for f in results), ["denied", "owned"])
            self.assertTrue(claimed.is_set())
            self.assertEqual(list(run.iterdir()), [])
            target = root / "target"
            target.mkdir()
            link = root / "link"
            link.symlink_to(target, target_is_directory=True)
            with self.assertRaises(ValueError):
                fast_scenario.claim_run_directory(link / "child", "claim")
            self.assertFalse((target / "child").exists())

    def test_shared_package_phase_releases_before_gameplay(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            a, b = root / "workspace", root / "generated"
            a.mkdir()
            b.mkdir()
            first_entered, second_ready, second_entered, release_first = [threading.Event() for _ in range(4)]
            calls = []

            def binaries(_):
                second_ready.set()
                return root / "server", root / "bot"

            def assert_held():
                acquired = port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False)
                if acquired:
                    port_trial._PACKAGE_BUILD_LOCK.release()
                self.assertFalse(acquired)

            def run_script(_shell, script, _params, log, _env):
                if script == "pack-mod.ps1":
                    assert_held()
                    if log.parent == a:
                        first_entered.set()
                        self.assertTrue(release_first.wait(timeout=5))
                    else:
                        second_entered.set()
                    calls.append(log.parent.name)
                else:
                    self.assertTrue(port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False))
                    port_trial._PACKAGE_BUILD_LOCK.release()
                    calls.append("gameplay")

            def verify(_):
                assert_held()
                calls.append("verify")

            with patch.object(port_trial, "ROOT", root), patch.object(port_trial.shutil, "which", return_value="pwsh"), \
                    patch.object(port_trial, "workspace_ports", return_value={"create": root / "mods" / "create"}), \
                    patch.object(port_trial, "binaries", side_effect=binaries), patch.object(port_trial, "run_script", side_effect=run_script):
                with ThreadPoolExecutor(max_workers=2) as pool:
                    first = pool.submit(port_trial.build_workspace_mods, a, ["create"])
                    self.assertTrue(first_entered.wait(timeout=5))
                    second = pool.submit(port_trial.build_and_run, b, ["probe"], root / "scene.txt",
                                         SimpleNamespace(port_number=30000), [], verify=verify, packaged_assets_only=True)
                    try:
                        self.assertTrue(second_ready.wait(timeout=5))
                        self.assertFalse(second_entered.wait(timeout=0.15))
                    finally:
                        release_first.set()
                    self.assertEqual(first.result(timeout=5), {})
                    second.result(timeout=5)
                self.assertEqual(calls, ["workspace", "generated", "verify", "gameplay"])
                with patch.object(port_trial, "run_script", side_effect=RuntimeError("pack failed")):
                    with self.assertRaisesRegex(RuntimeError, "pack failed"):
                        port_trial.build_and_run(b, ["probe"], root / "scene.txt", SimpleNamespace(port_number=30000), [])
                self.assertTrue(port_trial._PACKAGE_BUILD_LOCK.acquire(blocking=False))
                port_trial._PACKAGE_BUILD_LOCK.release()

    def test_port_trial_fast_translation(self):
        cmd = port_trial._translate_fast_cmd(
            "pack-mod.ps1", ["-Crate", "refinedstorage", "-OutDir", "/tmp/out", "-NoBuild"], {}
        )
        self.assertIsNotNone(cmd)
        self.assertIn("--crate", cmd)
        self.assertIn("--no-build", cmd)
        self.assertIsNone(port_trial._translate_fast_cmd("pack-mod.ps1", ["-Crate", "x"], {"MMC_PORT_USE_PWSH": "1"}))
        with tempfile.TemporaryDirectory() as td:
            scenario = Path(td) / "a.txt"
            scenario.write_text("start\nstop\n", encoding="utf-8")
            env = {"MODDEDMC_PACKAGED_ASSETS_ONLY": "1", "MODDEDMC_ASSET_JARS": os.pathsep}
            scmd = port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-Port", "25565", "-RunDir", "run/x", "-NoCache", "-FailFast",
                                 "-DefaultSeed", "12345", "-DefaultSimulationDistance", "4", "-RequiredMmcCount", "2"], env
            )
            self.assertIsNotNone(scmd)
            for opt in ("--port", "--run-dir", "--default-seed", "--default-simulation-distance", "--required-mmc-count"):
                self.assertIn(opt, scmd)
            self.assertNotIn("--seed", scmd)
            self.assertEqual(scmd[-1], str(scenario))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario, "-Fresh"], env))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario, "-NoCache"], {}))
            self.assertIsNone(port_trial._translate_fast_cmd("scenario.ps1", ["-Scenario", scenario], env))
            self.assertIsNotNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario], {**env, "MMC_SCENARIO_CACHE": "off"}))
            self.assertIsNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {**env, "MMC_PORT_USE_PWSH": "1"}))
            jar = Path(td) / "local.jar"
            jar.write_bytes(b"local fixture")
            self.assertIsNotNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {"MODDEDMC_ASSET_JARS": str(jar)}))
            self.assertIsNone(port_trial._translate_fast_cmd(
                "scenario.ps1", ["-Scenario", scenario, "-NoCache"], {"MODDEDMC_ASSET_JARS": str(jar) + os.pathsep}))


if __name__ == "__main__":
    unittest.main()
