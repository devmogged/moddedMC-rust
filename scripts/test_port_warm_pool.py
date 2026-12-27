"""Tests for persistent warm server pool, spatial plot allocator, RCON, watchdogs, and tier routing."""

import json
import os
from pathlib import Path
import socketserver
import struct
import sys
import tempfile
import threading
import time
import unittest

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
            pool = wp.WarmServerPool(root / "pool", max_servers=2, watchdog_interval_s=0.2, hang_timeout_s=2.0)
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
                srv3, hit3 = pool._acquire_server("key-v1", spec_v1)
                self.assertFalse(hit3)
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


if __name__ == "__main__":
    unittest.main()
