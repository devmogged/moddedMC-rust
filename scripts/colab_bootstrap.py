#!/usr/bin/env python3
"""Zero-touch Colab VM bootstrap and disk hygiene without Google Drive OAuth prompts.

Restores ~/.modal.toml (0600) from Colab Secrets (`MODAL_TOML` or `MODAL_TOML_B64`) or env,
writes ~/.config/moddedmc/backends.json (0600), ensures the `modal` SDK is installed, recovers
all pinned stock assets straight from a private Modal Volume (`mmc-stock-assets`) in seconds,
and optionally prunes stale clean `wt-*` worktrees so Colab disk stays healthy.
"""

from __future__ import annotations

import argparse
import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import tomllib
from typing import Any

_THIS_DIR = Path(__file__).resolve().parent
if str(_THIS_DIR) not in sys.path:
    sys.path.insert(0, str(_THIS_DIR))

import port_stock_inputs
from port_jar import safe_path

DEFAULT_PILOT_DIR = Path("/content/mmc-public-pilot")
DEFAULT_GRADLES_SUBPATH = DEFAULT_PILOT_DIR / "cache" / "stock-gradle-home"
_PROFILE_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")


def normalize_modal_toml(raw_text: str) -> str:
    """Normalize multi-line or Colab single-line-pasted Modal TOML into valid multi-line TOML."""
    text = (raw_text or "").strip()
    if not text:
        raise ValueError("empty modal.toml content")
    try:
        tomllib.loads(text)
        return text + "\n"
    except ValueError:
        pass
    rebuilt = re.sub(r"\s+(\[[A-Za-z0-9._-]+\])\s*", r"\n\n\1\n", text)
    rebuilt = re.sub(r"\s+([A-Za-z0-9_.-]+\s*=)", r"\n\1", rebuilt)
    rebuilt = re.sub(r"(\[[A-Za-z0-9._-]+\])\s+", r"\1\n", rebuilt).strip() + "\n"
    tomllib.loads(rebuilt)
    return rebuilt


def _read_colab_secret(name: str) -> str | None:
    try:
        from google.colab import userdata  # type: ignore[import-not-found]
        val = userdata.get(name)
        return val.strip() if isinstance(val, str) and val.strip() else None
    except Exception:
        return None


def _extract_profile_names(toml_text: str) -> list[str]:
    data = tomllib.loads(toml_text)
    profiles = [
        k for k, v in data.items()
        if isinstance(v, dict) and _PROFILE_RE.fullmatch(k) and ("token_id" in v or "token_secret" in v)
    ]
    # Keep active profile first if marked.
    profiles.sort(key=lambda p: (0 if data[p].get("active") else 1, p))
    return profiles


def restore_modal_config(
    *,
    home_dir: Path | None = None,
    routing_policy: str = "colab_first_then_modal",
    soft_spend_cap_usd: float = 28.0,
    overwrite_backends: bool = False,
    raw_modal_toml: str | None = None,
    raw_modal_toml_b64: str | None = None,
) -> dict[str, Any]:
    """Idempotently restore ~/.modal.toml (0600) and ~/.config/moddedmc/backends.json (0600)."""
    home = Path(home_dir).resolve() if home_dir is not None else Path.home()
    toml_dst = home / ".modal.toml"
    toml_source = "existing"

    if not toml_dst.is_file() or toml_dst.stat().st_size == 0:
        b64_val = (
            raw_modal_toml_b64
            or os.environ.get("MMC_MODAL_TOML_B64", "").strip()
            or _read_colab_secret("MODAL_TOML_B64")
        )
        raw_val = (
            raw_modal_toml
            or os.environ.get("MMC_MODAL_TOML_CONTENT", "").strip()
            or _read_colab_secret("MODAL_TOML")
        )
        if b64_val:
            decoded = base64.b64decode(b64_val).decode("utf-8")
            normalized = normalize_modal_toml(decoded)
            toml_source = "secret_b64"
        elif raw_val:
            normalized = normalize_modal_toml(raw_val)
            toml_source = "secret_toml"
        else:
            return {"ok": False, "reason": "no ~/.modal.toml and no MODAL_TOML / MODAL_TOML_B64 secret found"}

        toml_dst.write_text(normalized, encoding="utf-8")
        if os.name != "nt":
            os.chmod(toml_dst, 0o600)
    else:
        normalized = normalize_modal_toml(toml_dst.read_text(encoding="utf-8-sig"))
        if os.name != "nt":
            os.chmod(toml_dst, 0o600)

    profiles = _extract_profile_names(normalized)
    if not profiles:
        return {"ok": False, "reason": "no Modal profiles found in ~/.modal.toml"}

    cfg_dir = home / ".config" / "moddedmc"
    cfg_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
    backends_dst = cfg_dir / "backends.json"
    backends_written = False
    if overwrite_backends or not backends_dst.is_file():
        cfg = {
            "allow_local_laptop": False,
            "prefer_local_on_colab": True,
            "routing_policy": routing_policy,
            "modal": {
                "enabled": True,
                "app_name": "moddedmc-worker",
                "profiles": profiles,
                "eligible_kinds": ["stock", "build"],
                "max_concurrency_per_account": 4,
                "max_build_concurrency_per_account": 1,
                "soft_spend_cap_usd_per_account": float(soft_spend_cap_usd),
                "job_timeout_s": 600,
            },
        }
        backends_dst.write_text(json.dumps(cfg, indent=2) + "\n", encoding="utf-8")
        if os.name != "nt":
            os.chmod(backends_dst, 0o600)
        backends_written = True

    return {
        "ok": True,
        "modal_toml_source": toml_source,
        "profiles": profiles,
        "backends_written": backends_written,
        "routing_policy": routing_policy,
    }


