"""Machine-wide hardware-aware async job queue, parallel worker pool, and subscriber result queue."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import tempfile
import threading
import time
import uuid

try:
    import fcntl
except ImportError:
    import msvcrt
    fcntl = None

import port_audit
import port_capacity as capacity
import port_context as context
from port_jar import safe_path

KIND_PRIORITY = {"light": 10, "native": 20, "build": 30, "stock": 40}
TERMINAL_STATES = ("passed", "failed", "blocked", "superseded", "cancelled")
REPORTABLE_STATES = (*TERMINAL_STATES, "unconfirmed")
RECOVERY_GUIDANCE = ("Prior command may have launched; no result is proven. Queue dispatch is fenced. "
                     "Independently establish that the command and its descendants have stopped, then use "
                     "queue reconcile --exec-id ID --attempt N --confirm-stopped --evidence NOTE to abandon the ticket. "
                     "Use updated queue workers only; older worktrees do not honor this recovery fence.")
ENV_ALLOW_PREFIXES = ("CARGO_", "RUST", "MMC_", "PUMPKIN_", "MODDEDMC_", "JAVA_", "JDK_")
ENV_ALLOW_EXACT = {"PATH", "HOME", "TMPDIR", "TEMP", "TMP", "CC", "CXX", "LD", "PYTHONPATH", "GRADLE_USER_HOME", "VIRTUAL_ENV", "LANG", "LC_ALL", "SYSTEMROOT", "COMSPEC", "PATHEXT", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "WINDIR", "SYSTEMDRIVE"}
ENV_DENY_SUBSTR = ("TOKEN", "SECRET", "KEY", "PASS", "AUTH", "CREDENTIAL", "COOKIE")
LOW_DISK_MIB = 4096
TIGHT_DISK_MIB = 8192
HEARTBEAT_INTERVAL_S = 5.0
HOL_RESERVE_AGE_S = 90.0
_WAL_INIT_LOCK = "wal-init.lock"
_WAL_INIT_TIMEOUT_S = 30.0

SCHEMA = """
CREATE TABLE IF NOT EXISTS worker_version (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
    pid INTEGER NOT NULL,
    source TEXT NOT NULL,
    digest TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS executions (
    exec_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    priority INTEGER NOT NULL,
    status TEXT NOT NULL,
    cmd_json TEXT NOT NULL,
    checkout_root TEXT NOT NULL,
    cwd TEXT NOT NULL,
    git_head TEXT NOT NULL,
    input_sig TEXT NOT NULL,
    env_json TEXT NOT NULL,
    crates_json TEXT NOT NULL,
    plan_path TEXT,
    plan_sha256 TEXT,
    dep_exec_ids_json TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    slot_id INTEGER,
    worker_pid INTEGER,
    attempt INTEGER NOT NULL DEFAULT 0,
    max_attempts INTEGER NOT NULL DEFAULT 2,
    created_at REAL NOT NULL,
    started_at REAL,
    heartbeat_at REAL,
    finished_at REAL,
    exit_code INTEGER,
    result_json TEXT
);
CREATE TABLE IF NOT EXISTS submissions (
    sub_id TEXT PRIMARY KEY,
    exec_id TEXT NOT NULL,
    lane TEXT NOT NULL,
    checkout_root TEXT NOT NULL,
    supersede_key TEXT,
    after_sub_ids_json TEXT NOT NULL,
    sub_status TEXT,
    created_at REAL NOT NULL,
    acked INTEGER NOT NULL DEFAULT 0,
    acked_at REAL,
    FOREIGN KEY(exec_id) REFERENCES executions(exec_id)
);
CREATE TABLE IF NOT EXISTS cohort_resources (
    exec_id TEXT PRIMARY KEY REFERENCES executions(exec_id) ON DELETE CASCADE,
    ports TEXT NOT NULL,
    native_jobs INTEGER NOT NULL,
    stock_tasks INTEGER NOT NULL,
    build INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS execution_launches (
    exec_id TEXT NOT NULL REFERENCES executions(exec_id) ON DELETE CASCADE,
    attempt INTEGER NOT NULL,
    phase TEXT NOT NULL,
    PRIMARY KEY (exec_id, attempt)
);
CREATE INDEX IF NOT EXISTS idx_exec_dispatch ON executions(status, priority, created_at);
CREATE INDEX IF NOT EXISTS idx_exec_fp ON executions(fingerprint, status);
CREATE INDEX IF NOT EXISTS idx_sub_lane ON submissions(lane, acked, created_at);
CREATE INDEX IF NOT EXISTS idx_sub_exec ON submissions(exec_id);
CREATE INDEX IF NOT EXISTS idx_sub_supersede ON submissions(checkout_root, lane, supersede_key);
"""


def queue_dir(qdir=None):
    """Resolve the machine-wide per-UID shared queue directory (never per-worktree by default)."""
    if qdir is not None:
        path = Path(qdir).resolve()
    elif env_dir := os.environ.get("MMC_PORT_QUEUE_DIR", "").strip():
        path = Path(env_dir).resolve()
    else:
        uid = os.getuid() if hasattr(os, "getuid") else "user"
        path = Path(tempfile.gettempdir()) / f"moddedmc-port-queue-{uid}"
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    if path.is_symlink():
        raise OSError(f"unsafe symlink queue directory: {path}")
    if hasattr(os, "getuid") and path.stat().st_uid != os.getuid():
        raise OSError(f"queue directory not owned by current user: {path}")
    return path


def _journal_mode(conn, *, enable_wal=False):
    statement = "PRAGMA journal_mode=WAL" if enable_wal else "PRAGMA journal_mode"
    cursor = conn.execute(statement)
    try:
        return cursor.fetchone()[0].lower()
    finally:
        cursor.close()


def _ensure_wal(conn, qdir):
    # Changing journal mode needs an exclusive SQLite lock. Simultaneous
    # fresh producers must not all try that transition, even with busy_timeout.
    fd = os.open(qdir / _WAL_INIT_LOCK, os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0), 0o600)
    try:
        deadline = time.monotonic() + _WAL_INIT_TIMEOUT_S
        while True:
            try:
                _try_lock(fd)
                break
            except BlockingIOError as exc:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError("queue WAL initialization lock did not become available") from exc
                time.sleep(min(0.025, remaining))
        # Recheck after acquiring the cross-process lock. All other producers
        # may already have observed the old mode before the first promotion.
        if _journal_mode(conn) != "wal" and _journal_mode(conn, enable_wal=True) != "wal":
            raise RuntimeError("queue database did not enter WAL mode")
    finally:
        os.close(fd)


def connect(qdir=None):
    qd = queue_dir(qdir)
    conn = sqlite3.connect(str(qd / "queue.db"), timeout=30.0, isolation_level=None)
    try:
        conn.row_factory = sqlite3.Row
        try:
            mode = _journal_mode(conn)
        except sqlite3.OperationalError as exc:
            # A mode read can itself collide with the initial exclusive
            # promotion. Synchronize that exceptional path; propagate other
            # failures instead of silently operating in another journal mode.
            if (getattr(exc, "sqlite_errorcode", 0) & 0xff) not in (sqlite3.SQLITE_BUSY, sqlite3.SQLITE_LOCKED):
                raise
            mode = None
        # WAL is persistent. Established queues do not acquire the init lock
        # for normal submissions, status, or worker activity.
        if mode != "wal":
            _ensure_wal(conn, qd)
        conn.execute("PRAGMA synchronous=NORMAL")
        conn.execute("PRAGMA busy_timeout=15000")
        conn.execute("PRAGMA foreign_keys=ON")
        conn.executescript(SCHEMA)
        return conn
    except BaseException:
        conn.close()
        raise


def _capture_env(base_env=None):
    src = os.environ if base_env is None else base_env
    out = {}
    for k, v in src.items():
        ku = k.upper()
        if any(bad in ku for bad in ENV_DENY_SUBSTR):
            continue
        if ku in ENV_ALLOW_EXACT or ku.startswith(ENV_ALLOW_PREFIXES):
            out[k] = v
    return out


class GitIdentityError(ValueError):
    """A real checkout cannot be fingerprinted reliably."""


def _identity_git(root, *args):
    try:
        return subprocess.run(
            ["git", "--no-optional-locks", *args], cwd=str(root),
            env=dict(os.environ, LC_ALL="C", LANG="C"),
            capture_output=True, check=False, timeout=10,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        raise GitIdentityError(f"git {args[0]} could not inspect the checkout") from exc


def _checked_git(root, *args):
    result = _identity_git(root, *args)
    if result.returncode != 0:
        raise GitIdentityError(f"git {args[0]} failed for the checkout (exit {result.returncode})")
    return result.stdout


def _has_git_marker(root):
    # Respect the explicit discovery ceiling for genuine non-repository jobs.
    ceilings = {Path(value).resolve() for value in
                os.environ.get("GIT_CEILING_DIRECTORIES", "").split(os.pathsep) if value}
    for folder in (root, *root.parents):
        if folder != root and folder in ceilings:
            break
        try:
            (folder / ".git").lstat()
        except FileNotFoundError:
            continue
        return True
    return any(os.environ.get(name) for name in ("GIT_DIR", "GIT_WORK_TREE"))


def _git_worktree(root):
    try:
        result = _identity_git(root, "rev-parse", "--show-toplevel")
    except GitIdentityError as exc:
        # A plain, existing directory can host generic jobs even on a
        # machine without Git. Never use that fallback for a real checkout.
        if (isinstance(exc.__cause__, FileNotFoundError) and shutil.which("git") is None
                and stat.S_ISDIR(root.stat().st_mode) and not _has_git_marker(root)):
            return None
        raise
    if result.returncode == 0 and result.stdout.rstrip(b"\r\n"):
        return Path(os.fsdecode(result.stdout.rstrip(b"\r\n"))).resolve()
    if (result.returncode == 128 and b"not a git repository" in result.stderr.lower()
            and not _has_git_marker(root)):
        return None
    raise GitIdentityError("git rev-parse could not identify the checkout")


def _git_head(root):
    result = _identity_git(root, "rev-parse", "--verify", "HEAD")
    if result.returncode == 0:
        head = result.stdout.strip()
        if len(head) in (40, 64) and all(b in b"0123456789abcdef" for b in head):
            return head.decode("ascii")
        raise GitIdentityError("invalid Git HEAD")
    # A freshly initialized repository has an unborn branch, not a failed
    # identity. Confirm its symbolic ref is actually absent.
    ref = _checked_git(root, "symbolic-ref", "--quiet", "HEAD").strip()
    if not ref.startswith(b"refs/") or _identity_git(
            root, "show-ref", "--verify", "--quiet", os.fsdecode(ref)).returncode != 1:
        raise GitIdentityError("git rev-parse could not resolve HEAD")
    return "unborn:" + os.fsdecode(ref)


def _dirty_inputs(root, status, digest, *, exact):
    entries = iter(status.split(b"\0"))
    records = []
    for entry in entries:
        if not entry:
            continue
        if len(entry) < 4 or entry[2:3] != b" ":
            raise GitIdentityError("invalid Git status record")
        if b"R" in entry[:2] or b"C" in entry[:2]:
            original = next(entries, b"")
            if not original:
                raise GitIdentityError("incomplete Git rename or copy record")
            records.append((original, b""))
        target = root / os.fsdecode(entry[3:])
        payload = b""
        if target.is_symlink():
            payload = os.fsencode(os.readlink(target))
        elif target.is_file():
            target = safe_path(target)
            file_stat = target.stat()
            if exact or file_stat.st_size <= 2 * 1024 * 1024:
                content = hashlib.sha256()
                with target.open("rb") as source:
                    for chunk in iter(lambda: source.read(1 << 20), b""):
                        content.update(chunk)
                payload = content.digest()
            else:
                # Preserve the existing ordinary large-dirty-file policy.
                payload = f"{file_stat.st_size}:{file_stat.st_mtime_ns}".encode("ascii")
        records.append((entry, payload))
    digest.update(f"status_count:{len(records)}\n".encode("utf-8"))
    for record, payload in sorted(records):
        digest.update(record + b"\n" + payload)

def _gitlink_inputs(root, digest):
    index = _checked_git(root, "ls-files", "--stage", "-z")
    gitlinks = {}
    for record in index.split(b"\0"):
        if not record:
            continue
        metadata, name = record.split(b"\t", 1)
        mode, oid, stage = metadata.split()
        if mode != b"160000":
            continue
        if stage != b"0" or name in gitlinks:
            raise GitIdentityError("unmerged Git submodule identity")
        gitlinks[name] = oid
    for name, oid in sorted(gitlinks.items()):
        relative = Path(os.fsdecode(name))
        if relative.is_absolute() or ".." in relative.parts:
            raise GitIdentityError("invalid Git submodule path")
        child = safe_path(root / relative, directory=True)
        digest.update(b"gitlink:" + name + b"\0" + oid + b"\0")
        try:
            mode = child.lstat().st_mode
        except FileNotFoundError:
            digest.update(b"uninitialized\0")
            continue
        if not stat.S_ISDIR(mode):
            raise GitIdentityError("Git submodule is not a directory")
        if not any(child.iterdir()):
            digest.update(b"uninitialized\0")
            continue
        if not os.path.lexists(child / ".git") or _git_worktree(child) != child:
            raise GitIdentityError("Git submodule has no accessible checkout")
        # Porcelain v1 collapses all modified submodules to M. Bind the
        # checked-out child HEAD, its own dirty bytes and nested gitlinks.
        _hash_git_worktree(child, digest, exact=True)


def _hash_git_worktree(root, digest, *, plan_sha256=None, exact=False):
    head = _git_head(root)
    digest.update(f"head:{head}\n".encode("utf-8"))
    if plan_sha256:
        digest.update(f"plan:{plan_sha256}\n".encode("utf-8"))
    status = _checked_git(root, "status", "--porcelain=v1", "-z",
                          "--untracked-files=all", "--ignore-submodules=none")
    _dirty_inputs(root, status, digest, exact=exact)
    _gitlink_inputs(root, digest)
    return head


def _worktree_identity(checkout_root, plan_sha256=None):
    """Capture a fixed Git input signature; fail closed on incomplete real Git reads."""
    root = Path(checkout_root).resolve()
    digest = hashlib.sha256()
    try:
        worktree = _git_worktree(root)
        if worktree is None:
            head = "no-git"
            digest.update(b"head:no-git\n")
            if plan_sha256:
                digest.update(f"plan:{plan_sha256}\n".encode("utf-8"))
        else:
            if not root.is_relative_to(worktree):
                raise GitIdentityError("Git worktree does not contain the requested checkout")
            head = _hash_git_worktree(worktree, digest, plan_sha256=plan_sha256)
    except GitIdentityError:
        raise
    except (OSError, ValueError) as exc:
        raise GitIdentityError("could not fingerprint the checkout or a Git submodule") from exc
    return head, digest.hexdigest()[:24]

def _detect_fast_linker():
    if os.name == "nt":
        return None
    for tool in ("mold", "lld"):
        if shutil.which(tool):
            return tool
    return None


def _read_load1():
    try:
        return float(Path("/proc/loadavg").read_text(encoding="ascii").split()[0])
    except (OSError, ValueError, IndexError):
        return 0.0


def _machine_snapshot(qdir=None):
    qd = queue_dir(qdir)
    cap = capacity.snapshot(qd)
    cap["load1"] = round(_read_load1(), 2)
    cap["low_disk"] = cap["disk_mib"] < LOW_DISK_MIB
    cap["tight_disk"] = cap["disk_mib"] < TIGHT_DISK_MIB
    return cap


def _build_slot_cap(cap):
    if cap.get("tight_disk"):
        return 1
    cpus = max(1, cap["cpus"])
    ram = cap.get("ram_mib")
    by_cpu = max(1, cpus // 2)
    by_ram = max(1, ram // 2560) if ram is not None else 4
    env_cap = os.environ.get("MMC_PORT_BUILD_SLOTS", "").strip()
    hard_cap = min(8, int(env_cap)) if env_cap.isdigit() and int(env_cap) >= 1 else 4
    return max(1, min(hard_cap, by_cpu, by_ram))


def _stock_slot_cap(cap):
    if not sys.platform.startswith("linux"):
        return 1
    env_slots = os.environ.get("MMC_CLIENT_SLOTS", "").strip()
    requested = int(env_slots) if env_slots.isdigit() and int(env_slots) >= 1 else capacity.width("client", cap)
    ram = cap.get("ram_mib")
    by_ram = max(1, ram // 4096) if ram is not None else requested
    return max(1, min(16, requested, by_ram))


def _configured_build_cpu_cap(backend_mode):
    """Read the explicit single-writer local worker cap once at startup."""
    if backend_mode != "local" or os.environ.get("MMC_PORT_BUILD_SLOTS", "").strip() != "1":
        return None
    raw = os.environ.get("MMC_PORT_BUILD_CPU_CAP", "").strip()
    if not raw.isascii() or not raw.isdecimal() or len(raw) > 9:
        return None
    value = int(raw)
    return value if value >= 2 else None


def job_demand(kind, cap, build_slots):
    cpus = max(1, cap["cpus"])
    if kind == "light":
        return dict(cpu=1, ram_mib=256, build_slot=0, stock_slot=0)
    if kind == "native":
        return dict(cpu=min(2, cpus), ram_mib=1024, build_slot=0, stock_slot=0)
    if kind == "stock":
        return dict(cpu=min(3, cpus), ram_mib=4096, build_slot=0, stock_slot=1)
    return dict(cpu=max(1, min(cpus, max(2, cpus // max(1, build_slots)))),
                ram_mib=2048, build_slot=1, stock_slot=0)


def build_slot_env(qdir, slot_id, build_slots, cpus, demand_cpu, linker=None, captured_env=None):
    """Consistent per-slot CARGO_TARGET_DIR, bounded nested parallelism, and cache-safe linker."""
    env = dict(os.environ if captured_env is None else captured_env)
    nested = str(max(1, demand_cpu))
    env["CARGO_BUILD_JOBS"] = nested
    env["RAYON_NUM_THREADS"] = nested
    env["MMC_PORT_JOBS"] = nested
    qd = queue_dir(qdir)
    if build_slots > 1 and slot_id is not None:
        base_target = Path(env.get("CARGO_TARGET_DIR") or (qd / "cargo-slots"))
        env["CARGO_TARGET_DIR"] = str(base_target / f"pq-slot-{slot_id}")
    # The packer currently disables prebuild .mmc reuse; do not opt jobs into it.
    env.setdefault("MMC_WARM_POOL_DIR", str(qd / "warm-pool"))
    if linker and os.name != "nt":
        existing = env.get("RUSTFLAGS", "")
        if "-fuse-ld=" not in existing:
            env["RUSTFLAGS"] = f"{existing} -C link-arg=-fuse-ld={linker}".strip()
        env["MMC_PORT_FAST_LINKER"] = "0"
    return env


def _is_checks_command(cmd):
    # Direct script or Python invocation, never infer a gate from arbitrary shell text.
    i = 0
    executable = Path(cmd[0]).stem.lower() if cmd else ""
    if executable == "py" or executable.startswith(("python", "pypy")):
        i = 1
        while i < len(cmd) and cmd[i] in ("-B", "-u", "-I", "-O", "-s", "-E"):
            i += 1
    return len(cmd) > i + 1 and Path(cmd[i]).name == "mmc_port.py" and cmd[i + 1] == "checks"


def classify_command(cmd):
    if _is_checks_command(cmd):
        return "light"
    joined = " ".join(cmd)
    if "--prepare-stock" in cmd or "verify-client" in joined:
        return "stock"
    names = {Path(token).name for token in cmd}
    if "verify" in cmd and "--native" in cmd and "--crates" in cmd:
        return "build"
    if "--run-cohort" in cmd or "--native" in cmd:
        return "native"
    if names & {"verify", "pack_mod.py", "cargo", "cargo.exe"}:
        if "fmt" in cmd and not ({"check", "clippy", "test"} & set(cmd)):
            return "light"
        return "build"
    return "light"


def _try_lock(fd):
    if fcntl is not None:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    else:
        # Keep the PID readable outside the mandatory byte-range lock.
        os.lseek(fd, 64, os.SEEK_SET)
        try:
            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        except PermissionError as exc:
            raise BlockingIOError from exc


def _tool_version(root):
    digest = hashlib.sha256()
    for script in ("port_queue.py", "port_audit.py", "mmc_port.py", "importer_cohort.py",
                   "port_failure.py", "native_batch.py", "port_clients.py", "port_stock_inputs.py"):
        try:
            with safe_path(Path(root) / "scripts" / script).open("rb") as stream:
                data = stream.read((2 << 20) + 1)
            if len(data) > 2 << 20:
                return None
        except (OSError, ValueError, RuntimeError):
            return None
        digest.update(hashlib.sha256(data.replace(b"\r\n", b"\n")).digest())
    return digest.hexdigest()[:16]


def _worker_version(conn, pid):
    if not pid:
        return {"status": "stopped"}
    record = conn.execute("SELECT source, digest FROM worker_version WHERE pid=?", (pid,)).fetchone()
    if not record:
        return {"status": "unknown", "action": "Check the worker revision at the next idle checkpoint."}
    return dict(status="current" if record["digest"] == _tool_version(context.ROOT) else "different",
                source=record["source"], digest=record["digest"])


def _worker_alive(qdir=None):
    lock_path = queue_dir(qdir) / "worker.lock"
    if not lock_path.exists():
        return None
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0), 0o600)
    try:
        _try_lock(fd)
    except BlockingIOError:
        try:
            text = lock_path.read_text(encoding="ascii").strip()
            return int(text) if text.isdigit() else -1
        except OSError:
            return -1
    else:
        return None
    finally:
        os.close(fd)


def ensure_worker(qdir=None, idle_exit=600):
    alive = _worker_alive(qdir)
    if alive and alive > 0:
        return alive
    qd = queue_dir(qdir)
    cmd = [sys.executable, "-B", str(Path(__file__).resolve()), "worker",
           "--queue-dir", str(qd), "--idle-exit", str(idle_exit)]
    proc = subprocess.Popen(
        cmd, cwd=str(context.ROOT), stdin=subprocess.DEVNULL,
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True,
    )
    threading.Thread(target=proc.wait, daemon=True).start()
    deadline = time.monotonic() + 5.0
    while time.monotonic() < deadline:
        alive = _worker_alive(qd)
        if alive and alive > 0:
            return alive
        if proc.poll() not in (None, 0):
            break
        time.sleep(0.025)
    raise RuntimeError("Worker did not start. Check queue status before resubmitting.")


def _effective_status(row):
    return row["sub_status"] or row["exec_status"]


def _format_submission(row):
    status = _effective_status(row)
    item = dict(
        job_id=row["sub_id"], exec_id=row["exec_id"], lane=row["lane"],
        checkout_root=row["checkout_root"], cwd=row["cwd"], git_head=row["git_head"],
        kind=row["kind"], priority=row["priority"], status=status,
        crates=json.loads(row["crates_json"]), slot_id=row["slot_id"],
        acked=bool(row["acked"]), created_at=round(row["sub_created_at"], 3),
    )
    if row["started_at"] is not None:
        item["queue_wait_s"] = round(max(0.0, row["started_at"] - row["exec_created_at"]), 3)
    if row["finished_at"] is not None and row["started_at"] is not None:
        item["elapsed_s"] = round(max(0.0, row["finished_at"] - row["started_at"]), 3)
    if row["exit_code"] is not None:
        item["exit_code"] = row["exit_code"]
    if row["result_json"]:
        try:
            item["result"] = json.loads(row["result_json"])
        except ValueError:
            item["result_raw"] = row["result_json"][:1024]
    return item


def _review_kit(kit, pins, stage):
    """Allow different fixture extras but never two builds of the same input."""
    import native_batch as nb

    packages = kit["packages"]
    if not isinstance(packages, dict) or not packages:
        raise ValueError("qualification requires a nonempty package set")
    if not all(nb.MOD.fullmatch(name) for name in packages):
        raise ValueError("invalid qualification package name")
    for name, digest in [("server", kit["server"]["sha256"]), ("bot", kit["bot"]["sha256"]), *packages.items()]:
        if not nb.STAMP.fullmatch(digest) or pins.setdefault(name, digest) != digest:
            raise ValueError(f"invalid or conflicting qualification pin for {name}")
    pins[stage].update(packages)


def _record_telemetry(qdir, event, **fields):
    """Append lightweight JSONL queue telemetry without altering SQLite schema."""
    try:
        path = queue_dir(qdir) / "telemetry.jsonl"
        row = json.dumps(dict(at=round(time.time(), 3), event=event, **fields), separators=(",", ":")) + "\n"
        with path.open("a", encoding="utf-8") as stream:
            stream.write(row)
    except OSError:
        pass


def _read_telemetry(qdir, since):
    path = queue_dir(qdir) / "telemetry.jsonl"
    if not path.is_file():
        return []
    rows = []
    try:
        for raw in path.read_text(encoding="utf-8", errors="replace").splitlines():
            if not raw.strip():
                continue
            try:
                item = json.loads(raw)
                if item.get("at", 0) >= since:
                    rows.append(item)
            except ValueError:
                continue
    except OSError:
        return []
    return rows


def cohort_submission(root, path, expected=None, *, stage=None, revision=None, pins=None, preflight=True, qdir=None):
    """Pin the reviewed bytes before enqueue, including fast <2s preflight and resource accounting."""
    import importer_cohort as cohort
    import port_preflight

    path = safe_path(Path(root) / path)
    plan, digest = cohort.read_pinned_json(path, expected)
    tasks, ports = cohort.precheck(plan, "auto")
    if preflight:
        pf = port_preflight.preflight_cohort(Path(root), plan, require_files=False)
        if not pf["ok"]:
            first = pf["issues"][0]
            if qdir is not None:
                _record_telemetry(
                    qdir, "preflight_rejected", plan=str(path), elapsed_s=pf["elapsed_s"],
                    issues=len(pf["issues"]), first_error=str(first.get("error", ""))[:200],
                )
            raise ValueError(
                f"fast preflight rejected cohort ({len(pf['issues'])} issue(s) in {pf['elapsed_s']}s): "
                f"{first.get('case', first.get('task', 'cohort'))}: {first.get('error')}"
            )
    if stage:
        if plan["revision"] != revision:
            raise ValueError("both reviewed plans must match the same checkout revision")
        if any(row["kind"] != stage for row in tasks.values()):
            raise ValueError(f"expected only {stage} tasks in the reviewed {stage} plan")
        claim = Path(root) / "run/importer-cohorts" / cohort.digest_obj(plan)
        if claim.exists():
            raise ValueError(f"{stage} plan already claimed. Inspect {claim} before submitting more work.")
    native_jobs = stock_tasks = 0
    build = False
    for row in tasks.values():
        if row["kind"] == "native":
            manifest = row["manifest"]
            data = cohort.read_json(safe_path(Path(manifest["path"])), manifest["sha256"])
            if stage:
                import native_batch
                native_batch.validate(data)
                if data["revision"] != plan["revision"] or row["jobs"] > len(data["cases"]):
                    raise ValueError("Native manifest revision or job count mismatch")
                if (data["version"] == 3) != ("python" in row):
                    raise ValueError("Native interpreter mismatch")
                if (Path(root) / "run/native-batches" / cohort.digest_obj(data)).exists():
                    raise ValueError("Native batch already claimed. Inspect existing results before submitting.")
                _review_kit(data, pins, stage)
            for case in data["cases"]:
                cohort.reserve(ports, case["port"])
            native_jobs += row["jobs"]
        elif row["kind"] == "stock":
            if stage:
                _review_kit(row["kit"], pins, stage)
                pins["homes"].add(Path(row["rig"]["gradle_home"]))
            stock_tasks += 1
        else:
            build = True
    kind = "stock" if stock_tasks else "native" if native_jobs else "build"
    cmd = [sys.executable, "-B", str(Path(root) / "scripts/port_batch.py"),
           "--run-cohort", str(path), "--sha256", digest]
    return dict(cmd=cmd, kind=kind, plan_path=str(path), plan_sha256=digest,
                resources=(json.dumps(sorted(ports)), native_jobs, stock_tasks, int(build)))


def _is_verify_command(cmd):
    return len(cmd) > 3 and Path(cmd[2]).name == "mmc_port.py" and cmd[3] == "verify"


def submit_job(
    cmd, *, root=None, cwd=None, qdir=None, lane="default", kind=None, priority=None, crates=None,
    plan_path=None, plan_sha256=None, after=None, supersede_key=None, resources=None,
    deduplicate=True, autostart=True, idle_exit=600, input_sig=None, env=None, max_attempts=2,
    _transaction=None, _identity=None,
):
    """Non-blocking enqueue into the machine-wide queue with per-subscriber delivery & input-aware dedup."""
    checkout = Path(root).resolve() if root is not None else context.ROOT.resolve()
    workdir = Path(cwd).resolve() if cwd is not None else checkout
    job_kind = kind or classify_command(cmd)
    if job_kind not in KIND_PRIORITY:
        raise ValueError(f"unsupported job kind: {job_kind}")
    prio = KIND_PRIORITY[job_kind] if priority is None else int(priority)
    crate_list = list(dict.fromkeys(crates or []))
    after_subs = list(dict.fromkeys(after or []))
    git_head, sig = _identity or _worktree_identity(checkout, plan_sha256=plan_sha256)
    if (_is_verify_command(cmd) or _is_checks_command(cmd)) and git_head == "no-git":
        raise GitIdentityError("fixed-checkout verification requires a Git worktree")
    captured_env = _capture_env(env)
    env_json = json.dumps(captured_env, sort_keys=True)
    now = time.time()

    conn = _transaction or connect(qdir)
    try:
        if _transaction is None:
            conn.execute("BEGIN IMMEDIATE")
        dep_exec_ids = []
        if after_subs:
            rows = conn.execute(
                f"SELECT sub_id, exec_id FROM submissions WHERE sub_id IN ({','.join('?' for _ in after_subs)})",
                tuple(after_subs),
            ).fetchall()
            sub_to_exec = {r["sub_id"]: r["exec_id"] for r in rows}
            missing = [s for s in after_subs if s not in sub_to_exec]
            if missing:
                raise ValueError(f"unknown prerequisite job_id(s): {', '.join(missing)}")
            dep_exec_ids = sorted(set(sub_to_exec.values()))

        fp_payload = json.dumps(dict(
            kind=job_kind, cmd=cmd, checkout_root=str(checkout), cwd=str(workdir),
            git_head=git_head, input_sig=sig, extra_inputs=input_sig, env_json=env_json,
            crates=crate_list, plan_sha256=plan_sha256, after=sorted(after_subs),
        ), sort_keys=True)
        fp = hashlib.sha256(fp_payload.encode("utf-8")).hexdigest()[:24]

        superseded_ids = []
        if supersede_key:
            stale_subs = conn.execute(
                "SELECT s.sub_id, s.exec_id FROM submissions s "
                "JOIN executions e ON s.exec_id = e.exec_id "
                "WHERE s.checkout_root = ? AND s.lane = ? AND s.supersede_key = ? "
                "AND s.sub_status IS NULL AND e.status = 'queued'",
                (str(checkout), lane, supersede_key),
            ).fetchall()
            for r in stale_subs:
                superseded_ids.append(r["sub_id"])
                conn.execute("UPDATE submissions SET sub_status = 'superseded' WHERE sub_id = ?", (r["sub_id"],))
                other_active = conn.execute(
                    "SELECT COUNT(*) FROM submissions WHERE exec_id = ? AND sub_status IS NULL", (r["exec_id"],),
                ).fetchone()[0]
                if other_active == 0:
                    conn.execute(
                        "UPDATE executions SET status = 'superseded', finished_at = ?, result_json = ? "
                        "WHERE exec_id = ? AND status = 'queued'",
                        (now, json.dumps({"reason": "superseded by newer submission in same lane"}), r["exec_id"]),
                    )

        deduplicated = False
        exec_id = None
        exec_status = "queued"
        # Joining a matching unconfirmed ticket never schedules a duplicate,
        # even if ordinary queued/running deduplication was opted out.
        existing = conn.execute(
            "SELECT exec_id, status FROM executions WHERE fingerprint = ? AND status = 'unconfirmed' "
            "ORDER BY created_at DESC LIMIT 1", (fp,),
        ).fetchone()
        if existing is None and deduplicate:
            existing = conn.execute(
                "SELECT exec_id, status FROM executions "
                "WHERE fingerprint = ? AND status IN ('queued', 'running') ORDER BY created_at DESC LIMIT 1",
                (fp,),
            ).fetchone()
        if existing is not None:
            exec_id = existing["exec_id"]
            exec_status = existing["status"]
            deduplicated = True

        if exec_id is None:
            exec_id = uuid.uuid4().hex[:12]
            conn.execute(
                "INSERT INTO executions (exec_id, kind, priority, status, cmd_json, checkout_root, cwd, "
                "git_head, input_sig, env_json, crates_json, plan_path, plan_sha256, dep_exec_ids_json, "
                "fingerprint, max_attempts, created_at) VALUES (?, ?, ?, 'queued', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (exec_id, job_kind, prio, json.dumps(cmd), str(checkout), str(workdir),
                 git_head, sig, env_json, json.dumps(crate_list),
                 str(plan_path) if plan_path else None, plan_sha256, json.dumps(dep_exec_ids), fp, int(max_attempts), now),
            )

            if resources is not None:
                conn.execute("INSERT INTO cohort_resources VALUES (?, ?, ?, ?, ?)", (exec_id, *resources))

        sub_id = uuid.uuid4().hex[:12]
        conn.execute(
            "INSERT INTO submissions (sub_id, exec_id, lane, checkout_root, supersede_key, after_sub_ids_json, created_at) "
            "VALUES (?, ?, ?, ?, ?, ?, ?)",
            (sub_id, exec_id, lane, str(checkout), supersede_key, json.dumps(after_subs), now),
        )
        fences = _recovery_fences(conn)
        if _transaction is None:
            conn.commit()
    finally:
        if _transaction is None:
            conn.close()  # Also rolls back an incomplete submission.

    pid = ensure_worker(qdir, idle_exit=idle_exit) if autostart else _worker_alive(qdir)
    return dict(
        job_id=sub_id, exec_id=exec_id, status=exec_status, lane=lane,
        checkout_root=str(checkout), kind=job_kind, priority=prio,
        input_sig=sig, deduplicated=deduplicated, superseded_ids=superseded_ids, daemon_pid=pid,
        recovery_required=fences, recovery_guidance=RECOVERY_GUIDANCE if fences else None,
    )


def qualify(args):
    """Publish the entire reviewed chain in one transaction, never a partial launch."""
    import importer_cohort as cohort
    import port_stock_inputs

    root = Path(args.root or os.getcwd()).resolve()
    version = _tool_version(root)
    if not version or version != _tool_version(context.ROOT):
        raise ValueError("checkout importer differs from submitter. Use matching scripts at a clean checkpoint.")
    stages = []
    if args.crates is not None:
        from mmc_port import _parse_crates
        crates = _parse_crates([args.crates])
        if not crates:
            raise ValueError("supply crate names for strict verification")
        stages.append(("strict", dict(crates=crates, kind="build", cmd=[
            sys.executable, "-B", str(root / "scripts/mmc_port.py"), "verify",
            "--crates", ",".join(crates), "--strict"])))
    revision = _git_head(root)
    pins = dict(native=set(), stock=set(), homes=set())
    for stage, (path, pin) in (("native", args.native), ("stock", args.stock)):
        stages.append((stage, cohort_submission(root, path, pin, stage=stage, revision=revision, pins=pins, qdir=args.queue_dir)))
    if not pins["native"].intersection(pins["stock"]):
        raise ValueError("Native and stock must exercise a common package. Submit independent plans separately.")

    cohort.privacy_gate()
    for home in pins["homes"]:
        if port_stock_inputs.has_auto_recovery_config():
            port_stock_inputs.auto_recover_from_env(home)
        port_stock_inputs.verify_worker(home)
    cohort.clean(root, revision)
    # Hash Git inputs before taking the write lock. Each runner independently
    # validates its pinned inputs on launch.
    for _, job in stages:
        job["_identity"] = _worktree_identity(root, job.get("plan_sha256"))
        if job["_identity"][0] != revision:
            raise ValueError("checkout changed during qualification submission")
    conn = connect(args.queue_dir)
    tickets = {}
    try:
        conn.execute("BEGIN IMMEDIATE")
        after = args.after
        for stage, job in stages:
            if job.get("plan_sha256") and conn.execute(
                "SELECT 1 FROM executions WHERE checkout_root=? AND plan_sha256=? "
                "AND status IN ('queued','running','unconfirmed')", (str(root), job["plan_sha256"])
            ).fetchone():
                raise ValueError(f"{stage} already submitted. Inspect queue results for the original ticket.")
            ticket = submit_job(**job, root=root, qdir=args.queue_dir, lane=args.lane, after=after,
                                autostart=False, _transaction=conn)
            tickets[stage] = ticket["job_id"]
            after = [ticket["job_id"]]
        conn.commit()
    finally:
        conn.close()
    result = dict(lane=args.lane, tickets=tickets, job_id=tickets["stock"])
    if not args.no_start:
        try:
            result["daemon_pid"] = ensure_worker(args.queue_dir)
        except (OSError, RuntimeError) as exc:
            result["worker_error"] = f"Tickets committed. Check queue status before retrying. {exc}"
        if result.get("daemon_pid"):
            try:
                with closing(connect(args.queue_dir)) as conn:
                    result["worker_version"] = _worker_version(conn, result["daemon_pid"])
            except (OSError, sqlite3.Error):
                result["worker_version"] = {"status": "unknown"}
    return result


def _recovery_fences(conn):
    return [dict(row) for row in conn.execute(
        "SELECT exec_id, attempt, kind, checkout_root, slot_id, worker_pid, heartbeat_at "
        "FROM executions WHERE status = 'unconfirmed' ORDER BY created_at"
    )]


def poll_results(*, qdir=None, lane=None, job_ids=None, unacked=False, ack=False, limit=25):
    conn = connect(qdir)
    try:
        if ack:
            conn.execute("BEGIN IMMEDIATE")
        clauses, params = [], []
        if lane:
            clauses.append("s.lane = ?")
            params.append(lane)
        if job_ids:
            clauses.append(f"s.sub_id IN ({','.join('?' for _ in job_ids)})")
            params.extend(job_ids)
        if unacked:
            clauses.append("s.acked = 0 AND COALESCE(s.sub_status, e.status) IN ('passed','failed','blocked','superseded','cancelled','unconfirmed')")
        where = f"WHERE {' AND '.join(clauses)}" if clauses else ""
        rows = conn.execute(
            "SELECT s.sub_id, s.exec_id, s.lane, s.checkout_root, s.sub_status, s.acked, "
            "s.created_at AS sub_created_at, e.cwd, e.git_head, e.kind, e.priority, "
            "e.status AS exec_status, e.crates_json, e.slot_id, e.created_at AS exec_created_at, "
            "e.started_at, e.finished_at, e.exit_code, e.result_json "
            f"FROM submissions s JOIN executions e ON s.exec_id = e.exec_id {where} "
            "ORDER BY COALESCE(e.finished_at, s.created_at) DESC LIMIT ?",
            (*params, limit),
        ).fetchall()
        items = [_format_submission(r) for r in rows]
        if ack and rows:
            ack_ids = [r["sub_id"] for r in rows if _effective_status(r) in TERMINAL_STATES]
            if ack_ids:
                now = time.time()
                conn.execute(
                    f"UPDATE submissions SET acked = 1, acked_at = ? WHERE sub_id IN ({','.join('?' for _ in ack_ids)})",
                    (now, *ack_ids),
                )
        counts = dict(conn.execute("SELECT status, COUNT(*) FROM executions GROUP BY status").fetchall())
        if ack:
            conn.commit()
        fences = _recovery_fences(conn)
        return dict(counts=counts, daemon_pid=_worker_alive(qdir), jobs=items,
                    recovery_required=fences, recovery_guidance=RECOVERY_GUIDANCE if fences else None)
    finally:
        conn.close()


def wait_for_jobs(*, qdir=None, job_ids=None, lane=None, any_done=False, timeout=600, poll_interval=0.2):
    deadline = time.monotonic() + timeout
    while True:
        res = poll_results(qdir=qdir, lane=lane, job_ids=job_ids, unacked=any_done, limit=max(100, len(job_ids or [])))
        jobs = res["jobs"]
        if any_done:
            done = [j for j in jobs if j["status"] in TERMINAL_STATES and not j["acked"]]
            if done:
                return dict(ok=True, completed=done, counts=res["counts"])
        elif job_ids:
            by_id = {j["job_id"]: j for j in jobs}
            if all(jid in by_id and by_id[jid]["status"] in REPORTABLE_STATES for jid in job_ids):
                ordered = [by_id[jid] for jid in job_ids]
                return dict(ok=all(j["status"] == "passed" for j in ordered), jobs=ordered, counts=res["counts"])
        if res["recovery_required"]:
            return dict(ok=False, recovery_required=res["recovery_required"],
                        recovery_guidance=res["recovery_guidance"], jobs=jobs, counts=res["counts"])
        if time.monotonic() >= deadline:
            return dict(ok=False, timed_out=True, jobs=jobs, counts=res["counts"])
        time.sleep(poll_interval)


def cancel_jobs(*, qdir=None, job_ids=None, lane=None):
    conn = connect(qdir)
    now = time.time()
    try:
        conn.execute("BEGIN IMMEDIATE")
        clauses, params = ["s.sub_status IS NULL", "e.status = 'queued'"], []
        if job_ids:
            clauses.append(f"s.sub_id IN ({','.join('?' for _ in job_ids)})")
            params.extend(job_ids)
        if lane:
            clauses.append("s.lane = ?")
            params.append(lane)
        if len(clauses) == 2:
            raise ValueError("pass --job-id or --lane to cancel")
        rows = conn.execute(
            "SELECT s.sub_id, s.exec_id FROM submissions s JOIN executions e ON s.exec_id = e.exec_id "
            f"WHERE {' AND '.join(clauses)}", params,
        ).fetchall()
        cancelled = []
        for r in rows:
            cancelled.append(r["sub_id"])
            conn.execute("UPDATE submissions SET sub_status = 'cancelled' WHERE sub_id = ?", (r["sub_id"],))
            other = conn.execute(
                "SELECT COUNT(*) FROM submissions WHERE exec_id = ? AND sub_status IS NULL", (r["exec_id"],),
            ).fetchone()[0]
            if other == 0:
                conn.execute(
                    "UPDATE executions SET status = 'cancelled', finished_at = ?, result_json = ? "
                    "WHERE exec_id = ? AND status = 'queued'",
                    (now, json.dumps({"reason": "cancelled by caller"}), r["exec_id"]),
                )
        conn.execute("COMMIT")
        return dict(cancelled=cancelled)
    except Exception:
        conn.execute("ROLLBACK")
        raise
    finally:
        conn.close()


def queue_window(conn, now, seconds=7200):
    """Separate empty, waiting, measured execution and unconfirmed intervals."""
    start = now - seconds
    first = conn.execute("SELECT MIN(created_at) FROM executions").fetchone()[0]
    observed = now if first is None else min(now, max(start, first))
    events = [(now, 0, 0, 0)]
    failed_seconds = 0.0
    rows = conn.execute(
        "SELECT e.created_at, e.started_at, e.finished_at, e.status, e.heartbeat_at, l.phase "
        "FROM executions e LEFT JOIN execution_launches l ON l.exec_id = e.exec_id AND l.attempt = e.attempt "
        "WHERE e.created_at < ? AND (e.finished_at IS NULL OR e.finished_at > ?)", (now, start))
    for created, launched, finished, state, heartbeat, phase in rows:
        begin = max(start, created)
        end = min(now, finished if finished is not None else now)
        never_launched = phase in ("reserved", "abandoned", "reported_unlaunched")
        run = min(end, max(begin, launched)) if launched is not None and not never_launched else end
        if run > begin:
            events.extend(((begin, 1, 0, 0), (run, -1, 0, 0)))
        # Even a worker heartbeat is not evidence of actual command launch.
        # The entire unconfirmed dispatch interval remains uncertain.
        known_end = run if phase in ("unconfirmed", "reconciled") else end
        if known_end > run:
            events.extend(((run, 0, 1, 0), (known_end, 0, -1, 0)))
            if state == "failed":
                failed_seconds += known_end - run
        if end > known_end:
            events.extend(((known_end, 0, 0, 1), (end, 0, 0, -1)))
    totals = dict(empty=0, waiting_only=0, single=0, parallel=0, unconfirmed=0)
    previous, waiting, running, unconfirmed = observed, 0, 0, 0
    for at, delta_wait, delta_run, delta_unknown in sorted(events):
        key = ("unconfirmed" if unconfirmed else "parallel" if running > 1 else "single" if running
               else "waiting_only" if waiting else "empty")
        totals[key] += at - previous
        waiting += delta_wait
        running += delta_run
        unconfirmed += delta_unknown
        previous = at
    submitted, chained = conn.execute(
        "SELECT COUNT(*), COUNT(CASE WHEN after_sub_ids_json!='[]' THEN 1 END) "
        "FROM submissions WHERE created_at BETWEEN ? AND ?", (start, now)).fetchone()
    return dict(submissions=submitted, with_prerequisites=chained,
                wall_s={k: round(v, 2) for k, v in totals.items()},
                unobserved_s=round(observed - start, 2), failed_execution_s=round(failed_seconds, 2))


def _in_flight_by_lane(conn):
    rows = conn.execute(
        "SELECT s.lane, e.status, COUNT(*) AS cnt "
        "FROM submissions s JOIN executions e ON s.exec_id = e.exec_id "
        "WHERE s.sub_status IS NULL AND e.status IN ('queued', 'running') "
        "GROUP BY s.lane, e.status"
    ).fetchall()
    by_lane = {}
    for row in rows:
        entry = by_lane.setdefault(row["lane"], {"queued": 0, "running": 0, "total": 0})
        entry[row["status"]] += row["cnt"]
        entry["total"] += row["cnt"]
    return by_lane


def pipeline_status(*, qdir=None, lane, target_depth=3, ack=False, limit=25):
    """Non-blocking pipeline snapshot so a worker keeps 2-3 independent mechanics in flight."""
    if target_depth < 1:
        raise ValueError("target_depth must be >= 1")
    completed_res = poll_results(qdir=qdir, lane=lane, unacked=True, ack=ack, limit=limit)
    conn = connect(qdir)
    try:
        in_flight_rows = conn.execute(
            "SELECT s.sub_id, s.exec_id, s.lane, s.checkout_root, s.sub_status, s.acked, "
            "s.created_at AS sub_created_at, e.cwd, e.git_head, e.kind, e.priority, "
            "e.status AS exec_status, e.crates_json, e.slot_id, e.created_at AS exec_created_at, "
            "e.started_at, e.finished_at, e.exit_code, e.result_json "
            "FROM submissions s JOIN executions e ON s.exec_id = e.exec_id "
            "WHERE s.lane = ? AND s.sub_status IS NULL AND e.status IN ('queued', 'running') "
            "ORDER BY s.created_at ASC",
            (lane,),
        ).fetchall()
        in_flight = [_format_submission(r) for r in in_flight_rows]
    finally:
        conn.close()
    completed = completed_res["jobs"]
    slots_to_fill = max(0, int(target_depth) - len(in_flight))
    if completed and slots_to_fill > 0:
        next_action = "drain_and_submit"
    elif completed:
        next_action = "drain_completed"
    elif slots_to_fill > 0:
        next_action = "submit_next_mechanic"
    else:
        next_action = "steady_state"
    return dict(
        lane=lane,
        target_depth=int(target_depth),
        in_flight_count=len(in_flight),
        slots_to_fill=slots_to_fill,
        completed_unacked_count=len(completed),
        next_action=next_action,
        in_flight=in_flight,
        completed=completed,
        counts=completed_res["counts"],
        daemon_pid=completed_res["daemon_pid"],
        recovery_required=completed_res["recovery_required"],
    )


def queue_utilization(conn, qdir, now, window_report, seconds=7200):
    """Compute actionable throughput metrics: active %, failure burn %, warm hit rate, and pipeline depth."""
    import port_lanes
    import port_warm_pool

    start = now - seconds
    wall = window_report["wall_s"]
    active_s = round(wall["single"] + wall["parallel"], 2)
    empty_s = round(wall["empty"], 2)
    waiting_s = round(wall["waiting_only"], 2)
    observed_s = round(max(0.0, sum(wall.values())), 2)
    active_pct = round(100.0 * active_s / observed_s, 1) if observed_s > 0 else 0.0
    empty_pct = round(100.0 * empty_s / observed_s, 1) if observed_s > 0 else 0.0

    outcomes = dict(conn.execute(
        "SELECT status, COUNT(*) FROM executions WHERE finished_at BETWEEN ? AND ? GROUP BY status",
        (start, now),
    ).fetchall())
    passed = outcomes.get("passed", 0)
    failed = outcomes.get("failed", 0)
    terminal = passed + failed
    failure_rate_pct = round(100.0 * failed / terminal, 1) if terminal else 0.0
    failure_burn_s = round(window_report.get("failed_execution_s", 0.0), 2)
    failure_burn_pct = round(100.0 * failure_burn_s / active_s, 1) if active_s > 0 else 0.0

    telemetry = _read_telemetry(qdir, start)
    preflight_rejections = sum(1 for row in telemetry if row.get("event") == "preflight_rejected")

    in_flight = _in_flight_by_lane(conn)
    recent_lanes = dict(conn.execute(
        "SELECT lane, COUNT(*) FROM submissions WHERE created_at BETWEEN ? AND ? GROUP BY lane",
        (start, now),
    ).fetchall())
    known_lanes = sorted(set(in_flight) | set(recent_lanes))
    under_pipelined = [lane for lane in known_lanes if in_flight.get(lane, {}).get("total", 0) < 2]

    warm_summary = dict(warm_hits=0, warm_boots=0, cold_runs=0, total_runs=0, warm_hit_rate_pct=0.0)
    pool_db = queue_dir(qdir) / "warm-pool" / "pool.db"
    if pool_db.is_file():
        try:
            warm_summary = port_warm_pool.pool_status(queue_dir(qdir) / "warm-pool", window_s=seconds)["last_two_hours"]
        except (OSError, sqlite3.Error, ValueError):
            pass

    lane_policy = port_lanes.evaluate_lane_policy(in_flight, recent_lanes)
    return dict(
        observed_s=observed_s,
        active_s=active_s,
        empty_s=empty_s,
        waiting_only_s=waiting_s,
        active_pct=active_pct,
        empty_pct=empty_pct,
        passed_count=passed,
        failed_count=failed,
        failure_rate_pct=failure_rate_pct,
        failure_burn_s=failure_burn_s,
        failure_burn_pct=failure_burn_pct,
        preflight_rejections=preflight_rejections,
        warm_pool=warm_summary,
        in_flight_by_lane=in_flight,
        under_pipelined_lanes=under_pipelined,
        lane_policy=lane_policy,
    )


def queue_status(qdir=None):
    import port_backends

    cap = _machine_snapshot(qdir)
    conn = connect(qdir)
    try:
        counts = dict(conn.execute("SELECT status, COUNT(*) FROM executions GROUP BY status").fetchall())
        running = [dict(r) for r in conn.execute(
            "SELECT exec_id, kind, checkout_root, slot_id, worker_pid, started_at FROM executions WHERE status = 'running'"
        ).fetchall()]
        queued = [dict(r) for r in conn.execute(
            "SELECT exec_id, kind, priority, checkout_root, created_at FROM executions WHERE status = 'queued' ORDER BY priority ASC, created_at ASC LIMIT 20"
        ).fetchall()]
        fences = _recovery_fences(conn)
        pid = _worker_alive(qdir)
        now = time.time()
        local = _tool_version(context.ROOT)
        recent = conn.execute(
            "SELECT checkout_root, COUNT(*) AS submissions FROM submissions WHERE created_at>=? "
            "GROUP BY checkout_root ORDER BY MAX(created_at) DESC LIMIT 12", (now - 7200,)).fetchall()
        checkouts = []
        for row in recent:
            digest = _tool_version(row["checkout_root"])
            checkouts.append(dict(row, digest=digest, status="unknown" if not digest or not local else
                                  "current" if digest == local else "different"))
        window = queue_window(conn, now)
        utilization = queue_utilization(conn, qdir, now, window)
        backends = port_backends.BackendRouter(local_runner=_execute_local_job, qdir=qdir).summary()
        return dict(
            worker_version=_worker_version(conn, pid), recent_checkouts=checkouts,
            recovery_required=fences, recovery_guidance=RECOVERY_GUIDANCE if fences else None,
            queue_dir=str(queue_dir(qdir)), daemon_pid=pid, hardware=cap,
            build_slots=_build_slot_cap(cap), stock_slots=_stock_slot_cap(cap),
            fast_linker=_detect_fast_linker(), counts=counts, running=running, queued=queued,
            last_two_hours=window, utilization=utilization, backends=backends,
        )
    finally:
        conn.close()


def _claim_execution(conn, row, slot_id, worker_pid, now):
    """Reserve an exact attempt before making it eligible for a process launch."""
    conn.execute("BEGIN IMMEDIATE")
    try:
        cur = conn.execute(
            """UPDATE executions SET status = 'running', slot_id = ?, worker_pid = ?,
                   attempt = attempt + 1, started_at = ?, heartbeat_at = ?
               WHERE exec_id = ? AND status = 'queued' AND attempt = ?""",
            (slot_id, worker_pid, now, now, row["exec_id"], row["attempt"]),
        )
        if cur.rowcount != 1:
            conn.commit()
            return None
        claimed = dict(row, attempt=row["attempt"] + 1, started_at=now)
        conn.execute("INSERT INTO execution_launches VALUES (?, ?, 'reserved')",
                     (claimed["exec_id"], claimed["attempt"]))
        conn.commit()
        return claimed
    except BaseException:
        conn.rollback()
        raise


def _begin_launch(qdir, exec_id, attempt):
    """The durable compare-and-set is the only permission to invoke Popen."""
    conn = connect(qdir)
    try:
        cur = conn.execute(
            """UPDATE execution_launches SET phase = 'launching'
               WHERE exec_id = ? AND attempt = ? AND phase = 'reserved'
               AND EXISTS (SELECT 1 FROM executions e WHERE e.exec_id = execution_launches.exec_id
                           AND e.attempt = execution_launches.attempt AND e.status = 'running')""",
            (exec_id, attempt),
        )
        return cur.rowcount == 1
    finally:
        conn.close()


def _not_launched(qdir, exec_id, attempt):
    """Record a cooperative stop that occurred before calling Popen."""
    conn = connect(qdir)
    try:
        conn.execute("UPDATE execution_launches SET phase = 'reserved' "
                     "WHERE exec_id = ? AND attempt = ? AND phase = 'launching' "
                     "AND EXISTS (SELECT 1 FROM executions e WHERE e.exec_id = execution_launches.exec_id "
                     "AND e.attempt = execution_launches.attempt AND e.status = 'running')", (exec_id, attempt))
    finally:
        conn.close()


def _finish_attempt(conn, exec_id, attempt, rc, result):
    """A result from a superseded worker cannot finish a different attempt."""
    conn.execute("BEGIN IMMEDIATE")
    try:
        cur = conn.execute(
            """UPDATE executions SET status = ?, finished_at = ?, exit_code = ?, result_json = ?
               WHERE exec_id = ? AND status = 'running' AND attempt = ?""",
            ("passed" if rc == 0 else "failed", time.time(), rc, json.dumps(result), exec_id, attempt),
        )
        if cur.rowcount == 1:
            conn.execute("UPDATE execution_launches SET phase = CASE WHEN phase = 'reserved' "
                         "THEN 'reported_unlaunched' ELSE 'reported' END WHERE exec_id = ? AND attempt = ?",
                         (exec_id, attempt))
        conn.commit()
        return cur.rowcount == 1
    except BaseException:
        conn.rollback()
        raise


def _mark_unconfirmed(conn, row, reason=None):
    key = (row["exec_id"], row["attempt"])
    conn.execute(
        "INSERT INTO execution_launches VALUES (?, ?, 'unconfirmed') "
        "ON CONFLICT(exec_id, attempt) DO UPDATE SET phase = 'unconfirmed'", key)
    detail = json.dumps({"outcome": "unconfirmed", "error": RECOVERY_GUIDANCE,
                         "reason": reason or "prior daemon lost without a terminal receipt",
                         "attempt": row["attempt"], "orphaned_pid": row["worker_pid"]})
    conn.execute(
        """UPDATE executions SET status = 'unconfirmed', result_json = ?, exit_code = NULL,
               finished_at = NULL WHERE exec_id = ? AND attempt = ? AND status = 'running'""",
        (detail, *key))


def _settle_future(conn, exec_id, attempt, future):
    try:
        rc, result = future.result()
    except Exception as exc:
        # An exception after the durable launch boundary is not an observed
        # child exit. Preserve the fence instead of fabricating a failure.
        conn.execute("BEGIN IMMEDIATE")
        try:
            row = conn.execute(
                "SELECT e.exec_id, e.attempt, e.worker_pid, l.phase FROM executions e "
                "LEFT JOIN execution_launches l ON l.exec_id = e.exec_id AND l.attempt = e.attempt "
                "WHERE e.exec_id = ? AND e.attempt = ? AND e.status = 'running'", (exec_id, attempt)
            ).fetchone()
            if row is None:
                conn.commit()
                return
            if row["phase"] != "reserved":
                _mark_unconfirmed(conn, row, f"worker exception after launch boundary: {exc}"[:500])
                conn.commit()
                return
            conn.commit()
        except BaseException:
            conn.rollback()
            raise
        rc, result = 1, {"error": f"worker exception before launch: {exc}"}
    _finish_attempt(conn, exec_id, attempt, rc, result)


def _recover_orphans(conn):
    """Called after acquiring worker.lock, never infer completion from an old PID."""
    now = time.time()
    conn.execute("BEGIN IMMEDIATE")
    try:
        rows = conn.execute(
            "SELECT e.exec_id, e.worker_pid, e.attempt, e.max_attempts, l.phase FROM executions e "
            "LEFT JOIN execution_launches l ON l.exec_id = e.exec_id AND l.attempt = e.attempt "
            "WHERE e.status = 'running'"
        ).fetchall()
        for row in rows:
            key = (row["exec_id"], row["attempt"])
            if row["phase"] == "reserved":
                # A stale worker cannot transition this attempt to launching
                # after this transaction, even if its Python thread survives.
                conn.execute("UPDATE execution_launches SET phase = 'abandoned' "
                             "WHERE exec_id = ? AND attempt = ?", key)
                if row["attempt"] < row["max_attempts"]:
                    conn.execute(
                        """UPDATE executions SET status = 'queued', slot_id = NULL, worker_pid = NULL,
                               started_at = NULL, heartbeat_at = NULL
                           WHERE exec_id = ? AND attempt = ? AND status = 'running'""", key)
                else:
                    err = json.dumps({"error": "worker lost before launch and max_attempts exceeded",
                                      "attempt": row["attempt"]})
                    conn.execute(
                        """UPDATE executions SET status = 'failed', finished_at = ?, exit_code = -9, result_json = ?
                           WHERE exec_id = ? AND attempt = ? AND status = 'running'""", (now, err, *key))
            else:
                # Legacy rows and attempts that reached the launch boundary
                # may still have live children or committed side effects. We
                # have no reliable receipt or complete resource lease to free.
                _mark_unconfirmed(conn, row)
        conn.commit()
        return len(rows)
    except BaseException:
        conn.rollback()
        raise


def reconcile_orphan(*, qdir=None, exec_id, attempt, confirmed_stopped=False, evidence=None):
    """Release a fence only on explicit independent stopped confirmation; never replay."""
    if confirmed_stopped is not True:
        raise ValueError("independently verify the prior command and its descendants stopped first")
    if not isinstance(evidence, str) or not evidence.strip() or len(evidence) > 512:
        raise ValueError("provide a brief independent stopped-evidence note, not a PID alone")
    conn = connect(qdir)
    try:
        conn.execute("BEGIN IMMEDIATE")
        detail = json.dumps({"outcome": "unconfirmed", "reason": "operator confirmed stopped and abandoned ticket",
                             "attempt": attempt, "confirmed_stopped": True, "evidence": evidence.strip()})
        cur = conn.execute(
            """UPDATE executions SET status = 'cancelled', finished_at = ?, result_json = ?, exit_code = NULL
               WHERE exec_id = ? AND attempt = ? AND status = 'unconfirmed'
               AND EXISTS (SELECT 1 FROM execution_launches l WHERE l.exec_id = executions.exec_id
                           AND l.attempt = executions.attempt AND l.phase = 'unconfirmed')""",
            (time.time(), detail, exec_id, attempt),
        )
        if cur.rowcount != 1:
            raise ValueError("no matching unconfirmed execution attempt")
        conn.execute("UPDATE execution_launches SET phase = 'reconciled' WHERE exec_id = ? AND attempt = ?",
                     (exec_id, attempt))
        fences = _recovery_fences(conn)
        pending = conn.execute("SELECT COUNT(*) FROM executions WHERE status = 'queued'").fetchone()[0]
        conn.commit()
        return dict(exec_id=exec_id, attempt=attempt, status="cancelled", outcome="unconfirmed",
                    recovery_required=fences, queued=pending)
    except BaseException:
        conn.rollback()
        raise
    finally:
        conn.close()


def _fail_blocked_and_list_ready(conn):
    now = time.time()
    queued = conn.execute(
        "SELECT e.*, r.ports, r.native_jobs, r.stock_tasks, r.build, s.after_sub_ids_json "
        "FROM executions e LEFT JOIN cohort_resources r USING (exec_id) "
        "JOIN submissions s ON s.sub_id = (SELECT sub_id FROM submissions "
        "WHERE exec_id = e.exec_id AND sub_status IS NULL LIMIT 1) "
        "WHERE e.status = 'queued' ORDER BY e.priority, e.created_at"
    ).fetchall()
    ready = []
    changed = False
    for row in queued:
        deps = json.loads(row["after_sub_ids_json"])
        if not deps:
            ready.append(row)
            continue
        placeholders = ",".join("?" for _ in deps)
        dep_rows = {}
        for dep in conn.execute(
            "SELECT sub_id, COALESCE(sub_status, status) AS status, cmd_json, "
            "CASE WHEN instr(cmd_json, 'mmc_port.py') THEN result_json END AS receipt FROM submissions "
            f"JOIN executions USING (exec_id) WHERE sub_id IN ({placeholders})", deps,
        ):
            status = dep["status"]
            # Pre-upgrade workers recorded empty and partial checks as passed.
            if status == "passed" and _is_checks_command(json.loads(dep["cmd_json"])):
                result = json.loads(dep["receipt"] or "{}")
                if port_audit.check_blockers(result.get("parsed_json")):
                    status = "failed"
            dep_rows[dep["sub_id"]] = status
        failed_deps = [d for d in deps if dep_rows.get(d) in (None, "failed", "blocked", "cancelled", "superseded")]
        if failed_deps:
            err = json.dumps({
                "error": "prerequisite execution failed or canceled",
                "failed_deps": failed_deps,
            })
            conn.execute(
                "UPDATE executions SET status = 'blocked', finished_at = ?, exit_code = -2, result_json = ? WHERE exec_id = ? AND status = 'queued'",
                (now, err, row["exec_id"]),
            )
            changed = True
            continue
        if all(dep_rows.get(d) == "passed" for d in deps):
            ready.append(row)
    if changed:
        conn.commit()
    return ready


def _inline_diagnose(plan_path, checkout_root, digest=None, previous=None):
    if not plan_path:
        return None
    diag_cmd = [sys.executable, "-B", str(Path(checkout_root) / "scripts" / "mmc_port.py"), "diagnose", plan_path]
    if digest:
        diag_cmd.extend(["--sha256", digest])
    if previous:
        diag_cmd.extend(["--compare-with", previous])
    try:
        p = subprocess.run(diag_cmd, cwd=checkout_root, capture_output=True, text=True, timeout=30)
        if p.returncode == 0 and p.stdout.strip():
            return json.loads(p.stdout)
    except Exception:
        return None
    return None


def _prior_failure(qdir, row, diagnosis):
    """Match a prior claim by runner and case, not by lane, task id or line number."""
    cases = {(d["kind"], d["case"]) for d in diagnosis.get("details", [])
             if d.get("status") == "failed" and d.get("case") and d.get("kind") in ("native", "stock")}
    if not cases:
        return None
    conn = connect(qdir)
    try:
        rows = conn.execute(
            "SELECT result_json FROM executions WHERE checkout_root=? AND status='failed' "
            "AND plan_sha256 IS NOT NULL AND finished_at<=? ORDER BY finished_at DESC LIMIT 64",
            (row["checkout_root"], row["started_at"]))
        for old, in rows:
            previous = json.loads(old or "{}").get("diagnosis") or {}
            key = previous.get("plan", "")
            if key == diagnosis["plan"] or len(key) != 64 or any(c not in "0123456789abcdef" for c in key):
                continue
            if any((d.get("kind"), d.get("case")) in cases and d.get("status") == "failed"
                   for d in previous.get("details", [])):
                return key
    finally:
        conn.close()


def _gameplay_evidence(row):
    """Collect links and counts for review from a completed, matching cohort claim."""
    import importer_cohort as cohort

    plan = cohort.read_json(safe_path(Path(row["plan_path"])), row["plan_sha256"])
    key = cohort.digest_obj(plan)
    folder = Path(row["checkout_root"]) / "run/importer-cohorts" / key
    if cohort.digest_obj(cohort.read_json(safe_path(folder / "plan.json"))) != key:
        raise ValueError("Mismatched saved cohort claim")
    result = cohort.read_json(safe_path(folder / "result.json"))
    if result["status"] != "passed" or plan["revision"] != row["git_head"]:
        raise ValueError("No matched passing cohort for the submitted revision")
    tasks, _ = cohort.precheck(plan, "auto")
    if not any(spec["kind"] in ("native", "stock") for spec in tasks.values()):
        return None
    if set(tasks) != set(result["tasks"]):
        raise ValueError("Incomplete task set")
    cases = []
    for name, spec in tasks.items():
        state = result["tasks"][name]
        if state.get("status") != "passed":
            raise ValueError("Incomplete cohort task")
        if spec["kind"] == "native":
            manifest, frozen_sha = cohort.read_pinned_json(safe_path(folder / name / "native.json"))
            pin = spec["manifest"]
            if frozen_sha != pin["sha256"]:
                # Admission normalizes JSON formatting when it freezes the manifest.
                original = cohort.read_json(safe_path(Path(pin["path"])), pin["sha256"])
                if cohort.digest_obj(original) != cohort.digest_obj(manifest):
                    raise ValueError("Native manifest changed")
            if manifest["revision"] != plan["revision"] or not manifest["cases"]:
                raise ValueError("Missing Native cases or revision mismatch")
            cases.extend(dict(kind="native", name=c["name"], seed=c["seed"]) for c in manifest["cases"])
        if spec["kind"] == "stock":
            names = spec.get("scenarios") or [spec["scenario"]]
            reports = state.get("reports") or [state["report"]]
            for case, report in zip(names, reports, strict=True):
                if report["status"] != "passed" or not 0 < report["steps"] == report["total_steps"]:
                    raise ValueError("Incomplete stock evidence")
                cases.append(dict(kind="stock", name=case, steps=report["steps"]))
    return dict(revision=plan["revision"], plan_sha256=row["plan_sha256"], claim=key,
                receipt=str(folder / "result.json"), cases=cases[:32], omitted=max(0, len(cases) - 32),
                scope="Cohort evidence for review. Check coverage and required gates before marking a mechanic.")


def _execute_local_job(exec_row, slot_id, build_slots, cap, qdir, linker, active_procs, procs_lock, demand, stop_event=None):
    cmd = json.loads(exec_row["cmd_json"])
    cwd = exec_row["cwd"] or exec_row["checkout_root"]
    captured_env = json.loads(exec_row["env_json"] or "{}")
    checks = _is_checks_command(cmd)
    verify = _is_verify_command(cmd) or checks

    def changed(stage):
        try:
            head, current = _worktree_identity(exec_row["checkout_root"])
        except GitIdentityError as exc:
            return {"error": f"checkout identity unavailable {stage} verification: {exc}"}
        if head == "no-git":
            return {"error": f"fixed-checkout verification requires a Git worktree ({stage} verification)"}
        if current != exec_row["input_sig"]:
            return {"error": f"checkout changed {stage} verification, submit the current inputs"}
        return None

    if verify and (problem := changed("before")):
        return 1, problem
    if slot_id is not None:
        env = build_slot_env(
            qdir, slot_id, build_slots, cap["cpus"], demand["cpu"],
            linker=linker, captured_env=captured_env,
        )
    else:
        env = dict(captured_env)
        env["CARGO_BUILD_JOBS"] = str(max(1, demand["cpu"]))
        env["RAYON_NUM_THREADS"] = str(max(1, demand["cpu"]))
        env["MMC_PORT_JOBS"] = str(max(1, demand["cpu"]))

    if demand.get("native_width"):
        env["MMC_QUEUE_NATIVE_WIDTH"] = str(demand["native_width"])
    if demand["stock_slot"]:
        env["MMC_CLIENT_SLOTS"] = str(_stock_slot_cap(cap))
        if exec_row["stock_tasks"]:
            cmd.extend(["--stock-slots", str(demand["stock_slot"])])
    if stop_event is not None and stop_event.is_set():
        return 1, {"error": "worker stopping before command launch"}
    if not _begin_launch(qdir, exec_row["exec_id"], exec_row["attempt"]):
        return 1, {"error": "execution attempt no longer owns its launch reservation"}
    if stop_event is not None and stop_event.is_set():
        _not_launched(qdir, exec_row["exec_id"], exec_row["attempt"])
        return 1, {"error": "worker stopped before Popen"}
    t0 = time.monotonic()
    # Constructor errors can occur after the OS has created a child. Let
    # unexpected exceptions flow to the attempt settlement/fence rather
    # than claiming no process launched from an exception class alone.
    proc = subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        start_new_session=True,
    )

    with procs_lock:
        active_procs[exec_row["exec_id"]] = proc
    try:
        stdout, stderr = proc.communicate()
        rc = proc.returncode
    finally:
        with procs_lock:
            active_procs.pop(exec_row["exec_id"], None)

    elapsed = round(time.monotonic() - t0, 3)
    res = {
        "duration_s": elapsed,
        "slot_id": slot_id,
        "cwd": cwd,
        "checkout_root": exec_row["checkout_root"],
        "stdout_tail": (stdout or "")[-4000:],
        "stderr_tail": (stderr or "")[-4000:],
    }
    stripped = (stdout or "").strip()
    if stripped.startswith("{") or stripped.startswith("["):
        try:
            res["parsed_json"] = json.loads(stripped)
        except (ValueError, RecursionError):
            pass
    if checks and (rc == 0 or "parsed_json" in res):
        report = res.get("parsed_json")
        blockers = port_audit.check_blockers(report)
        if blockers:
            res["blockers"] = blockers
            rc = rc or 1
    if verify and rc == 0 and (problem := changed("during")):
        return 1, problem
    if rc != 0 and exec_row["plan_path"]:
        diag = _inline_diagnose(exec_row["plan_path"], exec_row["checkout_root"], exec_row["plan_sha256"])
        if diag is not None:
            res["diagnosis"] = diag
            try:
                previous = _prior_failure(qdir, exec_row, diag)
                if previous:
                    compared = _inline_diagnose(exec_row["plan_path"], exec_row["checkout_root"],
                                                exec_row["plan_sha256"], previous)
                    if compared and compared.get("plan") == diag.get("plan"):
                        res["diagnosis"] = compared
            except (ValueError, KeyError, TypeError, AttributeError, OSError, sqlite3.Error, RecursionError):
                res["comparison_unavailable"] = True
    elif rc == 0 and exec_row["plan_path"] and exec_row["plan_sha256"] and "--run-cohort" in cmd:
        try:
            if evidence := _gameplay_evidence(exec_row):
                res["evidence"] = evidence
        except (ValueError, KeyError, TypeError, AttributeError, OSError, RuntimeError) as exc:
            # The cohort runner already validated its receipts. A missing review
            # summary must not cause a duplicate gameplay run.
            res["evidence_unavailable"] = f"Inspect the original claim before retrying. {str(exc)[:180]}"
    return rc, res


def _execute_job(exec_row, slot_id, build_slots, cap, qdir, linker, active_procs, procs_lock, demand, stop_event=None):
    """Execute a claimed job through the selected BackendExecutor (defaults to LocalExecutor)."""
    executor = demand.get("_executor") if isinstance(demand, dict) else None
    if executor is not None:
        return executor.execute(
            exec_row, slot_id=slot_id, build_slots=build_slots, cap=cap, qdir=qdir,
            linker=linker, active_procs=active_procs, procs_lock=procs_lock,
            demand=demand, stop_event=stop_event,
        )
    return _execute_local_job(
        exec_row, slot_id, build_slots, cap, qdir, linker, active_procs, procs_lock, demand, stop_event,
    )


def _pick_slot(free_slots, slot_affinity, checkout_root, crates):
    if not free_slots:
        return None
    crate_set = set(crates)
    best_slot = None
    best_score = -1
    for s in sorted(free_slots):
        prev = slot_affinity.get(s)
        if prev is None:
            score = 1
        else:
            prev_root, prev_crates = prev
            overlap = len(crate_set & prev_crates) if crate_set else 0
            score = (10 if prev_root == checkout_root else 0) + overlap * 5
        if score > best_score:
            best_score = score
            best_slot = s
    return best_slot


def _reservation(row, cap, build_slots, available_cpu, available_stock, *, build_cpu_cap=None):
    demand = job_demand(row["kind"], cap, build_slots)
    demand["ports"] = set(json.loads(row["ports"] or "[]"))
    if row["build"]:
        demand["build_slot"] = 1
    if row["stock_tasks"]:
        # Multiple stock tasks can overlap native work inside drain(). Keep mixed plans
        # at one client so their inner scheduler serializes those two phases.
        count = 1 if row["native_jobs"] or row["build"] else min(
            row["stock_tasks"], max(1, available_stock), max(1, available_cpu // 3))
        demand.update(cpu=min(cap["cpus"], count * 3), ram_mib=count * 4096, stock_slot=count)
    if row["native_jobs"]:
        width = min(row["native_jobs"], capacity.width("native", cap), max(1, available_cpu // 2))
        demand["native_width"] = width
        demand["cpu"] = max(demand["cpu"], min(cap["cpus"], 2 * width))
        demand["ram_mib"] = max(demand["ram_mib"], 1024 * width)
    # Only a pure build on the explicitly single-writer worker can release
    # CPU headroom; mixed cohorts and the ordinary default stay unchanged.
    if (row["kind"] == "build" and not row["native_jobs"] and not row["stock_tasks"]
            and build_slots == 1 and build_cpu_cap is not None
            and 2 <= build_cpu_cap < demand["cpu"]
            and cap.get("ram_mib") is not None
            and cap.get("tight_disk") is False and cap.get("low_disk") is False):
        demand["cpu"] = build_cpu_cap
        demand["shared_build_headroom"] = True
    return demand


# Normal overflow is not permission to execute an arbitrary command just
# because an explicit queue kind labels it as a build. Only the current
# scoped Cargo/importer entrypoints and exact reviewed cohorts are eligible.
_OVERFLOW_IDENT = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.-]{0,127}")
_OVERFLOW_LIST = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.+:/-]*(?:,[A-Za-z0-9_][A-Za-z0-9_.+:/-]*)*")
_OVERFLOW_TEST = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_.:-]{0,255}")


def _overflow_path(root, value, *, existing=False):
    path = Path(value)
    path = root / path if not path.is_absolute() else path
    if not path.is_relative_to(root) or path.resolve() != path or path == root:
        return False
    return not existing or path.is_file()


def _overflow_flags(args, root, switches, values, packages, *, suffix=()):
    """Small positive exact option vocabulary; no abbreviations or arbitrary nested commands."""
    args = list(args)
    seen = set()
    if suffix and tuple(args[-len(suffix):]) == suffix:
        args = args[:-len(suffix)]
    n = 0
    while n < len(args):
        flag = args[n]
        if flag in switches:
            seen.add(flag)
            n += 1
            continue
        if flag not in values or n + 1 == len(args):
            return None
        value = args[n + 1]
        if flag in packages:
            if not all(_OVERFLOW_IDENT.fullmatch(x) for x in value.split(",")):
                return None
        elif flag in ("--manifest-path",):
            if not _overflow_path(root, value, existing=True) or Path(value).name != "Cargo.toml":
                return None
        elif flag in ("-o", "--out-dir"):
            if not _overflow_path(root, value):
                return None
        elif flag in ("-j", "--jobs"):
            if not re.fullmatch(r"[1-9][0-9]?", value) or int(value) > 32:
                return None
        elif flag in ("--features", "--dependencies", "--message-format"):
            if not _OVERFLOW_LIST.fullmatch(value):
                return None
        elif flag == "--test-filter":
            if not _OVERFLOW_TEST.fullmatch(value):
                return None
        elif not _OVERFLOW_IDENT.fullmatch(value):
            return None
        seen.add(flag)
        n += 2
    return seen if seen.intersection(packages) else None


def _overflow_control_inventory(root):
    """Exact runtime script bytes of the selected public worker control tree."""
    root = Path(root).resolve()
    scripts = root / "scripts"
    required = {"port_queue.py", "port_backends.py", "modal_proxy.py", "modal_worker.py",
                "port_delta.py", "mmc_port.py", "port_batch.py", "pack_mod.py",
                "importer_cohort.py", "port_preflight.py", "native_batch.py",
                "port_clients.py", "port_stock_inputs.py", "client.ps1",
                "client-companion-artifact.ps1", "prepare-stock-companion.ps1"}
    try:
        rows, total = {}, 0
        if not scripts.is_dir() or scripts.is_symlink():
            return None
        def walk_error(error):
            raise error
        for folder, dirs, files in os.walk(scripts, followlinks=False, onerror=walk_error):
            folder = Path(folder)
            if any((folder / name).is_symlink() for name in dirs):
                return None
            for name in files:
                path = folder / name
                if (path.suffix not in (".py", ".ps1") or name.startswith("test_")
                        or name.endswith(".test.ps1")):
                    continue
                st = path.lstat()
                if (not stat.S_ISREG(st.st_mode) or path.resolve() != path or st.st_nlink != 1
                        or not 0 <= st.st_size <= 2 << 20):
                    return None
                total += st.st_size
                if total > 32 << 20 or len(rows) >= 512:
                    return None
                raw = path.read_bytes()
                if len(raw) != st.st_size:
                    return None
                rows[path.relative_to(scripts).as_posix()] = hashlib.sha256(raw).hexdigest()
        if not required <= rows.keys():
            return None
        # Cargo's selected root build configuration is executable control
        # too, separate from the product crate manifests and Rust deltas.
        cargo = root / ".cargo"
        config = cargo / "config.toml"
        legacy = cargo / "config"
        if cargo.is_symlink() or legacy.exists() or legacy.is_symlink():
            return None
        st = config.lstat()
        if (not stat.S_ISREG(st.st_mode) or config.resolve() != config or st.st_nlink != 1
                or not 0 < st.st_size <= 2 << 20):
            return None
        raw = config.read_bytes()
        if len(raw) != st.st_size:
            return None
        return hashlib.sha256(json.dumps({"scripts": rows, "cargo_config_sha256": hashlib.sha256(raw).hexdigest()},
                                        sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    except (OSError, ValueError):
        return None


def _normal_overflow_checkout(row, trusted_control):
    """Current admitted worktree, exact runtime control; product deltas are allowed locally/remotely."""
    try:
        root = Path(row["checkout_root"])
        if (not trusted_control or _overflow_control_inventory(context.ROOT) != trusted_control
                or _overflow_control_inventory(root) != trusted_control):
            return False
        if _checked_git(root, "status", "--porcelain=v1", "-z", "--untracked-files=all",
                        "--", "scripts", "companion", "client-testkit", ".cargo"):
            return False
        head, signature = _worktree_identity(root, plan_sha256=row["plan_sha256"])
        return (re.fullmatch("[0-9a-f]{40}", head) is not None
                and (head, signature) == (row["git_head"], row["input_sig"]))
    except (OSError, ValueError, TypeError, KeyError):
        return False


def _overflow_cohort(root, row, cmd):
    import importer_cohort as cohort
    import port_delta
    import port_preflight

    plan_path, pin = row["plan_path"], row["plan_sha256"]
    if (len(cmd) != 7 or cmd[3] != "--run-cohort" or cmd[5] != "--sha256"
            or cmd[4] != plan_path or cmd[6] != pin or not isinstance(pin, str)
            or not re.fullmatch("[0-9a-f]{64}", pin) or not isinstance(plan_path, str)
            or not Path(plan_path).is_absolute() or not _overflow_path(root, plan_path, existing=True)
            or not port_delta._is_safe_staged_plan(Path(plan_path).relative_to(root).as_posix())):
        return False
    plan, _ = cohort.read_pinned_json(Path(plan_path), pin)
    tasks, _ = cohort.precheck(plan, "auto")
    if plan["revision"] != row["git_head"]:
        return False
    kind = row["kind"]
    if kind == "build":
        if row["stock_tasks"] or not row["build"] or any(t["kind"] != "check" for t in tasks.values()):
            return False
    elif kind == "stock":
        if row["build"] or row["stock_tasks"] != len(tasks) or any(t["kind"] != "stock" for t in tasks.values()):
            return False
        # Validate the same review-kit identity and exact selected file
        # pins as ordinary qualification; no harness/game execution here.
        import native_batch as nb

        pins = {"stock": set()}
        for task in tasks.values():
            kit, rig = task["kit"], task["rig"]
            _review_kit(kit, pins, "stock")
            nb.exact_keys(kit, "server bot mods_directory packages asset_jars")
            if kit["asset_jars"]:
                return False
            nb.inputs(kit)
            nb.exact_keys(rig, "gradle_home java pwsh companion"
                          + (" linux_natives" if "linux_natives" in rig else "")
                          + (" headless_audio" if "headless_audio" in rig else ""))
            nb.verify_file(task["harness"], executable=True)
            java = nb.verify_file(rig["java"], executable=True)
            nb.verify_file(rig["pwsh"], executable=True)
            companion = nb.verify_file(rig["companion"])
            common = Path(nb.git(root, "rev-parse", "--path-format=absolute", "--git-common-dir").decode().strip())
            if (java != (common.parent / "cache/jdk-25.0.5+8/bin/java").resolve(strict=True)
                    or companion != (root / cohort.COMPANION_JAR).resolve(strict=True)):
                return False
            home = Path(rig["gradle_home"])
            if not home.is_absolute() or home.resolve() != home or not (home / "caches").is_dir():
                return False
            names = task.get("scenarios") or [task["scenario"]]
            cohort.preflight_stock_scenes(names, root, plan["revision"], kit["packages"])
            cohort.stock_native_mirror(rig)
            cohort.stock_headless_audio(rig)
            captured = json.loads(row.get("env_json") or "{}") if isinstance(row, dict) else json.loads(row["env_json"] or "{}")
            if ("MMC_CLIENT_HEADLESS_AUDIO" in captured
                    and captured["MMC_CLIENT_HEADLESS_AUDIO"] != rig.get("headless_audio")):
                return False
    else:
        return False
    # A digest and matching resource labels are insufficient without the
    # real reviewed plan's current tracked fixture/crate inputs.
    return port_preflight.preflight_cohort(root, plan, require_files=True)["ok"]


def _overflow_command_eligible(row):
    try:
        cmd = json.loads(row["cmd_json"] or "[]")
        if (not isinstance(cmd, list) or not cmd or not all(isinstance(x, str) for x in cmd)
                or row["native_jobs"] or row["kind"] not in ("build", "stock")):
            return False
        root = Path(row["checkout_root"])
        if (not root.is_absolute() or root.resolve() != root or not root.is_dir()
                or Path(row["cwd"] or root).resolve() != root):
            return False
        if len(cmd) > 1 and cmd[0] == "cargo":
            if row["kind"] != "build" or row["stock_tasks"] or row["plan_path"] or row["plan_sha256"]:
                return False
            if cmd[1] not in ("build", "check", "clippy", "test"):
                return False
            flags = {"--locked", "--offline", "--tests", "--all-targets", "--lib", "--bins", "--examples",
                     "--benches", "--no-run", "--release", "--all-features", "--no-default-features"}
            values = {"-p", "--package", "--profile", "--features", "--manifest-path", "--test", "--bin",
                      "--example", "--bench", "-j", "--jobs", "--message-format", "--color"}
            suffix = ("--", "-D", "warnings") if cmd[1] == "clippy" else ()
            return _overflow_flags(cmd[2:], root, flags, values, {"-p", "--package"}, suffix=suffix) is not None
        if (len(cmd) < 4 or cmd[0] not in (sys.executable, "python", "python3") or cmd[1] != "-B"
                or cmd[2] not in tuple(str(root / "scripts" / name)
                                       for name in ("mmc_port.py", "pack_mod.py", "port_batch.py"))
                or not _overflow_path(root, cmd[2], existing=True)):
            return False
        script = Path(cmd[2]).name
        if script == "port_batch.py":
            return _overflow_cohort(root, row, cmd)
        if row["kind"] != "build" or row["stock_tasks"] or row["plan_path"] or row["plan_sha256"]:
            return False
        if script == "mmc_port.py":
            if cmd[3] != "verify":
                return False
            flags = {"--strict", "--fmt-check", "--check", "--clippy", "--test", "--pack"}
            values = {"-c", "--crates", "--profile", "--test-filter", "-o", "--out-dir"}
            seen = _overflow_flags(cmd[4:], root, flags, values, {"-c", "--crates"})
            return seen is not None and bool(seen.intersection({"--strict", "--check", "--clippy", "--test", "--pack"}))
        flags = {"--release", "--deflate", "--store"}
        values = {"-c", "--crate", "--profile", "--features", "--dependencies", "--manifest-path", "-o", "--out-dir"}
        return _overflow_flags(cmd[3:], root, flags, values, {"-c", "--crate"}) is not None
    except (OSError, ValueError, TypeError, KeyError, AttributeError, IndexError, subprocess.SubprocessError):
        # Malformed, changed, absent or unrecognized work remains local.
        return False


def _local_overflow_witness(row, demand, cap, *, used_cpu, used_ram, used_slots,
                            used_stock, build_slots, stock_slots, local_conflict):
    """A blocked ready pure build/Stock job needs an actual local reservation.

    The worker's local demand totals exclude remote jobs (zero reservations).
    HOL, load, port/checkout conflict, unmeasured pressure or an unavailable
    machine without a running local heavy reservation are not overflow.
    """
    kind = row["kind"]
    if (kind not in ("build", "stock") or row["native_jobs"]
            or (kind == "build" and row["stock_tasks"])
            or (kind == "stock" and (row["build"] or not row["stock_tasks"]
                                       or not row["plan_path"] or not row["plan_sha256"]))
            or local_conflict or cap.get("low_disk") is not False or used_cpu <= 0):
        return False
    cpus = cap.get("cpus")
    ram = cap.get("ram_mib")
    if not isinstance(cpus, int) or not 0 < demand["cpu"] <= cpus:
        return False
    # A job that cannot fit an otherwise empty machine is not routine overflow.
    if ram is not None and not 0 < demand["ram_mib"] <= ram:
        return False
    if demand["stock_slot"] and not 0 < demand["stock_slot"] <= stock_slots:
        return False
    build_full = bool(demand["build_slot"] and build_slots > 0
                      and all(slot in used_slots for slot in range(build_slots)))
    stock_full = bool(demand["stock_slot"] and used_stock > 0
                      and used_stock + demand["stock_slot"] > stock_slots)
    cpu_full = used_cpu + demand["cpu"] > cpus
    ram_full = ram is not None and used_ram > 0 and used_ram + demand["ram_mib"] > ram
    return build_full or stock_full or cpu_full or ram_full


def _headroom_overlap_blocked(cap, active_headroom, demand):
    """Avoid new build/game overlap if the current resource facts are unavailable."""
    return bool((active_headroom or demand.get("shared_build_headroom"))
                and (cap.get("ram_mib") is None or cap.get("tight_disk") is not False))


def _unlock_if_fenced(conn, fd):
    """Serialize release with reconciliation so a producer cannot miss a worker."""
    conn.execute("BEGIN IMMEDIATE")
    try:
        if _recovery_fences(conn):
            os.close(fd)
            conn.commit()
            return True
        conn.commit()
        return False
    except BaseException:
        conn.rollback()
        raise


def run_worker(qdir=None, idle_exit=600, max_cycles=None, poll_interval=0.15):
    qd = queue_dir(qdir)
    lock_path = qd / "worker.lock"
    flags = os.O_CREAT | os.O_RDWR | getattr(os, "O_NOFOLLOW", 0)
    fd = os.open(str(lock_path), flags, 0o600)
    try:
        _try_lock(fd)
    except BlockingIOError:
        os.close(fd)
        return 0

    my_pid = os.getpid()
    os.ftruncate(fd, 0)
    os.lseek(fd, 0, os.SEEK_SET)
    os.write(fd, f"{my_pid}\n".encode("ascii"))
    os.fsync(fd)

    stop_event = threading.Event()
    active_procs = {}
    procs_lock = threading.Lock()

    def _terminate_children(signum, _frame):
        stop_event.set()
        with procs_lock:
            procs = list(active_procs.values())
        for p in procs:
            try:
                if os.name == "nt":
                    p.terminate()
                else:
                    os.killpg(p.pid, signal.SIGTERM)
            except OSError:
                pass

    prev_sigterm = signal.getsignal(signal.SIGTERM)
    prev_sigint = signal.getsignal(signal.SIGINT)
    if threading.current_thread() is threading.main_thread():
        signal.signal(signal.SIGTERM, _terminate_children)
        signal.signal(signal.SIGINT, _terminate_children)

    import port_backends

    conn = connect(qd)
    conn.execute("INSERT OR REPLACE INTO worker_version VALUES (1, ?, ?, ?)",
                 (my_pid, str(context.ROOT), _tool_version(context.ROOT) or "unknown"))
    linker = _detect_fast_linker()
    router = port_backends.BackendRouter(local_runner=_execute_local_job, qdir=qd)
    build_cpu_cap = _configured_build_cpu_cap(router.mode)
    remote_cap = router.remote_capacity()
    # Snapshot the designated worker's exact public runtime scripts once;
    # absent/incomplete control cannot authorize ordinary overflow.
    trusted_overflow_control = _overflow_control_inventory(context.ROOT) if remote_cap else None
    pool = ThreadPoolExecutor(max_workers=max(4, (os.cpu_count() or 4) + min(16, remote_cap)))
    active = {}
    slot_affinity = {}
    last_busy = time.monotonic()
    last_hb = 0.0
    last_cap_at = -1.0
    cap = None
    cycles = 0

    try:
        _recover_orphans(conn)
        while not stop_event.is_set():
            cycles += 1
            now_m = time.monotonic()
            now_w = time.time()

            done_ids = [eid for eid, info in active.items() if info[0].done()]
            for eid in done_ids:
                fut, kind, demand, slot_id, croot, crates, attempt = active.pop(eid)
                _settle_future(conn, eid, attempt, fut)
                if slot_id is not None:
                    slot_affinity[slot_id] = (croot, set(crates))
                last_busy = time.monotonic()
            if done_ids:
                cap = None

            if active and (now_m - last_hb) >= 5.0:
                conn.executemany(
                    "UPDATE executions SET heartbeat_at = ? WHERE exec_id = ? AND attempt = ? AND status = 'running'",
                    [(now_w, eid, info[6]) for eid, info in active.items()],
                )
                conn.commit()
                last_hb = now_m

            # No reliable reservation remains for a possibly live prior command.
            # Pause all dispatch until explicit independent stopped confirmation.
            # Updated workers only: older worktrees cannot honor this fence.
            if _recovery_fences(conn):
                if not active and ((max_cycles is not None and cycles >= max_cycles)
                                   or time.monotonic() - last_busy >= idle_exit):
                    if _unlock_if_fenced(conn, fd):
                        fd = None
                        break
                    continue
                time.sleep(max(0.5, poll_interval))
                continue

            ready = _fail_blocked_and_list_ready(conn)
            if ready or cap is None or (now_m - last_cap_at) >= 1.0:
                if cap is None or (now_m - last_cap_at) >= 1.0 or (ready and not active):
                    cap = _machine_snapshot(qd)
                    last_cap_at = now_m
            build_slots = _build_slot_cap(cap)
            stock_slots = _stock_slot_cap(cap)
            max_light = max(2, min(4, cap["cpus"] // 2))

            active_light = sum(1 for info in active.values() if info[1] == "light")
            active_heavy = any(info[1] != "light" for info in active.values())
            active_headroom = any(info[2].get("shared_build_headroom") for info in active.values())
            used_cpu = sum(info[2]["cpu"] for info in active.values() if info[1] != "light")
            used_ram = sum(info[2]["ram_mib"] for info in active.values() if info[1] != "light")
            used_slots = {info[3] for info in active.values() if info[3] is not None}
            used_stock = sum(info[2]["stock_slot"] for info in active.values())
            used_ports = set().union(*(info[2]["ports"] for info in active.values()))
            busy_builds = {info[4] for info in active.values() if info[2]["build_slot"]}

            def _sort_key(r):
                wait_s = max(0.0, now_w - r["created_at"])
                eff = r["priority"] - min(35, int(wait_s // 20))
                return (eff, r["created_at"])

            ready.sort(key=_sort_key)
            hol_reserved = False

            for row in ready:
                if stop_event.is_set():
                    break
                kind = row["kind"]
                demand = _reservation(row, cap, build_slots, cap["cpus"] - used_cpu, stock_slots - used_stock,
                                      build_cpu_cap=build_cpu_cap)
                crates = json.loads(row["crates_json"] or "[]")
                is_heavy = kind != "light"
                wait_s = max(0.0, now_w - row["created_at"])

                local_conflict = bool(demand["ports"] & used_ports) or bool(demand["build_slot"] and row["checkout_root"] in busy_builds)
                local_pressure = False
                if is_heavy and cap["low_disk"]:
                    local_pressure = True
                if hol_reserved and is_heavy:
                    local_pressure = True
                if is_heavy and active_heavy:
                    if cap["load1"] > cap["cpus"] * 1.25 or (cap["ram_mib"] is not None and cap["ram_mib"] < demand["ram_mib"] + 1024):
                        local_pressure = True
                    if _headroom_overlap_blocked(cap, active_headroom, demand):
                        local_pressure = True

                if not is_heavy:
                    # Dedicated non-blocking sidecar slots so <2s light checks/preflights never starve behind heavy builds.
                    fits_cpu = active_light < max_light
                    fits_ram = True
                else:
                    fits_cpu = (used_cpu + demand["cpu"] <= cap["cpus"]) or (not active_heavy)
                    fits_ram = cap["ram_mib"] is None or used_ram + demand["ram_mib"] <= cap["ram_mib"] or not active_heavy
                slot_id = None
                fits_slot = True
                if demand["build_slot"]:
                    free_slots = [s for s in range(build_slots) if s not in used_slots]
                    slot_id = _pick_slot(free_slots, slot_affinity, row["checkout_root"], crates)
                    fits_slot = slot_id is not None
                fits_stock = not demand["stock_slot"] or used_stock + demand["stock_slot"] <= stock_slots
                local_fits = (not local_conflict) and (not local_pressure) and fits_cpu and fits_ram and fits_slot and fits_stock

                overflow = (not local_fits and _local_overflow_witness(
                    row, demand, cap, used_cpu=used_cpu, used_ram=used_ram, used_slots=used_slots,
                    used_stock=used_stock, build_slots=build_slots, stock_slots=stock_slots,
                    local_conflict=local_conflict))
                if overflow:
                    try:
                        captured = json.loads(row["env_json"] or "{}")
                    except (TypeError, ValueError):
                        captured = None
                    overflow = (trusted_overflow_control is not None
                                and router.has_remote_spillover(kind, local_overflow=True)
                                and port_backends.normal_overflow_env(captured) is not None
                                and _overflow_command_eligible(row)
                                and _normal_overflow_checkout(row, trusted_overflow_control))
                try:
                    executor = router.choose(kind, local_slots_free=local_fits, local_overflow=overflow)
                except port_backends.BackendUnavailableError:
                    # Remote accounts currently saturated or laptop heavy compute disabled.
                    if is_heavy and wait_s >= HOL_RESERVE_AGE_S:
                        hol_reserved = True
                    continue

                if executor.name == "local":
                    if not local_fits:
                        if is_heavy and wait_s >= HOL_RESERVE_AGE_S and not local_conflict and not cap["low_disk"]:
                            hol_reserved = True
                        continue
                    exec_slot = slot_id
                    exec_demand = dict(demand, _executor=executor)
                    reserved_modal_lease = None
                else:
                    # Reserve remote account capacity BEFORE claiming the queue row so concurrent jobs never over-claim.
                    reserved_modal_lease = None
                    if executor.name == "modal":
                        try:
                            reserved_modal_lease = executor.pool.reserve_lease(kind=kind, crates=crates)
                        except Exception:
                            if is_heavy and wait_s >= HOL_RESERVE_AGE_S:
                                hol_reserved = True
                            continue
                    # Remote spillover does not consume local CPU, RAM, ports, or build slots.
                    exec_slot = None
                    exec_demand = dict(
                        cpu=0, ram_mib=0, build_slot=0, stock_slot=0, ports=set(),
                        _executor=executor, _modal_lease=reserved_modal_lease,
                        _overflow_control=trusted_overflow_control,
                    )

                claimed = _claim_execution(conn, row, exec_slot, my_pid, now_w)
                if claimed is None:
                    if reserved_modal_lease is not None:
                        executor.pool.cancel_lease(reserved_modal_lease[1])
                    continue

                try:
                    fut = pool.submit(
                        _execute_job, claimed, exec_slot, build_slots, cap, qd, linker, active_procs, procs_lock, exec_demand,
                        stop_event,
                    )
                except Exception:
                    if reserved_modal_lease is not None:
                        executor.pool.cancel_lease(reserved_modal_lease[1])
                    raise
                active[row["exec_id"]] = (fut, kind, exec_demand, exec_slot, row["checkout_root"], crates, claimed["attempt"])
                if not is_heavy:
                    active_light += 1
                else:
                    active_heavy = True
                    active_headroom = active_headroom or bool(exec_demand.get("shared_build_headroom"))
                    used_cpu += exec_demand["cpu"]
                    used_ram += exec_demand["ram_mib"]
                if exec_slot is not None:
                    used_slots.add(exec_slot)
                used_stock += exec_demand["stock_slot"]
                used_ports.update(exec_demand["ports"])
                if exec_demand["build_slot"]:
                    busy_builds.add(row["checkout_root"])
                last_busy = time.monotonic()

            if active or ready:
                last_busy = time.monotonic()
            elif (time.monotonic() - last_busy) >= idle_exit:
                # Serialize the final empty check with submit. Publish unlock before
                # a new producer can commit, or its ticket can miss the last worker.
                conn.execute("BEGIN IMMEDIATE")
                if not conn.execute("SELECT 1 FROM executions WHERE status = 'queued' LIMIT 1").fetchone():
                    os.close(fd)
                    fd = None
                    conn.commit()
                    break
                conn.commit()

            if max_cycles is not None and cycles >= max_cycles and not active:
                break

            time.sleep(poll_interval)
    finally:
        # Never release the singleton while a surviving thread could still
        # cross the launch boundary. Pending futures are cancelled; live
        # futures must settle before another daemon can reconcile their work.
        stop_event.set()
        pool.shutdown(wait=True, cancel_futures=True)
        try:
            for eid, info in list(active.items()):
                _settle_future(conn, eid, info[6], info[0])
        finally:
            conn.close()
            if threading.current_thread() is threading.main_thread():
                signal.signal(signal.SIGTERM, prev_sigterm)
                signal.signal(signal.SIGINT, prev_sigint)
            if fd is not None:
                os.close(fd)
    return 0


def _build_command_from_args(args, checkout_root):
    if args.cmd:
        cmd = list(args.cmd)
        if cmd and cmd[0] == "--":
            cmd = cmd[1:]
        return cmd
    mmc = str(Path(checkout_root) / "scripts" / "mmc_port.py")
    if args.verify:
        cmd = [sys.executable, "-B", mmc, "verify"]
        if args.crates:
            cmd += ["--crates", args.crates]
        if args.strict:
            cmd.append("--strict")
        elif args.fast:
            cmd.extend(["--fast", "--fmt-check"])
        if args.preflight is not None:
            cmd.extend(["--preflight", *args.preflight])
        return cmd
    raise SystemExit("submit requires --verify, --cohort PLAN, or -- <command...>")


def main(argv=None):
    parser = argparse.ArgumentParser(prog="mmc_port.py queue", description="Machine-wide hardware-aware async port scheduler")
    sub = parser.add_subparsers(dest="subcmd", required=True)

    def _add_common(p):
        p.add_argument("--queue-dir", default=None, help="Override shared queue directory (default: machine-wide per-UID)")
        p.add_argument("--json", action="store_true", help="Emit JSON output")

    p_sub = sub.add_parser("submit", help="Submit a job asynchronously")
    _add_common(p_sub)
    p_sub.add_argument("--lane", default="default")
    p_sub.add_argument("--root", default=None, help="Git checkout root (defaults to cwd)")
    p_sub.add_argument("--cwd", default=None, help="Working directory for the command (defaults to --root)")
    p_sub.add_argument("--kind", choices=sorted(KIND_PRIORITY), default=None)
    p_sub.add_argument("--priority", type=int, default=None)
    p_sub.add_argument("--after", action="append", default=[], help="Prerequisite submission id (repeatable)")
    p_sub.add_argument("--supersede-key", default=None)
    p_sub.add_argument("--crates", default=None)
    p_sub.add_argument("--plan", default=None)
    p_sub.add_argument("--input-sig", default=None)
    p_sub.add_argument("--max-attempts", type=int, default=2)
    p_sub.add_argument("--verify", action="store_true")
    p_sub.add_argument("--cohort", default=None)
    p_sub.add_argument("--sha256", help="require the reviewed cohort file digest")
    p_sub.add_argument("--fast", action="store_true")
    p_sub.add_argument("--strict", action="store_true")
    p_sub.add_argument("--preflight", nargs=argparse.REMAINDER, help="with --verify, put checks MOD arguments last")
    p_sub.add_argument("--no-start", action="store_true")
    p_sub.add_argument("cmd", nargs=argparse.REMAINDER)

    p_qualify = sub.add_parser("qualify", help="chain reviewed Native and stock plans on one clean revision")
    _add_common(p_qualify)
    p_qualify.add_argument("--root")
    p_qualify.add_argument("--lane", required=True)
    p_qualify.add_argument("--after", action="append", default=[])
    p_qualify.add_argument("--crates", help="run strict verification of these crates first")
    for kind in ("native", "stock"):
        p_qualify.add_argument("--" + kind, required=True, nargs=2, metavar=("PLAN", "SHA256"))
    p_qualify.add_argument("--no-start", action="store_true")

    p_res = sub.add_parser("results", help="Fetch job results for a lane or submission ids")
    _add_common(p_res)
    p_res.add_argument("--lane", default=None)
    p_res.add_argument("--job-id", action="append", default=[])
    p_res.add_argument("--unacked", action="store_true")
    p_res.add_argument("--ack", action="store_true")
    p_res.add_argument("--limit", type=int, default=25)

    p_wait = sub.add_parser("wait", help="Wait for one or more submissions")
    _add_common(p_wait)
    p_wait.add_argument("--lane", default=None)
    p_wait.add_argument("--job-id", action="append", default=[])
    p_wait.add_argument("--any", dest="any_done", action="store_true")
    p_wait.add_argument("--timeout", type=float, default=600.0)

    p_can = sub.add_parser("cancel", help="Cancel queued submissions")
    _add_common(p_can)
    p_can.add_argument("--lane", default=None)
    p_can.add_argument("--job-id", action="append", default=[])

    p_reconcile = sub.add_parser("reconcile", help="Abandon an unconfirmed attempt after independently verifying stopped",
                                 description=RECOVERY_GUIDANCE)
    _add_common(p_reconcile)
    p_reconcile.add_argument("--exec-id", required=True)
    p_reconcile.add_argument("--attempt", required=True, type=int)
    p_reconcile.add_argument("--confirm-stopped", required=True, action="store_true",
                             help="Confirm that the previous command and its descendants have independently been observed stopped")
    p_reconcile.add_argument("--evidence", required=True, help="Brief independent stopped evidence, not a PID alone")
    p_st = sub.add_parser("status", help="Show shared queue status and utilization metrics")
    _add_common(p_st)

    p_pipe = sub.add_parser("pipeline", help="Non-blocking async pipeline check for a lane (target 2-3 mechanics in flight)")
    _add_common(p_pipe)
    p_pipe.add_argument("--lane", required=True)
    p_pipe.add_argument("--target-depth", type=int, default=3)
    p_pipe.add_argument("--ack", action="store_true", help="Acknowledge returned completed results")
    p_pipe.add_argument("--limit", type=int, default=25)

    p_lanes = sub.add_parser("lanes", help="Audit 1-importer / 5-porting lane policy compliance")
    _add_common(p_lanes)

    p_pool = sub.add_parser("pool", help="Manage the persistent warm Java + native server pool")
    _add_common(p_pool)
    p_pool.add_argument("pool_args", nargs=argparse.REMAINDER)

    p_wk = sub.add_parser("worker", help="Run the singleton background worker")
    _add_common(p_wk)
    p_wk.add_argument("--idle-exit", type=float, default=600.0)
    p_wk.add_argument("--max-cycles", type=int, default=None)

    args = parser.parse_args(argv)
    if args.subcmd == "qualify":
        try:
            chain = qualify(args)
        except (ValueError, KeyError, TypeError, OSError, RuntimeError, subprocess.SubprocessError, sqlite3.Error) as exc:
            parser.error(str(exc))
        print(json.dumps(chain, indent=2))
        return int("worker_error" in chain)
    if args.subcmd == "submit":
        croot = str(Path(args.root or os.getcwd()).resolve())
        if args.preflight is not None and (not args.verify or not args.preflight):
            parser.error("--preflight requires --verify and trailing checks arguments")
        if args.cohort:
            if args.cmd or args.verify or args.plan or args.kind or args.fast or args.strict:
                parser.error("--cohort derives its own command, plan and resource kind")
            try:
                job = cohort_submission(croot, args.cohort, args.sha256, qdir=args.queue_dir)
            except (ValueError, OSError, KeyError, TypeError) as exc:
                parser.error(f"invalid cohort: {exc}")
        else:
            if args.sha256:
                parser.error("--sha256 requires --cohort")
            if args.verify and (args.cmd or not args.crates or args.fast == args.strict or args.kind):
                parser.error("--verify needs --crates and one of --fast or --strict")
            job = dict(cmd=_build_command_from_args(args, croot), kind=args.kind, plan_path=args.plan)
        crates = [c.strip() for c in (args.crates or "").split(",") if c.strip()]
        try:
            out = submit_job(
                **job, qdir=args.queue_dir, lane=args.lane, root=croot, cwd=args.cwd,
                priority=args.priority, after=args.after, supersede_key=args.supersede_key, crates=crates,
                input_sig=args.input_sig, max_attempts=args.max_attempts, autostart=not args.no_start,
            )
        except GitIdentityError as exc:
            parser.error(str(exc))
        print(json.dumps(out, indent=2))
        return 0
    if args.subcmd == "results":
        print(json.dumps(poll_results(qdir=args.queue_dir, lane=args.lane, job_ids=args.job_id or None, unacked=args.unacked, ack=args.ack, limit=args.limit), indent=2))
        return 0
    if args.subcmd == "pipeline":
        print(json.dumps(pipeline_status(qdir=args.queue_dir, lane=args.lane, target_depth=args.target_depth, ack=args.ack, limit=args.limit), indent=2))
        return 0
    if args.subcmd == "lanes":
        st = queue_status(args.queue_dir)
        print(json.dumps(st["utilization"]["lane_policy"], indent=2))
        return 0 if st["utilization"]["lane_policy"]["compliant"] else 1
    if args.subcmd == "pool":
        import port_warm_pool
        pargs = list(args.pool_args or [])
        if pargs and pargs[0] == "--":
            pargs = pargs[1:]
        if not pargs:
            pargs = ["status"]
        if "--pool-dir" not in pargs and pargs[0] in ("status", "daemon", "start", "stop"):
            pargs = [pargs[0], "--pool-dir", str(queue_dir(args.queue_dir) / "warm-pool"), *pargs[1:]]
        return port_warm_pool.main(pargs)
    if args.subcmd == "wait":
        print(json.dumps(wait_for_jobs(qdir=args.queue_dir, job_ids=args.job_id or None, lane=args.lane, any_done=args.any_done, timeout=args.timeout), indent=2))
        return 0
    if args.subcmd == "cancel":
        print(json.dumps(cancel_jobs(qdir=args.queue_dir, job_ids=args.job_id or None, lane=args.lane), indent=2))
        return 0
    if args.subcmd == "reconcile":
        try:
            out = reconcile_orphan(qdir=args.queue_dir, exec_id=args.exec_id, attempt=args.attempt,
                                   confirmed_stopped=args.confirm_stopped, evidence=args.evidence)
        except ValueError as exc:
            parser.error(str(exc))
        if out["queued"] and not out["recovery_required"]:
            out["daemon_pid"] = ensure_worker(args.queue_dir)
        print(json.dumps(out, indent=2))
        return 0
    if args.subcmd == "status":
        print(json.dumps(queue_status(args.queue_dir), indent=2))
        return 0
    if args.subcmd == "worker":
        return run_worker(qdir=args.queue_dir, idle_exit=args.idle_exit, max_cycles=args.max_cycles)
    return 1


if __name__ == "__main__":
    raise SystemExit(main())
