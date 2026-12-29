#!/usr/bin/env python3
"""Pluggable BackendExecutor interface and router for scripts/port_queue.py.

Ordinary queue workers and status use only LocalExecutor, without reading
remote configuration or selecting accounts. Remote routing is opt-in through
the worker's explicit MMC_PORT_BACKEND mode (auto, modal, or ssh).
"""

from __future__ import annotations

import abc
import json
import os
from pathlib import Path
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


class ModalExecutor(BackendExecutor):
    """Dispatches heavy build, native, and stock jobs across multiple Modal accounts."""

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
        checks = port_queue._is_checks_command(cmd)
        verify = port_queue._is_verify_command(cmd) or checks

        def _check_checkout(stage: str) -> dict[str, Any] | None:
            try:
                head, current = port_queue._worktree_identity(exec_row["checkout_root"])
            except port_queue.GitIdentityError as exc:
                return {"backend": "modal", "error": f"checkout identity unavailable {stage} verification: {exc}"}
            if head == "no-git" or head.startswith("unborn:"):
                return {"backend": "modal", "error": f"fixed-checkout verification requires a Git worktree ({stage} verification)"}
            if current != exec_row["input_sig"]:
                return {"backend": "modal", "error": f"checkout changed {stage} verification, submit the current inputs"}
            return None

        if stop_event is not None and stop_event.is_set():
            _release_reserved()
            return 1, {"backend": "modal", "error": "worker stopping before remote dispatch"}
        if verify and (problem := _check_checkout("before")):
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
                env=captured_env,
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

        if verify and rc == 0 and (problem := _check_checkout("during")):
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
        self.mode = requested_mode if requested_mode in ("auto", "modal", "ssh") else "local"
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
        self.modal = ModalExecutor(pool=modal_pool, config=self.config, qdir=qdir)
        self.ssh = SshExecutor(config=self.config)

    def remote_capacity(self) -> int:
        if self.modal is None:
            return 0
        return len(self.modal.pool.profiles) * int(self.modal.pool.modal_cfg.get("max_concurrency_per_account", 4))

    def choose(
        self,
        kind: str,
        *,
        local_slots_free: bool = True,
        preferred_backend: str | None = None,
    ) -> BackendExecutor:
        if self.mode == "local":
            if kind != "light" and not self.local.is_allowed_for_heavy():
                raise BackendUnavailableError("laptop heavy compute is disabled in local-only mode")
            return self.local
        override = (preferred_backend or self.mode).strip().lower()
        if override == "local":
            return self.local
        if override == "modal":
            if not self.modal.has_healthy_capacity():
                raise BackendUnavailableError("MMC_PORT_BACKEND=modal requested but no healthy Modal account is available")
            return self.modal
        if override == "ssh":
            if not self.ssh.can_handle(kind):
                raise BackendUnavailableError("MMC_PORT_BACKEND=ssh requested but SSH backend is disabled or has no hosts")
            return self.ssh

        # Light / preflight / checks / slice jobs ALWAYS execute locally (<2s).
        if kind == "light":
            return self.local

        laptop = modal_proxy.is_laptop_host()
        modal_ready = self.modal.can_handle(kind, laptop_host=laptop)
        ssh_ready = self.ssh.can_handle(kind)
        remote_configured = bool(self.modal.pool.profiles) or (self.ssh.enabled and bool(self.ssh.hosts))
        policy = str(self.config.get("routing_policy", "colab_first_then_modal")).strip().lower()
        prefer_local_colab = bool(self.config.get("prefer_local_on_colab", True))

        # Policy `modal_heavy_burst`: send heavy eligible kinds (stock, build) directly to Modal
        # while keeping Colab 100% free and snappy for the 0.11s warm oracle + 1-2s warm native loop.
        if not laptop and policy == "modal_heavy_burst" and modal_ready:
            return self.modal

        # Default `colab_first_then_modal`: fill free Colab slots first, spill heavy work to Modal on contention.
        if not laptop and prefer_local_colab and local_slots_free:
            return self.local

        # On laptop (allow_local_laptop=false by default) or Colab spillover -> Modal first.
        if modal_ready:
            return self.modal
        if ssh_ready:
            return self.ssh

        if self.local.is_allowed_for_heavy(remote_available=remote_configured):
            return self.local

        raise BackendUnavailableError(
            f"laptop heavy compute is disabled (allow_local_laptop=false) and no healthy remote backend is available for {kind}; "
            "configure Modal profiles in ~/.modal.toml or set allow_local_laptop=true in ~/.config/moddedmc/backends.json"
        )

    def has_remote_spillover(self, kind: str) -> bool:
        if self.mode == "local":
            return False
        laptop = modal_proxy.is_laptop_host()
        return kind != "light" and (self.modal.can_handle(kind, laptop_host=laptop) or self.ssh.can_handle(kind))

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
