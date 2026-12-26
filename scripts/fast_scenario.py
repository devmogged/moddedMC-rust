#!/usr/bin/env python3
"""Zero-PowerShell native Python runner for tests/scenarios/*.txt."""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import dataclasses
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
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
PROBE_COUNT_RE = re.compile(r"Test passed[.,]\s*count:\s*(\d+)")
PROBE_PASS_RE = re.compile(r"Test passed")
PROBE_FAIL_RE = re.compile(r"Test failed")
BOT_EXPECT_RE = re.compile(r"^expect(?:\s|$)")


_PORT_LOCK = threading.Lock()
_CLAIMED_PORTS: set[int] = set()
_DIGEST_LOCK = threading.Lock()
_DIGEST_CACHE: dict[tuple[str, int, int], str] = {}
PLUGINS_UNLOADED_RE = re.compile(r"All plugins unloaded successfully|The server has stopped\.")
_FINAL_REJECT_DRAIN_CACHE = b"final-reject-after-drain-v1\0"
_FINAL_REJECT_DRAIN_SECONDS = 5.0


def _file_sha256(path: Path) -> str:
    resolved = path.resolve()
    st = resolved.stat()
    key = (str(resolved), st.st_size, st.st_mtime_ns)
    with _DIGEST_LOCK:
        hit = _DIGEST_CACHE.get(key)
    if hit is not None:
        return hit
    with resolved.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    with _DIGEST_LOCK:
        _DIGEST_CACHE[key] = digest
    return digest


def _scenario_cache_dir() -> Path | None:
    if os.environ.get("MMC_SCENARIO_CACHE", "").lower() == "off":
        return None
    override = os.environ.get("MMC_FAST_SCENARIO_CACHE_DIR")
    if override:
        return Path(override)
    return ROOT / "cache" / "fast-scenario-cache"


def _trailing_reject_start(lines: list[str]) -> int:
    """Index of the first final reject-log directive; earlier ones are point-in-time."""
    end = len(lines)
    while end and lines[end - 1].split(None, 1)[:1] == ["reject-log"]:
        end -= 1
    return end


def _compute_scenario_cache_key(
    *,
    server_exe: Path,
    bot_exe: Path,
    scenario_path: Path,
    expanded_lines: list[str],
    run_dir: Path,
    seed: str | None,
    view_distance: int,
    simulation_distance: int | None,
    max_players: int | None,
    compression: bool,
    required_mmc_count: int | None,
) -> str:
    h = hashlib.sha256()
    h.update(b"fast-scenario-cache-v1\0")
    if _trailing_reject_start(expanded_lines) < len(expanded_lines):
        # A pre-fix cached pass may have missed the final process-reader tail.
        h.update(_FINAL_REJECT_DRAIN_CACHE)
    h.update(_file_sha256(server_exe).encode())
    h.update(b"\0")
    if bot_exe.is_file():
        h.update(_file_sha256(bot_exe).encode())
    h.update(b"\0")
    h.update(json.dumps({
        "seed": seed,
        "view_distance": view_distance,
        "simulation_distance": simulation_distance,
        "max_players": max_players,
        "compression": compression,
        "required_mmc_count": required_mmc_count,
        "packaged_only": os.environ.get("MODDEDMC_PACKAGED_ASSETS_ONLY", ""),
        "model_report": os.environ.get("MODDEDMC_HARNESS_MODEL_REPORT", ""),
        "model_states": os.environ.get("MODDEDMC_HARNESS_MODEL_STATES", ""),
        "lines": expanded_lines,
    }, sort_keys=True).encode())
    mods_dir = run_dir / "mods"
    if mods_dir.is_dir():
        for m in sorted(mods_dir.glob("*")):
            if m.is_file():
                h.update(f"staged:{m.name}:{_file_sha256(m)}\0".encode())
    for line in expanded_lines:
        parts = line.split(None, 1)
        if len(parts) < 2:
            continue
        verb, arg = parts[0], parts[1]
        if verb == "mods":
            for tok in arg.split():
                rel = Path(tok.replace("\\", "/"))
                cand = rel if rel.is_absolute() else ROOT / rel
                if cand.is_file():
                    h.update(f"mod:{rel.name}:{_file_sha256(cand)}\0".encode())
        elif verb in ("config", "config-file", "config-update"):
            c_parts = arg.split(None, 1)
            if len(c_parts) == 2:
                src_p = Path(c_parts[0].replace("\\", "/"))
                if not src_p.is_absolute():
                    rel_sc = (scenario_path.parent / src_p).resolve()
                    src_p = rel_sc if rel_sc.is_file() else (ROOT / src_p)
                if src_p.is_file():
                    h.update(f"cfg:{c_parts[1]}:{_file_sha256(src_p)}\0".encode())
        elif verb == "datapack":
            dp_parts = arg.split(None, 1)
            if len(dp_parts) == 2:
                dp_src = Path(dp_parts[0].replace("\\", "/"))
                if not dp_src.is_absolute():
                    dp_src = ROOT / dp_src
                if dp_src.is_dir():
                    for f in sorted(dp_src.rglob("*")):
                        if f.is_file():
                            h.update(f"dp:{f.relative_to(dp_src).as_posix()}:{_file_sha256(f)}\0".encode())
    asset_jars = os.environ.get("MODDEDMC_ASSET_JARS", "")
    for raw in asset_jars.split(os.pathsep):
        if raw:
            jp = Path(raw)
            if jp.is_file():
                h.update(f"asset:{jp.name}:{_file_sha256(jp)}\0".encode())
    return h.hexdigest()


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


