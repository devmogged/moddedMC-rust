#!/usr/bin/env python3
"""Zero-PowerShell native Python runner for tests/scenarios/*.txt."""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import dataclasses
import hashlib
import math
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import threading
import time

ROOT = Path(__file__).resolve().parent.parent
VALID_CRASH_BOUNDARIES = frozenset({
    "host_before_durable_commit", "host_after_durable_commit",
    "player_before_save_replace", "host_before_checkpoint_retirement",
    "host_before_drop_entity_persist", "host_after_drop_entity_persist",
    "host_after_drop_retirement", "host_before_transfer_commit",
    "host_after_transfer_commit", "host_before_archive_bucket_commit",
    "host_after_archive_bucket_commit", "host_before_transfer_retirement",
    "host_after_passenger_dismount_source",
})
READY_RE = re.compile(r"Started server; took|Done \(")
WAIT_ARG_RE = re.compile(r"^([0-9]+(?:\.[0-9]+)?)\s+(.+)$")
PROBE_COUNT_RE = re.compile(r"Test passed[.,]\s*count:\s*(\d+)", re.IGNORECASE)
PROBE_PASS_RE = re.compile(r"Test passed", re.IGNORECASE)
PROBE_FAIL_RE = re.compile(r"Test failed", re.IGNORECASE)
BOT_EXPECT_RE = re.compile(r"^expect(?:\s|$)")
BOOT_PACKAGE_RE = re.compile(r"moddedmc: loaded \S+ \S+ from (.+)$", re.IGNORECASE)
BOOT_COUNT_RE = re.compile(r"moddedmc: loaded (\d+) mods in ", re.IGNORECASE)
REGISTRATION_FAILURE_RE = re.compile(r"moddedmc: \S+(?:: registration failed| failed to register)", re.IGNORECASE)
NORMAL_VERBS = frozenset({
    "mods", "start", "cmd", "botstart", "botselect", "bot", "wait", "probe",
    "expect", "expect-all", "await", "await-all", "await-cmd", "reject", "reject-log", "stop",
})


_PORT_LOCK = threading.Lock()
_CLAIMED_PORTS: set[int] = set()


def find_free_port_pair() -> int:
    with _PORT_LOCK:
        for _ in range(200):
            with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s1:
                s1.bind(("127.0.0.1", 0))
                p1 = int(s1.getsockname()[1])
                if p1 in _CLAIMED_PORTS or (p1 + 1) in _CLAIMED_PORTS or p1 >= 65534:
                    continue
                try:
                    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s2:
                        s2.bind(("127.0.0.1", p1 + 1))
                except OSError:
                    continue
                _CLAIMED_PORTS.add(p1)
                _CLAIMED_PORTS.add(p1 + 1)
                return p1
    raise RuntimeError("Could not allocate free (port, port+1) pair")


def claim_explicit_port_pair(port: int) -> int:
    if type(port) is not int or not 1024 <= port <= 65534:
        raise ValueError("expected a valid server/resource-pack port pair")
    with _PORT_LOCK:
        if {port, port + 1} & _CLAIMED_PORTS:
            raise ValueError(f"port pair already claimed: {port}")
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as first, socket.socket(socket.AF_INET, socket.SOCK_STREAM) as second:
            first.bind(("127.0.0.1", port))
            second.bind(("127.0.0.1", port + 1))
        _CLAIMED_PORTS.update((port, port + 1))
    return port


def release_port_pair(port: int) -> None:
    with _PORT_LOCK:
        _CLAIMED_PORTS.discard(port)
        _CLAIMED_PORTS.discard(port + 1)


