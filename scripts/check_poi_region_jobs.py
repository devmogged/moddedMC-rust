#!/usr/bin/env python3
"""Offline receipt checks for an opt-in future native cross-region POI fixture."""

import argparse
from decimal import Decimal
import hashlib
from pathlib import Path
import re

from check_native_brewing_revision import FORBIDDEN, READY, STOP, expectation, lines, read, steps

SCENE = Path(__file__).resolve().parents[1] / "tests/fixtures/poi-region-jobs/scenario.txt"
CLOCK = re.compile(r"The game time is ([0-9]+) tick\(s\)$")
TIME_QUERY = "execute in minecraft:overworld run time query gametime"
SEED_QUERY = "execute in minecraft:overworld run seed"
SPRINT = re.compile(r"cmd tick sprint ([0-9]+)t$")
MARKER = re.compile(r" run say (POI614_[A-Za-z0-9_]+)$")
UUID = re.compile(r"following entity data: \[I;\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\s*\]$")
NUMBER = r"[-+]?[0-9]+(?:\.[0-9]+)?(?:[Ee][-+]?[0-9]+)?"
POSITION = re.compile(r"following entity data: \[\s*(" + NUMBER + r")d,\s*(" + NUMBER
                      + r")d,\s*(" + NUMBER + r")d\s*\]$")
COUNT = re.compile(r"Test passed[.,]\s*count:\s*1$", re.IGNORECASE)
PASS = re.compile(r"all checks passed; log: .+[/\\]scenario\.log$")

ACTOR_A = "poi614_boundary"
ACTOR_B = "poi614_control"
UUIDS = {ACTOR_A: (614, 1, 0, 1), ACTOR_B: (614, 2, 0, 1)}
# Initial two exact active observations, cold restore, old POI removal and
# no-site retention, explicitly mirrored setup, then opposite claim + cold.
WITNESSES = (
    ("POI614_WARM_EMPTY", 1, -1),
    ("POI614_FIRST_CLAIM", 1, -1),
    ("POI614_FIRST_COLD", 2, -1),
    ("POI614_REMOVED", 2, -1),
    ("POI614_ABSENT_HOLD", 2, -1),
    ("POI614_MIRROR_EMPTY", 2, 1),
    ("POI614_SECOND_CLAIM", 2, 1),
    ("POI614_SECOND_COLD", 3, 1),
    ("POI614_SECOND_LIVE", 3, 1),
)
EXPECTED_CLOCKS = (600, 0, 400, 160, 600, 0, 160)


def actor_query(tag, field):
    return f"data get entity @e[type=minecraft:villager,tag={tag},limit=1] {field}"


def count_query(tag):
    return f"execute if entity @e[type=minecraft:villager,tag={tag}]"


WITNESS_QUERIES = (count_query(ACTOR_A), actor_query(ACTOR_A, "UUID"),
                   actor_query(ACTOR_A, "Pos"), count_query(ACTOR_B), actor_query(ACTOR_B, "UUID"))


def native_boots(raw):
    """Complete clean native readiness-to-stop ranges for precisely three boots."""
    boots = []
    active = None
    for line in lines(raw.decode("utf-8-sig")):
        if FORBIDDEN.search(line):
            raise ValueError("unexpected mod, local-resource or failure output")
        if READY.match(line):
            if active is not None:
                raise ValueError("overlapping native boot")
            active = []
        elif line.startswith("[scenario] normal-stop exit-code="):
            if active is None or line != STOP:
                raise ValueError("unexpected or failed normal stop")
            boots.append(active)
            active = None
        elif active is not None:
            active.append(line)
    if active is not None or len(boots) != 3:
        raise ValueError("require three completed native boots")
    return boots


def actual_position(response, side):
    match = POSITION.search(response)
    if not match:
        raise ValueError("missing actual villager Pos list")
    x, y, z = map(Decimal, match.groups())
    # Full physical observation, not the sign of an authored coordinate
    # elsewhere in a command or merely a tag. The matching intact three-high
    # pen walls constrain the intervening movement to the same region side.
    signed_x = x * side
    if not all(v.is_finite() for v in (x, y, z)) or not (
            Decimal("0.05") <= signed_x <= Decimal("5.95")
            and Decimal("299.5") <= y <= Decimal("301.5")
            and Decimal("1028.05") <= z <= Decimal("1036.95")):
        raise ValueError("observed villager not in its expected side/pen")
    return tuple(str(v) for v in (x, y, z))


