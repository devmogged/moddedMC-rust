#!/usr/bin/env python3
"""Check independently calculated local rotation channels in real-client reports."""

import json
import math
from pathlib import Path
import sys


def opening_angle(sample, degrees):
    # Citadel eases the opening five ticks of the pose while cycles
    # already run on the entity clock. A settled pose has no active keyframe.
    progress = sample["keyframe_progress"]
    angle = math.radians(degrees)
    if progress is None:
        return angle
    if not 0 <= progress <= 1:
        raise ValueError("Invalid keyframe progress")
    return angle * math.sin(math.pi * progress / 2)


def expected(kind, r):
    t = r["entity_age"]
    w = r["stride_phase"]
    a = r["stride_amount"]
    if not all(math.isfinite(x) for x in (t, w, a)):
        raise ValueError("Nonfinite sampled clock")
    c = math.cos
    if kind == "hummingbird":
        spread = opening_angle(r, 100)
        return [
            ("wingL", 5, -spread + 1.84*c(2.3*t)),
            ("wingR", 5, spread - 1.84*c(2.3*t)),
        ]
    if kind == "fly":
        return [
            ("mouth", 3, .08*c(.28*t-1)+.2),
            ("mouth", 5, .04*c(.28*t-2)),
        ]
    if kind == "sunbird":
        return [
            ("right_wing", 5, .6*c(.2*t)),
            ("left_wing", 5, -.6*c(.2*t)),
            ("right_wing2", 5, .6*c(.2*t-1.2)),
        ]
    if kind == "blue_jay" and r["pose"] == "":
        return [
            ("crest", 3, .3491+.1*c(.1*t+2)),
            ("tail", 3, .1*c(.1*t+1)+.3*c(.95*w+1)*a),
        ]
    if kind == "seagull":
        return [("tail", 4, .1*c(.1*t+1))]
    if kind == "bald_eagle" and r["pose"] == "":
        return [("tail", 3, .392+.1*c(.07*t+1)+.05)]
    if kind == "emu" and r["pose"] == "":
        return [
            ("neck1", 3, .1*c(.05*t)-.1 + (.4*c(.4*w+1)+math.radians(120))*a),
            ("neck2", 3, -(.1*c(.05*t+1)+.15)
             - (.32*c(.4*w+1.3)+math.radians(60))*a),
        ]
    if kind == "crimson_mosquito":
        return [
            ("antennaL", 3, 1.2217+.075*c(.5*t)+.1),
            ("antennaR", 3, 1.2217+.075*c(.5*t)+.1),
        ]
    if kind == "shoebill" and r["pose"] == "":
        return [("tail", 5, -.1*c(.1*t))]
    if kind == "soul_vulture":
        return [("heart", 3, .1*c(.1*t+2))]
    if kind == "sugar_glider":
        return [
            ("rightEar", 5, .25*c(.1*t)-.05),
            ("leftEar", 5, -(.25*c(.1*t)-.05)),
        ]
    if kind == "potoo" and r["pose"] in {"ground", "perch", "sleep"}:
        tail = opening_angle(r, 85) if r["pose"] == "ground" else 0.
        return [
            ("tail", 3, tail),
            ("body", 5, -.16*c(1.6*w)*a),
        ]
    return []


def check(file):
    report = json.loads(Path(file).read_text(encoding="utf-8"))
    if report.get("status") != "PASS":
        raise ValueError("Only passing harness reports are eligible")
    by_entity = {}
    for step in report["steps"]:
        r = step.get("result") or {}
        renderer = r.get("renderer", "")
        if not r.get("custom") or not renderer.startswith("alexsmobs:"):
            continue
        if not r.get("visible"):
            raise ValueError("Invisible submitted entity")
        kind = renderer.split(":", 1)[1]
        rows = expected(kind, r)
        if not rows:
            continue
        values = []
        for bone, axis, wanted in rows:
            actual = r["part_pose." + bone][axis]
            if not math.isfinite(actual) or abs(actual-wanted) > .0025:
                raise ValueError(
                    f"{kind} {bone}[{axis}] expected {wanted}, observed {actual}"
                )
            values.append(actual)
        by_entity.setdefault((kind, r["entity"]), []).append(
            (r["entity_age"], values)
        )
    if not by_entity:
        raise ValueError("No eligible source-qualified rendered samples")
    for (kind, uuid), samples in by_entity.items():
        if len({int(t) for t, _ in samples}) < 2:
            raise ValueError(f"{kind} {uuid} needs distinct rendered ages")
        if kind != "potoo":
            first = [values[0] for _, values in samples]
            if max(first) - min(first) < .001:
                raise ValueError(f"{kind} {uuid} did not visibly advance")
        print(kind, uuid, len(samples), "verified submitted frames")
    return set(k for k, _ in by_entity)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("Supply one or more real-client JSON reports")
    verified = set()
    for report in sys.argv[1:]:
        verified.update(check(report))
    print("Verified species:", ", ".join(sorted(verified)))