def release_port_pair(port: int) -> None:
    with _PORT_LOCK:
        _CLAIMED_PORTS.discard(port)
        _CLAIMED_PORTS.discard(port + 1)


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


def _stage_mods(run_dir: Path, mods: list[Path], *, copy: bool = False) -> None:
    mods_dir = run_dir / "mods"
    # Refuse a pre-existing symlink or junction that would redirect staging
    # outside this cleanup-owned run. Resolve before any package copy/unlink.
    if mods_dir.is_symlink() or (mods_dir.exists() and mods_dir.resolve() != run_dir.resolve() / "mods"):
        raise ValueError("staged mods directory aliases another location")
    mods_dir.mkdir(parents=True, exist_ok=True)
    for mod_path in mods:
        if not mod_path.is_file():
            raise FileNotFoundError(f"scenario mod not found: {mod_path}")
        dst = mods_dir / mod_path.name
        if dst.exists() and dst.samefile(mod_path):
            # Repeated directives or a path already in the staging folder
            # must never unlink the only source. A bulk directory copy
            # still separates a distinct destination hard link.
            if not copy or dst.absolute() == mod_path.absolute():
                continue
        if dst.exists() or dst.is_symlink():
            dst.unlink()
        if copy:
            shutil.copy2(mod_path, dst)
        else:
            try:
                os.link(mod_path, dst)
            except OSError:
                shutil.copy2(mod_path, dst)


def _mod_archive_key(name: str) -> str:
    # PowerShell's explicit archive comparison is ordinal-ignore-case on
    # Windows and ordinal on Linux.
    return os.path.normcase(name)


def _hidden_bulk_entry(name: str, attributes: int | None = None) -> bool:
    """Ordinary Get-ChildItem without -Force excludes hidden/system entries."""
    if attributes is None:
        return name.startswith(".")
    mask = getattr(stat, "FILE_ATTRIBUTE_HIDDEN", 0x2) | getattr(stat, "FILE_ATTRIBUTE_SYSTEM", 0x4)
    return bool(attributes & mask)


def _ordinary_bulk_archive(path: Path) -> bool:
    if not path.is_file() or path.suffix.lower() != ".mmc":
        return False
    attributes = getattr(path.lstat(), "st_file_attributes", 0) if os.name == "nt" else None
    return not _hidden_bulk_entry(path.name, attributes)


def _stage_mod_directory(run_dir: Path, source: Path | None) -> set[str]:
    """Match scenario.ps1 -ModsDirectory: copy every direct .mmc before boot."""
    if source is None:
        return set()
    if not source.is_dir():
        raise FileNotFoundError(f"ModsDirectory not found: {source}")
    run_root = run_dir.resolve()
    if source.resolve().is_relative_to(run_root):
        raise ValueError("ModsDirectory must be outside the cleanup-owned run directory")
    # The reverse overlap is safe: a new nested run under the source
    # directory cannot consume its direct-child package files.
    archives = sorted((path for path in source.iterdir() if _ordinary_bulk_archive(path)),
                      key=lambda path: path.name)
    if not archives:
        raise ValueError(f"No .mmc archives in {source}")
    names = set()
    for archive in archives:
        if archive.resolve().is_relative_to(run_root):
            raise ValueError("module source must be outside the cleanup-owned run directory")
        key = _mod_archive_key(archive.name)
        if key in names:
            raise ValueError(f"ambiguous archive name in ModsDirectory: {archive.name}")
        names.add(key)
    # Ordinary PowerShell copies the packages. Do the same for bulk staging
    # rather than linking the source archives to a mutable run directory.
    _stage_mods(run_dir, archives, copy=True)
    return names


