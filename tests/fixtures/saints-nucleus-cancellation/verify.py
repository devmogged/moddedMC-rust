#!/usr/bin/env python3
"""Verify the opt-in Nucleus cancellation scenario's actual identity/clock receipts."""

import argparse
import hashlib
from pathlib import Path
import re
import struct

HERE = Path(__file__).resolve().parent
SCENE = HERE / "scenario.txt"
LIMIT = 64 << 20
# Current native server/world/file-manager disk errors, not unrelated socket flush messages.
STORAGE_FAILURE = re.compile(
    r"Failed to save|Failed flushing (?:chunk data|entity data|due regions)"
    r"|Failed syncing idle regions|Failed writing Chunk to disk|Failed writing region file"
    r"|Failed to join map save task(?::| during shutdown:)"
)
PACKAGE_LIMIT = 512 << 20
ANSI = re.compile(r"\x1b\[[0-9;]*m")
BYTE_LIST = re.compile(r"\[(-?\d+b(?:,\s*-?\d+b){15})\]$")
UUID = re.compile(r"following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\]$")
CLOCK = re.compile(r"The game time is (\d+) tick\(s\)$")
COMPLETED = re.compile(r"Completed overworld game time ([1-9][0-9]*): (0|[1-9][0-9]*) tick\(s\)$")
COMPLETED_TOKENS = (101, 102, 103, 104)
LONG = re.compile(r"(\d+)L$")
PACKAGED = re.compile(r"\[scenario\] packaged-assets-only: 2 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$")
INFO = r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?"
READY = re.compile(INFO + r"Started server; took(?:\s|$)")
PACKAGE_LOADED = re.compile(INFO + r"moddedmc: loaded (\S+) \S+ from (.+)$")
LOAD_SUMMARY = re.compile(INFO + r"moddedmc: loaded (\d+) mods in ")
SERVER_MARKER = re.compile(INFO + r"\[Not Secure\] .+ (NC_[A-Z_]+)$")
A = "1026 200 1027"
B = "1033 200 1033"
MARKERS = ("NC_OWNER", "NC_STARTED", "NC_SPAWNED", "NC_ACTUAL_MEMBER",
           "NC_PRE_CANCEL", "NC_CANCELLED", "NC_COLD")
FIXED = {2: bytes([2] * 16), 3: bytes([3] * 16)}
QUERIES = {
    "data get entity tester UUID": ("player", None, "uuid"),
    "data get entity @e[tag=nc_owned,limit=1] UUID": ("member", None, "uuid"),
    "time query gametime": ("clock", None, "clock"),
    **{f"tick query completed {token}": ("completed", token, "completed_clock")
       for token in COMPLETED_TOKENS},
    f"data get block {A} owner": ("owner", A, "bytes"),
    f"data get block {A} next_action": ("next", A, "long"),
    f"data get block {A} members[0]": ("first", A, "bytes"),
    f"data get block {A} members[1]": ("foreign", A, "bytes"),
    f"data get block {A} members[2]": ("other", A, "bytes"),
    f"data get block {B} members[0]": ("other_nucleus", B, "bytes"),
    f"data get block {A} cooldown_until": ("cooldown", A, "long"),
    f"data get block {A} members": ("empty", A, "empty"),
}
EXPECTED_BOOTS = {
    "player": [1], "member": [1], "clock": [1, 1, 1, 1], "completed": [1, 1, 1, 1],
    "owner": [1, 1, 2], "next": [1], "first": [1, 1],
    "foreign": [1], "other": [1], "other_nucleus": [1, 1, 2],
    "cooldown": [1, 2], "empty": [1, 2],
}


def directives():
    return [s.strip() for s in SCENE.read_text(encoding="utf-8").splitlines()
            if s.strip() and not s.lstrip().startswith("#")]


def block_value(line, pos):
    prefix = ", ".join(pos.split()) + " has the following block data: "
    if prefix not in line:
        raise ValueError("wrong block receipt")
    return line.rsplit(prefix, 1)[1]


