"""Run the native-biome acceptance matrix on one explicitly built, isolated host.

Use ordinary Cargo and scenario.ps1; no reference mods, graphical clients,
or previous world/cache results are selected by this runner.
"""

import argparse
import hashlib
import json
import platform
import re
import subprocess
import sys
import zipfile
from pathlib import Path


CASES = (
    ("east-first", 12345, True, True),
    ("west-first", 12345, True, False),
    ("even-seed", 12346, True, False),
    ("no-mod", 12345, False, False),
)
SEED_LINE = re.compile(r"^native biome fixture: observed seed=([0-9]+)$", re.MULTILINE)
STOCK_SEED_LINE = re.compile(r"Seed: \[([0-9]+)\]$", re.MULTILINE)
OVERLAP_LINE = "native biome fixture: concurrent selector callbacks observed"
# Current native storage diagnostics. Do not mistake network packet writes
# or socket flush errors for a world storage error.
STORAGE_FAILURE = re.compile(
    r"(?-i:Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
    r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task during shutdown)"
)
MAX_LOG_BYTES = 32 * 1024 * 1024


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def validate_receipt(log: str, seed: int, with_mod: bool, require_overlap: bool) -> None:
    stock = STOCK_SEED_LINE.findall(log)
    if not stock or any(value != str(seed) for value in stock):
        raise ValueError(f"Missing or inconsistent actual world seed receipt for {seed}")
    observed = SEED_LINE.findall(log)
    lines = log.splitlines()
    # A malformed or partial fixture receipt must not qualify or be ignored
    # in a no-mod case, even if some valid receipts are also present.
    seed_lines = [line for line in lines if line.startswith("native biome fixture: observed seed=")]
    if len(seed_lines) != len(observed):
        raise ValueError("Malformed native selector seed receipt")
    overlap = OVERLAP_LINE in lines
    if with_mod:
        if not observed or any(value != str(seed) for value in observed):
            raise ValueError(f"Missing or inconsistent real selector seed receipt for {seed}")
        if require_overlap and not overlap:
            raise ValueError("Fresh target generation did not demonstrate concurrent callbacks")
    elif observed or overlap:
        raise ValueError("The no-mod world unexpectedly ran a native selector")
    # A normal process exit alone does not exclude native save errors.
    if STORAGE_FAILURE.search(log):
        raise ValueError("Native storage failure in scenario receipt")


def create_package(library: Path, package: Path, native_name: str, abi: int) -> str:
    if not library.is_file() or library.is_symlink():
        raise ValueError("Missing regular fixture library")
    expected = digest(library)
    manifest = {"id": "abi_biomes", "version": "0.1.0", "abi": abi}
    with zipfile.ZipFile(package, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("mod.json", json.dumps(manifest, separators=(",", ":")))
        archive.write(library, native_name)
    with zipfile.ZipFile(package) as archive:
        if archive.namelist() != ["mod.json", native_name]:
            raise ValueError("Unexpected synthetic fixture archive members")
        if json.loads(archive.read("mod.json")) != manifest:
            raise ValueError("Fixture archive identity changed")
        with archive.open(native_name) as member:
            if hashlib.file_digest(member, "sha256").hexdigest() != expected:
                raise ValueError("Fixture archive native library changed")
    return digest(package)


def native_names() -> tuple[str, str]:
    arch = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}.get(
        platform.machine().lower()
    )
    if arch is None:
        raise ValueError("Unsupported fixture architecture")
    if sys.platform == "win32":
        return "host_native_biomes_fixture.dll", f"windows-{arch}.dll"
    if sys.platform.startswith("linux"):
        return "libhost_native_biomes_fixture.so", f"linux-{arch}.so"
    raise ValueError("This fixture runner currently supports hosted Linux/Windows")


def native_abi(repo: Path) -> int:
    values = re.findall(
        r"\bABI_VERSION:\s*u32\s*=\s*([0-9]+);", (repo / "api/src/abi.rs").read_text("utf-8")
    )
    if len(values) != 1:
        raise ValueError("Cannot identify the exact native ABI")
    return int(values[0])


