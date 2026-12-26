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
            with capacity.workers("auto", 30, "native") as all_slots:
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