def ensure_modal_sdk() -> dict[str, Any]:
    """Ensure the `modal` Python package is importable without printing secrets."""
    check = subprocess.run(
        [sys.executable, "-B", "-c", "import modal; print(modal.__version__)"],
        capture_output=True, text=True,
    )
    if check.returncode == 0:
        return {"installed": True, "already_present": True, "version": check.stdout.strip()}
    inst = subprocess.run(
        [sys.executable, "-m", "pip", "install", "-q", "modal"],
        capture_output=True, text=True, timeout=300,
    )
    if inst.returncode != 0:
        return {"installed": False, "error": (inst.stderr or inst.stdout)[:300]}
    recheck = subprocess.run(
        [sys.executable, "-B", "-c", "import modal; print(modal.__version__)"],
        capture_output=True, text=True,
    )
    return {
        "installed": recheck.returncode == 0,
        "already_present": False,
        "version": recheck.stdout.strip(),
    }


def _prune_git_env() -> dict[str, str]:
    # The working directory is not a repository boundary when Git inherits
    # another checkout, index or configuration from its caller.
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
               GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0",
               GIT_NO_LAZY_FETCH="1", GIT_NO_REPLACE_OBJECTS="1")
    return env


def _prune_git(directory: Path, env: dict[str, str], *args: str, timeout: int = 15):
    return subprocess.run(
        ["git", "--no-optional-locks", "-c", "core.fsmonitor=false",
         "-c", f"core.excludesFile={os.devnull}", *args],
        cwd=str(directory), env=env, capture_output=True, text=True, timeout=timeout,
    )


def _prune_absent(path: Path) -> bool:
    try:
        path.lstat()
    except FileNotFoundError:
        return True
    return False


def _prune_index_ready(entry: Path, env: dict[str, str], *, standalone: bool) -> bool:
    # Even a clean porcelain result can hide assume-unchanged, skip-worktree
    # or unmerged entries. Git's -v lowers the usual tag for assumed entries;
    # --stage gives the exact mode and stage, and -z keeps paths unquoted.
    index = _prune_git(entry, env, "ls-files", "-v", "--stage", "-z")
    if (index.returncode or len(index.stdout) > 8 << 20
            or (index.stdout and not index.stdout.endswith("\0"))):
        return False
    for record in index.stdout.split("\0")[:-1]:
        metadata, sep, name = record.partition("\t")
        fields = metadata.split(" ")
        if (not sep or not name or len(fields) != 4 or fields[0] != "H" or fields[3] != "0"
                or fields[1] not in ("100644", "100755", "120000", "160000")):
            return False
        if fields[1] == "160000":
            # A raw local deletion cannot protect submodule-owned state. For
            # linked checkouts, only an absent or empty plain directory proves
            # the submodule is uninitialized; never inspect its local config.
            relative = Path(name)
            if (standalone or relative.is_absolute() or "\\" in name
                    or any(part in ("", ".", "..") for part in name.split("/"))):
                return False
            target = safe_path(entry / relative, directory=True)
            if not _prune_absent(target) and (not target.is_dir() or any(target.iterdir())):
                return False
    return True