def verify_case(
    run: Path, server: Path, server_sha: str, package: Path, package_sha: str,
    seed: int, with_mod: bool, require_overlap: bool,
) -> str:
    if digest(server) != server_sha or digest(package) != package_sha:
        raise ValueError("Selected host or synthetic package hash changed")
    mods = run / "mods"
    staged = sorted(
        item.name for item in mods.iterdir()
        if item.is_file() and item.suffix.lower() in {".mmc", ".jar", ".dll", ".so", ".dylib"}
    )
    if with_mod:
        if staged != ["abi_biomes.mmc"] or digest(mods / staged[0]) != package_sha:
            raise ValueError("The actual run did not use exactly the selected fixture archive")
    elif staged:
        raise ValueError("The no-mod world staged a native package")
    log = run / "scenario.log"
    if not log.is_file() or log.is_symlink() or log.stat().st_size > MAX_LOG_BYTES:
        raise ValueError("Missing or oversized actual scenario receipt")
    validate_receipt(log.read_text("utf-8-sig"), seed, with_mod, require_overlap)
    return digest(log)


def scenario_command(
    repo: Path, server: Path, scenario: Path, run: Path, seed: int, port: int,
    mods: Path | None,
) -> list[str]:
    # scenario.ps1 always joins RunDir against its repository root. Pass a
    # repository-relative run path even when the server and scenario are absolute.
    relative = run.relative_to(repo)
    if len(relative.parts) < 2 or relative.parts[0] != "run":
        raise ValueError("Scenario run must be below the repository run/ directory")
    command = [
        "pwsh", "-NoProfile", "-File", str(repo / "scripts/scenario.ps1"),
        "-Scenario", str(scenario), "-RunDir", str(relative),
        "-Seed", str(seed), "-Port", str(port),
        "-NoCache", "-FailFast", "-Keep", "-Exe", str(server),
    ]
    if mods is not None:
        command += ["-ModsDirectory", str(mods), "-RequiredMmcCount", "1"]
    return command


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--server", required=True, type=Path, help="Exact already-built pack-dev")
    parser.add_argument("--run-name", required=True, help="Fresh isolated name below repo/run/")
    parser.add_argument("--port", type=int, default=31400)
    args = parser.parse_args()
    if not re.fullmatch(r"[a-z][a-z0-9-]{0,79}", args.run_name):
        parser.error("run-name must be a fresh simple lowercase name")
    if not 1024 <= args.port <= 65520:
        parser.error("port leaves insufficient room for isolated case and pack listeners")
    repo = Path(__file__).resolve().parents[1]
    if args.server.is_symlink() or not args.server.is_file():
        parser.error("server must identify a regular already-built executable")
    server = args.server.resolve()
    run_parent = repo / "run"
    if run_parent.is_symlink():
        parser.error("run/ must be repository-owned, not a link")
    run_parent.mkdir(exist_ok=True)
    work = run_parent / args.run_name
    work.mkdir()  # refuse an existing run; never delete unrelated state
    fixture = repo / "tests/fixtures/host-native-biomes/Cargo.toml"
    target = work / "fixture-target"
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "--manifest-path", str(fixture),
         "--target-dir", str(target)],
        cwd=repo, check=True,
    )
    source_name, native_name = native_names()
    mods = work / "selected-mod"
    mods.mkdir()
    package = mods / "abi_biomes.mmc"
    package_sha = create_package(target / "release" / source_name, package, native_name, native_abi(repo))
    server_sha = digest(server)
    print(f"host sha256={server_sha}; fixture sha256={package_sha}", flush=True)
    failures = []
    for index, (case, seed, with_mod, overlap) in enumerate(CASES):
        run = work / case
        if run.exists() or run.is_symlink():
            raise ValueError("Case run already exists")
        scenario = repo / f"tests/scenarios/host-native-biomes-matrix-{case}.txt"
        command = scenario_command(
            repo, server, scenario, run, seed, args.port + 3 * index, mods if with_mod else None
        )
        result = subprocess.run(command, cwd=repo, check=False)
        try:
            if result.returncode != 0:
                raise ValueError(f"scenario exited {result.returncode}")
            log_sha = verify_case(run, server, server_sha, package, package_sha, seed, with_mod, overlap)
            print(f"PASS {case} seed={seed} raw log sha256={log_sha}", flush=True)
        except (OSError, ValueError) as error:
            failures.append(case)
            print(f"FAIL {case}: {error}", flush=True)
    if failures:
        print(f"Native biome matrix failed: {', '.join(failures)}", flush=True)
        return 1
    print("PASS native biome matrix: both orders, even seed, no mod, actual concurrent callbacks", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
