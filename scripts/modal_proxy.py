#!/usr/bin/env python3
"""Multi-account Modal CLI proxy with least-in-flight selection, cache affinity, and circuit breaker.

Reads ONLY profile names from ~/.modal.toml (never reads, logs, or commits token secrets)
and pool configuration from ~/.config/moddedmc/backends.json (strictly outside git).
"""

from __future__ import annotations

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import tomllib
from typing import Any

import port_delta

DEFAULT_APP_NAME = "moddedmc-worker"
DEFAULT_MAX_CONCURRENCY = 4
DEFAULT_SOFT_SPEND_CAP_USD = 28.0
DEFAULT_JOB_TIMEOUT_S = 600
DEFAULT_CIRCUIT_COOLDOWN_S = 300.0
# Modal CPU container approximate rate ($/vCPU-sec) for conservative spend tracking.
DEFAULT_RATE_USD_PER_CPU_SEC = 0.000038
DEFAULT_WORKER_CPUS = 4.0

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
            "max_concurrency_per_account": DEFAULT_MAX_CONCURRENCY,
            "soft_spend_cap_usd_per_account": DEFAULT_SOFT_SPEND_CAP_USD,
            "job_timeout_s": DEFAULT_JOB_TIMEOUT_S,
            "circuit_breaker_cooldown_s": DEFAULT_CIRCUIT_COOLDOWN_S,
            "rate_usd_per_cpu_sec": DEFAULT_RATE_USD_PER_CPU_SEC,
            "worker_cpus": DEFAULT_WORKER_CPUS,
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


class ModalPoolExhaustedError(RuntimeError):
    """All configured Modal accounts are circuit-broken, quota-exhausted, or spend-capped."""


