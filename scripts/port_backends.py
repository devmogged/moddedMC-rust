#!/usr/bin/env python3
"""Pluggable BackendExecutor interface and router for scripts/port_queue.py.

Ordinary queue workers and status use only LocalExecutor, without reading
remote configuration or selecting accounts. Only explicit auto mode may use
actual occupied local capacity to admit an eligible normal build/Stock
overflow. Named one-time recovery/prebuild is a separate workflow.
"""

from __future__ import annotations

import abc
import json
import os
from pathlib import Path
import sys
import time
from typing import Any

import modal_proxy


class BackendUnavailableError(RuntimeError):
    """No eligible backend can execute the requested job under the active routing policy."""


class BackendExecutor(abc.ABC):
    name: str = "abstract"

    @abc.abstractmethod
    def can_handle(self, kind: str, *, local_slots_free: bool = True) -> bool:
        """Return whether this executor can currently accept a job of `kind`."""

    @abc.abstractmethod
    def execute(
        self,
        exec_row: dict[str, Any],
        *,
        slot_id: int | None,
        build_slots: int,
        cap: dict[str, Any],
        qdir: Path | str | None,
        linker: str | None,
        active_procs: dict[str, Any],
        procs_lock: Any,
        demand: dict[str, Any],
        stop_event: Any = None,
    ) -> tuple[int, dict[str, Any]]:
        """Execute a claimed queue item and return (exit_code, result_dict)."""


class LocalExecutor(BackendExecutor):
    """Wraps port_queue.py's existing local subprocess execution."""

    name = "local"

    def __init__(self, local_runner, *, config: dict[str, Any] | None = None) -> None:
        self._local_runner = local_runner
        self._config = config or modal_proxy.load_backends_config()

    def is_allowed_for_heavy(self, *, remote_available: bool = False) -> bool:
        if not modal_proxy.is_laptop_host():
            return True
        if bool(self._config.get("allow_local_laptop", False)):
            return True
        if os.environ.get("MMC_ALLOW_LOCAL_LAPTOP", "").strip().lower() in ("1", "true", "yes"):
            return True
        # Keep laptop off heavy compute whenever remote backends are configured OR
        # backends.json explicitly opted into distributed routing (`allow_local_laptop: false`).
        if (remote_available or self._config.get("_config_present")
                or self._config.get("require_explicit_local_laptop")):
            return False
        # Standalone developer / CI unit tests with no backends.json fall back locally.
        return True

    def can_handle(self, kind: str, *, local_slots_free: bool = True, remote_available: bool = False) -> bool:
        if kind == "light":
            return True
        if not self.is_allowed_for_heavy(remote_available=remote_available):
            return False
        return local_slots_free

    def execute(
        self,
        exec_row: dict[str, Any],
        *,
        slot_id: int | None,
        build_slots: int,
        cap: dict[str, Any],
        qdir: Path | str | None,
        linker: str | None,
        active_procs: dict[str, Any],
        procs_lock: Any,
        demand: dict[str, Any],
        stop_event: Any = None,
    ) -> tuple[int, dict[str, Any]]:
        if (exec_row["kind"] != "light" and self._config.get("require_explicit_local_laptop")
                and not self.is_allowed_for_heavy()):
            return 1, {"backend": "local", "error": "laptop heavy compute is disabled in local-only mode"}
        rc, res = self._local_runner(
            exec_row, slot_id, build_slots, cap, qdir, linker, active_procs, procs_lock, demand, stop_event,
        )
        if isinstance(res, dict):
            res.setdefault("backend", "local")
        return rc, res


