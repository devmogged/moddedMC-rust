#!/usr/bin/env python3
"""Zero-PowerShell native Python runner for tests/scenarios/*.txt."""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
import dataclasses
import hashlib
import json
import math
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
PROBE_COUNT_RE = re.compile(r"Test passed[.,]\s*count:\s*(\d+)", re.IGNORECASE)
PROBE_PASS_RE = re.compile(r"Test passed", re.IGNORECASE)
PROBE_FAIL_RE = re.compile(r"Test failed", re.IGNORECASE)
BOT_EXPECT_RE = re.compile(r"^expect(?:\s|$)")
BOOT_PACKAGE_RE = re.compile(r"moddedmc: loaded \S+ \S+ from (.+)$", re.IGNORECASE)
BOOT_COUNT_RE = re.compile(r"moddedmc: loaded (\d+) mods in ", re.IGNORECASE)
REGISTRATION_FAILURE_RE = re.compile(r"moddedmc: \S+(?:: registration failed| failed to register)", re.IGNORECASE)
REGISTRATION_BOOT_ERROR_RE = re.compile(
    r"moddedmc: ([a-z0-9][a-z0-9_.-]{0,63}) failed to register "
    r"\(code (-?[0-9]{1,10})\); its content is disabled$"
)
DUPLICATE_CONTENT_BLOCK_RE = re.compile(
    r"moddedmc: ([a-z0-9][a-z0-9_.-]{0,63}) observed duplicate "
    r"Content\.add_block id=([a-z0-9_.-]+:[a-z0-9_./-]+)$"
)
STRICT_VERBS = frozenset({
    "mods", "start", "cmd", "botstart", "botselect", "bot", "wait", "probe",
    "expect", "expect-all", "await", "await-all", "await-cmd", "reject", "reject-log", "stop",
    "config-file", "config-update", "datapack",
})
STRICT_HELPER_VERBS = STRICT_VERBS - {"mods", "start", "stop", "config-file", "config-update", "probe", "datapack"}
STRICT_PROOF_MARKER = "strict fast proof v3 self-test passed"


_PORT_LOCK = threading.Lock()
_CLAIMED_PORTS: set[int] = set()
_DIGEST_LOCK = threading.Lock()
_DIGEST_CACHE: dict[tuple[str, int, int, int, int, int], str] = {}
PLUGINS_UNLOADED_RE = re.compile(r"All plugins unloaded successfully|The server has stopped\.")
_FINAL_REJECT_DRAIN_CACHE = b"final-reject-after-drain-v1\0"
_FINAL_REJECT_DRAIN_SECONDS = 5.0


def _file_sha256(path: Path) -> str:
    resolved = path.resolve()
    st = resolved.stat()
    key = (str(resolved), st.st_dev, st.st_ino, st.st_size, st.st_mtime_ns, st.st_ctime_ns)
    with _DIGEST_LOCK:
        hit = _DIGEST_CACHE.get(key)
    if hit is not None:
        return hit
    with resolved.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    after = resolved.stat()
    if key != (str(resolved), after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns):
        raise ValueError(f"exploratory cache input changed during hashing: {path}")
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
    # Legacy cache entries are exploratory only, and old weaker runner results must not survive.
    h.update(b"fast-scenario-exploratory-v2\0")
    if _trailing_reject_start(expanded_lines) < len(expanded_lines):
        # Preserve the affected-scenario discriminator in addition to runner identity.
        h.update(_FINAL_REJECT_DRAIN_CACHE)
    h.update(_file_sha256(Path(__file__)).encode())
    h.update(b"\0")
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


def authored_settings(path: Path) -> dict[str, str | int]:
    authored = {}
    in_header = True
    for raw in path.read_text(encoding="utf-8-sig").splitlines():
        line = raw.strip()
        if not line:
            continue
        if not line.startswith("#"):
            in_header = False
            continue
        match = re.search(r"\s-Seed\s+(-?\d+)\b", raw, re.IGNORECASE)
        if match and "seed" not in authored:
            authored["seed"] = match[1]
        if in_header:
            for flag, key in (("ViewDistance", "view_distance"), ("SimulationDistance", "simulation_distance")):
                match = re.search(rf"\s-{flag}\s+(\d+)\b", raw, re.IGNORECASE)
                if match:
                    authored[key] = int(match[1])
    return authored


def strict_config_fixture(scenario_path: Path, arg: str) -> tuple[Path, str]:
    parts = arg.split(None, 1)
    if len(parts) != 2:
        raise ValueError("config requires source and destination")
    source, dest = parts
    relative = Path(source.replace("\\", "/"))
    if relative.is_absolute() or ":" in source or not re.fullmatch(
            r"[A-Za-z0-9_-][A-Za-z0-9_.-]*(?:/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*", dest):
        raise ValueError("unsafe strict config fixture")
    dest_parts = dest.split("/")
    if _datapack_reserved(dest_parts) or any(part.endswith(".") for part in dest_parts):
        raise ValueError("unsafe strict config fixture")
    source_path = no_symlink_path(scenario_path.parent / relative)
    if (not source_path.is_relative_to(ROOT / "tests" / "fixtures") or not source_path.is_file()
            or source_path.stat().st_size > 64 << 20):
        raise ValueError("reviewed config fixture must exist under tests/fixtures and fit 64 MiB")
    return source_path, dest


MAX_SCREEN_UPLOAD_FIXTURE_BYTES = 64 << 10


def screen_upload_fixture_spec(arg: str) -> tuple[str, str]:
    """Only an authored, named, reviewed schematic fixture; no arbitrary local file."""
    words = arg.split()
    if len(words) != 3 or words[0] != "screen-upload":
        raise ValueError("screen-upload requires one reviewed fixture and decoded SHA256")
    relative, expected = words[1:]
    part = r"[a-z0-9][a-z0-9_-]{0,79}"
    if (not re.fullmatch(r"tests/fixtures/(?:" + part + r"/)+" + part + r"\.nbt\.hex", relative)
            or not re.fullmatch(r"[0-9a-f]{64}", expected)
            or _datapack_reserved(relative.split("/"))):
        raise ValueError("unsafe screen-upload fixture source or digest")
    return relative, expected


