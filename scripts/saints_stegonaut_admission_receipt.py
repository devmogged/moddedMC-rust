#!/usr/bin/env python3
"""Verify actual Stegonaut custom-spawner startup gates in the same eligible cave."""

import argparse
import hashlib
from pathlib import Path
import re
import tomllib

ANSI = re.compile(r"\x1b\[[0-9;]*m")
SEED_COMMAND = re.compile(r"^>\s*await-cmd\b.*&& execute in minecraft:overworld run seed$")
CLOCK_COMMAND = re.compile(r"^>\s*await-cmd\b.*&& time query gametime$")
CLOCK_REPLY = re.compile(r"The game time is (\d+) tick\(s\)$")
MARKER = re.compile(r"^>\s*await-cmd\b.*&& execute .* run say (STEGO_CONFIG_(?:BEFORE|HIGH_AFTER|NEGATIVE_AFTER))$")
SEEN = re.compile(r"^>\s*await-cmd\b.*&& execute if score #seen sd_edge_ticks matches 1$")
IDENTITY = re.compile(r"^>\s*await-cmd\b.*&& data get entity @e\[.*\] (data\.moddedmc\.mob|UUID)$")
UUID = re.compile(r"following entity data: \[I;\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*,\s*(-?\d+)\s*\]$")
PACKAGE = re.compile(r"\[mods\] SHA256 ([a-fA-F0-9]{64}) saints-dragons\.mmc")
PACKAGED = re.compile(
    r"\[scenario\] packaged-assets-only: 1 complete normal boots, 0 local asset JAR admission/failure lines, log SHA256=([a-fA-F0-9]{64})$"
)
INTERVAL_SECONDS = 10
OTHER_SPECIES = ("cindervane", "hakuguma", "atroxiia",
                 "sylvestria", "raevyx", "volitans")
ARMS = ("high", "zero", "disabled")
LIMIT = 64 << 20


def read(path):
    with path.open("rb") as file:
        data = file.read(LIMIT + 1)
    if not 0 < len(data) <= LIMIT:
        raise ValueError("missing or oversized receipt")
    return data


def verify_config(raw, arm):
    if arm not in ARMS:
        raise ValueError("unknown configuration arm")
    expected = {name: {"spawningEnabled": False} for name in OTHER_SPECIES}
    expected["stegonaut"] = {
        "spawningEnabled": arm != "disabled",
        "cavesOnly": True,
        "selectionWeight": 0 if arm == "zero" else 100,
        "spawnChance": 100,
        "spawnIntervalSeconds": INTERVAL_SECONDS,
        "minGroupSize": 1,
        "maxGroupSize": 1,
    }
    config = tomllib.loads(raw.decode("utf-8"))
    if config != expected or any(
        type(config[name][key]) is not type(value)
        for name, fields in expected.items()
        for key, value in fields.items()
    ):
        raise ValueError("wrong exact startup configuration")


