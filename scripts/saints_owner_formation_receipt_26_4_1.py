#!/usr/bin/env python3
"""Read one explicit Minecraft 26.4.1 Saints owner-formation capture profile.

The historical 26.3 receipt parser is unchanged. This decoder is not proof
that a supplied capture came from a matched or actually executed fixture.
"""

import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import stat
import struct

import saints_owner_formation_receipt as historical
from saints_owner_formation_receipt import (
    CHANNEL, MAX_DEBUG, MAX_WINDOW, OWNER_X, OWNER_Z, TOLERANCE,
    is_following, nonfinite, unique_object, varint,
)


ENGINE_PIN = "d06740ebd2739f98afb125ea2f076abf1cb89037"
PACKET_REGISTRY_BLOB = "9b57df594cde7186508f1933e7463be5b7197d24"
GAME_VERSION_BLOB = "b695b74fde1320d79d66703e98c3fbf4c36b4453"
HISTORICAL_HELPER_BLOB = "cb0215f82b06df31292cfd131894e26c70c5c1f3"
REGISTRY_VERSION = 778
ADVERTISED_PROTOCOL = 779
CURRENT_CUSTOM_PAYLOAD = 25
MAX_MANIFEST = 65536


def bounded_read(path, limit):
    before = path.lstat()
    if (not stat.S_ISREG(before.st_mode) or before.st_nlink != 1
            or not 0 < before.st_size <= limit):
        raise ValueError("missing, linked, nonregular or oversized receipt input")
    with path.open("rb") as source:
        opened = os.fstat(source.fileno())
        if (not stat.S_ISREG(opened.st_mode) or opened.st_nlink != 1
                or (opened.st_dev, opened.st_ino, opened.st_size)
                != (before.st_dev, before.st_ino, before.st_size)):
            raise ValueError("receipt input changed before reading")
        data = source.read(limit + 1)
        ended = os.fstat(source.fileno())
        if (len(data) != opened.st_size
                or (ended.st_size, ended.st_mtime_ns, ended.st_ctime_ns)
                != (opened.st_size, opened.st_mtime_ns, opened.st_ctime_ns)):
            raise ValueError("receipt input changed during reading")
    return data


def git_blob(raw):
    return hashlib.sha1(
        f"blob {len(raw)}\0".encode("ascii") + raw, usedforsecurity=False
    ).hexdigest()


def verify_historical_helpers():
    data = bounded_read(Path(historical.__file__), MAX_MANIFEST)
    if git_blob(data) != HISTORICAL_HELPER_BLOB:
        raise ValueError("historical receipt helper source changed")


def verify_profile(packet_bytes, game_bytes):
    if git_blob(packet_bytes) != PACKET_REGISTRY_BLOB:
        raise ValueError("packet registry is not the exact current profile")
    if git_blob(game_bytes) != GAME_VERSION_BLOB:
        raise ValueError("game metadata is not the exact current profile")
    packets = json.loads(packet_bytes, object_pairs_hook=unique_object, parse_constant=nonfinite)
    game = json.loads(game_bytes, object_pairs_hook=unique_object, parse_constant=nonfinite)
    payload = packets["clientbound"]["play"]["custom_payload"]
    if (type(packets["version"]) is not int or packets["version"] != REGISTRY_VERSION
            or type(payload) is not int or payload != CURRENT_CUSTOM_PAYLOAD
            or game["id"] != "26.4.1" or type(game["protocol_version"]) is not int
            or game["protocol_version"] != ADVERTISED_PROTOCOL):
        raise ValueError("inconsistent current packet/game profile")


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
        if packet_id != CURRENT_CUSTOM_PAYLOAD:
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


def verify(data):
    brain = None
    entity = None
    counts = [0, 0]
    trails = (3.0, 1.5)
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
    parser.add_argument("capture", type=Path, nargs="?")
    parser.add_argument("--packet-registry", type=Path, required=True)
    parser.add_argument("--game-version", type=Path, required=True)
    parser.add_argument("--validate-profile", action="store_true")
    args = parser.parse_args()
    if (args.capture is None) != args.validate_profile:
        parser.error("supply a capture or --validate-profile, not both")
    verify_historical_helpers()
    verify_profile(
        bounded_read(args.packet_registry, MAX_MANIFEST),
        bounded_read(args.game_version, MAX_MANIFEST),
    )
    print(f"Current source profile {ENGINE_PIN}: Minecraft 26.4.1, "
          f"registry {REGISTRY_VERSION}, advertised {ADVERTISED_PROTOCOL}, "
          f"clientbound custom payload {CURRENT_CUSTOM_PAYLOAD}")
    if args.validate_profile:
        return
    actor, counts = verify(bounded_read(args.capture, MAX_WINDOW))
    print(f"Current-profile receipt for selected follower {actor}: "
          f"{counts[0]} level and {counts[1]} pitched path target observations; "
          "horizontal trailing offsets 3 and 1.5 blocks. "
          "Matched input and actual scene custody still required.")


if __name__ == "__main__":
    main()