def screen_upload_fixture_hex(lines: list[str], expected: str) -> str:
    if (len(lines) != 1 or not 4 <= len(lines[0]) <= MAX_SCREEN_UPLOAD_FIXTURE_BYTES * 2
            or len(lines[0]) % 2
            or not re.fullmatch(r"[0-9a-f]+", lines[0])):
        raise ValueError("screen-upload needs a bounded one-line lowercase hex fixture")
    raw = bytes.fromhex(lines[0])
    if not raw.startswith(b"\x1f\x8b") or hashlib.sha256(raw).hexdigest() != expected:
        raise ValueError("screen-upload compressed fixture digest mismatch")
    return lines[0]


def strict_screen_upload_command(arg: str) -> str:
    relative, expected = screen_upload_fixture_spec(arg)
    source = no_symlink_path(ROOT / relative)
    if (not source.is_relative_to(ROOT / "tests" / "fixtures") or not source.is_file()
            or source.stat().st_size > MAX_SCREEN_UPLOAD_FIXTURE_BYTES * 2 + 2):
        raise ValueError("screen-upload requires a regular bounded reviewed fixture")
    raw = source.read_bytes()
    if len(raw) > MAX_SCREEN_UPLOAD_FIXTURE_BYTES * 2 + 2:
        raise ValueError("screen-upload fixture changed size while reading")
    payload = screen_upload_fixture_hex(raw.decode("ascii").splitlines(), expected)
    return f"screen-upload {source.name.removesuffix('.hex')} {payload}"


class OtherProfile(ValueError):
    """A recognized directive needs a different runner. The rest is still unvalidated."""

    def __init__(self, directive, message):
        self.directive = directive
        super().__init__(message)


# Initial text-only datapacks are a deliberately narrow portable fixture class.
_DATAPACK_PART = r"[a-z0-9_-]+(?:\.[a-z0-9_-]+)*"
_DATAPACK_SOURCE = re.compile(r"tests/fixtures/(?:" + _DATAPACK_PART + r"/)*" + _DATAPACK_PART)
_DATAPACK_DEST = re.compile(r"[a-z0-9_-]{1,80}")
_DATAPACK_DEVICE = re.compile(r"(?:con|prn|aux|nul|com[1-9]|lpt[1-9])", re.IGNORECASE)


def _datapack_reserved(parts) -> bool:
    return any(_DATAPACK_DEVICE.fullmatch(p.split(".", 1)[0]) for p in parts)


def strict_datapack_members(root: Path, relative: str) -> tuple[Path, tuple[Path, ...]]:
    if not _DATAPACK_SOURCE.fullmatch(relative) or _datapack_reserved(relative.split("/")):
        raise ValueError("unsafe strict datapack source")
    source = no_symlink_path(root / relative)
    if not source.is_dir():
        raise OtherProfile("datapack", "missing strict datapack directory; review with scenario.ps1")
    files, dirs = [], []
    total = 0
    for entry in source.rglob("*"):
        if len(files) + len(dirs) >= 512:
            raise OtherProfile("datapack", "datapack exceeds portable member count; use scenario.ps1")
        member = no_symlink_path(entry)
        parts = member.relative_to(source).parts
        if _datapack_reserved(parts):
            raise ValueError("reserved strict datapack member name")
        if not all(re.fullmatch(_DATAPACK_PART, p) for p in parts):
            raise OtherProfile("datapack", "nonportable datapack member; use scenario.ps1")
        if member.is_dir():
            dirs.append(member)
            continue
        if not member.is_file():
            raise ValueError("strict datapack member is not a regular file")
        if member != source / "pack.mcmeta" and not (
                parts[0] == "data" and member.suffix == ".json"):
            raise OtherProfile("datapack", "non-JSON datapack member; use scenario.ps1")
        size = member.stat().st_size
        total += size
        if size > 8 << 20 or total > 32 << 20 or len(files) >= 256:
            raise OtherProfile("datapack", "datapack exceeds portable text-fixture size; use scenario.ps1")
        raw = member.read_bytes()
        if len(raw) != size or b"\0" in raw:
            raise ValueError("strict datapack member must be complete text")
        raw.decode("utf-8-sig")
        files.append(member)
    if source / "pack.mcmeta" not in files:
        raise ValueError("strict datapack requires pack.mcmeta")
    if any(not any(d in f.parents for f in files) for d in dirs):
        raise OtherProfile("datapack", "empty datapack directory is not portable; use scenario.ps1")
    return source, tuple(sorted(files))


def strict_datapack_fixture(arg: str) -> tuple[Path, str, tuple[Path, ...]]:
    parts = arg.split()
    if len(parts) != 2 or not _DATAPACK_DEST.fullmatch(parts[1]) or _datapack_reserved(parts[1:]):
        raise ValueError("strict datapack requires a source and simple destination")
    source, members = strict_datapack_members(ROOT, parts[0])
    return source, parts[1], members


def bot_name_issue(name: str) -> str | None:
    """Mirror the owner's literal Java login name transport and name checks."""
    # SLoginStart writes a 16-byte bounded UTF-8 string (Rust str::len).
    # The owner login validator also refuses ASCII space and Unicode Cc.
    size = len(name.encode("utf-8"))
    if not 1 <= size <= 16:
        return f"botstart name has {size} UTF-8 bytes; Java login requires 1..16"
    if re.search(r"[ \x00-\x1f\x7f-\x9f]", name):
        return "botstart name contains a space or control character"
    return None


