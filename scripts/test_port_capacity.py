"""Exercise automatic sizing, concurrent importers and port reuse."""

import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest.mock import patch

import port_capacity as capacity
import importer_cohort as cohort
import native_batch


class CapacityTests(unittest.TestCase):
    def test_inherited_width_shares_slots_but_manual_width_still_overrides(self):
        from argparse import Namespace
        from contextlib import nullcontext
        limits = dict(cpus=8, ram_mib=49523, disk_mib=198099)
        with (patch.dict(os.environ, MMC_PORT_JOBS="8", MMC_CLIENT_SLOTS="1"),
              patch.object(capacity, "snapshot", return_value=limits),
              patch.object(capacity, "_slots", side_effect=lambda wanted, total: nullcontext(wanted))):
            with capacity.batch_workers(Namespace(), 12, "native") as count:
                self.assertEqual(count, 4)
            with capacity.batch_workers(Namespace(), 12, "client") as count:
                self.assertEqual(count, 1)
            os.environ["MMC_PORT_JOBS"] = "2"
            with capacity.batch_workers(Namespace(), 12, "scan") as count:
                self.assertEqual(count, 2)
            with capacity.batch_workers(Namespace(jobs=6), 12, "native") as count:
                self.assertEqual(count, 6)

    def test_reclaim_parallelism_after_other_work_finishes(self):
        low = dict(cpus=8, ram_mib=512, disk_mib=100)
        high = dict(cpus=8, ram_mib=49523, disk_mib=198099)
        barrier = threading.Barrier(2, timeout=5)

        def work(index):
            if index:
                barrier.wait()
            return index

        with (tempfile.TemporaryDirectory() as directory,
              patch.object(tempfile, "gettempdir", return_value=directory),
              patch.object(capacity, "snapshot", side_effect=[low, high, high, high])):
            results, peak = capacity.run_jobs([0, 1, 2], work, 2, "native", automatic=True)
        self.assertEqual(results, [0, 1, 2])
        self.assertEqual(peak, 2)

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux owned stock audio")
    def test_headless_audio_requires_explicit_owned_pulse_without_capture(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {}, clear=True):
            root = Path(directory)
            self.assertEqual(cohort.stock_headless_audio({}), {})
            self.assertEqual(cohort.stock_headless_audio({"headless_audio": "pulse"}),
                             {"MMC_CLIENT_HEADLESS_AUDIO": "pulse"})
            with patch.dict(os.environ, {"PULSE_SERVER": "unix:/approved"}):
                self.assertEqual(cohort.stock_headless_audio({}), {})
                with self.assertRaisesRegex(ValueError, "ambient override"):
                    cohort.stock_headless_audio({"headless_audio": "pulse"})
            with self.assertRaisesRegex(ValueError, "invalid or ambient override"):
                cohort.stock_headless_audio({"headless_audio": "wave"})
            self.assertFalse(list(root.iterdir()))

    def test_draft_binds_tracked_seeds_and_adapts_without_changing_reviewed_plan(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo = root / "repo"
        (repo / "tests/scenarios").mkdir(parents=True)
        (repo / "scripts").mkdir()
        (repo / native_batch.FAST_RUNNER).write_text("# fixture")
        for name, directive in (("first", "# -Seed -42\n"), ("second", "")):
            (repo / f"tests/scenarios/{name}.txt").write_text(directive + "mods target/mods/demo.mmc\nstart\nstop\n")
        (repo / ".gitignore").write_text("/run\n")
        for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                                   "commit", "-qm", "fixtures"]):
            subprocess.run(["git", *args], cwd=repo, check=True)
        (root / "demo.mmc").write_bytes(b"package")
        out = root / "draft"
        with patch.object(native_batch, "ROOT", repo):
            cohort.prepare_native([str(out), "--server", sys.executable, "--bot", sys.executable,
                                   "--mods-directory", str(root), "--scenario", "first", "--scenario", "second",
                                   "--port-number", "31000"])
        self.assertFalse((repo / "run").exists())
        cases = json.loads((out / "native.json").read_bytes())["cases"]
        self.assertEqual([(c["seed"], c["port"]) for c in cases], [(-42, 31000), (12345, 31002)])
        plan = cohort.read_json(out / "cohort.json")
        with (patch.object(capacity, "snapshot", return_value=dict(cpus=1, ram_mib=512, disk_mib=12)),
              patch.object(cohort, "execute", return_value={"ok": True}) as run):
            self.assertEqual(cohort.dispatch(plan, "auto", repo, False), 0)
        self.assertEqual(plan["tasks"][0]["jobs"], 2)
        self.assertEqual(run.call_args.args[0]["jobs"], 1)
        self.assertEqual(run.call_args.args[1][0]["cases"], cases)
        self.assertEqual(cohort.status(plan, repo)["tasks"]["native"]["jobs"], 1)

    def test_running_status_shows_only_failures_from_the_claimed_batch(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        plan = dict(version=1, revision="a"*40, tasks=[dict(id="native", kind="native", after=[],
                    manifest={}, python=sys.executable, jobs=2)])
        node = root / "run/importer-cohorts" / cohort.digest_obj(plan) / "native"
        node.mkdir(parents=True)
        manifest = dict(version=3, revision=plan["revision"], profile="importer", python_sha256="b"*64,
                        server={}, bot={}, packages={}, mods_directory="", asset_jars=[],
                        cases=[dict(name="bad", seed=0, port=32000), dict(name="slow", seed=0, port=32002)])
        batch = root / "run/native-batches" / cohort.digest_obj(manifest)
        batch.mkdir(parents=True)
        native_batch.put(node / "native.json", manifest)
        native_batch.put(node / "state.json", dict(status="running", dispatched=1))
        native_batch.put(node / "process.json", dict(pid=123, start=2))
        native_batch.put(batch / "bad.result.json", dict(status="failed", first=dict(step="> await", error="mismatch")))
        log = node / "stdout.log"
        log.write_text("")
        self.assertNotIn("first", cohort.status(plan, root)["tasks"]["native"])
        log.write_text(f"Batch: {batch}\n")
        progress = cohort.status(plan, root)
        self.assertEqual(progress["status"], "unconfirmed")
        self.assertEqual(progress["tasks"]["native"]["unresolved"], ["bad"])
        self.assertEqual(progress["tasks"]["native"]["first"]["reason"], "mismatch")

    def test_nested_container_and_reclaimable_page_cache(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (root / "self").mkdir()
        (root / "self/cgroup").write_text("0::/group/worker\n")
        (root / "meminfo").write_text("MemAvailable: 49523000 kB\n")
        parent = root / "group"
        (parent / "worker").mkdir(parents=True)
        (parent / "cpu.max").write_text("300000 100000")
        (parent / "worker/cpu.max").write_text("max 100000")
        (parent / "memory.max").write_text(str(4 << 30))
        (parent / "memory.current").write_text(str(3 << 30))
        (parent / "memory.stat").write_text(f"inactive_file {1 << 30}\n")
        cpus, ram = capacity._linux_limits(8, root, root)
        limits = dict(cpus=cpus, ram_mib=ram >> 20, disk_mib=300)
        self.assertEqual(capacity.width("scan", limits), 3)
        self.assertEqual(capacity.width("modules", limits), 2)
        self.assertEqual(capacity.width("native", limits), 1)
        self.assertEqual(capacity.width("client", limits), 1)

    @unittest.skipUnless(sys.platform.startswith("linux"), "Linux shared slot locks")
    def test_other_checkout_can_use_spare_slots_and_interruption_releases_them(self):
        limits = dict(cpus=8, ram_mib=49523, disk_mib=198099)
        with (tempfile.TemporaryDirectory() as directory,
              patch.object(tempfile, "gettempdir", return_value=directory),
              patch.object(capacity, "snapshot", return_value=limits)):
            with self.assertRaises(InterruptedError), capacity.workers("auto", 6, "scan") as first:
                self.assertEqual(first, 6)
                with capacity.workers("auto", 8, "modules") as rest:
                    self.assertEqual(rest, 2)
                    with capacity.workers("auto", 8, "native") as foreground:
                        self.assertEqual(foreground, 1)
                    raise InterruptedError
            with capacity.workers("auto", 30, "native") as native_slots:
                self.assertEqual(native_slots, 4)
            with capacity.workers("auto", 30, "scan") as all_slots:
                self.assertEqual(all_slots, 8)

    def test_disjoint_ports_reused_by_later_cases_without_wrapping(self):
        gate = threading.Barrier(2, timeout=5)
        ports = []

        def run(item, port):
            ports.append(port)
            gate.wait()

        capacity.run_on_ports(range(6), 2, 65530, 4, run)
        self.assertEqual(sorted(ports), [65530] * 3 + [65534] * 3)
        with self.assertRaisesRegex(ValueError, "port range"):
            capacity.run_on_ports(range(6), 2, 65531, 4, run)
        self.assertEqual(len(ports), 6)

    def test_native_cpu_weight_prevents_oversubscription_on_8_cpus(self):
        limits = dict(cpus=8, ram_mib=49523, disk_mib=198099)
        self.assertEqual(capacity.width("native", limits), 4)
        self.assertEqual(capacity.width("client", limits), 2)
        self.assertEqual(capacity.width("scan", limits), 8)

    def test_prepare_native_auto_selects_ports_when_omitted(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo = root / "repo"
        (repo / "tests/scenarios").mkdir(parents=True)
        (repo / "scripts").mkdir()
        (repo / native_batch.FAST_RUNNER).write_text("# fixture")
        (repo / "tests/scenarios/one.txt").write_text("mods target/mods/demo.mmc\nstart\nstop\n")
        (repo / ".gitignore").write_text("/run\n")
        for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                                   "commit", "-qm", "fixtures"]):
            subprocess.run(["git", *args], cwd=repo, check=True)
        (root / "demo.mmc").write_bytes(b"package")
        out = root / "draft-auto"
        with patch.object(native_batch, "ROOT", repo):
            cohort.prepare_native([str(out), "--server", sys.executable, "--bot", sys.executable,
                                   "--mods-directory", str(root), "--scenario", "one"])
        cases = json.loads((out / "native.json").read_bytes())["cases"]
        self.assertEqual(len(cases), 1)
        self.assertTrue(26000 <= cases[0]["port"] < 48000)

    def test_verify_pwsh7_uses_fast_version_flag_and_caches(self):
        cohort._PWSH7_CACHE.clear()
        fake = subprocess.CompletedProcess(["pwsh", "--version"], 0, stdout="PowerShell 7.4.6\n", stderr="")
        with patch.object(cohort.subprocess, "run", return_value=fake) as run:
            self.assertEqual(cohort.verify_pwsh7(Path("/usr/bin/pwsh"), "abc"), "7.4.6")
            self.assertEqual(cohort.verify_pwsh7(Path("/usr/bin/pwsh"), "abc"), "7.4.6")
        self.assertEqual(run.call_count, 1)

    def test_stock_parser_preflight_uses_only_the_selected_harness(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        harness = root / "moddedmc-harness"
        scenes = [root / "a.txt", root / "b.txt"]
        command = [str(harness), "validate-client", *map(str, scenes)]
        with patch.object(cohort.subprocess, "run", return_value=subprocess.CompletedProcess(
                command, 0, stdout="", stderr="")) as call:
            cohort.stock_syntax(harness, scenes, root)
            call.assert_called_once_with(command, cwd=root, capture_output=True, text=True, timeout=30)
        with patch.object(cohort.subprocess, "run", return_value=subprocess.CompletedProcess(
                command, 2, stdout="", stderr="line 51: regex look-around unsupported")):
            with self.assertRaisesRegex(ValueError, "stock parser preflight failed: line 51"):
                cohort.stock_syntax(harness, scenes, root)

    def test_prepare_stock_drafts_and_validates_multi_scenario_cohort(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo = root / "repo"
        (repo / "tests/client").mkdir(parents=True)
        (repo / "scripts").mkdir()
        (repo / "companion/gradle/wrapper").mkdir(parents=True)
        (repo / "companion/build/libs").mkdir(parents=True)
        (repo / "cache/jdk-25.0.5+8/bin").mkdir(parents=True)
        (repo / "scripts/client.ps1").write_text("# client\n")
        (repo / "companion/gradle/wrapper/gradle-wrapper.properties").write_text("distributionUrl=x\n")
        (repo / "tests/client/a.txt").write_text("start\nstop\n")
        (repo / "tests/client/b.txt").write_text("start\nstop\n")
        for name in "cdefg":
            (repo / f"tests/client/{name}.txt").write_text("start\nstop\n")
        for name, text in {
            "bp-feeding": 'start\nclient join {"timeout_ms":300000}\nclient disconnect\nrestart\nclient join {"timeout_ms":120000}\nclient disconnect\nstop\n',
            "bp-inception": "start\nclient join\nclient disconnect\nrestart\nclient disconnect\nstop\n",
            "bp-toolswapper": "start\nclient join\nclient disconnect\nrestart\nclient disconnect\nstop\n",
            "mounted": 'start\nclient join\nclient assert_sound {"id":"create:desk_bell","since_tick":0}\nstop\n',
            "grade": "start\nclient join\nstop\n",
            "absolute": 'start\nclient-step 1 assert_sound {"id":"demo:bell","since_tick":0} # exact clock\nstop\n',
            "unsupported": "start\ncrash\nstop\n",
            "escaped": 'start\nclient assert_sound {"id":"demo:bell","\\u0073ince_tick":0}\nstop\n',
            "unknown-client": "start\nclient assert_sound {bad json}\nstop\n",
            "nonfinite-client": 'start\nclient assert_sound {"value":NaN}\nstop\n',
            "overflow-client": 'start\nclient assert_sound {"value":1e9999}\nstop\n',
            "duplicate-client": 'start\nclient assert_sound {"since_tick":0,"since_tick":1}\nstop\n',
            "configured-client": "client-config-file local.json options.json\nstart\nstop\n",
            "subtitles-option": 'start\nclient set_subtitles {"enabled":true}\nstop\n',
            "bound-key": 'start\nclient-step 1 bind_key {"mapping":"demo","key":"key.keyboard.f9"}\nstop\n',
            "hud-option": 'start\nclient set_hud_hidden {"hidden":true}\nstop\n',
            "log-history": "start\nclient log_tail\nstop\n",
            "chat-history": 'start\nclient assert_chat {"text":"same"}\nstop\n',
            "overlay-history": "start\nclient read_action_bar\nstop\n",
            "process-metrics": "start\nclient jvm_stats\nstop\n",
        }.items():
            (repo / f"tests/client/{name}.txt").write_text(text)
        for name, source in {
            "declared": "# packages: demo.mmc\nstart\nstop\n",
            "missing": "# packages: demo.mmc extra.mmc\nstart\nstop\n",
            "duplicate": "# packages: demo.mmc\n# packages: demo.mmc\nstart\nstop\n",
            "duplicate-name": "# packages: demo.mmc demo.mmc\nstart\nstop\n",
            "late": "start\n# packages: demo.mmc\nstop\n",
            "invalid": "# packages: ../demo.mmc\nstart\nstop\n",
            "malformed": "# packages:\nstart\nstop\n",
        }.items():
            (repo / f"tests/client/{name}.txt").write_text(source)
        (repo / "client-testkit").mkdir()
        (repo / "companion/gradle.properties").write_text("minecraft_version=26.3\n")
        (repo / "client-testkit/gradle.properties").write_text("minecraft_version=26.3\n")
        (repo / "client-testkit/settings.gradle").write_text("// tracked mirror authority\n")
        (repo / "client-testkit/build.gradle").write_text("// tracked runtime verification\n")
        (repo / ".gitignore").write_text("/run\n/cache\n/companion/build\n")
        # Fixture admission compares exact blobs even when the host enables autocrlf.
        (repo / ".gitattributes").write_bytes(b"* -text\n")
        for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                                   "commit", "-qm", "stock-fixtures"]):
            subprocess.run(["git", *args], cwd=repo, check=True)
        leaf = "java.exe" if os.name == "nt" else "java"
        java = repo / "cache/jdk-25.0.5+8/bin" / leaf
        java.write_text("#!/bin/sh\n")
        java.chmod(0o755)
        comp = repo / "companion/build/libs/moddedmc-companion-0.1.0.jar"
        comp.write_bytes(b"companion")
        gradle = root / "gradle"
        (gradle / "caches").mkdir(parents=True)
        kit_dir = root / "kit"
        kit_dir.mkdir()
        (kit_dir / "demo.mmc").write_bytes(b"mod")
        pwsh = root / ("pwsh.exe" if os.name == "nt" else "pwsh")
        pwsh.write_text("#!/bin/sh\n")
        pwsh.chmod(0o755)
        out = root / "stock-draft"
        flags = [
            "--scenario", "a", "--scenario", "b",
            "--server", sys.executable, "--bot", sys.executable,
            "--mods-directory", str(kit_dir), "--harness", sys.executable,
            "--gradle-home", str(gradle), "--java", str(java),
            "--pwsh", str(pwsh), "--companion", str(comp),
        ]
        with patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax") as syntax:
            if not sys.platform.startswith("linux"):
                with patch.object(sys, "stderr") as stderr, self.assertRaises(SystemExit):
                    cohort.prepare_stock([str(out), *flags])
                self.assertIn("Linux owned supervisor", str(stderr.write.call_args_list))
                syntax.assert_not_called()
                self.assertFalse(out.exists())
                return
            rc = cohort.prepare_stock([str(out), *flags])
            self.assertEqual(syntax.call_count, 1)
        self.assertEqual(rc, 0)
        plan = cohort.read_json(out / "cohort.json")
        self.assertEqual(len(plan["tasks"]), 1)
        self.assertEqual(plan["tasks"][0]["scenarios"], ["a", "b"])
        self.assertTrue(all("linux_natives" not in t["rig"] for t in plan["tasks"]))

        cold = root / "draft-cold"
        with patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"):
            self.assertEqual(cohort.prepare_stock([str(cold), *flags, "--batch-size", "1"]), 0)
        cold_plan = cohort.read_json(cold / "cohort.json")
        self.assertEqual(len(cold_plan["tasks"]), 2)
        self.assertEqual([t["scenario"] for t in cold_plan["tasks"]], ["a", "b"])
        self.assertEqual(cold_plan["tasks"][1]["port"] - cold_plan["tasks"][0]["port"], 2)

        def build(*_):
            comp.write_bytes(b"verified offline build")
            return native_batch.sha(comp)

        prepared = root / "draft-prepared"
        comp.unlink()
        with (patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax") as syntax,
              patch.object(cohort, "prepare_companion", side_effect=build) as prepare,
              patch.object(native_batch, "inputs", wraps=native_batch.inputs) as validate):
            self.assertEqual(cohort.prepare_stock(
                [str(prepared), *flags[:-2], "--build-companion", "--batch-size", "1"]), 0)
        prepare.assert_called_once()
        validate.assert_called_once()
        syntax.assert_called_once()
        self.assertEqual([s.stem for s in syntax.call_args.args[1]], ["a", "b"])
        new_plan = cohort.read_json(prepared / "cohort.json")
        for task in new_plan["tasks"]:
            self.assertEqual(task["rig"]["companion"]["sha256"], native_batch.sha(comp))
        with patch.object(cohort, "stock_syntax"), self.assertRaisesRegex(ValueError, "Companion pin changed"):
            cohort.prep(cold_plan["tasks"][0], repo, cold_plan["revision"])
        comp.write_bytes(b"companion")
        with (patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"),
              patch.object(cohort, "prepare_companion", return_value="0" * 64) as changed_build):
            with self.assertRaises(SystemExit):
                cohort.prepare_stock([str(root / "changed"), *flags, "--run"])
            changed_build.assert_called_once()
        self.assertFalse((root / "changed").exists())

        mixed = root / "draft-mixed"
        more = [arg for name in "cdefg" for arg in ("--scenario", name)]
        with (patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"),
              patch.object(cohort, "pick_free_port_base", return_value=40000) as choose):
            self.assertEqual(cohort.prepare_stock([str(mixed), *flags, *more]), 0)
        choose.assert_called_once_with(7)
        mixed_plan = cohort.read_json(mixed / "cohort.json")
        self.assertEqual([row["port"] for row in mixed_plan["tasks"]], [40000, 40012])
        self.assertEqual(mixed_plan["tasks"][0]["scenarios"], list("abcdef"))
        self.assertEqual(mixed_plan["tasks"][1]["scenario"], "g")
        _, ports = cohort.precheck(mixed_plan, 1)
        self.assertEqual(ports, set(range(40000, 40014)))

        # Real authored BP cold/restart and Create mounted absolute event/grade
        # forms must not be mistaken for a batch of one-boot reused clients.
        planned = root / "draft-warm-policy"
        names = ["a", "bp-feeding", "bp-inception", "bp-toolswapper", "mounted", "grade", "absolute", "b", "unsupported"]
        scenarios = [arg for name in names for arg in ("--scenario", name)]
        with (patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"),
              patch.object(cohort, "pick_free_port_base", return_value=41000) as choose):
            self.assertEqual(cohort.prepare_stock([str(planned), *scenarios, *flags[4:]]), 0)
        choose.assert_called_once_with(len(names))
        reviewed = cohort.read_json(planned / "cohort.json")
        groups = [[row["scenario"]] if "scenario" in row else row["scenarios"] for row in reviewed["tasks"]]
        self.assertEqual(groups, [["a"], ["bp-feeding"], ["bp-inception"], ["bp-toolswapper"],
                                  ["mounted", "grade"], ["absolute", "b"], ["unsupported"]])
        self.assertEqual([row["port"] for row in reviewed["tasks"]], [41000, 41002, 41004, 41006, 41008, 41012, 41016])
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/escaped.txt"), "fresh")
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/unknown-client.txt"), "single")
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/nonfinite-client.txt"), "single")
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/overflow-client.txt"), "single")
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/duplicate-client.txt"), "single")
        self.assertEqual(cohort.stock_warm_admission(repo / "tests/client/configured-client.txt"), "single")
        for name in ("subtitles-option", "bound-key", "hud-option"):
            self.assertEqual(cohort.stock_warm_admission(repo / f"tests/client/{name}.txt"), "single")
        for name in ("log-history", "chat-history", "overlay-history", "process-metrics"):
            self.assertEqual(cohort.stock_warm_admission(repo / f"tests/client/{name}.txt"), "fresh")
        stateful = ["a", "subtitles-option", "log-history", "b", "bound-key", "hud-option",
                    "chat-history", "c", "overlay-history", "d", "process-metrics", "e"]
        self.assertEqual(cohort.stock_warm_chunks(stateful, repo, reviewed["revision"], 6),
                         [["a"], ["subtitles-option"], ["log-history", "b"], ["bound-key"], ["hud-option"],
                          ["chat-history", "c"], ["overlay-history", "d"], ["process-metrics", "e"]])
        # A manually authored mixed plan must be rejected by the same execution
        # admission, not merely separated by the prepare convenience path.
        warm = reviewed["tasks"][4]
        with patch.object(cohort, "stock_syntax"):
            for rejected in (["a", "bp-feeding"], ["a", "mounted"], ["a", "absolute"], ["a", "unsupported"],
                             ["a", "log-history"], ["a", "chat-history"], ["a", "overlay-history"],
                             ["a", "process-metrics"], ["subtitles-option", "a"], ["a", "bound-key"],
                             ["a", "hud-option"]):
                with self.subTest(rejected=rejected), self.assertRaisesRegex(ValueError, "stock warm task"):
                    cohort.prep(dict(warm, scenarios=rejected), repo, reviewed["revision"])
            cohort.prep(warm, repo, reviewed["revision"])
            cohort.prep(dict(warm, scenarios=["log-history", "a"]), repo, reviewed["revision"])
        duplicate = root / "draft-warm-duplicate"
        with patch.object(native_batch, "ROOT", repo), self.assertRaises(SystemExit) as error:
            cohort.prepare_stock([str(duplicate), "--scenario", "bp-feeding", "--scenario", "bp-feeding", *flags[4:]])
        self.assertEqual(error.exception.code, 1)
        self.assertFalse(duplicate.exists())

        declared = root / "draft-declared"
        with patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"):
            self.assertEqual(cohort.prepare_stock([str(declared), "--scenario", "declared", *flags[4:]]), 0)
            row = cohort.read_json(declared / "cohort.json")["tasks"][0]
            revision = cohort.read_json(declared / "cohort.json")["revision"]
            # The same pre-admission function is called for execution as well.
            cohort.prep(row, repo, revision)
            for name in ("missing", "duplicate", "duplicate-name", "late", "invalid", "malformed"):
                rejected = root / f"kit-{name}"
                with self.assertRaises(SystemExit) as error:
                    cohort.prepare_stock([str(rejected), "--scenario", name, *flags[4:]])
                self.assertEqual(error.exception.code, 1)
                self.assertFalse(rejected.exists())
            # Exact package pinning also denies an otherwise valid excess kit.
            (kit_dir / "extra.mmc").write_bytes(b"extra")
            excess = root / "kit-excess"
            with self.assertRaises(SystemExit) as error:
                cohort.prepare_stock([str(excess), "--scenario", "declared", *flags[4:]])
            self.assertEqual(error.exception.code, 1)
            self.assertFalse(excess.exists())
            changed = dict(row, kit=dict(row["kit"], packages={
                **row["kit"]["packages"], "extra.mmc": native_batch.sha(kit_dir / "extra.mmc")
            }))
            with self.assertRaisesRegex(ValueError, "stock fixture kit mismatch"):
                cohort.prep(changed, repo, revision)
            (kit_dir / "extra.mmc").unlink()

        mirror = root / "mirror"
        mirror.mkdir()
        wrong = root / "mirror.zip"
        wrong.write_bytes(b"not a mirror directory")
        rejected_parser = root / "rejected-parser"
        with patch.object(native_batch, "ROOT", repo), patch.object(
                cohort, "stock_syntax", side_effect=ValueError("stock parser preflight failed: invalid step 'freeze'")):
            with self.assertRaises(SystemExit) as error:
                cohort.prepare_stock([str(rejected_parser), *flags])
            self.assertEqual(error.exception.code, 1)
            self.assertFalse(rejected_parser.exists())

        selected = root / "draft-mirror"
        with patch.object(native_batch, "ROOT", repo), patch.object(cohort, "stock_syntax"):
            self.assertEqual(cohort.prepare_stock(
                [str(selected), *flags, "--linux-natives", str(mirror)]), 0)
            pinned = cohort.read_json(selected / "cohort.json")
            self.assertEqual(len(pinned["tasks"]), 1)
            for task in pinned["tasks"]:
                self.assertEqual(task["rig"]["linux_natives"], dict(
                    path=str(mirror), sha256=cohort.LINUX_NATIVE_MIRROR_SHA256))
                self.assertEqual(task["scenarios"], ["a", "b"])
            for i, invalid in enumerate((root / "missing", wrong)):
                rejected = root / f"rejected-{i}"
                with self.assertRaises(SystemExit) as error:
                    cohort.prepare_stock([str(rejected), *flags, "--linux-natives", str(invalid)])
                self.assertEqual(error.exception.code, 1)
                self.assertFalse(rejected.exists())

    def test_adaptive_profile_scales_for_small_medium_and_large_hosts(self):
        small = dict(cpus=2, ram_mib=3072, disk_mib=1024)
        self.assertEqual(capacity.server_thread_budget(small), 1)
        self.assertEqual(capacity.cargo_jobs(small), 2)
        self.assertEqual(capacity.stock_batch_size(small), 4)
        with patch.object(capacity, "snapshot", return_value=small):
            prof = capacity.profile()
        self.assertTrue(prof["low_disk"])
        self.assertEqual(prof["auto"]["client"], 1)

        tight_ram = dict(cpus=16, ram_mib=4096, disk_mib=50000)
        self.assertEqual(capacity.cargo_jobs(tight_ram), 4)
        self.assertEqual(capacity.server_thread_budget(tight_ram), 2)
        self.assertEqual(capacity.stock_batch_size(tight_ram), 6)

    def test_prepare_stock_rejects_bad_fixture_before_hashing_or_companion_build(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        repo = root / "repo"
        (repo / "tests/client").mkdir(parents=True)
        (repo / "scripts").mkdir()
        (repo / "companion/gradle/wrapper").mkdir(parents=True)
        (repo / "companion/build/libs").mkdir(parents=True)
        (repo / "cache/jdk-25.0.5+8/bin").mkdir(parents=True)
        (repo / "scripts/client.ps1").write_text("# client\n")
        (repo / "companion/gradle/wrapper/gradle-wrapper.properties").write_text("distributionUrl=x\n")
        (repo / "tests/client/bad-tp.txt").write_text(
            "start\nclient join\ncmd tp TestClient 4.5 152 8 0 35\n"
            'client wait_position {"pos":[4.5,152,8],"tolerance":0.2}\nstop\n')
        (repo / "tests/client/bad-cam.txt").write_text(
            'start\nclient join\nclient camera {"pos":[4.5,152,8.5],"yaw":0,"pitch":0,"tolerance":0.2}\nstop\n')
        (repo / ".gitignore").write_text("/run\n/cache\n/companion/build\n")
        (repo / ".gitattributes").write_bytes(b"* -text\n")
        for args in (["init", "-q"], ["add", "."], ["-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                                                   "commit", "-qm", "stock-preflight"]):
            subprocess.run(["git", *args], cwd=repo, check=True)
        leaf = "java.exe" if os.name == "nt" else "java"
        java = repo / "cache/jdk-25.0.5+8/bin" / leaf
        java.write_text("#!/bin/sh\n")
        java.chmod(0o755)
        gradle = root / "gradle"
        (gradle / "caches").mkdir(parents=True)
        kit_dir = root / "kit"
        kit_dir.mkdir()
        (kit_dir / "demo.mmc").write_bytes(b"mod")
        pwsh = root / ("pwsh.exe" if os.name == "nt" else "pwsh")
        pwsh.write_text("#!/bin/sh\n")
        pwsh.chmod(0o755)
        for scenario, expected in (("bad-tp", "use Z=8.0"), ("bad-cam", "camera tolerance")):
            out = root / f"draft-{scenario}"
            flags = [
                "--scenario", scenario,
                "--server", sys.executable, "--bot", sys.executable,
                "--mods-directory", str(kit_dir), "--harness", sys.executable,
                "--gradle-home", str(gradle), "--java", str(java),
                "--pwsh", str(pwsh), "--build-companion",
            ]
            with (patch.object(native_batch, "ROOT", repo),
                  patch.object(native_batch, "sha", side_effect=AssertionError("should not hash binaries/kits")) as sha,
                  patch.object(cohort, "prepare_companion", side_effect=AssertionError("should not build companion")) as comp,
                  patch.object(cohort, "stock_syntax", side_effect=AssertionError("should not invoke harness")) as syntax,
                  patch.object(sys, "stderr") as stderr):
                with self.assertRaises(SystemExit) as error:
                    cohort.prepare_stock([str(out), *flags])
            self.assertEqual(error.exception.code, 1)
            self.assertIn(expected, "".join(call.args[0] for call in stderr.write.call_args_list))
            sha.assert_not_called()
            comp.assert_not_called()
            syntax.assert_not_called()
            self.assertFalse(out.exists())

    def test_run_port_tests_discovers_largest_modules_first(self):
        import run_port_tests
        with tempfile.TemporaryDirectory() as tmp:
            d = Path(tmp)
            (d / "test_port_a_small.py").write_text("x = 1\n", encoding="utf-8")
            (d / "test_port_z_large.py").write_text("x = 1\n" * 500, encoding="utf-8")
            (d / "test_port_m_mid.py").write_text("x = 1\n" * 50, encoding="utf-8")
            self.assertEqual(
                run_port_tests.discover_modules(d),
                ["test_port_z_large", "test_port_m_mid", "test_port_a_small"],
            )