def verify(scene, transcript, raw):
    expected = steps(scene)
    boots = native_boots(raw)
    expected_markers = [m[1] for step in expected if (m := MARKER.search(step))]
    witness_names = {row[0] for row in WITNESSES}
    seen = starts = stops = successes = cursor = 0
    pending = active = None
    active_witness = None
    witness_index = witness_query = 0
    markers = []
    positions = {}
    seeds = []
    ticks = []
    before = sprint = clock_witness = last_clock = None

    for line in lines(transcript):
        if line.startswith("FAIL:") or "check(s) failed;" in line:
            raise ValueError("scenario failed")
        if line.startswith("> "):
            if pending is not None or seen >= len(expected) or line[2:] != expected[seen]:
                raise ValueError("missing acknowledgement or changed literal scenario")
            step = line[2:]
            seen += 1
            if step in ("start", "start frozen"):
                if active is not None or starts >= len(boots):
                    raise ValueError("unexpected start")
                if step != ("start" if starts == 0 else "start frozen"):
                    raise ValueError("cold boot must start frozen")
                active, cursor = boots[starts], 0
                starts += 1
            elif step == "stop":
                if active is None or before is not None or sprint is not None or active_witness is not None:
                    raise ValueError("stop before complete witness/clock")
                active = None
                stops += 1
            elif step.startswith("reject-log "):
                pending = ("reject", None, None)
            elif match := SPRINT.fullmatch(step):
                if active is None or before is None or sprint is not None:
                    raise ValueError("sprint without measured initial clock")
                sprint = int(match[1])
            elif check := expectation(step):
                if active is None:
                    raise ValueError("query outside native boot")
                pending = ("await", *check)
            if active_witness is not None and (
                    pending is None or pending[2] != WITNESS_QUERIES[witness_query]):
                raise ValueError("actual witness missing its consecutive tagged readback")
            continue
        if line.startswith("ok: "):
            if pending is None:
                raise ValueError("unexpected raw acknowledgement")
            kind, pattern, query = pending
            pending = None
            response = line[4:]
            if kind == "reject":
                if response != "none":
                    raise ValueError("whole-log rejection failed")
                continue
            if not re.search(pattern, response, re.IGNORECASE):
                raise ValueError("wrong actual command acknowledgement")
            while cursor < len(active) and active[cursor] != response:
                cursor += 1
            if cursor == len(active):
                raise ValueError("missing/reordered actual response in the corresponding native boot")
            cursor += 1

            if active_witness is not None:
                label, _, side = active_witness
                if witness_query in (0, 3):
                    if not COUNT.fullmatch(response):
                        raise ValueError("tag did not identify exactly one native villager")
                elif witness_query in (1, 4):
                    tag = ACTOR_A if witness_query == 1 else ACTOR_B
                    match = UUID.search(response)
                    if not match or tuple(map(int, match.groups())) != UUIDS[tag]:
                        raise ValueError("wrong original native actor UUID")
                else:
                    positions[label] = actual_position(response, side)
                witness_query += 1
                if witness_query == len(WITNESS_QUERIES):
                    witness_query = 0
                    witness_index += 1
                    active_witness = None
                continue

            if query and (match := MARKER.search(query)):
                marker = match[1]
                if not response.endswith(marker):
                    raise ValueError("wrong named native condition result")
                markers.append(marker)
                if marker in witness_names:
                    if witness_index >= len(WITNESSES):
                        raise ValueError("unexpected extra actor witness")
                    active_witness = WITNESSES[witness_index]
                    if active_witness[:2] != (marker, starts):
                        raise ValueError("unexpected or cross-boot actor witness")
            elif query == SEED_QUERY:
                if response != "Seed: [614]" or len(seeds) != starts - 1:
                    raise ValueError("wrong or duplicate actual Overworld seed")
                seeds.append(starts)
            elif query == TIME_QUERY:
                match = CLOCK.fullmatch(response)
                if not match:
                    raise ValueError("invalid actual game clock")
                now = int(match[1])
                if before is None:
                    if last_clock is not None and now != last_clock:
                        raise ValueError("unmeasured native ticks between intervals or across cold startup")
                    before, clock_witness = now, witness_index
                else:
                    delta = now - before
                    if sprint is None:
                        expected_cold = "POI614_FIRST_COLD" if starts == 2 else "POI614_SECOND_COLD"
                        if (starts not in (2, 3) or delta != 0 or witness_index != clock_witness + 1
                                or WITNESSES[clock_witness][0] != expected_cold):
                            raise ValueError("cold saved-memory observation was not frozen before any active tick")
                    elif delta != sprint:
                        raise ValueError("unexpected actual sprint ticks")
                    ticks.append(delta)
                    last_clock = now
                    before = sprint = clock_witness = None
            elif query in WITNESS_QUERIES:
                raise ValueError("actor readback without its own named witness")
        elif PASS.fullmatch(line):
            if active is not None or pending is not None or seen != len(expected):
                raise ValueError("premature claimed success")
            successes += 1
    if (seen != len(expected) or starts != 3 or stops != 3 or successes != 1
            or active is not None or active_witness is not None or pending is not None
            or before is not None or sprint is not None or witness_index != len(WITNESSES)
            or seeds != [1, 2, 3] or tuple(ticks) != EXPECTED_CLOCKS or markers != expected_markers):
        raise ValueError("incomplete exact cross-region POI scenario receipt")
    return {"boots": starts, "markers": len(markers), "actual_tick_intervals": ticks,
            "original_actor_positions": positions, "log_sha256": hashlib.sha256(raw).hexdigest()}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    args = parser.parse_args()
    try:
        console, raw = read(args.transcript), read(args.log)
        scene = SCENE.read_text(encoding="utf-8")
        result = verify(scene, console.decode("utf-8-sig"), raw)
    except (OSError, ValueError, ArithmeticError) as exc:
        parser.exit(1, f"Receipt refused: {exc}\n")
    print(f"{result['boots']} actual native boots; {result['markers']} ordered actual markers; "
          f"tick intervals {result['actual_tick_intervals']}")
    for marker, pos in result["original_actor_positions"].items():
        print(f"{marker}: original {ACTOR_A} UUID {UUIDS[ACTOR_A]} actual position {pos}; control UUID {UUIDS[ACTOR_B]}")
    print(f"Raw log SHA256={result['log_sha256']}; transcript SHA256={hashlib.sha256(console).hexdigest()}")


if __name__ == "__main__":
    main()
