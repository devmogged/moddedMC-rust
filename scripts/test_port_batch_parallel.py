"""Tests for parallel --jobs execution in port_checks and port_clients."""

import argparse
import os
import json
import sys
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import port_checks
import port_clients


class ParallelVerifyTests(unittest.TestCase):
    def test_port_checks_verify_runs_concurrently_on_disjoint_ports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mods = root / "mods"
            mods.mkdir()
            fake_report = {
                "releases": [],
                "client": [],
                "cases": [
                    {"scenario": "case-a", "status": "pending", "packages": ["demo"]},
                    {"scenario": "case-b", "status": "pending", "packages": ["demo"]},
                    {"scenario": "case-c", "status": "pending", "packages": ["demo"]},
                    {"scenario": "case-blocked", "status": "blocked", "reason": "missing", "packages": []},
                ],
            }
            barrier = threading.Barrier(3, timeout=5.0)
            seen_ports = []
            lock = threading.Lock()

            def fake_run(run_root, row, case_args, report):
                with lock:
                    seen_ports.append(case_args.port_number)
                barrier.wait()
                row["status"] = "passed"
                row["seconds"] = 0.01

            args = argparse.Namespace(
                manifest=root / "manifest.json",
                verify_actions=mods,
                list_scenarios=False,
                no_cache=True,
                port_number=26100,
                jobs=3,
                json=False,
                bin_dir=None,
                port_dir=None,
                against=None,
                select=[],
                scenario=["case-*"],
                with_package=[],
                retry_from=None,
            )

            with (
                mock.patch.object(port_checks, "select", return_value=fake_report),
                mock.patch.object(port_checks, "preflight"),
                mock.patch.object(port_checks, "inputs", return_value={}),
                mock.patch.object(port_checks, "changed_inputs", return_value=[]),
                mock.patch.object(port_checks, "run", side_effect=fake_run),
                mock.patch.object(port_checks.port_trial, "ROOT", root),
            ):
                rc = port_checks.verify([], args)

            self.assertEqual(rc, 1)  # blocked case keeps outcome at "review"
            self.assertEqual(sorted(seen_ports), [26100, 26104, 26108])
            for row in fake_report["cases"][:3]:
                self.assertEqual(row["status"], "passed")
            results = list((root / "cache/port-trials").glob("actions-*/results.json"))
            self.assertEqual(len(results), 1)
            saved = json.loads(results[0].read_text(encoding="utf-8"))
            self.assertEqual(len(saved["cases"]), 4)

    def test_port_clients_verify_runs_concurrently_on_disjoint_ports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mods = root / "mods"
            mods.mkdir()
            server = root / "pack-dev"
            bot = root / "moddedmc-bot"
            harness = root / "moddedmc-harness"
            client_script = root / "scripts/client.ps1"
            client_script.parent.mkdir(parents=True)
            for f in (server, bot, harness, client_script):
                f.write_bytes(b"stub")

            fake_report = {
                "kind": "client",
                "releases": [],
                "dependencies": [],
                "client": [],
                "packaged_only": True,
                "status": "listed",
                "cases": [
                    {"scenario": "c-a", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-b", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                ],
            }
            barrier = threading.Barrier(2, timeout=5.0)
            seen_ports = []
            seen_slots = []
            lock = threading.Lock()

            def fake_run(row, run_root, srv, b, h, env, port):
                with lock:
                    seen_ports.append(port)
                    seen_slots.append(env.get("MMC_CLIENT_SLOTS"))
                barrier.wait()
                row.update(status="passed", steps=1, total_steps=1, seconds=0.01)

            args = argparse.Namespace(
                verify_client=mods,
                list_scenarios=False,
                release_art=False,
                port_number=27100,
                jobs=2,
                json=True,
                retry_from=None,
            )

            with (
                mock.patch.object(port_clients, "select", return_value=fake_report),
                mock.patch.object(port_clients, "preflight"),
                mock.patch.object(port_clients, "_preflight_syntax"),
                mock.patch.object(port_clients.port_trial, "binaries", return_value=(server, bot)),
                mock.patch.object(port_clients.port_trial, "ROOT", root),
                mock.patch.object(port_clients.port_checks, "boot_dependencies", return_value=[]),
                mock.patch.object(port_clients, "run", side_effect=fake_run),
            ):
                rc = port_clients.verify([], args)

            self.assertEqual(rc, 0)
            self.assertEqual(sorted(seen_ports), [27100, 27102])
            if sys.platform.startswith("linux") and not os.environ.get("MMC_CLIENT_SLOTS"):
                self.assertEqual(seen_slots, ["2", "2"])
            self.assertEqual(fake_report["status"], "client checks passed")


if __name__ == "__main__":
    unittest.main()


class WarmClientBatchTests(unittest.TestCase):
    def test_port_clients_warm_batch_groups_compatible_scenarios(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mods = root / "mods"
            mods.mkdir()
            server = root / "pack-dev"
            bot = root / "moddedmc-bot"
            harness = root / "moddedmc-harness"
            client_script = root / "scripts/client.ps1"
            client_script.parent.mkdir(parents=True)
            for f in (server, bot, harness, client_script):
                f.write_bytes(b"stub")

            fake_report = {
                "kind": "client",
                "releases": [],
                "dependencies": [],
                "client": [],
                "packaged_only": True,
                "status": "listed",
                "cases": [
                    {"scenario": "c-a", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-b", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-cfg", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-rig", "status": "pending", "rigs": True, "namespaces": [], "setup": {}},
                ],
            }
            batched = []
            solos = []

            def fake_run_batch(rows, run_root, srv, b, h, env, port):
                batched.append(([r["scenario"] for r in rows], port))
                for r in rows:
                    r.update(status="passed", steps=1, total_steps=1, seconds=0.01)

            def fake_run(row, run_root, srv, b, h, env, port):
                solos.append((row["scenario"], port))
                row.update(status="passed", steps=1, total_steps=1, seconds=0.01)

            args = argparse.Namespace(
                verify_client=mods,
                list_scenarios=False,
                release_art=False,
                warm_client=True,
                port_number=28100,
                jobs=1,
                json=True,
                retry_from=None,
            )

            with (
                mock.patch.object(port_clients, "select", return_value=fake_report),
                mock.patch.object(port_clients, "preflight"),
                mock.patch.object(port_clients, "_preflight_syntax"),
                mock.patch.object(port_clients.port_trial, "binaries", return_value=(server, bot)),
                mock.patch.object(port_clients.port_trial, "ROOT", root),
                mock.patch.object(port_clients.port_checks, "boot_dependencies", return_value=[]),
                mock.patch.object(port_clients, "_uses_client_config", side_effect=lambda r: r["scenario"] == "c-cfg"),
                mock.patch.object(port_clients, "run_batch", side_effect=fake_run_batch),
                mock.patch.object(port_clients, "run", side_effect=fake_run),
            ):
                rc = port_clients.verify([], args)

            self.assertEqual(rc, 0)
            self.assertEqual(batched, [(["c-a", "c-b"], 28100)])
            self.assertEqual(solos, [("c-cfg", 28104), ("c-rig", 28106)])
            self.assertEqual(fake_report["status"], "client checks passed")


class TestPortBatchParallelScan(unittest.TestCase):
    def test_scan_parallel_matches_serial_and_preserves_order(self):
        import json
        import zipfile
        import port_batch
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            entries = []
            for i in range(4):
                mod_id = f"mod_{i}"
                jar = root / f"{mod_id}.jar"
                with zipfile.ZipFile(jar, "w") as zf:
                    zf.writestr(
                        f"data/{mod_id}/recipe/item_{i}.json",
                        json.dumps({
                            "type": "minecraft:crafting_shapeless",
                            "ingredients": ["minecraft:stick"],
                            "result": {"id": "minecraft:torch", "count": 1},
                        }),
                    )
                entries.append({"port": str(root / f"port_{i}"), "jar": str(jar)})
            serial = port_batch.scan(entries, set(), allow_new=True, jobs=1)
            parallel = port_batch.scan(entries, set(), allow_new=True, jobs=4)
            self.assertEqual(serial, parallel)
            self.assertEqual([r["port"] for r in parallel["releases"]], [e["port"] for e in entries])
