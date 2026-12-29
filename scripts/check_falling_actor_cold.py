#!/usr/bin/env python3
"""Check retained native #2146 flight receipts, never start a game."""
import argparse
from decimal import Decimal
import hashlib
from pathlib import Path
import re

from check_native_brewing_revision import READY, STOP, expectation, lines, read, steps

SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/falling-actor-cold/scenario.txt"
MARKER = re.compile(r" run say (FALL2146_[A-Z_]+)$")
MARKERS = ("FALL2146_LOADED", "FALL2146_READY", "FALL2146_PAID", "FALL2146_QUEUED",
           "FALL2146_DELAY", "FALL2146_IN_FLIGHT", "FALL2146_COLD_FLIGHT", "FALL2146_LANDED")
HASH = re.compile(r"\[mods\] SHA256 ([0-9a-fA-F]{64}) abi_properties\.mmc$")
LOAD = re.compile(r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?moddedmc: loaded abi_properties 0\.1\.0 from (?:.+[/\\])?abi_properties\.mmc$")
SUMMARY = re.compile(r"(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?moddedmc: loaded 1 mods in .+$")
FORBIDDEN = re.compile(r"moddedmc: (?:using local |cannot read local asset JAR)|panicked|failed to register|\[bot\] error",
                       re.IGNORECASE)
CLOCK = re.compile(r"The game time is ([0-9]+) tick\(s\)$")
TIME_QUERY = "execute in minecraft:overworld run time query gametime"
SEED = "execute in minecraft:overworld run seed"
SPRINT = re.compile(r"cmd tick sprint ([0-9]+)t$")
UUID = re.compile(r"following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\s*\]$")
NUMBER = r"[-+]?[0-9]+(?:\.[0-9]+)?(?:[Ee][-+]?[0-9]+)?"
POSITION = re.compile(r"following entity data: \[\s*(" + NUMBER + r")d,\s*(" + NUMBER
                      + r")d,\s*(" + NUMBER + r")d\s*\]$")
AGE = re.compile(r"following entity data: ([0-9]+)$")
COUNT = re.compile(r"Test passed[.,]\s*count:\s*([12])$", re.IGNORECASE)
PASS = re.compile(r"all checks passed; log: .+[/\\]scenario\.log$")
PACKAGE_RECEIPT = re.compile(r"\[scenario\] packaged-assets-only: 2 complete normal boots, "
                             r"0 local asset JAR admission/failure lines, log SHA256=([0-9a-fA-F]{64})$")
TICKS = (0, 1, 5, 0, 120)
ACTOR_FIELDS = ("count", "UUID", "Pos", "Time")
GLOBAL_COUNT = ("execute if entity @e[type=minecraft:falling_block,"
                "x=1031,y=280,z=1028,distance=..60]")
PLAYER_COUNT = "clear falling2146 abi_properties:falling 0"


def actor_selector(stage):
    x = ("1028.5", "1035.5")[stage]
    return ('@e[type=minecraft:falling_block,x=' + x + ',y=299,z=1028.5,distance=..3,'
            'nbt={BlockState:{Name:"abi_properties:falling",Properties:{stage:"'
            + str(stage) + '"}}}]')


def actor_queries():
    rows = {}
    for stage in (0, 1):
        selector = actor_selector(stage)
        rows["execute if entity " + selector] = (stage, "count")
        for field in ACTOR_FIELDS[1:]:
            rows["data get entity " + selector[:-1] + ",limit=1] " + field] = (stage, field)
    return rows


ACTOR_QUERIES = actor_queries()


def native_boots(raw, package_sha):
    """Prove exact staged archive before each complete native readiness/stop range."""
    if not re.fullmatch(r"[0-9a-f]{64}", package_sha):
        raise ValueError("expected independently measured package SHA256")
    boots = []
    staged = marked = ready = False
    load = summary = None
    active = []
    for line in lines(raw.decode("utf-8-sig")):
        if FORBIDDEN.search(line):
            raise ValueError("asset fallback or native failure")
        if line.startswith("[mods] SHA256 "):
            match = HASH.fullmatch(line)
            if staged or marked or ready or not match or match[1].lower() != package_sha:
                raise ValueError("wrong, extra or reordered staged package")
            staged = True
        elif line.startswith("[scenario] packaged-assets-only="):
            if not staged or marked or ready or line != f"[scenario] packaged-assets-only=1 boot={len(boots)+1}":
                raise ValueError("missing or repeated packaged boot marker")
            marked = True
        elif "moddedmc: loaded " in line and " from " in line:
            if not marked or ready or load is not None or not LOAD.fullmatch(line):
                raise ValueError("wrong or extra actual native package admission")
            load = line
        elif re.search(r"moddedmc: loaded \d+ mods in ", line):
            if not marked or ready or load is None or summary is not None or not SUMMARY.fullmatch(line):
                raise ValueError("wrong or missing exact native load summary")
            summary = line
        elif READY.match(line):
            if not marked or ready or summary is None:
                raise ValueError("native ready without exact admitted package")
            ready = True
        elif line.startswith("[scenario] normal-stop exit-code="):
            if not ready or line != STOP:
                raise ValueError("unexpected or failed normal stop")
            boots.append((summary, active))
            staged = marked = ready = False
            load = summary = None
            active = []
        elif ready:
            active.append(line)
    if staged or marked or ready or len(boots) != 2:
        raise ValueError("require exactly two complete normal packaged native boots")
    return boots


def actor_value(stage, field, response):
    if field == "count":
        match = COUNT.fullmatch(response)
        if not match or match[1] != "1":
            raise ValueError("not exactly one original-stage native falling actor")
        return 1
    if field == "UUID":
        match = UUID.search(response)
        if not match:
            raise ValueError("missing native falling actor UUID")
        values = tuple(map(int, match.groups()))
        if not any(values) or not all(-(2**31) <= value < 2**31 for value in values):
            raise ValueError("invalid native UUID")
        return values
    if field == "Pos":
        match = POSITION.search(response)
        if not match:
            raise ValueError("missing native falling actor Pos")
        x, y, z = map(Decimal, match.groups())
        if not all(v.is_finite() for v in (x, y, z)) or not (
                x == Decimal(("1028.5", "1035.5")[stage])
                and z == Decimal("1028.5") and Decimal("297") <= y <= Decimal("300")):
            raise ValueError("original actor not in its actual distinct falling column")
        return (x, y, z)
    match = AGE.search(response)
    if not match or not 1 <= int(match[1]) <= 6:
        raise ValueError("missing or invalid actual in-flight time")
    return int(match[1])


def verify(scene, transcript, raw, package_sha):
    expected = steps(scene)
    # This exact scenario is source-owned. No cold summon, replacement or UUID
    # edit in its directive sequence; the receipt cannot validate altered input.
    if expected.count("start frozen") != 2 or any(
            step.startswith(("cmd summon ", "cmd data merge entity ", "cmd data modify entity "))
            for step in expected):
        raise ValueError("requires original native falling actors through frozen boots")
    boots = native_boots(raw, package_sha)
    seen = starts = stops = successes = raw_cursor = 0
    pending = active = None
    markers, ticks, seeds, paid = [], [], [], []
    package_lines = 0
    package_report = False
    before = sprint = last = None
    flight = None
    snapshots = {1: {}, 2: {}}
    observations = list(ACTOR_QUERIES.items())
    # Dict insertion order is deliberate: each field follows actual count.
    witness_queries = [GLOBAL_COUNT] + list(ACTOR_QUERIES)
    log_sha = hashlib.sha256(raw).hexdigest()

    for line in lines(transcript):
        if line.startswith("FAIL:") or "check(s) failed;" in line:
            raise ValueError("failed scenario transcript")
        if line.startswith("> "):
            if pending is not None or seen >= len(expected) or line[2:] != expected[seen]:
                raise ValueError("missing acknowledgement or changed literal scenario")
            step = line[2:]
            seen += 1
            if step == "start frozen":
                if active is not None or starts >= len(boots) or package_report:
                    raise ValueError("unexpected frozen start")
                active = boots[starts][1]
                raw_cursor = 0
                starts += 1
                pending = ("load", None, None)
            elif step == "stop":
                if active is None or before is not None or sprint is not None or flight is not None:
                    raise ValueError("stop before actual complete actor observation/clock")
                active = None
                stops += 1
            elif step.startswith("reject-log "):
                pending = ("reject", None, None)
            elif match := SPRINT.fullmatch(step):
                if active is None or before is None or sprint is not None:
                    raise ValueError("sprint without own initial clock")
                sprint = int(match[1])
            elif check := expectation(step):
                if active is None:
                    raise ValueError("query outside native boot")
                pending = ("await", *check)
            if flight is not None and (pending is None or pending[2] != witness_queries[flight]):
                raise ValueError("missing consecutive stage identity/state observation")
            continue
        if line.startswith("[mods] SHA256 "):
            match = HASH.fullmatch(line)
            if pending != ("load", None, None) or package_lines != starts - 1 or not match or match[1].lower() != package_sha:
                raise ValueError("unexpected console staged archive receipt")
            package_lines += 1
        elif line.startswith("ok: "):
            if pending is None:
                raise ValueError("unexpected or duplicate acknowledgement")
            kind, pattern, query = pending
            pending = None
            response = line[4:]
            if kind == "load":
                if package_lines != starts or response != boots[starts - 1][0]:
                    raise ValueError("actual package count ack not bound to its native boot")
                continue
            if kind == "reject":
                if response != "none":
                    raise ValueError("whole log rejection failed")
                continue
            if not re.search(pattern, response, re.IGNORECASE):
                raise ValueError("wrong command acknowledgement")
            while raw_cursor < len(active) and active[raw_cursor] != response:
                raw_cursor += 1
            if raw_cursor == len(active):
                raise ValueError("missing/reordered actual acknowledgement in its native boot")
            raw_cursor += 1

            if flight is not None:
                if flight == 0:
                    match = COUNT.fullmatch(response)
                    if not match or match[1] != "2":
                        raise ValueError("not exactly two actual falling actors")
                else:
                    stage, field = observations[flight - 1][1]
                    snapshots[starts][stage, field] = actor_value(stage, field, response)
                flight += 1
                if flight == len(witness_queries):
                    flight = None
                continue
            if query in ACTOR_QUERIES or query == GLOBAL_COUNT:
                raise ValueError("unowned falling actor readback")
            if query and (match := MARKER.search(query)):
                marker = match[1]
                if not response.endswith(marker):
                    raise ValueError("wrong named native marker")
                markers.append(marker)
                if marker in ("FALL2146_IN_FLIGHT", "FALL2146_COLD_FLIGHT"):
                    if starts != (1 if marker == "FALL2146_IN_FLIGHT" else 2):
                        raise ValueError("actor witness in wrong native boot")
                    flight = 0
            elif query == SEED:
                if response != "Seed: [2146]" or len(seeds) != starts - 1:
                    raise ValueError("wrong actual seed")
                seeds.append(starts)
            elif query == PLAYER_COUNT:
                if not re.fullmatch(r"Found 1 matching item\.?", response):
                    raise ValueError("wrong exact total surviving paid hand count")
                paid.append(starts)
            elif query == TIME_QUERY:
                match = CLOCK.fullmatch(response)
                if not match:
                    raise ValueError("wrong actual clock")
                now = int(match[1])
                if before is None:
                    if last is not None and now != last:
                        raise ValueError("unmeasured ticks between windows or cold startup")
                    before = now
                else:
                    delta = now - before
                    if delta != (sprint if sprint is not None else 0):
                        raise ValueError("wrong actual game-time interval")
                    ticks.append(delta)
                    last = now
                    before = sprint = None
        elif match := PACKAGE_RECEIPT.fullmatch(line):
            if (active is not None or pending is not None or stops != 2 or seen != len(expected)
                    or package_report or match[1].lower() != log_sha):
                raise ValueError("invalid actual packaged-assets-only completion receipt")
            package_report = True
        elif PASS.fullmatch(line):
            if not package_report or active is not None or pending is not None or seen != len(expected):
                raise ValueError("premature claimed success")
            successes += 1

    if (seen != len(expected) or starts != 2 or stops != 2 or successes != 1 or package_lines != 2
            or not package_report or active is not None or pending is not None or flight is not None
            or before is not None or sprint is not None or tuple(ticks) != TICKS
            or tuple(markers) != MARKERS or seeds != [1, 2] or paid != [1, 2]):
        raise ValueError("incomplete exact native falling-actor receipt")
    warm, cold = snapshots[1], snapshots[2]
    if (set(warm) != {(stage, field) for stage in (0, 1) for field in ACTOR_FIELDS}
            or warm != cold or warm[0, "UUID"] == warm[1, "UUID"]):
        raise ValueError("original falling actors changed UUID, position, carried stage or time across frozen cold restore")
    return {"boots": starts, "ticks": ticks, "package_sha256": package_sha, "log_sha256": log_sha,
            "actors": [{"stage": stage, "uuid": warm[stage, "UUID"],
                        "pos": [str(value) for value in warm[stage, "Pos"]],
                        "time": warm[stage, "Time"]} for stage in (0, 1)]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("--package-sha256", required=True, help="independently measured exact authored .mmc digest")
    args = parser.parse_args()
    try:
        transcript, raw = read(args.transcript), read(args.log)
        result = verify(SCENE.read_text(encoding="utf-8"), transcript.decode("utf-8-sig"),
                        raw, args.package_sha256.lower())
    except (OSError, ValueError, ArithmeticError) as exc:
        parser.exit(1, f"Receipt refused: {exc}\n")
    print(f"{result['boots']} actual complete boots; measured intervals {result['ticks']}")
    for actor in result["actors"]:
        print(f"stage={actor['stage']} original UUID={actor['uuid']} Pos={actor['pos']} Time={actor['time']}")
    print(f"package SHA256={result['package_sha256']}; log SHA256={result['log_sha256']}; "
          f"transcript SHA256={hashlib.sha256(transcript).hexdigest()}")


if __name__ == "__main__":
    main()