def read_strict_scenario(path: Path) -> tuple[list[str], dict[str, str | int]]:
    """Admit the same closed-world normal gameplay and bounded fixtures as the frozen importer."""
    expanded = []
    for n, raw in enumerate(path.read_text(encoding="utf-8-sig").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        parts = line.split(None, 1)
        if parts[0] != "steps":
            expanded.append((path.name, n, line))
            continue
        if len(parts) != 2 or not re.fullmatch(r"[a-z][a-z0-9_-]{0,79}", parts[1]):
            raise ValueError(f"{path.name}:{n}: invalid strict steps directive")
        helper = no_symlink_path(ROOT / "tests" / "fixtures" / "scenario-steps" / (parts[1] + ".txt"))
        for j, raw_step in enumerate(helper.read_text(encoding="utf-8-sig").splitlines(), 1):
            step = raw_step.strip()
            if not step or step.startswith("#"):
                continue
            expanded.append((f"scenario-steps/{helper.name}", j, step))
    booted, first_boot = False, False
    bot_started_this_boot = False
    configs, bots, datapacks = set(), set(), set()
    for index, (source, n, line) in enumerate(expanded):
        parts = line.split(None, 1)
        verb, arg = parts[0], parts[1] if len(parts) == 2 else ""
        if verb == "bot-await":
            raise ValueError(f"{source}:{n}: unknown bot-await; use await SECONDS PATTERN for bot output")
        if source != path.name and verb not in STRICT_HELPER_VERBS:
            hint = " (move this include into the parent scenario in the same order)" if verb == "steps" else ""
            raise ValueError(f"{source}:{n}: unsupported strict helper operation: {verb}{hint}")
        if verb in {"start-crash", "recover-crash", "await-crash", "crash"}:
            raise OtherProfile(verb, f"{source}:{n}: unsupported strict fast verb: {verb}")
        if verb not in STRICT_VERBS:
            raise ValueError(f"{source}:{n}: unsupported strict fast verb: {verb}")
        if verb == "mods":
            if first_boot or not arg or any(Path(x.replace("\\", "/")).suffix.lower() != ".mmc" for x in arg.split()):
                raise ValueError("strict fast scenarios require ordinary .mmc declarations before boot")
        elif verb in ("config-file", "config-update"):
            _, dest = strict_config_fixture(path, arg)
            key = os.path.normcase(dest)
            if (verb == "config-file" and (first_boot or key in configs or len(configs) >= 16)
                    or verb == "config-update" and (not booted or key not in configs)):
                raise ValueError("invalid strict config staging")
            if verb == "config-file" and any(
                    key.startswith(other + os.sep) or other.startswith(key + os.sep)
                    for other in configs):
                raise ValueError("overlapping strict config destinations")
            configs.add(key)
        elif verb == "datapack":
            if first_boot:
                raise OtherProfile("datapack", "late datapack requires scenario.ps1")
            _, dest, _ = strict_datapack_fixture(arg)
            if dest in datapacks or len(datapacks) >= 16:
                raise ValueError("duplicate or excessive strict datapack destination")
            datapacks.add(dest)
        elif verb == "start":
            if booted or arg not in ("", "frozen"):
                raise ValueError("unsupported strict fast boot sequence; use scenario.ps1")
            booted, first_boot = True, True
            bot_started_this_boot = False
        elif verb == "stop":
            if booted and arg == "keep":
                raise OtherProfile("stop keep", "unsupported strict fast stop sequence; use scenario.ps1")
            if not booted or arg:
                raise ValueError("unsupported strict fast stop sequence; use scenario.ps1")
            booted = False
        elif not booted and verb not in {"expect", "expect-all", "reject", "reject-log"}:
            raise ValueError("strict fast operation outside a running server; use scenario.ps1")
        if verb in {"expect", "expect-all", "await", "await-all", "await-cmd", "reject", "reject-log"}:
            try:
                _, _, command, patterns, _ = parse_assertion(verb, arg)
                if verb == "await-cmd":
                    issue = (item_replace_feedback_issue(command, patterns[0])
                             or uuid_cardinality_feedback_issue(command, patterns[0]))
                    if issue:
                        raise ValueError(issue)
                # The owner sends the completed sprint report only to connected
                # players. Before the first botstart in this boot, its immediate
                # console ACK is distinct from completion. Recognize only the two
                # observed literal wait forms after a direct positive sprint command.
                if (verb == "await" and not bot_started_this_boot and index
                        and re.fullmatch(r"cmd tick sprint [1-9][0-9]*t", expanded[index - 1][2])
                        and patterns[0] in (r"commands\.tick\.sprint\.report",
                                            r"(?:commands\.tick\.sprint\.report|Sprint completed with )")):
                    raise ValueError("actorless sprint completion report is player-only; wait for "
                                     "'The game is sprinting' ACK and verify completed game time separately")
            except ValueError as error:
                raise ValueError(f"{source}:{n}: {error}") from error
        elif verb == "probe":
            items = arg.split(None, 1)
            if len(items) != 2 or not re.fullmatch(r"[\w-]+", items[0]):
                raise ValueError("probe requires a name and read-only query")
        elif verb == "wait":
            seconds = float(arg)
            if not math.isfinite(seconds) or seconds < 0:
                raise ValueError("invalid scenario wait")
        elif verb in {"cmd", "bot", "botstart", "botselect"} and not arg:
            raise ValueError(f"{source}:{n}: {verb} needs an argument")
        elif verb == "botstart":
            if issue := bot_name_issue(arg):
                raise ValueError(f"{source}:{n}: {issue}")
            bots.add(arg)
            bot_started_this_boot = True
        elif verb == "bot" and arg.split(None, 1)[0] == "screen-upload":
            if source != path.name or not bots:
                raise ValueError(f"{source}:{n}: screen-upload requires a direct live bot scenario")
            strict_screen_upload_command(arg)
        elif (verb == "botselect" and arg not in bots) or (verb == "bot" and not bots):
            raise ValueError(f"{source}:{n}: {line[:120]} requires an earlier botstart for this bot")
    if not first_boot or booted:
        raise ValueError("strict fast scenarios require at least one explicit normal start and stop")
    return [line for _, _, line in expanded], authored_settings(path)


def validate_scenarios(paths):
    errors = []
    for path in paths:
        try:
            read_strict_scenario(path)
        except (OSError, ValueError) as exc:
            errors.append(f"{path}: {exc}")
    if errors:
        raise ValueError("\n".join(errors))


def item_replace_feedback_issue(command: str | None, pattern: str) -> str | None:
    """One impossible literal assertion, not a general command or display-name parser."""
    # Owner item.rs COMMANDS_ITEM_ENTITY_SET_SUCCESS_SINGLE always supplies
    # the target display name and a bracketed item name. Its en_us_java.json
    # translation is "Replaced a slot on %s with %s".
    match = re.fullmatch(r"\^?Replaced a slot on ([A-Za-z0-9_]{1,16})\$", pattern)
    if match is None or command is None:
        return None
    words = command.split(None, 6)
    if (len(words) == 7 and words[:3] == ["item", "replace", "entity"]
            and words[3] == match[1] and words[5] == "with"):
        return "item replace entity success includes ' with [item name]'; matcher ends at the player name"
    return None


def named_three_word_uuid_matcher(pattern: str) -> bool:
    """Recognize only the observed literal display prefix and exact three UUID words."""
    suffix = r" has the following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$"
    return (pattern.endswith(suffix)
            and re.fullmatch(r"\^?[A-Za-z0-9_](?:[A-Za-z0-9_ ]{0,62}[A-Za-z0-9_])?",
                             pattern[:-len(suffix)]) is not None)


def uuid_cardinality_feedback_issue(command: str | None, pattern: str) -> str | None:
    """The observed exact three-word matchers cannot match entity UUIDs."""
    if command is None or (pattern not in (
            r"following entity data: \[I;\s*-?\d+,\s*-?\d+,\s*-?\d+\]$",
            r"\[I; -?[0-9]+, -?[0-9]+, -?[0-9]+\]") and not named_three_word_uuid_matcher(pattern)):
        return None
    words = command.split(None, 3)
    if len(words) != 4 or words[:3] != ["data", "get", "entity"]:
        return None
    query = words[3].rsplit(None, 1)
    if len(query) != 2:
        return None
    target, field = query
    # Entity::write_nbt and ItemEntity::write_custom_nbt use put_uuid, whose
    # IntArray encoding has exactly four signed i32 words. Thrower is
    # optional; recognize only a direct item selector, not arbitrary NBT.
    if ((field == "UUID" and re.fullmatch(r"(?:[A-Za-z0-9_]{1,16}|@e\[.+\])", target))
            or (field == "Thrower" and re.fullmatch(r"@e\[type=minecraft:item(?:,.+)?\]", target))):
        return f"entity {field} needs 4 signed integer UUID IntArray entries; matcher requires three"
    return None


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
    if any(p.is_symlink() for p in (path, *path.parents)) or path.resolve() != path:
        raise ValueError(f"aliased path is not admitted: {path}")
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
            if _ordinary_bulk_archive(member):
                member = no_symlink_path(member)
                if not member.is_file():
                    raise ValueError(f"invalid .mmc package: {member}")
                key = _mod_archive_key(member.name)
                if key in selected:
                    raise ValueError(f"ambiguous archive name: {member.name}")
                selected[key] = member
        if not selected:
            raise ValueError(f"No .mmc archives in {root}")
    for source in mods or []:
        source = no_symlink_path(source)
        if source.suffix.lower() != ".mmc" or not source.is_file():
            raise ValueError("fast scenario accepts only existing .mmc package files")
        if mods_dir is not None:
            if _mod_archive_key(source.name) not in selected:
                raise ValueError(f"additional package is outside selected kit: {source}")
        elif _mod_archive_key(source.name) in selected and selected[_mod_archive_key(source.name)] != source:
            raise ValueError(f"duplicate package name: {source.name}")
        else:
            selected[_mod_archive_key(source.name)] = source
    for line in lines:
        parts = line.split(None, 1)
        if parts[0] != "mods":
            continue
        for name in parts[1].split():
            rel = Path(name.replace("\\", "/"))
            if mods_dir is not None:
                if _mod_archive_key(rel.name) not in selected:
                    raise ValueError(f"scenario package not in selected kit: {name}; use scenario.ps1")
                continue
            source = no_symlink_path(rel if rel.is_absolute() else ROOT / rel)
            if source.suffix.lower() != ".mmc" or not source.is_file():
                raise ValueError(f"scenario package not found: {name}")
            if _mod_archive_key(source.name) in selected and selected[_mod_archive_key(source.name)] != source:
                raise ValueError(f"duplicate package name: {source.name}")
            selected[_mod_archive_key(source.name)] = source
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


def registration_boot_failure(reason: str, lines: list[str]) -> str:
    """Annotate an existing failed boot from this boot's actual registration output."""
    for index, line in enumerate(lines):
        failed = REGISTRATION_BOOT_ERROR_RE.search(line.rstrip().removesuffix("\x1b[0m"))
        if not failed:
            continue
        module, code = failed.groups()
        detail = f"moddedmc: {module} failed to register (code {code})"
        if code == "2":
            observed = None
            for earlier in range(index):
                duplicate = DUPLICATE_CONTENT_BLOCK_RE.search(lines[earlier].rstrip().removesuffix("\x1b[0m"))
                if not duplicate or duplicate[1] != module:
                    continue
                block_id = duplicate[2]
                if len(block_id) > 120 or block_id.startswith("minecraft:"):
                    continue
                if observed is not None:
                    observed = None  # repeated or multiple records cannot identify a single observation
                    break
                observed = block_id
            if observed is not None:
                detail += f"; observed duplicate Content.add_block id={observed}"
        # Keep the exact ID before the old failure reason's bounded receipt tail.
        return f"{detail}; {reason}"
    return reason


def assert_loaded_packages(archives: list[Path], lines: list[str], required: int) -> str:
    def failure(reason):
        return RuntimeError(registration_boot_failure(reason, lines))

    pending = {archive.name for archive in archives if archive.suffix.lower() == ".mmc"}
    if len(pending) != required:
        raise failure(f"Expected {required} staged .mmc packages, found {len(pending)}")
    summary = None
    for line in lines:
        match = BOOT_PACKAGE_RE.search(line)
        if match:
            name = match[1].replace("\\", "/").rsplit("/", 1)[-1]
            if name not in pending:
                raise failure(f"Unexpected or repeated package: {name}")
            pending.remove(name)
        elif match := BOOT_COUNT_RE.search(line):
            if summary is not None or int(match[1]) != required:
                raise failure(f"Expected {required} loaded mods this boot; observed: {line}")
            summary = line
    if summary is None:
        raise failure("No package load summary this boot")
    if pending:
        raise failure("Missing packages: " + ", ".join(sorted(pending)))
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
        except (OSError, ValueError):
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


def stop_disposable_process(proc: subprocess.Popen[str], stream, timeout_s: float) -> tuple[int, bool]:
    """An explicit exploratory shortcut, never a successful normal-stop proof."""
    start = time.monotonic()
    if proc.poll() is not None or proc.stdin is None:
        raise RuntimeError("server was not live for disposable stop")
    cursor = stream.count()
    proc.stdin.write("stop\n")
    proc.stdin.flush()
    deadline = start + min(2.0, timeout_s)
    while time.monotonic() < deadline and proc.poll() is None:
        lines = stream.slice_from(cursor)
        if any(PLUGINS_UNLOADED_RE.search(line) for line in lines):
            if proc.poll() is None:
                proc.terminate()
                try:
                    return proc.wait(timeout=2), True
                except subprocess.TimeoutExpired:
                    proc.kill()
                    return proc.wait(timeout=5), True
            break
        cursor += len(lines)
        stream.wait_for_update(cursor, min(0.1, max(0.0, deadline - time.monotonic())))
    # No actual unload receipt: keep the full ordinary wait, not a forced pass.
    try:
        rc = proc.wait(timeout=max(0.0, start + timeout_s - time.monotonic()))
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)
        raise RuntimeError("server did not stop normally before timeout")
    if rc != 0:
        raise RuntimeError(f"server did not stop normally (exit {rc})")
    return rc, False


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