def _prune_checkout(entry: Path, base: Path, env: dict[str, str]) -> tuple[Path, Path, bool] | None:
    """Return the actual clean, unlocked, pilot-owned checkout context."""
    try:
        safe_path(entry, directory=True)
        marker = entry / ".git"
        standalone = marker.is_dir()
        safe_path(marker, directory=standalone)
        if not (standalone or marker.is_file()):
            return None
        identity = _prune_git(entry, env, "rev-parse", "--show-toplevel", "--absolute-git-dir",
                              "--path-format=absolute", "--git-common-dir")
        paths = [Path(line) for line in identity.stdout.splitlines()]
        if identity.returncode or len(paths) != 3 or not all(
                path.is_absolute() and safe_path(path, directory=True).is_dir() for path in paths):
            return None
        top, gitdir, common = (path.resolve(strict=True) for path in paths)
        if top != entry or not gitdir.is_relative_to(base) or not common.is_relative_to(base):
            return None
        if standalone:
            # A directory named wt-* is not enough to authorize local removal.
            if gitdir != marker or common != marker:
                return None
            registrations = marker / "worktrees"
            # The local .git directory can still be the common store of a
            # different linked checkout. Never delete that shared owner.
            if not _prune_absent(registrations):
                safe_path(registrations, directory=True)
                if not registrations.is_dir() or any(registrations.iterdir()):
                    return None
        else:
            if (common.name != ".git" or gitdir.parent != common / "worktrees"
                    or gitdir.is_relative_to(entry) or common.is_relative_to(entry)):
                return None
            # A linked worktree must belong to this pilot and this exact entry.
            # Read only its own bounded registration backlink, not other worktrees.
            backlink = safe_path(gitdir / "gitdir")
            if not backlink.is_file() or backlink.stat().st_size > 65536:
                return None
            registered = Path(backlink.read_text(encoding="utf-8").rstrip("\r\n"))
            if not registered.is_absolute():
                registered = gitdir / registered
            if registered.resolve(strict=True) != marker:
                return None
        lock = gitdir / "index.lock"
        if not _prune_absent(lock):
            return None
        # A clean/process filter may run a repository-configured command during
        # status's index refresh. Read the effective config first, including
        # worktree config and includes; only a clean no-match is admissible.
        filters = _prune_git(entry, env, "config", "--includes", "--get-regexp",
                             r"^filter\..*\.(clean|process)$")
        if filters.returncode != 1 or filters.stdout or filters.stderr:
            return None
        if not _prune_index_ready(entry, env, standalone=standalone):
            return None
        status = _prune_git(entry, env, "status", "--porcelain=v1", "--untracked-files=all",
                            "--ignore-submodules=none")
        if status.returncode or status.stdout.strip() or not _prune_absent(lock):
            return None
        return gitdir, common, standalone
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
        return None


