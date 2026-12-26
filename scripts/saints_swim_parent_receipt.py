#!/usr/bin/env python3
"""Measure one wild juvenile's actual nearest-adult swim target."""

import argparse
import math
from pathlib import Path

from saints_owner_formation_receipt import MAX_WINDOW, debug_packets

ADULT = (1051.5, 202.0, 1032.5)
SUBJECT = (1040.5, 202.0, 1032.5)
# Farther same-species adult, closer different species, closer same-species baby.
INELIGIBLE = ((1040.5, 1044.5), (1033.5, 1032.5), (1040.5, 1028.5))
TOLERANCE = 0.03


def point(value):
    if not isinstance(value, list) or len(value) != 3 or any(
        type(n) not in (int, float) or not math.isfinite(n) for n in value
    ):
        return None
    return value


def same_xz(a, x, z):
    return abs(a[0] - x) <= TOLERANCE and abs(a[2] - z) <= TOLERANCE


def wild(brain):
    return (brain.get("name") == "saintsdragons:volitans"
            and brain.get("tamed") is False and brain.get("order") == "wander"
            and brain.get("flying") is False and brain.get("target") is None)


def active_swim(brain):
    goals = brain.get("behaviours")
    return isinstance(goals, list) and any(
        isinstance(g, dict) and g.get("key") == 641 and g.get("name") == "swim_idle"
        and g.get("running") is True for g in goals
    )


def verify(data, corrected):
    brain, adult_position = None, None
    adult = None
    baby = None
    measured = []
    baby_samples = 0
    followed = 0
    for message in debug_packets(data):
        kind = message.get("type")
        if kind == "brain":
            brain, adult_position = message, None
            continue
        if not brain or not wild(brain) or brain.get("entity") != message.get("entity"):
            continue
        actor = message.get("entity")
        if type(actor) is not int or actor <= 0:
            raise ValueError("invalid selected actor")
        if kind == "path":
            position = point(message.get("position"))
            if position is None:
                continue
            if math.dist(position, ADULT) <= 0.1 and not active_swim(brain):
                if baby is not None or (adult is not None and actor != adult):
                    raise ValueError("adult selection changed")
                adult, adult_position = actor, position
                continue
            if not active_swim(brain):
                continue
            if len(measured) < 2 or actor == adult:
                raise ValueError("missing separate measured adult or juvenile identity")
            if baby is None:
                if math.dist(position, SUBJECT) > 2.5:
                    raise ValueError("initial active juvenile did not match fixture origin")
                baby = actor
            if actor != baby:
                raise ValueError("selected juvenile changed")
            baby_samples += 1
            route = message.get("route")
            if message.get("landing") is not False or not isinstance(route, dict) or route.get("mode") != "swim":
                continue
            target = point(route.get("target"))
            if target is None:
                continue
            expected = measured[0]
            if same_xz(target, expected[0], expected[2]):
                matches = abs(target[1] - expected[1]) <= TOLERANCE
                if corrected and not matches:
                    raise ValueError(f"nearest adult target Y={target[1]}, expected {expected[1]}")
                if matches:
                    if not corrected:
                        raise ValueError("baseline unexpectedly used the exact adult follow target")
                    followed += 1
            elif corrected and not followed and any(same_xz(target, x, z) for x, z in INELIGIBLE):
                raise ValueError("a different fixture actor was selected first")
        elif kind == "vision" and adult_position is not None:
            eye = point(message.get("eye"))
            if (actor != adult or eye is None or not same_xz(eye, adult_position[0], adult_position[2])
                    or eye[1] <= adult_position[1]):
                raise ValueError("missing or invalid actual adult eye position")
            expected = [adult_position[0], adult_position[1] + (eye[1] - adult_position[1]) * 0.5, adult_position[2]]
            if measured and math.dist(expected, measured[0]) > TOLERANCE:
                raise ValueError("adult moved or observed eye height changed")
            measured.append(expected)
            adult_position = None
    if len(measured) < 2 or baby_samples < 2 or (corrected and followed < 2):
        raise ValueError(f"need actual adult-eye and juvenile swim receipts: {len(measured)}, {baby_samples}, {followed}")
    return adult, baby, len(measured), baby_samples, followed, measured[0][1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("before", "after"))
    parser.add_argument("capture", type=Path)
    args = parser.parse_args()
    if not 0 < args.capture.stat().st_size <= MAX_WINDOW:
        raise ValueError("missing or oversized capture")
    with args.capture.open("rb") as source:
        result = verify(source.read(MAX_WINDOW + 1), args.variant == "after")
    adult, baby, eye_samples, baby_samples, followed, target_y = result
    print(f"Actual selected adult {adult}: {eye_samples} live eye/feet observations; "
          f"derived nearest-adult target Y={target_y:.6f}. Selected wild juvenile {baby}: "
          f"{baby_samples} running swim receipts, {followed} exact nearest-adult targets")


if __name__ == "__main__":
    main()
