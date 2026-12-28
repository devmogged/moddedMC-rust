#!/usr/bin/env python3
"""Multi-account Modal CLI proxy with least-in-flight selection, cache affinity, and circuit breaker.

Reads ONLY profile names from ~/.modal.toml (never reads, logs, or commits token secrets)
and pool configuration from ~/.config/moddedmc/backends.json (strictly outside git).
"""

from __future__ import annotations

import argparse
from contextlib import closing
import hashlib
import inspect
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import tempfile
import time
import tomllib
from typing import Any
import urllib.request

import port_delta
from port_jar import unique

DEFAULT_APP_NAME = "moddedmc-worker"
DEFAULT_MAX_CONCURRENCY = 4
DEFAULT_MAX_BUILD_CONCURRENCY = 1
DEFAULT_SOFT_SPEND_CAP_USD = 28.0
DEFAULT_JOB_TIMEOUT_S = 600
DEFAULT_CIRCUIT_COOLDOWN_S = 300.0
# Modal published rates: $0.0000131 / physical-core-sec + $0.00000222 / GiB-sec (max(request, actual)).
DEFAULT_RATE_USD_PER_CORE_SEC = 0.0000131
DEFAULT_RATE_USD_PER_GIB_SEC = 0.00000222
# Conservative average active draw per job kind for soft-cap spend tracking.
KIND_BILLABLE_ESTIMATE: dict[str, tuple[float, float]] = {
    "build": (5.0, 8.0),
    "stock": (3.0, 6.0),
    "native": (2.5, 4.0),
}
DEFAULT_MODAL_ELIGIBLE_KINDS = ("stock", "build")

QUOTA_ERROR_PATTERNS = (
    "quota", "billing", "insufficient credits", "spending limit", "spend limit",
    "rate limit", "too many requests", "429", "402", "payment required",
    "resource exhausted", "account suspended", "credit limit", "plan limit",
)
_SECRET_REDACT_RE = re.compile(
    r"(ak-[A-Za-z0-9_-]{8,}|as-[A-Za-z0-9_-]{8,}|(?:token_id|token_secret|authorization|bearer|password|secret)\s*[:=]\s*\S+)",
    re.IGNORECASE,
)

PROXY_SCHEMA = """
CREATE TABLE IF NOT EXISTS modal_accounts (
    profile TEXT PRIMARY KEY,
    in_flight INTEGER NOT NULL DEFAULT 0,
    total_runs INTEGER NOT NULL DEFAULT 0,
    total_failures INTEGER NOT NULL DEFAULT 0,
    estimated_spend_usd REAL NOT NULL DEFAULT 0.0,
    last_dispatched_at REAL NOT NULL DEFAULT 0.0,
    circuit_open_until REAL NOT NULL DEFAULT 0.0,
    quota_exhausted INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);
CREATE TABLE IF NOT EXISTS modal_inflight_leases (
    lease_id TEXT PRIMARY KEY,
    profile TEXT NOT NULL,
    kind TEXT NOT NULL,
    owner_pid INTEGER NOT NULL,
    started_at REAL NOT NULL,
    expires_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS modal_crate_affinity (
    crate TEXT NOT NULL,
    profile TEXT NOT NULL,
    last_used_at REAL NOT NULL,
    PRIMARY KEY (crate, profile)
);
CREATE TABLE IF NOT EXISTS modal_dispatch_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    at REAL NOT NULL,
    profile TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    elapsed_s REAL NOT NULL,
    estimated_cost_usd REAL NOT NULL,
    detail TEXT
);
CREATE INDEX IF NOT EXISTS idx_modal_dispatch_at ON modal_dispatch_log(at);
"""


def redact_secrets(text: str) -> str:
    if not text:
        return ""
    return _SECRET_REDACT_RE.sub("[REDACTED]", str(text))


def modal_toml_path() -> Path:
    if override := os.environ.get("MMC_MODAL_TOML", "").strip():
        return Path(override).expanduser()
    return Path.home() / ".modal.toml"


def backends_config_path() -> Path:
    if override := os.environ.get("MMC_BACKENDS_CONFIG", "").strip():
        return Path(override).expanduser()
    return Path.home() / ".config" / "moddedmc" / "backends.json"


def normalize_modal_toml(raw_text: str) -> str:
    """Normalize raw or single-line pasted Modal TOML (e.g. from Colab Secrets) into valid multi-line TOML."""
    text = (raw_text or "").strip()
    if not text:
        raise ValueError("empty modal.toml content")
    try:
        tomllib.loads(text)
        return text + "\n"
    except ValueError:
        pass
    # Colab single-line Secret inputs often collapse newlines into spaces:
    # `[acct1] token_id = "..." token_secret = "..." [acct2] ...`
    rebuilt = re.sub(r"\s+(\[[A-Za-z0-9._-]+\])\s*", r"\n\n\1\n", text)
    rebuilt = re.sub(r'\s+([A-Za-z0-9_.-]+\s*=)', r"\n\1", rebuilt)
    rebuilt = re.sub(r"(\[[A-Za-z0-9._-]+\])\s+", r"\1\n", rebuilt).strip() + "\n"
    tomllib.loads(rebuilt)  # Raises ValueError if still invalid.
    return rebuilt


def discover_modal_profiles(toml_path: Path | None = None) -> list[str]:
    """Read ONLY top-level profile section names from ~/.modal.toml. Never retain secrets."""
    path = modal_toml_path() if toml_path is None else Path(toml_path)
    if not path.is_file():
        return []
    try:
        data = tomllib.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return []
    profiles: list[str] = []
    for key, section in data.items():
        if isinstance(section, dict) and key and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}", key):
            # Explicitly check section looks like a Modal profile without copying secret values.
            if "token_id" in section or "token_secret" in section or "active" in section:
                profiles.append(key)
    return sorted(profiles)


def is_colab_or_headless_linux() -> bool:
    if not sys.platform.startswith("linux"):
        return False
    if os.environ.get("COLAB_RELEASE_TAG") or os.environ.get("COLAB_GPU") or Path("/content").is_dir():
        return True
    if os.environ.get("MMC_HOST_ROLE", "").strip().lower() in ("colab", "vm", "worker", "ci"):
        return True
    return False


def is_laptop_host() -> bool:
    """Detect developer laptop/workstation hosts (Windows/macOS or desktop Linux) kept off heavy work by default."""
    role = os.environ.get("MMC_HOST_ROLE", "").strip().lower()
    if role == "laptop":
        return True
    if role in ("colab", "vm", "worker", "ci"):
        return False
    return not is_colab_or_headless_linux()


def default_backends_config(toml_path: Path | None = None) -> dict[str, Any]:
    return {
        "allow_local_laptop": False,
        "prefer_local_on_colab": True,
        "routing_policy": "colab_first_then_modal",
        "modal": {
            "app_name": DEFAULT_APP_NAME,
            "profiles": discover_modal_profiles(toml_path),
            "eligible_kinds": list(DEFAULT_MODAL_ELIGIBLE_KINDS),
            "max_concurrency_per_account": DEFAULT_MAX_CONCURRENCY,
            "max_build_concurrency_per_account": DEFAULT_MAX_BUILD_CONCURRENCY,
            "soft_spend_cap_usd_per_account": DEFAULT_SOFT_SPEND_CAP_USD,
            "job_timeout_s": DEFAULT_JOB_TIMEOUT_S,
            "circuit_breaker_cooldown_s": DEFAULT_CIRCUIT_COOLDOWN_S,
            "rate_usd_per_core_sec": DEFAULT_RATE_USD_PER_CORE_SEC,
            "rate_usd_per_gib_sec": DEFAULT_RATE_USD_PER_GIB_SEC,
            "repo_url": "https://github.com/devmogged/moddedMC-rust.git",
        },
        "ssh": {
            "enabled": False,
            "hosts": [],
        },
    }


