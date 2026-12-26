import hashlib
import os
import re
import shutil
import subprocess
from pathlib import Path
import sys
import tempfile
import threading
import time
import unittest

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
                "    if c == 'ping': print('PONG_OK', flush=True)\n    elif c == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(mock_srv, 0o755)
            scen = td_path / "sample.txt"
            scen.write_text("start\nawait-cmd 3 PONG_OK && ping\nreject BAD\nstop\n", encoding="utf-8")
            res = fast_scenario.run_scenario(scen, server_exe=mock_srv, bot_exe=mock_srv, quiet=True)
            self.assertTrue(res.passed, f"Unexpected failures: {res.failures}")


    def _run_delayed_final_line(self, root, actor, forbidden, *, trailing=True, drain=True):
        from unittest import mock

        marker = "TEST_LATE_TAIL_FORBIDDEN" if forbidden else "TEST_LATE_TAIL_CLEAN"
        stub = root / "late_stub.py"
        target_bot = actor == "bot"
        stub.write_text(
            f"#!{sys.executable}\n"
            "import sys\n"
            "is_bot = len(sys.argv) > 1\n"
            "print('LATE_BOT_READY' if is_bot else 'Started server; took 5ms', flush=True)\n"
            "for line in sys.stdin:\n"
            "    if line.strip() == ('quit' if is_bot else 'stop'):\n"
            f"        if is_bot == {target_bot!r}: print({marker!r}, flush=True)\n"
            "        break\n",
            encoding="utf-8",
        )
        stub.chmod(0o755)
        scenario = root / "late_tail.txt"
        steps = ["start"]
        if actor == "server" and trailing and drain:
            # The final scan must include a late reader from a previous boot too.
            steps += ["stop", "start"]
        steps += ["botstart probe", "await 3 LATE_BOT_READY"]
        reject = "reject-log TEST_LATE_TAIL_FORBIDDEN"
        if not trailing:
            steps.append(reject)
        steps += ["bot quit", "stop"]
        if trailing:
            steps.append(reject)
        scenario.write_text("\n".join(steps) + "\n", encoding="utf-8")

        # Hold the child process's actual pipe output until the collector joins its
        # readers. Both children exit successfully; the delay models the scheduling
        # race without relying on machine load or a timed guess.
        release = threading.Event()
        entered = threading.Event()
        finished = threading.Event()
        original_append = fast_scenario.LineStream.append
        original_join = threading.Thread.join

        def delayed_append(stream, value):
            if value == marker:
                entered.set()
                if not release.wait(10):
                    raise AssertionError("synthetic delayed reader was not released")
                try:
                    original_append(stream, value)
                finally:
                    finished.set()
                return
            original_append(stream, value)

        def release_on_join(thread, *args, **kwargs):
            release.set()
            return original_join(thread, *args, **kwargs)

        try:
            with mock.patch.object(fast_scenario.LineStream, "append", delayed_append):
                if drain:
                    with mock.patch.object(threading.Thread, "join", release_on_join):
                        result = fast_scenario.run_scenario(
                            scenario, server_exe=stub, bot_exe=stub,
                            run_dir_override=root / "run", keep_run_dir=True,
                            no_cache=True, quiet=True,
                        )
                else:
                    with mock.patch.object(fast_scenario, "_FINAL_REJECT_DRAIN_SECONDS", 0.01):
                        result = fast_scenario.run_scenario(
                            scenario, server_exe=stub, bot_exe=stub,
                            run_dir_override=root / "run", keep_run_dir=True,
                            no_cache=True, quiet=True,
                        )
            self.assertTrue(entered.is_set(), f"{actor} child did not actually emit its delayed line")
            if drain:
                log = Path(result.log_path).read_text(encoding="utf-8")
                count = 2 if actor == "server" and trailing else 1
                self.assertEqual(log.splitlines().count(marker), count)
            return result
        finally:
            release.set()
            if entered.is_set():
                self.assertTrue(finished.wait(2.0), "synthetic reader did not finish")

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_trailing_reject_log_drains_server_and_bot(self):
        for actor in ("server", "bot"):
            for forbidden in (False, True):
                with self.subTest(actor=actor, forbidden=forbidden), tempfile.TemporaryDirectory() as td:
                    result = self._run_delayed_final_line(Path(td), actor, forbidden)
                    if forbidden:
                        self.assertFalse(result.passed, f"{actor} late forbidden tail was accepted")
                        self.assertTrue(any("reject-log matched forbidden line: TEST_LATE_TAIL_FORBIDDEN"
                                            in failure for failure in result.failures), result.failures)
                    else:
                        self.assertTrue(result.passed, result.failures)

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_nonterminal_reject_log_remains_point_in_time(self):
        with tempfile.TemporaryDirectory() as td:
            result = self._run_delayed_final_line(Path(td), "server", True, trailing=False)
            self.assertTrue(result.passed, result.failures)

    @unittest.skipUnless(os.name == "posix", "POSIX executable stub")
    def test_final_reject_log_fails_closed_if_reader_remains_alive(self):
        with tempfile.TemporaryDirectory() as td:
            result = self._run_delayed_final_line(Path(td), "server", False, drain=False)
            self.assertFalse(result.passed)
            self.assertIn("final reject-log output drain timed out", result.failures)

    def test_final_reject_cache_only_invalidates_affected_scenarios(self):
        from unittest import mock
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            binary = root / "stock"
            binary.write_bytes(b"fixture binary")
            kwargs = dict(
                server_exe=binary, bot_exe=binary, scenario_path=root / "s.txt",
                run_dir=root / "run", seed=None, view_distance=4,
                simulation_distance=None, max_players=None, compression=False,
                required_mmc_count=None,
            )
            for lines, affected in (
                (["start", "stop"], False),
                (["start", "reject-log BAD", "stop"], False),
                (["start", "stop", "reject-log BAD"], True),
                (["start", "stop", "reject-log BAD", "reject-log FAIL"], True),
            ):
                with self.subTest(lines=lines):
                    new = fast_scenario._compute_scenario_cache_key(expanded_lines=lines, **kwargs)
                    # An empty discriminator reproduces the old cache hash exactly.
                    with mock.patch.object(fast_scenario, "_FINAL_REJECT_DRAIN_CACHE", b""):
                        old = fast_scenario._compute_scenario_cache_key(expanded_lines=lines, **kwargs)
                    self.assertEqual(new != old, affected)


    def test_mod_directory_copies_direct_archives_and_rejects_empty_or_owned_source(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            run = root / "run"
            source = root / "archives"
            source.mkdir()
            (source / "sample.mmc").write_bytes(b"source archive")
            (source / "ignored.jar").write_bytes(b"not a bulk archive")
            self.assertEqual(fast_scenario._stage_mod_directory(run, source), {"sample.mmc"})
            staged = run / "mods" / "sample.mmc"
            self.assertEqual(staged.read_bytes(), b"source archive")
            self.assertFalse((run / "mods" / "ignored.jar").exists())
            # A bulk copy works independently of subsequent run changes.
            staged.write_bytes(b"run-only mutation")
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source archive")
            # A repeated explicit path that already is the destination must
            # not unlink the only source; bulk cleanup-owned directories fail.
            fast_scenario._stage_mods(run, [staged])
            self.assertEqual(staged.read_bytes(), b"run-only mutation")
            with self.assertRaisesRegex(ValueError, "outside the cleanup-owned run"):
                fast_scenario._stage_mod_directory(run, staged.parent)
            self.assertEqual(staged.read_bytes(), b"run-only mutation")
            empty = root / "empty"
            empty.mkdir()
            (empty / "ignored.jar").write_bytes(b"not a bulk archive")
            if os.name == "posix":
                (empty / ".disabled.mmc").write_bytes(b"hidden, not ordinary bulk input")
            with self.assertRaisesRegex(ValueError, r"No \.mmc archives"):
                fast_scenario._stage_mod_directory(root / "empty-run", empty)
            self.assertFalse((root / "empty-run" / "mods").exists())
            # Ordinary PS preserves existing destination-only packages and
            # accesses direct children, even with a private run nested inside
            # the supplied source directory.
            nested = source / "nested-run"
            (nested / "mods").mkdir(parents=True)
            (nested / "mods/retained.mmc").write_bytes(b"existing destination package")
            fast_scenario._stage_mod_directory(nested, source)
            self.assertEqual((nested / "mods/retained.mmc").read_bytes(), b"existing destination package")
            self.assertEqual((nested / "mods/sample.mmc").read_bytes(), b"source archive")
            shutil.rmtree(nested)
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source archive")

    def test_bulk_visibility_matches_posix_names_and_windows_attributes(self):
        self.assertTrue(fast_scenario._hidden_bulk_entry(".disabled.mmc"))
        self.assertFalse(fast_scenario._hidden_bulk_entry("visible.mmc"))
        self.assertTrue(fast_scenario._hidden_bulk_entry("hidden-on-windows.mmc", 0x2))
        self.assertTrue(fast_scenario._hidden_bulk_entry("system-on-windows.mmc", 0x4))
        self.assertFalse(fast_scenario._hidden_bulk_entry(".dot-but-visible-on-windows.mmc", 0))

    @unittest.skipUnless(os.name == "posix", "symlink creation requires a supported POSIX test")
    def test_mod_directory_source_and_destination_aliases_are_refused(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "source"
            source.mkdir()
            (source / "sample.mmc").write_bytes(b"source only")
            own = root / "own-run" / "mods"
            own.mkdir(parents=True)
            (own / "saved.mmc").write_bytes(b"run only")
            alias = root / "alias"
            alias.symlink_to(own, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "outside the cleanup-owned run"):
                fast_scenario._stage_mod_directory(own.parent, alias)
            self.assertEqual((own / "saved.mmc").read_bytes(), b"run only")
            mixed = root / "mixed-source"
            mixed.mkdir()
            (mixed / "nested.mmc").symlink_to(own / "saved.mmc")
            with self.assertRaisesRegex(ValueError, "module source must be outside"):
                fast_scenario._stage_mod_directory(own.parent, mixed)
            self.assertEqual((own / "saved.mmc").read_bytes(), b"run only")

            target = root / "alias-run"
            target.mkdir()
            (target / "mods").symlink_to(source, target_is_directory=True)
            with self.assertRaisesRegex(ValueError, "staged mods directory aliases"):
                fast_scenario._stage_mod_directory(target, source)
            self.assertEqual((source / "sample.mmc").read_bytes(), b"source only")

    def test_mod_directory_names_follow_platform_case_comparison(self):
        if os.path.normcase("sample.mmc") == os.path.normcase("SAMPLE.mmc"):
            self.assertEqual(fast_scenario._mod_archive_key("sample.mmc"),
                             fast_scenario._mod_archive_key("SAMPLE.mmc"))
            return
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "source"
            source.mkdir()
            for name, mark in (("sample.mmc", b"lower"), ("SAMPLE.mmc", b"upper")):
                (source / name).write_bytes(mark)
            if len(list(source.iterdir())) != 2:
                self.skipTest("filesystem does not distinguish the two names")
            keys = fast_scenario._stage_mod_directory(root / "run", source)
            self.assertEqual(keys, {"sample.mmc", "SAMPLE.mmc"})
            self.assertEqual((root / "run/mods/sample.mmc").read_bytes(), b"lower")
            self.assertEqual((root / "run/mods/SAMPLE.mmc").read_bytes(), b"upper")

    @unittest.skipUnless(os.name == "posix" and shutil.which("pwsh"), "ordinary PowerShell mock needs POSIX and pwsh")
    def test_ordinary_and_fast_mod_directory_staging_match_with_or_without_directives(self):
        repo = fast_scenario.ROOT
        (repo / "run").mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="fast-staging-parity-", dir=repo / "run") as td:
            root = Path(td)
            explicit = root / "explicit"
            defaults = root / "defaults"
            explicit.mkdir()
            defaults.mkdir()
            (explicit / "sample.mmc").write_bytes(b"explicit replacement")
            (explicit / "unmentioned.mmc").write_bytes(b"also stages without directive")
            (explicit / "ignored.jar").write_bytes(b"not a bulk mmc")
            (explicit / ".disabled.mmc").write_bytes(b"hidden from ordinary bulk staging")
            (explicit / "upper.MMC").write_bytes(b"mixed-case extension witness")
            (defaults / "sample.mmc").write_bytes(b"old fixture package")
            (defaults / "extra.mmc").write_bytes(b"explicit fixture addition")
            (defaults / "legacy.jar").write_bytes(b"explicit non-mmc fixture")
            stub = root / "mock_server.py"
            stub.write_text(
                "#!/usr/bin/env python3\n"
                "from pathlib import Path\n"
                "import sys\n"
                "files = sorted(p.name for p in Path('mods').iterdir() if p.is_file())\n"
                "mmc = [f for f in files if f.lower().endswith('.mmc')]\n"
                "for name in mmc:\n"
                "    print(f'moddedmc: loaded {Path(name).stem} 1.0 from mods/{name}', flush=True)\n"
                "print(f'moddedmc: loaded {len(mmc)} mods in 1ms', flush=True)\n"
                "print('STAGED:' + ','.join(files), flush=True)\n"
                "print('Started server; took 0ms', flush=True)\n"
                "for line in sys.stdin:\n"
                "    if line.strip() == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(stub, 0o755)
            inputs = {"sample.mmc": b"explicit replacement", "unmentioned.mmc": b"also stages without directive"}
            # Ask the actual reference provider which extension casing it
            # treats as *.mmc here; assert normal lower-case and visibility
            # independently, then compare the complete staged set.
            enumerated = subprocess.run(
                ["pwsh", "-NoProfile", "-Command",
                 "Get-ChildItem -LiteralPath $env:MMC_TEST_ARCHIVES -File -Filter '*.mmc' | ForEach-Object { $_.Name }"],
                env=dict(os.environ, MMC_TEST_ARCHIVES=str(explicit)), cwd=repo,
                capture_output=True, text=True, timeout=20,
            )
            self.assertEqual(enumerated.returncode, 0, enumerated.stdout + enumerated.stderr)
            selection = {line.strip() for line in enumerated.stdout.splitlines() if line.strip()}
            self.assertEqual(selection - {"upper.MMC"}, set(inputs))
            if "upper.MMC" in selection:
                inputs["upper.MMC"] = b"mixed-case extension witness"

            def relative(path):
                return path.relative_to(repo).as_posix()

            for mode in ("no-directives", "same-name"):
                with self.subTest(mode=mode):
                    expected = dict(inputs)
                    header = ""
                    if mode == "same-name":
                        expected.update({"extra.mmc": b"explicit fixture addition", "legacy.jar": b"explicit non-mmc fixture"})
                        # Existing and even absent same-name fixture paths
                        # cannot replace a ModDirectory package.
                        named = [relative(defaults / name) for name in ("sample.mmc", "extra.mmc", "legacy.jar")]
                        named.append(relative(root / "missing" / "sample.mmc"))
                        header = "mods " + " ".join(named) + "\n"
                    scenario = root / (mode + ".txt")
                    marker = re.escape("STAGED:" + ",".join(sorted(expected)))
                    scenario.write_text(header + f"start\nawait 5 ^{marker}$\nstop\n", encoding="utf-8")
                    fast_run = root / (mode + "-fast")
                    result = fast_scenario.run_scenario(
                        scenario, server_exe=stub, bot_exe=stub, mods_dir=explicit,
                        mods=[defaults / "sample.mmc"] if mode == "same-name" else None,
                        run_dir_override=fast_run, keep_run_dir=True, quiet=True,
                    )
                    self.assertTrue(result.passed, result.failures)
                    ordinary = root / (mode + "-ordinary")
                    env = dict(os.environ, MODDEDMC_ASSET_JARS=os.pathsep, MMC_SCENARIO_CACHE="off")
                    ps = subprocess.run(
                        ["pwsh", "-NoProfile", "-File", str(repo / "scripts/scenario.ps1"),
                         "-Scenario", str(scenario), "-RunDir", relative(ordinary), "-Exe", str(stub),
                         "-BotExe", str(stub), "-ModsDirectory", str(explicit), "-RequiredMmcCount",
                         str(sum(name.lower().endswith(".mmc") for name in expected)),
                         "-Port", "31981", "-Keep", "-NoCache", "-FailFast"],
                        cwd=repo, env=env, capture_output=True, text=True, timeout=45,
                    )
                    self.assertEqual(ps.returncode, 0, ps.stdout + ps.stderr)
                    for run_dir in (fast_run, ordinary):
                        actual = {path.name: path.read_bytes() for path in (run_dir / "mods").iterdir() if path.is_file()}
                        self.assertEqual(actual, expected)
                        log = (run_dir / "scenario.log").read_text(encoding="utf-8-sig")
                        for name, data in expected.items():
                            digest = hashlib.sha256(data).hexdigest().upper()
                            self.assertIn(f"[mods] SHA256 {digest} {name}", log)
            self.assertEqual((explicit / "sample.mmc").read_bytes(), b"explicit replacement")
            self.assertEqual((defaults / "sample.mmc").read_bytes(), b"old fixture package")
            self.assertEqual((explicit / ".disabled.mmc").read_bytes(), b"hidden from ordinary bulk staging")
            self.assertEqual((explicit / "upper.MMC").read_bytes(), b"mixed-case extension witness")

            hidden = root / "hidden-only"
            hidden.mkdir()
            (hidden / ".disabled.mmc").write_bytes(b"only hidden")
            scenario = root / "hidden-only.txt"
            scenario.write_text("start\nstop\n", encoding="utf-8")
            fast_run = root / "hidden-fast"
            failed = fast_scenario.run_scenario(
                scenario, server_exe=stub, bot_exe=stub, mods_dir=hidden,
                run_dir_override=fast_run, keep_run_dir=True, quiet=True,
            )
            self.assertFalse(failed.passed)
            self.assertTrue(any("No .mmc archives" in failure for failure in failed.failures), failed.failures)
            self.assertNotIn("Started server", (fast_run / "scenario.log").read_text(encoding="utf-8"))
            ordinary = root / "hidden-ordinary"
            ps = subprocess.run(
                ["pwsh", "-NoProfile", "-File", str(repo / "scripts/scenario.ps1"),
                 "-Scenario", str(scenario), "-RunDir", relative(ordinary), "-Exe", str(stub),
                 "-BotExe", str(stub), "-ModsDirectory", str(hidden),
                 "-Port", "31981", "-Keep", "-NoCache", "-FailFast"],
                cwd=repo, env=env, capture_output=True, text=True, timeout=45,
            )
            self.assertNotEqual(ps.returncode, 0, ps.stdout + ps.stderr)
            self.assertIn("No .mmc archives", ps.stdout + ps.stderr)
            self.assertNotIn("Started server", ps.stdout + ps.stderr)
            self.assertEqual((hidden / ".disabled.mmc").read_bytes(), b"only hidden")

    def test_explicit_only_mod_args_and_directives_keep_their_existing_mode(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            source = root / "sample.mmc"
            legacy = root / "legacy.jar"
            source.write_bytes(b"direct module")
            legacy.write_bytes(b"direct legacy")
            stub = root / "mock_server.py"
            stub.write_text(
                "#!/usr/bin/env python3\nfrom pathlib import Path\nimport sys\n"
                "print('STAGED:' + ','.join(sorted(p.name for p in Path('mods').iterdir())), flush=True)\n"
                "print('Started server; took 0ms', flush=True)\n"
                "for line in sys.stdin:\n    if line.strip() == 'stop': break\n",
                encoding="utf-8",
            )
            os.chmod(stub, 0o755)
            recipe = root / "explicit.txt"
            recipe.write_text(f"mods {legacy}\nstart\nawait 5 ^STAGED:legacy\\.jar,sample\\.mmc$\nstop\n", encoding="utf-8")
            run = root / "run"
            result = fast_scenario.run_scenario(
                recipe, server_exe=stub, bot_exe=stub, mods=[source], run_dir_override=run,
                keep_run_dir=True, quiet=True)
            self.assertTrue(result.passed, result.failures)
            self.assertEqual((run / "mods" / source.name).read_bytes(), b"direct module")
            self.assertEqual((run / "mods" / legacy.name).read_bytes(), b"direct legacy")

    def test_port_trial_fast_translation(self):
        cmd = port_trial._translate_fast_cmd(
            "pack-mod.ps1", ["-Crate", "refinedstorage", "-OutDir", "/tmp/out", "-NoBuild"], {}
        )
        self.assertIsNotNone(cmd)
        self.assertIn("--crate", cmd)
        self.assertIn("--no-build", cmd)
        self.assertIsNone(port_trial._translate_fast_cmd("pack-mod.ps1", ["-Crate", "x"], {"MMC_PORT_USE_PWSH": "1"}))
        scmd = port_trial._translate_fast_cmd(
            "scenario.ps1", ["-Scenario", "a.txt", "-Port", "25565", "-RunDir", "run/x", "-ModsDirectory", "/tmp/probe-mods", "-NoCache", "-FailFast"], {}
        )
        self.assertIsNotNone(scmd)
        self.assertIn("--port", scmd)
        self.assertIn("--run-dir", scmd)
        self.assertEqual(scmd[scmd.index("--mods-dir") + 1], "/tmp/probe-mods")
        self.assertEqual(scmd[-1], "a.txt")


if __name__ == "__main__":
    unittest.main()


class TestFastScenarioCacheAndShutdown(unittest.TestCase):
    def test_content_addressed_cache_hit_skips_second_server_launch(self):
        from unittest import mock
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            counter = root / "runs.txt"
            cache_dir = root / "cache"
            stub = root / "mock_server.py"
            stub.write_text(
                f"#!{sys.executable}\n"
                f"import sys\n"
                f"with open({str(counter)!r}, 'a') as f: f.write('1\\n')\n"
                f"print('Started server; took 0.01s', flush=True)\n"
                f"for line in sys.stdin:\n"
                f"    if line.strip() == 'stop':\n"
                f"        print('All plugins unloaded successfully', flush=True)\n"
                f"        break\n",
                encoding="utf-8",
            )
            stub.chmod(0o755)
            sc = root / "s.txt"
            sc.write_text("start\nexpect Started server\nstop\n", encoding="utf-8")
            with mock.patch.dict(os.environ, {"MMC_FAST_SCENARIO_CACHE_DIR": str(cache_dir)}, clear=False):
                os.environ.pop("MMC_SCENARIO_CACHE", None)
                r1 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True)
                self.assertTrue(r1.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 1)

                r2 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True)
                self.assertTrue(r2.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 1)

                r3 = fast_scenario.run_scenario(sc, server_exe=stub, bot_exe=stub, quiet=True, no_cache=True)
                self.assertTrue(r3.passed)
                self.assertEqual(len(counter.read_text().splitlines()), 2)
