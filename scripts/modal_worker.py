#!/usr/bin/env python3
"""Modal serverless worker app with persistent repo, Cargo, and stock-assets cache volumes.

Deploy to all configured accounts in one command via:
    python -B scripts/modal_proxy.py deploy-all

Core execution helpers (`execute_remote_job`, `prepare_ephemeral_worktree`, `run_bounded_command`)
are pure Python and importable without `modal` installed so unit tests run in standard CI.
"""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any

# Allow importing sibling scripts both locally and inside the Modal container (/app/scripts).
_THIS_DIR = Path(__file__).resolve().parent
if str(_THIS_DIR) not in sys.path:
    sys.path.insert(0, str(_THIS_DIR))

import port_delta

APP_NAME = "moddedmc-worker"
RUST_TOOLCHAIN_CHANNEL = "1.100.0"
REPO_VOLUME_NAME = "mmc-repo-cache"
CARGO_VOLUME_NAME = "mmc-cargo-cache"
STOCK_VOLUME_NAME = "mmc-stock-assets"

REPO_MOUNT = "/cache/repo"
CARGO_MOUNT = "/cache/cargo"
STOCK_MOUNT = "/cache/stock-assets"

DEFAULT_HARD_TIMEOUT_S = 600
DEFAULT_BUILD_SCALEDOWN_S = 15
DEFAULT_NATIVE_SCALEDOWN_S = 15
DEFAULT_STOCK_SCALEDOWN_S = 15
DEFAULT_BUILD_MAX_CONTAINERS = 1
DEFAULT_NATIVE_MAX_CONTAINERS = 4
DEFAULT_STOCK_MAX_CONTAINERS = 4
# Modal bills max(request, actual) per second; (request, limit) lets jobs burst fast without paying for idle headroom.
BUILD_CPU_SPEC = (2.0, 8.0)       # 2 guaranteed physical cores, bursts to 8 cores (16 vCPUs) during cargo build
BUILD_MEMORY_MIB = (4096, 16384)  # 4 GiB floor, bursts to 16 GiB during mold/lld linking
NATIVE_CPU_SPEC = (2.0, 4.0)      # 2 guaranteed physical cores, bursts to 4 cores (8 vCPUs) for parallel native cohorts
NATIVE_MEMORY_MIB = (4096, 8192)  # 4 GiB floor, bursts to 8 GiB for native server + bot cohort
STOCK_CPU_SPEC = (2.0, 4.0)       # 2 guaranteed physical cores, bursts to 4 cores (8 vCPUs) for Java client + server
STOCK_MEMORY_MIB = (4096, 10240)  # 4 GiB floor, bursts to 10 GiB for Minecraft 26.4.1 client + Xvfb/Pulse
PREBUILT_TARGET_PROFILES = ("pack", "release", "debug")
PREBUILT_MANIFEST_NAME = ".mmc-prebuilt-manifest.json"
PREBUILT_BINARY_NAMES = (
    "pack-dev",
    "moddedmc-bot",
    "moddedmc-harness",
    "pack-dev.exe",
    "moddedmc-bot.exe",
    "moddedmc-harness.exe",
)
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def _git(cwd: Path, *args: str, timeout: float = 180.0) -> subprocess.CompletedProcess[bytes]:
    env = dict(os.environ, LC_ALL="C", LANG="C", GIT_TERMINAL_PROMPT="0")
    return subprocess.run(
        ["git", "--no-optional-locks", *args],
        cwd=str(cwd),
        env=env,
        capture_output=True,
        check=False,
        timeout=timeout,
    )