def load_backends_config(config_path: Path | None = None, *, toml_path: Path | None = None) -> dict[str, Any]:
    """Load ~/.config/moddedmc/backends.json merged with safe defaults (never stored in git)."""
    cfg = default_backends_config(toml_path)
    path = backends_config_path() if config_path is None else Path(config_path)
    if path.is_file():
        user = json.loads(path.read_text(encoding="utf-8-sig"))
        if not isinstance(user, dict):
            raise ValueError(f"invalid backends config JSON object: {path}")
        for key in ("allow_local_laptop", "prefer_local_on_colab", "routing_policy"):
            if key in user:
                cfg[key] = user[key]
        if isinstance(user.get("modal"), dict):
            cfg["modal"].update(user["modal"])
        if isinstance(user.get("ssh"), dict):
            cfg["ssh"].update(user["ssh"])
        cfg["_config_present"] = True
    else:
        cfg["_config_present"] = False

    # Honor an explicit `"profiles": []` in backends.json; only auto-discover when omitted/None.
    explicit_profiles = path.is_file() and isinstance(user.get("modal"), dict) and "profiles" in user["modal"]
    raw_profiles = cfg["modal"].get("profiles")
    if raw_profiles is None or (not raw_profiles and not explicit_profiles):
        raw_profiles = discover_modal_profiles(toml_path)
    profiles = [
        p for p in raw_profiles
        if isinstance(p, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}", p)
    ]
    cfg["modal"]["profiles"] = list(dict.fromkeys(profiles))
    return cfg


def is_quota_or_rate_error(text: str, exit_code: int | None = None) -> bool:
    low = (text or "").lower()
    if any(pat in low for pat in QUOTA_ERROR_PATTERNS):
        return True
    return False


def _state_dir(state_dir: Path | str | None = None) -> Path:
    if state_dir is not None:
        path = Path(state_dir).resolve()
    elif env_dir := os.environ.get("MMC_MODAL_PROXY_STATE_DIR", "").strip():
        path = Path(env_dir).resolve()
    elif qdir := os.environ.get("MMC_PORT_QUEUE_DIR", "").strip():
        path = Path(qdir).resolve() / "modal-proxy"
    else:
        uid = os.getuid() if hasattr(os, "getuid") else "user"
        path = Path(tempfile.gettempdir()) / f"moddedmc-port-queue-{uid}" / "modal-proxy"
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    return path


def connect_proxy_db(state_dir: Path | str | None = None) -> sqlite3.Connection:
    sdir = _state_dir(state_dir)
    conn = sqlite3.connect(str(sdir / "modal_pool.db"), timeout=15.0, isolation_level=None)
    conn.row_factory = sqlite3.Row
    conn.execute("PRAGMA journal_mode=WAL")
    conn.execute("PRAGMA synchronous=NORMAL")
    conn.execute("PRAGMA busy_timeout=10000")
    conn.executescript(PROXY_SCHEMA)
    return conn


def _pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    if pid == os.getpid():
        return True
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    except (OSError, SystemError):
        return False


def estimate_job_cost_usd(modal_cfg: dict[str, Any], *, kind: str, elapsed_s: float) -> float:
    """Estimate Modal per-second cost using published CPU core + memory GiB rates."""
    if elapsed_s <= 0.0:
        return 0.0
    cores, gib = KIND_BILLABLE_ESTIMATE.get(kind, (3.0, 6.0))
    core_rate = float(modal_cfg.get("rate_usd_per_core_sec", DEFAULT_RATE_USD_PER_CORE_SEC))
    gib_rate = float(modal_cfg.get("rate_usd_per_gib_sec", DEFAULT_RATE_USD_PER_GIB_SEC))
    return round(elapsed_s * (cores * core_rate + gib * gib_rate), 6)


class ModalPoolExhaustedError(RuntimeError):
    """All configured Modal accounts are circuit-broken, quota-exhausted, or spend-capped."""