def normal_overflow_env(captured):
    """Only known portable ordinary build/Stock literals may change remote execution.

    The existing remote worker already drops host-only PATH, HOME, compiler
    locations and other nonportable settings. Preserve that isolation;
    ordinary overflow never ships arbitrary broad forwarded-prefix overrides.
    The distinct explicitly authorized lower-level provider workflow is unchanged.
    """
    if not isinstance(captured, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in captured.items()):
        return None
    portable = {}
    local_controls = {"MMC_PORT_BACKEND", "MMC_PORT_QUEUE_DIR", "MMC_PORT_WORKTREE",
                      "MMC_PORT_BUILD_SLOTS", "MMC_PORT_BUILD_CPU_CAP", "MMC_PORT_JOBS",
                      "MMC_CLIENT_SLOTS", "MMC_CLIENT_GRADLE_HOME"}
    accepted = {
        "MMC_PORT_CARGO_PROFILE": {"dev-pack", "dev", "pack", "release"},
        "CARGO_PROFILE_PACK_INCREMENTAL": {"false"},
        "MMC_CLIENT_OFFLINE": {"1"},
        "MMC_CLIENT_HEADLESS_AUDIO": {"pulse"},
        "MMC_CLIENT_GRADLE_DAEMON": {"0"},
        "RUST_BACKTRACE": {"0", "1", "full"},
        "RUST_LOG": {"off", "error", "warn", "info", "debug", "trace"},
    }
    for key, value in captured.items():
        if key in accepted:
            if value not in accepted[key]:
                return None
            portable[key] = value
        elif key in local_controls:
            continue
        elif key in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"):
            if value:
                return None
        elif key.startswith(("CARGO_PROFILE_", "MMC_PORT_", "MMC_CLIENT_")):
            return None
    return portable


class ModalExecutor(BackendExecutor):
    """Dispatches eligible ordinary overflow across preauthorized Modal accounts."""

    name = "modal"

    def __init__(
        self,
        *,
        pool: modal_proxy.ModalAccountPool | None = None,
        config: dict[str, Any] | None = None,
        qdir: Path | str | None = None,
    ) -> None:
        self._config = config or modal_proxy.load_backends_config()
        state_dir = (Path(qdir).resolve() / "modal-proxy") if qdir is not None else None
        self.pool = pool or modal_proxy.ModalAccountPool(config=self._config, state_dir=state_dir)

    def has_healthy_capacity(self, *, kind: str | None = None) -> bool:
        if not self.pool.profiles:
            return False
        st = self.pool.status()
        if kind == "build":
            max_build = int(self.pool.modal_cfg.get("max_build_concurrency_per_account", modal_proxy.DEFAULT_MAX_BUILD_CONCURRENCY))
            return any(a["health"] == "healthy" and int(a.get("build_in_flight", 0)) < max_build for a in st["accounts"])
        return st["healthy_accounts"] > 0

    def allows_kind(self, kind: str, *, laptop_host: bool = False) -> bool:
        if kind == "light":
            return False
        if laptop_host:
            return True
        eligible = self.pool.modal_cfg.get("eligible_kinds")
        if eligible is None:
            eligible = list(modal_proxy.DEFAULT_MODAL_ELIGIBLE_KINDS)
        return kind in set(eligible)

    def can_handle(self, kind: str, *, local_slots_free: bool = True, laptop_host: bool = False) -> bool:
        if not self.allows_kind(kind, laptop_host=laptop_host):
            return False
        return self.has_healthy_capacity(kind=kind)

    def execute(
        self,
        exec_row: dict[str, Any],
        *,
        slot_id: int | None,
        build_slots: int,
        cap: dict[str, Any],
        qdir: Path | str | None,
        linker: str | None,
        active_procs: dict[str, Any],
        procs_lock: Any,
        demand: dict[str, Any],
        stop_event: Any = None,
    ) -> tuple[int, dict[str, Any]]:
        import port_queue

        reserved_lease = demand.get("_modal_lease") if isinstance(demand, dict) else None

        def _release_reserved() -> None:
            nonlocal reserved_lease
            if reserved_lease is not None:
                self.pool.cancel_lease(reserved_lease[1])
                reserved_lease = None

        cmd = json.loads(exec_row["cmd_json"])
        captured_env = json.loads(exec_row["env_json"] or "{}")
        crates = json.loads(exec_row["crates_json"] or "[]")
        cwd = exec_row["cwd"] or exec_row["checkout_root"]
        portable_env = normal_overflow_env(captured_env)
        trusted_control = demand.get("_overflow_control") if isinstance(demand, dict) else None
        if portable_env is None or not trusted_control:
            _release_reserved()
            return 1, {"backend": "modal", "error": "ordinary overflow environment/control admission is missing or unsupported"}

        def _check_checkout(stage: str) -> dict[str, Any] | None:
            if not port_queue._normal_overflow_checkout(exec_row, trusted_control):
                return {"backend": "modal", "error": f"checkout or trusted launcher changed {stage} normal overflow, submit current inputs"}
            return None

        if stop_event is not None and stop_event.is_set():
            _release_reserved()
            return 1, {"backend": "modal", "error": "worker stopping before remote dispatch"}
        if problem := _check_checkout("before"):
            _release_reserved()
            return 1, problem

        def _cross_launch_boundary() -> bool:
            if stop_event is not None and stop_event.is_set():
                return False
            if not port_queue._begin_launch(qdir, exec_row["exec_id"], exec_row["attempt"]):
                return False
            if stop_event is not None and stop_event.is_set():
                port_queue._not_launched(qdir, exec_row["exec_id"], exec_row["attempt"])
                return False
            return True

        try:
            rc, res = self.pool.dispatch_job(
                cmd=cmd,
                checkout_root=exec_row["checkout_root"],
                cwd=cwd,
                kind=exec_row["kind"],
                crates=crates,
                env=portable_env,
                expected_checkout=(exec_row["git_head"], exec_row["input_sig"]),
                plan_sha256=exec_row["plan_sha256"],
                plan_path=exec_row["plan_path"],
                reserved_lease=reserved_lease,
                before_invoke_hook=_cross_launch_boundary,
                stop_event=stop_event,
                active_procs=active_procs,
                procs_lock=procs_lock,
                exec_id=exec_row["exec_id"],
            )
            reserved_lease = None
        except Exception:
            _release_reserved()
            raise

        res.setdefault("slot_id", slot_id)
        res.setdefault("cwd", cwd)
        res.setdefault("checkout_root", exec_row["checkout_root"])

        if rc == 0 and (problem := _check_checkout("during")):
            return 1, problem

        # Preserve port_queue's exact inline diagnosis and gameplay evidence checks on returned receipts.
        if rc != 0 and exec_row["plan_path"]:
            diag = port_queue._inline_diagnose(exec_row["plan_path"], exec_row["checkout_root"], exec_row["plan_sha256"])
            if diag is not None:
                res["diagnosis"] = diag
        elif rc == 0 and exec_row["plan_path"] and exec_row["plan_sha256"] and "--run-cohort" in cmd:
            try:
                if evidence := port_queue._gameplay_evidence(exec_row):
                    res["evidence"] = evidence
            except Exception as exc:
                res["evidence_unavailable"] = f"Inspect the original claim before retrying. {str(exc)[:180]}"
        return rc, res


