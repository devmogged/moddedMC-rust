"""Tests for multi-account Modal proxy, failover, delta sync, timeout kill, receipt writeback, and BackendRouter."""

from contextlib import closing
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

import modal_proxy
import modal_worker
import port_backends
import port_delta
import port_queue


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(
        ["git", *args], cwd=str(cwd), check=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )


def _make_git_repo(root: Path) -> Path:
    repo = root / "repo"
    repo.mkdir()
    _git(repo, "init", "-b", "main")
    _git(repo, "config", "user.email", "test@example.invalid")
    _git(repo, "config", "user.name", "Test")
    (repo / ".gitignore").write_text("/target/\n/cache/\n/run/\n", encoding="utf-8")
    (repo / "src").mkdir()
    (repo / "src" / "lib.rs").write_text("pub fn answer() -> i32 { 1 }\n", encoding="utf-8")
    _git(repo, "add", ".")
    _git(repo, "commit", "-m", "init")
    return repo


class ModalProxyAndRouterTests(unittest.TestCase):
    def test_profile_discovery_reads_names_only_and_never_exposes_tokens(self):
        with tempfile.TemporaryDirectory() as tmp:
            toml_path = Path(tmp) / ".modal.toml"
            toml_path.write_text(
                '[acct-a]\ntoken_id = "ak-supersecret123456"\ntoken_secret = "as-topsecret987654"\nactive = true\n\n'
                '[acct-b]\ntoken_id = "ak-othersecret12345"\ntoken_secret = "as-othersecret98765"\n',
                encoding="utf-8",
            )
            profiles = modal_proxy.discover_modal_profiles(toml_path)
            self.assertEqual(profiles, ["acct-a", "acct-b"])

            cfg = modal_proxy.load_backends_config(Path(tmp) / "missing.json", toml_path=toml_path)
            serialized = json.dumps(cfg)
            self.assertNotIn("ak-supersecret", serialized)
            self.assertNotIn("as-topsecret", serialized)
            self.assertEqual(cfg["modal"]["profiles"], ["acct-a", "acct-b"])
            self.assertFalse(cfg["allow_local_laptop"])

            redacted = modal_proxy.redact_secrets("auth failed token_secret=as-topsecret987654 ak-supersecret123456")
            self.assertNotIn("as-topsecret", redacted)
            self.assertNotIn("ak-supersecret", redacted)

            # Explicit empty profiles list in backends.json disables Modal even when ~/.modal.toml has profiles.
            disabled_cfg = Path(tmp) / "disabled.json"
            disabled_cfg.write_text(json.dumps({"modal": {"profiles": []}}), encoding="utf-8")
            loaded_disabled = modal_proxy.load_backends_config(disabled_cfg, toml_path=toml_path)
            self.assertEqual(loaded_disabled["modal"]["profiles"], [])

    def test_multi_account_selection_affinity_and_quota_failover(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["modal"]["profiles"] = ["acct1", "acct2", "acct3"]
            cfg["modal"]["max_concurrency_per_account"] = 2
            cfg["modal"]["soft_spend_cap_usd_per_account"] = 25.0

            calls = []

            def fake_invoker(profile, payload, timeout_s):
                calls.append(profile)
                if profile == "acct1":
                    return {
                        "exit_code": 1,
                        "stderr_tail": "HTTP 402 Payment Required: monthly quota exhausted",
                        "infra_error": True,
                        "quota_error": True,
                    }
                return {
                    "exit_code": 0,
                    "stdout_tail": '{"ok": true}',
                    "stderr_tail": "",
                    "duration_s": 1.2,
                    "parsed_json": {"ok": True},
                    "receipts": [],
                }

            pool = modal_proxy.ModalAccountPool(config=cfg, state_dir=base / "state", invoker=fake_invoker)
            rc, res = pool.dispatch_job(
                cmd=[sys.executable, "-c", "print('hi')"],
                checkout_root=repo, kind="build", crates=["create"],
            )
            self.assertEqual(rc, 0)
            self.assertEqual(calls, ["acct1", "acct2"])
            self.assertEqual(res["modal_profile"], "acct2")
            self.assertEqual(len(res["attempts"]), 2)
            self.assertTrue(res["attempts"][0]["quota_failover"])

            # acct1 is now marked quota_exhausted; next build for `create` hits acct2 (warm crate affinity).
            st = pool.status()
            by_prof = {a["profile"]: a for a in st["accounts"]}
            self.assertEqual(by_prof["acct1"]["health"], "quota_exhausted")
            self.assertEqual(by_prof["acct2"]["health"], "healthy")
            self.assertIn("create", by_prof["acct2"]["warm_crates"])

            chosen = pool.acquire_account(crates=["create"])
            self.assertEqual(chosen, "acct2")
            # While acct2 has in_flight=1, another concurrent job spills to acct3 (least in-flight).
            chosen2 = pool.acquire_account(crates=["create"])
            self.assertEqual(chosen2, "acct3")
            pool.release_account("acct2", kind="build", ok=True, elapsed_s=0.5)
            pool.release_account("acct3", kind="build", ok=True, elapsed_s=0.5)

            # Trip remaining accounts -> ModalPoolExhaustedError.
            pool.release_account("acct2", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
            pool.release_account("acct3", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
            with self.assertRaises(modal_proxy.ModalPoolExhaustedError):
                pool.acquire_account()

            # Resetting an account restores healthy dispatch.
            pool.reset_account("acct1", clear_spend=True)
            self.assertEqual(pool.acquire_account(), "acct1")

    def test_dirty_worktree_delta_roundtrip_receipt_writeback_and_secret_exclusion(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)

            # Create dirty tracked edit, valid untracked fixture, and excluded secret/build files.
            (repo / "src" / "lib.rs").write_text("pub fn answer() -> i32 { 42 }\n", encoding="utf-8")
            (repo / "new_helper.py").write_text("VALUE = 99\n", encoding="utf-8")
            (repo / ".env.local").write_text("SECRET_TOKEN=do-not-sync\n", encoding="utf-8")
            (repo / "private.jar").write_bytes(b"PK\x03\x04fakejar")
            (repo / "target").mkdir()
            (repo / "target" / "huge.bin").write_bytes(b"0" * 1024)

            delta = port_delta.pack_delta(repo)
            untracked_paths = [e["path"] for e in delta["untracked"]]
            self.assertIn("new_helper.py", untracked_paths)
            self.assertNotIn(".env.local", untracked_paths)
            self.assertNotIn("private.jar", untracked_paths)
            self.assertNotIn("target/huge.bin", untracked_paths)

            # Execute remotely against a local bare mirror simulating modal_worker.
            mirror_dir = base / "mirror"
            cargo_dir = base / "cargo-vol"
            stock_dir = base / "stock-vol"

            remote_script = (
                "import json, pathlib, new_helper; "
                "txt = pathlib.Path('src/lib.rs').read_text(); "
                "assert '42' in txt and new_helper.VALUE == 99; "
                "assert not pathlib.Path('.env.local').exists(); "
                "out = pathlib.Path('run/importer-cohorts/' + 'a' * 64); "
                "out.mkdir(parents=True, exist_ok=True); "
                "(out / 'result.json').write_text(json.dumps({'status': 'passed', 'answer': 42})); "
                "print(json.dumps({'verified': True, 'val': new_helper.VALUE}))"
            )
            payload = {
                "cmd": [sys.executable, "-c", remote_script],
                "rel_cwd": ".",
                "kind": "native",
                "crates": ["demo"],
                "env": {},
                "timeout_s": 30,
                "repo_url": str(repo),
                "delta": delta,
            }
            resp = modal_worker.execute_remote_job(
                payload,
                repo_mirror_dir=mirror_dir,
                cargo_cache_dir=cargo_dir,
                stock_assets_dir=stock_dir,
            )
            self.assertEqual(resp["exit_code"], 0, resp)
            self.assertFalse(resp["timed_out"])
            self.assertEqual(resp["parsed_json"], {"verified": True, "val": 99})
            self.assertEqual(len(resp["receipts"]), 1)

            # Write back receipts to the local checkout and verify exact file path & contents.
            written = port_delta.writeback_receipts(repo, resp["receipts"])
            expected_rel = f"run/importer-cohorts/{'a' * 64}/result.json"
            self.assertEqual(written, [expected_rel])
            local_rcpt = json.loads((repo / expected_rel).read_text(encoding="utf-8"))
            self.assertEqual(local_rcpt, {"status": "passed", "answer": 42})

            # Reject receipt writeback attempting path traversal or writing outside run/.
            with self.assertRaisesRegex(ValueError, "outside allowed receipt paths"):
                port_delta.writeback_receipts(repo, [{"path": "src/lib.rs", "sha256": "0" * 64, "data_b64": ""}])

    def test_hard_timeout_kills_hung_remote_job(self):
        with tempfile.TemporaryDirectory() as tmp:
            cwd = Path(tmp)
            t0 = time.monotonic()
            rc, _, _, timed_out = modal_worker.run_bounded_command(
                [sys.executable, "-c", "import time; time.sleep(30)"],
                cwd=cwd, env=dict(os.environ), timeout_s=0.4,
            )
            elapsed = time.monotonic() - t0
            self.assertEqual(rc, 124)
            self.assertTrue(timed_out)
            self.assertLess(elapsed, 5.0)

    def test_default_and_explicit_local_queue_never_initialize_remote_routing(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            qdir = base / "q"
            fake_config = base / "backends.json"
            fake_config.write_text(json.dumps({"modal": {"profiles": ["never"]}}), encoding="utf-8")
            env = {"MMC_HOST_ROLE": "colab", "MMC_BACKENDS_CONFIG": str(fake_config),
                   "MMC_MODAL_TOML": str(base / ".modal.toml")}
            deny = AssertionError("local queue must not inspect or initialize a remote backend")
            with (mock.patch.dict(os.environ, env),
                  mock.patch.object(modal_proxy, "load_backends_config", side_effect=deny),
                  mock.patch.object(modal_proxy, "default_backends_config", side_effect=deny),
                  mock.patch.object(modal_proxy, "discover_modal_profiles", side_effect=deny),
                  mock.patch.object(modal_proxy, "ModalAccountPool", side_effect=deny)):
                os.environ.pop("MMC_PORT_BACKEND", None)
                os.environ.pop("MMC_ALLOW_LOCAL_LAPTOP", None)
                for mode in (None, "local", "invalid-mode"):
                    if mode is not None:
                        os.environ["MMC_PORT_BACKEND"] = mode
                    router = port_backends.BackendRouter(
                        local_runner=lambda *a, **k: (0, {}), qdir=qdir,
                        config={"modal": {"profiles": ["never"]}, "ssh": {"enabled": True}},
                    )
                    self.assertEqual(router.mode, "local")
                    self.assertEqual(router.remote_capacity(), 0)
                    self.assertIsNone(router.modal)
                    self.assertIsNone(router.ssh)
                    for kind in ("light", "build", "native", "stock"):
                        self.assertFalse(router.has_remote_spillover(kind))
                        for hint in (None, "modal", "ssh"):
                            self.assertIs(router.choose(kind, local_slots_free=False, preferred_backend=hint),
                                          router.local)
                    self.assertEqual(router.summary()["modal"], {"enabled": False, "observed": False})

                # Actual queue admission and status use the same default constructor, not an
                # injected mock executor. The harmless local job must pass without a remote pool.
                os.environ.pop("MMC_PORT_BACKEND", None)
                submitted = port_queue.submit_job(
                    [sys.executable, "-c", "print('local-only')"],
                    root=repo, qdir=qdir, lane="create", kind="build", crates=["create"], autostart=False,
                )
                port_queue.run_worker(qdir, idle_exit=0, max_cycles=80, poll_interval=0.02)
                results = {j["job_id"]: j for j in port_queue.poll_results(qdir=qdir)["jobs"]}
                self.assertEqual(results[submitted["job_id"]]["status"], "passed")
                self.assertEqual(results[submitted["job_id"]]["result"]["backend"], "local")
                self.assertEqual(port_queue.queue_status(qdir)["backends"]["mode"], "local")
                self.assertFalse((qdir / "modal-proxy").exists())

                # The local-only mode is not permission to run heavy work on a laptop.
                os.environ["MMC_HOST_ROLE"] = "laptop"
                for mode in (None, "local"):
                    if mode is None:
                        os.environ.pop("MMC_PORT_BACKEND", None)
                    else:
                        os.environ["MMC_PORT_BACKEND"] = mode
                    router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=qdir)
                    self.assertIs(router.choose("light", preferred_backend="modal"), router.local)
                    for kind in ("build", "native", "stock"):
                        with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                            router.choose(kind, preferred_backend="modal")
                        self.assertFalse(router.has_remote_spillover(kind))

                laptop_q = base / "laptop-q"
                heavy = port_queue.submit_job(
                    [sys.executable, "-c", "raise AssertionError('must not launch')"],
                    root=repo, qdir=laptop_q, lane="create", kind="build", crates=["create"], autostart=False,
                )
                light = port_queue.submit_job(
                    [sys.executable, "-c", "print('laptop-light-only')"],
                    root=repo, qdir=laptop_q, lane="create", kind="light", autostart=False,
                )
                port_queue.run_worker(laptop_q, idle_exit=0, max_cycles=30, poll_interval=0.02)
                jobs = {j["job_id"]: j for j in port_queue.poll_results(qdir=laptop_q)["jobs"]}
                self.assertEqual(jobs[heavy["job_id"]]["status"], "queued")
                self.assertEqual(jobs[light["job_id"]]["status"], "passed")
                self.assertFalse((laptop_q / "modal-proxy").exists())

                # The existing explicit direct local opt-in remains available to authorized
                # callers/test environments, and never changes the remote routing restriction.
                os.environ["MMC_ALLOW_LOCAL_LAPTOP"] = "1"
                self.assertIs(router.choose("build"), router.local)
                self.assertFalse(router.has_remote_spillover("build"))

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_backend_router_laptop_disabled_default_and_colab_spillover(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["_config_present"] = True
            cfg["allow_local_laptop"] = False
            cfg["prefer_local_on_colab"] = True
            cfg["modal"]["profiles"] = ["acct1", "acct2"]

            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "q", config=cfg)

            # 1. On laptop: light -> local; heavy -> Modal (never laptop).
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=True):
                self.assertEqual(router.choose("light", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=True).name, "modal")
                self.assertEqual(router.choose("native", local_slots_free=True).name, "modal")
                self.assertEqual(router.choose("stock", local_slots_free=True).name, "modal")

                # If all Modal accounts are exhausted and laptop is disabled -> fails closed cleanly.
                router.modal.pool.release_account("acct1", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
                router.modal.pool.release_account("acct2", kind="build", ok=False, elapsed_s=0.1, quota_error=True)
                with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                    router.choose("build", local_slots_free=True)

            # Reset accounts for Colab routing tests.
            router.modal.pool.reset_account("acct1")
            router.modal.pool.reset_account("acct2")

            # 2. On Colab: free local slots -> local first; when local slots full -> spill to Modal!
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(router.choose("light", local_slots_free=False).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("build", local_slots_free=False).name, "modal")
                self.assertEqual(router.choose("stock", local_slots_free=False).name, "modal")

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_port_queue_end_to_end_routes_heavy_jobs_to_modal_and_light_locally(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            repo = _make_git_repo(base)
            qdir = base / "q"
            cfg_path = base / "backends.json"
            cfg_path.write_text(json.dumps({
                "allow_local_laptop": False,
                "prefer_local_on_colab": False,
                "modal": {
                    "profiles": ["acct1", "acct2"],
                    "max_concurrency_per_account": 4,
                    "soft_spend_cap_usd_per_account": 30.0,
                    "repo_url": str(repo),
                },
            }), encoding="utf-8")

            dispatched_profiles = []

            def fake_invoke(self_pool, profile, payload, timeout_s):
                dispatched_profiles.append(profile)
                return modal_worker.execute_remote_job(
                    payload,
                    repo_mirror_dir=base / "mirror" / profile,
                    cargo_cache_dir=base / "cargo" / profile,
                    stock_assets_dir=base / "stock" / profile,
                )

            with (mock.patch.dict(os.environ, {"MMC_BACKENDS_CONFIG": str(cfg_path), "MMC_HOST_ROLE": "laptop"}),
                  mock.patch.object(modal_proxy.ModalAccountPool, "_default_invoke", new=fake_invoke)):
                sub_light = port_queue.submit_job(
                    [sys.executable, "-c", "print('local-light')"],
                    root=repo, qdir=qdir, lane="create", kind="light", autostart=False,
                )
                sub_heavy = port_queue.submit_job(
                    [sys.executable, "-c", "import json; print(json.dumps({'ran': 'remote'}))"],
                    root=repo, qdir=qdir, lane="create", kind="build", crates=["create"], autostart=False,
                )
                port_queue.run_worker(qdir, idle_exit=0, max_cycles=80, poll_interval=0.02)
                jobs = {j["job_id"]: j for j in port_queue.poll_results(qdir=qdir)["jobs"]}

            self.assertEqual(jobs[sub_light["job_id"]]["status"], "passed")
            self.assertEqual(jobs[sub_light["job_id"]]["result"]["backend"], "local")
            self.assertEqual(jobs[sub_heavy["job_id"]]["status"], "passed")
            self.assertEqual(jobs[sub_heavy["job_id"]]["result"]["backend"], "modal")
            self.assertEqual(jobs[sub_heavy["job_id"]]["result"]["parsed_json"], {"ran": "remote"})
            self.assertEqual(len(dispatched_profiles), 1)

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_zero_waste_routing_warm_cache_binpack_and_stale_lease_reap(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["_config_present"] = True
            cfg["modal"]["profiles"] = ["acct1", "acct2", "acct3"]
            cfg["modal"]["max_concurrency_per_account"] = 4
            cfg["modal"]["max_build_concurrency_per_account"] = 1

            # 1. On Colab steady-state: native stays free locally (never burns Modal on 1-2s warm checks).
            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "q1", config=cfg)
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(router.choose("native", local_slots_free=False).name, "local")
                self.assertEqual(router.choose("stock", local_slots_free=True).name, "local")
                self.assertEqual(router.choose("stock", local_slots_free=False).name, "modal")
                self.assertEqual(router.choose("build", local_slots_free=False).name, "modal")

            # 2. Expiring-credit burst mode (`modal_heavy_burst`): stock & build go directly to Modal
            #    while light & warm-native stay free on Colab, and auto-fallback to Colab when Modal caps out.
            burst_cfg = json.loads(json.dumps(cfg))
            burst_cfg["routing_policy"] = "modal_heavy_burst"
            burst_router = port_backends.BackendRouter(
                local_runner=lambda *a, **k: (0, {}), qdir=base / "q2", config=burst_cfg,
            )
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=False):
                self.assertEqual(burst_router.choose("light", local_slots_free=True).name, "local")
                self.assertEqual(burst_router.choose("native", local_slots_free=True).name, "local")
                self.assertEqual(burst_router.choose("build", local_slots_free=True).name, "modal")
                self.assertEqual(burst_router.choose("stock", local_slots_free=True).name, "modal")

            # 3. Warm-cache bin-packing for builds (drains acct1 first, max 1 concurrent build per account)
            #    vs parallel burst spread for stock.
            pool = burst_router.modal.pool
            b1 = pool.acquire_account(kind="build", crates=["create"])
            self.assertEqual(b1, "acct1")
            pool.release_account(b1, kind="build", ok=True, elapsed_s=30.0, crates=["create"])
            # Next build for a *different* crate STILL reuses acct1 (warm Cargo target volume) instead of cold-building on acct2!
            b2 = pool.acquire_account(kind="build", crates=["create-new-age"])
            self.assertEqual(b2, "acct1")
            # Concurrent build while acct1 is busy spills cleanly to acct2 (never conflicts on acct1's Cargo target!).
            b3 = pool.acquire_account(kind="build", crates=["create-new-age"])
            self.assertEqual(b3, "acct2")
            pool.release_account(b2, kind="build", ok=True, elapsed_s=15.0)
            pool.release_account(b3, kind="build", ok=True, elapsed_s=15.0)

            # Stock burst spreads across all 3 accounts in parallel.
            s_profiles = [pool.acquire_account(kind="stock") for _ in range(3)]
            self.assertEqual(s_profiles, ["acct1", "acct2", "acct3"])
            for p in s_profiles:
                pool.release_account(p, kind="stock", ok=True, elapsed_s=60.0)

            # 4. Dead-PID / expired lease is automatically reaped so a killed worker never wedges slots.
            with closing(modal_proxy.connect_proxy_db(pool.state_dir)) as conn:
                conn.execute(
                    "INSERT INTO modal_inflight_leases VALUES ('dead-lease', 'acct1', 'build', 99999999, 1.0, 2.0)"
                )
                conn.execute("UPDATE modal_accounts SET in_flight = 1 WHERE profile = 'acct1'")
            st = pool.status()
            acct1 = next(a for a in st["accounts"] if a["profile"] == "acct1")
            self.assertEqual(acct1["in_flight"], 0)
            self.assertEqual(acct1["build_in_flight"], 0)
            self.assertEqual(acct1["health"], "healthy")

            # 5. Read-only cache mode for concurrent stock containers isolates target dir and never writes to repo mirror.
            repo = _make_git_repo(base)
            mirror_dir = base / "ro-mirror"
            modal_worker.ensure_repo_mirror(mirror_dir, str(repo), subprocess.check_output(
                ["git", "rev-parse", "HEAD"], cwd=str(repo), text=True,
            ).strip())
            delta = port_delta.pack_delta(repo)
            resp = modal_worker.execute_remote_job(
                {
                    "cmd": [sys.executable, "-c", "import json, os; print(json.dumps({'td': os.environ['CARGO_TARGET_DIR']}))"],
                    "rel_cwd": ".", "kind": "stock", "crates": [], "env": {},
                    "timeout_s": 20, "repo_url": str(repo), "delta": delta,
                },
                repo_mirror_dir=mirror_dir,
                cargo_cache_dir=base / "ro-cargo",
                stock_assets_dir=base / "ro-stock",
                read_only_caches=True,
            )
            self.assertEqual(resp["exit_code"], 0, resp)
            self.assertNotIn(str(base / "ro-cargo"), resp["parsed_json"]["td"])

    @mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "auto"})
    def test_remote_env_isolation_cohort_staging_toml_normalize_and_dropped_receipts(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            # 1. Colab single-line pasted TOML normalizes into valid TOML.
            single_line = '[acct1] token_id = "ak-123456789" token_secret = "as-123456789" [acct2] token_id = "ak-abcdefghi" token_secret = "as-abcdefghi" active = true'
            norm = modal_proxy.normalize_modal_toml(single_line)
            self.assertIn("\n[acct2]\n", norm)
            self.assertIn("token_id =", norm)

            # 2. build_remote_env never lets caller PATH / HOME / JAVA_HOME / host paths overwrite container env.
            env = modal_worker.build_remote_env(
                {
                    "PATH": "/content/bad/bin",
                    "HOME": "/content/badhome",
                    "JAVA_HOME": r"C:\Program Files\Java\jdk-25",
                    "MMC_STOCK_GRADLE_HOME": "/content/mmc-public-pilot/inputs/stock-gradle-home",
                    "RUSTFLAGS": "-C target-cpu=native",
                    "MMC_PORT_CARGO_PROFILE": "dev-pack",
                },
                cargo_cache_dir=base / "cargo",
                stock_assets_dir=base / "stock",
            )
            self.assertNotEqual(env.get("PATH"), "/content/bad/bin")
            self.assertNotEqual(env.get("HOME"), "/content/badhome")
            self.assertNotEqual(env.get("JAVA_HOME"), r"C:\Program Files\Java\jdk-25")
            self.assertNotIn("MMC_STOCK_GRADLE_HOME", env)
            self.assertIn("-C target-cpu=native", env["RUSTFLAGS"])
            self.assertEqual(env["MMC_PORT_CARGO_PROFILE"], "dev-pack")

            # 3. Reviewed cohort plan + manifest under cache/ are staged into remote worktree & sub-cwd rebases cleanly.
            repo = _make_git_repo(base)
            (repo / "cache" / "demo").mkdir(parents=True)
            native_path = repo / "cache" / "demo" / "native.json"
            native_path.write_text(json.dumps({"cases": []}), encoding="utf-8")
            cohort_path = repo / "cache" / "demo" / "cohort.json"
            cohort_path.write_text(
                json.dumps({"version": 1, "tasks": [{"id": "n1", "kind": "native", "manifest": {"path": str(native_path)}}]}),
                encoding="utf-8",
            )
            (repo / "sub").mkdir()
            (repo / "sub" / "probe.py").write_text(
                "import json, pathlib, sys; "
                "assert pathlib.Path('../cache/demo/cohort.json').is_file(); "
                "assert pathlib.Path('../cache/demo/native.json').is_file(); "
                "print(json.dumps({'ok': True, 'argv': sys.argv[1:]}))\n",
                encoding="utf-8",
            )
            cfg = modal_proxy.default_backends_config(base / "none.toml")
            cfg["modal"]["profiles"] = ["acct1"]
            cfg["modal"]["repo_url"] = str(repo)

            def local_exec(profile, payload, timeout_s):
                return modal_worker.execute_remote_job(
                    payload,
                    repo_mirror_dir=base / "mirror",
                    cargo_cache_dir=base / "cargo2",
                    stock_assets_dir=base / "stock2",
                )

            pool = modal_proxy.ModalAccountPool(config=cfg, state_dir=base / "state", invoker=local_exec)
            rc, res = pool.dispatch_job(
                cmd=[sys.executable, str(repo / "sub" / "probe.py"), "--run-cohort", str(cohort_path)],
                checkout_root=repo,
                cwd=repo / "sub",
                kind="build",
                plan_path=str(cohort_path),
            )
            self.assertEqual(rc, 0, res)
            self.assertEqual(res["parsed_json"]["ok"], True)
            self.assertEqual(res["parsed_json"]["argv"][1], "../cache/demo/cohort.json")

            # 4. Dropped receipts due to aggregate byte budget are counted.
            rcpt_dir = repo / "run" / "importer-cohorts" / ("b" * 64)
            rcpt_dir.mkdir(parents=True)
            (rcpt_dir / "result.json").write_text("{" + (" " * 200) + "}", encoding="utf-8")
            (rcpt_dir / "state.json").write_text("{" + (" " * 200) + "}", encoding="utf-8")
            kept, dropped = port_delta.collect_receipts_with_stats(repo, max_total_bytes=250)
            self.assertEqual(len(kept), 1)
            self.assertEqual(dropped, 1)

            # 5. Laptop stays off heavy compute when Modal is configured even if temporarily at capacity.
            laptop_cfg = modal_proxy.default_backends_config(base / "none.toml")
            laptop_cfg["_config_present"] = False
            laptop_cfg["allow_local_laptop"] = False
            laptop_cfg["modal"]["profiles"] = ["acct1"]
            laptop_cfg["modal"]["max_build_concurrency_per_account"] = 1
            router = port_backends.BackendRouter(local_runner=lambda *a, **k: (0, {}), qdir=base / "lq", config=laptop_cfg)
            router.modal.pool.reserve_lease(kind="build")
            with mock.patch.object(modal_proxy, "is_laptop_host", return_value=True):
                with self.assertRaisesRegex(port_backends.BackendUnavailableError, "laptop heavy compute is disabled"):
                    router.choose("build", local_slots_free=True)


if __name__ == "__main__":
    unittest.main()