class ModalAccountPool:
    """Multi-account Modal dispatcher with warm-cache bin-packing for builds, burst spread for stock, and failover."""

    def __init__(
        self,
        *,
        config: dict[str, Any] | None = None,
        config_path: Path | None = None,
        toml_path: Path | None = None,
        state_dir: Path | str | None = None,
        invoker=None,
    ) -> None:
        self.config = config if config is not None else load_backends_config(config_path, toml_path=toml_path)
        self.modal_cfg = self.config["modal"]
        self.state_dir = _state_dir(state_dir)
        self._invoker = invoker or self._default_invoke
        self._sync_profiles()

    @property
    def profiles(self) -> list[str]:
        return list(self.modal_cfg.get("profiles", ()))

    def _sync_profiles(self) -> None:
        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            for profile in self.profiles:
                conn.execute("INSERT OR IGNORE INTO modal_accounts (profile) VALUES (?)", (profile,))
            conn.commit()

    def _reap_stale_leases(self, conn: sqlite3.Connection, now: float) -> None:
        """Reap expired or dead-PID leases and reconcile modal_accounts.in_flight so crashes never leak slots."""
        leases = conn.execute("SELECT lease_id, owner_pid, expires_at FROM modal_inflight_leases").fetchall()
        stale_ids = [
            r["lease_id"] for r in leases
            if float(r["expires_at"]) <= now or not _pid_alive(int(r["owner_pid"]))
        ]
        if stale_ids:
            conn.executemany("DELETE FROM modal_inflight_leases WHERE lease_id = ?", [(lid,) for lid in stale_ids])
        # Sync authoritative in_flight counts from active leases.
        counts = {
            r["profile"]: int(r["cnt"])
            for r in conn.execute("SELECT profile, COUNT(*) AS cnt FROM modal_inflight_leases GROUP BY profile").fetchall()
        }
        for prof in self.profiles:
            conn.execute("UPDATE modal_accounts SET in_flight = ? WHERE profile = ?", (counts.get(prof, 0), prof))

    def _account_health(self, row: sqlite3.Row, now: float) -> str:
        if row["quota_exhausted"]:
            return "quota_exhausted"
        if row["circuit_open_until"] > now:
            return "circuit_open"
        cap = float(self.modal_cfg.get("soft_spend_cap_usd_per_account", DEFAULT_SOFT_SPEND_CAP_USD))
        if row["estimated_spend_usd"] >= cap:
            return "spend_capped"
        max_conc = int(self.modal_cfg.get("max_concurrency_per_account", DEFAULT_MAX_CONCURRENCY))
        if row["in_flight"] >= max_conc:
            return "at_capacity"
        return "healthy"

    def _acquire_lease(
        self,
        *,
        kind: str = "build",
        crates: list[str] | tuple[str, ...] = (),
        exclude: set[str] | None = None,
        timeout_s: float | None = None,
    ) -> tuple[str, str]:
        """Atomically select and lease the optimal healthy Modal account for `kind`.

        - `build`: warm-cache-first bin-packing (reuses warm mmc-cargo-cache & drains primary expiring
          account first, max 1 concurrent build per account to avoid Cargo volume commit conflicts).
        - `stock` / burst: drains primary expiring account when single, spreads across all healthy
          accounts in parallel on bursts up to `max_concurrency_per_account` each.
        """
        excluded = set(exclude or ())
        now = time.time()
        max_conc = int(self.modal_cfg.get("max_concurrency_per_account", DEFAULT_MAX_CONCURRENCY))
        max_build_conc = int(self.modal_cfg.get("max_build_concurrency_per_account", DEFAULT_MAX_BUILD_CONCURRENCY))
        spend_cap = float(self.modal_cfg.get("soft_spend_cap_usd_per_account", DEFAULT_SOFT_SPEND_CAP_USD))
        lease_ttl = float(timeout_s if timeout_s is not None else self.modal_cfg.get("job_timeout_s", DEFAULT_JOB_TIMEOUT_S)) + 90.0
        crate_list = [c for c in crates if c]
        profile_order = {p: idx for idx, p in enumerate(self.profiles)}

        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            self._reap_stale_leases(conn, now)
            rows = conn.execute(
                "SELECT * FROM modal_accounts WHERE profile IN ({})".format(
                    ",".join("?" for _ in self.profiles) or "''"
                ),
                tuple(self.profiles),
            ).fetchall()

            build_counts = {
                r["profile"]: int(r["cnt"])
                for r in conn.execute(
                    "SELECT profile, COUNT(*) AS cnt FROM modal_inflight_leases WHERE kind = 'build' GROUP BY profile"
                ).fetchall()
            }

            affinity_map: dict[str, int] = {}
            if crate_list:
                aff_rows = conn.execute(
                    "SELECT profile, COUNT(*) AS hits FROM modal_crate_affinity "
                    f"WHERE crate IN ({','.join('?' for _ in crate_list)}) GROUP BY profile",
                    tuple(crate_list),
                ).fetchall()
                affinity_map = {r["profile"]: int(r["hits"]) for r in aff_rows}

            candidates: list[tuple[tuple[Any, ...], sqlite3.Row]] = []
            for row in rows:
                prof = row["profile"]
                if prof in excluded:
                    continue
                if row["quota_exhausted"] or row["circuit_open_until"] > now:
                    continue
                if row["estimated_spend_usd"] >= spend_cap:
                    continue
                if row["in_flight"] >= max_conc:
                    continue
                if kind == "build" and build_counts.get(prof, 0) >= max_build_conc:
                    continue
                pidx = profile_order.get(prof, 9999)
                if kind == "build":
                    # Warm-cache-first bin-pack: least busy -> warmest crate cache -> already-warmed volume -> primary drain order.
                    aff_hits = affinity_map.get(prof, 0)
                    has_warm_cargo = 0 if int(row["total_runs"]) > 0 else 1
                    score = (int(row["in_flight"]), -aff_hits, has_warm_cargo, pidx, prof)
                else:
                    # Stock / parallel burst: least busy first (spreads bursts), primary drain order on ties.
                    score = (int(row["in_flight"]), pidx, prof)
                candidates.append((score, row))

            if not candidates:
                conn.commit()
                raise ModalPoolExhaustedError(
                    f"no healthy Modal account available for {kind} (configured={len(self.profiles)}, excluded={len(excluded)})"
                )

            candidates.sort(key=lambda item: item[0])
            chosen = candidates[0][1]["profile"]
            lease_id = f"{os.getpid()}-{time.time_ns()}-{chosen}"
            conn.execute(
                "INSERT INTO modal_inflight_leases (lease_id, profile, kind, owner_pid, started_at, expires_at) "
                "VALUES (?, ?, ?, ?, ?, ?)",
                (lease_id, chosen, kind, os.getpid(), now, now + lease_ttl),
            )
            conn.execute(
                "UPDATE modal_accounts SET in_flight = in_flight + 1, last_dispatched_at = ? WHERE profile = ?",
                (now, chosen),
            )
            conn.commit()
            return chosen, lease_id

    def acquire_account(
        self,
        *,
        kind: str = "build",
        crates: list[str] | tuple[str, ...] = (),
        exclude: set[str] | None = None,
    ) -> str:
        """Select and reserve the best healthy Modal account."""
        chosen, _ = self._acquire_lease(kind=kind, crates=crates, exclude=exclude)
        return chosen

    def reserve_lease(
        self,
        *,
        kind: str = "build",
        crates: list[str] | tuple[str, ...] = (),
        exclude: set[str] | None = None,
        timeout_s: float | None = None,
    ) -> tuple[str, str]:
        """Atomically reserve a Modal account lease prior to claiming a queue execution."""
        return self._acquire_lease(kind=kind, crates=crates, exclude=exclude, timeout_s=timeout_s)

    def cancel_lease(self, lease_id: str) -> None:
        """Release an unused reserved lease without recording a run or failure."""
        if not lease_id:
            return
        now = time.time()
        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute("DELETE FROM modal_inflight_leases WHERE lease_id = ?", (lease_id,))
            self._reap_stale_leases(conn, now)
            conn.commit()

    def release_account(
        self,
        profile: str,
        *,
        kind: str,
        ok: bool,
        elapsed_s: float,
        crates: list[str] | tuple[str, ...] = (),
        quota_error: bool = False,
        transient_error: bool = False,
        error_detail: str = "",
        lease_id: str | None = None,
    ) -> float:
        """Release lease, record estimated spend & crate affinity, and trip circuit breaker if needed."""
        now = time.time()
        est_cost = estimate_job_cost_usd(self.modal_cfg, kind=kind, elapsed_s=elapsed_s)
        cooldown = float(self.modal_cfg.get("circuit_breaker_cooldown_s", DEFAULT_CIRCUIT_COOLDOWN_S))
        safe_detail = redact_secrets(error_detail)[:300]

        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            if lease_id:
                conn.execute("DELETE FROM modal_inflight_leases WHERE lease_id = ?", (lease_id,))
            else:
                conn.execute(
                    "DELETE FROM modal_inflight_leases WHERE lease_id = ("
                    "SELECT lease_id FROM modal_inflight_leases WHERE profile = ? ORDER BY started_at ASC LIMIT 1)",
                    (profile,),
                )
            self._reap_stale_leases(conn, now)
            conn.execute(
                "UPDATE modal_accounts SET "
                "total_runs = total_runs + 1, "
                "total_failures = total_failures + ?, "
                "estimated_spend_usd = ROUND(estimated_spend_usd + ?, 6), "
                "circuit_open_until = CASE WHEN ? THEN ? ELSE circuit_open_until END, "
                "quota_exhausted = CASE WHEN ? THEN 1 ELSE quota_exhausted END, "
                "last_error = CASE WHEN ? != '' THEN ? ELSE last_error END "
                "WHERE profile = ?",
                (
                    0 if ok else 1,
                    est_cost,
                    1 if (quota_error or transient_error) else 0,
                    now + cooldown,
                    1 if quota_error else 0,
                    safe_detail,
                    safe_detail,
                    profile,
                ),
            )
            if ok and crates:
                for crate in crates:
                    conn.execute(
                        "INSERT OR REPLACE INTO modal_crate_affinity (crate, profile, last_used_at) VALUES (?, ?, ?)",
                        (crate, profile, now),
                    )
            conn.execute(
                "INSERT INTO modal_dispatch_log (at, profile, kind, status, elapsed_s, estimated_cost_usd, detail) "
                "VALUES (?, ?, ?, ?, ?, ?, ?)",
                (now, profile, kind, "passed" if ok else ("quota_failover" if quota_error else "failed"),
                 round(elapsed_s, 3), est_cost, safe_detail),
            )
            conn.commit()
        return est_cost

    def reset_account(self, profile: str, *, clear_spend: bool = False) -> None:
        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute("DELETE FROM modal_inflight_leases WHERE profile = ?", (profile,))
            if clear_spend:
                conn.execute(
                    "UPDATE modal_accounts SET in_flight = 0, circuit_open_until = 0, quota_exhausted = 0, "
                    "estimated_spend_usd = 0.0, last_error = NULL WHERE profile = ?",
                    (profile,),
                )
            else:
                conn.execute(
                    "UPDATE modal_accounts SET in_flight = 0, circuit_open_until = 0, quota_exhausted = 0, "
                    "last_error = NULL WHERE profile = ?",
                    (profile,),
                )
            conn.commit()

    def _default_invoke(
        self,
        profile: str,
        payload: dict[str, Any],
        timeout_s: float,
        *,
        stop_event: Any = None,
        active_procs: dict[str, Any] | None = None,
        procs_lock: Any = None,
        exec_id: str | None = None,
    ) -> dict[str, Any]:
        """Invoke the deployed Modal worker function in an isolated child process with MODAL_PROFILE and stop propagation."""
        app_name = self.modal_cfg.get("app_name", DEFAULT_APP_NAME)
        fn_name = "run_stock_job" if payload.get("kind") == "stock" else "run_build_or_native"
        env = dict(os.environ)
        env["MODAL_PROFILE"] = profile
        # Pass payload over stdin so no command-line length limits or argument leaks occur.
        runner = (
            "import json, modal, sys; "
            "payload = json.loads(sys.stdin.read()); "
            f"fn = modal.Function.from_name({app_name!r}, {fn_name!r}); "
            "res = fn.remote(payload); "
            "print(json.dumps(res))"
        )
        proc = subprocess.Popen(
            [sys.executable, "-B", "-c", runner],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=env,
            text=True,
            start_new_session=(os.name == "posix"),
        )
        if active_procs is not None and procs_lock is not None and exec_id:
            with procs_lock:
                active_procs[exec_id] = proc

        def _kill_proc() -> None:
            try:
                if os.name == "posix":
                    os.killpg(proc.pid, signal.SIGKILL)
                else:
                    proc.kill()
            except OSError:
                pass

        deadline = time.monotonic() + timeout_s + 30.0
        payload_text = json.dumps(payload)
        stdout_text = ""
        stderr_text = ""
        timed_out = False
        stopped = False
        try:
            assert proc.stdin is not None
            try:
                proc.stdin.write(payload_text)
                proc.stdin.close()
            except BrokenPipeError:
                pass
            while proc.poll() is None:
                if stop_event is not None and stop_event.is_set():
                    stopped = True
                    _kill_proc()
                    break
                if time.monotonic() >= deadline:
                    timed_out = True
                    _kill_proc()
                    break
                time.sleep(0.05)
            try:
                stdout_text, stderr_text = proc.communicate(timeout=10.0)
            except subprocess.TimeoutExpired:
                _kill_proc()
                stdout_text, stderr_text = proc.communicate(timeout=5.0)
        finally:
            if active_procs is not None and procs_lock is not None and exec_id:
                with procs_lock:
                    active_procs.pop(exec_id, None)

        if stopped:
            return {
                "exit_code": 130,
                "stdout_tail": redact_secrets(stdout_text or "")[-4000:],
                "stderr_tail": "Modal remote invocation cancelled by worker stop request",
                "timed_out": False,
                "infra_error": False,
            }
        if timed_out:
            return {
                "exit_code": 124,
                "stdout_tail": redact_secrets(stdout_text or "")[-4000:],
                "stderr_tail": f"Modal remote job exceeded hard timeout ({timeout_s}s)",
                "timed_out": True,
                "infra_error": False,
            }
        if proc.returncode != 0:
            err = redact_secrets((stderr_text or "") + "\n" + (stdout_text or ""))
            return {
                "exit_code": proc.returncode,
                "stdout_tail": redact_secrets(stdout_text or "")[-4000:],
                "stderr_tail": err[-4000:],
                "infra_error": True,
                "quota_error": is_quota_or_rate_error(err, proc.returncode),
            }
        lines = [l for l in (stdout_text or "").splitlines() if l.strip()]
        if not lines:
            return {
                "exit_code": 1,
                "stdout_tail": "",
                "stderr_tail": "empty response from Modal worker",
                "infra_error": True,
            }
        return json.loads(lines[-1])

    def _collect_cohort_stage_paths(
        self,
        root: Path,
        workdir: Path,
        cmd: list[str],
        plan_path: str | None = None,
    ) -> list[str]:
        """Locate reviewed cohort.json and any referenced cache/*.json native manifests for remote staging."""
        candidates: list[str] = []
        if plan_path:
            candidates.append(str(plan_path))
        for i, tok in enumerate(cmd):
            if tok == "--run-cohort" and i + 1 < len(cmd):
                candidates.append(cmd[i + 1])

        staged: list[str] = []
        seen: set[str] = set()

        def _add_path(raw: str) -> Path | None:
            p = Path(raw)
            resolved = p.resolve() if p.is_absolute() else (workdir / p).resolve()
            if not resolved.is_relative_to(root):
                return None
            rel = resolved.relative_to(root).as_posix()
            if rel not in seen and port_delta._is_safe_staged_plan(rel):
                source = port_delta._delta_source(root, rel, explicit=True)
                if source is None or not stat.S_ISREG(source[1].st_mode):
                    return None
                if source[1].st_size > port_delta.DEFAULT_MAX_PLAN_BYTES:
                    raise ValueError(f"selected staged plan exceeds byte limit: {rel}")
                seen.add(rel)
                staged.append(rel)
                return source[0]
            return None

        for cand in candidates:
            resolved_plan = _add_path(cand)
            if resolved_plan is None:
                continue
            try:
                with resolved_plan.open("rb") as stream:
                    plan_bytes = stream.read(port_delta.DEFAULT_MAX_PLAN_BYTES + 1)
            except (OSError, ValueError):
                continue
            if len(plan_bytes) > port_delta.DEFAULT_MAX_PLAN_BYTES:
                rel = resolved_plan.relative_to(root).as_posix()
                raise ValueError(f"selected staged plan exceeds byte limit: {rel}")
            try:
                plan_doc = json.loads(plan_bytes.decode("utf-8-sig"))
            except ValueError:
                continue
            for task in (plan_doc.get("tasks") or ()):
                if not isinstance(task, dict):
                    continue
                man = task.get("manifest")
                if isinstance(man, dict) and isinstance(man.get("path"), str):
                    _add_path(man["path"])
                elif isinstance(man, str):
                    _add_path(man)
        return staged

    def dispatch_job(
        self,
        *,
        cmd: list[str],
        checkout_root: Path | str,
        cwd: Path | str | None = None,
        kind: str = "build",
        crates: list[str] | tuple[str, ...] = (),
        env: dict[str, str] | None = None,
        timeout_s: float | None = None,
        plan_sha256: str | None = None,
        plan_path: str | None = None,
        expected_checkout: tuple[str, str] | None = None,
        reserved_lease: tuple[str, str] | None = None,
        before_invoke_hook: Any = None,
        stop_event: Any = None,
        active_procs: dict[str, Any] | None = None,
        procs_lock: Any = None,
        exec_id: str | None = None,
    ) -> tuple[int, dict[str, Any]]:
        """Package dirty worktree delta, dispatch across Modal accounts with automatic failover, and write back receipts."""
        root = Path(checkout_root).resolve(strict=True)
        workdir = Path(cwd).resolve() if cwd else root
        rel_cwd = workdir.relative_to(root).as_posix() if workdir.is_relative_to(root) else "."
        hard_timeout = float(timeout_s if timeout_s is not None else self.modal_cfg.get("job_timeout_s", DEFAULT_JOB_TIMEOUT_S))

        staged_plans = self._collect_cohort_stage_paths(root, workdir, cmd, plan_path=plan_path)
        delta = port_delta.pack_delta(root, plan_sha256=plan_sha256, extra_stage_paths=staged_plans)
        if expected_checkout is not None:
            # The ordinary queue has a fixed admitted revision/input
            # signature. Check both the packed sender receipt and the
            # current worktree again before any provider launch.
            import port_queue

            if ((delta["base_commit"], delta["input_sig"]) != expected_checkout
                    or port_queue._worktree_identity(root, plan_sha256=plan_sha256) != expected_checkout):
                raise ValueError("packed delta no longer matches the admitted ordinary overflow checkout")
            if plan_path is not None:
                import importer_cohort as cohort

                selected = Path(plan_path)
                if not selected.is_absolute() or not selected.is_relative_to(root):
                    raise ValueError("ordinary overflow plan must be the exact reviewed cache file")
                rel = selected.relative_to(root).as_posix()
                staged = [row for row in delta.get("staged_plans", []) if row["path"] == rel]
                if (not port_delta._is_safe_staged_plan(rel) or len(staged) != 1
                        or staged[0]["sha256"] != plan_sha256):
                    raise ValueError("packed ordinary overflow plan is missing or changed")
                cohort.read_pinned_json(selected, plan_sha256)

        # Rebase local checkout-absolute script/file paths in cmd relative to remote `workdir`.
        remote_cmd: list[str] = []
        root_str = str(root)
        for idx, tok in enumerate(cmd):
            if idx == 0 and Path(tok).stem.lower().startswith(("python", "py")):
                remote_cmd.append("python3")
                continue
            try:
                p = Path(tok)
                if p.is_absolute() and p.resolve().is_relative_to(root):
                    remote_cmd.append(os.path.relpath(p.resolve(), workdir).replace("\\", "/"))
                    continue
            except OSError:
                pass
            if tok.startswith(root_str):
                rel_from_root = tok[len(root_str):].lstrip("/\\")
                remote_cmd.append(os.path.relpath(root / rel_from_root, workdir).replace("\\", "/"))
            else:
                remote_cmd.append(tok)

        payload = {
            "cmd": remote_cmd,
            "rel_cwd": rel_cwd,
            "kind": kind,
            "crates": list(crates),
            "env": {k: v for k, v in (env or {}).items()
                    if not any(bad in k.upper() for bad in ("TOKEN", "SECRET", "KEY", "PASS", "AUTH", "CREDENTIAL"))},
            "timeout_s": hard_timeout,
            "repo_url": self.modal_cfg.get("repo_url", "https://github.com/devmogged/moddedMC-rust.git"),
            "delta": delta,
        }

        tried: set[str] = set()
        attempts: list[dict[str, Any]] = []
        last_result: dict[str, Any] = {}
        pending_lease = reserved_lease
        hook_called = False
        while True:
            if pending_lease is not None:
                profile, lease_id = pending_lease
                pending_lease = None
            else:
                profile, lease_id = self._acquire_lease(kind=kind, crates=crates, exclude=tried, timeout_s=hard_timeout)

            if not hook_called and before_invoke_hook is not None:
                hook_called = True
                if not before_invoke_hook():
                    self.cancel_lease(lease_id)
                    return 1, {"backend": "modal", "error": "execution stopped or lost launch reservation before remote dispatch"}

            tried.add(profile)
            t0 = time.monotonic()
            try:
                if "stop_event" in inspect.signature(self._invoker).parameters:
                    resp = self._invoker(
                        profile, payload, hard_timeout,
                        stop_event=stop_event, active_procs=active_procs,
                        procs_lock=procs_lock, exec_id=exec_id,
                    )
                else:
                    resp = self._invoker(profile, payload, hard_timeout)
            except Exception as exc:
                elapsed = time.monotonic() - t0
                err_txt = redact_secrets(str(exc))
                quota_hit = is_quota_or_rate_error(err_txt)
                cost = self.release_account(
                    profile, kind=kind, ok=False, elapsed_s=elapsed, crates=crates,
                    quota_error=quota_hit, transient_error=not quota_hit, error_detail=err_txt,
                    lease_id=lease_id,
                )
                attempts.append({"profile": profile, "status": "quota_failover" if quota_hit else "error",
                                 "elapsed_s": round(elapsed, 3), "estimated_cost_usd": cost, "error": err_txt[:240]})
                if len(tried) < len(self.profiles):
                    continue
                raise

            elapsed = time.monotonic() - t0
            rc = int(resp.get("exit_code", 1))
            err_tail = redact_secrets(str(resp.get("stderr_tail", "")))
            quota_hit = bool(resp.get("quota_error")) or (
                bool(resp.get("infra_error")) and is_quota_or_rate_error(err_tail, rc)
            )
            transient = bool(resp.get("infra_error")) and not quota_hit
            cost = self.release_account(
                profile, kind=kind, ok=(rc == 0), elapsed_s=elapsed, crates=crates,
                quota_error=quota_hit, transient_error=transient,
                error_detail=err_tail if (quota_hit or transient) else "",
                lease_id=lease_id,
            )
            attempts.append({
                "profile": profile, "exit_code": rc, "elapsed_s": round(elapsed, 3),
                "estimated_cost_usd": cost, "quota_failover": quota_hit,
            })

            if quota_hit and len(tried) < len(self.profiles):
                # Automatic failover to next healthy account on quota/billing/rate limit.
                continue

            written_receipts = []
            if resp.get("receipts"):
                written_receipts = port_delta.writeback_receipts(root, resp["receipts"])

            last_result = {
                "backend": "modal",
                "modal_profile": profile,
                "duration_s": round(elapsed, 3),
                "remote_duration_s": resp.get("duration_s"),
                "estimated_cost_usd": cost,
                "delta_wire_bytes": delta["wire_bytes"],
                "receipts_written": written_receipts,
                "receipts_dropped": int(resp.get("receipts_dropped", 0)),
                "attempts": attempts,
                "stdout_tail": redact_secrets(str(resp.get("stdout_tail", "")))[-4000:],
                "stderr_tail": err_tail[-4000:],
                "timed_out": bool(resp.get("timed_out", False)),
            }
            if resp.get("parsed_json") is not None:
                last_result["parsed_json"] = resp["parsed_json"]
            return rc, last_result

    def status(self) -> dict[str, Any]:
        now = time.time()
        cap = float(self.modal_cfg.get("soft_spend_cap_usd_per_account", DEFAULT_SOFT_SPEND_CAP_USD))
        max_conc = int(self.modal_cfg.get("max_concurrency_per_account", DEFAULT_MAX_CONCURRENCY))
        max_build_conc = int(self.modal_cfg.get("max_build_concurrency_per_account", DEFAULT_MAX_BUILD_CONCURRENCY))
        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            self._reap_stale_leases(conn, now)
            rows = conn.execute("SELECT * FROM modal_accounts ORDER BY profile").fetchall()
            affs = conn.execute("SELECT profile, crate FROM modal_crate_affinity ORDER BY last_used_at DESC").fetchall()
            build_counts = {
                r["profile"]: int(r["cnt"])
                for r in conn.execute(
                    "SELECT profile, COUNT(*) AS cnt FROM modal_inflight_leases WHERE kind = 'build' GROUP BY profile"
                ).fetchall()
            }
            conn.commit()
        crate_map: dict[str, list[str]] = {}
        for a in affs:
            crate_map.setdefault(a["profile"], []).append(a["crate"])
        accounts = []
        healthy_count = 0
        total_in_flight = 0
        total_spend = 0.0
        for r in rows:
            if r["profile"] not in self.profiles:
                continue
            health = self._account_health(r, now)
            if health == "healthy":
                healthy_count += 1
            total_in_flight += int(r["in_flight"])
            total_spend += float(r["estimated_spend_usd"])
            accounts.append({
                "profile": r["profile"],
                "health": health,
                "in_flight": int(r["in_flight"]),
                "build_in_flight": build_counts.get(r["profile"], 0),
                "max_concurrency": max_conc,
                "max_build_concurrency": max_build_conc,
                "total_runs": int(r["total_runs"]),
                "total_failures": int(r["total_failures"]),
                "estimated_spend_usd": round(float(r["estimated_spend_usd"]), 4),
                "soft_spend_cap_usd": cap,
                "cooldown_remaining_s": round(max(0.0, float(r["circuit_open_until"]) - now), 1),
                "warm_crates": crate_map.get(r["profile"], [])[:6],
                "last_error": r["last_error"],
            })
        return {
            "app_name": self.modal_cfg.get("app_name", DEFAULT_APP_NAME),
            "configured_accounts": len(accounts),
            "healthy_accounts": healthy_count,
            "total_in_flight": total_in_flight,
            "total_estimated_spend_usd": round(total_spend, 4),
            "total_soft_spend_cap_usd": round(cap * len(accounts), 2),
            "accounts": accounts,
        }