def ensure_repo_mirror(
    mirror_dir: Path,
    repo_url: str,
    base_commit: str,
    *,
    read_only: bool = False,
    fallback_dir: Path | None = None,
) -> Path:
    """Maintain a persistent bare git mirror on `mmc-repo-cache` and fetch `base_commit` if missing.

    When `read_only=True` (concurrent stock containers), uses the shared mirror with zero writes if
    `base_commit` is already present, and falls back to an isolated ephemeral clone only on a cache miss.
    """
    mirror_dir = Path(mirror_dir)
    bare_dir = mirror_dir / "moddedMC-rust.git"
    if read_only:
        if (bare_dir / "HEAD").is_file():
            check = _git(bare_dir, "cat-file", "-e", f"{base_commit}^{{commit}}", timeout=15.0)
            if check.returncode == 0:
                return bare_dir
        ephemeral = (Path(fallback_dir) if fallback_dir else Path(tempfile.mkdtemp(prefix="mmc-ro-mirror-"))) / "ephemeral.git"
        ephemeral.parent.mkdir(parents=True, exist_ok=True)
        clone_args = ["clone", "--bare"]
        if (bare_dir / "HEAD").is_file():
            clone_args.extend(["--reference-if-able", str(bare_dir)])
        clone_args.extend([repo_url, str(ephemeral)])
        res = _git(ephemeral.parent, *clone_args, timeout=300.0)
        if res.returncode != 0:
            raise RuntimeError(f"ephemeral read-only clone failed: {res.stderr.decode(errors='replace')[:400]}")
        check = _git(ephemeral, "cat-file", "-e", f"{base_commit}^{{commit}}", timeout=15.0)
        if check.returncode != 0:
            _git(ephemeral, "fetch", "--prune", "origin", base_commit, timeout=180.0)
            recheck = _git(ephemeral, "cat-file", "-e", f"{base_commit}^{{commit}}", timeout=15.0)
            if recheck.returncode != 0:
                raise RuntimeError(f"base_commit {base_commit} not found in ephemeral mirror after fetch")
        return ephemeral

    mirror_dir.mkdir(parents=True, exist_ok=True)
    if not (bare_dir / "HEAD").is_file():
        res = _git(mirror_dir, "clone", "--mirror", repo_url, str(bare_dir), timeout=300.0)
        if res.returncode != 0:
            raise RuntimeError(f"git clone --mirror failed: {res.stderr.decode(errors='replace')[:400]}")

    check = _git(bare_dir, "cat-file", "-e", f"{base_commit}^{{commit}}", timeout=15.0)
    if check.returncode != 0:
        fetch = _git(bare_dir, "fetch", "--prune", "origin", base_commit, timeout=180.0)
        if fetch.returncode != 0:
            # Fallback to full fetch if the remote does not allow fetching raw SHAs directly.
            fetch_all = _git(bare_dir, "fetch", "--prune", "origin", timeout=180.0)
            if fetch_all.returncode != 0:
                raise RuntimeError(f"git fetch failed: {fetch_all.stderr.decode(errors='replace')[:400]}")
        recheck = _git(bare_dir, "cat-file", "-e", f"{base_commit}^{{commit}}", timeout=15.0)
        if recheck.returncode != 0:
            raise RuntimeError(f"base_commit {base_commit} not found in mirror after fetch")
    return bare_dir


