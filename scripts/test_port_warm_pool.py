"""Tests for persistent warm server pool, spatial plot allocator, RCON, watchdogs, and tier routing."""

import json
import os
from pathlib import Path
import sqlite3
import socketserver
import struct
import sys
import tempfile
import threading
import time
import unittest
import types
from unittest import mock

import port_warm_pool as wp


FAKE_SERVER_SCRIPT = """
import sys, time
boot_delay = float(sys.argv[1]) if len(sys.argv) > 1 else 0.05
hang_after = int(sys.argv[2]) if len(sys.argv) > 2 else 0
time.sleep(boot_delay)
print("Done (0.05s)! For help, type \\"help\\"", flush=True)
count = 0
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    if line == "stop":
        print("The server has stopped.", flush=True)
        break
    if line == "crash-now":
        sys.exit(42)
    count += 1
    if hang_after and count >= hang_after:
        time.sleep(30)
    if line == "list":
        print("There are 0 of a max of 20 players online: mean tick time 2.5 ms", flush=True)
    elif line.startswith("say "):
        print(f"[Server] {line[4:]}", flush=True)
    elif line.startswith("forceload ") or line.startswith("fill ") or line.startswith("kill "):
        print(f"ok: {line}", flush=True)
    else:
        print(f"echo: {line}", flush=True)
"""


class _StubRconServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, password: str) -> None:
        self.password = password
        self.commands: list[str] = []
        super().__init__(("127.0.0.1", 0), _StubRconHandler)


class _StubRconHandler(socketserver.BaseRequestHandler):
    def _recv_exact(self, n: int) -> bytes:
        buf = bytearray()
        while len(buf) < n:
            chunk = self.request.recv(n - len(buf))
            if not chunk:
                return b""
            buf.extend(chunk)
        return bytes(buf)

    def _send(self, req_id: int, pkt_type: int, payload: str) -> None:
        data = payload.encode("utf-8")
        body = struct.pack("<ii", req_id, pkt_type) + data + b"\x00\x00"
        self.request.sendall(struct.pack("<i", len(body)) + body)

    def handle(self) -> None:
        authed = False
        while True:
            hdr = self._recv_exact(4)
            if not hdr:
                return
            length = struct.unpack("<i", hdr)[0]
            raw = self._recv_exact(length)
            if not raw:
                return
            req_id, pkt_type = struct.unpack("<ii", raw[:8])
            payload = raw[8:-2].decode("utf-8")
            if pkt_type == 3:  # AUTH
                if payload == self.server.password:
                    authed = True
                    self._send(req_id, 2, "")
                else:
                    self._send(-1, 2, "")
            elif pkt_type == 2:  # EXEC
                if not authed:
                    self._send(-1, 0, "")
                    continue
                self.server.commands.append(payload)
                self._send(req_id, 0, f"ran:{payload}")
            elif pkt_type == 0:  # sentinel
                self._send(req_id, 0, "")