def deploy_all(
    *,
    worker_script: Path | None = None,
    config_path: Path | None = None,
    toml_path: Path | None = None,
    profiles: list[str] | None = None,
    dry_run: bool = False,
) -> dict[str, Any]:
    """Deploy scripts/modal_worker.py + persistent volumes to every configured Modal profile."""
    cfg = load_backends_config(config_path, toml_path=toml_path)
    selected = profiles if profiles else cfg["modal"]["profiles"]
    if not selected:
        raise ValueError("no Modal profiles configured in ~/.modal.toml or ~/.config/moddedmc/backends.json")
    worker = (worker_script or (Path(__file__).resolve().parent / "modal_worker.py")).resolve(strict=True)
    modal_bin = shutil.which("modal")
    if not dry_run and not modal_bin:
        raise FileNotFoundError("modal CLI not found on PATH; install with `pip install modal`")

    results = []
    for profile in selected:
        cmd = [modal_bin or "modal", "deploy", str(worker)]
        if dry_run:
            results.append({"profile": profile, "status": "dry_run", "cmd": cmd})
            continue
        env = dict(os.environ, MODAL_PROFILE=profile)
        t0 = time.monotonic()
        proc = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=600)
        results.append({
            "profile": profile,
            "ok": proc.returncode == 0,
            "exit_code": proc.returncode,
            "elapsed_s": round(time.monotonic() - t0, 2),
            "stdout_tail": redact_secrets(proc.stdout or "")[-1200:],
            "stderr_tail": redact_secrets(proc.stderr or "")[-1200:],
        })
    return {
        "worker": str(worker),
        "deployed": sum(1 for r in results if r.get("ok")),
        "total": len(results),
        "results": results,
    }