def run_scenario(
    scenario_path: Path, *, server_exe: Path, bot_exe: Path,
    mods: list[Path] | None = None, mods_dir: Path | None = None, port: int | None = None, run_dir_override: Path | None = None,
    seed: str | None = None, view_distance: int = 4,
    simulation_distance: int | None = None, max_players: int | None = None,
    compression: bool = False, keep_run_dir: bool = False,
    fail_fast: bool = False, quiet: bool = False, probe_interval_s: float = 0.10,
    required_mmc_count: int | None = None,
    no_cache: bool = False,
) -> ScenarioResult:
    t0 = time.monotonic()
    allocated_port = port is None
    actual_port = find_free_port_pair() if allocated_port else port
    starts_empty = True
    if run_dir_override is not None:
        if run_dir_override.exists() and any(run_dir_override.iterdir()):
            starts_empty = False
        run_dir_override.mkdir(parents=True, exist_ok=True)
        run_dir = run_dir_override
    else:
        run_dir = Path(tempfile.mkdtemp(prefix=f"mmc-fast-{scenario_path.stem}-"))
    stream = LineStream()
    cursor = 0
    failures: list[str] = []
    server_proc: subprocess.Popen[str] | None = None
    bots: dict[str, subprocess.Popen[str]] = {}
    current_bot: subprocess.Popen[str] | None = None
    bot_expects: list[str] = []
    final_log_rejects: list[re.Pattern[str]] = []
    reader_threads: list[threading.Thread] = []

    emitted_lines: list[str] = []

    def emit(msg: str) -> None:
        emitted_lines.append(msg)
        if not quiet:
            print(msg, flush=True)

    def attach(proc: subprocess.Popen[str]) -> None:
        for pipe in (proc.stdout, proc.stderr):
            if pipe is not None:
                th = threading.Thread(target=_pump_stream, args=(pipe, stream), daemon=True)
                th.start()
                reader_threads.append(th)

    def start_server(crash_boundary: str = "", during_recovery: bool = False, frozen: bool = False) -> None:
        nonlocal server_proc, cursor
        mods_dir = run_dir / "mods"
        mmc_count = 0
        if mods_dir.is_dir():
            for m in sorted(mods_dir.glob("*")):
                if m.is_file():
                    if m.suffix.lower() == ".mmc":
                        mmc_count += 1
                    digest = hashlib.sha256(m.read_bytes()).hexdigest().upper()
                    line = f"[mods] SHA256 {digest} {m.name}"
                    stream.append(line)
                    emit(line)
        if required_mmc_count is not None and mmc_count != required_mmc_count:
            raise RuntimeError(f"expected {required_mmc_count} .mmc packages in {mods_dir}, found {mmc_count}")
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
                        if required_mmc_count is not None:
                            boot_rx = re.compile(rf"moddedmc: loaded {required_mmc_count} mods in ")
                            boot_line = next((l for l in stream.slice_from(first) if boot_rx.search(l)), None)
                            if boot_line is None:
                                raise RuntimeError(f"server did not load required {required_mmc_count} mods")
                            emit(f"  ok: {boot_line}")
                        cursor = first
                        return
                scanned += len(lines)
            if server_proc.poll() is not None:
                for line in stream.slice_from(scanned):
                    if READY_RE.search(line):
                        if required_mmc_count is not None:
                            boot_rx = re.compile(rf"moddedmc: loaded {required_mmc_count} mods in ")
                            boot_line = next((l for l in stream.slice_from(first) if boot_rx.search(l)), None)
                            if boot_line is None:
                                raise RuntimeError(f"server did not load required {required_mmc_count} mods")
                            emit(f"  ok: {boot_line}")
                        cursor = first
                        return
                break
            stream.wait_for_update(scanned, min(0.25, max(0.0, deadline - time.monotonic())))
        raise RuntimeError("server did not start")

    def stop_server(timeout_s: float = 30.0, *, fast_disposable: bool = False) -> None:
        nonlocal server_proc
        if server_proc is None:
            return
        if server_proc.poll() is None:
            stop_cursor = stream.count()
            try:
                if server_proc.stdin:
                    server_proc.stdin.write("stop\n")
                    server_proc.stdin.flush()
            except OSError:
                pass
            if fast_disposable:
                deadline = time.monotonic() + min(2.0, timeout_s)
                scanned = stop_cursor
                while time.monotonic() < deadline and server_proc.poll() is None:
                    lines = stream.slice_from(scanned)
                    if any(PLUGINS_UNLOADED_RE.search(l) for l in lines):
                        break
                    scanned += len(lines)
                    stream.wait_for_update(scanned, min(0.1, max(0.0, deadline - time.monotonic())))
                if server_proc.poll() is None:
                    server_proc.terminate()
                    try:
                        server_proc.wait(timeout=2.0)
                    except subprocess.TimeoutExpired:
                        server_proc.kill()
                        server_proc.wait(timeout=5)
            else:
                try:
                    server_proc.wait(timeout=timeout_s)
                except subprocess.TimeoutExpired:
                    server_proc.kill()
                    server_proc.wait(timeout=5)
        if server_proc.stdin:
            try:
                server_proc.stdin.close()
            except OSError:
                pass
        server_proc = None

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
        stop_server(timeout_s=10.0)
        for th in reader_threads:
            th.join(timeout=0.5)

    try:
        explicit_archives = _stage_mod_directory(run_dir, mods_dir)
        if mods:
            _stage_mods(run_dir, [path for path in mods if _mod_archive_key(path.name) not in explicit_archives])
        write_pumpkin_toml(
            run_dir, actual_port, seed=seed, view_distance=view_distance,
            simulation_distance=simulation_distance, max_players=max_players, compression=compression,
        )
        def expand_lines(src_path: Path) -> list[str]:
            out: list[str] = []
            for r in src_path.read_text(encoding="utf-8").splitlines():
                s = r.strip()
                if not s or s.startswith("#"):
                    continue
                sp = s.split(None, 1)
                if sp[0] == "steps" and len(sp) == 2:
                    step_file = ROOT / "tests" / "fixtures" / "scenario-steps" / f"{sp[1].strip()}.txt"
                    out.extend(expand_lines(step_file))
                else:
                    out.append(s)
            return out

        expanded = expand_lines(scenario_path)
        final_reject_start = _trailing_reject_start(expanded)
        cache_dir = _scenario_cache_dir() if (starts_empty and not no_cache and not keep_run_dir) else None
        cache_entry: Path | None = None
        if cache_dir is not None:
            try:
                cache_key = _compute_scenario_cache_key(
                    server_exe=server_exe, bot_exe=bot_exe, scenario_path=scenario_path,
                    expanded_lines=expanded, run_dir=run_dir, seed=seed,
                    view_distance=view_distance, simulation_distance=simulation_distance,
                    max_players=max_players, compression=compression,
                    required_mmc_count=required_mmc_count,
                )
                cache_entry = cache_dir / f"{cache_key}.json"
                if cache_entry.is_file():
                    cached = json.loads(cache_entry.read_text(encoding="utf-8"))
                    if isinstance(cached, dict) and isinstance(cached.get("lines"), list):
                        for cached_line in cached["lines"]:
                            emit(str(cached_line))
                        shutil.rmtree(run_dir, ignore_errors=True)
                        if allocated_port:
                            release_port_pair(actual_port)
                        return ScenarioResult(str(scenario_path), True, time.monotonic() - t0, [], None)
            except (OSError, ValueError, json.JSONDecodeError):
                cache_entry = None
        fast_shutdown_enabled = (
            not keep_run_dir
            and required_mmc_count is None
            and os.environ.get("MMC_FAST_SHUTDOWN", "1") != "0"
        )
        for step_idx, line in enumerate(expanded):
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
                if arg in bots and bots[arg].poll() is None:
                    raise RuntimeError(f"bot {arg} is already running")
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
                time.sleep(0.05)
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
                waiting = verb in ("await", "await-all", "await-cmd")
                seconds, probe_cmd, pat_arg = 5.0, None, arg
                if waiting:
                    m = WAIT_ARG_RE.match(pat_arg)
                    if m:
                        seconds, pat_arg = float(m.group(1)), m.group(2)
                    if verb == "await-cmd":
                        cmd_parts = pat_arg.split(" && ", 1)
                        if len(cmd_parts) != 2:
                            raise RuntimeError("await-cmd requires pattern && query")
                        pat_arg, probe_cmd = cmd_parts
                raw_patterns = pat_arg.split(" && ") if verb in ("expect-all", "await-all") else [pat_arg]
                compiled = [_compile_rx(p) for p in raw_patterns]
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
                is_terminal = step_idx == len(expanded) - 1
                stop_server(timeout_s=30.0, fast_disposable=(fast_shutdown_enabled and is_terminal))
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
                for tok in arg.split():
                    rel = Path(tok.replace("\\", "/"))
                    # The bulk archive was already copied; a same-name
                    # fixture file (even an absent one) must not replace it.
                    if _mod_archive_key(rel.name) in explicit_archives:
                        continue
                    cand = rel if rel.is_absolute() else ROOT / rel
                    if cand.is_file():
                        _stage_mods(run_dir, [cand])
                    elif not (run_dir / "mods" / rel.name).is_file():
                        raise FileNotFoundError(f"scenario mod not found: {tok}")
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
                if step_idx >= final_reject_start:
                    # These final directives cover the completed scenario, including
                    # the output queued after a child has already exited.
                    final_log_rejects.append(rx)
                    continue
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
                src_p = Path(c_parts[0].replace("\\", "/"))
                if not src_p.is_absolute():
                    rel_to_scenario = (scenario_path.parent / src_p).resolve()
                    src_p = rel_to_scenario if rel_to_scenario.is_file() else (ROOT / src_p)
                dst_p = run_dir / "config" / c_parts[1].lstrip("/\\")
                dst_p.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src_p, dst_p)
            else:
                raise RuntimeError(f"unsupported scenario verb: {verb}")
        cleanup_all()
        if final_log_rejects:
            # Process exit is not reader completion. Give the existing readers a
            # bounded final drain; never report a clean log if any remains alive.
            deadline = time.monotonic() + _FINAL_REJECT_DRAIN_SECONDS
            for th in reader_threads:
                if th.is_alive():
                    th.join(timeout=max(0.0, deadline - time.monotonic()))
            if any(th.is_alive() for th in reader_threads):
                failures.append("final reject-log output drain timed out")
            else:
                final_lines = stream.slice_from(0)
                for rx in final_log_rejects:
                    matched = next((line for line in final_lines if rx.search(line)), None)
                    if matched is not None:
                        failures.append(f"reject-log matched forbidden line: {matched}")
                        if fail_fast:
                            break
        if bot_expects:
            all_lines = stream.slice_from(0)
            for be in bot_expects:
                if not any("ok:" in l or "PASS" in l or "expect" in l for l in all_lines):
                    failures.append(f"bot expect unacknowledged: {be}")
    except Exception as exc:
        cleanup_all()
        failures.append(str(exc))

    log_path_str: str | None = None
    if keep_run_dir or failures:
        lp = run_dir / "scenario.log"
        lp.write_text("\n".join(stream.slice_from(0)) + "\n", encoding="utf-8")
        log_path_str = str(lp)
    else:
        shutil.rmtree(run_dir, ignore_errors=True)
    if not failures and cache_entry is not None:
        try:
            cache_entry.parent.mkdir(parents=True, exist_ok=True)
            tmp_cache = cache_entry.with_suffix(f".{os.getpid()}.{threading.get_ident()}.tmp")
            tmp_cache.write_text(json.dumps({"lines": emitted_lines}), encoding="utf-8")
            os.replace(tmp_cache, cache_entry)
        except OSError:
            pass
    if allocated_port:
        release_port_pair(actual_port)
    return ScenarioResult(str(scenario_path), not failures, time.monotonic() - t0, failures, log_path_str)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Fast native Python runner for tests/scenarios/*.txt")
    parser.add_argument("scenarios", nargs="*")
    parser.add_argument("--mod", action="append", default=[])
    parser.add_argument("--mods-dir", default=None)
    parser.add_argument("--exe", default=None)
    parser.add_argument("--bot-exe", default=None)
    parser.add_argument("--port", type=int, default=None)
    parser.add_argument("--run-dir", default=None)
    parser.add_argument("--seed", default=None)
    parser.add_argument("--view-distance", type=int, default=4)
    parser.add_argument("--simulation-distance", type=int, default=None)
    parser.add_argument("--max-players", type=int, default=None)
    parser.add_argument("--required-mmc-count", type=int, default=None)
    parser.add_argument("--compression", action="store_true")
    parser.add_argument("--fail-fast", action="store_true")
    parser.add_argument("--keep-run-dir", action="store_true")
    parser.add_argument("--no-cache", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("-j", "--jobs", type=int, default=1)
    parser.add_argument("-q", "--quiet", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        assert BOT_EXPECT_RE.match("expect ok") and not BOT_EXPECT_RE.match("expected")
        print("bot expect self-test passed")
        return 0
    if not args.scenarios:
        parser.error("the following arguments are required: scenarios")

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
        max_players=args.max_players, compression=args.compression,
        keep_run_dir=args.keep_run_dir, fail_fast=args.fail_fast, quiet=quiet,
        required_mmc_count=args.required_mmc_count, no_cache=args.no_cache,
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
        if r.log_path and not r.passed:
            print(f"  log: {r.log_path}")
    print(f"Summary: {len(results) - len(failed)}/{len(results)} passed in {total_s:.2f}s (jobs={jobs})")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
