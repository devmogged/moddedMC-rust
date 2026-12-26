#!/usr/bin/env python3
"""Compare direct Follow look angles to the measured owner eyes/feet, not to a screenshot.

Use the console transcript from scripts/scenario.ps1. One frozen view for each
of sixteen consecutive item-clock ticks includes both the guard's feet and its
actual pitch. Native LookControl resets idle pitch and only holds a target for
two ticks; other flat samples are expected. Never select samples by their angle.
"""
from __future__ import annotations

import argparse
import math
import re
from pathlib import Path

GUARD = "@e[tag=follow_guard,limit=1]"
QUERIES = {
    "@e[tag=guard_eyes,limit=1] Pos[1]": ("guard_eye", 1, "d"),
    "@e[tag=owner_eyes,limit=1] Pos[1]": ("owner_eye", 1, "d"),
    "@a[name=alice,limit=1] Pos": ("owner", 3, "d"),
    GUARD + " Pos": ("position", 3, "d"),
    GUARD + " Rotation": ("rotation", 2, "f"),
}
AGE = re.compile(r"^> await-cmd 10 \^Test passed && execute if entity "
                 r"@e\[type=minecraft:item,tag=gaze_clock,nbt=\{Age:(\d+)s\}\]$")
QUERY = "> cmd data get entity "
ANSWER = re.compile(r"^  ok: .+ has the following entity data: (.+)$")
NUMBER = r"[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[Ee][+-]?\d+)?"


def read_samples(log: str):
    events = []
    pending = None
    for line in log.splitlines():
        if line.startswith("> ") and not line.startswith("> await "):
            if pending:
                raise ValueError(f"no observation for {pending[0]}")
            if clock := AGE.fullmatch(line):
                pending = ("clock", int(clock[1]), "")
            elif line.startswith(QUERY) and line[len(QUERY):] in QUERIES:
                pending = QUERIES[line[len(QUERY):]]
        elif pending and line.startswith("  ok: "):
            key, n, suffix = pending
            pending = None
            if key == "clock":
                if not line.startswith("  ok: Test passed"):
                    raise ValueError("clock was not confirmed")
                events.append((key, n))
                continue
            match = ANSWER.fullmatch(line)
            if not match:
                raise ValueError(f"missing numeric reply for {key}: {line}")
            raw = match[1]
            if n != 1 and not (raw.startswith("[") and raw.endswith("]")):
                raise ValueError(f"expected {key} list, got {raw}")
            parts = [raw] if n == 1 else [v.strip() for v in raw[1:-1].split(",")]
            if len(parts) != n or any(not re.fullmatch(NUMBER + suffix, v) for v in parts):
                raise ValueError(f"malformed {key} reply: {raw}")
            nums = [float(v[:-1]) for v in parts]
            if not all(math.isfinite(v) for v in nums):
                raise ValueError("non-finite probe")
            events.append((key, nums))
    expected = ["guard_eye", "owner_eye", "owner"] + ["clock", "position", "rotation"] * 16
    if pending or [k for k, _ in events] != expected:
        raise ValueError("missing, extra or out-of-order actual observations")
    return [v for _, v in events]


def validate(data, variant: str):
    guard_eye, owner_eye, owner = data[:3]
    gx_y, ox_y = guard_eye[0], owner_eye[0]
    if not (222.50 < gx_y < 222.75 and 223.50 < ox_y < 223.75
            and math.dist(owner, [1061.5, 222.0, 1027.5]) < 0.15):
        raise ValueError(f"required feet/eye geometry not observed: {gx_y}, {ox_y}, {owner}")
    first_x = None
    eye_hits = foot_hits = 0
    for step in range(1, 17):
        tick, guard, (_, actual) = data[3 * step:3 * step + 3]
        distance = math.hypot(owner[0] - guard[0], owner[2] - guard[2])
        if tick != step or not (12 <= distance <= 33 and abs(guard[1] - 221) < 0.05):
            raise ValueError(f"unexpected tick/position: {tick}, {guard}, range {distance:g}")
        if first_x is None:
            first_x = guard[0]
        eye = -math.degrees(math.atan2(ox_y - gx_y, distance))
        foot = -math.degrees(math.atan2(owner[1] - gx_y, distance))
        # At >=12 blocks one movement tick shifts the target by <0.25 degrees;
        # the two predictions are separated by at least 2.8 degrees on this runway.
        eye_hits += abs(actual - eye) <= 0.35
        foot_hits += abs(actual - foot) <= 0.35
        print(f"{variant} tick={tick:2} x={guard[0]:.3f} actual={actual:+.3f} "
              f"eyes={eye:+.3f} feet={foot:+.3f}")
    if guard[0] - first_x < 0.75:
        raise ValueError("guard did not progress during the observed Follow window")
    correct, opposite = (eye_hits, foot_hits) if variant == "eyes" else (foot_hits, eye_hits)
    if correct < 2 or opposite:
        raise ValueError(f"{variant}: {eye_hits} eye-angle and {foot_hits} foot-angle ticks")
    return eye_hits, foot_hits


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("eyes", "feet"))
    parser.add_argument("transcript", type=Path)
    args = parser.parse_args()
    validate(read_samples(args.transcript.read_text()), args.variant)