def read_normal_scenario(path: Path) -> tuple[list[str], dict[str, str | int]]:
    """Admit only ordinary closed-world fixtures. Other forms use scenario.ps1."""
    lines, authored = [], {}
    in_header, booted, first_boot = True, False, False
    for raw in path.read_text(encoding="utf-8-sig").splitlines():
        line = raw.strip()
        if not line:
            continue
        if line.startswith("#"):
            match = re.search(r"\s-Seed\s+(-?\d+)\b", raw, re.IGNORECASE)
            if match and "seed" not in authored:
                authored["seed"] = match[1]
            if in_header:
                for flag, key in (("ViewDistance", "view_distance"), ("SimulationDistance", "simulation_distance")):
                    match = re.search(rf"\s-{flag}\s+(\d+)\b", raw, re.IGNORECASE)
                    if match:
                        authored[key] = int(match[1])
            continue
        in_header = False
        parts = line.split(None, 1)
        verb, arg = parts[0], parts[1] if len(parts) == 2 else ""
        if verb not in NORMAL_VERBS:
            raise ValueError(f"unsupported fast scenario verb: {verb}; use scenario.ps1")
        if verb == "mods":
            if first_boot or not arg or any(Path(x.replace("\\", "/")).suffix.lower() != ".mmc" for x in arg.split()):
                raise ValueError("fast scenarios require ordinary .mmc declarations before boot")
        elif verb == "start":
            if booted or arg not in ("", "frozen"):
                raise ValueError("unsupported fast boot sequence; use scenario.ps1")
            booted, first_boot = True, True
        elif verb == "stop":
            if not booted or arg:
                raise ValueError("unsupported fast stop sequence; use scenario.ps1")
            booted = False
        elif not booted and verb not in {"expect", "expect-all", "reject", "reject-log"}:
            raise ValueError("fast scenario operation outside a running server; use scenario.ps1")
        if verb in {"expect", "expect-all", "await", "await-all", "await-cmd", "reject", "reject-log"}:
            parse_assertion(verb, arg)
        elif verb == "probe":
            probe_parts = arg.split(None, 1)
            if len(probe_parts) != 2 or not re.fullmatch(r"[\w-]+", probe_parts[0]):
                raise ValueError("probe requires a name and read-only query")
        elif verb == "wait":
            seconds = float(arg)
            if not math.isfinite(seconds) or seconds < 0:
                raise ValueError("invalid scenario wait")
        elif verb in {"cmd", "bot", "botstart", "botselect"} and not arg:
            raise ValueError(f"{verb} needs an argument")
        lines.append(line)
    if not first_boot or booted:
        raise ValueError("fast scenarios require at least one explicit normal start and stop")
    return lines, authored


def parse_assertion(verb: str, arg: str):
    waiting = verb in ("await", "await-all", "await-cmd")
    seconds, probe_cmd, pattern = 5.0, None, arg
    if waiting:
        match = WAIT_ARG_RE.match(pattern)
        if match:
            seconds, pattern = float(match[1]), match[2]
        if not math.isfinite(seconds) or seconds <= 0:
            raise ValueError("invalid assertion deadline")
        if verb == "await-cmd":
            parts = pattern.split(" && ", 1)
            if len(parts) != 2 or not all(part.strip() for part in parts):
                raise ValueError("await-cmd requires pattern && query")
            pattern, probe_cmd = parts
    patterns = pattern.split(" && ") if verb in ("expect-all", "await-all") else [pattern]
    if not all(item.strip() for item in patterns):
        raise ValueError("empty console assertion")
    try:
        compiled = [_compile_rx(item) for item in patterns]
    except re.error as exc:
        raise ValueError("unsupported Python assertion; use scenario.ps1") from exc
    return waiting, seconds, probe_cmd, patterns, compiled


def explicit_asset_mode(env) -> bool:
    # The ordinary runner uses implicit main-checkout JAR discovery for empty values.
    value = env.get("MODDEDMC_ASSET_JARS", "")
    mode = env.get("MODDEDMC_PACKAGED_ASSETS_ONLY", "")
    if mode == "1":
        return value == os.pathsep
    if mode not in ("", "0") or not value:
        return False
    paths = [Path(name) for name in value.split(os.pathsep) if name]
    return bool(paths) and len(paths) == len(value.split(os.pathsep)) and all(
        p.is_absolute() and p.suffix.lower() == ".jar" and p.is_file() for p in paths)


def no_symlink_path(path: Path) -> Path:
    path = Path(os.path.abspath(path))
    if any(p.is_symlink() for p in (path, *path.parents)):
        raise ValueError(f"symlink path is not admitted: {path}")
    return path


@dataclasses.dataclass(frozen=True)
class RunClaim:
    path: Path
    marker: Path
    token: str

    def verify(self) -> None:
        if (no_symlink_path(self.path) != self.path or self.marker.is_symlink()
                or self.marker.read_text(encoding="ascii") != self.token):
            raise ValueError("scenario run directory ownership changed")

    def release(self, *, remove: bool = False) -> None:
        self.verify()
        if remove:
            # Move the claimed directory before deleting it; another caller can
            # never acquire this same path while its previous world is being removed.
            disposal = self.path.with_name(self.path.name + ".fast-dispose-" + self.token)
            if disposal.exists() or disposal.is_symlink():
                raise ValueError("scenario disposal path is already in use")
            self.path.rename(disposal)
            shutil.rmtree(disposal)
        else:
            self.marker.unlink()


def claim_run_directory(override: Path | None, stem: str) -> RunClaim:
    if override is None:
        path = no_symlink_path(Path(tempfile.gettempdir()).resolve(strict=True))
        path = Path(tempfile.mkdtemp(prefix=f"mmc-fast-{stem}-", dir=path))
    else:
        path = no_symlink_path(override)
        path.mkdir(parents=True, exist_ok=True)
    path = no_symlink_path(path)
    if not path.is_dir():
        raise ValueError("scenario run directory must be a regular directory")
    marker = path / ".fast-scenario-owner"
    token = os.urandom(16).hex()
    # An existing empty TemporaryDirectory is permitted, but concurrent ownership is not.
    with marker.open("x", encoding="ascii") as f:
        f.write(token)
    claim = RunClaim(path, marker, token)
    if any(p.name != marker.name for p in path.iterdir()):
        claim.release()
        raise ValueError("fast scenario run directory must be fresh and empty")
    return claim


