#!/usr/bin/env python3
"""Persistent warm Java oracle + native server pool with spatial plot isolation and watchdogs.

Supports two execution tiers without weakening strict qualification:
  - Tier 1 (warm): isolated behavioral probes and single-boot mechanic checks run on a
    long-lived warm server keyed by binary/mod/config content hash, isolated into unique
    chunk-aligned (x, z) plots cleared before and after each run.
  - Tier 2 (cold): startup/boot proofs, save/load persistence, crash recovery, custom configs,
    datapacks, explicit seeds, and strict qualification always cold-boot a fresh server.
"""

from __future__ import annotations

import argparse
from contextlib import closing
import dataclasses
import hashlib
import hmac
import json
import math
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import socketserver
import sqlite3
import struct
import subprocess
import sys
import tempfile
import threading
import time
from typing import Any

import fast_scenario as fs
import port_capacity

POOL_SCHEMA = """
CREATE TABLE IF NOT EXISTS warm_servers (
    server_key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    pid INTEGER NOT NULL,
    port INTEGER NOT NULL,
    rcon_port INTEGER,
    status TEXT NOT NULL,
    started_at REAL NOT NULL,
    last_used_at REAL NOT NULL,
    last_health_at REAL,
    last_rtt_ms REAL,
    last_tps REAL,
    runs_served INTEGER NOT NULL DEFAULT 0,
    restarts INTEGER NOT NULL DEFAULT 0,
    run_dir TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS warm_plots (
    plot_id INTEGER PRIMARY KEY,
    server_key TEXT NOT NULL,
    chunk_x INTEGER NOT NULL,
    chunk_z INTEGER NOT NULL,
    origin_x INTEGER NOT NULL,
    origin_y INTEGER NOT NULL,
    origin_z INTEGER NOT NULL,
    leased_by TEXT,
    leased_at REAL,
    uses INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS warm_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at REAL NOT NULL,
    event TEXT NOT NULL,
    server_key TEXT,
    kind TEXT,
    tier TEXT,
    warm_hit INTEGER,
    elapsed_s REAL,
    detail TEXT
);
CREATE INDEX IF NOT EXISTS idx_warm_events_at ON warm_events(at);
CREATE INDEX IF NOT EXISTS idx_warm_plots_server ON warm_plots(server_key, leased_by);
"""

JAVA_READY_RE = re.compile(r"Done \([0-9.,]+s\)! For help, type|Started server; took")
TPS_MSPT_RE = re.compile(r"(?:mean tick time|average tick time|MSPT)[^0-9]*([0-9]+(?:\.[0-9]+)?)\s*ms", re.IGNORECASE)
TPS_VALUE_RE = re.compile(r"(?:overall|mean)\s*tps[:=\s]+([0-9]+(?:\.[0-9]+)?)", re.IGNORECASE)
PLOT_EXPR_RE = re.compile(r"\$\{PLOT_([XYZ])([+-]\d+)?\}")

# Tier 2 (cold) indicators: scenarios requiring fresh boot, persistence, crashes, or global state.
_COLD_VERBS = frozenset({
    "restart", "crash", "start-crash", "recover-crash", "await-crash",
    "config", "config-file", "config-update", "datapack", "world-file",
    "client-config-file", "expect-exit",
})
_BOOT_LOG_PATTERNS = (
    "moddedmc: loaded", "Started server", "Done (", "registration failed",
    "failed to register", "All plugins unloaded",
)

# Source RCON packet types.
_RCON_AUTH = 3
_RCON_AUTH_RESPONSE = 2
_RCON_EXEC = 2
_RCON_RESPONSE = 0
_RCON_MAX_PACKET = 1 << 20

# Safe per-/fill volume limit in Minecraft (32,768 blocks).
_MAX_FILL_VOLUME = 32768


def _pool_dir(pool_dir: Path | str | None = None) -> Path:
    if pool_dir is not None:
        path = Path(pool_dir).resolve()
    elif env_dir := os.environ.get("MMC_WARM_POOL_DIR", "").strip():
        path = Path(env_dir).resolve()
    elif qdir := os.environ.get("MMC_PORT_QUEUE_DIR", "").strip():
        path = Path(qdir).resolve() / "warm-pool"
    else:
        uid = os.getuid() if hasattr(os, "getuid") else "user"
        path = Path(tempfile.gettempdir()) / f"moddedmc-port-queue-{uid}" / "warm-pool"
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    if path.is_symlink():
        raise OSError(f"unsafe symlink warm pool directory: {path}")
    return path


