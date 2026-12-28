#!/usr/bin/env python3
"""Fixed #5779 native receipt: verify owned package bytes; export only bounded, normalized evidence."""
from __future__ import annotations

import argparse
from collections import Counter
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import zipfile

BASE = "8323610d9d23c09785c9158e1fc0b8a26805f46f"
REVIEWED = "b349c3d749e5ae50ad2e0c9d34c8924e71cb443b"
ENGINE = "d06740ebd2739f98afb125ea2f076abf1cb89037"
INVENTORY = "d2815cd9519bb913723b6b83b376bd6d50861c7f"
SCENE = "ca42e8a7433dca0306f1a096e0ad2618f12fac6d"
PACKAGE = "sophisticated-storage.mmc"
RUN = "run/storage-empty-memory-receipt"
MAX_RESOURCE = 8 * 1024 * 1024
MAX_LOG = 64 * 1024 * 1024
MAX_BINARY = 512 * 1024 * 1024
MAX_REPORT = 8 * 1024
HEX64 = re.compile(r"[0-9a-f]{64}")
MARKERS = ("SS5779Before", "SS5779After", "SS5779Cold")


def bounded_file(path: Path, limit: int) -> bytes:
    info = path.lstat()
    if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or not 0 < info.st_size <= limit:
        raise ValueError("not a bounded regular file")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) != info.st_size:
        raise ValueError("file length changed")
    return data


def digest_file(path: Path, limit: int = MAX_BINARY, *, single_link: bool = False) -> str:
    # Cargo can hardlink its public target to a dependency artifact. That
    # regular build output is not a separately supplied/staged package.
    def identity(info):
        return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns, info.st_nlink)

    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or not 0 < info.st_size <= limit
            or (single_link and info.st_nlink != 1)):
        raise ValueError("not a bounded regular artifact")
    with path.open("rb") as stream:
        if identity(os.fstat(stream.fileno())) != identity(info):
            raise ValueError("artifact identity changed")
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if identity(os.fstat(stream.fileno())) != identity(info):
            raise ValueError("artifact identity changed")
    if identity(path.lstat()) != identity(info):
        raise ValueError("artifact identity changed")
    return digest


def owned_resources(root: Path) -> dict[str, Path]:
    resources = {}
    counts: Counter[str] = Counter()
    for category in ("assets", "data"):
        folder = root / category
        for path in sorted(folder.rglob("*")):
            info = path.lstat()
            if stat.S_ISDIR(info.st_mode):
                continue
            if not stat.S_ISREG(info.st_mode) or path.suffix != ".json":
                raise ValueError("non-JSON or linked package resource")
            name = path.relative_to(root).as_posix()
            if not re.fullmatch(r"(assets|data)/[a-z0-9_.-]+(?:/[a-z0-9_.-]+)+\.json", name):
                raise ValueError("noncanonical package resource")
            if any(part in (".", "..") for part in name.split("/")):
                raise ValueError("noncanonical package resource")
            resources[name] = path
            counts[category] += 1
    if counts != {"assets": 320, "data": 439}:
        raise ValueError("unexpected owned resource set")
    return resources


def verify_archive(package: Path, library: Path, resources: dict[str, Path]) -> str:
    expected = {"mod.json", "linux-x86_64.so", *resources}
    package_sha = digest_file(package, single_link=True)
    with zipfile.ZipFile(package) as archive:
        members = archive.infolist()
        if len(members) != len(expected) or {entry.filename for entry in members} != expected:
            raise ValueError("unexpected, missing or duplicate package member")
        for entry in members:
            if entry.is_dir() or entry.flag_bits & 1 or stat.S_ISLNK(entry.external_attr >> 16):
                raise ValueError("nonregular package member")
            limit = MAX_BINARY if entry.filename == "linux-x86_64.so" else MAX_RESOURCE
            if not 0 < entry.file_size <= limit:
                raise ValueError("package member exceeds bound")
        manifest = json.loads(archive.read("mod.json"), object_pairs_hook=unique_object)
        if manifest != {"id": "sophisticated-storage", "version": "0.1.0", "abi": 1} or type(manifest["abi"]) is not int:
            raise ValueError("unexpected manifest or dependency")
        with archive.open("linux-x86_64.so") as stream:
            library_sha = hashlib.file_digest(stream, "sha256").hexdigest()
        if library_sha != digest_file(library):
            raise ValueError("packaged library differs from built library")
        for name, path in resources.items():
            with archive.open(name) as stream:
                member_sha = hashlib.file_digest(stream, "sha256").hexdigest()
            if member_sha != digest_file(path, MAX_RESOURCE, single_link=True):
                raise ValueError("resource differs from owned source")
    return package_sha