def prepare_ephemeral_worktree(
    bare_dir: Path,
    work_dir: Path,
    base_commit: str,
    *,
    submodules: dict[str, str] | None = None,
) -> Path:
    """Clone an ephemeral detached worktree at `base_commit` from the local mirror using hardlinks."""
    work_dir = Path(work_dir)
    work_dir.parent.mkdir(parents=True, exist_ok=True)
    # `git clone --shared` avoids modifying bare worktree registries across concurrent containers.
    clone = _git(work_dir.parent, "clone", "--no-checkout", "--shared", str(bare_dir), str(work_dir), timeout=120.0)
    if clone.returncode != 0:
        raise RuntimeError(f"ephemeral clone failed: {clone.stderr.decode(errors='replace')[:400]}")
    checkout = _git(work_dir, "checkout", "--detach", base_commit, timeout=120.0)
    if checkout.returncode != 0:
        raise RuntimeError(f"checkout {base_commit} failed: {checkout.stderr.decode(errors='replace')[:400]}")

    # Initialize submodules cleanly when declared in .gitmodules (e.g., engine/pumpkin).
    if (work_dir / ".gitmodules").is_file():
        init_res = _git(work_dir, "submodule", "update", "--init", "--depth", "1", timeout=240.0)
        if init_res.returncode != 0:
            raise RuntimeError(f"submodule init failed: {init_res.stderr.decode(errors='replace')[:400]}")
        for sub_rel, expected_sha in (submodules or {}).items():
            sub_dir = work_dir / sub_rel
            if (sub_dir / ".git").exists() and re.fullmatch(r"[0-9a-f]{40}", str(expected_sha)):
                cur = _git(sub_dir, "rev-parse", "--verify", "HEAD", timeout=15.0)
                if cur.returncode != 0 or cur.stdout.decode("ascii", errors="ignore").strip() != expected_sha:
                    _git(sub_dir, "fetch", "--depth", "1", "origin", expected_sha, timeout=180.0)
                    co = _git(sub_dir, "checkout", "--detach", expected_sha, timeout=60.0)
                    if co.returncode != 0:
                        raise RuntimeError(f"submodule {sub_rel} checkout {expected_sha} failed")
    return work_dir


# Strict allowlist of portable caller env vars (never forward host PATH, HOME, JAVA_HOME, CARGO_*, or local paths).
_SAFE_FORWARD_ENV_KEYS = frozenset({
    "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUST_LOG", "RUST_BACKTRACE",
    "TERM", "NO_COLOR", "PROPTEST_CASES",
})
_SAFE_FORWARD_ENV_PREFIXES = ("CARGO_PROFILE_", "MMC_PORT_", "MMC_CLIENT_")
_BLOCKED_FORWARD_ENV_KEYS = frozenset({
    "MMC_PORT_QUEUE_DIR", "MMC_PORT_BACKEND", "MMC_PORT_WORKTREE",
    "MMC_STOCK_GRADLE_HOME", "MMC_BACKENDS_CONFIG", "MMC_MODAL_TOML",
    "MMC_MOD_CACHE_DIR", "MMC_CLIENT_GRADLE_HOME",
})


def _is_safe_forward_env(key: str, value: str) -> bool:
    if not key or key in _BLOCKED_FORWARD_ENV_KEYS:
        return False
    upper = key.upper()
    if any(bad in upper for bad in ("TOKEN", "SECRET", "KEY", "PASS", "AUTH", "CREDENTIAL")):
        return False
    # Reject machine-local absolute paths (Windows drive letters or host /content/ /home/ paths).
    if re.match(r"^[A-Za-z]:[\\/]", value) or value.startswith(("/content/", "/Users/", "/home/", "/root/")):
        return False
    if key in _SAFE_FORWARD_ENV_KEYS:
        return True
    return any(key.startswith(prefix) for prefix in _SAFE_FORWARD_ENV_PREFIXES)


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def delta_touches_rust_sources(delta: dict[str, Any] | None) -> bool:
    """Refuse prebuilt reuse unless the producer proves a source-clean v1 delta.

    The actual wire format contains a compressed root diff, untracked rows and
    per-submodule diffs, not a change-path list. Do not guess which nonempty
    patches are harmless. Separately admitted staged cache plan JSON is not a
    source edit; apply_delta validates those paths before this check runs.
    """
    fields = {
        "schema", "base_commit", "input_sig", "diff_sha256", "diff_bytes",
        "diff_gz_b64", "untracked", "staged_plans", "skipped_untracked_count",
        "submodules", "submodule_diffs", "uncompressed_bytes", "wire_bytes",
    }
    if (not isinstance(delta, dict) or set(delta) != fields
            or type(delta["schema"]) is not int or delta["schema"] != 1):
        return True
    if (not isinstance(delta["base_commit"], str)
            or not re.fullmatch(r"[0-9a-f]{40}", delta["base_commit"])
            or not isinstance(delta["input_sig"], str)
            or not re.fullmatch(r"[0-9a-f]{24}", delta["input_sig"])):
        return True
    submodules = delta["submodules"]
    if not isinstance(submodules, dict) or any(
        not isinstance(path, str) or not path or not isinstance(commit, str)
        or not re.fullmatch(r"[0-9a-f]{40}", commit)
        for path, commit in submodules.items()
    ):
        return True
    if (not isinstance(delta["staged_plans"], list)
            or any(type(delta[key]) is not int or delta[key] < 0
                   for key in ("skipped_untracked_count", "uncompressed_bytes", "wire_bytes"))):
        return True
    return (
        type(delta["diff_bytes"]) is not int
        or delta["diff_bytes"] != 0
        or delta["diff_gz_b64"] != ""
        or delta["diff_sha256"] != hashlib.sha256(b"").hexdigest()
        or delta["untracked"] != []
        or delta["submodule_diffs"] != {}
    )


