"""Tests for fast preflight, disabled prebuild artifact caching, pipelining, queue metrics, lane policy, and sweep."""

import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
import zipfile
from unittest import mock

import pack_mod
import port_lanes
import port_preflight
import port_queue
import port_sweep
import run_port_tests


class ThroughputPreflightAndPipelineTests(unittest.TestCase):
    def test_fast_preflight_catches_bad_native_and_stock_fixtures_under_2s(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "tests" / "scenarios").mkdir(parents=True)
            (root / "tests" / "client").mkdir(parents=True)

            # Bad native fixture: impossible item replace entity matcher + bad 3-int UUID.
            bad_native = root / "tests" / "scenarios" / "bad-native.txt"
            bad_native.write_text(
                "mods target/mods/demo.mmc\n"
                "start\n"
                r"await-cmd 5 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$ && data get entity @e[limit=1] UUID" + "\n"
                "await-cmd 5 ^Replaced a slot on Bot1$ && item replace entity Bot1 hotbar.0 with minecraft:stone\n"
                "stop\n",
                encoding="utf-8",
            )
            t0 = time.monotonic()
            native_issues = port_preflight.preflight_native_scenario(bad_native, root=root, packages={"demo.mmc": "a" * 64})
            dt = time.monotonic() - t0
            self.assertLess(dt, 2.0)
            self.assertGreaterEqual(len(native_issues), 2)
            self.assertTrue(any("UUID" in i["error"] for i in native_issues))
            self.assertTrue(any("item replace entity" in i["error"] for i in native_issues))
            self.assertTrue(any(i.get("line") == 3 and "UUID" in i["error"] for i in native_issues))
            self.assertTrue(any(i.get("line") == 4 and "item replace entity" in i["error"] for i in native_issues))

            # The supplemental literal checks must not depend on which
            # impossible assertion the full fail-fast reader encounters first.
            original = bad_native.read_text(encoding="utf-8").splitlines()
            original[2], original[3] = original[3], original[2]
            bad_native.write_text("\n".join(original) + "\n", encoding="utf-8")
            reversed_issues = port_preflight.preflight_native_scenario(
                bad_native, root=root, packages={"demo.mmc": "a" * 64})
            self.assertTrue(any(i.get("line") == 3 and "item replace entity" in i["error"]
                                for i in reversed_issues))
            self.assertTrue(any(i.get("line") == 4 and "UUID" in i["error"] for i in reversed_issues))
            errors = [i["error"] for i in reversed_issues]
            self.assertEqual(len(errors), len(set(errors)))

            # Both exact corrected matcher shapes remain admissible.
            good_feedback = root / "tests" / "scenarios" / "good-feedback.txt"
            good_feedback.write_text(
                "mods target/mods/demo.mmc\nstart\n"
                r"await-cmd 5 following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+,\s*-?\d+\]$ && data get entity @e[limit=1] UUID" + "\n"
                r"await-cmd 5 ^Replaced a slot on Bot1 with \[Stone\]$ && item replace entity Bot1 hotbar.0 with minecraft:stone" + "\n"
                "stop\n",
                encoding="utf-8",
            )
            self.assertEqual(port_preflight.preflight_native_scenario(
                good_feedback, root=root, packages={"demo.mmc": "a" * 64}), [])

            # Bad stock fixture: bare-integer cmd tp contradicting immediate wait_position + duplicate screenshot.
            bad_stock = root / "tests" / "client" / "bad-stock.txt"
            bad_stock.write_text(
                "# packages: demo.mmc\n"
                "start\n"
                "client join\n"
                "cmd tp TestClient 10 64 20\n"
                'client wait_position {"pos": [10, 64, 20], "tolerance": 0.1}\n'
                'client screenshot {"name": "view"}\n'
                'client screenshot {"name": "view"}\n'
                "stop\n",
                encoding="utf-8",
            )
            t1 = time.monotonic()
            stock_issues = port_preflight.preflight_stock_scenario(bad_stock, root=root, packages={"demo.mmc": "a" * 64})
            dt2 = time.monotonic() - t1
            self.assertLess(dt2, 2.0)
            self.assertGreaterEqual(len(stock_issues), 2)
            self.assertTrue(any("cmd tp centers bare" in i["error"] for i in stock_issues))
            self.assertTrue(any("duplicate screenshot" in i["error"] for i in stock_issues))

            # Valid native & stock fixtures pass fast preflight cleanly.
            good_native = root / "tests" / "scenarios" / "good-native.txt"
            good_native.write_text("mods target/mods/demo.mmc\nstart\ncmd list\nawait 5 players\nstop\n", encoding="utf-8")
            self.assertEqual(
                port_preflight.preflight_native_scenario(good_native, root=root, packages={"demo.mmc": "a" * 64}),
                [],
            )

            good_stock = root / "tests" / "client" / "good-stock.txt"
            good_stock.write_text(
                "# packages: demo.mmc\nstart\nclient join\ncmd tp TestClient 10.0 64 20.0\n"
                'client wait_position {"pos": [10.0, 64, 20.0], "tolerance": 0.1}\nstop\n',
                encoding="utf-8",
            )
            self.assertEqual(
                port_preflight.preflight_stock_scenario(good_stock, root=root, packages={"demo.mmc": "a" * 64}),
                [],
            )

    def test_cohort_submission_rejects_bad_fixture_and_records_preflight_telemetry(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            qdir = root / "q"
            (root / "tests" / "client").mkdir(parents=True)
            (root / "tests" / "client" / "broken.txt").write_text(
                "# packages: demo.mmc\nstart\nclient join\ncmd tp TestClient 5 64 5\n"
                'client wait_position {"pos": [5, 64, 5], "tolerance": 0.1}\nstop\n',
                encoding="utf-8",
            )
            plan = {
                "version": 1,
                "revision": "1" * 40,
                "tasks": [{
                    "id": "stock-broken", "kind": "stock", "after": [],
                    "scenario": "broken", "port": 31000,
                    "kit": {"packages": {"demo.mmc": "a" * 64}},
                    "harness": {}, "rigs": False, "rig": {},
                }],
            }
            plan_path = root / "cohort.json"
            plan_path.write_text(json.dumps(plan), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "fast preflight rejected cohort"):
                port_queue.cohort_submission(root, plan_path, qdir=qdir)
            status = port_queue.queue_status(qdir)
            self.assertEqual(status["utilization"]["preflight_rejections"], 1)

    def test_pack_mod_unproved_cache_never_skips_unchanged_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "Cargo.toml").write_text('[workspace]\n[workspace.package]\nversion = "0.1.0"\n', encoding="utf-8")
            (root / "Cargo.lock").write_text("version = 3\n", encoding="utf-8")
            (root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.85.0"\n', encoding="utf-8")
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "Cargo.toml").write_text('[package]\nname = "moddedmc-api"\n', encoding="utf-8")
            (root / "api" / "src" / "abi.rs").write_text("pub const ABI_VERSION: u32 = 7;\n", encoding="utf-8")
            (root / "mods" / "demo" / "src").mkdir(parents=True)
            (root / "mods" / "demo" / "Cargo.toml").write_text(
                '[package]\nname = "demo"\nversion.workspace = true\n', encoding="utf-8",
            )
            (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v1() {}\n", encoding="utf-8")

            cache_dir = root / "mod-cache"
            out1 = root / "out1"
            out2 = root / "out2"
            _, entry_lib, file_pattern = pack_mod.host_lib_spec()
            built_lib = root / "target" / "pack" / file_pattern.format(stem="demo")
            built_lib.parent.mkdir(parents=True, exist_ok=True)
            built_lib.write_bytes(b"fake-compiled-shared-lib-v1")

            with (mock.patch.dict(os.environ, {"CARGO_TARGET_DIR": str(root / "target")}, clear=True),
                  mock.patch.object(pack_mod.subprocess, "run") as cargo_run,
                  mock.patch.object(pack_mod, "guard_shared_sdk_cache", return_value=None) as guard):
                p1 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out1, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 1)
                self.assertTrue(p1.is_file())

                # Even unchanged source must pass the normal Cargo/SDK gate.
                p2 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 2)
                with zipfile.ZipFile(p1) as first, zipfile.ZipFile(p2) as second:
                    self.assertEqual(first.read(entry_lib), b"fake-compiled-shared-lib-v1")
                    self.assertEqual(second.read(entry_lib), first.read(entry_lib))
                    self.assertEqual(second.read("mod.json"), first.read("mod.json"))

                # Changed source also takes the normal path and packs the new output.
                (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v2() {}\n", encoding="utf-8")
                built_lib.write_bytes(b"fake-compiled-shared-lib-v2")
                p2 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 3)
                self.assertEqual(guard.call_count, 3)
                with zipfile.ZipFile(p2) as changed:
                    self.assertEqual(changed.read(entry_lib), b"fake-compiled-shared-lib-v2")
                self.assertFalse(cache_dir.exists())

    def test_async_pipeline_status_and_queue_utilization_metrics(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            qdir = root / "q"
            s1 = port_queue.submit_job([sys.executable, "-c", "print('m1')"], root=root, qdir=qdir, lane="create", autostart=False)
            s2 = port_queue.submit_job([sys.executable, "-c", "print('m2')"], root=root, qdir=qdir, lane="create", autostart=False)
            pipe = port_queue.pipeline_status(qdir=qdir, lane="create", target_depth=3)
            self.assertEqual(pipe["in_flight_count"], 2)
            self.assertEqual(pipe["slots_to_fill"], 1)
            self.assertEqual(pipe["next_action"], "submit_next_mechanic")

            port_queue.run_worker(qdir, idle_exit=0, max_cycles=50, poll_interval=0.02)
            pipe_done = port_queue.pipeline_status(qdir=qdir, lane="create", target_depth=3, ack=True)
            self.assertEqual(pipe_done["in_flight_count"], 0)
            self.assertEqual(pipe_done["completed_unacked_count"], 2)
            self.assertEqual(pipe_done["next_action"], "drain_and_submit")

            st = port_queue.queue_status(qdir)
            util = st["utilization"]
            self.assertIn("active_pct", util)
            self.assertIn("empty_pct", util)
            self.assertIn("failure_burn_pct", util)
            self.assertIn("warm_pool", util)
            self.assertEqual(util["passed_count"], 2)
            self.assertEqual(util["failed_count"], 0)
            self.assertEqual(util["failure_rate_pct"], 0.0)

    def test_lane_policy_enforces_single_importer_lane_cap(self):
        ok_policy = port_lanes.evaluate_lane_policy(
            {"importer": {"total": 2}, "create": {"total": 3}, "pack": {"total": 2}},
            {"importer": 2, "create": 5, "pack": 5, "host": 4, "stateful": 4, "encounters": 4},
        )
        self.assertTrue(ok_policy["compliant"])
        self.assertEqual(ok_policy["active_importer_lanes"], ["importer"])

        bad_policy = port_lanes.evaluate_lane_policy(
            {"importer": {"total": 1}, "importer-extra": {"total": 1}, "create": {"total": 1}},
            {"importer": 6, "importer-extra": 4, "create": 2},
        )
        self.assertFalse(bad_policy["compliant"])
        self.assertGreaterEqual(len(bad_policy["violations"]), 2)

    def test_sweep_open_pr_audit_classifies_drafts_and_ready_prs(self):
        now = 1_800_000_000.0
        sample_prs = [
            {
                "number": 100, "title": "fix(create): handle belt edge", "isDraft": False,
                "headRefName": "fix/belt", "author": {"login": "alice"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "MERGEABLE",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "SUCCESS"}],
            },
            {
                "number": 101, "title": "feat(alexscaves): draft ready", "isDraft": True,
                "headRefName": "feat/caves", "author": {"login": "bob"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "MERGEABLE",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "SUCCESS"}],
            },
            {
                "number": 102, "title": "fix(importer): broken draft", "isDraft": True,
                "headRefName": "fix/imp", "author": {"login": "bob"},
                "updatedAt": "2027-01-14T00:00:00Z", "mergeable": "CONFLICTING",
                "reviewDecision": "", "statusCheckRollup": [{"conclusion": "FAILURE"}],
            },
        ]
        with mock.patch.object(port_lanes, "audit_git_importer_share", return_value={"importer_share_pct": 12.0}):
            report = port_sweep.audit_open_prs(Path("."), pr_data=sample_prs, stale_days=7, now_ts=now)
        self.assertEqual(report["counts"]["ready_to_merge"], 1)
        self.assertEqual(report["counts"]["draft_ci_passing"], 1)
        self.assertEqual(report["counts"]["draft_ci_failing_or_conflict"], 1)
        self.assertEqual(report["importer_pr_count"], 1)

    def test_run_port_tests_shards_single_class_and_binpacks_multi_class_modules(self):
        with tempfile.TemporaryDirectory() as tmp:
            scripts_dir = Path(tmp).resolve()
            # Huge single-class module (>= 100 KB, >= 24 test methods) -> method-sharded batches.
            methods = "\n".join(f"    def test_case_{i:02d}(self): pass" for i in range(36))
            padding = "# " + ("x" * 105_000) + "\n"
            (scripts_dir / "test_port_big_single.py").write_text(
                f"import unittest\n{padding}class BigSingle(unittest.TestCase):\n{methods}\n",
                encoding="utf-8",
            )
            # Huge multi-class module (>= 100 KB, 24 classes) -> LPT bin-packed into 8 batches.
            classes = "\n".join(
                f"class Multi{i:02d}(unittest.TestCase):\n    def test_a(self): pass\n" + ("    # pad\n" * (i + 1))
                for i in range(24)
            )
            (scripts_dir / "test_port_big_multi.py").write_text(
                f"import unittest\n{padding}{classes}\n",
                encoding="utf-8",
            )
            # Small module -> single unsharded batch.
            (scripts_dir / "test_port_small.py").write_text(
                "import unittest\nclass Small(unittest.TestCase):\n    def test_ok(self): pass\n",
                encoding="utf-8",
            )

            batches = run_port_tests.discover_batches(scripts_dir, "test_port_*.py", shard_large=True)
            by_prefix = {}
            for label, targets in batches:
                by_prefix.setdefault(label.split(".")[0].split("#")[0], []).append((label, targets))

            # Single-class module sharded into 3 method batches covering all 36 methods with no duplicates.
            single_batches = by_prefix["test_port_big_single"]
            self.assertEqual(len(single_batches), 3)
            single_targets = [t for _, ts in single_batches for t in ts]
            self.assertEqual(len(single_targets), 36)
            self.assertEqual(len(set(single_targets)), 36)

            # Multi-class module LPT-packed into 8 batches covering all 24 classes.
            multi_batches = by_prefix["test_port_big_multi"]
            self.assertEqual(len(multi_batches), 8)
            multi_targets = [t for _, ts in multi_batches for t in ts]
            self.assertEqual(len(multi_targets), 24)
            self.assertEqual(len(set(multi_targets)), 24)

            # Small module remains a single target.
            self.assertEqual(by_prefix["test_port_small"], [("test_port_small", ["test_port_small"])])

            # --no-shard disables both method and class sharding.
            unsharded = run_port_tests.discover_modules(scripts_dir, "test_port_*.py")
            self.assertEqual(unsharded, ["test_port_big_multi", "test_port_big_single", "test_port_small"])

    def test_java_fixture_reuses_warm_reader_scope_by_default_and_honors_opt_out(self):
        import port_classfile
        from port_test_fixture import JavaFixture

        class DefaultFixture(JavaFixture):
            pass

        class ColdFixture(JavaFixture):
            REUSE_READER_PROCESS = False

        self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
        DefaultFixture.setUpClass()
        try:
            self.assertIsNotNone(port_classfile._REGISTRATION_PROCESS.get())
        finally:
            DefaultFixture.tearDownClass()
        self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())

        ColdFixture.setUpClass()
        try:
            self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
        finally:
            ColdFixture.tearDownClass()

        with mock.patch.dict(os.environ, {"MMC_TEST_COLD_READER": "1"}):
            DefaultFixture.setUpClass()
            try:
                self.assertIsNone(port_classfile._REGISTRATION_PROCESS.get())
            finally:
                DefaultFixture.tearDownClass()

    def test_warm_compare_methods_matches_cold_and_recovers_after_bad_frame(self):
        import struct
        import port_classfile
        from port_test_fixture import JavaFixture

        class _Build(JavaFixture):
            def runTest(self):
                pass

        b1, b2 = _Build(), _Build()
        b1.setUp()
        b2.setUp()
        try:
            b1.compile_fixture({"demo/Sample": "public class Sample { public int a() { return 1; } }"})
            b2.compile_fixture({"demo/Sample": "public class Sample { public int a() { return 2; } public int b() { return 3; } }"})
            raw1 = (b1.root / "demo/Sample.class").read_bytes()
            raw2 = (b2.root / "demo/Sample.class").read_bytes()
            pair_same = bytearray(struct.pack(">I", len(raw1)) + raw1 + struct.pack(">I", len(raw1)) + raw1)
            pair_diff = bytearray(struct.pack(">I", len(raw1)) + raw1 + struct.pack(">I", len(raw2)) + raw2)

            cold_same = port_classfile.read_classes("CompareMethods", pair_same)
            cold_diff = port_classfile.read_classes("CompareMethods", pair_diff)
            with mock.patch.object(port_classfile.subprocess, "Popen", wraps=port_classfile.subprocess.Popen) as launches:
                with port_classfile.reuse_registration_process():
                    warm_same = port_classfile.read_classes("CompareMethods", pair_same)
                    warm_diff = port_classfile.read_classes("CompareMethods", pair_diff)
                    self.assertEqual(warm_same, cold_same)
                    self.assertEqual(warm_diff, cold_diff)
                    self.assertEqual(launches.call_count, 1)
                    oversized = bytearray(struct.pack(">I", (33 << 20)))
                    with self.assertRaisesRegex(ValueError, "CompareMethods failed"):
                        port_classfile.read_classes("CompareMethods", oversized)
                    recovered = port_classfile.read_classes("CompareMethods", pair_diff)
                    self.assertEqual(recovered, cold_diff)
                    self.assertEqual(launches.call_count, 2)
        finally:
            b1.tearDown()
            b2.tearDown()


if __name__ == "__main__":
    unittest.main()