def normalized_observations(raw: bytes, transcript: bytes, package_sha: str) -> dict:
    """Require runner success receipt tied to the exact raw bytes, package and phases."""
    raw_sha = hashlib.sha256(raw).hexdigest()
    if not HEX64.fullmatch(package_sha):
        raise ValueError("invalid package digest")
    raw_lines = raw.decode("utf-8-sig", errors="strict").splitlines()
    output_lines = transcript.decode("utf-8-sig", errors="strict").splitlines()
    receipt = re.compile(
        r"\[scenario\] packaged-assets-only: 2 complete normal boots, "
        r"0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})"
    )
    matches = [match.group(1).lower() for line in output_lines if (match := receipt.fullmatch(line))]
    if matches != [raw_sha]:
        raise ValueError("missing or mismatched packaged-only runner receipt")
    hashes = [
        (i, match.group(1).lower()) for i, line in enumerate(raw_lines)
        if (match := re.fullmatch(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) sophisticated-storage\.mmc", line))
    ]
    if (sum(line.startswith("[mods] SHA256 ") for line in raw_lines) != 2
            or [digest for _, digest in hashes] != [package_sha, package_sha]):
        raise ValueError("package digest not witnessed on both boots")
    if [line for line in raw_lines if line.startswith("[scenario] packaged-assets-only=")] != [
        "[scenario] packaged-assets-only=1 boot=1", "[scenario] packaged-assets-only=1 boot=2"
    ]:
        raise ValueError("wrong packaged boot sequence")
    if [line for line in raw_lines if line.startswith("[scenario] normal-stop exit-code=")] != [
        "[scenario] normal-stop exit-code=0", "[scenario] normal-stop exit-code=0"
    ]:
        raise ValueError("wrong normal stop sequence")
    # await-cmd polls every 250 ms; repeated successful read-only say queries
    # may occur. Require each cluster wholly in its own phase, not exactly one
    # line. Command echoes and adjacent-prefix lookalikes are not evidence.
    positions = []
    for marker in MARKERS:
        indexes = [
            i for i, line in enumerate(raw_lines)
            if re.search(r"(?:^|\s)\[Server\] " + re.escape(marker) + r"$", line)
        ]
        if not indexes:
            raise ValueError("missing phase witness")
        positions.append((indexes[0], indexes[-1]))
    before, after, cold = positions
    first_boot = raw_lines.index("[scenario] packaged-assets-only=1 boot=1")
    first_stop = raw_lines.index("[scenario] normal-stop exit-code=0")
    second_boot = raw_lines.index("[scenario] packaged-assets-only=1 boot=2")
    second_stop = len(raw_lines) - 1 - raw_lines[::-1].index("[scenario] normal-stop exit-code=0")
    if not (hashes[0][0] < first_boot < before[0] <= before[1] < after[0] <= after[1]
            < first_stop < hashes[1][0] < second_boot < cold[0] <= cold[1] < second_stop):
        raise ValueError("package, phase or cold-boot order changed")
    return {
        "raw_log_sha256": raw_sha,
        "raw_log_bytes": len(raw),
        "packaged_normal_boots": 2,
        "local_asset_jar_admission_or_failure_lines": 0,
        "package_hash_witnesses": 2,
        "phase_markers": list(MARKERS),
    }


def fixed_identity() -> dict:
    return {
        "app_base": BASE,
        "reviewed_head": REVIEWED,
        "engine_gitlink": ENGINE,
        "inventory_blob": INVENTORY,
        "scenario_blob": SCENE,
        "rust": "1.100.0",
        "host_profile": "debug",
        "mod_profile": "pack",
        "json_resource_count": 759,
    }


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON key")
        result[key] = value
    return result


def prepared_identity(data: bytes) -> dict:
    fixed = fixed_identity()
    digests = ("server_sha256", "bot_sha256", "package_sha256", "library_sha256")
    supplied = json.loads(data, object_pairs_hook=unique_object)
    expected = {*fixed, *digests, "stock_build_dependency_sha1", "status"}
    if not isinstance(supplied, dict) or set(supplied) != expected:
        raise ValueError("unexpected prepared report fields")
    if any(supplied[key] != value or type(supplied[key]) is not type(value) for key, value in fixed.items()):
        raise ValueError("prepared source identity changed")
    if supplied["status"] != "prepared-not-run":
        raise ValueError("unexpected prior report state")
    result = dict(fixed)
    for key in digests:
        if not isinstance(supplied[key], str) or not HEX64.fullmatch(supplied[key]):
            raise ValueError("invalid artifact digest")
        result[key] = supplied[key]
    stock_sha = supplied["stock_build_dependency_sha1"]
    if not isinstance(stock_sha, str) or not re.fullmatch(r"[0-9a-f]{40}", stock_sha):
        raise ValueError("invalid stock build dependency digest")
    result["stock_build_dependency_sha1"] = stock_sha
    return result


def write_report(path: Path, report: dict) -> None:
    data = (json.dumps(report, sort_keys=True, indent=2) + "\n").encode("utf-8")
    if len(data) > MAX_REPORT or not stat.S_ISDIR(path.parent.lstat().st_mode):
        raise ValueError("report size or directory invalid")
    # A fresh regular file only. Nothing supplied by the scenario is uploaded.
    with path.open("xb") as stream:
        stream.write(data)


def prepare(source: Path, work: Path, stock_sha: str) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", stock_sha):
        raise ValueError("invalid stock dependency SHA1")
    if sorted(path.name for path in (work / "mods").iterdir()) != [PACKAGE]:
        raise ValueError("unexpected staged package count")
    resources = owned_resources(source / "mods/sophisticated-storage/resources")
    library = source / "target/pack/libsophisticated_storage.so"
    package = work / "mods" / PACKAGE
    package_sha = verify_archive(package, library, resources)
    report = {
        "status": "prepared-not-run",
        **fixed_identity(),
        "stock_build_dependency_sha1": stock_sha,
        "server_sha256": digest_file(source / "engine/target/debug/pack-dev"),
        "bot_sha256": digest_file(source / "engine/target/debug/moddedmc-bot"),
        "package_sha256": package_sha,
        "library_sha256": digest_file(library),
    }
    write_report(work / "prepared.json", report)


def finish(source: Path, work: Path, runner_code: int) -> bool:
    path = work / "report/receipt.json"
    try:
        report = prepared_identity(bounded_file(work / "prepared.json", MAX_REPORT))
    except (OSError, UnicodeError, ValueError):
        # Never echo or republish arbitrary supplied report keys or text.
        report = fixed_identity()
        report["status"] = "failed"
        report["failure"] = "prepared-identity-invalid"
        write_report(path, report)
        print("Storage native receipt: failed")
        return False
    report["runner_exit_code"] = runner_code
    report["status"] = "failed"
    if runner_code != 0:
        report["failure"] = "scenario-runner-nonzero"
    else:
        try:
            # Verify the raw runner receipt, again against exact staged bytes.
            raw = bounded_file(source / RUN / "scenario.log", MAX_LOG)
            transcript = bounded_file(work / "transcript.txt", MAX_LOG)
            artifact_hashes = (
                (source / "engine/target/debug/pack-dev", "server_sha256", False),
                (source / "engine/target/debug/moddedmc-bot", "bot_sha256", False),
                (source / "target/pack/libsophisticated_storage.so", "library_sha256", False),
                (work / "mods" / PACKAGE, "package_sha256", True),
                (source / RUN / "mods" / PACKAGE, "package_sha256", True),
            )
            for artifact, key, staged in artifact_hashes:
                if digest_file(artifact, single_link=staged) != report[key]:
                    raise ValueError("artifact changed")
            report.update(normalized_observations(raw, transcript, report["package_sha256"]))
            report["status"] = "passed"
        except (OSError, UnicodeError, ValueError):
            report["failure"] = "receipt-missing-or-invalid"
    write_report(path, report)
    print("Storage native receipt:", report["status"])
    return report["status"] == "passed"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=("prepare", "finish"))
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--work", required=True, type=Path)
    parser.add_argument("--stock-sha")
    parser.add_argument("--runner-code", type=int)
    args = parser.parse_args()
    if args.stage == "prepare" and args.stock_sha is not None and args.runner_code is None:
        prepare(args.source, args.work, args.stock_sha)
        print("Owned Storage package and build identities verified; not run")
        return 0
    if (args.stage == "finish" and args.runner_code is not None
            and 0 <= args.runner_code <= 255 and args.stock_sha is None):
        return 0 if finish(args.source, args.work, args.runner_code) else 1
    parser.error("wrong arguments for stage")
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
