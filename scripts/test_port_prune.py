import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import fast_scenario
import importer_cohort
import port_prune


class PortPruneTests(unittest.TestCase):
    def test_prune_stock_trial_removes_bulky_payloads_and_keeps_receipts(self):
        with tempfile.TemporaryDirectory() as tmp:
            trial = Path(tmp) / "trial"
            run = trial / "case-a" / "abc" / "run-1"
            (run / "server" / "world").mkdir(parents=True)
            (run / "server" / "mods").mkdir(parents=True)
            (run / "client" / "game").mkdir(parents=True)
            (run / "client" / "x11").mkdir(parents=True)
            (run / "server" / "world" / "r.0.0.pump").write_bytes(b"W" * 4096)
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

            reclaimed = importer_cohort.prune_stock_trial(trial, keep=False)
            self.assertGreaterEqual(reclaimed, 4096 * 3 + 2048 + 512)
            for gone in (run / "server" / "world", run / "server" / "mods",
                         run / "client" / "game", run / "client" / "x11",
                         run / "client" / "companion-copy.jar"):
                self.assertFalse(gone.exists(), f"{gone} should be pruned")
            for kept in receipts:
                self.assertTrue(kept.is_file(), f"{kept} must be preserved")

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
