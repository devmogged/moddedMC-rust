"""Tests for parallel --jobs execution in port_checks and port_clients."""

import argparse
import hashlib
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
    def test_both_parallel_wrappers_reject_invalid_ranges_before_build(self):
        for module, base, stride, minimum in ((port_checks, 0, 4, 1),
                                               (port_clients, 1023, 2, 1024)):
            report = {"dependencies": [], "cases": [{"status": "pending"}] * 2}
            args = argparse.Namespace(jobs=2, port_number=base, list_scenarios=False,
                                      json=True, retry_from=None, verify_actions=None, verify_client=None)
            with (self.subTest(module=module.__name__),
                  mock.patch.object(module, "select", return_value=report),
                  mock.patch.object(module, "preflight"),
                  mock.patch.object(port_checks, "retry_cases"),
                  mock.patch.object(module.port_trial, "binaries") as binaries):
                with self.assertRaisesRegex(ValueError, "port range exhausted"):
                    module.verify([], args)
                args.port_number = 65535 - stride
                with self.assertRaisesRegex(ValueError, "port range exhausted"):
                    module.verify([], args)
                binaries.assert_not_called()
            args.port_number = minimum
            self.assertEqual(port_checks.parallel_jobs(args, report["cases"], stride=stride,
                                                       minimum_port=minimum), 2)
            args.port_number = 65534 - stride
            self.assertEqual(port_checks.parallel_jobs(args, report["cases"], stride=stride,
                                                       minimum_port=minimum), 2)

    def test_port_checks_verify_runs_concurrently_on_disjoint_ports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mods = root / "mods"
            mods.mkdir()
            fake_report = {
                "releases": [],
                "client": [],
                "cases": [
                    {"scenario": "case-a", "status": "pending", "packages": ["demo"], "probe": []},
                    {"scenario": "case-b", "status": "pending", "packages": ["demo"], "probe": []},
                    {"scenario": "case-c", "status": "pending", "packages": ["demo"], "probe": []},
                    {"scenario": "case-blocked", "status": "blocked", "reason": "missing", "packages": []},
                ],
            }
            barrier = threading.Barrier(3, timeout=5.0)
            seen_ports = []
            lock = threading.Lock()

            def fake_run(run_root, row, case_args, report):
                original = next(r for r in report["cases"] if r["scenario"] == row["scenario"])
                self.assertIsNot(row, original)
                row["probe"].append(case_args.port_number)
                self.assertEqual(original["probe"], [])
                self.assertEqual(original["status"], "pending")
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
            self.assertEqual(sorted(r["probe"][0] for r in saved["cases"][:3]), sorted(seen_ports))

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
            lock = threading.Lock()

            def fake_run(row, run_root, srv, b, h, env, port):
                original = next(r for r in fake_report["cases"] if r["scenario"] == row["scenario"])
                self.assertIsNot(row, original)
                row["setup"]["probe"] = port
                self.assertEqual(original["setup"], {})
                self.assertEqual(original["status"], "pending")
                with lock:
                    seen_ports.append(port)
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
                mock.patch.object(port_clients.port_trial, "binaries", return_value=(server, bot)),
                mock.patch.object(port_clients.port_trial, "ROOT", root),
                mock.patch.object(port_clients.port_checks, "boot_dependencies", return_value=[]),
                mock.patch.object(port_clients, "run", side_effect=fake_run),
            ):
                rc = port_clients.verify([], args)

            self.assertEqual(rc, 0)
            self.assertEqual(sorted(seen_ports), [27100, 27102])
            self.assertEqual(fake_report["status"], "client checks passed")
            self.assertEqual(sorted(r["setup"]["probe"] for r in fake_report["cases"]), sorted(seen_ports))