def verify_arm(arm, config, transcript, log, expected_package):
    verify_config(config, arm)
    packages = []
    stamps = []
    for line in log.decode("utf-8-sig").splitlines():
        if line.startswith("[mods] SHA256 "):
            match = PACKAGE.fullmatch(line)
            if match is None:
                raise ValueError("unexpected actual boot package")
            packages.append(match[1].lower())
        elif line.startswith("[scenario] packaged-assets-only="):
            if packages != [expected_package]:
                raise ValueError("wrong package before actual boot")
            stamps.append(line)
    if packages != [expected_package] or stamps != ["[scenario] packaged-assets-only=1 boot=1"]:
        raise ValueError("missing or unexpected package/boot")

    expected_events = (
        ("seed", "STEGO_CONFIG_BEFORE", "clock", "seen", "clock", "STEGO_CONFIG_HIGH_AFTER",
         "data.moddedmc.mob", "UUID") if arm == "high"
        else ("seed", "STEGO_CONFIG_BEFORE", "clock", "sprint", "clock", "STEGO_CONFIG_NEGATIVE_AFTER")
    )
    events = []
    clock = []
    uuid = None
    pending = None
    requested_sprint = False
    active = False
    starts = stops = success = 0
    packaged = []

    def event(name):
        if not active or len(events) >= len(expected_events) or name != expected_events[len(events)]:
            raise ValueError(f"misplaced measured event: {name}")
        events.append(name)

    for raw in transcript.splitlines():
        line = ANSI.sub("", raw).strip()
        if line.startswith(">"):
            if pending is not None:
                raise ValueError("missing command-owned receipt")
            if requested_sprint and line != r"> await 240 commands\.tick\.sprint\.report":
                raise ValueError("missing measured sprint report")
            if line == "> start":
                if active or starts:
                    raise ValueError("unexpected start")
                starts += 1
                active = True
            elif line == "> stop":
                if not active or events != list(expected_events):
                    raise ValueError("stop before acceptance")
                active = False
                stops += 1
            elif SEED_COMMAND.fullmatch(line):
                pending = ("seed", "seed")
            elif match := MARKER.fullmatch(line):
                pending = ("marker", match[1])
            elif CLOCK_COMMAND.fullmatch(line):
                pending = ("clock", "clock")
            elif SEEN.fullmatch(line):
                pending = ("seen", "seen")
            elif match := IDENTITY.fullmatch(line):
                pending = ("identity", match[1])
            elif line == "> cmd tick sprint 1200t":
                if arm == "high" or events != list(expected_events[:3]) or not active:
                    raise ValueError("misplaced negative measurement window")
                requested_sprint = True
            elif line == r"> await 240 commands\.tick\.sprint\.report":
                if not requested_sprint:
                    raise ValueError("report without measured request")
                requested_sprint = False
                pending = ("sprint", "sprint")
            continue
        if line.startswith("ok:") and pending is not None:
            kind, name = pending
            pending = None
            if kind == "seed":
                if not line.endswith("Seed: [7526]"):
                    raise ValueError("wrong actual Overworld seed")
            elif kind == "marker":
                if not line.endswith(name):
                    raise ValueError("missing actual admission/observer marker")
            elif kind == "clock":
                match = CLOCK_REPLY.search(line)
                if match is None:
                    raise ValueError("invalid native game time")
                clock.append(int(match[1]))
            elif kind == "seen":
                if re.search(r"Test passed(?:\. Count: 1)?$", line) is None:
                    raise ValueError("missing actual positive observer")
            elif kind == "sprint":
                if "commands.tick.sprint.report" not in line:
                    raise ValueError("missing actual sprint report")
            elif name == "data.moddedmc.mob":
                if not line.endswith('following entity data: "saintsdragons:stegonaut"'):
                    raise ValueError("wrong actual spawned logical actor")
            else:
                match = UUID.search(line)
                if match is None:
                    raise ValueError("missing actual spawned actor UUID")
                uuid = tuple(map(int, match.groups()))
                if not any(uuid) or any(not -(1 << 31) <= value < (1 << 31) for value in uuid):
                    raise ValueError("invalid actual UUID")
            event(name)
        elif match := PACKAGED.fullmatch(line):
            if active:
                raise ValueError("packaged-only receipt before stop")
            packaged.append(match[1].lower())
        elif line.startswith("all checks passed; log:"):
            if active:
                raise ValueError("success before stop")
            success += 1
    if (pending is not None or requested_sprint or active or starts != 1 or stops != 1 or success != 1
            or events != list(expected_events) or len(clock) != 2):
        raise ValueError("incomplete measured live receipt")
    if packaged != [hashlib.sha256(log).hexdigest()]:
        raise ValueError("missing or mismatched actual log receipt")
    interval = clock[1] - clock[0]
    if arm == "high":
        period = 20 * INTERVAL_SECONDS
        if clock[1] // period <= clock[0] // period:
            raise ValueError("positive before next absolute spawn deadline")
        if not 1 <= interval <= 1200 or uuid is None:
            raise ValueError("actual positive outside bounded window or missing actor")
    elif interval != 1200 or uuid is not None:
        raise ValueError("negative did not cover exactly 1200 actual world gametime ticks")
    return clock, uuid


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("arm_dirs", type=Path, nargs=3, help="high, zero, disabled")
    args = parser.parse_args()
    sha = hashlib.sha256(read(args.package)).hexdigest()
    for arm, folder in zip(ARMS, args.arm_dirs, strict=True):
        world = folder / "world"
        log = read(world / "scenario.log")
        clock, uuid = verify_arm(arm, read(world / "config/saints-dragons/server/spawning.toml"),
                                 read(folder / "transcript").decode("utf-8-sig"), log, sha)
        print(f"actual {arm}: game time {clock[0]} to {clock[1]} ({clock[1]-clock[0]} ticks), "
              f"spawned UUID {uuid}, log SHA256={hashlib.sha256(log).hexdigest()}, package SHA256={sha}")


if __name__ == "__main__":
    main()
