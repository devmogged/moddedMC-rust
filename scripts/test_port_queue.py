import argparse
import concurrent.futures
import hashlib
import os
import json
import io
import shutil
import time
from contextlib import closing, redirect_stdout
from functools import wraps
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import port_queue


def _isolated_queue_git(test):
    @wraps(test)
    def isolated(self):
        # Import locally so unittest does not collect the packer's tests here.
        from test_port_fast_tooling import PackModTests

        def exercise(root):
            # Job subprocesses intentionally filter Git-specific variables.
            # Keep their home and temp paths disposable too, including when a
            # non-repository fixture asks Git to detect its working tree.
            home = root / "home"
            home.mkdir()
            with (mock.patch.dict(os.environ, {
                      "HOME": str(home), "USERPROFILE": str(home),
                      "XDG_CONFIG_HOME": str(home / ".config"),
                      "TMPDIR": str(root), "TMP": str(root), "TEMP": str(root),
                      "GIT_CEILING_DIRECTORIES": str(root),
                  }), mock.patch.object(tempfile, "tempdir", str(root))):
                test(self)

        PackModTests()._with_isolated_git_fixture(exercise)

    return isolated


def _git(cwd, *args):
    subprocess.run(
        ["git", *args], cwd=cwd, check=True,
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )


def _make_six_worktrees(base_dir):
    origin = base_dir / "repo-main"
    origin.mkdir()
    _git(origin, "init", "-b", "main")
    _git(origin, "config", "user.email", "test@example.com")
    _git(origin, "config", "user.name", "Test")
    (origin / "src.txt").write_text("base\n", encoding="utf-8")
    _git(origin, "add", "src.txt")
    _git(origin, "commit", "-m", "init")

    worktrees = []
    for i in range(6):
        wt = base_dir / f"wt-{i}"
        _git(origin, "worktree", "add", "-b", f"lane-{i}", str(wt), "main")
        (wt / "src.txt").write_text(f"worktree-{i}\n", encoding="utf-8")
        _git(wt, "add", "src.txt")
        _git(wt, "commit", "-m", f"commit-{i}")
        worktrees.append(wt)
    return origin, worktrees