def parse_value(line, pos, kind):
    if "[bot]" in line:
        raise ValueError("bot quote is not a native console receipt")
    if kind == "uuid":
        match = UUID.search(line)
        if match is None:
            raise ValueError("wrong entity UUID reply")
        values = tuple(int(v) for v in match.groups())
        if not any(values) or any(v < -(1 << 31) or v >= 1 << 31 for v in values):
            raise ValueError("invalid native UUID")
        return struct.pack(">iiii", *values)
    if kind == "clock":
        match = CLOCK.search(line)
        if match is None or not 0 <= int(match[1]) < (1 << 31) - 1200:
            raise ValueError("invalid measured native clock")
        return int(match[1])
    if kind == "completed_clock":
        match = COMPLETED.fullmatch(line)
        if (match is None or int(match[1]) != pos or
                not 0 <= int(match[2]) < (1 << 31) - 1200):
            raise ValueError("invalid native completed-clock receipt")
        return int(match[1]), int(match[2])
    value = block_value(line, pos)
    if kind == "empty":
        if value != "[]":
            raise ValueError("cancelled membership is not empty")
        return None
    if kind == "long":
        match = LONG.fullmatch(value)
        if match is None or not 0 <= int(match[1]) < (1 << 63):
            raise ValueError("invalid native long field")
        return int(match[1])
    match = BYTE_LIST.fullmatch(value)
    if match is None:
        raise ValueError("not a sixteen-element signed-byte list")
    numbers = [int(x[:-1]) for x in match[1].split(",")]
    if any(not -128 <= x <= 127 for x in numbers):
        raise ValueError("out-of-range signed UUID byte")
    return bytes(x & 255 for x in numbers)


def verify_packages(log, expected):
    """Retain each actual ready-to-normal-stop raw response epoch."""
    if re.fullmatch(r"[0-9a-f]{64}", expected) is None:
        raise ValueError("invalid expected package digest")
    pending = False
    state = 0
    loaded = summary = False
    epochs = []
    for raw in log.decode("utf-8-sig").splitlines():
        line = ANSI.sub("", raw).strip()
        if re.search(r"moddedmc: (?:using local |cannot read local asset JAR|\S+(?:: registration failed| failed to register))"
                     r"|panicked|could not register|\[bot\] error", line, re.IGNORECASE):
            raise ValueError("forbidden native log admission/failure")
        if STORAGE_FAILURE.search(line):
            raise ValueError("native storage failure in actual log")
        if line.startswith("[mods] SHA256 "):
            match = re.fullmatch(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) saints-dragons\.mmc", line)
            if state or pending or match is None or match[1].lower() != expected:
                raise ValueError("wrong or repeated actual package stamp")
            pending = True
        elif line.startswith("[scenario] packaged-assets-only="):
            if (state or not pending or len(epochs) >= 2 or
                    line != f"[scenario] packaged-assets-only=1 boot={len(epochs) + 1}"):
                raise ValueError("missing/misplaced actual package stamp")
            pending = False
            state = 1
            loaded = summary = False
            epochs.append([])
        elif match := PACKAGE_LOADED.fullmatch(line):
            name, path = match.groups()
            if (state != 1 or loaded or name != "saints-dragons" or
                    re.split(r"[/\\]", path)[-1] != "saints-dragons.mmc"):
                raise ValueError("wrong or repeated actual loaded package")
            loaded = True
        elif match := LOAD_SUMMARY.match(line):
            if state != 1 or summary or match[1] != "1":
                raise ValueError("wrong actual package count")
            summary = True
        elif READY.match(line):
            if state != 1 or not loaded or not summary:
                raise ValueError("missing/repeated native readiness")
            state = 2
        elif line.startswith("[scenario] normal-stop exit-code="):
            if state != 2 or line != "[scenario] normal-stop exit-code=0":
                raise ValueError("missing/failed actual normal stop")
            state = 0
        elif state == 2:
            epochs[-1].append(line)
    if state or pending or len(epochs) != 2:
        raise ValueError("expected two complete actual normal boot epochs")
    return epochs