def write_prebuilt_manifest(
    cargo_cache_dir: Path,
    *,
    base_commit: str,
    submodules: dict[str, Any] | None = None,
) -> Path | None:
    """Record verified build identity (base_commit, submodules, binary sha256s) for cached prebuilt binaries."""
    cache_target = Path(cargo_cache_dir) / "target"
    if not cache_target.is_dir() or not base_commit:
        return None
    binaries: dict[str, str] = {}
    for profile in PREBUILT_TARGET_PROFILES:
        src_dir = cache_target / profile
        if not src_dir.is_dir():
            continue
        for name in PREBUILT_BINARY_NAMES:
            src_bin = src_dir / name
            if src_bin.is_file() and not src_bin.is_symlink():
                binaries[f"{profile}/{name}"] = _sha256_file(src_bin)
    if not binaries:
        return None
    manifest_path = cache_target / PREBUILT_MANIFEST_NAME
    payload = {
        "schema_version": 1,
        "base_commit": base_commit,
        "submodules": dict(submodules or {}),
        "binaries": binaries,
    }
    tmp_path = cache_target / f"{PREBUILT_MANIFEST_NAME}.{os.getpid()}.tmp"
    tmp_path.write_text(json.dumps(payload, sort_keys=True), encoding="utf-8")
    os.replace(tmp_path, manifest_path)
    return manifest_path


def stage_prebuilt_binaries(
    cargo_cache_dir: Path,
    ephemeral_target_dir: Path,
    *,
    expected_base_commit: str | None = None,
    expected_submodules: dict[str, Any] | None = None,
    delta_invalidates_rust: bool = False,
) -> list[str]:
    """Symlink (or copy) prebuilt common binaries only when verified against the build identity manifest."""
    staged: list[str] = []
    if delta_invalidates_rust or not expected_base_commit:
        return staged
    cache_target = Path(cargo_cache_dir) / "target"
    manifest_path = cache_target / PREBUILT_MANIFEST_NAME
    if not manifest_path.is_file():
        return staged
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return staged
    if (
        not isinstance(manifest, dict)
        or manifest.get("base_commit") != expected_base_commit
        or (manifest.get("submodules") or {}) != (expected_submodules or {})
        or not isinstance(manifest.get("binaries"), dict)
    ):
        return staged
    for rel_key, expected_sha in manifest["binaries"].items():
        if not isinstance(rel_key, str) or not isinstance(expected_sha, str) or not _SHA256_RE.match(expected_sha):
            continue
        parts = rel_key.split("/")
        if len(parts) != 2 or parts[0] not in PREBUILT_TARGET_PROFILES or parts[1] not in PREBUILT_BINARY_NAMES:
            continue
        profile, name = parts
        src_bin = cache_target / profile / name
        if not src_bin.is_file() or src_bin.is_symlink():
            continue
        try:
            if _sha256_file(src_bin) != expected_sha:
                continue
        except OSError:
            continue
        dst_dir = Path(ephemeral_target_dir) / profile
        dst_dir.mkdir(parents=True, exist_ok=True)
        dst_bin = dst_dir / name
        if dst_bin.exists() or dst_bin.is_symlink():
            continue
        try:
            dst_bin.symlink_to(src_bin)
        except OSError:
            shutil.copy2(src_bin, dst_bin)
        staged.append(rel_key)
    return staged


