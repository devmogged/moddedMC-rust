#!/usr/bin/env python3
"""Match actual mounted Volitans forward-water observations from four isolated normal runs."""

import argparse
import hashlib
import math
from pathlib import Path
import re

ANSI = re.compile(r"\x1b\[[0-9;]*m")
READ = re.compile(
    r"^>\s*await-cmd\b.*&& data get entity @e\[tag=vol_rider_probe,limit=1\] (Pos\[[012]\]|Motion\[2\])$"
)
MARK = re.compile(
    r"^>\s*await-cmd\b.*&& execute as tester on vehicle .* run say (VOL_SWIM_BEFORE|VOL_SWIM_AFTER)$"
)
CLOCK_COMMAND = re.compile(r"^>\s*await-cmd\b.*&& time query gametime$")
CLOCK_REPLY = re.compile(r"The game time is (\d+) tick\(s\)$")
NUMBER = re.compile(r"following entity data: ([-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?)d$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 1 complete normal boots?, 0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
FIELDS = ("Pos[0]", "Pos[1]", "Pos[2]", "Motion[2]")
EVENTS = (
    "VOL_SWIM_BEFORE", *FIELDS, "clock",
    "input forward", "forward fence", "sprint", "input none", "stop fence",
    "VOL_SWIM_AFTER", *FIELDS, "clock",
)
LIMIT = 64 << 20


def read(path):
    with path.open("rb") as file:
        data = file.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("missing or oversized scenario receipt")
    return data


def verify_arm(transcript, log, expected_package):
    packages = []
    boot_stamps = []
    for line in log.decode("utf-8-sig").splitlines():
        if line.startswith("[mods] SHA256 "):
            match = PACKAGE.fullmatch(line)
            if match is None:
                raise ValueError("unexpected actual boot package")
            packages.append(match[1].lower())
        elif line.startswith("[scenario] packaged-assets-only="):
            if packages != [expected_package]:
                raise ValueError("missing or wrong package before actual boot")
            boot_stamps.append(line)
    if packages != [expected_package] or boot_stamps != ["[scenario] packaged-assets-only=1 boot=1"]:
        raise ValueError("missing or unexpected actual package/boot identity")

    events = []
    values = []
    clock = []
    pending = None
    active = False
    starts = stops = success = 0
    packaged = []
    requested_sprint = False

    def event(name):
        if not active or len(events) >= len(EVENTS) or name != EVENTS[len(events)]:
            raise ValueError(f"unexpected or misplaced measured event: {name}")
        events.append(name)

    for raw in transcript.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith(">"):
            if pending is not None:
                raise ValueError("missing measured command acknowledgement")
            if requested_sprint and line != r"> await 45 commands\.tick\.sprint\.report":
                raise ValueError("measured sprint lacks its immediate report")
            if line == "> start":
                if active or starts:
                    raise ValueError("unexpected start")
                active = True
                starts += 1
            elif line == "> stop":
                if not active or events != list(EVENTS):
                    raise ValueError("stop before complete measurements")
                active = False
                stops += 1
            elif match := MARK.fullmatch(line):
                pending = ("marker", match[1])
            elif CLOCK_COMMAND.fullmatch(line):
                pending = ("clock", "clock")
            elif match := READ.fullmatch(line):
                pending = ("value", match[1])
            elif line == "> bot input forward":
                event("input forward")
            elif line == "> bot input none" and events:
                event("input none")
            elif line == r"> await 15 ^\[bot\] chat: [ -~]{0,96}VOL_SWIM_FORWARD_FENCE$":
                pending = ("fence", "forward fence")
            elif line == r"> await 15 ^\[bot\] chat: [ -~]{0,96}VOL_SWIM_STOP_FENCE$":
                pending = ("fence", "stop fence")
            elif line == "> cmd tick sprint 12t":
                if not active or events != list(EVENTS[:EVENTS.index("sprint")]):
                    raise ValueError("measurement sprint not after forward-input fence")
                requested_sprint = True
            elif line == r"> await 45 commands\.tick\.sprint\.report" and events:
                if not requested_sprint:
                    raise ValueError("sprint report without measured request")
                requested_sprint = False
                pending = ("sprint", "sprint")
            continue
        if line.startswith("ok:") and pending is not None:
            kind, name = pending
            pending = None
            if kind == "marker":
                if not line.endswith(name):
                    raise ValueError("missing actual mounted/wet actor marker")
            elif kind == "fence":
                wanted = "VOL_SWIM_FORWARD_FENCE" if name == "forward fence" else "VOL_SWIM_STOP_FENCE"
                if re.search(r"\[bot\] chat: [ -~]{0,96}" + re.escape(wanted) + r"$", line) is None:
                    raise ValueError("wrong actual input fence")
            elif kind == "sprint":
                if "commands.tick.sprint.report" not in line:
                    raise ValueError("missing actual sprint report")
            elif kind == "clock":
                match = CLOCK_REPLY.search(line)
                if match is None:
                    raise ValueError("invalid actual frozen game clock")
                clock.append(int(match[1]))
            else:
                match = NUMBER.search(line)
                if match is None or not math.isfinite(float(match[1])):
                    raise ValueError("invalid actual native position/motion receipt")
                values.append(float(match[1]))
            event(name)
        elif match := PACKAGED.fullmatch(line):
            if active:
                raise ValueError("packaged-only receipt before stop")
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            if active:
                raise ValueError("scenario success before stop")
            success += 1
    if (pending is not None or requested_sprint or active or starts != 1 or stops != 1 or success != 1
            or events != list(EVENTS) or len(values) != 8 or len(clock) != 2
            or clock[1] - clock[0] != 12):
        raise ValueError("missing full actual measured sequence")
    if packaged != [hashlib.sha256(log).hexdigest()]:
        raise ValueError("missing or mismatched packaged-only log receipt")
    before, after = values[:4], values[4:]
    if not (abs(before[0] - 1038.5) <= .5 and abs(after[0] - before[0]) <= .5
            and 200 <= before[1] <= 205 and 200 <= after[1] <= 205
            and abs(before[2] - 1033.5) <= .75 and 1032 <= after[2] <= 1050
            and abs(before[3]) <= .02):
        raise ValueError("mounted still-water starting/ending geometry or motion did not match")
    return before, after, clock


def verify_pair(arms):
    moves = {name: after[2] - before[2] for name, (before, after, _) in arms.items()}
    if set(moves) != {"old-default", "old-low", "fixed-default", "fixed-low"}:
        raise ValueError("expected four matched arms")
    if not (abs(moves["old-low"]) <= .05
            and .08 <= moves["fixed-low"] <= 2
            and min(moves["old-default"], moves["fixed-default"]) > max(1, 2 * moves["fixed-low"])
            and abs(moves["old-default"] - moves["fixed-default"]) <= .25):
        raise ValueError(f"actual low/default neutral swim movement did not discriminate: {moves}")
    return moves


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old_package", type=Path)
    parser.add_argument("fixed_package", type=Path)
    parser.add_argument("arms", type=Path, nargs=4, help="old-default, old-low, fixed-default, fixed-low")
    args = parser.parse_args()
    results = {}
    for index, (name, folder) in enumerate(zip(
            ("old-default", "old-low", "fixed-default", "fixed-low"), args.arms, strict=True)):
        package = args.old_package if index < 2 else args.fixed_package
        receipt = read(folder / "transcript").decode("utf-8-sig")
        log = read(folder / "world" / "scenario.log")
        results[name] = verify_arm(receipt, log, hashlib.sha256(read(package)).hexdigest())
        print(f"actual {name}: before {results[name][0]}, after {results[name][1]}, "
              f"game time {results[name][2][0]} to {results[name][2][1]}, log SHA256={hashlib.sha256(log).hexdigest()}")
    moves = verify_pair(results)
    for name, distance in moves.items():
        print(f"actual mounted {name}: forward Z displacement {distance:.6f}")


if __name__ == "__main__":
    main()