# A separate explicit route for reviewed public Rust check inputs only. It never
# reads the multi-account pool/configuration, deploys a worker, or mounts volumes.
PUBLIC_CHECK_IMAGE = "docker.io/library/rust@sha256:5d3170f8660a07782d5ff42abc55601d2df51d49e5397a8f22247341a658e128"
PUBLIC_CHECK_APP = "moddedmc-public-api-pilot-dec28"
PUBLIC_CHECK_SDK = "1.7.1"
PUBLIC_CHECK_TIMEOUT = 300
_PUBLIC_CHECK_SCRIPT = r'''
set -euo pipefail
package="$1"; manifest="$2"; count="$3"; archive_sha="$4"; lock_sha="$5"; checksums_sha="$6"
src=/tmp/mmc-public-src
target=/tmp/mmc-public-target
home=/tmp/mmc-public-cargo-home
bin=/usr/local/rustup/toolchains/1.100.0-x86_64-unknown-linux-gnu/bin
export PATH="$bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
mkdir "$src" "$target" "$home"
(cd /pilot && sha256sum --check --strict --quiet source.sha256)
test "$(sha256sum /pilot/source.tar | cut -d ' ' -f 1)" = "$archive_sha"
tar -xf /pilot/source.tar -C "$src"
cd "$src"
verify_source() {
    test "$(sha256sum /pilot/files.sha256 | cut -d ' ' -f 1)" = "$checksums_sha"
    sha256sum --check --strict --quiet /pilot/files.sha256
    test "$(find . -type f -printf '.' | wc -c)" -eq "$count"
    test -z "$(find . -type l -print -quit)"
    test "$(sha256sum Cargo.lock | cut -d ' ' -f 1)" = "$lock_sha"
}
verify_source
"$bin/rustc" -Vv
"$bin/cargo" --version
check_start=$(date +%s%N)
set +e
env -i PATH="$PATH" HOME="$home" CARGO_HOME="$home" CARGO_TARGET_DIR="$target" \
    RUSTC="$bin/rustc" RUSTDOC="$bin/rustdoc" RUSTUP_HOME=/usr/local/rustup \
    CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse CARGO_NET_RETRY=0 CARGO_HTTP_TIMEOUT=30 \
    CARGO_BUILD_JOBS=4 "$bin/cargo" check --locked --tests -p "$package" --message-format=json \
    > /tmp/mmc-public-cargo.json
rc=$?
set -e
check_end=$(date +%s%N)
cat /tmp/mmc-public-cargo.json
if [ "$rc" -ne 0 ]; then exit "$rc"; fi
verify_source
python - "$src/$manifest" "$target" "$count" "$archive_sha" "$lock_sha" "$checksums_sha" "$((check_end-check_start))" <<'PY'
import hashlib
import json
from pathlib import Path
import sys
manifest, target, count, archive_sha, lock_sha, checksums_sha, elapsed_ns = sys.argv[1:]
target = Path(target)
raw = Path("/tmp/mmc-public-cargo.json").read_bytes()
selected = []
finished = []
for line in raw.splitlines():
    event = json.loads(line)
    if event.get("reason") == "build-finished":
        finished.append(event.get("success") is True)
    if (event.get("reason") == "compiler-artifact" and event.get("manifest_path") == manifest
            and event.get("profile", {}).get("test") is True and event.get("fresh") is False):
        for name in event.get("filenames", []):
            path = Path(name)
            if (path.suffix != ".rmeta" or path.resolve() != path or not path.is_file()
                    or not path.is_relative_to(target)):
                raise SystemExit("unexpected selected public check artifact")
            body = path.read_bytes()
            if len(body) > 8 << 20:
                raise SystemExit("oversized selected check metadata")
            selected.append({"path": name, "bytes": len(body), "sha256": hashlib.sha256(body).hexdigest()})
if finished != [True] or not selected:
    raise SystemExit("no fresh selected successful Cargo test-check metadata")
print(json.dumps({"mmc_public_check": 1, "files": int(count), "archive_sha256": archive_sha,
                  "lock_sha256": lock_sha, "checksums_sha256": checksums_sha,
                  "source_verified_after": True, "metadata": selected,
                  "cargo_elapsed_ns": int(elapsed_ns), "cargo_json_bytes": len(raw),
                  "cargo_json_sha256": hashlib.sha256(raw).hexdigest()}))
PY
'''