def build_remote_env(
    base_env: dict[str, str],
    *,
    cargo_cache_dir: Path,
    stock_assets_dir: Path,
    cpus: int = 8,
    ephemeral_target_dir: Path | None = None,
    expected_base_commit: str | None = None,
    expected_submodules: dict[str, Any] | None = None,
    delta_invalidates_rust: bool = False,
) -> dict[str, str]:
    """Configure persistent Cargo target/home, sccache, fast linker, and read-only stock assets."""
    env = dict(os.environ)
    for k, v in base_env.items():
        sv = str(v)
        if _is_safe_forward_env(k, sv):
            env[k] = sv

    cargo_root = Path(cargo_cache_dir)
    target_dir = Path(ephemeral_target_dir) if ephemeral_target_dir is not None else (cargo_root / "target")
    cargo_home = cargo_root / "home"
    sccache_dir = cargo_root / "sccache"
    target_dir.mkdir(parents=True, exist_ok=True)
    if ephemeral_target_dir is None:
        cargo_home.mkdir(parents=True, exist_ok=True)
        sccache_dir.mkdir(parents=True, exist_ok=True)
    else:
        stage_prebuilt_binaries(
            cargo_root, target_dir,
            expected_base_commit=expected_base_commit,
            expected_submodules=expected_submodules,
            delta_invalidates_rust=delta_invalidates_rust,
        )

    env["CARGO_TARGET_DIR"] = str(target_dir)
    if cargo_home.is_dir():
        env["CARGO_HOME"] = str(cargo_home)
    if sccache_dir.is_dir():
        env["SCCACHE_DIR"] = str(sccache_dir)
        if ephemeral_target_dir is not None:
            env.setdefault("SCCACHE_READONLY", "1")
    env["CARGO_BUILD_JOBS"] = str(max(1, cpus))
    env["RAYON_NUM_THREADS"] = str(max(1, cpus))
    if shutil.which("sccache"):
        env["RUSTC_WRAPPER"] = shutil.which("sccache") or "sccache"
    if os.name != "nt":
        for linker in ("mold", "lld"):
            if shutil.which(linker):
                existing = env.get("RUSTFLAGS", "")
                if "-fuse-ld=" not in existing:
                    env["RUSTFLAGS"] = f"{existing} -C link-arg=-fuse-ld={linker}".strip()
                break

    stock_root = Path(stock_assets_dir)
    gradle_home = stock_root / "gradle-home"
    if gradle_home.is_dir():
        env.setdefault("GRADLE_USER_HOME", str(gradle_home))
        env.setdefault("MMC_STOCK_GRADLE_HOME", str(gradle_home))
    return env


def run_bounded_command(
    cmd: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    timeout_s: float = DEFAULT_HARD_TIMEOUT_S,
) -> tuple[int, str, str, bool]:
    """Execute command with a hard wall-clock timeout and full process-group SIGKILL on expiry."""
    proc = subprocess.Popen(
        cmd,
        cwd=str(cwd),
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        encoding="utf-8",
        errors="replace",
        start_new_session=(os.name == "posix"),
    )
    timed_out = False
    try:
        stdout, stderr = proc.communicate(timeout=timeout_s)
        rc = proc.returncode
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            if os.name == "posix":
                os.killpg(proc.pid, signal.SIGKILL)
            else:
                proc.kill()
        except OSError:
            pass
        stdout, stderr = proc.communicate(timeout=10)
        rc = 124
    return rc, stdout or "", stderr or "", timed_out