class ModalAccountPool:
    """Multi-account Modal dispatcher with least-in-flight balancing, crate affinity, and failover."""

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

    def acquire_account(self, *, crates: list[str] | tuple[str, ...] = (), exclude: set[str] | None = None) -> str:
        """Atomically select and reserve the best healthy Modal account (least-in-flight + crate affinity + RR)."""
        excluded = set(exclude or ())
        now = time.time()
        max_conc = int(self.modal_cfg.get("max_concurrency_per_account", DEFAULT_MAX_CONCURRENCY))
        spend_cap = float(self.modal_cfg.get("soft_spend_cap_usd_per_account", DEFAULT_SOFT_SPEND_CAP_USD))
        crate_list = [c for c in crates if c]

        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            rows = conn.execute(
                "SELECT * FROM modal_accounts WHERE profile IN ({})".format(
                    ",".join("?" for _ in self.profiles) or "''"
                ),
                tuple(self.profiles),
            ).fetchall()

            affinity_map: dict[str, int] = {}
            if crate_list:
                aff_rows = conn.execute(
                    "SELECT profile, COUNT(*) AS hits FROM modal_crate_affinity "
                    f"WHERE crate IN ({','.join('?' for _ in crate_list)}) GROUP BY profile",
                    tuple(crate_list),
                ).fetchall()
                affinity_map = {r["profile"]: int(r["hits"]) for r in aff_rows}

            candidates: list[tuple[tuple[int, int, float, str], sqlite3.Row]] = []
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
                # Primary: least in-flight; Secondary: warm crate cache affinity; Tertiary: round-robin LRU.
                aff_hits = affinity_map.get(prof, 0)
                score = (int(row["in_flight"]), -aff_hits, float(row["last_dispatched_at"]), prof)
                candidates.append((score, row))

            if not candidates:
                conn.commit()
                raise ModalPoolExhaustedError(
                    f"no healthy Modal account available (configured={len(self.profiles)}, excluded={len(excluded)})"
                )

            candidates.sort(key=lambda item: item[0])
            chosen = candidates[0][1]["profile"]
            conn.execute(
                "UPDATE modal_accounts SET in_flight = in_flight + 1, last_dispatched_at = ? WHERE profile = ?",
                (now, chosen),
            )
            conn.commit()
            return chosen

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
    ) -> float:
        """Release slot, record estimated spend & crate affinity, and trip circuit breaker if needed."""
        now = time.time()
        cpus = float(self.modal_cfg.get("worker_cpus", DEFAULT_WORKER_CPUS))
        rate = float(self.modal_cfg.get("rate_usd_per_cpu_sec", DEFAULT_RATE_USD_PER_CPU_SEC))
        est_cost = round(max(0.0, elapsed_s) * cpus * rate, 6)
        cooldown = float(self.modal_cfg.get("circuit_breaker_cooldown_s", DEFAULT_CIRCUIT_COOLDOWN_S))
        safe_detail = redact_secrets(error_detail)[:300]

        with closing(connect_proxy_db(self.state_dir)) as conn:
            conn.execute("BEGIN IMMEDIATE")
            conn.execute(
                "UPDATE modal_accounts SET "
                "in_flight = MAX(0, in_flight - 1), "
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
            if clear_spend:
                conn.execute(
                    "UPDATE modal_accounts SET circuit_open_until = 0, quota_exhausted = 0, "
                    "estimated_spend_usd = 0.0, last_error = NULL WHERE profile = ?",
                    (profile,),
                )
            else:
                conn.execute(
                    "UPDATE modal_accounts SET circuit_open_until = 0, quota_exhausted = 0, "
                    "last_error = NULL WHERE profile = ?",
                    (profile,),
                )
            conn.commit()

    def _default_invoke(self, profile: str, payload: dict[str, Any], timeout_s: float) -> dict[str, Any]:
        """Invoke the deployed Modal worker function in an isolated child process with MODAL_PROFILE."""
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
        try:
            proc = subprocess.run(
                [sys.executable, "-B", "-c", runner],
                input=json.dumps(payload),
                env=env,
                capture_output=True,
                text=True,
                timeout=timeout_s + 30.0,
            )
        except subprocess.TimeoutExpired as exc:
            return {
                "exit_code": 124,
                "stdout_tail": "",
                "stderr_tail": f"Modal remote job exceeded hard timeout ({timeout_s}s): {exc}",
                "timed_out": True,
                "infra_error": False,
            }
        if proc.returncode != 0:
            err = redact_secrets((proc.stderr or "") + "\n" + (proc.stdout or ""))
            return {
                "exit_code": proc.returncode,
                "stdout_tail": redact_secrets(proc.stdout or "")[-4000:],
                "stderr_tail": err[-4000:],
                "infra_error": True,
                "quota_error": is_quota_or_rate_error(err, proc.returncode),
            }
        lines = [l for l in (proc.stdout or "").splitlines() if l.strip()]
        if not lines:
            return {
                "exit_code": 1,
                "stdout_tail": "",
                "stderr_tail": "empty response from Modal worker",
                "infra_error": True,
            }
        return json.loads(lines[-1])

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
    ) -> tuple[int, dict[str, Any]]:
        """Package dirty worktree delta, dispatch across Modal accounts with automatic failover, and write back receipts."""
        root = Path(checkout_root).resolve(strict=True)
        workdir = Path(cwd).resolve() if cwd else root
        rel_cwd = workdir.relative_to(root).as_posix() if workdir.is_relative_to(root) else "."
        hard_timeout = float(timeout_s if timeout_s is not None else self.modal_cfg.get("job_timeout_s", DEFAULT_JOB_TIMEOUT_S))

        delta = port_delta.pack_delta(root, plan_sha256=plan_sha256)
        # Rebase local checkout-absolute script paths in cmd to relative paths for remote execution.
        remote_cmd: list[str] = []
        root_str = str(root)
        for idx, tok in enumerate(cmd):
            if idx == 0 and Path(tok).stem.lower().startswith(("python", "py")):
                remote_cmd.append("python3")
                continue
            try:
                p = Path(tok)
                if p.is_absolute() and p.resolve().is_relative_to(root):
                    remote_cmd.append(p.resolve().relative_to(root).as_posix())
                    continue
            except OSError:
                pass
            if tok.startswith(root_str):
                remote_cmd.append(tok[len(root_str):].lstrip("/\\").replace("\\", "/"))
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
        while True:
            profile = self.acquire_account(crates=crates, exclude=tried)
            tried.add(profile)
            t0 = time.monotonic()
            try:
                resp = self._invoker(profile, payload, hard_timeout)
            except Exception as exc:
                elapsed = time.monotonic() - t0
                err_txt = redact_secrets(str(exc))
                quota_hit = is_quota_or_rate_error(err_txt)
                cost = self.release_account(
                    profile, kind=kind, ok=False, elapsed_s=elapsed, crates=crates,
                    quota_error=quota_hit, transient_error=not quota_hit, error_detail=err_txt,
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
        with closing(connect_proxy_db(self.state_dir)) as conn:
            rows = conn.execute("SELECT * FROM modal_accounts ORDER BY profile").fetchall()
            affs = conn.execute("SELECT profile, crate FROM modal_crate_affinity ORDER BY last_used_at DESC").fetchall()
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
                "max_concurrency": max_conc,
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

    p_run = sub.add_parser("run", help="Run a command remotely through the multi-account Modal proxy")
    _add_common(p_run)
    p_run.add_argument("--root", type=Path, default=None, help="Git checkout root (defaults to cwd)")
    p_run.add_argument("--cwd", type=Path, default=None)
    p_run.add_argument("--kind", choices=("build", "native", "stock", "light"), default="build")
    p_run.add_argument("--crates", default="", help="Comma-separated crate names for cache affinity")
    p_run.add_argument("--timeout", type=float, default=None, help="Hard per-job wall-clock timeout in seconds")
    p_run.add_argument("cmd", nargs=argparse.REMAINDER)

    args = parser.parse_args(argv)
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