def _public_github_json(url: str) -> dict[str, Any]:
    class NoRedirect(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *args, **kwargs):
            raise ValueError("unexpected public GitHub metadata redirect")

    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    request = urllib.request.Request(url, headers={"User-Agent": "moddedmc-public-check",
                                                   "Accept": "application/vnd.github+json"})
    with opener.open(request, timeout=20) as reply:
        data = reply.read((2 << 20) + 1)
    if len(data) > 2 << 20:
        raise ValueError("oversized public GitHub metadata")
    doc = json.loads(data)
    if not isinstance(doc, dict):
        raise ValueError("invalid public GitHub metadata")
    return doc


def _verify_public_git(plan: dict[str, Any], getter=None) -> None:
    read = getter or _public_github_json
    base = "https://api.github.com/repos/devmogged/moddedMC-rust"
    repo = read(base)
    if (repo.get("private") is not False or repo.get("visibility") != "public"
            or str(repo.get("full_name", "")).lower() != "devmogged/moddedmc-rust"):
        raise ValueError("source repository is not independently public")
    commit = read(f'{base}/git/commits/{plan["head"]}')
    if commit.get("sha") != plan["head"] or commit.get("tree", {}).get("sha") != plan["rootTree"]:
        raise ValueError("public GitHub commit/tree does not match the reviewed source")


