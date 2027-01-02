#!/usr/bin/env python3
"""Check independently calculated, post-draw mammal motion in client reports."""

import json
import math
from pathlib import Path
import sys


# The selected joints have zero rest pitch except where explicitly stated.
# Values are independent of the generated descriptor.
STRIDES = {
    "grizzly_bear": ("left_leg", .7, .7, 0.),
    "bison": ("right_arm", .7, .6, 0.),
    "raccoon": ("leg_right", 1., .88, -math.radians(10)),
    "anteater": ("right_leg", .5, 1., 0.),
    "snow_leopard": ("legRight", .7, .66, 0.),
    "elephant": ("right_leg", .7, .4, 0.),
    "tiger": ("legright", .7, .64, 0.),
    "tasmanian_devil": ("legRight", 1., .55, 0.),
}

KINDS = (
    "grizzly_bear", "bison", "raccoon", "kangaroo", "anteater",
    "snow_leopard", "elephant", "tiger", "tasmanian_devil",
)


def check(report, kind):
    if kind not in KINDS or report.get("status") != "PASS":
        raise ValueError("expected a passing reviewed mammal scenario")
    import uuid
    actor = str(uuid.UUID(int=38000 + 10 * KINDS.index(kind)))
    frames = []
    for step in report["steps"]:
        result = step.get("result") or {}
        if result.get("entity") != actor or result.get("custom") is not True:
            continue
        if result.get("renderer") != "alexsmobs:" + kind or result.get("visible") is not True:
            raise ValueError("wrong renderer or hidden body")
        if result.get("pose") not in ("", "idle"):
            continue
        age, phase, amount = (result[k] for k in ("entity_age", "stride_phase", "stride_amount"))
        if not all(math.isfinite(n) for n in (age, phase, amount)):
            raise ValueError("nonfinite animation clocks")
        if kind == "kangaroo":
            part = "chest"
            expected = .1745 - .04 * math.cos(.05 * age) + .1
        else:
            part, frequency, amplitude, rest = STRIDES[kind]
            expected = rest + math.cos(frequency * phase) * amplitude * amount
        actual = result["part_pose." + part][3]
        if not math.isfinite(actual) or abs(actual - expected) > .003:
            raise ValueError(f"{kind} {part}: expected {expected}, observed {actual}")
        frames.append((age, amount, actual))
    if len(frames) < 3 or len({int(t) for t, _, _ in frames}) < 3:
        raise ValueError("need three distinct submitted frames")
    if min(a for _, a, _ in frames) > .01:
        raise ValueError("no stationary frame")
    if kind != "kangaroo" and max(a for _, a, _ in frames) < .05:
        raise ValueError("no measured stride")
    values = [v for _, _, v in frames]
    if max(values) - min(values) < .005:
        raise ValueError("no observed joint movement")
    return len(frames)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: check_alex_mammal_motion.py SPECIES REPORT.json")
    count = check(json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")), sys.argv[1])
    print(f"{count} independently checked post-draw frames for {sys.argv[1]}")