def selected_packages(lines: list[str], mods_dir: Path | None, mods: list[Path] | None = None) -> list[Path]:
    """Select the entire explicit kit, even if the fixture never declares mods."""
    selected: dict[str, Path] = {}
    if mods_dir is not None:
        root = no_symlink_path(mods_dir)
        if not root.is_dir():
            raise ValueError(f"selected kit directory is missing: {root}")
        for member in sorted(root.iterdir()):
            if member.suffix.lower() == ".mmc":
                member = no_symlink_path(member)
                if not member.is_file():
                    raise ValueError(f"invalid .mmc package: {member}")
                selected[member.name] = member
        if not selected:
            raise ValueError(f"No .mmc archives in {root}")
    for source in mods or []:
        source = no_symlink_path(source)
        if source.suffix.lower() != ".mmc" or not source.is_file():
            raise ValueError("fast scenario accepts only existing .mmc package files")
        if mods_dir is not None:
            if selected.get(source.name) != source:
                raise ValueError(f"additional package is outside selected kit: {source}")
        elif source.name in selected and selected[source.name] != source:
            raise ValueError(f"duplicate package name: {source.name}")
        else:
            selected[source.name] = source
    for line in lines:
        parts = line.split(None, 1)
        if parts[0] != "mods":
            continue
        for name in parts[1].split():
            rel = Path(name.replace("\\", "/"))
            if mods_dir is not None:
                if rel.name not in selected:
                    raise ValueError(f"scenario package not in selected kit: {name}; use scenario.ps1")
                continue
            source = no_symlink_path(rel if rel.is_absolute() else ROOT / rel)
            if source.suffix.lower() != ".mmc" or not source.is_file():
                raise ValueError(f"scenario package not found: {name}")
            if source.name in selected and selected[source.name] != source:
                raise ValueError(f"duplicate package name: {source.name}")
            selected[source.name] = source
    return [selected[name] for name in sorted(selected)]


def staged_packages(directory: Path) -> list[Path]:
    if directory.is_symlink():
        raise RuntimeError("staged package directory is a symlink")
    if not directory.is_dir():
        return []
    result = []
    for p in sorted(directory.iterdir()):
        if p.suffix.lower() == ".mmc":
            if p.is_symlink() or not p.is_file():
                raise RuntimeError(f"invalid staged package: {p}")
            result.append(p)
        elif p.is_file() or p.is_symlink():
            raise RuntimeError(f"unexpected staged package input: {p}")
    return result


def package_digests(archives: list[Path]) -> dict[str, str]:
    result = {}
    for path in archives:
        with path.open("rb") as f:
            result[path.name] = hashlib.file_digest(f, "sha256").hexdigest().upper()
    return result


def resolve_settings(authored, seed, default_seed, view_distance, simulation_distance, default_simulation_distance, max_players):
    # scenario.ps1 precedence: explicit flags, authored header/seed, then trial defaults.
    seed = seed if seed is not None else authored.get("seed", default_seed)
    if seed is not None:
        seed = str(seed)
        if not re.fullmatch(r"-?\d+", seed) or not -(1 << 63) <= int(seed) < (1 << 63):
            raise ValueError("seed must be a signed 64-bit integer")
    view_distance = view_distance if view_distance is not None else authored.get("view_distance", 4)
    simulation_distance = simulation_distance if simulation_distance is not None else authored.get("simulation_distance", default_simulation_distance)
    if type(view_distance) is not int or not 3 <= view_distance <= 32:
        raise ValueError("invalid view distance")
    if simulation_distance is not None and (type(simulation_distance) is not int or not 3 <= simulation_distance <= 32):
        raise ValueError("invalid simulation distance")
    if max_players is not None and (type(max_players) is not int or not 1 <= max_players <= 1024):
        raise ValueError("invalid max players")
    return seed, view_distance, simulation_distance


def missing_bot_expects(expected: list[str], lines: list[str]) -> list[str]:
    pending = expected.copy()
    prefix = "[bot] did: "
    for line in lines:
        if line.startswith(prefix):
            command = line[len(prefix):]
            if command in pending:
                pending.remove(command)
    return pending


def assert_loaded_packages(archives: list[Path], lines: list[str], required: int) -> str:
    pending = {archive.name for archive in archives if archive.suffix.lower() == ".mmc"}
    if len(pending) != required:
        raise RuntimeError(f"Expected {required} staged .mmc packages, found {len(pending)}")
    summary = None
    for line in lines:
        match = BOOT_PACKAGE_RE.search(line)
        if match:
            name = match[1].replace("\\", "/").rsplit("/", 1)[-1]
            if name not in pending:
                raise RuntimeError(f"Unexpected or repeated package: {name}")
            pending.remove(name)
        elif match := BOOT_COUNT_RE.search(line):
            if summary is not None or int(match[1]) != required:
                raise RuntimeError(f"Expected {required} loaded mods this boot; observed: {line}")
            summary = line
    if summary is None:
        raise RuntimeError("No package load summary this boot")
    if pending:
        raise RuntimeError("Missing packages: " + ", ".join(sorted(pending)))
    return summary