def _run_public_sdk(modal, payload: dict[str, Any]) -> dict[str, Any]:
    client = modal.Client.from_env()
    workspace = modal.Workspace.from_context(client=client)
    workspace.hydrate()
    if workspace.name != payload["workspace"]:
        raise ValueError("explicit Modal workspace identity did not match; no job launched")
    policy = modal.OutboundPolicy(routes=[
        modal.OutboundRoute.tls(domains=["index.crates.io", "static.crates.io"]),
        modal.OutboundRoute.any().block(),
    ])
    app = modal.App.lookup(PUBLIC_CHECK_APP, client=client, create_if_missing=True)
    image = modal.Image.from_registry(PUBLIC_CHECK_IMAGE, platform="linux/amd64", add_python="3.12")
    for key, remote in (("archive_path", "source.tar"), ("archive_manifest_path", "source.sha256"),
                        ("files_manifest_path", "files.sha256")):
        image = image.add_local_file(payload[key], f"/pilot/{remote}")
    start = time.monotonic()
    sb = modal.Sandbox.create(
        "bash", "-c", _PUBLIC_CHECK_SCRIPT, "public-check",
        payload["package"], payload["package_manifest"], str(payload["file_count"]),
        payload["archive_sha256"], payload["lock_sha256"], payload["checksums_sha256"],
        app=app, client=client, image=image, cpu=(4, 4), memory=(4096, 4096),
        timeout=PUBLIC_CHECK_TIMEOUT, outbound_policy=policy, secrets=[], volumes={},
        include_oidc_identity_token=False, pty=False,
    )
    try:
        sb.wait(raise_on_termination=False)
        rc = sb.poll()
        stdout, stderr = sb.stdout.read(), sb.stderr.read()
    finally:
        if sb.poll() is None:
            sb.terminate(wait=True)
        cleanup = sb.poll()
    return {"exit_code": rc, "terminal_exit_code": cleanup,
            "sandbox": sb.object_id, "elapsed_s": round(time.monotonic() - start, 6),
            "workspace_verified": True, "stdout": stdout, "stderr": stderr}


def _invoke_public_check(payload: dict[str, Any], profile: str, sdk_site: Path | None) -> dict[str, Any]:
    # The isolated child has only the explicit SDK profile. Provider credentials
    # are not read by our code, copied to the sandbox, or passed through arguments.
    runner = (
        "import sys, json, importlib.metadata\n"
        "if sys.argv[2]:\n    sys.path.insert(0, sys.argv[2])\n"
        "sys.path.insert(0, sys.argv[1])\n"
        "import modal, modal_proxy\n"
        "if importlib.metadata.version('modal') != modal_proxy.PUBLIC_CHECK_SDK:\n"
        "    raise SystemExit('unexpected Modal SDK version')\n"
        "print(json.dumps(modal_proxy._run_public_sdk(modal, json.load(sys.stdin))))\n"
    )
    allowed = {"HOME", "PATH", "LANG", "LC_ALL", "TMPDIR", "TEMP", "TMP", "SSL_CERT_FILE",
               "SSL_CERT_DIR", "SYSTEMROOT", "USERPROFILE", "APPDATA", "LOCALAPPDATA"}
    env = {k: v for k, v in os.environ.items() if k in allowed}
    env["MODAL_PROFILE"] = profile
    try:
        proc = subprocess.run(
            [sys.executable, "-I", "-c", runner, str(Path(__file__).resolve().parent),
             str(sdk_site.resolve(strict=True)) if sdk_site else ""],
            env=env, input=json.dumps(payload), capture_output=True, text=True,
            timeout=PUBLIC_CHECK_TIMEOUT + 60,
        )
    except subprocess.TimeoutExpired as exc:
        raise ValueError("public check invocation timed out; provider terminal state unconfirmed, do not retry") from exc
    if proc.returncode:
        raise ValueError("public check invocation failed; inspect provider terminal state, do not retry automatically: "
                         + redact_secrets(proc.stderr)[-800:])
    if len(proc.stdout.encode()) > 4 << 20:
        raise ValueError("oversized public check terminal result")
    lines = proc.stdout.splitlines()
    if not lines:
        raise ValueError("public check returned no terminal result")
    return json.loads(lines[-1])


def _validate_public_check_result(actual: dict[str, Any], payload: dict[str, Any]) -> bool:
    if (not isinstance(actual, dict) or actual.get("exit_code") != 0 or actual.get("terminal_exit_code") != 0
            or actual.get("workspace_verified") is not True or not actual.get("sandbox")):
        return False
    stdout = actual.get("stdout")
    if not isinstance(stdout, str) or len(stdout.encode()) > 2 << 20:
        return False
    if ("release: 1.100.0" not in stdout.splitlines()
            or "host: x86_64-unknown-linux-gnu" not in stdout.splitlines()
            or not any(line.startswith("cargo 1.100.0 ") for line in stdout.splitlines())):
        return False
    json_lines = [line for line in stdout.splitlines(keepends=True) if line.startswith("{")]
    try:
        events = [json.loads(line, object_pairs_hook=unique) for line in json_lines]
    except (TypeError, ValueError):
        return False
    if not all(isinstance(event, dict) for event in events):
        return False
    receipts = [event for event in events if event.get("mmc_public_check") == 1]
    if len(receipts) != 1 or [event.get("success") for event in events
                              if event.get("reason") == "build-finished"] != [True]:
        return False
    receipt = receipts[0]
    cargo_raw = "".join(line for line, event in zip(json_lines, events, strict=True) if "reason" in event).encode()
    elapsed_ns = receipt.get("cargo_elapsed_ns")
    if (type(elapsed_ns) is not int or not 0 < elapsed_ns <= PUBLIC_CHECK_TIMEOUT * 1_000_000_000
            or receipt.get("cargo_json_bytes") != len(cargo_raw)
            or receipt.get("cargo_json_sha256") != hashlib.sha256(cargo_raw).hexdigest()):
        return False
    if (receipt.get("files") != payload["file_count"]
            or receipt.get("archive_sha256") != payload["archive_sha256"]
            or receipt.get("lock_sha256") != payload["lock_sha256"]
            or receipt.get("checksums_sha256") != payload["checksums_sha256"]
            or receipt.get("source_verified_after") is not True):
        return False
    selected_manifest = "/tmp/mmc-public-src/" + payload["package_manifest"]
    selected = set()
    for event in events:
        if event.get("reason") != "compiler-artifact" or event.get("manifest_path") != selected_manifest:
            continue
        profile, names = event.get("profile"), event.get("filenames")
        if not isinstance(profile, dict) or not isinstance(names, list) or not all(isinstance(v, str) for v in names):
            return False
        if profile.get("test") is True and event.get("fresh") is False:
            selected.update(names)
    rows = receipt.get("metadata")
    if (not selected or not isinstance(rows, list) or len(rows) != len(selected)
            or not all(isinstance(r, dict) and isinstance(r.get("path"), str) for r in rows)):
        return False
    return (set(r["path"] for r in rows) == selected
            and all(PurePosixPath(r["path"]).as_posix() == r["path"]
                    and PurePosixPath(r["path"]).is_relative_to(PurePosixPath("/tmp/mmc-public-target"))
                    and ".." not in PurePosixPath(r["path"]).parts and r["path"].endswith(".rmeta")
                    and type(r.get("bytes")) is int and 0 <= r["bytes"] <= 8 << 20
                    and re.fullmatch(r"[0-9a-f]{64}", str(r.get("sha256", "")))
                    and (r["bytes"] != 0 or r["sha256"] == hashlib.sha256(b"").hexdigest()) for r in rows))