def connect_pool_db(pool_dir: Path | str | None = None) -> sqlite3.Connection:
    pdir = _pool_dir(pool_dir)
    conn = sqlite3.connect(str(pdir / "pool.db"), timeout=15.0, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=NORMAL")
    conn.execute("PRAGMA busy_timeout=10000")
    conn.executescript(POOL_SCHEMA)
    return conn


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def _fast_file_fingerprint(path: Path) -> str:
    resolved = path.resolve(strict=True)
    st = resolved.stat()
    if st.st_size <= 64 << 20:
        return _sha256_file(resolved)
    return f"stat:{st.st_size}:{st.st_mtime_ns}"


def native_server_key(
    server_exe: Path,
    mods: list[Path],
    *,
    asset_jars: list[Path] | None = None,
    seed: str | None = "12345",
    view_distance: int = 4,
    simulation_distance: int | None = 4,
    compression: bool = False,
) -> str:
    """Content hash key for a warm native pack-dev server."""
    payload = {
        "kind": "native",
        "server": _fast_file_fingerprint(Path(server_exe)),
        "mods": sorted((Path(m).name, _fast_file_fingerprint(Path(m))) for m in mods),
        "asset_jars": sorted((Path(j).name, _fast_file_fingerprint(Path(j))) for j in (asset_jars or ())),
        "seed": str(seed) if seed is not None else "12345",
        "view_distance": int(view_distance),
        "simulation_distance": None if simulation_distance is None else int(simulation_distance),
        "compression": bool(compression),
    }
    raw = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return "native-" + hashlib.sha256(raw).hexdigest()[:20]


def java_oracle_key(oracle_json: Path) -> str:
    """Content hash key for a warm modded Java oracle server from oracle.json."""
    desc_path = Path(oracle_json).resolve(strict=True)
    desc = json.loads(desc_path.read_text(encoding="utf-8-sig"))
    base = desc_path.parent
    mods_hashes = []
    mods_dir_rel = desc.get("directories", {}).get("mods")
    if mods_dir_rel:
        mods_dir = (base / mods_dir_rel).resolve()
        if mods_dir.is_dir():
            for entry in sorted(mods_dir.iterdir()):
                if entry.is_file() and entry.suffix.lower() == ".jar":
                    mods_hashes.append((entry.name, _fast_file_fingerprint(entry)))
    java_path = desc.get("java")
    java_fp = ""
    if java_path:
        jp = Path(java_path)
        if not jp.is_absolute():
            jp = (base / jp).resolve()
        if jp.is_file():
            st = jp.stat()
            java_fp = f"{jp}:{st.st_size}:{st.st_mtime_ns}"
    payload = {
        "kind": "java_oracle",
        "descriptor": _sha256_file(desc_path),
        "minecraft": desc.get("minecraft", ""),
        "java": java_fp,
        "args": desc.get("args", []),
        "mods": mods_hashes,
    }
    raw = json.dumps(payload, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return "java-" + hashlib.sha256(raw).hexdigest()[:20]


@dataclasses.dataclass(frozen=True)
class TierDecision:
    tier: str  # "warm" or "cold"
    reasons: tuple[str, ...]


def classify_scenario_tier(
    scenario_path: Path | None = None,
    *,
    lines: list[str] | None = None,
    strict_proof: bool = False,
    forced_tier: str | None = None,
) -> TierDecision:
    """Classify a scenario into Tier 1 (warm pool) or Tier 2 (cold boot).

    Tier 2 is automatically selected for scenarios needing startup/boot proofs,
    save/load persistence, crash recovery, custom configs/datapacks, or explicit seeds.
    """
    if forced_tier in ("warm", "cold"):
        if strict_proof and forced_tier == "warm":
            return TierDecision("cold", ("strict_proof requires cold boot",))
        return TierDecision(forced_tier, (f"explicit --tier {forced_tier}",))
    if strict_proof:
        return TierDecision("cold", ("strict_proof requires cold boot",))

    raw_lines: list[str]
    if lines is not None:
        raw_lines = list(lines)
    elif scenario_path is not None:
        raw_lines = Path(scenario_path).read_text(encoding="utf-8-sig").splitlines()
    else:
        raise ValueError("supply scenario_path or lines")

    reasons: list[str] = []
    starts = 0
    stops = 0
    for raw in raw_lines:
        stripped = raw.strip()
        if not stripped:
            continue
        if stripped.startswith("#"):
            lower = stripped.lower()
            if re.search(r"#\s*tier\s*:\s*cold\b", lower):
                reasons.append("header declares # tier: cold")
            if re.search(r"\s-seed\s+(-?\d+)\b", lower):
                reasons.append("explicit -Seed requires world isolation")
            continue
        parts = stripped.split(None, 1)
        verb = parts[0].lower()
        arg = parts[1] if len(parts) > 1 else ""
        if verb == "start":
            starts += 1
            if arg.strip().lower() == "frozen":
                reasons.append("start frozen requires cold tick-freeze boot")
        elif verb == "stop":
            stops += 1
            if arg.strip():
                reasons.append(f"stop {arg.strip()} requires cold lifecycle")
        elif verb in _COLD_VERBS:
            reasons.append(f"verb {verb} requires cold boot")
        elif verb in ("expect", "expect-all", "await", "await-all", "reject-log"):
            if any(pat.lower() in arg.lower() for pat in _BOOT_LOG_PATTERNS):
                reasons.append(f"{verb} inspects server boot/registration log")
        elif verb == "steps":
            # Expand helper steps if scenario_path is available so we don't miss cold verbs.
            helper_name = arg.strip()
            if scenario_path is not None and re.fullmatch(r"[a-z][a-z0-9_-]{0,79}", helper_name):
                helper = fs.ROOT / "tests" / "fixtures" / "scenario-steps" / f"{helper_name}.txt"
                if helper.is_file():
                    sub = classify_scenario_tier(lines=helper.read_text(encoding="utf-8-sig").splitlines())
                    if sub.tier == "cold":
                        reasons.extend(f"steps {helper_name}: {r}" for r in sub.reasons)

    if starts > 1 or stops > 1:
        reasons.append(f"multi-boot persistence ({starts} starts, {stops} stops)")

    if reasons:
        return TierDecision("cold", tuple(dict.fromkeys(reasons)))
    return TierDecision("warm", ("isolated single-boot behavioral check",))


class RconError(RuntimeError):
    """Source RCON transport or authentication failure."""


class RconClient:
    """Minimal pure-Python Source RCON client for persistent Java/native server RPC."""

    def __init__(self, host: str, port: int, password: str, *, timeout: float = 10.0) -> None:
        self.host = host
        self.port = int(port)
        self.password = password
        self.timeout = float(timeout)
        self._sock: socket.socket | None = None
        self._req_id = 0
        self._lock = threading.Lock()

    def connect(self) -> None:
        with self._lock:
            self._close_unlocked()
            sock = socket.create_connection((self.host, self.port), timeout=self.timeout)
            sock.settimeout(self.timeout)
            self._sock = sock
            req_id = self._next_id()
            self._send_packet(req_id, _RCON_AUTH, self.password)
            # Some servers emit an empty RESPONSE_VALUE before AUTH_RESPONSE.
            for _ in range(2):
                resp_id, resp_type, _ = self._recv_packet()
                if resp_type == _RCON_AUTH_RESPONSE:
                    if resp_id == -1 or resp_id != req_id:
                        self._close_unlocked()
                        raise RconError("RCON authentication failed")
                    return
            self._close_unlocked()
            raise RconError("RCON server did not send auth response")

    def command(self, cmd: str, *, timeout: float | None = None) -> str:
        with self._lock:
            if self._sock is None:
                raise RconError("RCON client is not connected")
            old_timeout = self._sock.gettimeout()
            if timeout is not None:
                self._sock.settimeout(timeout)
            try:
                req_id = self._next_id()
                self._send_packet(req_id, _RCON_EXEC, cmd)
                # Send a zero-length sentinel packet so multi-packet responses terminate cleanly.
                sentinel_id = self._next_id()
                self._send_packet(sentinel_id, _RCON_RESPONSE, "")
                chunks: list[str] = []
                while True:
                    resp_id, _, body = self._recv_packet()
                    if resp_id == req_id:
                        chunks.append(body)
                    elif resp_id == sentinel_id:
                        break
                    else:
                        raise RconError(f"unexpected RCON packet id {resp_id}")
                return "".join(chunks)
            finally:
                if self._sock is not None:
                    self._sock.settimeout(old_timeout)

    def close(self) -> None:
        with self._lock:
            self._close_unlocked()

    def _close_unlocked(self) -> None:
        if self._sock is not None:
            try:
                self._sock.close()
            except OSError:
                pass
            self._sock = None

    def _next_id(self) -> int:
        self._req_id = (self._req_id % 0x7FFFFFF0) + 1
        return self._req_id

    def _send_packet(self, req_id: int, pkt_type: int, payload: str) -> None:
        assert self._sock is not None
        data = payload.encode("utf-8")
        body = struct.pack("<ii", req_id, pkt_type) + data + b"\x00\x00"
        frame = struct.pack("<i", len(body)) + body
        self._sock.sendall(frame)

    def _recv_exact(self, n: int) -> bytes:
        assert self._sock is not None
        buf = bytearray()
        while len(buf) < n:
            chunk = self._sock.recv(n - len(buf))
            if not chunk:
                raise RconError("RCON connection closed unexpectedly")
            buf.extend(chunk)
        return bytes(buf)

    def _recv_packet(self) -> tuple[int, int, str]:
        length = struct.unpack("<i", self._recv_exact(4))[0]
        if length < 10 or length > _RCON_MAX_PACKET:
            raise RconError(f"invalid RCON packet length: {length}")
        raw = self._recv_exact(length)
        req_id, pkt_type = struct.unpack("<ii", raw[:8])
        payload = raw[8:-2].decode("utf-8", errors="replace")
        return req_id, pkt_type, payload


@dataclasses.dataclass(frozen=True)
class PlotLease:
    plot_id: int
    server_key: str
    chunk_x: int
    chunk_z: int
    origin_x: int
    origin_y: int
    origin_z: int
    size_chunks: int = 2
    clear_height: int = 32

    @property
    def width(self) -> int:
        return self.size_chunks * 16

    @property
    def max_x(self) -> int:
        return self.origin_x + self.width - 1

    @property
    def max_z(self) -> int:
        return self.origin_z + self.width - 1

    @property
    def max_y(self) -> int:
        return self.origin_y + self.clear_height - 1

    def to_dict(self) -> dict[str, Any]:
        return dataclasses.asdict(self)


class SpatialPlotAllocator:
    """Chunk-aligned (x, z) plot allocator ensuring spatial isolation between test runs.

    Plots are spaced `stride_chunks` apart (default 16 chunks = 256 blocks) starting at
    chunk `(64, 64)` -> block `(1024, 1024)`, leaving 14 unloaded buffer chunks between
    every pair of adjacent arenas so neighbor updates, redstone, and entities never leak.
    """

    def __init__(
        self,
        pool_dir: Path | str | None = None,
        *,
        origin_chunk: int = 64,
        stride_chunks: int = 16,
        size_chunks: int = 2,
        origin_y: int = 64,
        clear_height: int = 32,
        grid_width: int = 16,
    ) -> None:
        if stride_chunks <= size_chunks:
            raise ValueError("stride_chunks must exceed size_chunks to preserve buffer chunks")
        self.pool_dir = _pool_dir(pool_dir)
        self.origin_chunk = int(origin_chunk)
        self.stride_chunks = int(stride_chunks)
        self.size_chunks = int(size_chunks)
        self.origin_y = int(origin_y)
        self.clear_height = int(clear_height)
        self.grid_width = int(grid_width)
        self._lock = threading.Lock()

    def _coords_for_slot(self, slot_index: int) -> tuple[int, int, int, int]:
        gx = slot_index % self.grid_width
        gz = slot_index // self.grid_width
        cx = self.origin_chunk + gx * self.stride_chunks
        cz = self.origin_chunk + gz * self.stride_chunks
        return cx, cz, cx * 16, cz * 16

    def allocate(self, server_key: str, job_id: str) -> PlotLease:
        now = time.time()
        with self._lock, closing(connect_pool_db(self.pool_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            row = conn.execute(
                "SELECT * FROM warm_plots WHERE server_key = ? AND leased_by IS NULL "
                "ORDER BY uses ASC, plot_id ASC LIMIT 1",
                (server_key,),
            ).fetchone()
            if row is not None:
                conn.execute(
                    "UPDATE warm_plots SET leased_by = ?, leased_at = ?, uses = uses + 1 WHERE plot_id = ?",
                    (job_id, now, row["plot_id"]),
                )
                conn.commit()
                return PlotLease(
                    plot_id=row["plot_id"], server_key=server_key,
                    chunk_x=row["chunk_x"], chunk_z=row["chunk_z"],
                    origin_x=row["origin_x"], origin_y=row["origin_y"], origin_z=row["origin_z"],
                    size_chunks=self.size_chunks, clear_height=self.clear_height,
                )
            existing_count = conn.execute(
                "SELECT COUNT(*) FROM warm_plots WHERE server_key = ?", (server_key,),
            ).fetchone()[0]
            cx, cz, ox, oz = self._coords_for_slot(existing_count)
            cur = conn.execute(
                "INSERT INTO warm_plots (server_key, chunk_x, chunk_z, origin_x, origin_y, origin_z, "
                "leased_by, leased_at, uses) VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1)",
                (server_key, cx, cz, ox, self.origin_y, oz, job_id, now),
            )
            plot_id = cur.lastrowid
            conn.commit()
            return PlotLease(
                plot_id=int(plot_id), server_key=server_key,
                chunk_x=cx, chunk_z=cz, origin_x=ox, origin_y=self.origin_y, origin_z=oz,
                size_chunks=self.size_chunks, clear_height=self.clear_height,
            )

    def release(self, plot_id: int) -> None:
        with self._lock, closing(connect_pool_db(self.pool_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute("UPDATE warm_plots SET leased_by = NULL, leased_at = NULL WHERE plot_id = ?", (plot_id,))
            conn.commit()

    def clear_server_leases(self, server_key: str) -> None:
        with self._lock, closing(connect_pool_db(self.pool_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute("DELETE FROM warm_plots WHERE server_key = ?", (server_key,))
            conn.commit()

    @staticmethod
    def reset_commands(plot: PlotLease, *, release_forceload: bool = False) -> list[str]:
        """Generate bounded vanilla commands to clear blocks and entities in a plot."""
        x0, y0, z0 = plot.origin_x, plot.origin_y, plot.origin_z
        x1, y1, z1 = plot.max_x, plot.max_y, plot.max_z
        dx, dy, dz = x1 - x0, y1 - y0, z1 - z0
        cmds = [
            f"forceload add {x0} {z0} {x1} {z1}",
            f"kill @e[type=!minecraft:player,x={x0},y={y0 - 2},z={z0},dx={dx},dy={dy + 4},dz={dz}]",
        ]
        # Split air clear into horizontal slabs <= 32,768 blocks each.
        footprint = (dx + 1) * (dz + 1)
        max_slab_h = max(1, _MAX_FILL_VOLUME // max(1, footprint))
        cur_y = y0
        while cur_y <= y1:
            top_y = min(y1, cur_y + max_slab_h - 1)
            cmds.append(f"fill {x0} {cur_y} {z0} {x1} {top_y} {z1} minecraft:air")
            cur_y = top_y + 1
        cmds.append(f"fill {x0} {y0 - 1} {z0} {x1} {y0 - 1} {z1} minecraft:stone")
        # Clear any item drops created by breaking blocks during fill.
        cmds.append(f"kill @e[type=minecraft:item,x={x0},y={y0 - 2},z={z0},dx={dx},dy={dy + 4},dz={dz}]")
        if release_forceload:
            cmds.append(f"forceload remove {x0} {z0} {x1} {z1}")
        return cmds

    @staticmethod
    def translate_command(cmd: str, plot: PlotLease) -> str:
        """Substitute ${PLOT_X}, ${PLOT_Y}, ${PLOT_Z} (with optional +N/-N offsets)."""
        base = {"X": plot.origin_x, "Y": plot.origin_y, "Z": plot.origin_z}

        def repl(match: re.Match[str]) -> str:
            axis = match.group(1)
            delta = int(match.group(2)) if match.group(2) else 0
            return str(base[axis] + delta)

        return PLOT_EXPR_RE.sub(repl, cmd)


def _link_or_copy_dir(source: Path, target: Path) -> None:
    if target.exists() or target.is_symlink():
        return
    try:
        os.symlink(source, target, target_is_directory=True)
    except OSError:
        shutil.copytree(source, target, symlinks=False)


def _find_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return int(s.getsockname()[1])


class WarmServer:
    """A single persistent native pack-dev or modded Java oracle server instance."""

    def __init__(
        self,
        *,
        server_key: str,
        kind: str,
        run_dir: Path,
        port: int,
        command: list[str],
        env: dict[str, str],
        rcon_port: int | None = None,
        rcon_password: str | None = None,
        ready_re: re.Pattern[str] = JAVA_READY_RE,
        boot_timeout_s: float = 180.0,
        use_rcon: bool = False,
    ) -> None:
        self.server_key = server_key
        self.kind = kind
        self.run_dir = run_dir
        self.port = port
        self.rcon_port = rcon_port
        self.rcon_password = rcon_password
        self.command = command
        self.env = env
        self.ready_re = ready_re
        self.boot_timeout_s = boot_timeout_s
        self.use_rcon = use_rcon

        self.proc: subprocess.Popen[str] | None = None
        self.stream = fs.LineStream()
        self.rcon: RconClient | None = None
        self._cmd_lock = threading.Lock()
        self._threads: list[threading.Thread] = []

        self.started_at: float = 0.0
        self.boot_s: float = 0.0
        self.last_used_at: float = 0.0
        self.last_health_at: float = 0.0
        self.last_rtt_ms: float = 0.0
        self.last_tps: float | None = None
        self.runs_served: int = 0
        self.restarts: int = 0
        self.consecutive_health_failures: int = 0

    def is_alive(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    def start(self) -> float:
        t0 = time.monotonic()
        self.stream = fs.LineStream()
        self.proc = subprocess.Popen(
            self.command,
            cwd=str(self.run_dir),
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            bufsize=1,
            env=self.env,
            start_new_session=(os.name == "posix"),
        )
        self._threads = []
        for pipe in (self.proc.stdout, self.proc.stderr):
            if pipe is not None:
                th = threading.Thread(target=fs._pump_stream, args=(pipe, self.stream), daemon=True)
                th.start()
                self._threads.append(th)

        deadline = t0 + self.boot_timeout_s
        scanned = 0
        ready = False
        while time.monotonic() < deadline:
            lines = self.stream.slice_from(scanned)
            for line in lines:
                if self.ready_re.search(line):
                    ready = True
                    break
            scanned += len(lines)
            if ready:
                break
            if self.proc.poll() is not None:
                tail = "\n".join(self.stream.slice_from(max(0, scanned - 25)))
                raise RuntimeError(f"warm {self.kind} server exited during boot (rc={self.proc.returncode}): {tail[-800:]}")
            self.stream.wait_for_update(scanned, min(0.25, max(0.0, deadline - time.monotonic())))

        if not ready:
            self.stop(force=True)
            raise TimeoutError(f"warm {self.kind} server did not become ready within {self.boot_timeout_s:.1f}s")

        if self.use_rcon and self.rcon_port and self.rcon_password:
            rcon_deadline = time.monotonic() + 15.0
            last_err: Exception | None = None
            while time.monotonic() < rcon_deadline:
                client = RconClient("127.0.0.1", self.rcon_port, self.rcon_password, timeout=10.0)
                try:
                    client.connect()
                    self.rcon = client
                    break
                except (OSError, RconError) as exc:
                    last_err = exc
                    time.sleep(0.2)
            if self.rcon is None and last_err is not None:
                # Fall back cleanly to stdin/stdout console RPC if RCON port didn't bind.
                self.use_rcon = False

        now = time.time()
        self.started_at = now
        self.last_used_at = now
        self.last_health_at = now
        self.boot_s = round(time.monotonic() - t0, 3)
        self.consecutive_health_failures = 0
        return self.boot_s

    def send_command(self, cmd: str, *, wait_s: float = 0.0) -> str:
        """Send one command via RCON (if enabled) or managed console stdin."""
        with self._cmd_lock:
            if not self.is_alive():
                raise RuntimeError(f"warm {self.kind} server is not running")
            if self.rcon is not None:
                try:
                    reply = self.rcon.command(cmd)
                    if reply:
                        for line in reply.splitlines():
                            self.stream.append(f"[rcon] {line}")
                    return reply
                except (OSError, RconError):
                    # Reconnect once before failing back to stdin.
                    try:
                        self.rcon.connect()
                        reply = self.rcon.command(cmd)
                        if reply:
                            for line in reply.splitlines():
                                self.stream.append(f"[rcon] {line}")
                        return reply
                    except (OSError, RconError):
                        self.rcon.close()
                        self.rcon = None
            assert self.proc is not None and self.proc.stdin is not None
            before = self.stream.count()
            self.proc.stdin.write(cmd + "\n")
            self.proc.stdin.flush()
            if wait_s > 0:
                self.stream.wait_for_update(before, wait_s)
                return "\n".join(self.stream.slice_from(before))
            return ""

    def health_check(self, *, timeout_s: float = 5.0, min_tps: float = 5.0) -> tuple[bool, float, float | None, str]:
        """Probe liveness, response RTT, and optional TPS/MSPT."""
        if not self.is_alive():
            self.consecutive_health_failures += 1
            return False, 0.0, None, "process exited"
        t0 = time.monotonic()
        try:
            if self.rcon is not None:
                with self._cmd_lock:
                    reply = self.rcon.command("list", timeout=timeout_s)
                rtt_ms = round((time.monotonic() - t0) * 1000.0, 2)
                ok = True
                detail = reply.strip()[:120]
            else:
                with self._cmd_lock:
                    assert self.proc is not None and self.proc.stdin is not None
                    cursor = self.stream.count()
                    self.proc.stdin.write("list\n")
                    self.proc.stdin.flush()
                    deadline = t0 + timeout_s
                    reply_lines: list[str] = []
                    while time.monotonic() < deadline:
                        new = self.stream.slice_from(cursor)
                        if new:
                            reply_lines = new
                            break
                        if not self.is_alive():
                            break
                        self.stream.wait_for_update(cursor, min(0.1, max(0.0, deadline - time.monotonic())))
                rtt_ms = round((time.monotonic() - t0) * 1000.0, 2)
                ok = bool(reply_lines) and self.is_alive()
                detail = (reply_lines[0][:120] if reply_lines else "no health reply before timeout")
        except (OSError, RconError, RuntimeError) as exc:
            self.consecutive_health_failures += 1
            return False, round((time.monotonic() - t0) * 1000.0, 2), None, str(exc)

        tps: float | None = None
        if ok:
            mspt_match = TPS_MSPT_RE.search(detail)
            tps_match = TPS_VALUE_RE.search(detail)
            if tps_match:
                tps = float(tps_match.group(1))
            elif mspt_match:
                mspt = max(0.001, float(mspt_match.group(1)))
                tps = min(20.0, round(1000.0 / mspt, 2))
            if tps is not None and tps < min_tps:
                ok = False
                detail = f"TPS below floor ({tps:.1f} < {min_tps:.1f})"

        self.last_health_at = time.time()
        self.last_rtt_ms = rtt_ms
        if tps is not None:
            self.last_tps = tps
        if ok:
            self.consecutive_health_failures = 0
        else:
            self.consecutive_health_failures += 1
        return ok, rtt_ms, tps, detail

    def stop(self, *, timeout_s: float = 15.0, force: bool = False) -> None:
        if self.rcon is not None:
            self.rcon.close()
            self.rcon = None
        proc = self.proc
        self.proc = None
        if proc is None:
            return
        try:
            if not force and proc.poll() is None and proc.stdin is not None:
                try:
                    proc.stdin.write("stop\n")
                    proc.stdin.flush()
                except OSError:
                    pass
            if force:
                proc.kill()
            try:
                proc.wait(timeout=timeout_s if not force else 5.0)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait(timeout=5.0)
        finally:
            if proc.stdin:
                try:
                    proc.stdin.close()
                except OSError:
                    pass
            for th in self._threads:
                th.join(timeout=2.0)
            self._threads = []


def _prepare_java_oracle_dir(oracle_json: Path, run_dir: Path, port: int, rcon_port: int, rcon_password: str) -> tuple[list[str], dict[str, str]]:
    """Stage an isolated warm Java oracle workspace from oracle.json."""
    desc_path = Path(oracle_json).resolve(strict=True)
    desc = json.loads(desc_path.read_text(encoding="utf-8-sig"))
    base = desc_path.parent
    run_dir.mkdir(parents=True, exist_ok=True)
    for mount_name, rel in desc.get("directories", {}).items():
        if mount_name not in ("libraries", "mods"):
            raise ValueError(f"unsupported oracle directory: {mount_name}")
        src = (base / rel).resolve(strict=True)
        _link_or_copy_dir(src, run_dir / mount_name)
    (run_dir / "eula.txt").write_text("eula=true\n", encoding="utf-8")
    (run_dir / "server.properties").write_text(
        f"server-ip=127.0.0.1\n"
        f"server-port={port}\n"
        f"online-mode=false\n"
        f"enable-rcon=true\n"
        f"rcon.port={rcon_port}\n"
        f"rcon.password={rcon_password}\n"
        f"broadcast-rcon-to-ops=false\n"
        f"level-type=minecraft\\:flat\n"
        f"spawn-protection=0\n"
        f"spawn-monsters=false\n"
        f"spawn-animals=false\n"
        f"spawn-npcs=false\n"
        f"do-daylight-cycle=false\n"
        f"view-distance=4\n"
        f"simulation-distance=4\n"
        f"max-tick-time=-1\n"
        f"sync-chunk-writes=false\n",
        encoding="utf-8",
    )
    java_cfg = desc.get("java")
    if java_cfg:
        java_exe = Path(java_cfg)
        if not java_exe.is_absolute():
            java_exe = (base / java_exe).resolve(strict=True)
    else:
        found = shutil.which("java")
        if not found:
            raise FileNotFoundError("java executable not found for oracle")
        java_exe = Path(found)
    args = list(desc["args"])
    if "nogui" not in args and "--nogui" not in args:
        args.append("nogui")
    return [str(java_exe), *args], os.environ.copy()


def _prepare_native_warm_dir(
    server_exe: Path,
    mods: list[Path],
    run_dir: Path,
    port: int,
    *,
    asset_jars: list[Path] | None = None,
    seed: str = "12345",
    view_distance: int = 4,
    simulation_distance: int | None = 4,
    compression: bool = False,
) -> tuple[list[str], dict[str, str]]:
    run_dir.mkdir(parents=True, exist_ok=True)
    if mods:
        fs._stage_mods(run_dir, [Path(m) for m in mods], copy=True)
    fs.write_pumpkin_toml(
        run_dir, port, seed=seed, view_distance=view_distance,
        simulation_distance=simulation_distance, compression=compression,
    )
    env = os.environ.copy()
    budget = str(port_capacity.server_thread_budget())
    env.setdefault("RAYON_NUM_THREADS", budget)
    env.setdefault("TOKIO_WORKER_THREADS", budget)
    if asset_jars:
        env["MODDEDMC_ASSET_JARS"] = os.pathsep.join(str(Path(j).resolve()) for j in asset_jars)
        env.pop("MODDEDMC_PACKAGED_ASSETS_ONLY", None)
    return [str(Path(server_exe).resolve(strict=True))], env


class WarmServerPool:
    """Manages persistent warm native and Java oracle servers with health watchdogs and plots."""

    def __init__(
        self,
        pool_dir: Path | str | None = None,
        *,
        max_servers: int = 4,
        idle_ttl_s: float = 600.0,
        watchdog_interval_s: float = 10.0,
        hang_timeout_s: float = 5.0,
        min_tps: float = 5.0,
        enable_watchdog: bool = True,
    ) -> None:
        self.pool_dir = _pool_dir(pool_dir)
        self.max_servers = max(1, int(max_servers))
        self.idle_ttl_s = float(idle_ttl_s)
        self.watchdog_interval_s = float(watchdog_interval_s)
        self.hang_timeout_s = float(hang_timeout_s)
        self.min_tps = float(min_tps)

        self.allocator = SpatialPlotAllocator(self.pool_dir)
        self._lock = threading.RLock()
        self._servers: dict[str, WarmServer] = {}
        self._specs: dict[str, dict[str, Any]] = {}
        self._stop = threading.Event()
        self._watchdog: threading.Thread | None = None
        if enable_watchdog:
            self._watchdog = threading.Thread(target=self._watchdog_loop, name="warm-pool-watchdog", daemon=True)
            self._watchdog.start()

    def _record_server(self, srv: WarmServer, status: str) -> None:
        with closing(connect_pool_db(self.pool_dir)) as conn:
            conn.execute(
                """INSERT OR REPLACE INTO warm_servers
                   (server_key, kind, pid, port, rcon_port, status, started_at, last_used_at,
                    last_health_at, last_rtt_ms, last_tps, runs_served, restarts, run_dir)
                   VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)""",
                (
                    srv.server_key, srv.kind, srv.proc.pid if srv.proc else 0, srv.port, srv.rcon_port,
                    status, srv.started_at, srv.last_used_at, srv.last_health_at, srv.last_rtt_ms,
                    srv.last_tps, srv.runs_served, srv.restarts, str(srv.run_dir),
                ),
            )

    def _record_event(self, event: str, *, server_key: str | None = None, kind: str | None = None,
                      tier: str | None = None, warm_hit: bool | None = None,
                      elapsed_s: float | None = None, detail: str | None = None) -> None:
        with closing(connect_pool_db(self.pool_dir)) as conn:
            conn.execute(
                "INSERT INTO warm_events (at, event, server_key, kind, tier, warm_hit, elapsed_s, detail) "
                "VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                (time.time(), event, server_key, kind, tier,
                 None if warm_hit is None else int(warm_hit), elapsed_s, detail),
            )

    def _evict_lru_if_needed(self) -> None:
        while len(self._servers) >= self.max_servers:
            oldest_key = min(self._servers, key=lambda k: self._servers[k].last_used_at)
            self._retire_server(oldest_key, reason="lru_eviction")

    def _retire_server(self, key: str, *, reason: str) -> None:
        srv = self._servers.pop(key, None)
        if srv is None:
            return
        try:
            srv.stop()
        finally:
            self.allocator.clear_server_leases(key)
            with closing(connect_pool_db(self.pool_dir)) as conn:
                conn.execute("DELETE FROM warm_servers WHERE server_key = ?", (key,))
            self._record_event("retire", server_key=key, kind=srv.kind, detail=reason)
            if srv.run_dir.is_dir():
                shutil.rmtree(srv.run_dir, ignore_errors=True)

    def _spawn_from_spec(self, key: str, spec: dict[str, Any], *, restarts: int = 0) -> WarmServer:
        kind = spec["kind"]
        run_dir = Path(tempfile.mkdtemp(prefix=f"{key}-", dir=self.pool_dir))
        if kind == "native":
            port = fs.find_free_port_pair()
            cmd, env = _prepare_native_warm_dir(
                Path(spec["server_exe"]),
                [Path(m) for m in spec["mods"]],
                run_dir,
                port,
                asset_jars=[Path(j) for j in spec.get("asset_jars", ())],
                seed=spec.get("seed", "12345"),
                view_distance=spec.get("view_distance", 4),
                simulation_distance=spec.get("simulation_distance", 4),
                compression=spec.get("compression", False),
            )
            srv = WarmServer(
                server_key=key, kind="native", run_dir=run_dir, port=port,
                command=cmd, env=env, ready_re=fs.READY_RE,
                boot_timeout_s=float(spec.get("boot_timeout_s", 180.0)),
                use_rcon=False,
            )
        elif kind == "java_oracle":
            port = _find_free_port()
            rcon_port = _find_free_port()
            rcon_password = secrets.token_hex(16)
            cmd, env = _prepare_java_oracle_dir(
                Path(spec["oracle_json"]), run_dir, port, rcon_port, rcon_password,
            )
            srv = WarmServer(
                server_key=key, kind="java_oracle", run_dir=run_dir, port=port,
                rcon_port=rcon_port, rcon_password=rcon_password,
                command=cmd, env=env, ready_re=JAVA_READY_RE,
                boot_timeout_s=float(spec.get("boot_timeout_s", 240.0)),
                use_rcon=bool(spec.get("use_rcon", True)),
            )
        elif kind == "custom":
            port = _find_free_port()
            srv = WarmServer(
                server_key=key, kind="custom", run_dir=run_dir, port=port,
                command=list(spec["command"]), env=dict(spec.get("env") or os.environ),
                rcon_port=spec.get("rcon_port"), rcon_password=spec.get("rcon_password"),
                ready_re=re.compile(spec.get("ready_re", JAVA_READY_RE.pattern)),
                boot_timeout_s=float(spec.get("boot_timeout_s", 60.0)),
                use_rcon=bool(spec.get("use_rcon", False)),
            )
        else:
            raise ValueError(f"unsupported warm server kind: {kind}")

        srv.restarts = restarts
        try:
            boot_s = srv.start()
        except Exception:
            shutil.rmtree(run_dir, ignore_errors=True)
            raise
        self._servers[key] = srv
        self._specs[key] = dict(spec)
        self._record_server(srv, "ready")
        self._record_event("boot", server_key=key, kind=kind, elapsed_s=boot_s)
        return srv

    def get_or_start_native(
        self,
        server_exe: Path,
        mods: list[Path],
        *,
        asset_jars: list[Path] | None = None,
        seed: str = "12345",
        view_distance: int = 4,
        simulation_distance: int | None = 4,
        compression: bool = False,
        boot_timeout_s: float = 180.0,
    ) -> tuple[WarmServer, bool]:
        key = native_server_key(
            server_exe, mods, asset_jars=asset_jars, seed=seed,
            view_distance=view_distance, simulation_distance=simulation_distance,
            compression=compression,
        )
        spec = dict(
            kind="native", server_exe=str(Path(server_exe).resolve()),
            mods=[str(Path(m).resolve()) for m in mods],
            asset_jars=[str(Path(j).resolve()) for j in (asset_jars or ())],
            seed=seed, view_distance=view_distance,
            simulation_distance=simulation_distance, compression=compression,
            boot_timeout_s=boot_timeout_s,
        )
        return self._acquire_server(key, spec)

    def get_or_start_java_oracle(
        self,
        oracle_json: Path,
        *,
        use_rcon: bool = True,
        boot_timeout_s: float = 240.0,
    ) -> tuple[WarmServer, bool]:
        key = java_oracle_key(oracle_json)
        spec = dict(
            kind="java_oracle", oracle_json=str(Path(oracle_json).resolve()),
            use_rcon=use_rcon, boot_timeout_s=boot_timeout_s,
        )
        return self._acquire_server(key, spec)

    def _acquire_server(self, key: str, spec: dict[str, Any]) -> tuple[WarmServer, bool]:
        with self._lock:
            existing = self._servers.get(key)
            if existing is not None:
                if existing.is_alive():
                    ok, _, _, detail = existing.health_check(timeout_s=self.hang_timeout_s, min_tps=self.min_tps)
                    if ok:
                        existing.last_used_at = time.time()
                        self._record_server(existing, "ready")
                        return existing, True
                    restarts = existing.restarts + 1
                    self._retire_server(key, reason=f"unhealthy: {detail}")
                    srv = self._spawn_from_spec(key, spec, restarts=restarts)
                    return srv, False
                restarts = existing.restarts + 1
                self._retire_server(key, reason="crashed")
                srv = self._spawn_from_spec(key, spec, restarts=restarts)
                return srv, False

            # Binary/mod hash changed: retire stale servers of the same kind when at capacity.
            self._evict_lru_if_needed()
            srv = self._spawn_from_spec(key, spec)
            return srv, False

    def _watchdog_loop(self) -> None:
        while not self._stop.wait(self.watchdog_interval_s):
            now = time.time()
            with self._lock:
                keys = list(self._servers)
            for key in keys:
                if self._stop.is_set():
                    break
                with self._lock:
                    srv = self._servers.get(key)
                    if srv is None:
                        continue
                    if (now - srv.last_used_at) >= self.idle_ttl_s:
                        self._retire_server(key, reason="idle_ttl")
                        continue
                    ok, _, _, detail = srv.health_check(timeout_s=self.hang_timeout_s, min_tps=self.min_tps)
                    if ok:
                        self._record_server(srv, "ready")
                    elif not srv.is_alive() or srv.consecutive_health_failures >= 2:
                        spec = self._specs.get(key)
                        restarts = srv.restarts + 1
                        self._retire_server(key, reason=f"watchdog_restart: {detail}")
                        if spec is not None:
                            try:
                                self._spawn_from_spec(key, spec, restarts=restarts)
                            except Exception as exc:
                                self._record_event("watchdog_respawn_failed", server_key=key, detail=str(exc)[:240])

    def run_probe_commands(
        self,
        srv: WarmServer,
        commands: list[str],
        *,
        job_id: str,
        warm_hit: bool,
        reset_plot: bool = True,
        timeout_s: float = 10.0,
    ) -> dict[str, Any]:
        """Run a list of probe/assertion directives on an isolated plot of a warm server."""
        t0 = time.monotonic()
        plot = self.allocator.allocate(srv.server_key, job_id)
        reset_s = 0.0
        failures: list[str] = []
        outputs: list[dict[str, str]] = []
        try:
            if reset_plot:
                tr = time.monotonic()
                for rc in self.allocator.reset_commands(plot, release_forceload=False):
                    srv.send_command(rc)
                reset_s += time.monotonic() - tr

            cursor = srv.stream.count()
            for raw in commands:
                line = self.allocator.translate_command(raw.strip(), plot)
                if not line or line.startswith("#"):
                    continue
                parts = line.split(None, 1)
                verb, arg = parts[0], parts[1] if len(parts) > 1 else ""
                if verb == "cmd":
                    reply = srv.send_command(arg, wait_s=0.05 if srv.rcon is None else 0.0)
                    outputs.append({"cmd": arg, "reply": reply[:400]})
                elif verb == "wait":
                    time.sleep(float(arg))
                elif verb in ("expect", "expect-all", "await", "await-all", "await-cmd"):
                    waiting, seconds, probe_cmd, raw_patterns, compiled = fs.parse_assertion(verb, arg)
                    seconds = min(seconds, timeout_s) if not waiting else seconds
                    if waiting:
                        deadline = time.monotonic() + seconds
                        next_probe = time.monotonic()
                        while True:
                            now = time.monotonic()
                            if probe_cmd is not None and now >= next_probe:
                                srv.send_command(probe_cmd)
                                next_probe = now + 0.25
                            new_lines = srv.stream.slice_from(cursor)
                            if all(any(rx.search(l) for l in new_lines) for rx in compiled):
                                break
                            if not srv.is_alive() or now >= deadline:
                                break
                            srv.stream.wait_for_update(cursor + len(new_lines), min(0.1, max(0.005, deadline - now)))
                    new_lines = srv.stream.slice_from(cursor)
                    consumed = 0
                    for raw_p, rx in zip(raw_patterns, compiled):
                        idx = next((i for i, l in enumerate(new_lines) if rx.search(l)), None)
                        if idx is not None:
                            consumed = max(consumed, idx + 1)
                        else:
                            failures.append(f"{verb} did not match: {raw_p}")
                    cursor += consumed
                elif verb == "reject":
                    rx = fs._compile_rx(arg)
                    matched = next((l for l in srv.stream.slice_from(cursor) if rx.search(l)), None)
                    if matched is not None:
                        failures.append(f"reject matched forbidden line: {matched}")
                elif verb in ("start", "stop", "mods"):
                    continue
                else:
                    # Treat bare commands as server commands in probe mode.
                    reply = srv.send_command(line, wait_s=0.05 if srv.rcon is None else 0.0)
                    outputs.append({"cmd": line, "reply": reply[:400]})
        finally:
            if reset_plot and srv.is_alive():
                tr = time.monotonic()
                try:
                    for rc in self.allocator.reset_commands(plot, release_forceload=True):
                        srv.send_command(rc)
                except Exception:
                    pass
                reset_s += time.monotonic() - tr
            self.allocator.release(plot.plot_id)

        elapsed = round(time.monotonic() - t0, 3)
        srv.runs_served += 1
        srv.last_used_at = time.time()
        self._record_server(srv, "ready")
        self._record_event(
            "run", server_key=srv.server_key, kind=srv.kind, tier="warm",
            warm_hit=warm_hit, elapsed_s=elapsed,
            detail="passed" if not failures else failures[0][:200],
        )
        return dict(
            ok=not failures,
            tier="warm",
            warm_hit=warm_hit,
            server_key=srv.server_key,
            kind=srv.kind,
            plot=plot.to_dict(),
            boot_s=0.0 if warm_hit else srv.boot_s,
            reset_s=round(reset_s, 3),
            elapsed_s=elapsed,
            failures=failures,
            outputs=outputs[-8:],
        )

    def run_native_scenario(
        self,
        scenario_path: Path,
        *,
        server_exe: Path,
        bot_exe: Path,
        mods: list[Path] | None = None,
        mods_dir: Path | None = None,
        seed: str | None = None,
        view_distance: int | None = None,
        simulation_distance: int | None = None,
        compression: bool = False,
        strict_proof: bool = False,
        forced_tier: str | None = None,
        reset_plot: bool = True,
        fail_fast: bool = False,
        quiet: bool = False,
    ) -> dict[str, Any]:
        """Run a scenario using Tier 1 (warm pool) or Tier 2 (cold fast_scenario)."""
        decision = classify_scenario_tier(scenario_path, strict_proof=strict_proof, forced_tier=forced_tier)
        if decision.tier == "cold":
            res = fs.run_scenario(
                scenario_path, server_exe=server_exe, bot_exe=bot_exe,
                mods=mods, mods_dir=mods_dir, seed=seed, view_distance=view_distance,
                simulation_distance=simulation_distance, compression=compression,
                strict_proof=strict_proof, fail_fast=fail_fast, quiet=quiet,
                no_cache=strict_proof,
            )
            self._record_event(
                "run", kind="native", tier="cold", warm_hit=False,
                elapsed_s=round(res.elapsed_s, 3),
                detail="passed" if res.passed else (res.failures[0][:200] if res.failures else "failed"),
            )
            return dict(
                ok=res.passed, tier="cold", tier_reasons=list(decision.reasons),
                warm_hit=False, elapsed_s=round(res.elapsed_s, 3),
                failures=res.failures, log_path=res.log_path,
            )

        lines = Path(scenario_path).read_text(encoding="utf-8-sig").splitlines()
        resolved_mods = fs.selected_packages(
            [l.strip() for l in lines if l.strip() and not l.lstrip().startswith("#")],
            mods_dir, mods,
        )
        srv, warm_hit = self.get_or_start_native(
            server_exe, resolved_mods,
            seed=seed or "12345",
            view_distance=view_distance or 4,
            simulation_distance=simulation_distance if simulation_distance is not None else 4,
            compression=compression,
        )
        # Execute commands + optional bots on the warm server's port.
        t0 = time.monotonic()
        plot = self.allocator.allocate(srv.server_key, f"{Path(scenario_path).stem}-{secrets.token_hex(4)}")
        bots: dict[str, subprocess.Popen[str]] = {}
        current_bot: subprocess.Popen[str] | None = None
        bot_expects: list[str] = []
        failures: list[str] = []
        reset_s = 0.0
        try:
            if reset_plot:
                tr = time.monotonic()
                for rc in self.allocator.reset_commands(plot, release_forceload=False):
                    srv.send_command(rc)
                reset_s += time.monotonic() - tr

            expanded = []
            for r in lines:
                s = r.strip()
                if not s or s.startswith("#"):
                    continue
                sp = s.split(None, 1)
                if sp[0] == "steps" and len(sp) == 2:
                    helper = fs.ROOT / "tests" / "fixtures" / "scenario-steps" / f"{sp[1].strip()}.txt"
                    expanded.extend(
                        h.strip() for h in helper.read_text(encoding="utf-8-sig").splitlines()
                        if h.strip() and not h.lstrip().startswith("#")
                    )
                else:
                    expanded.append(s)

            cursor = srv.stream.count()
            for raw in expanded:
                line = self.allocator.translate_command(raw, plot)
                parts = line.split(None, 1)
                verb, arg = parts[0], parts[1] if len(parts) > 1 else ""
                if verb in ("start", "stop", "mods"):
                    continue
                elif verb == "cmd":
                    srv.send_command(arg)
                elif verb == "wait":
                    time.sleep(float(arg))
                elif verb == "botstart":
                    b_proc = subprocess.Popen(
                        [str(bot_exe), f"127.0.0.1:{srv.port}", arg],
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                        text=True, encoding="utf-8", errors="replace", bufsize=1,
                    )
                    for pipe in (b_proc.stdout, b_proc.stderr):
                        if pipe is not None:
                            threading.Thread(target=fs._pump_stream, args=(pipe, srv.stream), daemon=True).start()
                    bots[arg] = b_proc
                    current_bot = b_proc
                elif verb == "botselect":
                    current_bot = bots[arg]
                elif verb == "bot":
                    assert current_bot is not None and current_bot.stdin is not None
                    current_bot.stdin.write(arg + "\n")
                    current_bot.stdin.flush()
                    if fs.BOT_EXPECT_RE.match(arg):
                        bot_expects.append(arg)
                elif verb in ("expect", "expect-all", "await", "await-all", "await-cmd"):
                    waiting, seconds, probe_cmd, raw_patterns, compiled = fs.parse_assertion(verb, arg)
                    if waiting:
                        deadline = time.monotonic() + seconds
                        next_probe = time.monotonic()
                        while True:
                            now = time.monotonic()
                            if probe_cmd is not None and now >= next_probe:
                                srv.send_command(probe_cmd)
                                next_probe = now + 0.25
                            new_lines = srv.stream.slice_from(cursor)
                            if all(any(rx.search(l) for l in new_lines) for rx in compiled):
                                break
                            if not srv.is_alive() or now >= deadline:
                                break
                            srv.stream.wait_for_update(cursor + len(new_lines), min(0.1, max(0.005, deadline - now)))
                    new_lines = srv.stream.slice_from(cursor)
                    consumed = 0
                    step_failed = False
                    for raw_p, rx in zip(raw_patterns, compiled):
                        idx = next((i for i, l in enumerate(new_lines) if rx.search(l)), None)
                        if idx is not None:
                            consumed = max(consumed, idx + 1)
                        else:
                            failures.append(f"{verb} did not match: {raw_p}")
                            step_failed = True
                    cursor += consumed
                    if step_failed and fail_fast:
                        break
                elif verb == "reject":
                    rx = fs._compile_rx(arg)
                    matched = next((l for l in srv.stream.slice_from(cursor) if rx.search(l)), None)
                    if matched is not None:
                        failures.append(f"reject matched forbidden line: {matched}")
                        if fail_fast:
                            break
                elif verb == "probe":
                    p_name, p_query = arg.split(None, 1)
                    time.sleep(0.2)
                    cursor = srv.stream.count()
                    srv.send_command(p_query)
                    deadline = time.monotonic() + 10.0
                    value = None
                    while time.monotonic() < deadline and value is None:
                        new_lines = srv.stream.slice_from(cursor)
                        for idx, l in enumerate(new_lines):
                            m = fs.PROBE_COUNT_RE.search(l)
                            if m:
                                value = int(m.group(1))
                            elif fs.PROBE_PASS_RE.search(l):
                                value = 1
                            elif fs.PROBE_FAIL_RE.search(l):
                                value = 0
                            if value is not None:
                                cursor += idx + 1
                                break
                        if value is None:
                            srv.stream.wait_for_update(cursor + len(new_lines), 0.1)
                    if value is None:
                        failures.append(f"probe {p_name} got no reply")
                        if fail_fast:
                            break
                    else:
                        srv.stream.append(f"[probe] {p_name}={value}")
            for be in fs.missing_bot_expects(bot_expects, srv.stream.slice_from(0)):
                failures.append(f"bot expect unacknowledged: {be}")
        finally:
            for b in bots.values():
                if b.poll() is None:
                    try:
                        if b.stdin:
                            b.stdin.write("quit\n")
                            b.stdin.flush()
                        b.wait(timeout=3.0)
                    except Exception:
                        b.kill()
            if reset_plot and srv.is_alive():
                tr = time.monotonic()
                try:
                    for rc in self.allocator.reset_commands(plot, release_forceload=True):
                        srv.send_command(rc)
                except Exception:
                    pass
                reset_s += time.monotonic() - tr
            self.allocator.release(plot.plot_id)

        elapsed = round(time.monotonic() - t0, 3)
        srv.runs_served += 1
        srv.last_used_at = time.time()
        self._record_server(srv, "ready")
        self._record_event(
            "run", server_key=srv.server_key, kind="native", tier="warm",
            warm_hit=warm_hit, elapsed_s=elapsed,
            detail="passed" if not failures else failures[0][:200],
        )
        return dict(
            ok=not failures, tier="warm", tier_reasons=list(decision.reasons),
            warm_hit=warm_hit, server_key=srv.server_key, plot=plot.to_dict(),
            boot_s=0.0 if warm_hit else srv.boot_s, reset_s=round(reset_s, 3),
            elapsed_s=elapsed, failures=failures,
        )

    def status(self) -> dict[str, Any]:
        return pool_status(self.pool_dir)

    def shutdown(self) -> None:
        self._stop.set()
        if self._watchdog is not None:
            self._watchdog.join(timeout=2.0)
        with self._lock:
            for key in list(self._servers):
                self._retire_server(key, reason="shutdown")


def pool_status(pool_dir: Path | str | None = None, *, window_s: float = 7200.0) -> dict[str, Any]:
    """Read-only snapshot of warm pool servers, plots, and warm-vs-cold hit rate."""
    pdir = _pool_dir(pool_dir)
    now = time.time()
    since = now - window_s
    with closing(connect_pool_db(pdir)) as conn:
        servers = [dict(r) for r in conn.execute("SELECT * FROM warm_servers ORDER BY last_used_at DESC").fetchall()]
        plots = conn.execute(
            "SELECT COUNT(*) AS total, SUM(CASE WHEN leased_by IS NOT NULL THEN 1 ELSE 0 END) AS leased "
            "FROM warm_plots"
        ).fetchone()
        runs = conn.execute(
            "SELECT tier, warm_hit, COUNT(*) AS cnt, AVG(elapsed_s) AS avg_s "
            "FROM warm_events WHERE event = 'run' AND at >= ? GROUP BY tier, warm_hit",
            (since,),
        ).fetchall()
    warm_hits = warm_misses = cold_runs = 0
    warm_avg_s = cold_avg_s = None
    for row in runs:
        if row["tier"] == "warm":
            if row["warm_hit"]:
                warm_hits += row["cnt"]
                warm_avg_s = round(row["avg_s"], 3) if row["avg_s"] is not None else None
            else:
                warm_misses += row["cnt"]
        elif row["tier"] == "cold":
            cold_runs += row["cnt"]
            cold_avg_s = round(row["avg_s"], 3) if row["avg_s"] is not None else None
    total_runs = warm_hits + warm_misses + cold_runs
    daemon_info = _read_daemon_info(pdir)
    return dict(
        pool_dir=str(pdir),
        daemon=daemon_info,
        servers=servers,
        plots=dict(total=plots["total"] or 0, leased=plots["leased"] or 0),
        last_two_hours=dict(
            warm_hits=warm_hits,
            warm_boots=warm_misses,
            cold_runs=cold_runs,
            total_runs=total_runs,
            warm_hit_rate_pct=round(100.0 * warm_hits / total_runs, 1) if total_runs else 0.0,
            avg_warm_run_s=warm_avg_s,
            avg_cold_run_s=cold_avg_s,
        ),
    )


def _read_daemon_info(pdir: Path) -> dict[str, Any] | None:
    meta = pdir / "daemon.json"
    if not meta.is_file():
        return None
    try:
        info = json.loads(meta.read_text(encoding="utf-8"))
        # Never leak the auth token in status snapshots.
        return {k: v for k, v in info.items() if k != "token"}
    except (OSError, ValueError):
        return None


class _WarmPoolRPCServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True

    def __init__(self, pool: WarmServerPool, token: str) -> None:
        self.pool = pool
        self.token = token
        self.stop_event = threading.Event()
        super().__init__(("127.0.0.1", 0), _WarmPoolRPCHandler)


class _WarmPoolRPCHandler(socketserver.StreamRequestHandler):
    def handle(self) -> None:
        raw = self.rfile.readline(1 << 20)
        if not raw:
            return
        try:
            req = json.loads(raw.decode("utf-8"))
            token = req.get("token", "")
            if not isinstance(token, str) or not hmac.compare_digest(token, self.server.token):
                resp = {"ok": False, "error": "unauthorized"}
            else:
                resp = self._dispatch(req)
        except Exception as exc:
            resp = {"ok": False, "error": str(exc)[:1000]}
        self.wfile.write((json.dumps(resp) + "\n").encode("utf-8"))
        self.wfile.flush()

    def _dispatch(self, req: dict[str, Any]) -> dict[str, Any]:
        op = req.get("op")
        pool: WarmServerPool = self.server.pool
        if op == "status":
            return {"ok": True, "status": pool.status()}
        if op == "shutdown":
            self.server.stop_event.set()
            return {"ok": True, "stopping": True}
        if op == "run_java_probe":
            srv, hit = pool.get_or_start_java_oracle(
                Path(req["oracle_json"]),
                use_rcon=bool(req.get("use_rcon", True)),
            )
            return pool.run_probe_commands(
                srv, req["commands"],
                job_id=req.get("job_id") or secrets.token_hex(6),
                warm_hit=hit,
                reset_plot=bool(req.get("reset_plot", True)),
            )
        if op == "run_native_scenario":
            return pool.run_native_scenario(
                Path(req["scenario"]),
                server_exe=Path(req["server_exe"]),
                bot_exe=Path(req["bot_exe"]),
                mods=[Path(m) for m in req.get("mods", ())],
                mods_dir=Path(req["mods_dir"]) if req.get("mods_dir") else None,
                seed=req.get("seed"),
                view_distance=req.get("view_distance"),
                simulation_distance=req.get("simulation_distance"),
                compression=bool(req.get("compression", False)),
                strict_proof=bool(req.get("strict_proof", False)),
                forced_tier=req.get("tier"),
                reset_plot=bool(req.get("reset_plot", True)),
            )
        return {"ok": False, "error": f"unknown op: {op}"}


def rpc_call(pool_dir: Path | str | None, payload: dict[str, Any], *, timeout: float = 300.0) -> dict[str, Any]:
    pdir = _pool_dir(pool_dir)
    meta = pdir / "daemon.json"
    if not meta.is_file():
        raise RuntimeError("warm pool daemon is not running")
    info = json.loads(meta.read_text(encoding="utf-8"))
    req = dict(payload, token=info["token"])
    with socket.create_connection(("127.0.0.1", int(info["port"])), timeout=timeout) as sock:
        sock.settimeout(timeout)
        sock.sendall((json.dumps(req) + "\n").encode("utf-8"))
        data = bytearray()
        while not data.endswith(b"\n"):
            chunk = sock.recv(65536)
            if not chunk:
                break
            data.extend(chunk)
    return json.loads(data.decode("utf-8"))


def run_daemon(
    pool_dir: Path | str | None = None,
    *,
    max_servers: int = 4,
    idle_ttl_s: float = 600.0,
    watchdog_interval_s: float = 10.0,
) -> int:
    pdir = _pool_dir(pool_dir)
    token = secrets.token_hex(32)
    pool = WarmServerPool(
        pdir, max_servers=max_servers, idle_ttl_s=idle_ttl_s,
        watchdog_interval_s=watchdog_interval_s, enable_watchdog=True,
    )
    server = _WarmPoolRPCServer(pool, token)
    port = server.server_address[1]
    meta = pdir / "daemon.json"
    fd = os.open(meta, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump({"pid": os.getpid(), "port": port, "token": token, "started_at": time.time()}, f)

    def _on_signal(_signum, _frame):
        server.stop_event.set()

    if threading.current_thread() is threading.main_thread():
        signal.signal(signal.SIGTERM, _on_signal)
        signal.signal(signal.SIGINT, _on_signal)

    serve_thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.25}, daemon=True)
    serve_thread.start()
    try:
        while not server.stop_event.is_set():
            server.stop_event.wait(0.25)
    finally:
        server.shutdown()
        server.server_close()
        pool.shutdown()
        meta.unlink(missing_ok=True)
    return 0


def ensure_daemon(pool_dir: Path | str | None = None, *, idle_ttl_s: float = 600.0) -> dict[str, Any]:
    pdir = _pool_dir(pool_dir)
    if (pdir / "daemon.json").is_file():
        try:
            res = rpc_call(pdir, {"op": "status"}, timeout=3.0)
            if res.get("ok"):
                return _read_daemon_info(pdir) or {}
        except (OSError, ValueError, RuntimeError):
            (pdir / "daemon.json").unlink(missing_ok=True)
    cmd = [
        sys.executable, "-B", str(Path(__file__).resolve()), "daemon",
        "--pool-dir", str(pdir), "--idle-ttl", str(idle_ttl_s),
    ]
    proc = subprocess.Popen(
        cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        start_new_session=True,
    )
    threading.Thread(target=proc.wait, daemon=True).start()
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        if (pdir / "daemon.json").is_file():
            try:
                res = rpc_call(pdir, {"op": "status"}, timeout=2.0)
                if res.get("ok"):
                    return _read_daemon_info(pdir) or {}
            except (OSError, ValueError, RuntimeError):
                pass
        if proc.poll() is not None:
            break
        time.sleep(0.05)
    raise RuntimeError("warm pool daemon did not start")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="port_warm_pool.py", description=__doc__)
    sub = parser.add_subparsers(dest="subcmd", required=True)

    def _add_dir(p):
        p.add_argument("--pool-dir", default=None, help="Warm pool state directory")

    p_st = sub.add_parser("status", help="Show warm server pool status and hit rate")
    _add_dir(p_st)

    p_d = sub.add_parser("daemon", help="Run the persistent warm server pool daemon")
    _add_dir(p_d)
    p_d.add_argument("--max-servers", type=int, default=4)
    p_d.add_argument("--idle-ttl", type=float, default=600.0)
    p_d.add_argument("--watchdog-interval", type=float, default=10.0)

    p_start = sub.add_parser("start", help="Ensure the background warm pool daemon is running")
    _add_dir(p_start)
    p_start.add_argument("--idle-ttl", type=float, default=600.0)

    p_stop = sub.add_parser("stop", help="Stop the background warm pool daemon and all warm servers")
    _add_dir(p_stop)

    p_cls = sub.add_parser("classify", help="Classify scenarios into Tier 1 (warm) or Tier 2 (cold)")
    p_cls.add_argument("scenarios", nargs="+", type=Path)
    p_cls.add_argument("--strict-proof", action="store_true")

    args = parser.parse_args(argv)
    if args.subcmd == "status":
        print(json.dumps(pool_status(args.pool_dir), indent=2))
        return 0
    if args.subcmd == "daemon":
        return run_daemon(
            args.pool_dir, max_servers=args.max_servers,
            idle_ttl_s=args.idle_ttl, watchdog_interval_s=args.watchdog_interval,
        )
    if args.subcmd == "start":
        print(json.dumps(ensure_daemon(args.pool_dir, idle_ttl_s=args.idle_ttl), indent=2))
        return 0
    if args.subcmd == "stop":
        print(json.dumps(rpc_call(args.pool_dir, {"op": "shutdown"}, timeout=30.0), indent=2))
        return 0
    if args.subcmd == "classify":
        out = {}
        for path in args.scenarios:
            dec = classify_scenario_tier(path, strict_proof=args.strict_proof)
            out[str(path)] = {"tier": dec.tier, "reasons": list(dec.reasons)}
        print(json.dumps(out, indent=2))
        return 0
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