def verify(transcript, log, package_sha):
    epochs = verify_packages(log, package_sha)
    raw_cursor = [0, 0]
    expected = directives()
    seen = []
    markers = []
    values = {name: [] for name in EXPECTED_BOOTS}
    boots = []
    active_boot = None
    boot = 0
    pending = None
    packaged = []
    passed = 0
    for raw in transcript.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith("FAIL:"):
            raise ValueError("failed scenario step")
        if line.startswith("> "):
            if pending is not None:
                raise ValueError("missing command-owned reply")
            directive = line[2:]
            if len(seen) >= len(expected) or directive != expected[len(seen)]:
                raise ValueError("transcript did not execute the exact authored scene")
            seen.append(directive)
            if directive == "start":
                if active_boot is not None:
                    raise ValueError("overlapping starts")
                boot += 1
                active_boot = boot
                boots.append("start")
            elif directive == "stop":
                if active_boot is None:
                    raise ValueError("stop before start")
                active_boot = None
                boots.append("stop")
            elif directive.startswith(("await ", "await-cmd ")):
                verb, _, expectation = directive.split(" ", 2)
                query_info = None
                if verb == "await-cmd":
                    expectation, query = expectation.split(" && ", 1)
                    if query in QUERIES:
                        query_info = QUERIES[query]
                    elif query.startswith("execute ") and query.rsplit(" run say ", 1)[-1] in MARKERS:
                        query_info = ("marker", None, query.rsplit(" run say ", 1)[-1])
                if active_boot is None:
                    raise ValueError("receipt outside a boot")
                pending = (expectation, query_info)
            continue
        if line.startswith("ok:") and pending is not None:
            expectation, info = pending
            pending = None
            reply = line[3:].strip()
            if re.search(expectation, reply, re.IGNORECASE) is None:
                raise ValueError("actual reply did not match its authored command")
            index = active_boot - 1
            try:
                matched = epochs[index].index(reply, raw_cursor[index])
            except ValueError as error:
                raise ValueError("transcript reply absent/out of order in actual ready boot") from error
            raw_cursor[index] = matched + 1
            if info is None:
                continue
            name, pos, kind = info
            if name == "marker":
                match = SERVER_MARKER.fullmatch(reply)
                if match is None or match[1] != kind:
                    raise ValueError("wrong native marker")
                markers.append((active_boot, kind))
            else:
                values[name].append((active_boot, parse_value(reply, pos, kind)))
        elif match := PACKAGED.fullmatch(line):
            if active_boot is not None:
                raise ValueError("packaged receipt before stop")
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            if active_boot is not None:
                raise ValueError("scenario passed before stop")
            passed += 1
    if (seen != expected or pending is not None or active_boot is not None or
            boots != ["start", "stop"] * 2 or passed != 1):
        raise ValueError("incomplete or reordered actual scene")
    if packaged != [hashlib.sha256(log).hexdigest()]:
        raise ValueError("missing/mismatched complete native log receipt")
    if markers != list(zip([1] * 6 + [2], MARKERS)):
        raise ValueError("missing or misplaced native marker")
    if any([b for b, _ in values[k]] != expected_boots
           for k, expected_boots in EXPECTED_BOOTS.items()):
        raise ValueError("wrong actual read counts or boot")
    data = {k: [v for _, v in reads] for k, reads in values.items()}
    owner = data["player"][0]
    member = data["member"][0]
    if (owner == member or owner in FIXED.values() or member in FIXED.values()
            or data["owner"] != [owner] * 3 or data["first"] != [member] * 2):
        raise ValueError("actual owner or spawned member UUID custody changed")
    if (data["foreign"] != [FIXED[2]] or data["other"] != [FIXED[3]]
            or data["other_nucleus"] != [FIXED[3]] * 3):
        raise ValueError("authored foreign UUID or other nucleus membership changed")
    if data["completed"] != list(zip(COMPLETED_TOKENS, data["clock"], strict=True)):
        raise ValueError("completed-clock token or age differs from adjacent measured clock")
    start, spawned, before, after = data["clock"]
    if (data["next"] != [start + 220] or spawned != start + 225
            or before != spawned or after != before
            or data["cooldown"] != [after + 1200] * 2
            or data["empty"] != [None, None]):
        raise ValueError("wrong actual timing or cancelled membership")
    return owner, member, after


def read(path):
    if not 0 < path.stat().st_size <= LIMIT:
        raise ValueError("missing or oversized transcript/log")
    with path.open("rb") as source:
        data = source.read(LIMIT + 1)
    if len(data) > LIMIT:
        raise ValueError("oversized transcript/log")
    return data


def package_digest(path):
    if not 0 < path.stat().st_size <= PACKAGE_LIMIT:
        raise ValueError("missing or oversized package")
    with path.open("rb") as source:
        digest = hashlib.sha256()
        size = 0
        for chunk in iter(lambda: source.read(1 << 20), b""):
            size += len(chunk)
            if size > PACKAGE_LIMIT:
                raise ValueError("oversized package")
            digest.update(chunk)
    return digest.hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    sha = package_digest(args.package)
    owner, member, tick = verify(read(args.transcript).decode("utf-8-sig"), read(args.log), sha)
    print(f"Actual owner {owner.hex()}, spawned member {member.hex()}, cancellation game time {tick}")
    print(f"Both normal boots used package SHA256={sha}; actual foreign identities and cold membership retained.")


if __name__ == "__main__":
    main()