def execute_remote_job(
    payload: dict[str, Any],
    *,
    repo_mirror_dir: Path | str = REPO_MOUNT,
    cargo_cache_dir: Path | str = CARGO_MOUNT,
    stock_assets_dir: Path | str = STOCK_MOUNT,
    work_root: Path | str | None = None,
    cpus: int = 8,
    read_only_caches: bool = False,
) -> dict[str, Any]:
    """Execute one queued job inside an ephemeral worktree with delta sync and receipt return."""
    t0 = time.monotonic()
    delta = payload["delta"]
    base_commit = delta["base_commit"]
    repo_url = payload.get("repo_url", "https://github.com/devmogged/moddedMC-rust.git")
    cmd = list(payload["cmd"])
    rel_cwd = payload.get("rel_cwd") or "."
    timeout_s = float(payload.get("timeout_s") or DEFAULT_HARD_TIMEOUT_S)

    with tempfile.TemporaryDirectory(prefix="mmc-modal-wt-", dir=work_root) as tmp:
        tmp_path = Path(tmp)
        bare_dir = ensure_repo_mirror(
            Path(repo_mirror_dir), repo_url, base_commit,
            read_only=read_only_caches, fallback_dir=tmp_path / "mirror-fallback",
        )
        wt_dir = prepare_ephemeral_worktree(
            bare_dir, tmp_path / "checkout", base_commit,
            submodules=delta.get("submodules") or {},
        )
        delta_info = port_delta.apply_delta(wt_dir, delta)
        before_snap = port_delta.snapshot_receipt_mtimes(wt_dir)

        exec_cwd = (wt_dir / rel_cwd).resolve()
        if not exec_cwd.is_relative_to(wt_dir.resolve()):
            raise ValueError(f"rel_cwd escapes ephemeral worktree: {rel_cwd}")

        # Resolve python3 token to current interpreter on Windows/Linux unit tests too.
        resolved_cmd = list(cmd)
        if resolved_cmd and resolved_cmd[0] == "python3" and shutil.which("python3") is None:
            resolved_cmd[0] = sys.executable

        rust_dirty = delta_touches_rust_sources(delta)
        submodules = delta.get("submodules") or {}
        env = build_remote_env(
            payload.get("env") or {},
            cargo_cache_dir=Path(cargo_cache_dir),
            stock_assets_dir=Path(stock_assets_dir),
            cpus=cpus,
            ephemeral_target_dir=(tmp_path / "cargo-target") if read_only_caches else None,
            expected_base_commit=base_commit,
            expected_submodules=submodules,
            delta_invalidates_rust=rust_dirty,
        )
        rc, stdout, stderr, timed_out = run_bounded_command(
            resolved_cmd, cwd=exec_cwd, env=env, timeout_s=timeout_s,
        )
        if not read_only_caches:
            manifest_path = Path(cargo_cache_dir) / "target" / PREBUILT_MANIFEST_NAME
            if rc == 0 and not timed_out and not rust_dirty:
                write_prebuilt_manifest(Path(cargo_cache_dir), base_commit=base_commit, submodules=submodules)
            elif rust_dirty and manifest_path.is_file():
                try:
                    manifest_path.unlink()
                except OSError:
                    pass
        receipts, receipts_dropped = port_delta.collect_receipts_with_stats(wt_dir, before_snap)

    elapsed = round(time.monotonic() - t0, 3)
    parsed_json = None
    stripped = stdout.strip()
    if stripped.startswith("{") or stripped.startswith("["):
        try:
            parsed_json = json.loads(stripped)
        except (ValueError, RecursionError):
            parsed_json = None

    return {
        "exit_code": rc,
        "timed_out": timed_out,
        "duration_s": elapsed,
        "delta_applied": delta_info,
        "stdout_tail": stdout[-4000:],
        "stderr_tail": stderr[-4000:],
        "parsed_json": parsed_json,
        "receipts": receipts,
        "receipts_dropped": receipts_dropped,
    }


