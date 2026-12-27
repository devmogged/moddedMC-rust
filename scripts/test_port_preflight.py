"""Tests for fast <2s preflight, cross-worktree mod artifact caching, pipelining, queue metrics, lane policy, and sweep."""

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

    def test_pack_mod_content_addressed_artifact_cache_reuses_unchanged_mmc(self):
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
            _, _, file_pattern = pack_mod.host_lib_spec()
            built_lib = root / "target" / "pack" / file_pattern.format(stem="demo")
            built_lib.parent.mkdir(parents=True, exist_ok=True)
            built_lib.write_bytes(b"fake-compiled-shared-lib-v1")

            with (mock.patch.object(pack_mod.subprocess, "run") as cargo_run,
                  mock.patch.object(pack_mod, "guard_shared_sdk_cache", return_value=None),
                  mock.patch.object(pack_mod, "_rustc_version_key", return_value="rustc 1.85.0")):
                p1 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out1, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 1)
                self.assertTrue(p1.is_file())

                # Second pack into another worktree output hits cache -> ZERO cargo build invocations!
                p2 = pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 1)
                self.assertEqual(p1.read_bytes(), p2.read_bytes())

                # Modifying crate source invalidates cache key -> triggers cargo build.
                (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v2() {}\n", encoding="utf-8")
                pack_mod.pack_crate(crate="demo", root=root, out_dir=out2, profile="pack", artifact_cache=cache_dir)
                self.assertEqual(cargo_run.call_count, 2)

    def test_pack_mod_artifact_cache_hashes_transitive_shared_deps_and_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "ws"
            root.mkdir()
            (root / "api" / "src").mkdir(parents=True)
            (root / "api" / "Cargo.toml").write_text('[package]\nname = "moddedmc-api"\nversion = "0.1.0"\n', encoding="utf-8")
            (root / "api" / "src" / "lib.rs").write_text("pub const ABI_VERSION: u32 = 1;\n", encoding="utf-8")
            (root / "shared" / "leaf" / "src").mkdir(parents=True)
            (root / "shared" / "leaf" / "Cargo.toml").write_text(
                '[package]\nname = "shared-leaf"\nversion = "0.1.0"\n', encoding="utf-8",
            )
            (root / "shared" / "leaf" / "src" / "lib.rs").write_text("pub const X: u32 = 1;\n", encoding="utf-8")
            (root / "shared" / "mid" / "src").mkdir(parents=True)
            (root / "shared" / "mid" / "Cargo.toml").write_text(
                '[package]\nname = "shared-mid"\nversion = "0.1.0"\n'
                '[dependencies]\nshared-leaf = { path = "../leaf" }\n',
                encoding="utf-8",
            )
            (root / "shared" / "mid" / "src" / "lib.rs").write_text("pub use shared_leaf::X;\n", encoding="utf-8")
            (root / "mods" / "demo" / "src").mkdir(parents=True)
            (root / "mods" / "demo" / "Cargo.toml").write_text(
                '[package]\nname = "demo"\nversion = "0.1.0"\n'
                '[dependencies]\nmoddedmc-api.workspace = true\nshared-mid = { path = "../../shared/mid" }\n',
                encoding="utf-8",
            )
            (root / "mods" / "demo" / "src" / "lib.rs").write_text("pub fn v1() -> u32 { shared_mid::X }\n", encoding="utf-8")
            (root / "Cargo.toml").write_text(
                '[workspace]\nmembers = ["api", "shared/leaf", "shared/mid", "mods/demo"]\n'
                '[workspace.dependencies]\nmoddedmc-api = { path = "api" }\n',
                encoding="utf-8",
            )
            (root / "Cargo.lock").write_text("# lock\n", encoding="utf-8")

            with mock.patch.object(pack_mod, "_rustc_version_key", return_value="rustc 1.100.0"):
                k1 = pack_mod.compute_mod_artifact_key(
                    crate="demo", root=root, profile="pack", dependencies=[], features=None, deflate=None,
                )
                self.assertIsNotNone(k1)

                # Direct shared dependency edit invalidates key.
                (root / "shared" / "mid" / "src" / "lib.rs").write_text("pub const Y: u32 = 2;\n", encoding="utf-8")
                k2 = pack_mod.compute_mod_artifact_key(
                    crate="demo", root=root, profile="pack", dependencies=[], features=None, deflate=None,
                )
                self.assertNotEqual(k1, k2)

                # Transitive shared dependency edit (demo -> shared/mid -> shared/leaf) invalidates key.
                (root / "shared" / "leaf" / "src" / "lib.rs").write_text("pub const X: u32 = 99;\n", encoding="utf-8")
                k3 = pack_mod.compute_mod_artifact_key(
                    crate="demo", root=root, profile="pack", dependencies=[], features=None, deflate=None,
                )
                self.assertNotEqual(k2, k3)

                # .cargo/config.toml change invalidates key.
                (root / ".cargo").mkdir()
                (root / ".cargo" / "config.toml").write_text('[build]\nrustflags = ["-C", "opt-level=2"]\n', encoding="utf-8")
                k4 = pack_mod.compute_mod_artifact_key(
                    crate="demo", root=root, profile="pack", dependencies=[], features=None, deflate=None,
                )
                self.assertNotEqual(k3, k4)

                # Local path dependency escaping workspace root fails closed (returns None -> forces real cargo build).
                outside = Path(tmp) / "outside-crate"
                outside.mkdir()
                (outside / "Cargo.toml").write_text('[package]\nname = "ext"\nversion = "0.1.0"\n', encoding="utf-8")
                (root / "mods" / "demo" / "Cargo.toml").write_text(
                    '[package]\nname = "demo"\nversion = "0.1.0"\n'
                    '[dependencies]\next = { path = "../../../outside-crate" }\n',
                    encoding="utf-8",
                )
                k_escape = pack_mod.compute_mod_artifact_key(
                    crate="demo", root=root, profile="pack", dependencies=[], features=None, deflate=None,
                )
                self.assertIsNone(k_escape)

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


if __name__ == "__main__":
    unittest.main()