class SshExecutor(BackendExecutor):
    """Pluggable interface for future dedicated Linux SSH worker boxes (disabled by default)."""

    name = "ssh"

    def __init__(self, *, config: dict[str, Any] | None = None) -> None:
        self._config = config or modal_proxy.load_backends_config()
        ssh_cfg = self._config.get("ssh") or {}
        self.enabled = bool(ssh_cfg.get("enabled", False))
        self.hosts = list(ssh_cfg.get("hosts", ()))

    def can_handle(self, kind: str, *, local_slots_free: bool = True) -> bool:
        return self.enabled and bool(self.hosts) and kind != "light"

    def execute(
        self,
        exec_row: dict[str, Any],
        *,
        slot_id: int | None,
        build_slots: int,
        cap: dict[str, Any],
        qdir: Path | str | None,
        linker: str | None,
        active_procs: dict[str, Any],
        procs_lock: Any,
        demand: dict[str, Any],
        stop_event: Any = None,
    ) -> tuple[int, dict[str, Any]]:
        raise NotImplementedError(
            f"SshExecutor stub invoked for {exec_row['kind']} (hosts={len(self.hosts)}); "
            "configure an SSH transport implementation before enabling ssh.enabled"
        )


def _designated_colab_primary() -> bool:
    """Explicitly designated Linux Colab worker, never arbitrary headless or CI."""
    return (sys.platform.startswith("linux")
            and os.environ.get("MMC_HOST_ROLE", "").strip().lower() == "colab")