def _wait_assertion_window(
    stream: LineStream, cursor: int, seconds: float, compiled: list[re.Pattern[str]],
    probe_cmd: str | None, *, probe_interval_s: float, strict_proof: bool,
    send_probe, server_exited, clock=None,
) -> None:
    # Preserve the reviewed strict polling cadence. Generic console replies
    # are not command-correlated; faster retries can leave a successful reply
    # from the preceding query in the next assertion's window. This floor
    # mitigates the newly shortened interval, not arbitrary delayed replies.
    interval = max(0.25, probe_interval_s) if strict_proof else probe_interval_s
    clock = time.monotonic if clock is None else clock
    deadline = clock() + seconds
    next_probe = clock()
    while True:
        now = clock()
        if probe_cmd is not None and now >= next_probe:
            send_probe(probe_cmd)
            next_probe = now + interval
        new_lines = stream.slice_from(cursor)
        if all(any(rx.search(l) for l in new_lines) for rx in compiled):
            break
        if server_exited():
            break
        now = clock()
        if now >= deadline:
            break
        wait_s = deadline - now
        if probe_cmd is not None:
            wait_s = min(wait_s, max(0.005, next_probe - now))
        stream.wait_for_update(cursor + len(new_lines), wait_s)


def observed_replies(lines: list[str], *, limit: int = 6) -> list[str]:
    """Keep distinct replies from the assertion window, surfacing bot/mod errors and data replies first."""
    recent, relevant, errors = [], [], []
    for line in reversed(lines):
        reply = line.strip()[:240]
        if not reply or reply in recent or reply in relevant or reply in errors:
            continue
        low = reply.lower()
        if reply.startswith("[bot] error:") or ("moddedmc" in low and ("error" in low or "panic" in low or "failed" in low)):
            if len(errors) < limit:
                errors.append(reply)
        elif len(relevant) < limit and ("following entity data:" in reply or "following block data:" in reply):
            relevant.append(reply)
        elif len(recent) < limit:
            recent.append(reply)
        if len(errors) >= limit:
            break
    return (errors + relevant + recent)[:limit]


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
    cached: bool = False
    disposable: bool = False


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
    seed: str | None = None, view_distance: int | None = None,
    simulation_distance: int | None = None, max_players: int | None = None,
    default_seed: str | None = None, default_simulation_distance: int | None = None,
    required_mmc_count: int | None = None, compression: bool = False,
    keep_run_dir: bool = False, fail_fast: bool = False, quiet: bool = False,
    probe_interval_s: float = 0.10, strict_proof: bool = False, no_cache: bool = False,
) -> ScenarioResult:
    t0 = time.monotonic()
    actual_port = None
    try:
        strict_lines = None
        sources = []
        package_hashes = {}
        if strict_proof:
            strict_lines, authored = read_strict_scenario(scenario_path)
            sources = selected_packages(strict_lines, mods_dir, mods)
            if sources and not explicit_asset_mode(os.environ):
                raise ValueError("explicit local asset mode required; use scenario.ps1 for implicit asset discovery")
            package_hashes = package_digests(sources)
        else:
            authored = authored_settings(scenario_path)
        seed, view_distance, simulation_distance = resolve_settings(
            authored, seed, default_seed, view_distance, simulation_distance, default_simulation_distance, max_players)
        if required_mmc_count is not None and (type(required_mmc_count) is not int or not 1 <= required_mmc_count <= 65535):
            raise ValueError("invalid required .mmc count")
        if strict_proof and required_mmc_count is not None and len(sources) != required_mmc_count:
            raise ValueError(f"Expected {required_mmc_count} selected .mmc packages, found {len(sources)}")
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
    final_log_rejects: list[re.Pattern[str]] = []
    reader_threads: dict[subprocess.Popen[str], list[threading.Thread]] = {}
    cache_dir = (_scenario_cache_dir() if not strict_proof and required_mmc_count is None
                 and not no_cache and not keep_run_dir else None)
    cache_entry = None
    cache_key = None
    emitted_lines: list[str] = []
    disposable = False

    def emit(msg: str) -> None:
        if cache_dir is not None:
            emitted_lines.append(msg)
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
            th.join(timeout=_FINAL_REJECT_DRAIN_SECONDS)
            if th.is_alive():
                failures.append("process output did not drain after exit")

    def start_server(crash_boundary: str = "", during_recovery: bool = False, frozen: bool = False) -> None:
        nonlocal server_proc, cursor
        staged_dir = run_dir / "mods"
        if strict_proof:
            archives = staged_packages(staged_dir)
            current = package_digests(archives)
            if current != package_hashes:
                raise RuntimeError("staged package set or bytes differ from selected kit")
            expected = len(package_hashes)
        else:
            archives = sorted(p for p in staged_dir.glob("*") if p.is_file()) if staged_dir.is_dir() else []
            current = package_digests(archives)
            expected = required_mmc_count
        for name, digest in current.items():
            line = f"[mods] SHA256 {digest} {name}"
            stream.append(line)
            emit(line)
        if required_mmc_count is not None and sum(p.suffix.lower() == ".mmc" for p in archives) != required_mmc_count:
            raise RuntimeError(f"expected {required_mmc_count} .mmc packages in {staged_dir}")
        env = os.environ.copy()
        # Bound per-server worker pools when unset so concurrent lanes do not
        # oversubscribe shared hosts (callers can still override explicitly).
        try:
            import port_capacity as _pc
            _budget = str(_pc.server_thread_budget())
        except Exception:
            _budget = "2"
        env.setdefault("RAYON_NUM_THREADS", _budget)
        env.setdefault("TOKIO_WORKER_THREADS", _budget)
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
                        if strict_proof and server_proc.poll() is not None:
                            raise RuntimeError(registration_boot_failure("server exited during boot", stream.slice_from(first)))
                        if strict_proof or expected:
                            summary = assert_loaded_packages(archives, stream.slice_from(first), expected)
                            emit(f"  ok: {summary}")
                        if strict_proof:
                            # Only the validated boot emits this receipt, never an authored assertion.
                            emit(f"[scenario] strict-boot loaded-mmc-count={expected}")
                        cursor = first
                        return
                scanned += len(lines)
            if server_proc.poll() is not None:
                if not strict_proof:
                    for line in stream.slice_from(scanned):
                        if READY_RE.search(line):
                            if expected:
                                summary = assert_loaded_packages(archives, stream.slice_from(first), expected)
                                emit(f"  ok: {summary}")
                            cursor = first
                            return
                break
            stream.wait_for_update(scanned, min(0.25, max(0.0, deadline - time.monotonic())))
        reason = "server did not start"
        if strict_proof or expected:
            reason = registration_boot_failure(reason, stream.slice_from(first))
        raise RuntimeError(reason)

    def stop_server(timeout_s: float = 60.0, *, normal: bool = False, fast_disposable: bool = False) -> None:
        nonlocal server_proc, disposable
        if server_proc is None:
            if normal:
                raise RuntimeError("no scenario server to stop")
            return
        proc = server_proc
        try:
            if fast_disposable:
                rc, disposable = stop_disposable_process(proc, stream, timeout_s)
            else:
                rc = stop_process(proc, timeout_s, normal=normal)
        finally:
            if proc.poll() is not None:
                if proc.stdin:
                    try:
                        proc.stdin.close()
                    except OSError:
                        pass
                drain_process(proc)
                server_proc = None
            # If sending stop failed while the child remains live, the outer
            # cleanup must still own it and can retry or terminate it.
        if normal and not disposable:
            receipt = f"[scenario] normal-stop exit-code={rc}"
            stream.append(receipt)
            emit(receipt)
        elif fast_disposable and disposable:
            emit(f"[scenario] exploratory disposable-stop exit-code={rc}")

    def cleanup_all() -> None:
        for b in bots.values():
            if b.poll() is None:
                try:
                    if b.stdin:
                        b.stdin.write("quit\n")
                        b.stdin.flush()
                except OSError:
                    pass
        # Wait across all bots against a shared 3s deadline instead of serializing 3s per bot.
        bot_deadline = time.monotonic() + 3.0
        for b in bots.values():
            if b.poll() is None:
                rem = max(0.0, bot_deadline - time.monotonic())
                try:
                    b.wait(timeout=rem)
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
        if strict_proof:
            _stage_mods(run_dir, sources, copy=True)
            explicit_archives = {_mod_archive_key(path.name) for path in sources}
        else:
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

        expanded = strict_lines if strict_proof else expand_lines(scenario_path)
        if not strict_proof and any(line.split(None, 2)[:2] == ["bot", "screen-upload"] for line in expanded):
            raise ValueError("screen-upload requires live strict fast v3")
        final_reject_start = _trailing_reject_start(expanded)
        if cache_dir is not None:
            cached = False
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
                    record = json.loads(cache_entry.read_text(encoding="utf-8"))
                    cached = (isinstance(record, dict) and record.get("version") == 2
                              and record.get("key") == cache_key and isinstance(record.get("lines"), list))
            except (OSError, ValueError):
                cache_entry = None
            if cached:
                # A prior exploratory run is not new game, package or stop evidence.
                emit(f"[scenario] exploratory cache-hit {cache_key}; no server launched")
                claim.release(remove=True)
                release_port_pair(actual_port)
                return ScenarioResult(str(scenario_path), True, time.monotonic() - t0, [], cached=True)
        fast_shutdown_enabled = (not strict_proof and not keep_run_dir and required_mmc_count is None
                                 and os.environ.get("MMC_FAST_SHUTDOWN") == "1")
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
                if arg.split(None, 1)[:1] == ["screen-upload"]:
                    if not strict_proof:
                        raise ValueError("screen-upload requires live strict fast v3")
                    arg = strict_screen_upload_command(arg)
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
                    def send_probe(command):
                        assert server_proc is not None and server_proc.stdin is not None
                        server_proc.stdin.write(command + "\n")
                        server_proc.stdin.flush()

                    _wait_assertion_window(
                        stream, cursor, seconds, compiled, probe_cmd,
                        probe_interval_s=probe_interval_s, strict_proof=strict_proof,
                        send_probe=send_probe,
                        server_exited=lambda: server_proc is not None and server_proc.poll() is not None,
                    )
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
                        if not step_failed:
                            for reply in observed_replies(new_lines):
                                emit(f"  observed: {reply}")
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
                stop_server(normal=True, fast_disposable=fast_shutdown_enabled and is_terminal)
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
                if strict_proof:
                    continue  # Full strict kit was selected and copied before boot.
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
                if strict_proof:
                    dp_src, dest, members = strict_datapack_fixture(arg)
                    dp_dst = no_symlink_path(run_dir / "world" / "datapacks" / dest)
                    if server_proc is not None or dp_dst.exists():
                        raise RuntimeError("strict datapack destination is not fresh")
                    dp_dst.mkdir(parents=True)
                    for member in members:
                        target = no_symlink_path(dp_dst / member.relative_to(dp_src))
                        target.parent.mkdir(parents=True, exist_ok=True)
                        with member.open("rb") as source, target.open("xb") as out:
                            shutil.copyfileobj(source, out)
                else:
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
                    # The completed scenario includes output queued after exit.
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
                if strict_proof:
                    src_p, dest = strict_config_fixture(scenario_path, arg)
                    dst_p = no_symlink_path(run_dir / "config" / dest)
                    if verb == "config-update" and (server_proc is None or server_proc.poll() is not None or not dst_p.is_file()):
                        raise RuntimeError("config-update requires the live server and its staged regular target")
                    dst_p.parent.mkdir(parents=True, exist_ok=True)
                    fd, tmp = tempfile.mkstemp(prefix=".config-", dir=dst_p.parent)
                    try:
                        # Frozen inputs are read-only. Preserve the temporary file's own
                        # mode so a later atomic update can replace it on Windows.
                        with os.fdopen(fd, "wb") as staged, src_p.open("rb") as source:
                            shutil.copyfileobj(source, staged)
                        os.replace(tmp, dst_p)
                    finally:
                        Path(tmp).unlink(missing_ok=True)
                else:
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
        if server_proc is not None and not failures:
            failures.append("server had no explicit normal stop or expected exit")
        cleanup_all()
        all_lines = stream.slice_from(0)
        # Every stopped process is already drained by the common ownership
        # path, including prior boots and bots. A reader timeout is a failure
        # even when the forbidden line arrives too late for this final scan.
        for rx in final_log_rejects:
            matched = next((line for line in all_lines if rx.search(line)), None)
            if matched is not None:
                failures.append(f"reject-log matched forbidden line: {matched}")
                if fail_fast:
                    break
        for be in missing_bot_expects(bot_expects, all_lines):
            failures.append(f"bot expect unacknowledged: {be}")
        if strict_proof or required_mmc_count is not None:
            failures.extend(line for line in all_lines if REGISTRATION_FAILURE_RE.search(line))
        if strict_proof:
            if package_digests(staged_packages(run_dir / "mods")) != package_hashes:
                failures.append("staged package set or bytes changed during gameplay")
            if package_digests(selected_packages(strict_lines, mods_dir, mods)) != package_hashes:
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
            if not keep_run_dir:
                for bulky in ("world", "mods"):
                    target = run_dir / bulky
                    if target.is_dir() and not target.is_symlink():
                        shutil.rmtree(target, ignore_errors=True)
            claim.release()
        else:
            claim.release(remove=True)
    except (OSError, ValueError) as exc:
        failures.append(f"run directory cleanup failed: {exc}")
    finally:
        release_port_pair(actual_port)
    if not failures and not disposable and cache_entry is not None:
        try:
            cache_entry.parent.mkdir(parents=True, exist_ok=True)
            tmp_cache = cache_entry.with_suffix(f".{os.getpid()}.{threading.get_ident()}.tmp")
            try:
                tmp_cache.write_text(json.dumps({"version": 2, "key": cache_key, "lines": emitted_lines}),
                                     encoding="utf-8")
                os.replace(tmp_cache, cache_entry)
            finally:
                tmp_cache.unlink(missing_ok=True)
        except OSError:
            pass
    return ScenarioResult(str(scenario_path), not failures, time.monotonic() - t0, failures, log_path_str,
                          disposable=disposable)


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
    parser.add_argument("--default-seed", default=None)
    parser.add_argument("--view-distance", type=int, default=None)
    parser.add_argument("--simulation-distance", type=int, default=None)
    parser.add_argument("--default-simulation-distance", type=int, default=None)
    parser.add_argument("--max-players", type=int, default=None)
    parser.add_argument("--required-mmc-count", type=int, default=None)
    parser.add_argument("--compression", action="store_true")
    parser.add_argument("--fail-fast", action="store_true")
    parser.add_argument("--keep-run-dir", action="store_true")
    parser.add_argument("--no-cache", action="store_true", help="disable exploratory legacy result cache")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--strict-proof", action="store_true")
    parser.add_argument("--validate-only", action="store_true")
    parser.add_argument("--warm", action="store_true",
                        help="use Tier 1 persistent warm server pool when scenario is warm-eligible (Tier 2 cold otherwise)")
    parser.add_argument("--tier", choices=("auto", "warm", "cold"), default=None,
                        help="execution tier: auto (warm pool for isolated probes, cold for boot/persistence), warm, or cold")
    parser.add_argument("--warm-pool-dir", default=None,
                        help="optional warm server pool directory (defaults to shared queue warm-pool)")
    parser.add_argument("-j", "--jobs", type=int, default=1)
    parser.add_argument("-q", "--quiet", action="store_true")
    args = parser.parse_args(argv)
    if args.self_test:
        a, b = "expect slot 0 minecraft:air 0", "expect riding ravager"
        lines = ["ok: unrelated", "PASS", "[bot] expect inventory", "[bot] did: " + a]
        if (not BOT_EXPECT_RE.match(a) or BOT_EXPECT_RE.match("expected")
                or missing_bot_expects([a, a, b], lines) != [a, b]
                or missing_bot_expects([a, b], lines + ["[bot] did: " + b])):
            raise RuntimeError("strict bot expect self-test failed")
        print("bot expect self-test passed")
        print(STRICT_PROOF_MARKER)
        return 0
    if not args.scenarios:
        parser.error("the following arguments are required: scenarios")
    if args.validate_only:
        try:
            validate_scenarios(ROOT / item for item in args.scenarios)
        except (OSError, ValueError) as exc:
            parser.error(str(exc))
        print("strict fast scenario preflight passed")
        return 0
    if args.jobs < 1:
        parser.error("--jobs must be positive")
    if len(args.scenarios) > 1 and (args.port is not None or args.run_dir is not None):
        parser.error("multiple scenarios require separate automatic port pairs and run directories")
    if args.strict_proof and (args.quiet or len(args.scenarios) > 1) and not args.keep_run_dir:
        parser.error("strict quiet or multi-scenario runs must retain per-case logs with --keep-run-dir; "
                     "use native_batch v3 for isolated parallel proof without retaining worlds")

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
        max_players=args.max_players, compression=args.compression,
        keep_run_dir=args.keep_run_dir, fail_fast=args.fail_fast, quiet=quiet,
        required_mmc_count=args.required_mmc_count, strict_proof=args.strict_proof, no_cache=args.no_cache,
    )
    use_warm = (args.warm or args.tier in ("auto", "warm")) and not args.strict_proof and args.tier != "cold"
    if use_warm:
        import port_warm_pool as wp
        pool_dir = Path(args.warm_pool_dir) if args.warm_pool_dir else None
        forced_tier = "warm" if args.tier == "warm" else None
        # Prefer the persistent daemon when running; otherwise run a batch-local warm pool.
        daemon_live = False
        if pool_dir is not None or os.environ.get("MMC_WARM_POOL_DIR") or os.environ.get("MMC_PORT_QUEUE_DIR"):
            try:
                daemon_live = bool(wp.rpc_call(pool_dir, {"op": "status"}, timeout=2.0).get("ok"))
            except (OSError, ValueError, RuntimeError):
                daemon_live = False
        warm_results: list[ScenarioResult] = []
        warm_hits = 0
        cold_runs = 0
        local_pool = None if daemon_live else wp.WarmServerPool(pool_dir, enable_watchdog=False)
        try:
            for sp in scenario_paths:
                if daemon_live:
                    res = wp.rpc_call(pool_dir, {
                        "op": "run_native_scenario",
                        "scenario": str(sp.resolve()),
                        "server_exe": str(server_exe.resolve()),
                        "bot_exe": str(bot_exe.resolve()),
                        "mods": [str(m.resolve()) for m in mods],
                        "mods_dir": str(mods_dir.resolve()) if mods_dir else None,
                        "seed": args.seed,
                        "view_distance": args.view_distance,
                        "simulation_distance": args.simulation_distance,
                        "compression": args.compression,
                        "strict_proof": args.strict_proof,
                        "tier": forced_tier,
                    })
                else:
                    assert local_pool is not None
                    res = local_pool.run_native_scenario(
                        sp, server_exe=server_exe, bot_exe=bot_exe, mods=mods, mods_dir=mods_dir,
                        seed=args.seed, view_distance=args.view_distance,
                        simulation_distance=args.simulation_distance, compression=args.compression,
                        strict_proof=args.strict_proof, forced_tier=forced_tier,
                        fail_fast=args.fail_fast, quiet=quiet,
                    )
                if res.get("warm_hit"):
                    warm_hits += 1
                if res.get("tier") == "cold":
                    cold_runs += 1
                warm_results.append(ScenarioResult(
                    str(sp), bool(res.get("ok")), float(res.get("elapsed_s", 0.0)),
                    list(res.get("failures") or ([] if res.get("ok") else [res.get("error", "warm run failed")])),
                    res.get("log_path"),
                ))
        finally:
            if local_pool is not None:
                local_pool.shutdown()
        total_s = time.monotonic() - t_start
        failed = [r for r in warm_results if not r.passed]
        for r in sorted(warm_results, key=lambda x: x.scenario):
            state = "PASS" if r.passed else "FAIL"
            print(f"[{state}] {Path(r.scenario).name} ({r.elapsed_s:.2f}s)")
            for fmsg in r.failures:
                print(f"  - {fmsg}")
        print(f"Summary: {len(warm_results) - len(failed)}/{len(warm_results)} passed in {total_s:.2f}s "
              f"(warm_hits={warm_hits}, cold_runs={cold_runs})")
        return 1 if failed else 0
    if jobs == 1:
        results = [run_scenario(sp, **kwargs) for sp in scenario_paths]
    else:
        with ThreadPoolExecutor(max_workers=jobs) as pool:
            futs = [pool.submit(run_scenario, sp, **kwargs) for sp in scenario_paths]
            results = [fut.result() for fut in as_completed(futs)]
    total_s = time.monotonic() - t_start
    failed = [r for r in results if not r.passed]
    for r in sorted(results, key=lambda x: x.scenario):
        state = ("FAIL" if not r.passed else "CACHED" if r.cached else "DISPOSABLE" if r.disposable else "PASS")
        print(f"[{state}] {Path(r.scenario).name} ({r.elapsed_s:.2f}s)")
        for fmsg in r.failures:
            print(f"  - {fmsg}")
        if r.log_path:
            print(f"  log: {r.log_path}")
    cached, disposable = sum(r.cached for r in results), sum(r.disposable for r in results)
    exploration = f"; exploratory cache={cached}, disposable={disposable} (not fresh normal proof)" if cached or disposable else ""
    print(f"Summary: {len(results) - len(failed)}/{len(results)} passed in {total_s:.2f}s (jobs={jobs}){exploration}")
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
