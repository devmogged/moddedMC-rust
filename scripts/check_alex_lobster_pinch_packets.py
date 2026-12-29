#!/usr/bin/env python3
"""Inspect a fenced Minecraft 26.3 client capture, never a screenshot or entity NBT."""
import argparse
import json
import math
from pathlib import Path
import struct

PACKETS = Path(__file__).resolve().parents[1] / "engine/pumpkin/assets/packets.json"
PLAY = json.loads(PACKETS.read_bytes())["clientbound"]["play"]
CUSTOM_PAYLOAD = PLAY["custom_payload"]
SOUND = PLAY["sound"]
CHANNEL = b"moddedmc:mob_presentation"
PREFIX = bytes([len(CHANNEL)]) + CHANNEL
ACTIVE = "000be174-0000-0006-0000-000200000001"
BYSTANDER = "000be174-0000-0006-0000-000200000002"
JOINTS = {"arm_left":45, "arm_right":-45, "hand_left":-30, "hand_right":30}
TRAJECTORY = [0, 1, 2, 3, 4, 5, 4, 3, 2, 1, 0]

def require(ok, reason):
    if not ok:
        raise ValueError(reason)

def packets(path):
    # The runner first confirms a fence in chat. Here we bound the capture and
    # reject truncated binary records; chat packets themselves are not retained.
    require(path.stat().st_size <= 32*1024*1024, "packet window exceeds the harness limit")
    data = path.read_bytes()
    cursor = 0
    while cursor < len(data):
        require(cursor + 8 <= len(data), "truncated capture header")
        kind, length = struct.unpack_from(">II", data, cursor)
        cursor += 8
        require(cursor + length <= len(data), "truncated packet payload")
        payload = data[cursor:cursor+length]
        cursor += length
        yield kind, payload


def messages(path):
    for kind, payload in packets(path):
        if kind == CUSTOM_PAYLOAD and payload.startswith(PREFIX):
            yield json.loads(payload[len(PREFIX):])


def verify_snap(path, mode):
    # Wire sound, not an .ogg file or proof of speaker playback.
    # The sound packet has an inline sound name with zero discriminator.
    name = b"alexsmobs:lobster_attack"
    inline = bytes([0, len(name)]) + name
    events = []
    for kind, payload in packets(path):
        if kind == SOUND and payload.startswith(inline):
            body = payload[len(inline):]
            require(len(body) == 30 and body[:2] == bytes([0, 6]),
                    "expected a positional neutral sound without a fixed range")
            x, y, z, volume, pitch = struct.unpack_from(">iiiff", body, 2)
            for fixed, origin in zip((x, y, z), (1030.5, 185, 1030.5)):
                require(abs(fixed / 8 - origin) <= 1.5, "sound was not at the attacking Lobster")
            require((volume, pitch) == (1.0, 1.0), "native snap gain/pitch unexpectedly changed")
            events.append("snap")
        elif kind == CUSTOM_PAYLOAD and payload.startswith(PREFIX):
            row = json.loads(payload[len(PREFIX):])
            if row["uuid"] == ACTIVE:
                left = row.get("parts", {}).get("arm_left", {}).get("rotation")
                events.append(None if left is None else round(left[1] * 5 / math.radians(45)))
    require(any(v != "snap" for v in events), "observer never received the Lobster")
    if mode == "silent":
        require("snap" not in events, "sound replayed after a save or late join")
    else:
        require(events.count("snap") == 1, f"expected exactly one local sound: {events}")
        if mode == "timed":
            index = events.index("snap")
            require(3 in events[:index] and 5 not in events[:index] and 5 in events[index+1:],
                    f"snap was not on the rising pinch: {events}")
    return events

def read_progress(rows):
    observed = []
    controls = 0
    for row in rows:
        uid = row["uuid"]
        if uid not in (ACTIVE, BYSTANDER):
            continue
        require(row["kind"]=="alexsmobs:lobster" and row["version"]==1, "wrong species/protocol")
        parts = row.get("parts", {})
        if uid == BYSTANDER:
            require(not parts, "untreated Lobster moved its claws")
            controls += 1
            continue
        require(row["variant"]=="blue", "attack changed the skin")
        if not parts:
            observed.append(None)
            continue
        require(parts.keys()==JOINTS.keys(), "wrong affected joints")
        left = parts["arm_left"]["rotation"][1]
        require(math.isfinite(left), "non-finite joint rotation")
        phase = round(left * 5 / math.radians(45))
        require(0 <= phase <= 5, "claw rotation out of bounds")
        for name, angle in JOINTS.items():
            part = parts[name]
            x, y, z = part["rotation"]
            require(x==z==0 and abs(y-math.radians(angle)*phase/5)<.00051, f"wrong {name} rotation")
            require(part["translation"]==[0,0,0] and part["scale"]==[1,1,1]
                    and part["visible"] is True, f"unexpected {name} movement or hiding")
        observed.append(phase)
    require(controls and observed, "positive and untouched UUIDs must both be tracked")
    return observed

def verify(rows, mode):
    states = read_progress(rows)
    phases = [v for v in states if v is not None]
    if mode in ("baseline", "restored"):
        require(not phases, "expected neutral throughout")
    elif mode == "ordinary":
        require(phases == TRAJECTORY and states[-1] is None, f"incomplete or repeated gesture: {states}")
    elif mode == "late":
        require(any(v>0 for v in phases) and phases[-1]==0 and states[-1] is None,
                f"late viewer did not observe active movement followed by neutral: {states}")
        require(any(phases==TRAJECTORY[i:] for i in range(len(TRAJECTORY))),f"out-of-order late phases: {phases}")
    elif mode == "interrupted":
        require(any(v>0 for v in phases) and phases==TRAJECTORY[:len(phases)]
                and len(phases)<len(TRAJECTORY), f"no in-flight gesture before save: {states}")
    else:
        raise ValueError("unknown mode")
    return states

if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("baseline","ordinary","late","interrupted","restored"))
    parser.add_argument("capture", type=Path)
    parser.add_argument("--snap", choices=("timed", "nearby", "silent"))
    args=parser.parse_args()
    print(verify(messages(args.capture), args.mode))
    if args.snap:
        print(verify_snap(args.capture, args.snap))