class WarmClientBatchTests(unittest.TestCase):
    def test_warm_range_admits_no_partial_batch_before_build(self):
        report = {"dependencies": [], "cases": [{"status": "pending"}] * 2}
        args = argparse.Namespace(jobs=1, warm_client=True, port_number=1023,
                                  list_scenarios=False, json=True, retry_from=None, verify_client=None)
        with (mock.patch.object(port_clients, "select", return_value=report),
              mock.patch.object(port_clients, "preflight"),
              mock.patch.object(port_checks, "retry_cases"),
              mock.patch.object(port_clients.port_trial, "binaries") as binaries):
            with self.assertRaisesRegex(ValueError, "port range exhausted for warm"):
                port_clients.verify([], args)
            args.port_number = 65533
            with self.assertRaisesRegex(ValueError, "port range exhausted for warm"):
                port_clients.verify([], args)
            binaries.assert_not_called()

    def test_warm_diagnostic_never_launders_batch_exit_or_pass_status(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fixtures = root / "tests" / "client"
            fixtures.mkdir(parents=True)
            harness = root / "moddedmc-harness"
            harness.write_bytes(b"stub")
            paths = [fixtures / (name + ".txt") for name in ("a", "b")]
            for path in paths:
                path.write_text("client noop\n", encoding="utf-8")

            for index, (status, code, expected, defect) in enumerate((
                    ("MANUAL_REVIEW", 2, "review", None),
                    ("MANUAL_REVIEW", 0, "failed", None),
                    ("PASS", 1, "failed", None),
                    ("PASS", 0, "failed", None),
                    ("MANUAL_REVIEW", 2, "failed", "failed-step"),
                    ("MANUAL_REVIEW", 2, "failed", "identity"),
                    ("MANUAL_REVIEW", 2, "failed", "unsupported-flag"),
                    ("MANUAL_REVIEW", 2, "failed", "missing-label"),
                    ("MANUAL_REVIEW", 2, "failed", "drift"))):
                with self.subTest(status=status, code=code, defect=defect):
                    trial = root / f"trial-{index}"
                    trial.mkdir()
                    rows = [dict(scenario=p.stem, sha256=hashlib.sha256(p.read_bytes()).hexdigest(),
                                 rigs=False, status="pending") for p in paths]

                    def process(command, *, stdout, **_):
                        self.assertIn("--warm-diagnostic", command)
                        data = [dict(scenario=str(p), status=status, directory=str(trial), error=None,
                                     diagnostic="Warm JVM diagnostic only; cumulative client history and caches are not fresh qualification.",
                                     steps=[dict(step="client noop", status="PASS")]) for p in paths]
                        if defect == "failed-step":
                            for report in data:
                                report["steps"].append(dict(step="client failed", status="FAIL"))
                        elif defect == "identity":
                            data.reverse()
                        elif defect == "unsupported-flag":
                            return mock.Mock(returncode=code)
                        elif defect == "missing-label":
                            data[0].pop("diagnostic")
                        elif defect == "drift":
                            paths[1].write_text("client changed\n", encoding="utf-8")
                        stdout.write(json.dumps(data).encode())
                        return mock.Mock(returncode=code)

                    with (mock.patch.object(port_clients.port_actions, "TESTS", root / "tests"),
                          mock.patch.object(port_clients.subprocess, "run", side_effect=process)):
                        port_clients.run_batch(rows, trial, root / "server", root / "bot", harness, {}, 28000)
                    self.assertEqual([r["status"] for r in rows], [expected, expected])
                    self.assertFalse(any(r["status"] == "passed" for r in rows))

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
                    {"scenario": "c-c", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-d", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-cfg", "status": "pending", "rigs": False, "namespaces": [], "setup": {}},
                    {"scenario": "c-rig", "status": "pending", "rigs": True, "namespaces": [], "setup": {}},
                ],
            }
            batched = []
            solos = []
            barrier = threading.Barrier(2, timeout=5)
            lock = threading.Lock()

            def fake_run_batch(rows, run_root, srv, b, h, env, port):
                for row in rows:
                    original = next(r for r in fake_report["cases"] if r["scenario"] == row["scenario"])
                    self.assertIsNot(row, original)
                    row["setup"]["probe"] = port
                    self.assertEqual(original["setup"], {})
                    self.assertEqual(original["status"], "pending")
                with lock:
                    batched.append(([r["scenario"] for r in rows], port))
                barrier.wait()
                for row in rows:
                    row.update(status="review", steps=1, total_steps=1, seconds=0.01)

            def fake_run(row, run_root, srv, b, h, env, port):
                with lock:
                    solos.append((row["scenario"], port))
                row.update(status="passed", steps=1, total_steps=1, seconds=0.01)

            args = argparse.Namespace(
                verify_client=mods,
                list_scenarios=False,
                release_art=False,
                warm_client=True,
                port_number=28100,
                jobs=2,
                json=True,
                retry_from=None,
            )

            with (
                mock.patch.object(port_clients, "select", return_value=fake_report),
                mock.patch.object(port_clients, "preflight"),
                mock.patch.object(port_clients.port_trial, "binaries", return_value=(server, bot)),
                mock.patch.object(port_clients.port_trial, "ROOT", root),
                mock.patch.object(port_clients.port_checks, "boot_dependencies", return_value=[]),
                mock.patch.object(port_clients, "_uses_client_config", side_effect=lambda r: r["scenario"] == "c-cfg"),
                mock.patch.object(port_clients, "run_batch", side_effect=fake_run_batch),
                mock.patch.object(port_clients, "run", side_effect=fake_run),
            ):
                rc = port_clients.verify([], args)

            self.assertEqual(rc, 1)
            self.assertEqual(sorted(batched, key=lambda item: item[1]),
                             [(["c-a", "c-c"], 28100), (["c-b", "c-d"], 28104)])
            self.assertEqual(sorted(solos, key=lambda item: item[1]), [("c-cfg", 28108), ("c-rig", 28110)])
            self.assertEqual(fake_report["status"], "client diagnostics only")
            self.assertEqual([r["status"] for r in fake_report["cases"]], ["review"] * 4 + ["passed"] * 2)


if __name__ == "__main__":
    unittest.main()
