"""Offline #2677 cross-architecture receipt binder, not a world comparator.

Verify local bytes and declared metadata from a trusted private stopped-run
directory. Never execute an artifact, read a world, fetch or build anything.
"""
import argparse
import json
import os
from pathlib import Path
import struct
import sys

from pregen_receipt import (
    MAX_ARTIFACT, MAX_REPORT, checked_file, description, fields, identifier,
    integer, literal, load_receipt, unique_fields, verify_file,
)

MACHINES = {"x86_64": 62, "aarch64": 183}
MAX_CHUNKS = 256
MAX_CHUNK_REPORT = 128 * 1024
CHUNK_COORD_LIMIT = 1_874_999
FORMAT = "overworld-dense-block-biome-26.3-v1"
SHARED_FILES = {"app_lock", "engine_lock", "build_recipe", "generation_inputs"}
REPORT_FILES = {"build_log", "runtime_log", "coverage", "canonical_terrain"}


def chunks(value):
    if not isinstance(value, list) or not 1 <= len(value) <= MAX_CHUNKS:
        raise ValueError("chunks: expected a bounded nonempty chunk list")
    for coordinate in value:
        if not isinstance(coordinate, list) or len(coordinate) != 2:
            raise ValueError("chunk coordinate: expected [x, z]")
        for axis in coordinate:
            integer(axis, -CHUNK_COORD_LIMIT, CHUNK_COORD_LIMIT, "chunk coordinate")
    if value != sorted(value) or len({tuple(c) for c in value}) != len(value):
        raise ValueError("chunks: expected sorted distinct coordinates")


def selection(value):
    fields(value, {"seed", "dimension", "chunks"}, "selection")
    integer(value["seed"], -(2**63), 2**63 - 1, "seed")
    literal(value["dimension"], "minecraft:overworld", "dimension")
    chunks(value["chunks"])


def arguments(value, label, *, sorted_unique=False):
    if not isinstance(value, list) or len(value) > 128:
        raise ValueError(f"{label}: expected bounded argument list")
    for item in value:
        description(item, label)
    if sorted_unique and value != sorted(set(value)):
        raise ValueError(f"{label}: expected sorted distinct entries")


def build(value):
    fields(value, {"app_commit", "engine_commit", "rustc_version", "rustc_commit",
                   "profile", "features", "rustflags", "target_cpu"}, "build")
    for label in ("app_commit", "engine_commit", "rustc_commit"):
        identifier(value[label], 40, label)
    for label in ("rustc_version", "profile"):
        description(value[label], label)
    arguments(value["features"], "features", sorted_unique=True)
    arguments(value["rustflags"], "rustflags")
    literal(value["target_cpu"], "generic", "target_cpu")
    if any(key in " ".join(value["rustflags"]) for key in ("target-cpu", "target-feature", "--target")):
        raise ValueError("rustflags: architecture-specific overrides are outside this receipt")


def elf_header(header, architecture):
    # Header identity only, not a loader or an executable-validity check.
    if (len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<H", header, 16)[0] not in (2, 3)
            or struct.unpack_from("<H", header, 18)[0] != MACHINES[architecture]
            or struct.unpack_from("<I", header, 20)[0] != 1
            or struct.unpack_from("<H", header, 52)[0] != 64):
        raise ValueError(f"{architecture}: expected matching little-endian ELF64 executable/PIE header")


def run(value, architecture, planned):
    fields(value, {"target", "observed_host_architecture", "game_version", "build", "observed_selection",
                   "fresh_world", "resumed", "selected_saved_before", "clean_stop", "full_chunks",
                   "files"}, architecture)
    literal(value["target"], f"{architecture}-unknown-linux-gnu", "target")
    literal(value["observed_host_architecture"], architecture, "observed host architecture")
    literal(value["game_version"], "26.3", "game version")
    build(value["build"])
    selection(value["observed_selection"])
    if value["observed_selection"] != planned:
        raise ValueError(f"{architecture}: observed selection differs")
    literal(value["fresh_world"], True, "fresh_world")
    literal(value["resumed"], False, "resumed")
    literal(value["selected_saved_before"], 0, "selected_saved_before")
    literal(value["clean_stop"], True, "clean_stop")
    chunks(value["full_chunks"])
    if value["full_chunks"] != planned["chunks"]:
        raise ValueError(f"{architecture}: Full chunk coverage differs")
    fields(value["files"], {"server"} | SHARED_FILES | REPORT_FILES, "files")