def stop_process(proc: subprocess.Popen[str], timeout_s: float, *, normal: bool) -> int:
    """Cleanup cannot substitute for an explicit successful normal-stop receipt."""
    was_live = proc.poll() is None
    sent = False
    if was_live:
        try:
            if proc.stdin:
                proc.stdin.write("stop\n")
                proc.stdin.flush()
                sent = True
        except OSError:
            pass
    timed_out = False
    try:
        rc = proc.wait(timeout=timeout_s)
    except subprocess.TimeoutExpired:
        timed_out = True
        proc.kill()
        rc = proc.wait(timeout=5)
    if normal and (not was_live or not sent or timed_out or rc != 0):
        if timed_out:
            raise RuntimeError("server did not stop normally before timeout")
        raise RuntimeError(f"server did not stop normally (exit {rc})")
    return rc


def resolve_binary(name: str, explicit: str | None = None) -> Path:
    if explicit:
        p = Path(explicit)
        return p if p.is_absolute() else (ROOT / p)
    ext = ".exe" if os.name == "nt" else ""
    bases = [Path(os.environ["CARGO_TARGET_DIR"])] if os.environ.get("CARGO_TARGET_DIR") else []
    bases.extend([ROOT / "engine" / "target", ROOT / "target"])
    for base in bases:
        for prof in ("pack", "release", "debug"):
            cand = base / prof / f"{name}{ext}"
            if cand.is_file():
                return cand
    raise FileNotFoundError(f"Could not find {name}{ext} in target dirs")


def write_pumpkin_toml(
    run_dir: Path, port: int, seed: str | None = None, view_distance: int = 4,
    simulation_distance: int | None = None, max_players: int | None = None,
    compression: bool = False,
) -> Path:
    cfg = run_dir / "pumpkin.toml"
    if not cfg.exists():
        seed_line = f'seed = "{seed}"\n' if seed is not None else ""
        sim_line = f"\nsimulation_distance = {simulation_distance}" if simulation_distance is not None else ""
        max_line = f"\nmax_players = {max_players}" if max_players is not None else ""
        comp_str = "true" if compression else "false"
        cfg.write_text(
            f"{seed_line}allow_flight = true\n\n[telemetry]\nenabled = false\n\n"
            f'[networking.java]\naddress = "127.0.0.1:{port}"\nonline_mode = false\n'
            f"encryption = false\nview_distance = {view_distance}{sim_line}{max_line}\n\n"
            f"[networking.java.compression]\nenabled = {comp_str}\n\n"
            "[networking.bedrock]\nenabled = false\nonline_mode = false\n\n"
            "[networking.bedrock.authentication]\nenabled = false\n\n"
            '[plugins]\nallowed_permissions = ["fs.read.data", "fs.write.data"]\n',
            encoding="utf-8",
        )
    else:
        text = cfg.read_text(encoding="utf-8")
        java_re = re.compile(r'(?ms)(^\[networking\.java\][ \t\r]*$.*?^address\s*=\s*")[^"]*(")')
        if not java_re.search(text):
            raise RuntimeError(f"{cfg} has no [networking.java] address")
        text = java_re.sub(rf"\g<1>127.0.0.1:{port}\g<2>", text, count=1)
        if compression:
            comp_re = re.compile(r"(?m)(^\[networking\.java\.compression\][ \t]*\r?\n[^\[]*?^enabled[ \t]*=[ \t]*)false\b")
            text = comp_re.sub(r"\g<1>true", text, count=1)
        cfg.write_text(text, encoding="utf-8")
    return cfg


class LineStream:
    def __init__(self) -> None:
        self._cond = threading.Condition()
        self._lines: list[str] = []

    def append(self, line: str) -> None:
        with self._cond:
            self._lines.append(line)
            self._cond.notify_all()

    def count(self) -> int:
        with self._cond:
            return len(self._lines)

    def slice_from(self, cursor: int) -> list[str]:
        with self._cond:
            return self._lines[cursor:]

    def wait_for_update(self, known_count: int, timeout: float) -> int:
        if timeout <= 0:
            return self.count()
        with self._cond:
            if len(self._lines) > known_count:
                return len(self._lines)
            self._cond.wait(timeout=timeout)
            return len(self._lines)


def _pump_stream(stream, sink: LineStream) -> None:
    try:
        for raw in iter(stream.readline, ""):
            if not raw:
                break
            sink.append(raw.rstrip("\r\n"))
    finally:
        try:
            stream.close()
        except OSError:
            pass


