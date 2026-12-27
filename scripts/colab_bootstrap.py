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

DEFAULT_GRADLES_SUBPATH = Path("/content/mmc-public-pilot/inputs/stock-gradle-home")
DEFAULT_PILOT_DIR = Path("/content/mmc-public-pilot")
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


def prune_stale_worktrees(
    pilot_dir: Path,
    *,
    min_age_hours: float = 12.0,
    apply: bool = False,
    keep_names: set[str] | None = None,
) -> dict[str, Any]:
    """Identify (and with `apply=True`, safely remove) stale clean `wt-*` worktrees older than `min_age_hours`.

    Never removes dirty worktrees (uncommitted tracked/untracked changes), recent worktrees,
    `wt-queue`, or directories with an active `.git/index.lock`.
    """
    base = Path(pilot_dir).resolve()
    if not base.is_dir():
        return {"pilot_dir": str(base), "scanned": 0, "candidates": [], "removed": [], "skipped_dirty": []}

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
        status = subprocess.run(
            ["git", "--no-optional-locks", "status", "--porcelain"],
            cwd=str(entry), capture_output=True, text=True, timeout=15,
        )
        if status.returncode != 0 or status.stdout.strip():
            skipped_dirty.append(entry.name)
            continue
        candidates.append(entry.name)
        if apply:
            rm = subprocess.run(
                ["git", "worktree", "remove", str(entry)],
                cwd=str(base / "source") if (base / "source" / ".git").exists() else str(entry),
                capture_output=True, text=True, timeout=60,
            )
            if rm.returncode != 0:
                def _onexc(func, path, exc):
                    try:
                        os.chmod(path, 0o700)
                        func(path)
                    except OSError:
                        raise exc
                shutil.rmtree(entry, onexc=_onexc)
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
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gradle-home", type=Path, default=DEFAULT_GRADLES_SUBPATH,
                        help="Private Gradle home for pinned Minecraft 26.4.1 stock assets")
    parser.add_argument("--modal-volume", default=port_stock_inputs.DEFAULT_MODAL_STOCK_VOLUME,
                        help="Private Modal Volume holding verified stock assets (no Google Drive needed)")
    parser.add_argument("--modal-profile", default=None,
                        help="Modal profile name (defaults to first profile in ~/.modal.toml)")
    parser.add_argument("--modal-remote-path", default=port_stock_inputs.DEFAULT_MODAL_STOCK_REMOTE_PATH)
    parser.add_argument("--routing-policy", default="colab_first_then_modal",
                        choices=("colab_first_then_modal", "modal_heavy_burst"))
    parser.add_argument("--skip-stock", action="store_true", help="Only restore Modal config + SDK")
    parser.add_argument("--skip-pip", action="store_true", help="Skip pip check/install of modal SDK")
    parser.add_argument("--prune-worktrees", action="store_true", help="Audit stale clean wt-* worktrees")
    parser.add_argument("--apply-prune", action="store_true", help="Actually remove stale clean wt-* worktrees")
    parser.add_argument("--pilot-dir", type=Path, default=DEFAULT_PILOT_DIR)
    parser.add_argument("--min-age-hours", type=float, default=12.0)
    args = parser.parse_args(argv)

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
