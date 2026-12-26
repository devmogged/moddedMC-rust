"""Verify captured 26.3 play packets from the three neutral marker observers."""
import hashlib
import json
from pathlib import Path
import struct
import sys

# Version 26.3, pinned pumpkin-data generated clientbound.play.CUSTOM_PAYLOAD.
PACKET_ID = 24
CHANNEL = b"moddedmc:mob_presentation"
PREFIX = bytes([len(CHANNEL)]) + CHANNEL
MARKER = "00000000-0000-4000-8000-000000000001"
LEGACY = "00000000-0000-4000-8000-000000000002"
KIND_MARKER = "abi_named_actor_visual:marker"
KIND_LEGACY = "abi_named_actor_visual:legacy"
PROFILES = (
    ("spawn", "upright", "cutout", 0xFFFFCC88),
    ("active", "upright", "translucent", 0x80FF8040),
    ("active", "motion", "translucent", 0x40FF8040),
    ("fade", "upright", "translucent", 0x20FF8040),
)


def unique(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError(f"duplicate JSON key {key}")
        out[key] = value
    return out


def invalid_constant(value):
    raise ValueError(f"nonfinite JSON constant {value}")


def packets(path):
    if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= 32 << 20:
        raise ValueError(f"missing or overlarge capture {path.name}")
    raw = path.read_bytes()
    print(path.name, hashlib.sha256(raw).hexdigest())
    offset = 0
    while offset < len(raw):
        if len(raw) - offset < 8:
            raise ValueError("truncated capture header")
        packet_id, size = struct.unpack_from(">iI", raw, offset)
        offset += 8
        end = offset + size
        if end > len(raw):
            raise ValueError("truncated packet")
        payload = raw[offset:end]
        offset = end
        if packet_id != PACKET_ID or not payload.startswith(PREFIX):
            continue
        data = payload[len(PREFIX):]
        if not 0 < len(data) <= 32768:
            raise ValueError("invalid presentation size")
        value = json.loads(data, object_pairs_hook=unique, parse_constant=invalid_constant)
        if not isinstance(value, dict):
            raise ValueError("expected presentation object")
        yield value


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def verify(path, expected):
    seen = []
    first_ages = {}
    last_age = {}
    ids = {MARKER: set(), LEGACY: set()}
    legacy_variant = False
    for packet in packets(path):
        uuid, kind = packet.get("uuid"), packet.get("kind")
        if uuid not in ids and kind not in (KIND_MARKER, KIND_LEGACY):
            continue
        require(uuid in ids, f"unexpected fixture UUID {uuid}")
        require(kind == (KIND_MARKER if uuid == MARKER else KIND_LEGACY), "kind/UUID mismatch")
        entity, age = packet.get("entity"), packet.get("age")
        require(type(entity) is int and entity >= 0 and type(age) is int and 0 <= age <= 0xFFFFFFFF,
                "invalid entity/age")
        require(type(packet.get("version")) is int and packet["version"] == 1, "packet version")
        ids[uuid].add(entity)
        if uuid == LEGACY:
            require(packet.get("pose") == "flight" and "actor" not in packet, "legacy projection changed")
            require(packet.get("variant") in ("", "legacy"), "unexpected legacy variant")
            legacy_variant |= packet["variant"] == "legacy"
            continue
        if "actor" not in packet:
            require(not seen and packet.get("pose") == "flight" and packet.get("variant") == "",
                    "opt-in marker reverted to legacy")
            continue
        actor = packet["actor"]
        require(isinstance(actor, dict)
                and set(actor) == {"version", "orientation", "material", "argb"}
                and type(actor["version"]) is int and actor["version"] == 1
                and type(actor["argb"]) is int and 0 <= actor["argb"] <= 0xFFFFFFFF,
                "invalid actor style")
        profile = (packet.get("pose"), actor["orientation"], actor["material"], actor["argb"])
        require(packet.get("variant") == "neutral" and profile in PROFILES, f"wrong profile {profile}")
        if not seen or seen[-1] != profile:
            seen.append(profile)
            first_ages[profile] = age
        if profile in last_age:
            require(age >= last_age[profile], f"same style restarted pose {profile}")
        last_age[profile] = age
    require(all(len(values) == 1 for values in ids.values())
            and ids[MARKER].isdisjoint(ids[LEGACY]), "did not observe both exact distinct carriers")
    require(legacy_variant, "missing old variant-only callback")
    require(tuple(seen) == expected, f"expected profiles {expected}, observed {seen}")
    if len(expected) == 4:
        require(first_ages[PROFILES[1]] == 0 and first_ages[PROFILES[3]] == 0,
                f"new pose did not reset age: {first_ages}")
        require(first_ages[PROFILES[2]] >= 5,
                f"style-only active update restarted its pose: {first_ages}")
    print(path.name, "actual profiles and first server ages:", first_ages,
          "legacy flight/cutout unchanged; distinct marker IDs", ids)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("usage: verify_packets.py CAPTURE_DIR")
    capture = Path(sys.argv[1])
    if not capture.is_dir():
        raise SystemExit("capture directory is missing")
    verify(capture / "bot-styleviewer.packets", PROFILES)
    verify(capture / "bot-stylelate.packets", (PROFILES[-1],))
    verify(capture / "bot-stylecold.packets", (PROFILES[-1],))


if __name__ == "__main__":
    main()
