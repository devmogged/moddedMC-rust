#!/usr/bin/env python3
"""Check retained displaced-patrol-wait receipts. This never launches a game."""
import argparse
from decimal import Decimal
import hashlib
from pathlib import Path
import re
import struct

from check_native_brewing_revision import READY, STOP, expectation, lines, read, steps

ROOT = Path(__file__).resolve().parents[1]
SCENE = ROOT / "tests/fixtures/recruits-displaced-patrol-wait/scenario.txt"
SETUP = ROOT / "tests/fixtures/scenario-steps/recruits-specialist-noble.txt"
HASH = re.compile(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) recruits\.mmc$")
LOAD = re.compile(r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?moddedmc: loaded recruits 0\.1\.0 from (?:.+[/\\])?recruits\.mmc$")
SUMMARY = re.compile(r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?moddedmc: loaded 1 mods in .+$")
FORBIDDEN = re.compile(r"moddedmc: (?:using local |cannot read local asset JAR)|panic|duplicate.*uuid|"
                       r"failed to restore|failed to register|\[bot\] error",
                       re.IGNORECASE)
REPORT = re.compile(r"\[scenario\] packaged-assets-only: 1 complete normal boots, "
                    r"0 local asset JAR admission/failure lines, log SHA256=([0-9a-fA-F]{64})$")
PASS = re.compile(r"all checks passed; log: .+[/\\]scenario\.log$")
TIME_QUERY = "execute in minecraft:overworld run time query gametime"
CLOCK = re.compile(r"The game time is ([0-9]+) tick\(s\)$")
UUID = re.compile(r"following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\s*\]$")
NUMBER = r"[-+]?[0-9]+(?:\.[0-9]+)?(?:[Ee][-+]?[0-9]+)?"
POS = re.compile(r"following entity data: \[\s*(" + NUMBER + r")d,\s*(" + NUMBER
                 + r")d,\s*(" + NUMBER + r")d\s*\]$")
PREFIX = re.compile(r"following entity data: \[B;\s*((?:-?\d+b,\s*){128})<\.\.\.>\]$")
BYTE = re.compile(r"following entity data: (-?\d+)b$")
MARKER = re.compile(r"say (PWAIT_[A-Z]+)$")
PHASES = ("PWAIT_BASE", "PWAIT_DISPLACED", "PWAIT_WAITED", "PWAIT_NEXT")
CLOCKS = (40, 0, 80, 480)
INDEXES = (-33, -73, -72, -71, -70, *range(-41, -33))
ACTOR = ('@e[type=minecraft:villager,tag=patrol_wait_leader,limit=1,'
         'nbt={data:{moddedmc:{mob:"recruits:patrol_leader"}}}]')
COUNT = "execute if entity " + ACTOR.replace(",limit=1,", ",")
STATE = "data get entity " + ACTOR + " data.moddedmc.state"
ID = "data get entity " + ACTOR + " UUID"
POSITION = "data get entity " + ACTOR + " Pos"
QUERIES = (TIME_QUERY, COUNT, ID, POSITION, STATE,
           *(f"{STATE}[{index}]" for index in INDEXES))


def byte(value):
    value = int(value)
    if not -128 <= value <= 127:
        raise ValueError("not a saved signed byte")
    return value & 255


def identity(response):
    match = UUID.search(response)
    values = tuple(map(int, match.groups())) if match else ()
    if not any(values) or not all(-(2**31) <= value < 2**31 for value in values):
        raise ValueError("invalid actual actor UUID")
    return struct.pack(">4i", *values)


def position(response):
    match = POS.search(response)
    if not match:
        raise ValueError("missing actual actor position")
    return tuple(map(Decimal, match.groups()))


def route_state(prefix, indexed, owner):
    """Fixture-specific v27 wrapping v11, not a general Recruits state decoder.

    The data command deliberately folds after 128 bytes. Its actual indexed
    ByteArray path reads separately obtain the route's tail from frozen state.
    """
    match = PREFIX.search(prefix)
    if not match or len(indexed) != len(INDEXES):
        raise ValueError("missing exact folded saved state prefix/indexed reads")
    data = bytes(byte(value) for value in re.findall(r"(-?\d+)b", match[1]))
    group = bytearray(owner)
    group[14] ^= 0xA7
    group[15] ^= 11  # blue
    if (data[:5] != b"RC\x1b\x08\x01" or data[5:21] != owner or data[21] != 1
            or data[22:38] != group or data[38:40] != b"\0\x03"
            or data[82] != 11 or int.from_bytes(data[83:85], "little") <= 43):
        raise ValueError("wrong canonical hired blue passive land route state/codec")
    values = [byte(match[1]) for response in indexed
              if (match := BYTE.search(response))]
    if len(values) != len(INDEXES):
        raise ValueError("missing actual indexed state byte")
    inner, index, flags, remaining, high, *route_id = values
    route_id = int.from_bytes(bytes(route_id), "little")
    if inner != 11 or flags != 0x6A or index not in (0, 1) or high or not 1 <= remaining <= 20 or not route_id:
        raise ValueError("wrong saved active route flags, index, wait or persistent ID")
    return (index, remaining, route_id, data[83:128])


def verify_wait(phases, initial_time, owner, actor):
    if actor == owner or len(phases) != len(PHASES):
        raise ValueError("wrong paid actor identity or missing phase")
    clocks, positions, routes = [], [], []
    for phase, responses in zip(PHASES, phases):
        if len(responses) != len(QUERIES):
            raise ValueError("missing phase readback")
        clock = CLOCK.fullmatch(responses[0])
        if not clock or responses[1] != "Test passed. Count: 1" or identity(responses[2]) != actor:
            raise ValueError("wrong phase clock, actor count or original UUID")
        clocks.append(int(clock[1]))
        pos = position(responses[3])
        positions.append(pos)
        routes.append(route_state(responses[4], responses[5:], owner))
    if tuple(after - before for before, after in zip([initial_time, *clocks], clocks)) != CLOCKS:
        raise ValueError("wrong actual frozen clock increments")
    base, displaced, waited, next_leg = routes
    if (not 16 <= base[1] <= 20 or base[0] != 0 or displaced != base
            or waited != (0, base[1] - 4, *base[2:]) or next_leg[0] != 1
            or next_leg[2:] != base[2:]):
        raise ValueError("original saved active wait did not decrement in place and advance once")
    def near(value, target, radius_squared):
        return sum((a - b)**2 for a, b in zip(value, map(Decimal, target))) <= Decimal(radius_squared)
    first, moved, still, final = positions
    if (not near(first, ("1034.5", "101", "1025.5"), "5")
            or moved != tuple(map(Decimal, ("1037.5", "101", "1025.5")))
            or not near(still, ("1037.5", "101", "1025.5"), "0.25")
            or not near(final, ("1046.5", "101", "1025.5"), "5.0176")):
        raise ValueError("original actor reacquired the old waypoint or did not take the next leg")
    return {"actor_uuid": actor.hex(), "owner_uuid": owner.hex(), "route_id": base[2],
            "waits": [route[1] for route in routes], "ticks": CLOCKS,
            "positions": [tuple(map(str, pos)) for pos in positions]}


def native_boot(raw, package_sha):
    # Match actual admission before readiness, one complete normal stop, no fallback.
    if not re.fullmatch(r"[0-9a-f]{64}", package_sha):
        raise ValueError("expected independently measured package SHA256")
    staged = marked = ready = stopped = False
    loaded = summary = None
    active = []
    for line in lines(raw.decode("utf-8-sig")):
        if FORBIDDEN.search(line):
            raise ValueError("asset fallback or native failure")
        if line.startswith("[mods] SHA256 "):
            match = HASH.fullmatch(line)
            if staged or marked or ready or stopped or not match or match[1].lower() != package_sha:
                raise ValueError("unexpected staged package")
            staged = True
        elif line.startswith("[scenario] packaged-assets-only="):
            if not staged or marked or ready or stopped or line != "[scenario] packaged-assets-only=1 boot=1":
                raise ValueError("unexpected native boot marker")
            marked = True
        elif "moddedmc: loaded " in line and " from " in line:
            if not marked or ready or stopped or loaded or not LOAD.fullmatch(line):
                raise ValueError("unexpected native package admission")
            loaded = line
        elif re.search(r"moddedmc: loaded \d+ mods in ", line):
            if not loaded or ready or stopped or summary or not SUMMARY.fullmatch(line):
                raise ValueError("unexpected native package count")
            summary = line
        elif READY.match(line):
            if not summary or ready or stopped:
                raise ValueError("native ready without exact admission")
            ready = True
        elif line.startswith("[scenario] normal-stop exit-code="):
            if not ready or stopped or line != STOP:
                raise ValueError("unexpected or failed native normal stop")
            stopped = True
        elif ready and not stopped:
            active.append(line)
    if not stopped:
        raise ValueError("missing complete native boot")
    return loaded, summary, active


def scenario_steps():
    expected = steps(SCENE.read_text(encoding="utf-8"))
    if expected.count("steps recruits-specialist-noble") != 1:
        raise ValueError("wrong fixed source setup")
    where = expected.index("steps recruits-specialist-noble")
    return expected[:where] + steps(SETUP.read_text(encoding="utf-8")) + expected[where+1:]


def verify(transcript, raw, package_sha):
    expected = scenario_steps()
    loaded, summary, active = native_boot(raw, package_sha)
    log_sha = hashlib.sha256(raw).hexdigest()
    pending = phase = previous = owner = actor = initial = None
    seen = cursor = starts = stops = successes = 0
    staged = report = startup_ack = loaded_ack = False
    phases = []
    for line in lines(transcript):
        if line.startswith("FAIL:") or "check(s) failed;" in line:
            raise ValueError("failed scenario transcript")
        if line.startswith("> "):
            if pending is not None or seen >= len(expected) or line[2:] != expected[seen]:
                raise ValueError("missing acknowledgement or changed literal scenario")
            step = line[2:]
            seen += 1
            if step == "start":
                starts += 1
                pending = ("load", None, None)
            elif step == "stop":
                stops += 1
            elif step.startswith("reject-log "):
                pending = ("reject", None, None)
            elif step == "expect moddedmc: loaded recruits":
                pending = ("admission", None, None)
            elif check := expectation(step):
                pattern, query = check
                if query is None and previous and previous.startswith("cmd "):
                    query = previous[4:]
                pending = ("await", pattern, query)
            if phase is not None and pending and pending[0] == "await" and pending[2] != QUERIES[len(phase)]:
                raise ValueError("unexpected command during frozen ordered state readbacks")
            previous = step
        elif line.startswith("[mods] SHA256 "):
            match = HASH.fullmatch(line)
            if pending != ("load", None, None) or staged or not match or match[1].lower() != package_sha:
                raise ValueError("unexpected console staged package")
            staged = True
        elif line.startswith("ok: "):
            if pending is None:
                raise ValueError("unexpected acknowledgement")
            kind, pattern, query = pending
            pending = None
            response = line[4:]
            if kind == "load":
                if startup_ack or not staged or response != summary:
                    raise ValueError("wrong acknowledged exact admission count")
                startup_ack = True
                continue
            if kind == "admission":
                if loaded_ack or not startup_ack or response != loaded:
                    raise ValueError("wrong acknowledged actual load line")
                loaded_ack = True
                continue
            if kind == "reject":
                if response != "none":
                    raise ValueError("whole log rejection failed")
                continue
            if not loaded_ack or not re.search(pattern, response, re.IGNORECASE):
                raise ValueError("wrong command acknowledgement")
            while cursor < len(active) and active[cursor] != response:
                cursor += 1
            if cursor == len(active):
                raise ValueError("missing or reordered actual raw acknowledgement")
            cursor += 1
            if phase is not None:
                phase.append(response)
                if len(phase) == len(QUERIES):
                    phases.append(phase)
                    phase = None
            elif query and (match := MARKER.fullmatch(query)):
                if len(phases) >= len(PHASES) or match[1] != PHASES[len(phases)]:
                    raise ValueError("wrong named native phase")
                phase = []
            elif query == "data get entity alice UUID":
                if owner is not None:
                    raise ValueError("duplicate owner identity")
                owner = identity(response)
            elif query == ID:
                if actor is not None:
                    raise ValueError("duplicate paid actor identity")
                actor = identity(response)
            elif query == TIME_QUERY:
                match = CLOCK.fullmatch(response)
                if initial is not None or not match:
                    raise ValueError("wrong initial measured clock")
                initial = int(match[1])
            elif query in QUERIES:
                raise ValueError("unowned saved state query")
        elif match := REPORT.fullmatch(line):
            if report or stops != 1 or pending is not None or seen != len(expected) or match[1].lower() != log_sha:
                raise ValueError("wrong packaged-only raw log receipt")
            report = True
        elif PASS.fullmatch(line):
            if not report:
                raise ValueError("premature claimed success")
            successes += 1
    if (seen != len(expected) or starts != 1 or stops != 1 or successes != 1 or pending is not None
            or owner is None or actor is None or initial is None or phase is not None or not report):
        raise ValueError("incomplete exact retained scenario")
    result = verify_wait(phases, initial, owner, actor)
    result["package_sha256"] = package_sha
    result["log_sha256"] = log_sha
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("--package-sha256", required=True, help="independently measured exact .mmc digest")
    args = parser.parse_args()
    try:
        transcript, raw = read(args.transcript), read(args.log)
        result = verify(transcript.decode("utf-8-sig"), raw, args.package_sha256.lower())
    except (OSError, ValueError, ArithmeticError) as exc:
        parser.exit(1, f"Receipt refused: {exc}\n")
    print(result)
    print(f"transcript SHA256={hashlib.sha256(transcript).hexdigest()}")


if __name__ == "__main__":
    main()