def prune_stale_worktrees(
    pilot_dir: Path,
    *,
    min_age_hours: float = 12.0,
    apply: bool = False,
    keep_names: set[str] | None = None,
) -> dict[str, Any]:
    """Identify (and with `apply=True`, safely remove) stale clean `wt-*` worktrees older than `min_age_hours`.

    Skip recent/kept, dirty, locked or unverified checkouts. The existing
    skipped_dirty field includes failed verification/removal. Recheck clean
    checkout identity before removal; a failed linked Git removal never falls
    back to deleting its directory. This is for disposable pilot checkouts:
    Git-ignored build artifacts are intentionally treated as disposable, not
    protected user data. Refuse directory cleanup with registered worktrees,
    executable clean/process filters, unsafe index flags or initialized or
    unverified submodules; standalone repositories with any gitlinks are skipped.
    """
    base = Path(pilot_dir).resolve()
    if not base.is_dir():
        return {"pilot_dir": str(base), "scanned": 0, "candidates": [], "removed": [], "skipped_dirty": []}

    git_env = _prune_git_env()
    keep = {"wt-queue"} | set(keep_names or ())
    cutoff = time.time() - max(0.0, min_age_hours) * 3600.0
    scanned = 0
    candidates: list[str] = []
    removed: list[str] = []
    skipped_dirty: list[str] = []
    skipped_recent: list[str] = []

    for entry in sorted(base.iterdir()):
        if not entry.is_dir() or entry.is_symlink() or not entry.name.startswith("wt-"):
            continue
        if entry.name in keep:
            continue
        scanned += 1
        st = entry.stat()
        if st.st_mtime > cutoff:
            skipped_recent.append(entry.name)
            continue
        if not (entry / ".git").exists():
            continue
        context = _prune_checkout(entry, base, git_env)
        if context is None:
            skipped_dirty.append(entry.name)
            continue
        candidates.append(entry.name)
        if apply:
            # This is a fresh clean-state/identity observation, not an atomic
            # filesystem lock spanning the subsequent removal.
            if _prune_checkout(entry, base, git_env) != context:
                skipped_dirty.append(entry.name)
                continue
            _, common, standalone = context
            try:
                if standalone:
                    # Preserve the existing local-repository cleanup, only
                    # after proving its own .git directory and clean status.
                    shutil.rmtree(entry)
                else:
                    rm = _prune_git(common.parent, git_env, f"--git-dir={common}", "worktree",
                                    "remove", "--", str(entry), timeout=60)
                    if rm.returncode:
                        skipped_dirty.append(entry.name)
                        continue
                if not _prune_absent(entry):
                    skipped_dirty.append(entry.name)
                    continue
            except (OSError, ValueError, RuntimeError, subprocess.SubprocessError):
                skipped_dirty.append(entry.name)
                continue
            removed.append(entry.name)

    return {
        "pilot_dir": str(base),
        "apply": apply,
        "min_age_hours": min_age_hours,
        "scanned": scanned,
        "candidates": candidates,
        "removed": removed,
        "skipped_dirty": skipped_dirty,
        "skipped_recent": skipped_recent,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--gradle-home", type=Path, default=DEFAULT_GRADLES_SUBPATH,
                        help="Private Gradle home for pinned Minecraft 26.4.1 stock assets")
    parser.add_argument("--modal-volume", default=port_stock_inputs.DEFAULT_MODAL_STOCK_VOLUME,
                        help="Private Modal Volume holding verified stock assets (no Google Drive needed)")
    parser.add_argument("--modal-profile", default=None,
                        help="Modal profile name (defaults to first profile in ~/.modal.toml)")
    parser.add_argument("--modal-remote-path", default=port_stock_inputs.DEFAULT_MODAL_STOCK_REMOTE_PATH)
    parser.add_argument("--routing-policy", default="colab_first_then_modal",
                        choices=("colab_first_then_modal", "modal_heavy_burst"))
    runtime = parser.add_mutually_exclusive_group()
    runtime.add_argument("--runtime-archive", type=Path, help="separate reviewed private runtime-code tar")
    runtime.add_argument("--runtime-remote-path", help="separate runtime-code tar in the explicit private Modal volume")
    parser.add_argument("--runtime-archive-sha256", help="required separate SHA-256 pin of the runtime-code tar")
    parser.add_argument("--runtime-manifest-sha256", help="required independent SHA-256 pin of its reviewed manifest")
    parser.add_argument("--runtime-archive-bytes", type=int, help="required exact byte count for remote runtime-code tar")
    parser.add_argument("--runtime-modal-workspace", help="explicit expected hydrated workspace for remote runtime recovery")
    parser.add_argument("--runtime-ready-receipt-sha256", help="exact SHA-256 pin of the canonical remote runtime READY receipt")
    parser.add_argument("--runtime-ready-receipt-bytes", type=int, help="exact byte count of the canonical remote runtime READY receipt")
    parser.add_argument("--stock-code-inputs", nargs="+", choices=tuple(port_stock_inputs.STOCK_CODE_INPUTS),
                        help="Restore separately pinned original code-input archives, not a runtime cache")
    parser.add_argument("--stock-code-input-dir", type=Path,
                        help="Explicit private directory for selected Stock code-input archives")
    parser.add_argument("--stock-code-modal-workspace",
                        help="Explicit expected hydrated Modal workspace for selected code inputs")
    parser.add_argument("--backup-stock-code-inputs", action="store_true",
                        help="Nonoverwriting backup of selected verified local code inputs")
    parser.add_argument("--skip-stock", action="store_true", help="Skip game asset recovery")
    parser.add_argument("--skip-pip", action="store_true", help="Skip pip check/install of modal SDK")
    parser.add_argument("--prune-worktrees", action="store_true", help="Audit stale clean wt-* worktrees")
    parser.add_argument("--apply-prune", action="store_true", help="Actually remove stale clean wt-* worktrees")
    parser.add_argument("--pilot-dir", type=Path, default=DEFAULT_PILOT_DIR)
    parser.add_argument("--min-age-hours", type=float, default=12.0)
    args = parser.parse_args(argv)
    runtime_requested = any(value is not None for value in (
        args.runtime_archive, args.runtime_remote_path, args.runtime_archive_sha256,
        args.runtime_manifest_sha256, args.runtime_archive_bytes, args.runtime_modal_workspace,
        args.runtime_ready_receipt_sha256, args.runtime_ready_receipt_bytes))
    if runtime_requested:
        if (not args.skip_stock or not args.skip_pip or args.prune_worktrees or args.apply_prune
                or args.stock_code_inputs or args.stock_code_input_dir or args.stock_code_modal_workspace
                or args.backup_stock_code_inputs):
            parser.error("runtime-code recovery is separate; use --skip-stock --skip-pip without code-input transfer or pruning")
        if args.runtime_archive is None and args.runtime_remote_path is None:
            parser.error("runtime-code recovery requires an explicit archive source")
        try:
            port_stock_inputs._runtime_pin(args.runtime_archive_sha256)
            port_stock_inputs._runtime_manifest_pin(args.runtime_manifest_sha256)
            asset_sha = os.environ.get("MMC_STOCK_ASSETS_SHA256", "").strip()
            if not port_stock_inputs._SHA256_RE.fullmatch(asset_sha):
                raise ValueError("runtime recovery requires the separate explicit game asset archive SHA-256")
            if args.runtime_archive_bytes is not None:
                port_stock_inputs._runtime_archive_size(args.runtime_archive_bytes)
            if args.runtime_remote_path is not None:
                if args.runtime_manifest_sha256 != port_stock_inputs._RUNTIME_PROOF_MANIFEST_SHA:
                    raise ValueError("remote runtime recovery requires the independently verified original manifest")
                port_stock_inputs._runtime_modal_request(
                    args.modal_volume, args.modal_profile, args.runtime_remote_path, args.runtime_modal_workspace)
                port_stock_inputs._runtime_archive_size(args.runtime_archive_bytes)
                port_stock_inputs._runtime_ready_pin(args.runtime_ready_receipt_bytes, args.runtime_ready_receipt_sha256)
                if args.runtime_remote_path == args.modal_remote_path:
                    raise ValueError("runtime and game asset archives must be separate")
            elif any(value is not None for value in (args.runtime_modal_workspace, args.runtime_ready_receipt_sha256,
                                                       args.runtime_ready_receipt_bytes)):
                raise ValueError("runtime Modal workspace and READY receipt require a separate remote runtime archive")
        except ValueError as exc:
            parser.error(str(exc))
        # Existing asset recovery is a separate explicit operation. Verify
        # the actual pinned client, index and objects before installing any
        # runtime metadata. Never restore general credentials, write a
        # routing policy, install packages, or overwrite a game asset here.
        report: dict[str, Any] = {}
        try:
            home = port_stock_inputs._runtime_private_home(args.gradle_home)
            report["asset_verification"] = port_stock_inputs.verify(home)
            game = report["asset_verification"]
            if (not game["client_verified"] or not game["index_verified"] or game["objects_expected"] != 5404
                    or game["objects_verified"] != 5404 or game["missing"] or game["changed"]):
                raise ValueError("runtime recovery requires the original complete 5,404 asset objects")
            if args.runtime_remote_path is not None:
                report["runtime_recovery"] = port_stock_inputs.restore_runtime_archive(
                    home, expected_sha256=args.runtime_archive_sha256,
                    expected_manifest_sha256=args.runtime_manifest_sha256,
                    expected_bytes=args.runtime_archive_bytes, modal_volume=args.modal_volume,
                    modal_profile=args.modal_profile, modal_remote_path=args.runtime_remote_path,
                    modal_workspace=args.runtime_modal_workspace,
                    expected_ready_bytes=args.runtime_ready_receipt_bytes,
                    expected_ready_sha256=args.runtime_ready_receipt_sha256)
            else:
                kwargs = {"expected_bytes": args.runtime_archive_bytes} if args.runtime_archive_bytes is not None else {}
                report["runtime_recovery"] = port_stock_inputs.restore_runtime_archive(
                    home, expected_sha256=args.runtime_archive_sha256,
                    expected_manifest_sha256=args.runtime_manifest_sha256,
                    archive_path=args.runtime_archive, **kwargs)
        except (ValueError, RuntimeError) as exc:
            report["runtime_recovery"] = {"error": str(exc), "offline_verified": False}
        except OSError:
            report["runtime_recovery"] = {"error": "runtime-code archive IO failed", "offline_verified": False}
        report["ok"] = (report["runtime_recovery"].get("status") == "restored" and
                        report["runtime_recovery"].get("manifest_sha256") == args.runtime_manifest_sha256 and
                        (args.runtime_remote_path is None or
                         (report["runtime_recovery"].get("remote_identity_verified") is True and
                          report["runtime_recovery"].get("remote_named_pair_readback_verified") is True and
                          report["runtime_recovery"].get("remote_ready_receipt_verified") is True and
                          report["runtime_recovery"].get("remote_ready_receipt_sha256") == args.runtime_ready_receipt_sha256)) and
                        report["runtime_recovery"].get("offline_verified") is False)
        report["runtime_ready"] = False
        print(json.dumps(report, indent=2))
        return 0 if report["ok"] else 1
    if args.stock_code_inputs:
        if not (args.stock_code_input_dir and args.modal_profile and args.stock_code_modal_workspace):
            parser.error("Stock code inputs require explicit --stock-code-input-dir, --modal-profile and --stock-code-modal-workspace")
        if len(set(args.stock_code_inputs)) != len(args.stock_code_inputs):
            parser.error("select each Stock code input once")
        if not args.skip_stock or not args.skip_pip or args.prune_worktrees or args.apply_prune:
            parser.error("Stock code input transfer is separate; use --skip-stock --skip-pip without pruning")
        # The code-only operation uses the already authorized explicit profile.
        # Do not restore a general credential file, write a routing policy,
        # change the game asset cache, or prune worktrees as a side effect.
        code_report: dict[str, Any] = {}
        try:
            code_report["stock_code_inputs"] = port_stock_inputs.stock_code_inputs(
                args.stock_code_input_dir, args.stock_code_inputs, volume=args.modal_volume,
                profile=args.modal_profile, workspace=args.stock_code_modal_workspace,
                backup=args.backup_stock_code_inputs,
            )
        except (ValueError, RuntimeError) as exc:
            code_report["stock_code_inputs"] = {"error": str(exc), "runtime_ready": False}
        except OSError:
            code_report["stock_code_inputs"] = {"error": "Stock code input IO failed", "runtime_ready": False}
        code = code_report["stock_code_inputs"]
        rows = code.get("inputs", [])
        ok = (code.get("identity_verified") is True and len(rows) == len(args.stock_code_inputs)
              and all(row["status"] in ("verified_local", "restored", "backed_up") for row in rows))
        code_report["ok"] = ok
        print(json.dumps(code_report, indent=2))
        return 0 if ok else 1
    elif args.stock_code_input_dir or args.stock_code_modal_workspace or args.backup_stock_code_inputs:
        parser.error("select --stock-code-inputs explicitly")

    report: dict[str, Any] = {}
    modal_cfg = restore_modal_config(routing_policy=args.routing_policy)
    report["modal_config"] = modal_cfg

    if not args.skip_pip:
        report["modal_sdk"] = ensure_modal_sdk()

    if not args.skip_stock:
        profile = args.modal_profile or (modal_cfg.get("profiles") or [None])[0]
        report["stock_recovery"] = port_stock_inputs.auto_recover(
            args.gradle_home,
            modal_volume=args.modal_volume if modal_cfg.get("ok") else None,
            modal_profile=profile,
            modal_remote_path=args.modal_remote_path,
            expected_sha256=os.environ.get("MMC_STOCK_ASSETS_SHA256", "").strip() or None,
        )

    if args.prune_worktrees or args.apply_prune:
        report["worktree_prune"] = prune_stale_worktrees(
            args.pilot_dir, min_age_hours=args.min_age_hours, apply=args.apply_prune,
        )

    ok = bool(modal_cfg.get("ok")) and (
        args.skip_stock or report.get("stock_recovery", {}).get("status") == "ready"
    )
    report["ok"] = ok
    print(json.dumps(report, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
