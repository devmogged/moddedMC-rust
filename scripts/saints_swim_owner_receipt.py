#!/usr/bin/env python3
"""Verify actual noncombat submerged-owner swim targets in a stock bot capture."""

import argparse
import math
from pathlib import Path

from saints_owner_formation_receipt import MAX_WINDOW, debug_packets

OWNER = (1063.5, 202.0, 1032.5)
# Standing stock player height (actual Creative flight in the fixture).
OFFSET = 1.8 * 0.35
TOLERANCE = 0.02


def is_following(brain):
    goals = brain.get("behaviours")
    return (
        brain.get("name") == "saintsdragons:volitans"
        and brain.get("tamed") is True
        and brain.get("order") == "follow"
        and brain.get("flying") is False
        and brain.get("target") is None
        and isinstance(goals, list)
        and any(isinstance(g, dict) and g.get("key") == 641
                and g.get("name") == "swim_idle" and g.get("running") is True
                for g in goals)
    )


def verify(data, corrected):
    prior = None
    actor = None
    count = 0
    expected = OWNER[1] + (OFFSET if corrected else 0.0)
    for message in debug_packets(data):
        if message.get("type") == "brain":
            prior = message
            continue
        if message.get("type") != "path":
            continue
        brain, prior = prior, None
        if not brain or brain.get("entity") != message.get("entity") or not is_following(brain):
            continue
        route = message.get("route")
        if message.get("landing") is not False or not isinstance(route, dict) or route.get("mode") != "swim":
            continue
        target = route.get("target")
        if not isinstance(target, list) or len(target) != 3 or any(
            type(n) not in (int, float) or not math.isfinite(n) for n in target
        ):
            continue
        if abs(target[0] - OWNER[0]) > TOLERANCE or abs(target[2] - OWNER[2]) > TOLERANCE:
            continue
        entity = message.get("entity")
        if type(entity) is not int or entity <= 0 or (actor is not None and actor != entity):
            raise ValueError("swim target observations changed selected actor")
        actor = entity
        if abs(target[1] - expected) > TOLERANCE:
            raise ValueError(f"actual submerged owner target y={target[1]}, expected {expected}")
        count += 1
    if count < 2:
        raise ValueError(f"need two actual noncombat selected swim target receipts, found {count}")
    return actor, count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("before", "after"))
    parser.add_argument("capture", type=Path)
    args = parser.parse_args()
    if not 0 < args.capture.stat().st_size <= MAX_WINDOW:
        raise ValueError("missing or oversized capture")
    with args.capture.open("rb") as source:
        data = source.read(MAX_WINDOW + 1)
    actor, count = verify(data, args.variant == "after")
    print(f"Actual selected submerged noncombat follower {actor}: {count} swim target receipts; "
          f"same owner x,z; target Y={OWNER[1] + (OFFSET if args.variant == 'after' else 0.0):.2f}")


if __name__ == "__main__":
    main()
