"""Offline #2513 pregeneration receipt schema and local byte-integrity check.

This accepts independently recorded measurements, not a benchmark command.
It does not establish that the recorded observations occurred or that saved
terrain matches. It never launches a server, installs software or fetches a
reference. Keep the input receipt and selected evidence in one trusted,
private, stopped-run directory.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import sys

MIB = 1024 * 1024
MAX_RECEIPT = 64 * 1024
MAX_ARTIFACT = 2048 * MIB
MAX_REPORT = 128 * MIB
MAX_RADIUS = 10_000
BINARY_ROLES = {
    "native": {"server", "chunky"},
    "java": {"server", "chunky", "fabric_launcher", "java_runtime"},
}
REPORT_ROLES = {"settings", "console", "monitor", "coverage", "saved_manifest"}


def fields(value, names, label):
    if not isinstance(value, dict) or set(value) != set(names):
        raise ValueError(f"{label}: missing or unexpected fields")
    return value


def integer(value, low, high, label):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{label}: integer outside accepted range")
    return value


def literal(value, expected, label):
    if type(value) is not type(expected) or value != expected:
        raise ValueError(f"{label}: expected {expected!r}")


def identifier(value, length, label):
    if not isinstance(value, str) or not re.fullmatch(rf"[0-9a-f]{{{length}}}", value):
        raise ValueError(f"{label}: expected lowercase hex identifier")


def description(value, label):
    if (not isinstance(value, str) or not 0 < len(value) <= 256
            or not value.strip() or any(not c.isprintable() for c in value)):
        raise ValueError(f"{label}: expected bounded printable description")


def unique_fields(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError("duplicate JSON field")
        out[key] = value
    return out


def selection(value):
    fields(value, ("seed", "dimension", "shape", "center", "radius", "pattern",
                   "rate_limit"), "selection")
    integer(value["seed"], -(2**63), 2**63 - 1, "seed")
    literal(value["dimension"], "minecraft:overworld", "dimension")
    literal(value["shape"], "square", "shape")
    literal(value["pattern"], "ring", "pattern")
    literal(value["rate_limit"], 0, "rate_limit")
    radius = integer(value["radius"], 1, MAX_RADIUS, "radius")
    center = value["center"]
    if not isinstance(center, list) or len(center) != 2:
        raise ValueError("center: expected two integer block coordinates")
    # Stay inside the ordinary world limit, including the rounded chunk edges.
    limit = 30_000_000 - radius - 16
    for axis in center:
        integer(axis, -limit, limit, "center")
    # mods/chunky/src/lib.rs Selection::{radius_chunks,total}, square/ring:
    # round the block radius UP to chunks (1000 -> 63 -> 127^2).
    return (2 * ((radius + 15) // 16) + 1) ** 2


def cpu_ids(value, logical):
    if not isinstance(value, list) or not value or len(value) > logical:
        raise ValueError("cpu_ids: expected nonempty logical CPU set")
    for cpu in value:
        integer(cpu, 0, logical - 1, "logical CPU id")
    if value != sorted(set(value)):
        raise ValueError("cpu_ids: expected unique ascending logical CPU set")


def machine(value):
    fields(value, ("cpu", "os", "architecture", "logical_cpus", "physical_cores",
                   "ram_bytes", "cpu_ids", "conditions"), "machine")
    for label in ("cpu", "os", "architecture", "conditions"):
        description(value[label], label)
    logical = integer(value["logical_cpus"], 1, 4096, "logical_cpus")
    integer(value["physical_cores"], 1, logical, "physical_cores")
    integer(value["ram_bytes"], 1, 2**63 - 1, "ram_bytes")
    cpu_ids(value["cpu_ids"], logical)


def checked_file(path, *, directory=False):
    info = path.lstat()
    is_reparse = getattr(info, "st_file_attributes", 0) & getattr(
        stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0)
    predicate = stat.S_ISDIR if directory else stat.S_ISREG
    if is_reparse or not predicate(info.st_mode):
        raise ValueError("expected a plain directory or regular file, not a redirect")
    return info


def stamp(info):
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_ctime_ns)


def relative_path(root, raw):
    if not isinstance(raw, str) or len(raw) > 512:
        raise ValueError("invalid evidence path")
    parts = raw.split("/")
    devices = {"CON", "PRN", "AUX", "NUL",
               *(f"COM{i}" for i in range(1, 10)), *(f"LPT{i}" for i in range(1, 10))}
    if len(parts) > 8 or any(
        not re.fullmatch(r"[a-zA-Z0-9_-][a-zA-Z0-9_.-]*", part)
        or part.endswith(".") or part.split(".")[0].upper() in devices
        for part in parts
    ):
        raise ValueError("evidence path must be a plain relative file")
    path = root
    for part in parts[:-1]:
        path /= part
        checked_file(path, directory=True)
    return path / parts[-1]


def verify_file(root, value, cap, seen, *, prefix_size=0):
    """Verify the whole file; optionally return a bounded prefix from that read."""
    integer(prefix_size, 0, MIB, "evidence prefix size")
    fields(value, ("path", "bytes", "sha256"), "file")
    identifier(value["sha256"], 64, "file SHA-256")
    wanted = integer(value["bytes"], 1, cap, "file bytes")
    path = relative_path(root, value["path"])
    before = checked_file(path)
    # Disallow one physical file standing in for two different evidence roles.
    identity = (before.st_dev, before.st_ino)
    name = value["path"].casefold()
    if name in seen or (before.st_ino and identity in seen):
        raise ValueError("duplicate evidence file")
    seen.add(name)
    if before.st_ino:
        seen.add(identity)
    if before.st_size != wanted:
        raise ValueError("evidence file size mismatch")
    digest = hashlib.sha256()
    total = 0
    prefix = b""
    # Inputs are stopped, trusted local files; no concurrent-writer sandbox.
    with path.open("rb") as source:
        if stamp(os.fstat(source.fileno())) != stamp(before):
            raise ValueError("evidence file changed before hashing")
        while data := source.read(MIB):
            if total == 0:
                prefix = data[:prefix_size]
            total += len(data)
            if total > wanted:
                raise ValueError("evidence file grew while hashing")
            digest.update(data)
        if stamp(os.fstat(source.fileno())) != stamp(before):
            raise ValueError("evidence file changed while hashing")
    if stamp(checked_file(path)) != stamp(before):
        raise ValueError("evidence file changed after hashing")
    if total != wanted or digest.hexdigest() != value["sha256"]:
        raise ValueError("evidence file SHA-256 mismatch")
    return prefix if prefix_size else None


def run_fields(value, role, planned, expected, hardware):
    common = ("game_version", "chunky_version", "observed_selection", "cpu_ids",
              "worker_cap", "fresh_world", "resumed", "clean_stop", "selected_saved_before",
              "completed", "selected_full_after", "generation_ms", "flush_ms",
              "generation_cpu_ms", "generation_peak_rss_bytes", "files")
    build = ("app_commit", "engine_commit", "profile") if role == "native" else (
        "java_version", "fabric_version", "heap_max_bytes")
    fields(value, (*common, *build), role)
    literal(value["game_version"], "26.3", f"{role} game_version")
    version = value["chunky_version"]
    if not isinstance(version, str) or not re.fullmatch(r"[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}", version):
        raise ValueError(f"{role}: expected exact three-component Chunky version")
    if role == "native":
        for label in ("app_commit", "engine_commit"):
            identifier(value[label], 40, label)
        literal(value["profile"], "pack", "native profile")
    else:
        for label in ("java_version", "fabric_version"):
            description(value[label], label)
        integer(value["heap_max_bytes"], 1, 2**63 - 1, "heap_max_bytes")
    selection(value["observed_selection"])
    if value["observed_selection"] != planned:
        raise ValueError(f"{role}: observed selection differs from planned selection")
    cpu_ids(value["cpu_ids"], hardware["logical_cpus"])
    if value["cpu_ids"] != hardware["cpu_ids"]:
        raise ValueError(f"{role}: CPU set differs from paired machine receipt")
    integer(value["worker_cap"], 1, 4096, "worker_cap")
    literal(value["fresh_world"], True, "fresh_world")
    literal(value["resumed"], False, "resumed")
    literal(value["clean_stop"], True, "clean_stop")
    literal(value["selected_saved_before"], 0, "selected_saved_before")
    for label in ("completed", "selected_full_after"):
        literal(value[label], expected, label)
    elapsed = integer(value["generation_ms"], 1, 2**53 - 1, "generation_ms")
    integer(value["flush_ms"], 1, 2**53 - 1, "flush_ms")
    cpu = value["generation_cpu_ms"]
    rss = value["generation_peak_rss_bytes"]
    if cpu is not None:
        integer(cpu, 1, 2**53 - 1, "generation_cpu_ms")
        # Same generation wall window and declared affinity, allowing only
        # millisecond rounding per logical CPU, not a process-lifetime sample.
        if cpu > (elapsed + 1) * len(value["cpu_ids"]):
            raise ValueError("generation CPU time exceeds declared CPU set/window")
    if rss is not None:
        integer(rss, 1, 2**63 - 1, "generation_peak_rss_bytes")
    fields(value["files"], BINARY_ROLES[role] | REPORT_ROLES, f"{role} files")
    return {
        "chunks_per_second": expected * 1000 / elapsed,
        "generation_ms": elapsed,
        "flush_ms": value["flush_ms"],
        "generation_cpu_ms": cpu,
        "generation_cpu_percent_one_logical_cpu": None if cpu is None else cpu * 100 / elapsed,
        "generation_peak_rss_bytes": rss,
        "worker_cap": value["worker_cap"],
    }


def verify(receipt, root):
    if root.resolve(strict=True) != root:
        raise ValueError("noncanonical receipt directory")
    checked_file(root, directory=True)
    fields(receipt, ("schema", "machine", "selection", "native", "java"), "receipt")
    literal(receipt["schema"], 1, "schema")
    hardware = receipt["machine"]
    machine(hardware)
    expected = selection(receipt["selection"])
    rows = {role: run_fields(receipt[role], role, receipt["selection"], expected, hardware)
            for role in BINARY_ROLES}
    if receipt["native"]["chunky_version"] != receipt["java"]["chunky_version"]:
        raise ValueError("Chunky versions differ")
    seen = set()
    for role, binaries in BINARY_ROLES.items():
        for name, item in receipt[role]["files"].items():
            verify_file(root, item, MAX_ARTIFACT if name in binaries else MAX_REPORT, seen)
    complete = all(row["generation_cpu_ms"] is not None
                   and row["generation_peak_rss_bytes"] is not None for row in rows.values())
    return {
        "status": "metadata_and_hashes_match" if complete else "missing_cpu_or_rss",
        "observations": "caller_supplied_not_independently_verified",
        "terrain_parity": "not_checked",
        "expected_selected_chunks": expected,
        "measurements": rows,
        "receipt": receipt,
    }


def load_receipt(path):
    path = path.absolute()
    if path.resolve(strict=True) != path:
        raise ValueError("receipt path is redirected or noncanonical")
    for parent in reversed(path.parents):
        checked_file(parent, directory=True)
    info = checked_file(path)
    if not 0 < info.st_size <= MAX_RECEIPT:
        raise ValueError("invalid receipt size")
    with path.open("rb") as source:
        if stamp(os.fstat(source.fileno())) != stamp(info):
            raise ValueError("receipt changed before reading")
        data = source.read(MAX_RECEIPT + 1)
        if stamp(os.fstat(source.fileno())) != stamp(info):
            raise ValueError("receipt changed while reading")
    if len(data) != info.st_size or stamp(checked_file(path)) != stamp(info):
        raise ValueError("receipt changed while reading")
    return json.loads(data.decode("utf-8"), object_pairs_hook=unique_fields)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path, help="JSON in the trusted private receipt directory")
    args = parser.parse_args()
    try:
        result = verify(load_receipt(args.receipt), args.receipt.absolute().parent)
    except (OSError, ValueError, RuntimeError) as exc:
        print(f"Receipt refused: {exc}", file=sys.stderr)
        return 2
    print(json.dumps(result, indent=2, allow_nan=False))
    return 0 if result["status"] == "metadata_and_hashes_match" else 2


if __name__ == "__main__":
    raise SystemExit(main())