class BackendRouter:
    """Routes queued executions across LocalExecutor (Colab), ModalExecutor, and SshExecutor."""

    def __init__(
        self,
        *,
        local_runner,
        qdir: Path | str | None = None,
        config: dict[str, Any] | None = None,
        modal_pool: modal_proxy.ModalAccountPool | None = None,
    ) -> None:
        requested_mode = os.environ.get("MMC_PORT_BACKEND", "").strip().lower()
        # A job hint or a remote configuration file is not permission to dispatch.
        # Decide this before any config/profile read or account-pool initialization.
        # The ordinary queue may opt into *measured local overflow* only.
        # Direct one-time recovery/prebuild has its separate named workflow;
        # a legacy direct backend request must not initialize or dispatch it.
        self.direct_remote_denied = requested_mode in ("modal", "ssh")
        self.mode = "auto" if requested_mode == "auto" else "local"
        if self.mode == "local":
            self.config = {
                "allow_local_laptop": False,
                "require_explicit_local_laptop": True,
                "prefer_local_on_colab": True,
                "routing_policy": "local_only",
            }
            self.local = LocalExecutor(local_runner, config=self.config)
            self.modal = None
            self.ssh = None
            return
        self.config = config if config is not None else modal_proxy.load_backends_config()
        self.local = LocalExecutor(local_runner, config=self.config)
        policy = str(self.config.get("routing_policy", "colab_first_then_modal")).strip().lower()
        self.modal = (ModalExecutor(pool=modal_pool, config=self.config, qdir=qdir)
                      if policy == "colab_first_then_modal" and _designated_colab_primary() else None)
        self.ssh = None  # Normal overflow is Modal only; no implicit SSH path.

    def remote_capacity(self) -> int:
        if self.modal is None or not _designated_colab_primary():
            return 0
        return len(self.modal.pool.profiles) * int(self.modal.pool.modal_cfg.get("max_concurrency_per_account", 4))

    def choose(
        self,
        kind: str,
        *,
        local_slots_free: bool = True,
        local_overflow: bool = False,
        preferred_backend: str | None = None,
    ) -> BackendExecutor:
        if self.mode == "local":
            if self.direct_remote_denied and kind != "light":
                raise BackendUnavailableError("direct remote mode is disabled in the ordinary queue; use the authorized named recovery/prebuild")
            if kind != "light" and not self.local.is_allowed_for_heavy():
                raise BackendUnavailableError("laptop heavy compute is disabled in local-only mode")
            return self.local
        if kind == "light":
            return self.local
        # A hint or stale legacy burst policy is not admission.
        if preferred_backend and preferred_backend.strip().lower() not in ("local", "auto"):
            raise BackendUnavailableError("direct remote hint is disabled in the ordinary queue")
        if modal_proxy.is_laptop_host():
            # No observable occupied Colab reservation exists on a laptop.
            if not self.local.is_allowed_for_heavy(remote_available=True):
                raise BackendUnavailableError("laptop heavy compute is disabled; ordinary overflow requires actual local Colab reservations")
            return self.local
        if (preferred_backend or "").strip().lower() == "local" or local_slots_free:
            return self.local
        if self.has_remote_spillover(kind, local_overflow=local_overflow):
            return self.modal
        # Queue retains this ready item locally until it actually fits.
        # Native, pressure-only admission and exhausted/disabled accounts
        # never become remote fallback.
        return self.local

    def has_remote_spillover(self, kind: str, *, local_overflow: bool = False) -> bool:
        if (self.mode != "auto" or not local_overflow or kind not in ("stock", "build")
                or not _designated_colab_primary() or modal_proxy.is_laptop_host() or self.modal is None):
            return False
        # Legacy modal_heavy_burst, local_only and unknown policies cannot
        # override the current explicit Colab-first overflow rule.
        if str(self.config.get("routing_policy", "colab_first_then_modal")).strip().lower() != "colab_first_then_modal":
            return False
        return self.modal.can_handle(kind, laptop_host=False)

    def summary(self) -> dict[str, Any]:
        return {
            "host_role": "laptop" if modal_proxy.is_laptop_host() else "colab_or_vm",
            "allow_local_laptop": bool(self.config.get("allow_local_laptop", False)),
            "prefer_local_on_colab": bool(self.config.get("prefer_local_on_colab", True)),
            "routing_policy": self.config.get("routing_policy", "colab_first_then_modal"),
            "mode": self.mode,
            "modal": ({"enabled": False, "observed": False} if self.modal is None
                      else self.modal.pool.status()),
            "ssh": ({"enabled": False, "hosts": 0} if self.ssh is None
                    else {"enabled": self.ssh.enabled, "hosts": len(self.ssh.hosts)}),
        }
