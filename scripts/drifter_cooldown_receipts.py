"""Read exact selected Java cooldown packet IDs in a moddedmc-bot capture.

Historical 26.3 packet registry 777 (default) uses COOLDOWN 22, SOUND 119,
ItemShieldBreak registry ordinal 1460 (wire 1461), 1991 sound-event IDs.
The current pinned 26.4.1 packet registry 778 uses 23, 120, ordinal 1007
(wire 1008) and 2049 IDs. These explicit profiles are packet-registry
versions, not the advertised game protocol. The caller must establish a
matched host/bot capture; the frame format cannot identify its own version.
Both pins write the same signed VarInt duration and length-delimited group,
IdOr<SoundEvent>, player category 7 and bounded positional packet.
Capture.record writes each frame as big-endian i32 packet ID, u32 length and
exact uncompressed payload (32 MiB bound). This checks exact cooldown and
shield-break sound-event packet receipts, not rendering or audio playback.
"""
import argparse
import math
from pathlib import Path
import re
import struct

MAX_BYTES = 32 * 1024 * 1024
COOLDOWN_ID = 22
SOUND_ID = 119
SHIELD_BREAK_WIRE_ID = 1461
SOUND_COUNT = 1991
# The old public constants also remain the historical default for existing callers.
# Tuple: cooldown packet, positional sound packet, shield-break wire selector,
# largest allowed wire selector (one plus the last zero-based registry ordinal).
REGISTRY_PROFILES = {
    777: (COOLDOWN_ID, SOUND_ID, SHIELD_BREAK_WIRE_ID, SOUND_COUNT),
    778: (23, 120, 1008, 2049),
}
PLAYER_SOUND_CATEGORY = 7
SHIELD_GROUPS = {"shield", "minecraft:shield"}
SHIELD_BREAK_NAMES = {"item.shield.break", "minecraft:item.shield.break"}
KEY = re.compile(r"(?:[a-z0-9_.-]+:)?[a-z0-9/_.-]+\Z")


def registry_profile(registry_version):
    if type(registry_version) is not int or registry_version not in REGISTRY_PROFILES:
        raise ValueError("unsupported cooldown packet registry version")
    return REGISTRY_PROFILES[registry_version]


def frames(data):
    if not data or len(data) > MAX_BYTES:
        raise ValueError("empty or oversized packet capture")
    cursor = 0
    while cursor < len(data):
        if len(data) - cursor < 8:
            raise ValueError("truncated frame header")
        packet_id, size = struct.unpack_from(">iI", data, cursor)
        cursor += 8
        if packet_id < 0 or size > len(data) - cursor:
            raise ValueError("invalid packet ID or frame length")
        end = cursor + size
        yield packet_id, memoryview(data)[cursor:end]
        cursor = end


def positive_varint(data, cursor):
    value = 0
    for index in range(5):
        if cursor >= len(data):
            raise ValueError("truncated VarInt")
        byte = data[cursor]
        cursor += 1
        if index == 4 and byte & 0xF8:
            raise ValueError("negative or overflowing signed VarInt")
        value |= (byte & 0x7F) << (7 * index)
        if byte & 0x80 == 0:
            if index and value < 1 << (7 * index):
                raise ValueError("noncanonical VarInt")
            return value, cursor
    raise ValueError("oversized VarInt")


def identifier(payload, cursor):
    size, cursor = positive_varint(payload, cursor)
    if not size or size > len(payload) - cursor or size > 4 * 32767:
        raise ValueError("invalid resource identifier length")
    end = cursor + size
    try:
        key = payload[cursor:end].tobytes().decode("utf-8", "strict")
    except UnicodeDecodeError as error:
        raise ValueError("invalid resource identifier encoding") from error
    if KEY.fullmatch(key) is None:
        raise ValueError("invalid resource identifier")
    return key, end


def cooldown(payload):
    key, cursor = identifier(payload, 0)
    ticks, cursor = positive_varint(payload, cursor)
    if cursor != len(payload):
        raise ValueError("trailing cooldown packet bytes")
    return key, ticks


def shield_break_sound(payload, registry_version=777):
    """Decode the exact selected pinned positional CSoundEffect payload."""
    _, _, shield_break_wire_id, sound_count = registry_profile(registry_version)
    selector, cursor = positive_varint(payload, 0)
    if selector == 0:
        name, cursor = identifier(payload, cursor)
        is_break = name in SHIELD_BREAK_NAMES
        if cursor >= len(payload) or payload[cursor] not in (0, 1):
            raise ValueError("invalid inline sound range option")
        has_range = payload[cursor] == 1
        cursor += 1
        if has_range:
            if len(payload) - cursor < 4:
                raise ValueError("truncated inline sound range")
            (distance,) = struct.unpack_from(">f", payload, cursor)
            if not math.isfinite(distance):
                raise ValueError("invalid inline sound range")
            cursor += 4
    else:
        if selector > sound_count:
            raise ValueError("sound registry ID out of pinned range")
        is_break = selector == shield_break_wire_id
    category, cursor = positive_varint(payload, cursor)
    # Positional sound has three i32 coordinates, volume/pitch as f32, seed as i64.
    if category > 10 or len(payload) - cursor != 28:
        raise ValueError("invalid positional sound packet layout")
    _, _, _, volume, pitch, _ = struct.unpack_from(">iiiffq", payload, cursor)
    if not math.isfinite(volume) or not math.isfinite(pitch):
        raise ValueError("nonfinite positional sound")
    if is_break and category != PLAYER_SOUND_CATEGORY:
        raise ValueError("shield break sound is not in the player category")
    return is_break


def verify_shield(data, expected, registry_version=777):
    cooldown_id, sound_id, _, _ = registry_profile(registry_version)
    if expected not in (60, 100):
        raise ValueError("expected exact Drifter dash or spin duration")
    found = []
    break_count = 0
    for packet_id, payload in frames(data):
        if packet_id == cooldown_id:
            key, ticks = cooldown(payload)
            if key in SHIELD_GROUPS:
                found.append((key, ticks))
                if len(found) > 1:
                    raise ValueError("multiple shield cooldown receipts")
        elif packet_id == sound_id and shield_break_sound(payload, registry_version):
            break_count += 1
            if break_count > 1:
                raise ValueError("multiple shield-break sound receipts")
    if not found or found[0][1] != expected:
        raise ValueError(f"expected exactly one {expected}-tick shield receipt, got {found}")
    if break_count != 1:
        raise ValueError("missing shield-break sound receipt")
    return found[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("--expected", type=int, choices=(60, 100), required=True)
    parser.add_argument("--packet-registry-version", type=int, choices=tuple(REGISTRY_PROFILES), default=777,
                        help="exact pinned packet registry version (default: historical 777)")
    args = parser.parse_args()
    try:
        with args.capture.open("rb") as stream:
            key, ticks = verify_shield(stream.read(MAX_BYTES + 1), args.expected, args.packet_registry_version)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    print(f"Actual received shield cooldown: group={key} ticks={ticks}, count=1; shield-break sound packets=1")


if __name__ == "__main__":
    main()