class WarmPoolTests(unittest.TestCase):
    def test_tier_classification_routes_isolation_cases_to_cold_and_probes_to_warm(self):
        warm = wp.classify_scenario_tier(lines=[
            "mods target/mods/demo.mmc",
            "start",
            "cmd setblock 10 64 10 minecraft:stone",
            "await 5 ok",
            "stop",
        ])
        self.assertEqual(warm.tier, "warm")

        # Strict proof ALWAYS forces Tier 2 cold boot, even if --tier warm is requested.
        self.assertEqual(
            wp.classify_scenario_tier(lines=["start", "stop"], strict_proof=True, forced_tier="warm").tier,
            "cold",
        )

        # Multi-boot persistence -> cold.
        persistence = wp.classify_scenario_tier(lines=["start", "cmd save-all", "stop", "start", "stop"])
        self.assertEqual(persistence.tier, "cold")
        self.assertTrue(any("multi-boot" in r for r in persistence.reasons))

        # Crash / config / datapack / explicit seed / boot log assertions -> cold.
        for case in (
            ["start-crash host_before_durable_commit"],
            ["config-file ../fixtures/a.json a.json", "start", "stop"],
            ["datapack tests/fixtures/dp mydp", "start", "stop"],
            ["# -Seed 99999", "start", "stop"],
            ["start frozen", "stop"],
            ["# tier: cold", "start", "stop"],
            ["start", "expect moddedmc: loaded 1 mods in", "stop"],
        ):
            with self.subTest(case=case):
                self.assertEqual(wp.classify_scenario_tier(lines=case).tier, "cold")

    def test_spatial_plot_allocator_is_chunk_aligned_disjoint_and_reusable(self):
        with tempfile.TemporaryDirectory() as tmp:
            alloc = wp.SpatialPlotAllocator(tmp, origin_chunk=64, stride_chunks=16, size_chunks=2)
            p1 = alloc.allocate("srv-a", "job-1")
            p2 = alloc.allocate("srv-a", "job-2")
            self.assertEqual((p1.origin_x % 16, p1.origin_z % 16), (0, 0))
            self.assertEqual((p2.origin_x % 16, p2.origin_z % 16), (0, 0))
            # Plots must be separated by at least 224 buffer blocks (14 chunks).
            self.assertGreaterEqual(abs(p2.origin_x - p1.origin_x) + abs(p2.origin_z - p1.origin_z), 256)
            self.assertNotEqual(p1.plot_id, p2.plot_id)

            cmds = alloc.reset_commands(p1, release_forceload=True)
            self.assertTrue(cmds[0].startswith(f"forceload add {p1.origin_x} {p1.origin_z}"))
            self.assertTrue(any(c.startswith("kill @e[type=!minecraft:player") for c in cmds))
            self.assertTrue(any(c.endswith("minecraft:air") for c in cmds))
            self.assertTrue(cmds[-1].startswith(f"forceload remove {p1.origin_x} {p1.origin_z}"))

            # Coordinate translation substitutes ${PLOT_X/Y/Z} with offsets.
            translated = alloc.translate_command(
                "cmd setblock ${PLOT_X+3} ${PLOT_Y+1} ${PLOT_Z-2} minecraft:stone", p1,
            )
            self.assertEqual(
                translated,
                f"cmd setblock {p1.origin_x + 3} {p1.origin_y + 1} {p1.origin_z - 2} minecraft:stone",
            )

            # Releasing p1 lets the next job reuse plot p1.
            alloc.release(p1.plot_id)
            p3 = alloc.allocate("srv-a", "job-3")
            self.assertEqual(p3.plot_id, p1.plot_id)

    def test_rcon_client_authenticates_and_executes_commands(self):
        srv = _StubRconServer("secret-pass")
        th = threading.Thread(target=srv.serve_forever, kwargs={"poll_interval": 0.05}, daemon=True)
        th.start()
        try:
            bad = wp.RconClient("127.0.0.1", srv.server_address[1], "wrong", timeout=3.0)
            with self.assertRaises(wp.RconError):
                bad.connect()

            client = wp.RconClient("127.0.0.1", srv.server_address[1], "secret-pass", timeout=3.0)
            client.connect()
            try:
                self.assertEqual(client.command("list"), "ran:list")
                self.assertEqual(client.command("tick query"), "ran:tick query")
            finally:
                client.close()
            self.assertEqual(srv.commands, ["list", "tick query"])
        finally:
            srv.shutdown()
            srv.server_close()

    def test_warm_pool_reuse_hash_invalidation_and_crash_recovery(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            script = root / "fake_server.py"
            script.write_text(FAKE_SERVER_SCRIPT, encoding="utf-8")
            # This test owns recovery through the next acquire. The watchdog
            # can independently restart the same key before that acquire.
            pool = wp.WarmServerPool(
                root / "pool", max_servers=2, watchdog_interval_s=0.2,
                hang_timeout_s=2.0, enable_watchdog=False,
            )
            try:
                spec_v1 = {"kind": "custom", "command": [sys.executable, "-u", str(script), "0.05", "0"]}
                srv1, hit1 = pool._acquire_server("key-v1", spec_v1)
                self.assertFalse(hit1)
                res1 = pool.run_probe_commands(
                    srv1, ["cmd say hello-${PLOT_X}", "await 3 hello-"], job_id="j1", warm_hit=hit1,
                )
                self.assertTrue(res1["ok"], res1)
                self.assertFalse(res1["warm_hit"])

                # Second call with same key is a warm hit (no reboot).
                srv2, hit2 = pool._acquire_server("key-v1", spec_v1)
                self.assertTrue(hit2)
                self.assertIs(srv1, srv2)
                res2 = pool.run_probe_commands(
                    srv2, ["cmd say second-check", "await 3 second-check"], job_id="j2", warm_hit=hit2,
                )
                self.assertTrue(res2["ok"], res2)
                self.assertTrue(res2["warm_hit"])
                self.assertEqual(res2["boot_s"], 0.0)

                # Simulate crash -> pool detects dead server and auto-restarts on next acquire.
                srv2.send_command("crash-now")
                deadline = time.monotonic() + 5.0
                while srv2.is_alive() and time.monotonic() < deadline:
                    time.sleep(0.05)
                self.assertFalse(srv2.is_alive())
                srv3, hit3 = pool._acquire_server("key-v1", spec_v1)
                self.assertFalse(hit3)
                self.assertIsNot(srv3, srv2)
                self.assertGreaterEqual(srv3.restarts, 1)
                self.assertTrue(srv3.is_alive())

                # Key change (e.g. rebuilt binary/mod) spawns a separate server for the new hash.
                spec_v2 = {"kind": "custom", "command": [sys.executable, "-u", str(script), "0.05", "0"]}
                srv_new, hit_new = pool._acquire_server("key-v2", spec_v2)
                self.assertFalse(hit_new)
                self.assertNotEqual(srv_new.server_key, srv3.server_key)

                # Verify status telemetry tracks warm hit rate.
                st = pool.status()
                self.assertEqual(st["last_two_hours"]["warm_hits"], 1)
                self.assertEqual(st["last_two_hours"]["warm_boots"], 1)
                self.assertEqual(st["last_two_hours"]["warm_hit_rate_pct"], 50.0)
            finally:
                pool.shutdown()

    def test_daemon_rpc_rejects_bad_token_and_serves_status_and_shutdown(self):
        with tempfile.TemporaryDirectory() as tmp:
            pdir = Path(tmp) / "pool"
            info = wp.ensure_daemon(pdir, idle_ttl_s=60.0)
            self.assertIn("pid", info)
            self.assertNotIn("token", info)
            st = wp.rpc_call(pdir, {"op": "status"}, timeout=5.0)
            self.assertTrue(st["ok"])
            self.assertIn("servers", st["status"])
            stop = wp.rpc_call(pdir, {"op": "shutdown"}, timeout=5.0)
            self.assertTrue(stop["ok"])
            deadline = time.monotonic() + 5.0
            while (pdir / "daemon.json").exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertFalse((pdir / "daemon.json").exists())

    def test_native_and_java_content_keys_change_on_mod_update(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            exe = root / "pack-dev"
            mod = root / "demo.mmc"
            exe.write_bytes(b"server-v1")
            mod.write_bytes(b"mod-v1")
            k1 = wp.native_server_key(exe, [mod])
            mod.write_bytes(b"mod-v2")
            k2 = wp.native_server_key(exe, [mod])
            self.assertNotEqual(k1, k2)

            mods_dir = root / "jmods"
            mods_dir.mkdir()
            (mods_dir / "create.jar").write_bytes(b"jar-v1")
            oracle = root / "oracle.json"
            oracle.write_text(json.dumps({
                "minecraft": "1.21.1", "args": ["-Xmx1G"], "directories": {"mods": "jmods"},
            }), encoding="utf-8")
            jk1 = wp.java_oracle_key(oracle)
            (mods_dir / "create.jar").write_bytes(b"jar-v2")
            jk2 = wp.java_oracle_key(oracle)
            self.assertNotEqual(jk1, jk2)



class WarmLeaseUnitTests(unittest.TestCase):
    """In-memory ownership and receipt controls; no daemon, sockets or game process."""

    def pool(self, *, durable=False):
        pool = object.__new__(wp.WarmServerPool)
        pool._lock = threading.RLock()
        pool.pool_dir = Path("unused")
        pool._stop = threading.Event()
        pool._servers = {}
        pool._specs = {}
        pool._active_runs = {}
        pool._completed_runs = set()
        pool._fenced = {}
        pool.max_servers = 1
        pool.hang_timeout_s = 0.01
        pool.watchdog_interval_s = 0
        pool.idle_ttl_s = 0
        pool.allocator = mock.Mock()
        pool.allocator.allocate.return_value = wp.PlotLease(1, "a", 64, 64, 1024, 64, 1024)
        pool.allocator.translate_command.side_effect = lambda line, plot: line
        pool._record_event = mock.Mock()
        if not durable:
            pool._record_server = mock.Mock()
            pool._fenced_reason = lambda key: pool._fenced.get(key)
            pool._claim_record = mock.Mock()
            pool._complete_record = mock.Mock()
        return pool

    @staticmethod
    def server(key="a", *, pid=101, started_at=10.0, directory="owned-a"):
        return types.SimpleNamespace(
            server_key=key, kind="native", stream=wp.fs.LineStream(),
            port=31000, rcon_port=None, boot_s=0.1, last_used_at=0, runs_served=0, held_bots=[],
            started_at=started_at, run_dir=Path(directory), restarts=0,
            last_health_at=0, last_rtt_ms=0, last_tps=20,
            proc=types.SimpleNamespace(pid=pid), is_alive=mock.Mock(return_value=True), stop=mock.Mock(),
        )

    @staticmethod
    def memory_db():
        # Share one in-memory database across synthetic pool owners; the
        # returned handle deliberately keeps the database alive across calls.
        connection = sqlite3.connect(":memory:", isolation_level=None)
        connection.row_factory = sqlite3.Row
        connection.executescript(wp.POOL_SCHEMA)
        handle = mock.Mock()
        handle.execute.side_effect = connection.execute
        handle.commit.side_effect = connection.commit
        handle.rollback.side_effect = connection.rollback
        return connection, handle

    def test_exclusive_generation_lease_blocks_active_acquire_eviction_and_watchdog(self):
        pool = self.pool()
        srv = self.server()
        pool._servers["a"] = srv
        with pool._lease_server(srv):
            with self.assertRaisesRegex(RuntimeError, "active execution lease"):
                with pool._lease_server(srv):
                    self.fail("second caller acquired active lease")
            with self.assertRaisesRegex(RuntimeError, "active execution lease"):
                pool._acquire_server("a", {})
            with self.assertRaisesRegex(RuntimeError, "no safe eviction"):
                pool._evict_lru_if_needed()
            with self.assertRaisesRegex(RuntimeError, "active or fenced"):
                pool._retire_server("a", reason="idle_ttl")
            stop = pool._stop
            pool._stop = mock.Mock()
            pool._stop.wait.side_effect = [False, True]
            pool._stop.is_set.return_value = False
            try:
                pool._watchdog_loop()
            finally:
                pool._stop = stop
            srv.stop.assert_not_called()
            pool._record_warm_run(srv, True, 0.0, [])
        self.assertEqual(pool._active_runs, {})
        pool._servers["a"] = self.server()
        with self.assertRaisesRegex(RuntimeError, "stale"):
            with pool._lease_server(srv):
                self.fail("retired generation acquired lease")

    def test_watchdog_crash_restart_is_a_healthy_hit_for_the_next_acquire(self):
        # Drive exactly one watchdog iteration on synthetic generations. No
        # thread, process, socket or real retirement/spawn is used.
        pool = self.pool()
        pool.idle_ttl_s = 600
        pool.min_tps = 5.0
        dead = self.server()
        dead.last_used_at = 100.0
        dead.is_alive.return_value = False
        dead.health_check = mock.Mock(return_value=(False, 0.0, 0.0, "exited"))
        fresh = self.server(pid=102, started_at=101.0, directory="owned-a-next")
        fresh.health_check = mock.Mock(return_value=(True, 1.0, 20.0, "ok"))
        spec = {"kind": "native"}
        pool._servers["a"] = dead
        pool._specs["a"] = spec

        def retire(key, *, reason):
            self.assertIs(pool._servers.pop(key), dead)

        def spawn(key, supplied_spec, *, restarts=0):
            self.assertEqual(key, "a")
            self.assertIs(supplied_spec, spec)
            self.assertNotIn(key, pool._servers)
            fresh.restarts = restarts
            pool._servers[key] = fresh
            return fresh

        pool._retire_server = mock.Mock(side_effect=retire)
        pool._spawn_from_spec = mock.Mock(side_effect=spawn)
        pool._stop = mock.Mock()
        pool._stop.wait.side_effect = [False, True]
        pool._stop.is_set.return_value = False

        with mock.patch.object(wp.time, "time", return_value=101.0):
            pool._watchdog_loop()
            self.assertFalse(dead.is_alive())
            self.assertIs(pool._servers["a"], fresh)
            acquired, hit = pool._acquire_server("a", spec)

        self.assertTrue(hit)
        self.assertIs(acquired, fresh)
        self.assertIsNot(acquired, dead)
        self.assertTrue(fresh.is_alive())
        self.assertEqual(fresh.restarts, 1)
        dead.health_check.assert_called_once()
        fresh.health_check.assert_called_once()
        pool._retire_server.assert_called_once_with("a", reason="watchdog_restart: exited")
        pool._spawn_from_spec.assert_called_once_with("a", spec, restarts=1)
        pool._record_server.assert_called_once_with(fresh, "ready")

    def test_lru_chooses_idle_not_the_older_active_server(self):
        pool = self.pool()
        pool.max_servers = 2
        active, idle = self.server(), self.server("b")
        pool._servers = {"a": active, "b": idle}
        pool._retire_server = mock.Mock(side_effect=lambda key, **_: pool._servers.pop(key))
        with pool._lease_server(active):
            active.last_used_at = 1
            idle.last_used_at = 100
            pool._evict_lru_if_needed()
            pool._record_warm_run(active, True, 0.0, [])
        pool._retire_server.assert_called_once_with("b", reason="lru_eviction")

    def test_failed_retirement_preserves_handle_and_fences_reuse(self):
        pool = self.pool()
        srv = self.server()
        pool._servers["a"] = srv
        srv.stop.side_effect = TimeoutError("unconfirmed")
        with self.assertRaises(TimeoutError):
            pool._retire_server("a", reason="crash")
        self.assertIs(pool._servers["a"], srv)
        self.assertIsNotNone(srv.proc)
        self.assertIn("a", pool._fenced)
        pool.allocator.clear_server_leases.assert_not_called()
        pool._record_server.assert_called_once_with(srv, "fenced")
        with self.assertRaisesRegex(RuntimeError, "fenced"):
            pool._acquire_server("a", {})

    def test_ordered_reset_reply_and_cleanup_failure_hold_plot(self):
        pool = self.pool()
        srv = self.server()
        pool._servers["a"] = srv
        plot = pool.allocator.allocate.return_value
        pool.allocator.reset_commands.return_value = ["forceload add 1024 1024", "kill @e"]
        def respond(cmd):
            if cmd.startswith("say "):
                srv.stream.append("[Server] " + cmd[4:])
        srv.send_command = mock.Mock(side_effect=respond)
        pool._reset_plot(srv, plot, release_forceload=False)
        self.assertEqual(srv.send_command.call_count, 3)
        srv.send_command.side_effect = None
        pool.hang_timeout_s = 0
        with self.assertRaisesRegex(RuntimeError, "lacks ordered reply"):
            pool._reset_plot(srv, plot, release_forceload=True)
        pool._reset_plot = mock.Mock(side_effect=[None, RuntimeError("no cleanup reply")])
        result = pool.run_probe_commands(srv, [], job_id="fake", warm_hit=True)
        self.assertFalse(result["ok"])
        self.assertIn("a", pool._fenced)
        self.assertIn("cleanup unconfirmed", " ".join(result["failures"]))
        pool.allocator.release.assert_not_called()
        with self.assertRaisesRegex(RuntimeError, "fenced"):
            pool._acquire_server("a", {})

    def test_reject_log_and_unsupported_directives_refused_before_warm_acquire(self):
        pool = self.pool()
        pool.get_or_start_native = mock.Mock()
        lines = ["start", "reject-log forbidden", "stop"]
        with (mock.patch.object(Path, "read_text", return_value="\n".join(lines)),
              mock.patch.object(wp.fs, "read_strict_scenario", return_value=(lines, {}))):
            with self.assertRaisesRegex(ValueError, "reject-log requires"):
                pool.run_native_scenario(Path("unused"), server_exe=Path("unused"), bot_exe=Path("unused"))
        pool.get_or_start_native.assert_not_called()
        with mock.patch.object(wp.fs, "read_strict_scenario", return_value=(["start", "unknown-directive", "stop"], {})):
            with self.assertRaisesRegex(ValueError, "unsupported warm directive"):
                wp._warm_native_lines(Path("unused"))
        with self.assertRaisesRegex(ValueError, "reject-log requires"):
            pool.run_probe_commands(self.server(), ["reject-log forbidden"], job_id="fake", warm_hit=True)
        with self.assertRaisesRegex(ValueError, "invalid warm probe wait"):
            pool.run_probe_commands(self.server(), ["wait nan"], job_id="fake", warm_hit=True)

    def test_native_ack_is_new_bot_incarnation_and_multiplicity_bound(self):
        command = "expect slot 0 minecraft:stone 1"
        ack = "[bot] did: " + command
        class FakeThread:
            keep_alive = False
            def __init__(self, *, target, args, daemon):
                self.target, self.args = target, args
            def start(self):
                self.target(*self.args)
            def join(self, timeout):
                pass
            def is_alive(self):
                return self.keep_alive

        def proc(acknowledgements, boot_lines):
            p = mock.Mock()
            p.stdout, p.stderr = list(boot_lines), []
            p.returncode = None
            p.poll.side_effect = lambda: p.returncode
            p.acks = iter(acknowledgements)
            p.sink = None
            def write(line):
                if line.startswith("expect "):
                    receipt = next(p.acks, None)
                    if receipt is not None:
                        p.sink.append(receipt)
            def wait(timeout):
                p.returncode = 0
                return 0
            p.stdin.write.side_effect = write
            p.wait.side_effect = wait
            return p

        def run(alpha_acks, beta_boot, repeat=False, undrained=False, alpha_boot=()):
            FakeThread.keep_alive = undrained
            pool = self.pool()
            srv = self.server()
            srv.stream.append(ack)  # historical run must never credit alpha
            pool._servers["a"] = srv
            pool._reset_plot = mock.Mock()
            expanded = ["start", "botstart alpha", "bot " + command]
            if repeat:
                expanded.append("bot " + command)
            expanded += ["botstart beta", "stop"]
            alpha, beta = proc(alpha_acks, alpha_boot), proc([], beta_boot)
            def pump(pipe, sink):
                for p in (alpha, beta):
                    if pipe is p.stdout or pipe is p.stderr:
                        p.sink = sink
                for line in pipe:
                    sink.append(line)
            with (mock.patch.object(wp.subprocess, "Popen", side_effect=[alpha, beta]),
                  mock.patch.object(wp.threading, "Thread", FakeThread),
                  mock.patch.object(wp.fs, "_pump_stream", side_effect=pump)):
                with pool._lease_server(srv):
                    result = pool._run_warm_native(srv, True, Path("fake"), expanded, Path("unused"),
                                                   False, wp.TierDecision("warm", ("fake",)))
            if undrained:
                self.assertIn("a", pool._fenced)
                self.assertEqual(len(srv.held_bots), 2)
                pool.allocator.release.assert_not_called()
                pool._reset_plot.assert_called_once()
            return result

        wrong_bot = run([], [ack])
        self.assertFalse(wrong_bot["ok"])
        self.assertIn("bot alpha expect unacknowledged: " + command, wrong_bot["failures"])
        positive = run([ack], [])
        self.assertTrue(positive["ok"])
        self.assertTrue(positive["exploratory"])
        self.assertFalse(positive["qualification"])
        before_command = run([], [], alpha_boot=[ack])
        self.assertFalse(before_command["ok"])
        double = run([ack], [ack], repeat=True)
        self.assertFalse(double["ok"])
        self.assertEqual(double["failures"].count("bot alpha expect unacknowledged: " + command), 1)
        uncertain = run([ack], [], undrained=True)
        self.assertFalse(uncertain["ok"])
        self.assertIn("cleanup unconfirmed", " ".join(uncertain["failures"]))

    def test_bot_undrained_reader_is_failure(self):
        proc = mock.Mock(returncode=0)
        proc.poll.return_value = 0
        thread = mock.Mock()
        thread.is_alive.return_value = True
        with self.assertRaisesRegex(RuntimeError, "output remains undrained"):
            wp._drain_warm_bot(proc, [thread])

    def test_inherently_cold_scene_keeps_existing_cold_dispatch(self):
        pool = self.pool()
        pool.get_or_start_native = mock.Mock()
        receipt = types.SimpleNamespace(passed=True, elapsed_s=0.0, failures=[], log_path=None)
        with (mock.patch.object(Path, "read_text", return_value="start frozen\nreject-log forbidden\nstop\n"),
              mock.patch.object(wp.fs, "run_scenario", return_value=receipt) as cold):
            result = pool.run_native_scenario(Path("unused"), server_exe=Path("unused"), bot_exe=Path("unused"))
        self.assertEqual(result["tier"], "cold")
        cold.assert_called_once()
        pool.get_or_start_native.assert_not_called()

    def test_start_and_active_reservations_refuse_other_pool_generations(self):
        conn, db = self.memory_db()
        self.addCleanup(conn.close)
        first, second = self.pool(durable=True), self.pool(durable=True)
        srv = self.server()
        second._spawn_from_spec = mock.Mock()
        with mock.patch.object(wp, "connect_pool_db", return_value=db):
            first._reserve_start("a", "native", srv.run_dir, srv.started_at, 0)
            with self.assertRaisesRegex(RuntimeError, "unresolved prior owner"):
                second._reserve_start("a", "native", Path("other"), 11.0, 0)
            with self.assertRaisesRegex(RuntimeError, "fenced"):
                second._acquire_server("a", {})
            second._spawn_from_spec.assert_not_called()
            # A different pool's lost/failed reservation cannot fence this one.
            second._fence_start("a", Path("other"), 11.0, None)
            second._fenced.clear()
            self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "starting")
            first._promote_start(srv)
            first._servers["a"] = srv
            self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "ready")
            self.assertIn("independent recovery", second._fenced_reason("a"))
            with first._lease_server(srv):
                self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "active")
                self.assertIn("independent recovery", second._fenced_reason("a"))
                foreign = self.server(pid=202, started_at=11.0, directory="other")
                with self.assertRaises(RuntimeError):
                    second._claim_record(foreign)
                with self.assertRaises(RuntimeError):
                    second._complete_record(foreign)
                with self.assertRaises(RuntimeError):
                    second._record_server(foreign, "fenced")
                self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "active")
                first._record_warm_run(srv, True, 0.0, [])
            self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "ready")
            # Simulate a crashed owner after acquiring a durable lease, with no
            # in-memory lease or terminal receipt to its new pool.
            first._claim_record(srv)
            self.assertIn("independent recovery", second._fenced_reason("a"))
            self.assertIn("independent recovery", first._fenced_reason("a"))
            self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "active")

    def test_failed_receipt_and_foreign_retirement_never_clear_record(self):
        conn, db = self.memory_db()
        self.addCleanup(conn.close)
        pool = self.pool(durable=True)
        srv = self.server()
        with mock.patch.object(wp, "connect_pool_db", return_value=db):
            pool._reserve_start("a", "native", srv.run_dir, srv.started_at, 0)
            pool._promote_start(srv)
            pool._servers["a"] = srv
            # No result receipt: exiting the local context is not a proof.
            with pool._lease_server(srv):
                pass
            self.assertEqual(conn.execute("SELECT status FROM warm_servers").fetchone()[0], "fenced")
            self.assertIn("a", pool._fenced)
            with self.assertRaisesRegex(RuntimeError, "fenced"):
                pool._acquire_server("a", {})
            # Separate generation for retirement. Change the DB owner during
            # a fake observed terminal stop to prove deletion is conditional.
            other = self.server("b", pid=303, started_at=20.0, directory="owned-b")
            pool._reserve_start("b", "native", other.run_dir, other.started_at, 0)
            pool._promote_start(other)
            pool._servers["b"] = other
            conn.execute("INSERT INTO warm_plots(server_key,chunk_x,chunk_z,origin_x,origin_y,origin_z) VALUES ('b',1,1,16,64,16)")
            def stop():
                other.proc = None
                conn.execute("UPDATE warm_servers SET pid=404,run_dir='foreign' WHERE server_key='b'")
            other.stop.side_effect = stop
            with self.assertRaisesRegex(RuntimeError, "retirement lost its exact record"):
                pool._retire_server("b", reason="fake")
            self.assertEqual(conn.execute("SELECT pid FROM warm_servers WHERE server_key='b'").fetchone()[0], 404)
            self.assertEqual(conn.execute("SELECT COUNT(*) FROM warm_plots WHERE server_key='b'").fetchone()[0], 1)
            self.assertIs(pool._servers["b"], other)

    def test_start_reservation_refusal_precedes_process_preparation(self):
        conn, db = self.memory_db()
        self.addCleanup(conn.close)
        first, second = self.pool(durable=True), self.pool(durable=True)
        with (mock.patch.object(wp, "connect_pool_db", return_value=db),
              mock.patch.object(wp.tempfile, "mkdtemp", return_value="unused-new"),
              mock.patch.object(wp, "WarmServer") as spawn,
              mock.patch.object(wp, "_find_free_port") as port):
            first._reserve_start("a", "custom", Path("prior"), 5.0, 0)
            with self.assertRaisesRegex(RuntimeError, "unresolved prior owner"):
                second._spawn_from_spec("a", {"kind": "custom", "command": ["unused"]})
        spawn.assert_not_called()
        port.assert_not_called()

    def test_classification_refuses_aliased_input_before_read(self):
        with (mock.patch.object(wp.fs, "no_symlink_path", side_effect=ValueError("aliased path")),
              mock.patch.object(Path, "read_text") as read):
            with self.assertRaisesRegex(ValueError, "aliased path"):
                wp.classify_scenario_tier(Path("unused"))
        read.assert_not_called()


if __name__ == "__main__":
    unittest.main()