@dataclasses.dataclass
class ScenarioResult:
    scenario: str
    passed: bool
    elapsed_s: float
    failures: list[str]
    log_path: str | None = None


def _compile_rx(pattern: str) -> re.Pattern[str]:
    return re.compile(pattern, re.IGNORECASE)


def _stage_mods(run_dir: Path, mods: list[Path]) -> None:
    mods_dir = run_dir / "mods"
    mods_dir.mkdir(parents=True, exist_ok=True)
    for mod_path in mods:
        dst = mods_dir / mod_path.name
        if dst.exists() or dst.is_symlink():
            dst.unlink()
        # The immutable source kit must never share writable inodes with a live world.
        shutil.copy2(mod_path, dst)


def run_scenario(
    scenario_path: Path, *, server_exe: Path, bot_exe: Path,
    mods: list[Path] | None = None, mods_dir: Path | None = None, port: int | None = None, run_dir_override: Path | None = None,
    seed: str | None = None, view_distance: int | None = None,
    simulation_distance: int | None = None, max_players: int | None = None,
    default_seed: str | None = None, default_simulation_distance: int | None = None,
    required_mmc_count: int | None = None, compression: bool = False,
    keep_run_dir: bool = False, fail_fast: bool = False, quiet: bool = False,
    probe_interval_s: float = 0.25,
) -> ScenarioResult:
    t0 = time.monotonic()
    actual_port = None
    try:
        lines, authored = read_normal_scenario(scenario_path)
        seed, view_distance, simulation_distance = resolve_settings(
            authored, seed, default_seed, view_distance, simulation_distance, default_simulation_distance, max_players)
        if required_mmc_count is not None and (type(required_mmc_count) is not int or not 1 <= required_mmc_count <= 65535):
            raise ValueError("invalid required .mmc count")
        sources = selected_packages(lines, mods_dir, mods)
        if required_mmc_count is not None and len(sources) != required_mmc_count:
            raise ValueError(f"Expected {required_mmc_count} selected .mmc packages, found {len(sources)}")
        if sources and not explicit_asset_mode(os.environ):
            raise ValueError("explicit local asset mode required; use scenario.ps1 for implicit asset discovery")
        package_hashes = package_digests(sources)
        actual_port = find_free_port_pair() if port is None else claim_explicit_port_pair(port)
        claim = claim_run_directory(run_dir_override, scenario_path.stem)
        run_dir = claim.path
    except (OSError, ValueError, RuntimeError) as exc:
        if actual_port is not None:
            release_port_pair(actual_port)
        return ScenarioResult(str(scenario_path), False, time.monotonic() - t0, [str(exc)])
    stream = LineStream()
    cursor = 0
    failures: list[str] = []
    server_proc: subprocess.Popen[str] | None = None
    bots: dict[str, subprocess.Popen[str]] = {}
    current_bot: subprocess.Popen[str] | None = None
    bot_expects: list[str] = []
    reader_threads: dict[subprocess.Popen[str], list[threading.Thread]] = {}

    def emit(msg: str) -> None:
        if not quiet:
            print(msg, flush=True)

    def attach(proc: subprocess.Popen[str]) -> None:
        for pipe in (proc.stdout, proc.stderr):
            if pipe is not None:
                th = threading.Thread(target=_pump_stream, args=(pipe, stream), daemon=True)
                th.start()
                reader_threads.setdefault(proc, []).append(th)

    def drain_process(proc: subprocess.Popen[str]) -> None:
        for th in reader_threads.pop(proc, []):
            th.join(timeout=5)
            if th.is_alive():
                failures.append("process output did not drain after exit")

    def start_server(crash_boundary: str = "", during_recovery: bool = False, frozen: bool = False) -> None:
        nonlocal server_proc, cursor
        archives = staged_packages(run_dir / "mods")
        expected = len(package_hashes)
        current_hashes = package_digests(archives)
        if current_hashes != package_hashes:
            raise RuntimeError("staged package set or bytes differ from selected kit")
        for name, digest in current_hashes.items():
            receipt = f"[mods] SHA256 {digest} {name}"
            stream.append(receipt)
            emit(receipt)
        env = os.environ.copy()
        if frozen:
            env["MODDEDMC_HARNESS_START_FROZEN"] = "1"
        else:
            env.pop("MODDEDMC_HARNESS_START_FROZEN", None)
        if crash_boundary:
            env["MODDEDMC_CRASH_AT"] = crash_boundary
        else:
            env.pop("MODDEDMC_CRASH_AT", None)
        first = stream.count()
        cursor = first
        server_proc = subprocess.Popen(
            [str(server_exe)], cwd=str(run_dir), stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            text=True, encoding="utf-8", errors="replace", bufsize=1, env=env,
        )
        attach(server_proc)
        if during_recovery:
            return
        deadline = time.monotonic() + 600.0
        scanned = first
        while time.monotonic() < deadline:
            lines = stream.slice_from(scanned)
            if lines:
                for line in lines:
                    if READY_RE.search(line):
                        if server_proc.poll() is not None:
                            raise RuntimeError("server exited during boot")
                        if expected:
                            summary = assert_loaded_packages(archives, stream.slice_from(first), expected)
                            emit(f"  ok: {summary}")
                        cursor = first
                        return
                scanned += len(lines)
            if server_proc.poll() is not None:
                break
            stream.wait_for_update(scanned, min(0.25, max(0.0, deadline - time.monotonic())))
        raise RuntimeError("server did not start")

    def stop_server(timeout_s: float = 60.0, *, normal: bool = False) -> None:
        nonlocal server_proc
        if server_proc is None:
            if normal:
                raise RuntimeError("no scenario server to stop")
            return
        proc = server_proc
        try:
            rc = stop_process(proc, timeout_s, normal=normal)
        finally:
            if proc.stdin:
                try:
                    proc.stdin.close()
                except OSError:
                    pass
            if proc.poll() is not None:
                drain_process(proc)
                server_proc = None
        if normal:
            receipt = f"[scenario] normal-stop exit-code={rc}"
            stream.append(receipt)
            emit(receipt)

    def cleanup_all() -> None:
        for b in bots.values():
            if b.poll() is None:
                try:
                    if b.stdin:
                        b.stdin.write("quit\n")
                        b.stdin.flush()
                except OSError:
                    pass
        for b in bots.values():
            if b.poll() is None:
                try:
                    b.wait(timeout=3.0)
                except subprocess.TimeoutExpired:
                    b.kill()
                    b.wait(timeout=2.0)
            if b.stdin:
                try:
                    b.stdin.close()
                except OSError:
                    pass
            drain_process(b)
        stop_server(timeout_s=10.0)
        for proc in list(reader_threads):
            if proc.poll() is not None:
                drain_process(proc)

    try:
        if sources:
            _stage_mods(run_dir, sources)
        write_pumpkin_toml(
            run_dir, actual_port, seed=seed, view_distance=view_distance,
            simulation_distance=simulation_distance, max_players=max_players, compression=compression,
        )
        for line in lines:
            # expanded
            parts = line.split(None, 1)
            verb, arg = parts[0], (parts[1] if len(parts) > 1 else "")
            emit(f"> {line}")
            if verb == "start":
                if arg and arg != "frozen":
                    raise RuntimeError(f"unknown start mode: {arg}")
                start_server(frozen=(arg == "frozen"))
            elif verb in ("start-crash", "recover-crash"):
                if arg not in VALID_CRASH_BOUNDARIES:
                    raise RuntimeError(f"unknown crash boundary: {arg}")
                start_server(arg, during_recovery=(verb == "recover-crash"))
            elif verb == "cmd":
                assert server_proc is not None and server_proc.stdin is not None
                server_proc.stdin.write(arg + "\n")
                server_proc.stdin.flush()
            elif verb == "botstart":
                if arg in bots:
                    if bots[arg].poll() is None:
                        raise RuntimeError(f"bot {arg} is already running")
                    drain_process(bots[arg])
                b_env = os.environ.copy()
                if view_distance != 4:
                    b_env["MODDEDMC_BOT_VIEW_DISTANCE"] = str(view_distance)
                b_proc = subprocess.Popen(
                    [str(bot_exe), f"127.0.0.1:{actual_port}", arg],
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                    text=True, encoding="utf-8", errors="replace", bufsize=1, env=b_env,
                )
                attach(b_proc)
                bots[arg] = b_proc
                current_bot = b_proc
            elif verb == "botselect":
                if arg not in bots:
                    raise RuntimeError(f"unknown bot: {arg}")
                current_bot = bots[arg]
            elif verb == "bot":
                assert current_bot is not None and current_bot.stdin is not None
                current_bot.stdin.write(arg + "\n")
                current_bot.stdin.flush()
                if BOT_EXPECT_RE.match(arg):
                    bot_expects.append(arg)
            elif verb == "wait":
                time.sleep(float(arg))
            elif verb == "probe":
                p_parts = arg.split(None, 1)
                if len(p_parts) != 2 or not re.match(r"^[\w-]+$", p_parts[0]):
                    raise RuntimeError("probe requires a name and query")
                p_name, p_query = p_parts
                # Drain replies already in flight from earlier retried console queries.
                time.sleep(0.30)
                cursor = stream.count()
                assert server_proc is not None and server_proc.stdin is not None
                server_proc.stdin.write(p_query + "\n")
                server_proc.stdin.flush()
                deadline = time.monotonic() + 10.0
                value: int | None = None
                while time.monotonic() < deadline and value is None:
                    new_lines = stream.slice_from(cursor)
                    for idx, l in enumerate(new_lines):
                        m = PROBE_COUNT_RE.search(l)
                        if m:
                            value = int(m.group(1))
                        elif PROBE_PASS_RE.search(l):
                            value = 1
                        elif PROBE_FAIL_RE.search(l):
                            value = 0
                        if value is not None:
                            cursor += idx + 1
                            break
                    if value is None:
                        stream.wait_for_update(cursor + len(new_lines), min(0.1, max(0.0, deadline - time.monotonic())))
                if value is None:
                    failures.append(f"probe {p_name} got no reply")
                    if fail_fast:
                        break
                else:
                    stream.append(f"[probe] {p_name}={value}")
                    emit(f"  probe {p_name}={value}")
            elif verb in ("expect", "expect-all", "await", "await-all", "await-cmd"):
                waiting, seconds, probe_cmd, raw_patterns, compiled = parse_assertion(verb, arg)
                if waiting:
                    deadline = time.monotonic() + seconds
                    next_probe = time.monotonic()
                    while True:
                        now = time.monotonic()
                        if probe_cmd is not None and now >= next_probe:
                            assert server_proc is not None and server_proc.stdin is not None
                            server_proc.stdin.write(probe_cmd + "\n")
                            server_proc.stdin.flush()
                            next_probe = now + probe_interval_s
                        new_lines = stream.slice_from(cursor)
                        if all(any(rx.search(l) for l in new_lines) for rx in compiled):
                            break
                        if server_proc is not None and server_proc.poll() is not None:
                            break
                        now = time.monotonic()
                        if now >= deadline:
                            break
                        wait_s = deadline - now
                        if probe_cmd is not None:
                            wait_s = min(wait_s, max(0.005, next_probe - now))
                        stream.wait_for_update(cursor + len(new_lines), wait_s)
                new_lines = stream.slice_from(cursor)
                consumed = 0
                step_failed = False
                for raw_p, rx in zip(raw_patterns, compiled):
                    idx = next((i for i, l in enumerate(new_lines) if rx.search(l)), None)
                    if idx is not None:
                        emit(f"  ok: {new_lines[idx]}")
                        consumed = max(consumed, idx + 1)
                    else:
                        msg = f"{verb} did not match: {raw_p}"
                        emit(f"  FAIL: {msg}")
                        failures.append(msg)
                        step_failed = True
                cursor += consumed
                if step_failed and fail_fast:
                    break
            elif verb == "reject":
                rx = _compile_rx(arg)
                matched = next((l for l in stream.slice_from(cursor) if rx.search(l)), None)
                if matched is not None:
                    failures.append(f"reject matched forbidden line: {matched}")
                    if fail_fast:
                        break
            elif verb == "stop":
                stop_server(normal=True)
            elif verb == "expect-exit":
                assert server_proc is not None
                want = int(arg) if arg else 0
                rc = server_proc.wait(timeout=60.0)
                if rc != want:
                    failures.append(f"expect-exit wanted {want}, got {rc}")
                    if fail_fast:
                        break
                server_proc = None
            elif verb == "mods":
                # Preflight staged the full selected kit exactly once, before any boot.
                continue
            elif verb == "datapack":
                dp_parts = arg.split(None, 1)
                dp_src = Path(dp_parts[0].replace("\\", "/"))
                if not dp_src.is_absolute():
                    dp_src = ROOT / dp_src
                dp_dst = run_dir / "world" / "datapacks" / dp_parts[1]
                if dp_dst.exists():
                    shutil.rmtree(dp_dst)
                shutil.copytree(dp_src, dp_dst)
            elif verb == "reject-log":
                rx = _compile_rx(arg)
                matched = next((l for l in stream.slice_from(0) if rx.search(l)), None)
                if matched is not None:
                    failures.append(f"reject-log matched forbidden line: {matched}")
                    if fail_fast:
                        break
            elif verb == "crash":
                if server_proc is not None and server_proc.poll() is None:
                    server_proc.kill()
                    server_proc.wait(timeout=10)
                if server_proc is not None and server_proc.stdin:
                    try:
                        server_proc.stdin.close()
                    except OSError:
                        pass
                server_proc = None
            elif verb == "await-crash":
                assert server_proc is not None
                rc = server_proc.wait(timeout=float(arg) if arg else 15.0)
                if rc == 0:
                    failures.append("await-crash expected non-zero exit code, got 0")
                    if fail_fast:
                        break
                server_proc = None
            elif verb in ("config", "config-file", "config-update"):
                c_parts = arg.split(None, 1)
                if len(c_parts) != 2:
                    raise RuntimeError(f"{verb} requires source and destination")
                src_p = Path(c_parts[0])
                if not src_p.is_absolute():
                    src_p = ROOT / src_p
                dst_p = run_dir / "config" / c_parts[1].lstrip("/\\")
                dst_p.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src_p, dst_p)
            else:
                raise RuntimeError(f"unsupported scenario verb: {verb}")
        cleanup_all()
        all_lines = stream.slice_from(0)
        for be in missing_bot_expects(bot_expects, all_lines):
            failures.append(f"bot expect unacknowledged: {be}")
        if package_hashes:
            failures.extend(line for line in all_lines if REGISTRATION_FAILURE_RE.search(line))
        if package_digests(staged_packages(run_dir / "mods")) != package_hashes:
            failures.append("staged package set or bytes changed during gameplay")
        if package_digests(selected_packages(lines, mods_dir, mods)) != package_hashes:
            failures.append("selected package set or bytes changed during gameplay")
    except Exception as exc:
        failures.append(str(exc))
        try:
            cleanup_all()
        except Exception as cleanup:
            failures.append(f"cleanup failed: {cleanup}")

    log_path_str: str | None = None
    try:
        if keep_run_dir or failures:
            claim.verify()
            lp = run_dir / "scenario.log"
            lp.write_text("\n".join(stream.slice_from(0)) + "\n", encoding="utf-8")
            log_path_str = str(lp)
            claim.release()
        else:
            claim.release(remove=True)
    except (OSError, ValueError) as exc:
        failures.append(f"run directory cleanup failed: {exc}")
    finally:
        release_port_pair(actual_port)
    return ScenarioResult(str(scenario_path), not failures, time.monotonic() - t0, failures, log_path_str)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fast native Python runner for tests/scenarios/*.txt")
    parser.add_argument("scenarios", nargs="+")
    parser.add_argument("--mod", action="append", default=[])
    parser.add_argument("--mods-dir", default=None)
    parser.add_argument("--exe", default=None)
    parser.add_argument("--bot-exe", default=None)
    parser.add_argument("--port", type=int, default=None)
    parser.add_argument("--run-dir", default=None)
    parser.add_argument("--seed", default=None)
    parser.add_argument("--default-seed", default=None)
    parser.add_argument("--view-distance", type=int, default=None)
    parser.add_argument("--simulation-distance", type=int, default=None)
    parser.add_argument("--default-simulation-distance", type=int, default=None)
    parser.add_argument("--max-players", type=int, default=None)
    parser.add_argument("--required-mmc-count", type=int, default=None)
    parser.add_argument("--compression", action="store_true")
    parser.add_argument("--fail-fast", action="store_true")
    parser.add_argument("--keep-run-dir", action="store_true")
    parser.add_argument("-j", "--jobs", type=int, default=1)
    parser.add_argument("-q", "--quiet", action="store_true")
    args = parser.parse_args(argv)
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if len(args.scenarios) > 1 and (args.port is not None or args.run_dir is not None):
        parser.error("multiple scenarios require separate automatic port pairs and run directories")

    server_exe = resolve_binary("pack-dev", args.exe)
    bot_exe = resolve_binary("moddedmc-bot", args.bot_exe)
    mods = [Path(m) if Path(m).is_absolute() else (ROOT / m) for m in args.mod]
    mods_dir = (Path(args.mods_dir) if Path(args.mods_dir).is_absolute() else (ROOT / args.mods_dir)) if args.mods_dir else None
    scenario_paths = [Path(s) if Path(s).is_absolute() else (ROOT / s) for s in args.scenarios]
    run_dir_override = (Path(args.run_dir) if Path(args.run_dir).is_absolute() else (ROOT / args.run_dir)) if args.run_dir else None
    jobs = max(1, min(args.jobs, len(scenario_paths)))
    quiet = args.quiet or jobs > 1
    t_start = time.monotonic()
    kwargs = dict(
        server_exe=server_exe, bot_exe=bot_exe, mods=mods, mods_dir=mods_dir, port=args.port, run_dir_override=run_dir_override, seed=args.seed,
        view_distance=args.view_distance, simulation_distance=args.simulation_distance,
        default_seed=args.default_seed, default_simulation_distance=args.default_simulation_distance,
        max_players=args.max_players, required_mmc_count=args.required_mmc_count, compression=args.compression,
        keep_run_dir=args.keep_run_dir, fail_fast=args.fail_fast, quiet=quiet,
    )
    if jobs == 1:
        results = [run_scenario(sp, **kwargs) for sp in scenario_paths]
    else:
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            futs = [pool.submit(run_scenario, sp, **kwargs) for sp in scenario_paths]
            results = [fut.result() for fut in as_completed(futs)]
    total_s = time.monotonic() - t_start
    failed = [r for r in results if not r.passed]
    for r in sorted(results, key=lambda x: x.scenario):
        print(f"[{'PASS' if r.passed else 'FAIL'}] {Path(r.scenario).name} ({r.elapsed_s:.2f}s)")
        for fmsg in r.failures:
            print(f"  - {fmsg}")
        if r.log_path:
            print(f"  log: {r.log_path}")
    print(f"Summary: {len(results) - len(failed)}/{len(results)} passed in {total_s:.2f}s (jobs={jobs})")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
