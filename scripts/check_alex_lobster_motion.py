#!/usr/bin/env python3
"""Check actual post-draw bone transforms against independent 1.22.9 source equations."""
import json
import math
from pathlib import Path
import sys


def check(report):
    if report["status"] != "PASS":
        raise ValueError("only a fully passing real-client report is eligible")
    seen = []
    for step in report["steps"]:
        r = step.get("result") or {}
        if r.get("entity") != "00000000-0000-0000-0000-000000004308" or not r.get("custom"):
            continue
        t, w, a = (r[key] for key in ("entity_age", "stride_phase", "stride_amount"))
        if not all(math.isfinite(v) for v in (t, w, a)) or r["renderer"] != "alexsmobs:lobster":
            raise ValueError("ineligible frame")
        # Angles are radians, pivots use model pixels. These expressions use the
        # source model's rest pose, not the transformed values from the descriptor.
        swing = a * (.6 * math.cos(3*w + 1) + .1)
        expected = (
            ("antenna_left", 3, -.3054 + .3*math.cos(.15*t)),
            ("antenna_right", 3, -.3054 - .3*math.cos(.15*t)),
            ("tail", 3, .06*math.cos(.1*t + 1) - .1),
            ("tail2", 3, .045*math.cos(.1*t + 1) + .1),
            ("legs_left", 3, .48*math.cos(3*w)*a), ("legs_left", 4, swing),
            ("legs_right", 3, .48*math.cos(3*w)*a), ("legs_right", 4, -swing),
            ("body", 1, -1 - abs(2.4*math.sin(1.5*w)*a)),
            ("arm_left", 4, .6981 - .6*math.cos(3*w + 2)*a),
            ("arm_right", 4, -.6981 - .6*math.cos(3*w + 2)*a),
        )
        for part, axis, want in expected:
            actual = r["part_pose." + part][axis]
            if not math.isfinite(actual) or abs(want - actual) > .002:
                raise ValueError(f"{part}[{axis}] at age {t}: expected {want:.5f}, observed {actual}")
        seen.append((t, a, r["part_pose.antenna_left"][3]))
    if (len(seen) < 3 or max(row[1] for row in seen) < .05 or min(row[1] for row in seen) > .01
            or len({int(row[0]) for row in seen}) < 3
            or max(row[2] for row in seen)-min(row[2] for row in seen) < .04):
        raise ValueError("need distinct rendered frames, actual idle movement, rest, and nonzero stride")
    return len(seen)


if __name__ == "__main__":
    print(f"{check(json.loads(Path(sys.argv[1]).read_text()))} real-client frames matched 11 channels.")