class PortQueueV2Tests(unittest.TestCase):
    def test_fresh_wal_mode_is_serialized_across_processes_and_warm_connect_is_not(self):
        with tempfile.TemporaryDirectory(prefix="pq_wal_init_") as tmp:
            root = Path(tmp)
            qdir = port_queue.queue_dir(root / "queue")
            lock_path = qdir / port_queue._WAL_INIT_LOCK
            script = """
import json
from pathlib import Path
import sys

import port_queue

if sys.argv[3] == "blocked":
    port_queue._WAL_INIT_TIMEOUT_S = 0.1
Path(sys.argv[2]).write_text("ready")
try:
    conn = port_queue.connect(sys.argv[1])
except TimeoutError as exc:
    print(json.dumps({"error": str(exc)}))
else:
    try:
        print(json.dumps({
            "mode": conn.execute("PRAGMA journal_mode").fetchone()[0],
            "foreign_keys": conn.execute("PRAGMA foreign_keys").fetchone()[0],
            "busy_timeout": conn.execute("PRAGMA busy_timeout").fetchone()[0],
            "tables": [row[0] for row in conn.execute(
                "SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")],
        }))
    finally:
        conn.close()
"""
            children = []
            fd = None

            def hold_lock():
                lock = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
                try:
                    port_queue._try_lock(lock)
                except BaseException:
                    os.close(lock)
                    raise
                return lock

            def start(name):
                ready = root / f"{name}.ready"
                proc = subprocess.Popen(
                    [sys.executable, "-B", "-c", script, str(qdir), str(ready), name],
                    cwd=str(Path(port_queue.__file__).parent), stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                )
                children.append(proc)
                return proc, ready

            def finish(proc):
                out, err = proc.communicate(timeout=15)
                self.assertEqual(proc.returncode, 0, err)
                return json.loads(out)

            expected = dict(mode="wal", foreign_keys=1, busy_timeout=15000,
                            tables=["cohort_resources", "execution_launches", "executions", "submissions", "worker_version"])
            try:
                fd = hold_lock()
                # This real, separate process must fail explicitly on the
                # initialization deadline, not publish or silently use DELETE.
                blocked, _ = start("blocked")
                self.assertEqual(finish(blocked), {
                    "error": "queue WAL initialization lock did not become available",
                })
                fresh = [start(f"fresh-{i}") for i in range(6)]
                deadline = time.monotonic() + 10
                while not all(ready.exists() for _, ready in fresh) and time.monotonic() < deadline:
                    time.sleep(0.025)
                self.assertTrue(all(ready.exists() for _, ready in fresh))
                self.assertTrue(all(proc.poll() is None for proc, _ in fresh))
                os.close(fd)
                fd = None
                for proc, _ in fresh:
                    self.assertEqual(finish(proc), expected)
                # The durable WAL mode is established. Even an occupied
                # initialization lock must not serialize ordinary connections.
                fd = hold_lock()
                warm, _ = start("warm")
                self.assertEqual(finish(warm), expected)
            finally:
                if fd is not None:
                    os.close(fd)
                for proc in children:
                    if proc.poll() is None:
                        proc.kill()
                        proc.communicate(timeout=5)
                    else:
                        proc.stdout.close()
                        proc.stderr.close()

    @_isolated_queue_git
    def test_six_simultaneous_worktree_producers_share_one_scheduler(self):
        with tempfile.TemporaryDirectory(prefix="pq_6wt_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            qdir = tmp_path / "shared-queue"

            def _submit_from_wt(idx):
                wt = worktrees[idx]
                sub_dir = wt / "sub"
                sub_dir.mkdir(exist_ok=True)
                env = dict(os.environ)
                env["MMC_PORT_QUEUE_DIR"] = str(qdir)
                env["MMC_TEST_MARKER"] = f"marker-{idx}"
                script = (
                    "import json, os, time; "
                    "time.sleep(0.15); "
                    "print(json.dumps({'cwd': os.getcwd(), 'marker': os.environ.get('MMC_TEST_MARKER'), 'src': open('../src.txt').read().strip()}))"
                )
                return port_queue.submit_job(
                    [sys.executable, "-c", script],
                    qdir=None, lane=f"agent-{idx}", root=str(wt), cwd=str(sub_dir),
                    kind="light", env=env, autostart=False,
                )

            def wait_for_exit():
                deadline = time.monotonic() + 10
                while port_queue._worker_alive(qdir) is not None and time.monotonic() < deadline:
                    time.sleep(0.05)
                self.assertIsNone(port_queue._worker_alive(qdir))

            with mock.patch.dict(os.environ, {"MMC_PORT_QUEUE_DIR": str(qdir)}):
                with concurrent.futures.ThreadPoolExecutor(max_workers=6) as ex:
                    submissions = list(ex.map(_submit_from_wt, range(6)))

                self.assertTrue((qdir / "queue.db").exists())
                for wt in worktrees:
                    self.assertFalse((wt / "run" / "port-queue" / "queue.db").exists())
                self.assertEqual(len({s["exec_id"] for s in submissions}), 6)

                with concurrent.futures.ThreadPoolExecutor(max_workers=6) as ex:
                    pids = list(ex.map(lambda _: port_queue.ensure_worker(qdir=qdir, idle_exit=2), range(6)))
                unique_pids = {p for p in pids if p is not None}
                self.assertEqual(len(unique_pids), 1, f"expected 1 singleton worker PID, got {pids}")

                sub_ids = [s["job_id"] for s in submissions]
                wait_out = port_queue.wait_for_jobs(qdir=qdir, job_ids=sub_ids, timeout=20)
                self.assertTrue(wait_out["ok"], wait_out)
                results = wait_out["jobs"]
                self.assertEqual(len(results), 6)
                by_lane = {r["lane"]: r for r in results}
                for idx in range(6):
                    r = by_lane[f"agent-{idx}"]
                    self.assertEqual(r["status"], "passed")
                    parsed = r["result"]["parsed_json"]
                    self.assertEqual(Path(parsed["cwd"]).resolve(), (worktrees[idx] / "sub").resolve())
                    self.assertEqual(parsed["marker"], f"marker-{idx}")
                    self.assertEqual(parsed["src"], f"worktree-{idx}")

                wait_for_exit()

    @_isolated_queue_git
    def test_qualification_is_atomic_pinned_and_blocks_stock_after_failure(self):
        import importer_cohort as cohort
        from types import SimpleNamespace

        # Exercise only the local transaction/blocking state machine. Neither
        # queue_status nor run_worker should inspect desktop/cloud routing
        # configuration, and blocked prerequisites must never choose a route.
        router = SimpleNamespace(
            mode="local",
            remote_capacity=mock.Mock(return_value=0),
            summary=mock.Mock(return_value={}),
            choose=mock.Mock(side_effect=AssertionError("blocked qualification must not route work")),
        )
        self.enterContext(mock.patch("port_backends.BackendRouter", return_value=router))
        execute = self.enterContext(mock.patch.object(
            port_queue, "_execute_job",
            side_effect=AssertionError("blocked qualification must not execute work"),
        ))

        self.enterContext(mock.patch("port_stock_inputs.has_auto_recovery_config", return_value=False))
        recovery = self.enterContext(mock.patch(
            "port_stock_inputs.auto_recover_from_env",
            side_effect=AssertionError("isolated qualification must not recover stock assets"),
        ))
        worker = self.enterContext(mock.patch.object(
            port_queue, "ensure_worker",
            side_effect=AssertionError("isolated qualification must not start a worker"),
        ))

        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            root = base / "repo"
            scripts = root / "scripts"
            scripts.mkdir(parents=True)
            for path in Path(port_queue.__file__).parent.glob("*.py"):
                if not path.name.startswith("test_"):
                    shutil.copyfile(path, scripts / path.name)
            _git(root, "init")
            _git(root, "add", ".")
            _git(root, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-m", "init")
            revision = port_queue._git_head(root)

            def pin(name, data):
                path = base / name
                path.write_bytes(json.dumps(data).encode())
                return str(path), hashlib.sha256(path.read_bytes()).hexdigest()

            kit = dict(server=dict(sha256="a" * 64), bot=dict(sha256="b" * 64),
                       packages={"demo.mmc": "c" * 64}, asset_jars=[], mods_directory=str(base))
            manifest, sha = pin("manifest", dict(kit, version=3, profile="importer", python_sha256="d" * 64,
                                                 revision=revision, cases=[dict(name="case", seed=4, port=3100)]))
            native = dict(kind="native", id="n", after=[], jobs=1, python=sys.executable,
                          manifest=dict(path=manifest, sha256=sha))
            stock = dict(kind="stock", id="s", after=[], scenario="case", port=3200, kit=kit, harness={},
                         rigs=False, rig=dict(gradle_home=str(base / "worker-home")))
            plan = dict(version=1, revision=revision, tasks=[stock])
            args = argparse.Namespace(root=root, queue_dir=base / "queue", lane="demo", crates="demo",
                                      native=pin("native", dict(plan, tasks=[native])), stock=pin("stock", plan),
                                      no_start=True, after=[])
            def qualify(**changes):
                return port_queue.qualify(argparse.Namespace(**{**vars(args), **changes}))

            with self.assertRaisesRegex(ValueError, "unreviewed"):
                qualify(stock=(args.stock[0], "0" * 64))
            with self.assertRaisesRegex(ValueError, "only stock"):
                qualify(stock=args.native)
            with self.assertRaisesRegex(ValueError, "same checkout revision"):
                qualify(stock=pin("old", dict(plan, revision="0" * 40)))
            changed = dict(stock, kit=dict(kit, packages={"demo.mmc": "e" * 64}))
            with self.assertRaisesRegex(ValueError, "conflicting qualification pin for demo.mmc"):
                qualify(stock=pin("other", dict(plan, tasks=[changed])))
            with self.assertRaisesRegex(ValueError, "stock wrapper is missing"):
                qualify()
            self.assertFalse(args.queue_dir.exists())
            self.enterContext(mock.patch("port_stock_inputs.verify_worker"))
            (root / "dirty").touch()
            with self.assertRaisesRegex(ValueError, "dirty"):
                qualify()
            (root / "dirty").unlink()
            other = port_queue.submit_job(**port_queue.cohort_submission(root, *args.stock),
                                          root=root, qdir=args.queue_dir, autostart=False)
            with self.assertRaisesRegex(ValueError, "stock already submitted"):
                qualify()
            with closing(port_queue.connect(args.queue_dir)) as conn:
                self.assertEqual(conn.execute("SELECT COUNT(*) FROM submissions").fetchone()[0], 1)
            port_queue.cancel_jobs(qdir=args.queue_dir, job_ids=[other["job_id"]])
            tickets = qualify()["tickets"]
            with closing(port_queue.connect(args.queue_dir)) as conn:
                deps = {r[0]: json.loads(r[1]) for r in conn.execute("SELECT sub_id,after_sub_ids_json FROM submissions")}
                self.assertEqual(deps[tickets["native"]], [tickets["strict"]])
                self.assertEqual(deps[tickets["stock"]], [tickets["native"]])
            status = port_queue.queue_status(args.queue_dir)
            self.assertEqual(status["last_two_hours"]["with_prerequisites"], 2)
            self.assertEqual(status["recent_checkouts"][0]["status"], "current")
            port_queue.cancel_jobs(qdir=args.queue_dir, job_ids=[tickets["strict"]])
            port_queue.run_worker(args.queue_dir, idle_exit=0, poll_interval=0.01, max_cycles=100)
            jobs = {r["job_id"]: r["status"] for r in port_queue.poll_results(qdir=args.queue_dir)["jobs"]}
            self.assertEqual([jobs[tickets[s]] for s in ("native", "stock")], ["blocked", "blocked"])
            with closing(port_queue.connect(args.queue_dir)) as conn:
                self.assertEqual(port_queue._worker_version(conn, os.getpid())["status"], "current")
                self.assertEqual(port_queue._worker_version(conn, -1)["status"], "unknown")
                conn.execute("UPDATE worker_version SET digest='old'")
                self.assertEqual(port_queue._worker_version(conn, os.getpid())["status"], "different")

            chain = qualify(crates=None)["tickets"]
            with closing(port_queue.connect(args.queue_dir)) as conn:
                ready, = port_queue._fail_blocked_and_list_ready(conn)
                self.assertEqual(ready["kind"], "native")
                conn.execute("UPDATE executions SET status='passed' WHERE exec_id=?", (ready["exec_id"],))
                ready, = port_queue._fail_blocked_and_list_ready(conn)
                self.assertEqual(ready["kind"], "stock")
            port_queue.cancel_jobs(qdir=args.queue_dir, job_ids=[chain["stock"]])
            row = dict(checkout_root=root, git_head=revision, plan_path=args.stock[0], plan_sha256=args.stock[1])
            folder = root / "run/importer-cohorts" / cohort.digest_obj(plan)
            folder.mkdir(parents=True)
            (folder / "plan.json").write_text(json.dumps(plan))
            report = dict(status="passed", steps=2, total_steps=3)
            results = dict(status="passed", tasks=dict(s=dict(status="passed", report=report)))
            (folder / "result.json").write_text(json.dumps(results))
            with self.assertRaisesRegex(ValueError, "Incomplete stock"):
                port_queue._gameplay_evidence(row)
            report["steps"] = 3
            (folder / "result.json").write_text(json.dumps(results))
            self.assertEqual(port_queue._gameplay_evidence(row)["cases"], [dict(kind="stock", name="case", steps=3)])
            recovery.assert_not_called()
            worker.assert_not_called()
            router.summary.assert_called_once_with()
            router.remote_capacity.assert_called_once_with()
            router.choose.assert_not_called()
            execute.assert_not_called()

    @_isolated_queue_git
    def test_qualification_rejects_semantic_pending_claims_without_partial_submit(self):
        import importer_cohort as cohort

        self.enterContext(mock.patch("port_stock_inputs.has_auto_recovery_config", return_value=False))
        recovery = self.enterContext(mock.patch(
            "port_stock_inputs.auto_recover_from_env",
            side_effect=AssertionError("isolated qualification must not recover stock assets"),
        ))
        worker = self.enterContext(mock.patch.object(
            port_queue, "ensure_worker",
            side_effect=AssertionError("isolated qualification must not start a worker"),
        ))

        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory).resolve()
            root = base / "repo"
            scripts = root / "scripts"
            scripts.mkdir(parents=True)
            for path in Path(port_queue.__file__).parent.glob("*.py"):
                if not path.name.startswith("test_"):
                    shutil.copyfile(path, scripts / path.name)
            (root / ".gitignore").write_text("run/\n")
            _git(root, "init")
            _git(root, "add", ".")
            _git(root, "-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-m", "init")
            revision = port_queue._git_head(root)
            qdir = base / "queue"

            def pin(name, data, *, pretty=False):
                path = base / name
                path.write_bytes(json.dumps(data, sort_keys=pretty, indent=2 if pretty else None).encode())
                return str(path), hashlib.sha256(path.read_bytes()).hexdigest()

            kit = dict(server=dict(sha256="a" * 64), bot=dict(sha256="b" * 64),
                       packages={"demo.mmc": "c" * 64}, asset_jars=[], mods_directory=str(base))
            manifest = dict(kit, version=3, profile="importer", python_sha256="d" * 64,
                            revision=revision, cases=[dict(name="case", seed=4, port=3100)])

            def native_task(name, manifest_pin):
                path, sha = manifest_pin
                return dict(kind="native", id=name, after=[], jobs=1, python=sys.executable,
                            manifest=dict(path=path, sha256=sha))

            def stock_task(scene, port):
                return dict(kind="stock", id="s", after=[], scenario=scene, port=port,
                            kit=kit, harness={}, rigs=False,
                            rig=dict(gradle_home=str(base / "worker-home")))

            def plan(task):
                return dict(version=1, revision=revision, tasks=[task])

            native = plan(native_task("n", pin("manifest", manifest, pretty=True)))
            old_native = plan(native_task("old", pin("old-manifest", manifest)))
            stock = plan(stock_task("case", 3200))
            args = argparse.Namespace(root=root, queue_dir=qdir, lane="demo", crates="demo",
                                      native=pin("native", native), stock=pin("stock", stock, pretty=True),
                                      no_start=True, after=[])

            def enqueue(pinned):
                return port_queue.submit_job(**port_queue.cohort_submission(root, *pinned),
                                             root=root, qdir=qdir, autostart=False)

            def set_status(ticket, status):
                with closing(port_queue.connect(qdir)) as conn:
                    conn.execute("UPDATE executions SET status=? WHERE exec_id=?", (status, ticket["exec_id"]))

            def counts():
                with closing(port_queue.connect(qdir)) as conn:
                    return (conn.execute("SELECT COUNT(*) FROM executions").fetchone()[0],
                            conn.execute("SELECT COUNT(*) FROM submissions").fetchone()[0])

            # This fixture verifies admission only; the preceding owner's
            # separate control tests the actual missing-worker gate.
            self.enterContext(mock.patch("port_stock_inputs.verify_worker"))

            # The same reviewed plan has distinct raw pins but one exclusive
            # cohort claim. Legacy running and unresolved rows also reserve it.
            old_stock_pin = pin("old-stock", stock)
            self.assertNotEqual(old_stock_pin[1], args.stock[1])
            self.assertEqual(cohort.digest_obj(cohort.read_json(Path(old_stock_pin[0]))),
                             cohort.digest_obj(cohort.read_json(Path(args.stock[0]))))
            old_stock = enqueue(old_stock_pin)
            for status in ("queued", "running", "unconfirmed"):
                with self.subTest(pending=status):
                    set_status(old_stock, status)
                    before = counts()
                    with self.assertRaisesRegex(ValueError, "stock already submitted"):
                        port_queue.qualify(args)
                    self.assertEqual(counts(), before)
            set_status(old_stock, "cancelled")

            # Distinct cohort wrappers may still claim the same semantic
            # Native manifest after normalizing its reviewed JSON bytes.
            self.assertNotEqual(cohort.digest_obj(native), cohort.digest_obj(old_native))
            new_manifest = native["tasks"][0]["manifest"]
            old_manifest = old_native["tasks"][0]["manifest"]
            self.assertNotEqual(new_manifest["sha256"], old_manifest["sha256"])
            self.assertEqual(cohort.digest_obj(cohort.read_json(Path(new_manifest["path"]), new_manifest["sha256"])),
                             cohort.digest_obj(cohort.read_json(Path(old_manifest["path"]), old_manifest["sha256"])))
            old_native_pin = pin("old-native", old_native)
            old_native = enqueue(old_native_pin)
            before = counts()
            with self.assertRaisesRegex(ValueError, "native already submitted.*native"):
                port_queue.qualify(args)
            self.assertEqual(counts(), before)
            set_status(old_native, "cancelled")

            # Independent still-pending cohorts do not prevent admission,
            # but an unreadable exact pending plan cannot prove independence.
            other = pin("other", plan(stock_task("different", 3400)))
            independent = enqueue(other)
            before = counts()
            Path(other[0]).write_bytes(b"changed pending raw bytes")
            with self.assertRaisesRegex(ValueError, "cannot verify pending cohort"):
                port_queue.qualify(args)
            self.assertEqual(counts(), before)
            self.assertEqual(pin("other", plan(stock_task("different", 3400))), other)
            for limit in ("_MAX_PENDING_CLAIM_INPUTS", "_MAX_PENDING_COHORTS"):
                with mock.patch.object(port_queue, limit, 0):
                    with self.assertRaisesRegex(ValueError, "pending cohort scan exceeds"):
                        port_queue.qualify(args)
                self.assertEqual(counts(), before)

            # Existing claim paths remain a separate, earlier admission gate.
            claim = root / "run/native-batches" / cohort.digest_obj(manifest)
            claim.mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "Native batch already claimed"):
                port_queue.qualify(args)
            self.assertEqual(counts(), before)
            claim.rmdir()

            # Plan metadata alone on an ordinary job is not a cohort claim.
            port_queue.submit_job([sys.executable, "-c", "pass", "--run-cohort", "port_batch.py"],
                                  root=root, qdir=qdir, autostart=False,
                                  plan_path=args.stock[0], plan_sha256=args.stock[1],
                                  resources=("[]", 0, 0, 0))
            before = counts()
            tickets = port_queue.qualify(args)["tickets"]
            worker.assert_not_called()
            self.assertEqual(set(tickets), {"strict", "native", "stock"})
            self.assertEqual(counts(), (before[0] + 3, before[1] + 3))
            with closing(port_queue.connect(qdir)) as conn:
                deps = {r[0]: json.loads(r[1]) for r in conn.execute("SELECT sub_id,after_sub_ids_json FROM submissions")}
                self.assertEqual(deps[tickets["native"]], [tickets["strict"]])
                self.assertEqual(deps[tickets["stock"]], [tickets["native"]])
                self.assertEqual(conn.execute("SELECT status FROM executions WHERE exec_id=?",
                                              (independent["exec_id"],)).fetchone()[0], "queued")

            # Reverse enqueue order: once the strict/native/stock chain is
            # committed, a documented direct cohort cannot claim it ahead
            # of its prerequisites, even through a different raw review pin.
            before = counts()
            for duplicate_pin, claim_kind in ((old_stock_pin, "cohort"), (old_native_pin, "native")):
                with self.subTest(reverse=claim_kind):
                    with self.assertRaisesRegex(ValueError, "cohort already submitted.*" + claim_kind):
                        enqueue(duplicate_pin)
                    self.assertEqual(counts(), before)

            # Exact ordinary subscriber deduplication still selects the same
            # execution. A fenced exact fingerprint also joins even with
            # deduplicate=False, rather than creating a competing claim.
            joined = enqueue(other)
            self.assertEqual(joined["exec_id"], independent["exec_id"])
            self.assertTrue(joined["deduplicated"])
            self.assertEqual(counts(), (before[0], before[1] + 1))
            set_status(independent, "unconfirmed")
            joined = port_queue.submit_job(**port_queue.cohort_submission(root, *other),
                                           root=root, qdir=qdir, autostart=False, deduplicate=False)
            self.assertEqual(joined["exec_id"], independent["exec_id"])
            self.assertEqual(joined["status"], "unconfirmed")
            self.assertEqual(counts(), (before[0], before[1] + 2))

            # An unrelated direct admission can still wait alongside the chain.
            another = enqueue(pin("another", plan(stock_task("unrelated", 3600))))
            self.assertEqual(another["status"], "queued")
            self.assertEqual(counts(), (before[0] + 1, before[1] + 3))
            recovery.assert_not_called()
            worker.assert_not_called()

    @_isolated_queue_git
    def test_prior_diagnosis_requires_different_claim_on_same_runner_case_and_checkout(self):
        with tempfile.TemporaryDirectory() as directory:
            def diagnosis(key, kind="native", case="furnace"):
                return dict(plan=key * 64, details=[dict(status="failed", case=case, kind=kind)])

            root = str(Path(directory).resolve())
            with closing(port_queue.connect(root)) as conn:
                for i, diag in enumerate([diagnosis("a"), diagnosis("b", "stock"), diagnosis("c", case="mill"),
                                          diagnosis("d"), diagnosis("e"), diagnosis("f")]):
                    ticket = port_queue.submit_job([sys.executable, "-c", str(i)], root=root, qdir=root,
                                                   plan_sha256=str(i) * 64, autostart=False)
                    conn.execute("UPDATE executions SET status='failed',finished_at=?,result_json=?,checkout_root=? "
                                 "WHERE exec_id=?", (i, json.dumps(dict(diagnosis=diag)),
                                                       "elsewhere" if i == 4 else root, ticket["exec_id"]))
            row = dict(checkout_root=root, started_at=4.5)
            self.assertEqual(port_queue._prior_failure(root, row, diagnosis("d")), "a" * 64)

    @_isolated_queue_git
    def test_real_cohort_dispatch_diagnoses_failure_and_rejects_changed_plan(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            scripts = root / "scripts"
            scripts.mkdir()
            for path in Path(port_queue.__file__).parent.glob("*.py"):
                if not path.name.startswith("test_"):
                    shutil.copyfile(path, scripts / path.name)
            _git(root, "init")
            qdir = root / "q"
            plan = root / "plan.json"
            data = dict(version=1, revision="1" * 40, tasks=[
                dict(kind="check", package="absent", id="compile", after=[])])
            plan.write_text(json.dumps(data))
            def submit():
                out = io.StringIO()
                with redirect_stdout(out):
                    port_queue.main(["submit", "--root", str(root), "--queue-dir", str(qdir),
                                     "--cohort", "plan.json", "--no-start"])
                return json.loads(out.getvalue())
            def finish(ticket):
                port_queue.run_worker(qdir, idle_exit=0, poll_interval=0.01, max_cycles=150)
                return port_queue.poll_results(qdir=qdir, job_ids=[ticket["job_id"]])["jobs"][0]

            ticket = submit()
            self.assertEqual(ticket["kind"], "build")
            result = finish(ticket)
            self.assertEqual(result["status"], "failed", result)
            self.assertIn("diagnosis", result["result"], result)
            self.assertEqual(result["result"]["diagnosis"]["details"][0]["task"], "compile")
            ticket = submit()
            data["revision"] = "2" * 40
            plan.write_text(json.dumps(data))
            refused = finish(ticket)
            self.assertIn("unreviewed or changed plan", refused["result"]["stderr_tail"])
            self.assertNotIn("diagnosis", refused["result"])
            self.assertEqual(len(list((root / "run/importer-cohorts").iterdir())), 1)

    @_isolated_queue_git
    def test_stock_plan_reserves_all_ports_and_only_available_slots(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            plan = root / "plan.json"
            plan.write_text(json.dumps(dict(version=1, revision="1" * 40, tasks=[
                dict(kind="stock", scenario=name, port=port, kit={}, harness={}, rigs=False,
                     rig={}, id=name, after=[]) for name, port in (("one", 3000), ("two", 3010))])))
            job = port_queue.cohort_submission(root, plan)
            self.assertEqual(job["kind"], "stock")
            port_queue.submit_job(**job, root=root, qdir=root, autostart=False)
            conn = port_queue.connect(root)
            try:
                row, = port_queue._fail_blocked_and_list_ready(conn)
                cap = dict(cpus=8, ram_mib=50000, disk_mib=100000)
                full = port_queue._reservation(row, cap, 4, 8, 2)
                self.assertEqual(full["ports"], {3000, 3001, 3010, 3011})
                self.assertEqual((full["cpu"], full["stock_slot"]), (6, 2))
                self.assertEqual(port_queue._reservation(row, cap, 4, 3, 1)["stock_slot"], 1)
            finally:
                conn.close()

    @_isolated_queue_git
    def test_cancelled_prerequisite_does_not_pass_via_another_lane(self):
        with tempfile.TemporaryDirectory() as directory:
            def submit(name, after=()):
                return port_queue.submit_job([sys.executable, "-c", "print('ok')"], lane=name,
                                             qdir=directory, root=directory, after=after, autostart=False)
            a, b = submit("a"), submit("b")
            self.assertEqual(a["exec_id"], b["exec_id"])
            left, right = submit("a", [a["job_id"]]), submit("b", [b["job_id"]])
            port_queue.cancel_jobs(qdir=directory, job_ids=[a["job_id"]])
            port_queue.run_worker(directory, idle_exit=0.2, poll_interval=0.02, max_cycles=50)
            jobs = {r["job_id"]: r["status"] for r in port_queue.poll_results(qdir=directory)["jobs"]}
            self.assertEqual(jobs[left["job_id"]], "blocked")
            self.assertEqual(jobs[right["job_id"]], "passed")

    @_isolated_queue_git
    def test_queue_window_clips_active_jobs_and_counts_shared_execution_once(self):
        with tempfile.TemporaryDirectory() as directory:
            def submit(program):
                return port_queue.submit_job([sys.executable, "-c", program], qdir=directory,
                                             root=directory, autostart=False)["exec_id"]
            first = submit("pass")
            self.assertEqual(first, submit("pass"))
            second = submit("exit(1)")
            third = submit("print(3)")
            conn = port_queue.connect(directory)
            try:
                conn.executemany("UPDATE executions SET created_at=?, started_at=?, finished_at=?, "
                                 "status=? WHERE exec_id=?", [(0, 5, 16, "passed", first),
                                 (17, 19, 26, "failed", second), (21, 23, None, "running", third)])
                report = port_queue.queue_window(conn, now=30, seconds=20)
                self.assertEqual(report["wall_s"], dict(empty=1, waiting_only=2, single=14, parallel=3, unconfirmed=0))
                self.assertEqual(report["failed_execution_s"], 7)
                fresh = port_queue.queue_window(conn, now=30, seconds=90)
                self.assertEqual(fresh["unobserved_s"], 60)
                self.assertEqual(fresh["wall_s"]["empty"], 1)
            finally:
                conn.close()

    @_isolated_queue_git
    def test_changed_worktree_cannot_verify_a_later_edit(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "repo"
            root.mkdir()
            _git(root, "init")
            source = root / "new" / "lib.rs"
            source.parent.mkdir()
            source.write_text("first")
            ticket = port_queue.submit_job([sys.executable, "-B", "mmc_port.py", "verify", "--fast"],
                                           root=root, qdir=directory, autostart=False)
            source.write_text("second")
            port_queue.run_worker(directory, idle_exit=0, max_cycles=10, poll_interval=0.02)
            job, = port_queue.poll_results(qdir=directory, job_ids=[ticket["job_id"]])["jobs"]
            self.assertIn("checkout changed before verification", job["result"]["error"])

    @_isolated_queue_git
    def test_input_change_invalidates_dedup(self):
        with tempfile.TemporaryDirectory(prefix="pq_inp_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            wt = worktrees[0]
            qdir = tmp_path / "q"

            cmd = [sys.executable, "-c", "print('ok')"]
            s1 = port_queue.submit_job(cmd, qdir=qdir, lane="l1", root=str(wt), kind="light", autostart=False)
            (wt / "src.txt").write_text("modified-dirty-content\n", encoding="utf-8")
            s2 = port_queue.submit_job(cmd, qdir=qdir, lane="l1", root=str(wt), kind="light", autostart=False)

            self.assertNotEqual(s1["input_sig"], s2["input_sig"])
            self.assertNotEqual(s1["exec_id"], s2["exec_id"])
            self.assertFalse(s2["deduplicated"])


    @_isolated_queue_git
    def test_tracked_gitlink_changes_invalidate_queue_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "repo"
            root.mkdir()
            _git(root, "init")
            _git(root, "config", "user.email", "test@example.com")
            _git(root, "config", "user.name", "Test")
            child = root / "engine" / "pumpkin"
            child.mkdir(parents=True)
            _git(child, "init")
            _git(child, "config", "user.email", "test@example.com")
            _git(child, "config", "user.name", "Test")

            def head(repo):
                return subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo,
                                      check=True, capture_output=True, text=True).stdout.strip()

            def status(repo):
                return subprocess.run(["git", "status", "--porcelain=v1", "-z",
                                       "--untracked-files=all", "--ignore-submodules=none"],
                                      cwd=repo, check=True, capture_output=True).stdout

            source = child / "lib.rs"
            revisions = []
            for value in ("first", "second", "third"):
                source.write_text(value, encoding="utf-8")
                _git(child, "add", "lib.rs")
                _git(child, "commit", "-m", value)
                revisions.append(head(child))
            (root / ".gitmodules").write_text(
                '[submodule "engine/pumpkin"]\n\tpath = engine/pumpkin\n\turl = ./engine/pumpkin\n',
                encoding="utf-8")
            _git(root, "add", ".gitmodules")
            _git(root, "update-index", "--add", "--cacheinfo",
                 f"160000,{revisions[0]},engine/pumpkin")
            _git(root, "commit", "-m", "local gitlink")
            parent_head = head(root)
            _git(child, "checkout", "--detach", revisions[0])
            clean = port_queue._worktree_identity(root)
            self.assertEqual(clean, port_queue._worktree_identity(root))
            _git(child, "checkout", "--detach", revisions[1])
            first_status = status(root)
            qdir = base / "queue"
            cmd = [sys.executable, "-c", "print('not launched')"]
            first = port_queue.submit_job(cmd, root=root, qdir=qdir, autostart=False)
            verify = port_queue.submit_job([sys.executable, "-B", "mmc_port.py", "verify", "--fast"],
                                           root=root, qdir=qdir, autostart=False)
            _git(child, "checkout", "--detach", revisions[2])
            self.assertEqual(head(root), parent_head)
            self.assertEqual(status(root), first_status)
            second = port_queue.submit_job(cmd, root=root, qdir=qdir, autostart=False)
            self.assertNotEqual(first["input_sig"], second["input_sig"])
            self.assertNotEqual(first["exec_id"], second["exec_id"])
            port_queue.cancel_jobs(qdir=qdir, job_ids=[first["job_id"], second["job_id"]])
            port_queue.run_worker(qdir, idle_exit=0, max_cycles=10, poll_interval=0.02)
            job, = port_queue.poll_results(qdir=qdir, job_ids=[verify["job_id"]])["jobs"]
            self.assertIn("checkout changed before verification", job["result"]["error"])

            source.write_text("dirty-one", encoding="utf-8")
            dirty_status = status(root)
            dirty = port_queue._worktree_identity(root)
            source.write_text("dirty-two", encoding="utf-8")
            self.assertEqual(status(root), dirty_status)
            self.assertNotEqual(dirty, port_queue._worktree_identity(root))
            before = port_queue._worktree_identity(root)
            detached = base / "detached-child"
            shutil.move(str(child), str(detached))
            child.mkdir()
            try:
                missing = port_queue._worktree_identity(root)
                self.assertNotEqual(before, missing)
                self.assertEqual(missing, port_queue._worktree_identity(root))
                (child / "unexpected.txt").write_text("not a Git checkout", encoding="utf-8")
                with self.assertRaises(port_queue.GitIdentityError):
                    port_queue._worktree_identity(root)
            finally:
                shutil.rmtree(child)
                shutil.move(str(detached), str(child))

            # A nested Gitlink can have the same collapsed status at both
            # outer levels while its checked-out revision changes again.
            nested = child / "nested"
            nested.mkdir()
            _git(nested, "init")
            _git(nested, "config", "user.email", "test@example.com")
            _git(nested, "config", "user.name", "Test")
            nested_revisions = []
            for value in ("first", "second", "third"):
                (nested / "input.rs").write_text(value, encoding="utf-8")
                _git(nested, "add", "input.rs")
                _git(nested, "commit", "-m", value)
                nested_revisions.append(head(nested))
            (child / ".gitmodules").write_text(
                '[submodule "nested"]\n\tpath = nested\n\turl = ./nested\n', encoding="utf-8")
            _git(child, "add", ".gitmodules")
            _git(child, "update-index", "--add", "--cacheinfo",
                 f"160000,{nested_revisions[0]},nested")
            _git(child, "commit", "-m", "nested local gitlink")
            _git(nested, "checkout", "--detach", nested_revisions[1])
            before = port_queue._worktree_identity(root)
            parent_status, child_status = status(root), status(child)
            _git(nested, "checkout", "--detach", nested_revisions[2])
            self.assertEqual(status(root), parent_status)
            self.assertEqual(status(child), child_status)
            self.assertNotEqual(before, port_queue._worktree_identity(root))

    @_isolated_queue_git
    def test_failed_real_git_status_cannot_submit_or_pass_verification(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            root = base / "repo"
            root.mkdir()
            _git(root, "init")
            _git(root, "config", "user.email", "test@example.com")
            _git(root, "config", "user.name", "Test")
            (root / "source.rs").write_text("base", encoding="utf-8")
            _git(root, "add", "source.rs")
            _git(root, "commit", "-m", "base")
            qdir = base / "queue"
            cmd = [sys.executable, "-B", "mmc_port.py", "verify", "--fast"]
            real_run = subprocess.run

            for failure in ("nonzero", "timeout"):
                def failed_status(cmd, **kwargs):
                    if "status" in cmd:
                        if failure == "timeout":
                            raise subprocess.TimeoutExpired(cmd, 10)
                        return subprocess.CompletedProcess(cmd, 128, b"", b"status failed")
                    return real_run(cmd, **kwargs)

                with (self.subTest(failure=failure),
                      mock.patch.object(port_queue.subprocess, "run", side_effect=failed_status),
                      self.assertRaisesRegex(port_queue.GitIdentityError, "status")):
                    port_queue.submit_job(cmd, root=root, qdir=qdir, autostart=False)
                self.assertFalse((qdir / "queue.db").exists())
            ticket = port_queue.submit_job(cmd, root=root, qdir=qdir, autostart=False)
            conn = port_queue.connect(qdir)
            try:
                row = conn.execute("SELECT * FROM executions WHERE exec_id=?",
                                   (ticket["exec_id"],)).fetchone()
                row = port_queue._claim_execution(conn, row, None, os.getpid(), time.time())
            finally:
                conn.close()
            identity = (row["git_head"], row["input_sig"])
            demand = {"cpu": 1, "stock_slot": 0}

            def run():
                return port_queue._execute_job(row, None, 1, {"cpus": 2}, qdir, None,
                                               {}, port_queue.threading.Lock(), demand)

            error = port_queue.GitIdentityError("git status failed")
            with (mock.patch.object(port_queue, "_worktree_identity", side_effect=error),
                  mock.patch.object(port_queue.subprocess, "Popen") as spawn):
                rc, report = run()
                self.assertNotEqual(rc, 0)
                self.assertIn("before verification", report["error"])
                spawn.assert_not_called()
            with (mock.patch.object(port_queue, "_worktree_identity", side_effect=[identity, error]),
                  mock.patch.object(port_queue.subprocess, "Popen") as spawn):
                spawn.return_value.communicate.return_value = ("{}", "")
                spawn.return_value.returncode = 0
                rc, report = run()
                self.assertNotEqual(rc, 0)
                self.assertIn("during verification", report["error"])
                spawn.assert_called_once()

    @_isolated_queue_git
    def test_non_repository_and_unborn_worktree_identities(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)
            plain, unborn = base / "plain", base / "unborn"
            plain.mkdir()
            unborn.mkdir()
            identity = port_queue._worktree_identity(plain)
            self.assertEqual(identity[0], "no-git")
            self.assertEqual(identity, port_queue._worktree_identity(plain))
            with self.assertRaisesRegex(port_queue.GitIdentityError, "requires a Git worktree"):
                port_queue.submit_job([sys.executable, "-B", "mmc_port.py", "verify", "--fast"],
                                      root=plain, qdir=base / "q", autostart=False)
            _git(unborn, "init")
            source = unborn / "lib.rs"
            source.write_text("first", encoding="utf-8")
            initial = port_queue._worktree_identity(unborn)
            self.assertNotEqual(initial, identity)
            source.write_text("second", encoding="utf-8")
            self.assertNotEqual(initial, port_queue._worktree_identity(unborn))
            with (mock.patch.object(port_queue.subprocess, "run", side_effect=FileNotFoundError("git")),
                  mock.patch.object(port_queue.shutil, "which", return_value=None)):
                self.assertEqual(identity, port_queue._worktree_identity(plain))
                with self.assertRaises(port_queue.GitIdentityError):
                    port_queue._worktree_identity(unborn)

    @_isolated_queue_git
    def test_legacy_checks_cannot_release_dependents_with_empty_or_partial_results(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            root.mkdir()
            _git(root, "init")
            # An older checkout prints JSON and exits zero even on empty selections.
            (root / "mmc_port.py").write_text("import sys\nprint(sys.argv[2])\n")
            def submit(cmd, after=()):
                return port_queue.submit_job(cmd, root=root, qdir=tmp, autostart=False, after=after)["job_id"]

            good = dict(selected=1, issues=0, needs_kit=0, standalone=0, unchecked_stock_syntax=0)
            cmd = [sys.executable, "-B", "mmc_port.py", "checks"]
            jobs = [submit(cmd + [report]) for report in (
                json.dumps(dict(good, selected=0)), json.dumps(dict(good, selected=2, issues=1)),
                "bad output", json.dumps(good))]
            children = [submit([sys.executable, "-c", "print('launched')"], [job]) for job in jobs]
            unrelated = submit([sys.executable, "-c", "print('{}')"])
            port_queue.run_worker(tmp, idle_exit=0, max_cycles=100, poll_interval=0.02)
            results = {j["job_id"]: j for j in port_queue.poll_results(qdir=tmp)["jobs"]}
            self.assertEqual([results[j]["status"] for j in jobs], ["failed"] * 3 + ["passed"])
            self.assertEqual([results[j]["status"] for j in children], ["blocked"] * 3 + ["passed"])
            self.assertIn("empty", results[jobs[0]]["result"]["blockers"])
            self.assertEqual(results[unrelated]["status"], "passed")
            # A still-queued child may depend on an old worker's false success.
            with closing(port_queue.connect(tmp)) as conn, conn:
                conn.execute("UPDATE executions SET status='passed', exit_code=0 WHERE exec_id=?",
                             (results[jobs[0]]["exec_id"],))
            late = submit([sys.executable, "-c", "print('late')"], [jobs[0]])
            port_queue.run_worker(tmp, idle_exit=0, max_cycles=10, poll_interval=0.02)
            job, = port_queue.poll_results(qdir=tmp, job_ids=[late])["jobs"]
            self.assertEqual(job["status"], "blocked")


    @_isolated_queue_git
    def test_dependency_aware_dedup_and_conflicting_prereqs(self):
        with tempfile.TemporaryDirectory(prefix="pq_dep_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            wt = worktrees[0]
            qdir = tmp_path / "q"

            dep_fail = port_queue.submit_job(
                [sys.executable, "-c", "import sys; sys.exit(1)"],
                qdir=qdir, lane="lane-a", root=str(wt), kind="light", autostart=False,
            )
            dep_ok = port_queue.submit_job(
                [sys.executable, "-c", "print('dep-ok')"],
                qdir=qdir, lane="lane-b", root=str(wt), kind="light", autostart=False,
            )

            same_cmd = [sys.executable, "-c", "print('shared-cmd')"]
            sub_a = port_queue.submit_job(
                same_cmd, qdir=qdir, lane="lane-a", root=str(wt),
                kind="light", after=[dep_fail["job_id"]], autostart=False,
            )
            sub_b = port_queue.submit_job(
                same_cmd, qdir=qdir, lane="lane-b", root=str(wt),
                kind="light", after=[dep_ok["job_id"]], autostart=False,
            )

            self.assertNotEqual(sub_a["exec_id"], sub_b["exec_id"])
            self.assertFalse(sub_b["deduplicated"])

            port_queue.run_worker(qdir=qdir, idle_exit=0.5, max_cycles=50, poll_interval=0.05)

            res_a = port_queue.poll_results(qdir=qdir, job_ids=[sub_a["job_id"]])["jobs"][0]
            res_b = port_queue.poll_results(qdir=qdir, job_ids=[sub_b["job_id"]])["jobs"][0]
            self.assertEqual(res_a["status"], "blocked")
            self.assertEqual(res_a["exit_code"], -2)
            self.assertEqual(res_b["status"], "passed")
            self.assertEqual(res_b["exit_code"], 0)

    @_isolated_queue_git
    def test_safe_dedup_delivers_and_acks_independently_per_subscriber(self):
        with tempfile.TemporaryDirectory(prefix="pq_sub_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            wt = worktrees[0]
            qdir = tmp_path / "q"

            cmd = [sys.executable, "-c", "print('hello-both')"]
            s_a = port_queue.submit_job(cmd, qdir=qdir, lane="lane-a", root=str(wt), kind="light", autostart=False)
            s_b = port_queue.submit_job(cmd, qdir=qdir, lane="lane-b", root=str(wt), kind="light", autostart=False)

            self.assertEqual(s_a["exec_id"], s_b["exec_id"])
            self.assertNotEqual(s_a["job_id"], s_b["job_id"])
            self.assertTrue(s_b["deduplicated"])

            port_queue.run_worker(qdir=qdir, idle_exit=0.5, max_cycles=50, poll_interval=0.05)

            a_unacked = port_queue.poll_results(qdir=qdir, lane="lane-a", unacked=True, ack=True)["jobs"]
            self.assertEqual(len(a_unacked), 1)
            self.assertEqual(a_unacked[0]["status"], "passed")
            self.assertEqual(port_queue.poll_results(qdir=qdir, lane="lane-a", unacked=True)["jobs"], [])

            b_unacked = port_queue.poll_results(qdir=qdir, lane="lane-b", unacked=True, ack=True)["jobs"]
            self.assertEqual(len(b_unacked), 1)
            self.assertEqual(b_unacked[0]["status"], "passed")
            self.assertEqual(b_unacked[0]["exec_id"], s_a["exec_id"])
            self.assertEqual(port_queue.poll_results(qdir=qdir, lane="lane-b", unacked=True)["jobs"], [])

    @_isolated_queue_git
    def test_supersede_protects_shared_execution_and_cancels_unshared(self):
        with tempfile.TemporaryDirectory(prefix="pq_sup_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            wt = worktrees[0]
            qdir = tmp_path / "q"

            cmd1 = [sys.executable, "-c", "print('v1')"]
            s_a1 = port_queue.submit_job(
                cmd1, qdir=qdir, lane="lane-a", root=str(wt),
                kind="light", supersede_key="mod-x", autostart=False,
            )
            s_b1 = port_queue.submit_job(
                cmd1, qdir=qdir, lane="lane-b", root=str(wt),
                kind="light", supersede_key="mod-x", autostart=False,
            )
            self.assertEqual(s_a1["exec_id"], s_b1["exec_id"])

            cmd2 = [sys.executable, "-c", "print('v2')"]
            s_a2 = port_queue.submit_job(
                cmd2, qdir=qdir, lane="lane-a", root=str(wt),
                kind="light", supersede_key="mod-x", autostart=False,
            )
            r_a1 = port_queue.poll_results(qdir=qdir, job_ids=[s_a1["job_id"]])["jobs"][0]
            r_b1 = port_queue.poll_results(qdir=qdir, job_ids=[s_b1["job_id"]])["jobs"][0]
            self.assertEqual(r_a1["status"], "superseded")
            self.assertEqual(r_b1["status"], "queued")

            cmd3 = [sys.executable, "-c", "print('v3')"]
            s_a3 = port_queue.submit_job(
                cmd3, qdir=qdir, lane="lane-a", root=str(wt),
                kind="light", supersede_key="mod-x", autostart=False,
            )
            r_a2 = port_queue.poll_results(qdir=qdir, job_ids=[s_a2["job_id"]])["jobs"][0]
            self.assertEqual(r_a2["status"], "superseded")
            conn = port_queue.connect(qdir)
            try:
                st = conn.execute("SELECT status FROM executions WHERE exec_id = ?", (s_a2["exec_id"],)).fetchone()[0]
                self.assertEqual(st, "superseded")
            finally:
                conn.close()
            self.assertEqual(s_a3["status"], "queued")

    @_isolated_queue_git
    def test_orphan_recovery_requeues_and_respects_max_attempts(self):
        with tempfile.TemporaryDirectory(prefix="pq_orph_") as tmp:
            tmp_path = Path(tmp)
            _, worktrees = _make_six_worktrees(tmp_path)
            wt = worktrees[0]
            qdir = tmp_path / "q"

            s_retry = port_queue.submit_job(
                [sys.executable, "-c", "print('recovered')"],
                qdir=qdir, lane="l1", root=str(wt), kind="light", max_attempts=2, autostart=False,
            )
            s_exhaust = port_queue.submit_job(
                [sys.executable, "-c", "print('exhausted')"],
                qdir=qdir, lane="l2", root=str(wt), kind="light", max_attempts=2, autostart=False,
            )
            conn = port_queue.connect(qdir)
            try:
                conn.execute(
                    "UPDATE executions SET status = 'running', worker_pid = 999999, attempt = 1 WHERE exec_id = ?",
                    (s_retry["exec_id"],),
                )
                conn.execute(
                    "UPDATE executions SET status = 'running', worker_pid = 999999, attempt = 2 WHERE exec_id = ?",
                    (s_exhaust["exec_id"],),
                )
                conn.executemany("INSERT INTO execution_launches VALUES (?, ?, 'reserved')",
                                 [(s_retry["exec_id"], 1), (s_exhaust["exec_id"], 2)])
                conn.commit()
            finally:
                conn.close()

            port_queue.run_worker(qdir=qdir, idle_exit=0.5, max_cycles=40, poll_interval=0.05)

            r_retry = port_queue.poll_results(qdir=qdir, job_ids=[s_retry["job_id"]])["jobs"][0]
            r_exhaust = port_queue.poll_results(qdir=qdir, job_ids=[s_exhaust["job_id"]])["jobs"][0]
            self.assertEqual(r_retry["status"], "passed")
            self.assertEqual(r_exhaust["status"], "failed")
            self.assertEqual(r_exhaust["exit_code"], -9)

    @_isolated_queue_git
    def test_ambiguous_attempt_fences_dispatch_until_exact_stopped_reconciliation(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "plain"
            root.mkdir()
            qdir = Path(directory) / "queue"
            cmd = [sys.executable, "-c", "print('not launched')"]

            def submit(lane, *, command=cmd, after=()):
                return port_queue.submit_job(command, qdir=qdir, root=root, lane=lane,
                                             after=after, autostart=False)

            launched = submit("first")
            shared = submit("second")
            self.assertEqual(launched["exec_id"], shared["exec_id"])
            legacy = submit("legacy", command=[sys.executable, "-c", "print('legacy')"])
            reserved = submit("reserved", command=[sys.executable, "-c", "print('reserved')"])
            dependent = submit("dependent", after=[launched["job_id"]])
            independent = submit("independent", command=[sys.executable, "-c", "print('independent')"])

            conn = port_queue.connect(qdir)
            try:
                def row(ticket):
                    return conn.execute("SELECT * FROM executions WHERE exec_id = ?", (ticket["exec_id"],)).fetchone()

                conn.execute("UPDATE executions SET max_attempts=3 WHERE exec_id=?", (reserved["exec_id"],))
                conn.executemany("UPDATE executions SET created_at=5 WHERE exec_id=?",
                                 [(launched["exec_id"],), (legacy["exec_id"],)])
                claimed = port_queue._claim_execution(conn, row(launched), 2, 9999, 10)
                stale = port_queue._claim_execution(conn, row(reserved), None, 9999, 10)
                self.assertTrue(port_queue._begin_launch(qdir, claimed["exec_id"], claimed["attempt"]))
                # A pre-upgrade worker left an old running row without any launch marker.
                conn.execute("UPDATE executions SET status='running', worker_pid=9999, slot_id=3, "
                             "attempt=1, started_at=10, heartbeat_at=12 WHERE exec_id=?", (legacy["exec_id"],))
                conn.execute("UPDATE executions SET heartbeat_at=12 WHERE exec_id=?", (launched["exec_id"],))
                self.assertEqual(port_queue._recover_orphans(conn), 3)
                self.assertEqual(row(reserved)["status"], "queued")
                self.assertEqual(row(launched)["slot_id"], 2)
                self.assertEqual(row(legacy)["slot_id"], 3)
                for ticket in (launched, legacy):
                    result = row(ticket)
                    self.assertEqual(result["status"], "unconfirmed")
                    self.assertIsNone(result["finished_at"])
                    self.assertIsNone(result["exit_code"])
                    self.assertEqual(json.loads(result["result_json"])["outcome"], "unconfirmed")
                self.assertEqual(port_queue.queue_window(conn, now=30, seconds=25)["wall_s"]["unconfirmed"], 20)
                # Reclaiming a never-launched reservation cannot authorize a
                # stale future to launch or complete the later attempt.
                new_attempt = port_queue._claim_execution(conn, row(reserved), None, 9999, 15)
                self.assertEqual(new_attempt["attempt"], stale["attempt"] + 1)
                self.assertFalse(port_queue._begin_launch(qdir, stale["exec_id"], stale["attempt"]))
                self.assertFalse(port_queue._finish_attempt(conn, stale["exec_id"], stale["attempt"], 0, {}))
                self.assertEqual(row(reserved)["attempt"], new_attempt["attempt"])
                self.assertEqual(row(reserved)["status"], "running")
                # No command is launched in this test: check stale admission directly.
                with mock.patch.object(port_queue.subprocess, "Popen") as spawn:
                    rc, result = port_queue._execute_job(stale, None, 1, {"cpus": 2}, qdir, None, {},
                                                        port_queue.threading.Lock(), {"cpu": 1, "stock_slot": 0})
                    self.assertNotEqual(rc, 0)
                    self.assertIn("no longer owns", result["error"])
                    spawn.assert_not_called()
                # Leave the second reserved attempt durably never-launched.
                port_queue._recover_orphans(conn)
            finally:
                conn.close()

            status = port_queue.queue_status(qdir)
            self.assertEqual({item["exec_id"] for item in status["recovery_required"]},
                             {launched["exec_id"], legacy["exec_id"]})
            duplicate = port_queue.submit_job(cmd, qdir=qdir, root=root, lane="duplicate",
                                              deduplicate=False, autostart=False)
            self.assertEqual(duplicate["exec_id"], launched["exec_id"])
            self.assertEqual(duplicate["status"], "unconfirmed")
            for ticket in (launched, shared, duplicate):
                job, = port_queue.poll_results(qdir=qdir, job_ids=[ticket["job_id"]], unacked=True,
                                               ack=True)["jobs"]
                self.assertEqual(job["status"], "unconfirmed")
                job, = port_queue.poll_results(qdir=qdir, job_ids=[ticket["job_id"]], unacked=True)["jobs"]
                self.assertFalse(job["acked"])
            pending = port_queue.wait_for_jobs(qdir=qdir, job_ids=[independent["job_id"]], timeout=0)
            self.assertFalse(pending["ok"])
            self.assertTrue(pending["recovery_required"])
            with mock.patch.object(port_queue, "_execute_job") as execute:
                port_queue.run_worker(qdir, idle_exit=0, max_cycles=1, poll_interval=0.01)
                execute.assert_not_called()

            with self.assertRaises(ValueError):
                port_queue.reconcile_orphan(qdir=qdir, exec_id=launched["exec_id"], attempt=1)
            with self.assertRaises(ValueError):
                port_queue.reconcile_orphan(qdir=qdir, exec_id=launched["exec_id"], attempt=2,
                                            confirmed_stopped=True, evidence="disposable mocked evidence")
            first = port_queue.reconcile_orphan(qdir=qdir, exec_id=launched["exec_id"], attempt=1,
                                                confirmed_stopped=True, evidence="disposable mocked stopped evidence")
            self.assertEqual(first["status"], "cancelled")
            self.assertEqual(first["outcome"], "unconfirmed")
            self.assertTrue(first["recovery_required"])
            port_queue.reconcile_orphan(qdir=qdir, exec_id=legacy["exec_id"], attempt=1,
                                        confirmed_stopped=True, evidence="disposable mocked stopped evidence")
            conn = port_queue.connect(qdir)
            try:
                ready = port_queue._fail_blocked_and_list_ready(conn)
                self.assertEqual({item["exec_id"] for item in ready}, {reserved["exec_id"], independent["exec_id"]})
            finally:
                conn.close()
            results = {item["job_id"]: item for item in port_queue.poll_results(qdir=qdir)["jobs"]}
            self.assertEqual(results[launched["job_id"]]["status"], "cancelled")
            self.assertEqual(results[shared["job_id"]]["status"], "cancelled")
            self.assertEqual(results[duplicate["job_id"]]["status"], "cancelled")
            job, = port_queue.poll_results(qdir=qdir, job_ids=[shared["job_id"]], unacked=True)["jobs"]
            self.assertEqual(job["status"], "cancelled")
            self.assertEqual(results[dependent["job_id"]]["status"], "blocked")
            self.assertEqual(results[independent["job_id"]]["status"], "queued")
            self.assertEqual(results[legacy["job_id"]]["result"]["outcome"], "unconfirmed")

    @_isolated_queue_git
    def test_unexpected_future_error_after_launch_is_not_a_reported_child_exit(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "root"
            root.mkdir()
            qdir = Path(directory) / "queue"
            conn = port_queue.connect(qdir)
            try:
                def reserve(command):
                    ticket = port_queue.submit_job(command, qdir=qdir, root=root, autostart=False)
                    row = conn.execute("SELECT * FROM executions WHERE exec_id=?", (ticket["exec_id"],)).fetchone()
                    return port_queue._claim_execution(conn, row, None, 9999, time.time())
                # Mock unexpected failure before and after launch permission.
                safe = reserve([sys.executable, "-c", "print('before')"])
                ambiguous = reserve([sys.executable, "-c", "print('after')"])
                stopped = reserve([sys.executable, "-c", "print('stopped')"])
                future = mock.Mock()
                future.result.side_effect = OSError("no observed terminal process result")
                port_queue._settle_future(conn, safe["exec_id"], safe["attempt"], future)
                demand = {"cpu": 1, "stock_slot": 0}

                def execute(row, stop=None):
                    return port_queue._execute_job(row, None, 1, {"cpus": 2}, qdir, None, {},
                                                   port_queue.threading.Lock(), demand, stop)

                # Generic Popen constructor errors can be raised after an OS
                # child exists. Do not turn the committed launch permission
                # back into a never-launched reservation from that exception.
                future.result.side_effect = lambda: execute(ambiguous)
                with mock.patch.object(port_queue.subprocess, "Popen", side_effect=OSError("mock constructor I/O")) as spawn:
                    port_queue._settle_future(conn, ambiguous["exec_id"], ambiguous["attempt"], future)
                    spawn.assert_called_once()
                stop = mock.Mock()
                stop.is_set.side_effect = [False, True]
                future.result.side_effect = lambda: execute(stopped, stop)
                with mock.patch.object(port_queue.subprocess, "Popen") as spawn:
                    port_queue._settle_future(conn, stopped["exec_id"], stopped["attempt"], future)
                    spawn.assert_not_called()
                phase = conn.execute("SELECT phase FROM execution_launches WHERE exec_id=? AND attempt=?",
                                     (stopped["exec_id"], stopped["attempt"])).fetchone()[0]
                self.assertEqual(phase, "reported_unlaunched")
                states = dict(conn.execute("SELECT exec_id, status FROM executions"))
                self.assertEqual(states[safe["exec_id"]], "failed")
                self.assertEqual(states[stopped["exec_id"]], "failed")
                self.assertEqual(states[ambiguous["exec_id"]], "unconfirmed")
                self.assertEqual(len(port_queue._recovery_fences(conn)), 1)
                # A fenced idle exit rechecks under a transaction. Once
                # reconciled, it must not unlock and strand queued jobs.
                with mock.patch.object(port_queue.os, "close") as close:
                    close.side_effect = lambda _fd: self.assertTrue(conn.in_transaction)
                    self.assertTrue(port_queue._unlock_if_fenced(conn, 123))
                    close.assert_called_once_with(123)
                port_queue.reconcile_orphan(qdir=qdir, exec_id=ambiguous["exec_id"],
                                            attempt=ambiguous["attempt"], confirmed_stopped=True,
                                            evidence="mocked independent stopped evidence")
                with mock.patch.object(port_queue.os, "close") as close:
                    self.assertFalse(port_queue._unlock_if_fenced(conn, 123))
                    close.assert_not_called()
            finally:
                conn.close()

    @_isolated_queue_git
    def test_worker_finally_holds_singleton_until_paused_launcher_has_settled(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "root"
            root.mkdir()
            qdir = Path(directory) / "queue"
            ticket = port_queue.submit_job([sys.executable, "-c", "print('not launched')"],
                                           qdir=qdir, root=root, autostart=False)
            pool, future = mock.Mock(), mock.Mock()
            future.done.return_value = False
            ownership = {}
            real_open, real_close = os.open, os.close

            def opened(path, *args, **kwargs):
                fd = real_open(path, *args, **kwargs)
                if Path(path).name == "worker.lock":
                    ownership["fd"] = fd
                return fd

            def submit(function, row, *args):
                # Model a worker paused after the durable CAS and before
                # Popen. No actual command/spawn occurs.
                self.assertTrue(port_queue._begin_launch(qdir, row["exec_id"], row["attempt"]))
                return future

            def shutdown(*, wait, cancel_futures):
                self.assertTrue(wait)
                self.assertTrue(cancel_futures)
                self.assertNotIn(mock.call(ownership["fd"]), close.call_args_list)
                future.result.return_value = (0, {"mock_terminal_receipt": True})

            pool.submit.side_effect = submit
            pool.shutdown.side_effect = shutdown
            cap = {"cpus": 4, "ram_mib": 16384, "disk_mib": 100000, "load1": 0.0,
                   "low_disk": False, "tight_disk": False}
            # Interrupt the scheduler loop only after submission; finally
            # must wait for the simulated future with the singleton held.
            with (mock.patch.object(port_queue, "ThreadPoolExecutor", return_value=pool),
                  mock.patch.object(port_queue, "_machine_snapshot", return_value=cap),
                  mock.patch.object(port_queue.os, "open", side_effect=opened),
                  mock.patch.object(port_queue.os, "close", wraps=real_close) as close,
                  mock.patch.object(port_queue.time, "sleep", side_effect=RuntimeError("mocked scheduler stop"))):
                with self.assertRaisesRegex(RuntimeError, "mocked scheduler stop"):
                    port_queue.run_worker(qdir, poll_interval=0.01)
                pool.shutdown.assert_called_once_with(wait=True, cancel_futures=True)
                self.assertIn(mock.call(ownership["fd"]), close.call_args_list)
            job, = port_queue.poll_results(qdir=qdir, job_ids=[ticket["job_id"]])["jobs"]
            self.assertEqual(job["status"], "passed")
            self.assertTrue(job["result"]["mock_terminal_receipt"])

    @_isolated_queue_git
    def test_slot_env_bounds_nested_parallelism_and_low_disk_pauses_heavy(self):
        with tempfile.TemporaryDirectory(prefix="pq_res_") as tmp:
            qdir = Path(tmp) / "q"
            env = port_queue.build_slot_env(qdir, slot_id=1, build_slots=2, cpus=16, demand_cpu=8, linker="lld")
            self.assertTrue(env["CARGO_TARGET_DIR"].endswith("pq-slot-1"))
            self.assertEqual(env["CARGO_BUILD_JOBS"], "8")
            self.assertEqual(env["RAYON_NUM_THREADS"], "8")
            self.assertEqual(env["MMC_PORT_JOBS"], "8")
            clean = port_queue.build_slot_env(qdir, 1, 2, 16, 8, captured_env={})
            self.assertNotIn("MMC_MOD_CACHE_DIR", clean)
            opted = {"MMC_MOD_CACHE_DIR": str(qdir / "retained-old-cache")}
            explicit = port_queue.build_slot_env(qdir, 1, 2, 16, 8, captured_env=opted)
            self.assertEqual(explicit["MMC_MOD_CACHE_DIR"], opted["MMC_MOD_CACHE_DIR"])
            if os.name != "nt":
                self.assertIn("fuse-ld=lld", env["RUSTFLAGS"])

            wt = Path(tmp) / "wt"
            wt.mkdir()
            s_heavy = port_queue.submit_job(
                [sys.executable, "-c", "print('heavy')"],
                qdir=qdir, lane="l1", root=str(wt), kind="build", autostart=False,
            )
            s_light = port_queue.submit_job(
                [sys.executable, "-c", "print('light')"],
                qdir=qdir, lane="l2", root=str(wt), kind="light", autostart=False,
            )
            fake_cap = {
                "cpus": 8, "ram_mib": 16384, "disk_mib": 1024, "load1": 0.5,
                "low_disk": True, "tight_disk": True,
            }
            with mock.patch.object(port_queue, "_machine_snapshot", return_value=fake_cap):
                port_queue.run_worker(qdir=qdir, idle_exit=0.3, max_cycles=8, poll_interval=0.05)

            r_heavy = port_queue.poll_results(qdir=qdir, job_ids=[s_heavy["job_id"]])["jobs"][0]
            r_light = port_queue.poll_results(qdir=qdir, job_ids=[s_light["job_id"]])["jobs"][0]
            self.assertEqual(r_light["status"], "passed")
            self.assertEqual(r_heavy["status"], "queued")

    def test_single_writer_build_cpu_cap_is_explicit_and_preserves_legacy_reservations(self):
        cap = dict(cpus=8, ram_mib=32768, disk_mib=100000, low_disk=False, tight_disk=False)
        build = dict(kind="build", ports="[]", build=1, stock_tasks=0, native_jobs=0)
        legacy = port_queue._reservation(build, cap, 1, 8, 2)
        self.assertEqual((legacy["cpu"], legacy["build_slot"]), (8, 1))
        with mock.patch.dict(os.environ, {"MMC_PORT_BUILD_SLOTS": "1", "MMC_PORT_BUILD_CPU_CAP": "4"}):
            configured = port_queue._configured_build_cpu_cap("local")
            self.assertEqual(configured, 4)
            self.assertIsNone(port_queue._configured_build_cpu_cap("auto"))
            with mock.patch.dict(os.environ, {"MMC_PORT_BUILD_SLOTS": "2"}):
                self.assertIsNone(port_queue._configured_build_cpu_cap("local"))
            for invalid in ("", "0", "1", "-4", "4.0", "4x", "４", "9999999999"):
                with self.subTest(invalid=invalid), mock.patch.dict(os.environ, {"MMC_PORT_BUILD_CPU_CAP": invalid}):
                    self.assertIsNone(port_queue._configured_build_cpu_cap("local"))
            reduced = port_queue._reservation(build, cap, 1, 8, 2, build_cpu_cap=configured)
            self.assertEqual((reduced["cpu"], reduced["build_slot"], reduced["ram_mib"]), (4, 1, 2048))
            self.assertTrue(reduced["shared_build_headroom"])
            self.assertEqual(port_queue._reservation(build, cap, 1, 8, 2, build_cpu_cap=8), legacy)
            self.assertEqual(port_queue._reservation(build, cap, 1, 8, 2, build_cpu_cap=9), legacy)
            self.assertEqual(port_queue._reservation(build, cap, 2, 8, 2, build_cpu_cap=configured),
                             port_queue._reservation(build, cap, 2, 8, 2))
            for limited in (dict(cap, ram_mib=None), dict(cap, tight_disk=True), dict(cap, low_disk=True),
                            dict(cap, tight_disk=None), dict(cap, low_disk=None)):
                self.assertEqual(port_queue._reservation(build, limited, 1, 8, 2, build_cpu_cap=configured),
                                 port_queue._reservation(build, limited, 1, 8, 2))
            for mixed in (dict(build, kind="native", native_jobs=2), dict(build, kind="stock", stock_tasks=2),
                          dict(build, stock_tasks=1, native_jobs=1)):
                self.assertEqual(port_queue._reservation(mixed, cap, 1, 8, 2, build_cpu_cap=configured),
                                 port_queue._reservation(mixed, cap, 1, 8, 2))
            game = port_queue._reservation(dict(build, kind="native", build=0, native_jobs=1), cap, 1, 4, 2,
                                           build_cpu_cap=configured)
            self.assertEqual((game["cpu"], game["build_slot"], game["native_width"]), (2, 0, 1))
            self.assertNotIn("shared_build_headroom", game)
            self.assertFalse(port_queue._headroom_overlap_blocked(cap, True, game))
            for limited in (dict(cap, ram_mib=None), dict(cap, tight_disk=True), dict(cap, tight_disk=None)):
                self.assertTrue(port_queue._headroom_overlap_blocked(limited, True, game))
                self.assertTrue(port_queue._headroom_overlap_blocked(limited, False, reduced))
                self.assertFalse(port_queue._headroom_overlap_blocked(limited, False, game))

    @_isolated_queue_git
    def test_single_writer_build_headroom_runs_independent_native_and_stock(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            qdir = root / "queue"
            target = root / "shared-target"
            target.mkdir()
            worktrees = []
            for label in ("build-a", "native", "stock", "build-b"):
                worktree = root / label
                worktree.mkdir()
                worktrees.append(worktree)
            child = """
import os
from pathlib import Path
import sys
import time

root = Path(sys.argv[1])
target = Path(sys.argv[2])
kind = sys.argv[3]

def wait_for(*names):
    deadline = time.monotonic() + 8
    while not all((root / name).exists() for name in names):
        if time.monotonic() >= deadline:
            raise RuntimeError(f"missing overlap witness: {names}")
        time.sleep(0.01)

if kind in ("build-a", "build-b"):
    assert Path(os.environ["CARGO_TARGET_DIR"]) == target
    assert os.environ["MMC_PORT_BUILD_CPU_CAP"] == "2"  # submitted hint, not worker policy
    assert all(os.environ[key] == "4" for key in ("CARGO_BUILD_JOBS", "RAYON_NUM_THREADS", "MMC_PORT_JOBS"))
    if kind == "build-a":
        (root / "build-started").touch()
        wait_for("native-during-build", "stock-during-build")
        (root / "build-finished").touch()
    else:
        assert (root / "build-finished").exists(), "second shared target writer"
        (root / "second-build-finished").touch()
else:
    wait_for("build-started")
    assert not (root / "build-finished").exists(), "game did not overlap build"
    expected = "2" if kind == "native" else "3"
    assert all(os.environ[key] == expected for key in ("CARGO_BUILD_JOBS", "RAYON_NUM_THREADS", "MMC_PORT_JOBS"))
    if kind == "native":
        assert os.environ["MMC_QUEUE_NATIVE_WIDTH"] == "1"
    else:
        assert sys.argv[-2:] == ["--stock-slots", "1"]
    (root / f"{kind}-during-build").touch()
"""
            cap = dict(cpus=8, ram_mib=32768, disk_mib=100000, load1=0.5,
                       low_disk=False, tight_disk=False)
            controls = {"MMC_PORT_BACKEND": "local", "MMC_HOST_ROLE": "ci",
                        "MMC_PORT_BUILD_SLOTS": "1", "MMC_PORT_BUILD_CPU_CAP": "4",
                        "MMC_CLIENT_SLOTS": "2", "CARGO_TARGET_DIR": str(target)}
            tickets = []
            with mock.patch.dict(os.environ, controls):
                submitted = dict(os.environ, MMC_PORT_BUILD_CPU_CAP="2", CARGO_BUILD_JOBS="99",
                                 RAYON_NUM_THREADS="99", MMC_PORT_JOBS="99")
                for index, (label, kind, resources) in enumerate((
                    ("build-a", "build", ("[]", 0, 0, 1)),
                    ("native", "native", ("[30000, 30001]", 1, 0, 0)),
                    ("stock", "stock", ("[30100, 30101]", 0, 1, 0)),
                    ("build-b", "build", ("[]", 0, 0, 1)),
                )):
                    tickets.append(port_queue.submit_job(
                        [sys.executable, "-c", child, str(root), str(target), label],
                        qdir=qdir, root=worktrees[index], lane=label, kind=kind, priority=5 * (index + 1),
                        resources=resources, env=submitted, autostart=False,
                    ))
                with mock.patch.object(port_queue, "_machine_snapshot", return_value=cap):
                    port_queue.run_worker(qdir=qdir, idle_exit=0.1, max_cycles=750, poll_interval=0.02)
            results = [port_queue.poll_results(qdir=qdir, job_ids=[ticket["job_id"]])["jobs"][0]
                       for ticket in tickets]
            self.assertTrue(all(result["status"] == "passed" for result in results), results)
            self.assertEqual([result["slot_id"] for result in results], [0, None, None, 0])
            for name in ("build-started", "native-during-build", "stock-during-build",
                         "build-finished", "second-build-finished"):
                self.assertTrue((root / name).is_file(), name)

    def test_light_jobs_bypass_heavy_cpu_saturation_without_starvation(self):
        with tempfile.TemporaryDirectory() as tmp:
            qdir = Path(tmp) / "q"
            wt1 = Path(tmp) / "wt1"
            wt2 = Path(tmp) / "wt2"
            wt1.mkdir()
            wt2.mkdir()
            s_heavy = port_queue.submit_job(
                [sys.executable, "-c", "import time; time.sleep(1.2); print('heavy-done')"],
                qdir=qdir, lane="build-lane", root=str(wt1), kind="build", autostart=False,
            )
            s_light = port_queue.submit_job(
                [sys.executable, "-c", "print('light-fast')"],
                qdir=qdir, lane="light-lane", root=str(wt2), kind="light", autostart=False,
            )
            # Single-slot 4-CPU host where the heavy build consumes 100% of CPUs.
            fake_cap = {
                "cpus": 4, "ram_mib": 8192, "disk_mib": 20480, "load1": 0.5,
                "low_disk": False, "tight_disk": False,
            }
            with (mock.patch.dict(os.environ, {"MMC_PORT_BACKEND": "local"}),
                  mock.patch.object(port_queue, "_machine_snapshot", return_value=fake_cap),
                  mock.patch.object(port_queue, "_build_slot_cap", return_value=1)):
                port_queue.run_worker(qdir=qdir, idle_exit=0.1, max_cycles=120, poll_interval=0.02)

            r_heavy = port_queue.poll_results(qdir=qdir, job_ids=[s_heavy["job_id"]])["jobs"][0]
            r_light = port_queue.poll_results(qdir=qdir, job_ids=[s_light["job_id"]])["jobs"][0]
            self.assertEqual(r_heavy["status"], "passed")
            self.assertEqual(r_light["status"], "passed")
            # Light job must dispatch concurrently instead of waiting 1.2s behind the saturated heavy build.
            self.assertLess(r_light["queue_wait_s"], 0.6)
            self.assertLess(r_light["elapsed_s"] + r_light["queue_wait_s"], r_heavy["elapsed_s"])


if __name__ == "__main__":
    unittest.main()