def public_check_manifest(root: Path, head: str, package: str, compile_data: list[str], *, getter=None):
    """Public Git metadata and local immutable objects only; no account or provider calls."""
    root = root.resolve(strict=True)
    tree = port_delta.public_check_git_tree(root, head)
    _verify_public_git({"head": head, "rootTree": tree}, getter)
    plan = port_delta.prepare_public_check_manifest(root, head, package, compile_data=compile_data)
    if plan["rootTree"] != tree:
        raise ValueError("public Git manifest tree changed during preparation")
    return plan


def public_check(root: Path, manifest: Path, manifest_sha: str, profile: str, workspace: str, *,
                 compile_data_sha: str | None = None, sdk_site: Path | None = None,
                 execute: bool = False, getter=None, invoker=None) -> dict[str, Any]:
    if not all(re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}", v) for v in (profile, workspace)):
        raise ValueError("explicit valid Modal profile and workspace required")
    if manifest.is_symlink() or not manifest.is_file():
        raise ValueError("reviewed public source manifest must be a regular local file")
    with manifest.open("rb") as file:
        raw = file.read((2 << 20) + 1)
    if len(raw) > 2 << 20 or hashlib.sha256(raw).hexdigest() != manifest_sha:
        raise ValueError("reviewed source manifest SHA-256 mismatch")
    plan = json.loads(raw, object_pairs_hook=unique)
    if not isinstance(plan, dict):
        raise ValueError("invalid reviewed public source manifest")
    packed = port_delta.pack_public_check(root, plan, compile_data_sha=compile_data_sha)
    _verify_public_git(plan, getter)
    payload = {k: v for k, v in packed.items() if k not in {"archive", "checksums"}}
    summary = {"backend": "modal-public-check", "profile": profile, "workspace": workspace,
               "source_manifest_sha256": manifest_sha, "image": PUBLIC_CHECK_IMAGE,
               "toolchain": "1.100.0", "sdk": PUBLIC_CHECK_SDK, "scope": "check-only", **payload}
    if not execute:
        return {"success": True, "executed": False, **summary}
    with tempfile.TemporaryDirectory(prefix="mmc-public-check-") as directory:
        source = Path(directory)
        (source / "source.tar").write_bytes(packed["archive"])
        (source / "source.sha256").write_text(payload["archive_sha256"] + "  source.tar\n", encoding="ascii")
        (source / "files.sha256").write_bytes(packed["checksums"])
        payload.update(workspace=workspace, archive_path=str(source / "source.tar"),
                       archive_manifest_path=str(source / "source.sha256"),
                       files_manifest_path=str(source / "files.sha256"))
        actual = (invoker or _invoke_public_check)(payload, profile, sdk_site)
    success = _validate_public_check_result(actual, payload)
    return {"success": success, "executed": True, **summary, "actual": actual}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="modal_proxy.py", description=__doc__)
    sub = parser.add_subparsers(dest="subcmd", required=True)

    def _add_common(p):
        p.add_argument("--config", type=Path, default=None, help="Path to backends.json (default ~/.config/moddedmc/backends.json)")
        p.add_argument("--state-dir", type=Path, default=None, help="Proxy state directory")

    p_st = sub.add_parser("status", help="Show per-account Modal health, active jobs, and estimated spend")
    _add_common(p_st)

    p_dep = sub.add_parser("deploy-all", help="Deploy modal_worker.py and cache volumes to all configured accounts")
    _add_common(p_dep)
    p_dep.add_argument("--profile", action="append", default=[], help="Deploy only specific profile(s)")
    p_dep.add_argument("--dry-run", action="store_true")

    p_rst = sub.add_parser("reset", help="Reset circuit breaker / quota state for an account profile")
    _add_common(p_rst)
    p_rst.add_argument("--profile", required=True)
    p_rst.add_argument("--clear-spend", action="store_true")

    p_plan = sub.add_parser("public-check-manifest", help="Draft one public-only locked check source manifest; no provider")
    p_plan.add_argument("--root", type=Path, required=True)
    p_plan.add_argument("--commit", required=True, help="Exact public source commit SHA")
    p_plan.add_argument("--package", required=True)
    p_plan.add_argument("--compile-data", action="append", default=[], help="Exact independently approved compile-data path")

    p_public = sub.add_parser("public-check", help="One independently reviewed public-only locked Rust check")
    p_public.add_argument("--root", type=Path, required=True)
    p_public.add_argument("--manifest", type=Path, required=True)
    p_public.add_argument("--manifest-sha256", required=True)
    p_public.add_argument("--compile-data-sha256")
    p_public.add_argument("--profile", required=True)
    p_public.add_argument("--workspace", required=True)
    p_public.add_argument("--sdk-site", type=Path)
    p_public.add_argument("--execute", action="store_true", help="Explicitly admit one real provider check")

    p_run = sub.add_parser("run", help="Run a command remotely through the multi-account Modal proxy")
    _add_common(p_run)
    p_run.add_argument("--root", type=Path, default=None, help="Git checkout root (defaults to cwd)")
    p_run.add_argument("--cwd", type=Path, default=None)
    p_run.add_argument("--kind", choices=("build", "native", "stock", "light"), default="build")
    p_run.add_argument("--crates", default="", help="Comma-separated crate names for cache affinity")
    p_run.add_argument("--timeout", type=float, default=None, help="Hard per-job wall-clock timeout in seconds")
    p_run.add_argument("cmd", nargs=argparse.REMAINDER)

    args = parser.parse_args(argv)
    if args.subcmd == "public-check-manifest":
        print(json.dumps(public_check_manifest(args.root, args.commit, args.package, args.compile_data), indent=2))
        return 0
    if args.subcmd == "public-check":
        report = public_check(args.root, args.manifest, args.manifest_sha256, args.profile, args.workspace,
                              compile_data_sha=args.compile_data_sha256, sdk_site=args.sdk_site,
                              execute=args.execute)
        print(json.dumps(report, indent=2))
        return 0 if report["success"] else 1
    if args.subcmd == "status":
        pool = ModalAccountPool(config_path=args.config, state_dir=args.state_dir)
        print(json.dumps(pool.status(), indent=2))
        return 0
    if args.subcmd == "deploy-all":
        report = deploy_all(config_path=args.config, profiles=args.profile or None, dry_run=args.dry_run)
        print(json.dumps(report, indent=2))
        return 0 if (args.dry_run or report["deployed"] == report["total"]) else 1
    if args.subcmd == "reset":
        pool = ModalAccountPool(config_path=args.config, state_dir=args.state_dir)
        pool.reset_account(args.profile, clear_spend=args.clear_spend)
        print(json.dumps(pool.status(), indent=2))
        return 0
    if args.subcmd == "run":
        cmd = list(args.cmd or [])
        if cmd and cmd[0] == "--":
            cmd = cmd[1:]
        if not cmd:
            parser.error("supply a command after --")
        pool = ModalAccountPool(config_path=args.config, state_dir=args.state_dir)
        crates = [c.strip() for c in args.crates.split(",") if c.strip()]
        rc, res = pool.dispatch_job(
            cmd=cmd, checkout_root=args.root or Path.cwd(), cwd=args.cwd,
            kind=args.kind, crates=crates, timeout_s=args.timeout,
        )
        print(json.dumps({"exit_code": rc, **res}, indent=2))
        return rc
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