def canonical_report(raw, planned):
    report = json.loads(raw.decode("utf-8"), object_pairs_hook=unique_fields)
    fields(report, {"schema", "format", "selection", "chunks"}, "canonical terrain report")
    literal(report["schema"], 1, "canonical report schema")
    literal(report["format"], FORMAT, "canonical report format")
    selection(report["selection"])
    if report["selection"] != planned:
        raise ValueError("canonical report selection differs")
    rows = report["chunks"]
    if not isinstance(rows, list) or len(rows) != len(planned["chunks"]):
        raise ValueError("canonical report chunk coverage differs")
    digests = []
    for row, coord in zip(rows, planned["chunks"]):
        fields(row, {"chunk", "status", "blocks_sha256", "biomes_sha256"}, "canonical chunk")
        chunks([row["chunk"]])
        if row["chunk"] != coord:
            raise ValueError("canonical report chunk order/coverage differs")
        literal(row["status"], "Full", "canonical chunk status")
        for name in ("blocks_sha256", "biomes_sha256"):
            identifier(row[name], 64, name)
        digests.append((row["blocks_sha256"], row["biomes_sha256"]))
    return digests


def verify(receipt, root):
    if root.resolve(strict=True) != root:
        raise ValueError("noncanonical receipt directory")
    checked_file(root, directory=True)
    fields(receipt, {"schema", "selection"} | set(MACHINES), "receipt")
    literal(receipt["schema"], 1, "schema")
    planned = receipt["selection"]
    selection(planned)
    for architecture in MACHINES:
        run(receipt[architecture], architecture, planned)
    x86, arm = receipt["x86_64"], receipt["aarch64"]
    if x86["build"] != arm["build"]:
        raise ValueError("paired build metadata differs")
    for name in sorted(SHARED_FILES):
        # Each side's independently retained identical input bytes must match.
        a, b = (row["files"][name] for row in (x86, arm))
        fields(a, {"path", "bytes", "sha256"}, name)
        fields(b, {"path", "bytes", "sha256"}, name)
        if a["sha256"] != b["sha256"] or a["bytes"] != b["bytes"]:
            raise ValueError(f"paired {name} bytes differ")
    seen = set()
    reports = {}
    for architecture in MACHINES:
        for name, item in receipt[architecture]["files"].items():
            if name == "server":
                header = verify_file(root, item, MAX_ARTIFACT, seen, prefix_size=64)
                elf_header(header, architecture)
            elif name == "canonical_terrain":
                raw = verify_file(root, item, MAX_CHUNK_REPORT, seen, prefix_size=MAX_CHUNK_REPORT)
                reports[architecture] = canonical_report(raw, planned)
            else:
                verify_file(root, item, MAX_REPORT, seen)
    differences = []
    left, right = reports["x86_64"], reports["aarch64"]
    for coordinate, a, b in zip(planned["chunks"], left, right):
        if a != b:
            differences.append({
                "chunk": coordinate,
                "blocks_differ": a[0] != b[0],
                "biomes_differ": a[1] != b[1],
            })
    return {
        "status": "submitted_digests_differ" if differences else "submitted_digests_match",
        "file_identity": "local_size_sha256_and_elf_header_checked",
        "observations": "caller_supplied_not_independently_verified",
        "terrain_parity": "not_independently_verified",
        "canonical_format": FORMAT,
        "compared_chunks": len(planned["chunks"]),
        "differences": differences,
        "receipt": receipt,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("receipt", type=Path, help="JSON in the trusted private receipt directory")
    args = parser.parse_args()
    try:
        result = verify(load_receipt(args.receipt), args.receipt.absolute().parent)
    except (OSError, ValueError, RuntimeError) as exc:
        print(f"Receipt refused: {exc}", file=sys.stderr)
        return 2
    try:
        print(json.dumps(result, indent=2, allow_nan=False), flush=True)
    except BrokenPipeError:
        # The consumer did not receive the receipt. Discard any pending stdout
        # buffer at interpreter shutdown rather than returning mismatch/120.
        with open(os.devnull, "w", encoding="utf-8") as sink:
            os.dup2(sink.fileno(), sys.stdout.fileno())
        return 2
    return 0 if result["status"] == "submitted_digests_match" else 1


if __name__ == "__main__":
    raise SystemExit(main())
