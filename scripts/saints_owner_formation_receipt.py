#!/usr/bin/env python3
"""Measure the actual noncombat owner-follow path target in a stock bot capture."""

import argparse
import json
import math
from pathlib import Path
import struct

# Minecraft 26.4.1 (protocol 778), assets/packets.json clientbound.play.custom_payload.
CUSTOM_PAYLOAD = 25
CHANNEL = b"moddedmc:debug_overlay"
MAX_WINDOW = 32 * 1024 * 1024
MAX_DEBUG = 65536
OWNER_Z = 1032.5
OWNER_X = (1040.5, 1050.5)
TOLERANCE = 0.02


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate debug field")
        result[key] = value
    return result


def nonfinite(_value):
    raise ValueError("nonfinite debug value")


def varint(data):
    value = 0
    for index in range(min(5, len(data))):
        byte = data[index]
        value |= (byte & 127) << (index * 7)
        if byte & 128 == 0:
            if index == 4 and byte > 7:
                raise ValueError("oversized channel length")
            return value, index + 1
    raise ValueError("invalid channel length")


def debug_packets(data):
    if not 0 < len(data) <= MAX_WINDOW:
        raise ValueError("missing or oversized packet capture")
    offset = 0
    while offset < len(data):
        if len(data) - offset < 8:
            raise ValueError("truncated packet header")
        packet_id, length = struct.unpack_from(">iI", data, offset)
        offset += 8
        if length > len(data) - offset:
            raise ValueError("truncated packet payload")
        payload = data[offset:offset + length]
        offset += length
        if packet_id != CUSTOM_PAYLOAD:
            continue
        name_len, position = varint(payload)
        if name_len > len(payload) - position:
            raise ValueError("truncated payload channel")
        if payload[position:position + name_len] != CHANNEL:
            continue
        body = payload[position + name_len:]
        if not 0 < len(body) <= MAX_DEBUG:
            raise ValueError("invalid debug overlay size")
        message = json.loads(body, object_pairs_hook=unique_object, parse_constant=nonfinite)
        if not isinstance(message, dict):
            raise ValueError("invalid debug packet")
        yield message


def is_following(brain):
    goals = brain.get("behaviours")
    return (
        brain.get("name") == "saintsdragons:cindervane"
        and brain.get("tamed") is True
        and brain.get("order") == "follow"
        and brain.get("flying") is True
        and brain.get("target") is None
        and isinstance(goals, list)
        and any(isinstance(goal, dict) and goal.get("key") == 6
                and goal.get("name") == "follow_owner" and goal.get("running") is True
                for goal in goals)
    )


def verify(data, corrected):
    brain = None
    entity = None
    counts = [0, 0]
    trails = (3.0, 1.5 if corrected else 3.0)
    for message in debug_packets(data):
        if message.get("type") == "brain":
            brain = message
            continue
        if message.get("type") != "path":
            continue
        # The stock debug tick emits brain then path for the selected actor.
        previous = brain
        brain = None
        if not previous or previous.get("entity") != message.get("entity") or not is_following(previous):
            continue
        route = message.get("route")
        if not isinstance(route, dict) or route.get("mode") != "flight" or message.get("landing") is not False:
            continue
        target = route.get("target")
        if not isinstance(target, list) or len(target) != 3 or not all(
            type(v) in (int, float) and math.isfinite(v) for v in target
        ):
            continue
        # Owner X is moved ten blocks to force a distinct route request.
        # Ignore takeoff / unrelated route targets; no vertical equivalence claim.
        phase = next((i for i, x in enumerate(OWNER_X) if abs(target[0] - x) <= TOLERANCE), None)
        if phase is None or not 243 <= target[1] <= 252:
            continue
        actor = message.get("entity")
        if type(actor) is not int or actor <= 0 or (entity is not None and actor != entity):
            raise ValueError("formation observations did not follow one selected actor")
        entity = actor
        if phase == 0 and counts[1]:
            raise ValueError("old formation phase returned after pitched phase")
        expected_z = OWNER_Z - trails[phase]
        if abs(target[2] - expected_z) > TOLERANCE:
            raise ValueError(f"phase {phase}: actual path target z={target[2]} not {expected_z}")
        counts[phase] += 1
    if min(counts) < 2:
        raise ValueError(f"need two running owner-follow path receipts in each phase: {counts}")
    return entity, counts


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("variant", choices=("before", "after"))
    parser.add_argument("capture", type=Path)
    args = parser.parse_args()
    if not 0 < args.capture.stat().st_size <= MAX_WINDOW:
        raise ValueError("missing or oversized capture file")
    with args.capture.open("rb") as source:
        data = source.read(MAX_WINDOW + 1)
    actor, counts = verify(data, args.variant == "after")
    print(f"Actual one selected running noncombat follower {actor}: level {counts[0]} and pitched {counts[1]} path target receipts; "
          f"horizontal trailing offsets 3 and {1.5 if args.variant == 'after' else 3} blocks")


if __name__ == "__main__":
    main()