def bootstrap_stock_volume_local(
    stock_dir: Path | str,
    *,
    archive_path: str | None = None,
    drive_id: str | None = None,
    url: str | None = None,
    expected_sha256: str,
) -> dict[str, Any]:
    """Verify and atomically populate the persistent stock-assets volume using port_stock_inputs."""
    import port_stock_inputs

    sha = expected_sha256.strip().lower()
    if not _SHA256_RE.fullmatch(sha):
        raise ValueError("expected_sha256 must be a 64-char hex SHA-256")
    gradle_home = Path(stock_dir) / "gradle-home"
    gradle_home.mkdir(parents=True, exist_ok=True)
    return port_stock_inputs.auto_recover(
        gradle_home,
        archive_path=archive_path,
        drive_id=drive_id,
        url=url,
        expected_sha256=sha,
    )


# --- Modal serverless app definitions (loaded only when `modal` SDK is available) ---
try:
    import modal  # type: ignore[import-not-found]
except ImportError:  # pragma: no cover - standard CI runs without modal SDK
    modal = None

if modal is not None:
    app = modal.App(APP_NAME)
    repo_volume = modal.Volume.from_name(REPO_VOLUME_NAME, create_if_missing=True)
    cargo_volume = modal.Volume.from_name(CARGO_VOLUME_NAME, create_if_missing=True)
    stock_volume = modal.Volume.from_name(STOCK_VOLUME_NAME, create_if_missing=True)
    repo_volume_ro = repo_volume.read_only() if hasattr(repo_volume, "read_only") else repo_volume
    cargo_volume_ro = cargo_volume.read_only() if hasattr(cargo_volume, "read_only") else cargo_volume
    stock_volume_ro = stock_volume.read_only() if hasattr(stock_volume, "read_only") else stock_volume

    worker_image = (
        modal.Image.debian_slim(python_version="3.12")
        .apt_install(
            "git", "curl", "jq", "unzip", "ca-certificates", "build-essential",
            "pkg-config", "libssl-dev", "clang", "lld", "mold", "sccache",
            "xvfb", "xauth", "openbox",
            "pulseaudio", "pulseaudio-utils", "libgl1", "libx11-6",
        )
        .pip_install("Pillow==13.0.0", "gdown")
        .run_commands(
            f"curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain {RUST_TOOLCHAIN_CHANNEL} "
            "--profile minimal --component clippy,rustfmt",
            "mkdir -p /opt/java25 && "
            "curl -fsSL 'https://api.adoptium.net/v3/binary/latest/25/ga/linux/x64/jdk/hotspot/normal/eclipse' "
            "| tar -xz --strip-components=1 -C /opt/java25 && "
            "ln -sf /opt/java25/bin/java /usr/local/bin/java && "
            "ln -sf /opt/java25/bin/javac /usr/local/bin/javac && java -version",
            "mkdir -p /opt/pwsh && "
            "curl -fsSL https://github.com/PowerShell/PowerShell/releases/download/v7.4.6/"
            "powershell-7.4.6-linux-x64.tar.gz | tar -xz -C /opt/pwsh && "
            "chmod +x /opt/pwsh/pwsh && ln -sf /opt/pwsh/pwsh /usr/local/bin/pwsh",
        )
        .env({"PATH": "/root/.cargo/bin:/opt/java25/bin:/usr/local/bin:/usr/bin:/bin", "JAVA_HOME": "/opt/java25"})
        .add_local_dir(str(_THIS_DIR), "/app/scripts", ignore=["__pycache__", "*.pyc", "test_*.py"])
    )

    @app.function(
        image=worker_image,
        volumes={
            REPO_MOUNT: repo_volume,
            CARGO_MOUNT: cargo_volume,
            STOCK_MOUNT: stock_volume_ro,
        },
        cpu=BUILD_CPU_SPEC,
        memory=BUILD_MEMORY_MIB,
        timeout=DEFAULT_HARD_TIMEOUT_S,
        scaledown_window=DEFAULT_BUILD_SCALEDOWN_S,
        single_use_containers=False,
        max_containers=DEFAULT_BUILD_MAX_CONTAINERS,
    )
    def run_build_or_native(payload: dict[str, Any]) -> dict[str, Any]:
        """Run Rust build (or fallback native) on an elastic 2-8 core container, commit caches, and reuse briefly across bursts."""
        if "/app/scripts" not in sys.path:
            sys.path.insert(0, "/app/scripts")
        repo_volume.reload()
        cargo_volume.reload()
        try:
            return execute_remote_job(
                payload,
                repo_mirror_dir=REPO_MOUNT,
                cargo_cache_dir=CARGO_MOUNT,
                stock_assets_dir=STOCK_MOUNT,
                cpus=int(BUILD_CPU_SPEC[1]),
                read_only_caches=False,
            )
        finally:
            try:
                repo_volume.commit()
            except Exception:
                pass
            try:
                cargo_volume.commit()
            except Exception:
                pass

    @app.function(
        image=worker_image,
        volumes={
            REPO_MOUNT: repo_volume_ro,
            CARGO_MOUNT: cargo_volume_ro,
            STOCK_MOUNT: stock_volume_ro,
        },
        cpu=NATIVE_CPU_SPEC,
        memory=NATIVE_MEMORY_MIB,
        timeout=DEFAULT_HARD_TIMEOUT_S,
        scaledown_window=DEFAULT_NATIVE_SCALEDOWN_S,
        single_use_containers=False,
        max_containers=DEFAULT_NATIVE_MAX_CONTAINERS,
    )
    def run_native_job(payload: dict[str, Any]) -> dict[str, Any]:
        """Run native gameplay cohort in parallel against read-only volumes with short warm burst reuse."""
        if "/app/scripts" not in sys.path:
            sys.path.insert(0, "/app/scripts")
        repo_volume_ro.reload()
        cargo_volume_ro.reload()
        return execute_remote_job(
            payload,
            repo_mirror_dir=REPO_MOUNT,
            cargo_cache_dir=CARGO_MOUNT,
            stock_assets_dir=STOCK_MOUNT,
            cpus=int(NATIVE_CPU_SPEC[1]),
            read_only_caches=True,
        )

    @app.function(
        image=worker_image,
        volumes={
            REPO_MOUNT: repo_volume_ro,
            CARGO_MOUNT: cargo_volume_ro,
            STOCK_MOUNT: stock_volume_ro,
        },
        cpu=STOCK_CPU_SPEC,
        memory=STOCK_MEMORY_MIB,
        timeout=DEFAULT_HARD_TIMEOUT_S,
        scaledown_window=DEFAULT_STOCK_SCALEDOWN_S,
        single_use_containers=False,
        max_containers=DEFAULT_STOCK_MAX_CONTAINERS,
    )
    def run_stock_job(payload: dict[str, Any]) -> dict[str, Any]:
        """Run headless stock-client qualification in parallel against read-only volumes with short warm burst reuse."""
        if "/app/scripts" not in sys.path:
            sys.path.insert(0, "/app/scripts")
        repo_volume_ro.reload()
        cargo_volume_ro.reload()
        return execute_remote_job(
            payload,
            repo_mirror_dir=REPO_MOUNT,
            cargo_cache_dir=CARGO_MOUNT,
            stock_assets_dir=STOCK_MOUNT,
            cpus=int(STOCK_CPU_SPEC[1]),
            read_only_caches=True,
        )

    @app.function(
        image=worker_image,
        volumes={STOCK_MOUNT: stock_volume},
        cpu=2.0,
        memory=4096,
        timeout=DEFAULT_HARD_TIMEOUT_S,
        scaledown_window=2,
        single_use_containers=True,
        max_containers=1,
    )
    def bootstrap_stock_assets(
        expected_sha256: str,
        drive_id: str | None = None,
        url: str | None = None,
    ) -> dict[str, Any]:
        """One-time SHA256-verified bootstrap of mmc-stock-assets volume for an account."""
        if "/app/scripts" not in sys.path:
            sys.path.insert(0, "/app/scripts")
        stock_volume.reload()
        report = bootstrap_stock_volume_local(
            STOCK_MOUNT,
            drive_id=drive_id,
            url=url,
            expected_sha256=expected_sha256,
        )
        stock_volume.commit()
        return report
