"""Size independent importer work on the current host, including shared Linux VMs."""

import argparse
import json
import os
import queue
import shutil
import sys
import tempfile
from contextlib import ExitStack, contextmanager
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from pathlib import Path


# Advisory working sets in MiB, not minimum requirements for launching a job.
# Scans read JARs in memory. Module workers also own Java readers and caches.
# Native trials write disposable worlds. A client includes a JVM and server.
COST = {"scan": (512, 0), "modules": (1024, 32), "native": (1024, 256),
        "client": (4096, 512), "tests": (768, 64)}
# Cooperative CPU slots reserved per worker. A native server + bot pair spawns
# ~30-40 threads and starves 1.5s assertions when 8+ run concurrently on 8 CPUs.
CPU_WEIGHT = {"scan": 1, "modules": 1, "native": 2, "client": 3, "tests": 1}
ROOT = Path(__file__).resolve().parents[1]


def _read(path):
    try:
        return path.read_text(encoding="ascii").strip()
    except (OSError, UnicodeError):
        return ""


def _linux_limits(cpus, proc=Path("/proc"), cgroup=Path("/sys/fs/cgroup")):
    available = []
    for line in _read(proc / "meminfo").splitlines():
        parts = line.split()
        if len(parts) >= 2 and parts[0] == "MemAvailable:" and parts[1].isdigit():
            available.append(int(parts[1]) * 1024)
    # A nested v2 job may have an unlimited leaf and a constrained parent.
    scopes = [cgroup]
    for line in _read(proc / "self/cgroup").splitlines():
        if line.startswith("0::/"):
            for part in Path(line[4:]).parts:
                if part in ("/", ".."):
                    break
                scopes.append(scopes[-1] / part)
    for scope in scopes:
        quota = _read(scope / "cpu.max").split()
        if len(quota) == 2 and all(x.isdigit() for x in quota) and int(quota[1]):
            cpus = min(cpus, max(1, int(quota[0]) // int(quota[1])))
        limit, used = (_read(scope / key) for key in ("memory.max", "memory.current"))
        if limit.isdigit() and used.isdigit():
            # Reclaimable file cache should not serialize a warm JAR scan.
            reclaim = next((int(v) for k, v in (s.split() for s in _read(scope / "memory.stat").splitlines())
                            if k == "inactive_file" and v.isdigit()), 0)
            available.append(max(0, int(limit) - max(0, int(used) - reclaim)))
    return cpus, min(available, default=None)


def snapshot(root=ROOT):
    cpus = getattr(os, "process_cpu_count", os.cpu_count)() or 1
    memory = None
    if hasattr(os, "sched_getaffinity"):
        cpus = min(cpus, len(os.sched_getaffinity(0)))
    if sys.platform.startswith("linux"):
        cpus, memory = _linux_limits(cpus)
    elif os.name == "nt":
        import ctypes
        class MemoryStatus(ctypes.Structure):
            _fields_ = [("length", ctypes.c_uint32), ("load", ctypes.c_uint32),
                        ("total", ctypes.c_uint64), ("available", ctypes.c_uint64),
                        ("rest", ctypes.c_uint64 * 5)]
        status = MemoryStatus()
        status.length = ctypes.sizeof(status)
        if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
            memory = status.available
        cpus = min(cpus, 61)  # ProcessPoolExecutor limit on Windows.
    return dict(cpus=max(1, cpus), ram_mib=None if memory is None else memory >> 20,
                disk_mib=shutil.disk_usage(root).free >> 20)


def width(kind, capacity):
    ram, disk = COST[kind]
    weight = CPU_WEIGHT.get(kind, 1)
    limits = [max(1, capacity["cpus"] // weight)]
    if capacity["ram_mib"] is not None:
        limits.append(capacity["ram_mib"] // ram)
    if disk:
        limits.append(capacity["disk_mib"] // disk)
    return max(1, min(limits))


def jobs(value):
    if value == "auto":
        return value
    try:
        number = int(value)
    except (ValueError, TypeError):
        number = 0
    if number < 1:
        raise argparse.ArgumentTypeError("jobs must be positive or auto")
    return number


def batch_workers(args, count, kind, root=ROOT, *, default="auto"):
    """Only a number on the command line opts out of sharing."""
    request = getattr(args, "jobs", None)
    if request is None and (value := os.environ.get("MMC_PORT_JOBS", "").strip()):
        try:
            ceiling = jobs(value)
        except argparse.ArgumentTypeError as error:
            raise ValueError(f"MMC_PORT_JOBS: {error}") from error
        if ceiling != "auto":
            count = min(count, ceiling)
        request = "auto"
    request = request or default
    if kind == "client" and request == "auto":
        slots = int(os.environ.get("MMC_CLIENT_SLOTS") or 1) if sys.platform.startswith("linux") else 1
        if not 1 <= slots <= 16:
            raise ValueError("MMC_CLIENT_SLOTS must be between 1 and 16")
        count = min(count, slots)
    return workers(request, count, kind, root)


@contextmanager
def workers(request, count, kind, root=ROOT):
    """Borrow spare CPU slots across checkouts. Never queue the foreground worker."""
    if request != "auto":
        yield min(request, max(1, count))
        return
    capacity = snapshot(root)
    weight = CPU_WEIGHT.get(kind, 1)
    wanted = min(width(kind, capacity), max(1, count))
    with _slots(wanted * weight, capacity["cpus"]) as acquired:
        yield max(1, acquired // weight)


@contextmanager
def _slots(wanted, cpus):
    if not sys.platform.startswith("linux"):
        yield wanted
        return
    import fcntl
    # Locks live only as long as the owner. No coordinator, PID files or stale
    # reservations after a notebook interruption. Explicit widths stay manual.
    directory = Path(tempfile.gettempdir()) / f"mmc-port-{os.getuid()}"
    with ExitStack() as held:
        acquired = 0
        try:
            directory.mkdir(mode=0o700, exist_ok=True)
            if directory.is_symlink() or directory.stat().st_uid != os.getuid():
                raise OSError("unsafe slot directory")
            for index in range(cpus):
                fd = os.open(directory / str(index), os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
                try:
                    fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    os.close(fd)
                    continue
                except OSError:
                    os.close(fd)
                    raise
                held.callback(os.close, fd)
                acquired += 1
                if acquired == wanted:
                    break
        except OSError as error:
            held.close()
            acquired = 0
            print(f"Importer sharing unavailable, using one worker: {error}", file=sys.stderr)
        yield acquired


def run_jobs(items, run, jobs, kind, root=ROOT, *, automatic=False):
    """Return results and peak concurrency. Reassess shared capacity after each completion."""
    if not items:
        return [], 0
    limit = min(jobs, len(items))
    if not automatic:
        with ThreadPoolExecutor(max_workers=limit) as pool:
            return list(pool.map(run, items)), limit
    weight = CPU_WEIGHT.get(kind, 1)
    pending = iter(items)
    results, active = [None] * len(items), {}
    peak = started = 0
    with ThreadPoolExecutor(max_workers=limit) as pool:
        try:
            while started < len(items) or active:
                capacity = snapshot(root)
                target = min(limit, width(kind, capacity))
                while started < len(items) and len(active) < target:
                    lease = ExitStack()
                    acquired = lease.enter_context(_slots(weight, capacity["cpus"]))
                    if acquired < weight and active:
                        lease.close()
                        break
                    # Always make progress, even if all cooperative slots are taken.
                    future = pool.submit(run, next(pending))
                    active[future] = (started, lease)
                    started += 1
                peak = max(peak, len(active))
                for future in wait(active, return_when=FIRST_COMPLETED).done:
                    index, lease = active.pop(future)
                    lease.close()
                    results[index] = future.result()
        finally:
            for _, lease in active.values():
                lease.close()
    return results, peak


def run_on_ports(items, jobs, base, stride, run):
    """Assign one disjoint server/pack port pair per active worker, including later waves."""
    count = min(jobs, len(items))
    if not count:
        return
    if not 1 <= base <= 65534 - (count - 1) * stride:
        raise ValueError("port range exhausted for parallel --jobs")
    if count == 1:
        for item in items:
            run(item, base)
        return
    ports = queue.SimpleQueue()
    for slot in range(count):
        ports.put(base + slot * stride)

    def one(item):
        port = ports.get()
        try:
            run(item, port)
        finally:
            ports.put(port)

    with ThreadPoolExecutor(max_workers=count) as pool:
        list(pool.map(one, items))


LOW_DISK_MIB = 4096


def server_thread_budget(capacity=None):
    cap = snapshot() if capacity is None else capacity
    return 1 if cap["cpus"] <= 2 else 2


def cargo_jobs(capacity=None):
    cap = snapshot() if capacity is None else capacity
    cpus = max(1, cap["cpus"])
    if cap["ram_mib"] is None:
        return cpus
    return max(1, min(cpus, cap["ram_mib"] // 1024))


def stock_batch_size(capacity=None):
    cap = snapshot() if capacity is None else capacity
    if cap["ram_mib"] is not None and cap["ram_mib"] < 4096:
        return 4
    return 6


def profile(root=ROOT):
    cap = snapshot(root)
    return dict(
        **cap,
        low_disk=cap["disk_mib"] < LOW_DISK_MIB,
        auto={kind: width(kind, cap) for kind in COST},
        server_threads=server_thread_budget(cap),
        cargo_jobs=cargo_jobs(cap),
        stock_batch_size=stock_batch_size(cap),
    )


def describe():
    print(json.dumps(profile(), sort_keys=True))
