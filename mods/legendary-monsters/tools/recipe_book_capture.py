"""Check the actual add/remove/add frames received for one incremental book unlock (Java 26.3).

The input file is produced by moddedmc-bot's existing packet-fence capture. This proves
the payload sequence was received, not the client's rendered UI. Entry fields beyond
the display kind are covered by the separate engine codec tests.
"""
import argparse
import json
import struct
from pathlib import Path

MAX_WINDOW = 32 * 1024 * 1024


def varint(payload, offset):
    value = 0
    for shift in range(0, 35, 7):
        if offset >= len(payload):
            raise ValueError("truncated VarInt")
        byte = payload[offset]
        offset += 1
        if shift == 28 and byte > 7:
            raise ValueError("expected nonnegative signed 32-bit VarInt")
        value |= (byte & 127) << shift
        if byte < 128:
            return value, offset
    raise ValueError("invalid VarInt")


def verify(capture, registry):
    if len(capture) > MAX_WINDOW:
        raise ValueError("capture exceeds the bot's 32 MiB limit")
    if registry["version"] != 777:
        raise ValueError("this check is for Java 26.3 protocol 777")
    ids = registry["clientbound"]["play"]
    add, remove = ids["recipe_book_add"], ids["recipe_book_remove"]
    sequence = []
    offset = 0
    while offset < len(capture):
        if len(capture) - offset < 8:
            raise ValueError("truncated capture header")
        kind, length = struct.unpack_from(">iI", capture, offset)
        offset += 8
        if length > len(capture) - offset:
            raise ValueError("truncated capture body")
        if kind in (add, remove):
            if len(sequence) >= 3:
                raise ValueError("extra recipe book event inside the fenced window")
            sequence.append((kind, capture[offset:offset + length]))
        offset += length
    if [kind for kind, _ in sequence] != [add, remove, add]:
        raise ValueError("expected exactly one add, remove, add in order")
    first, taken, second = (body for _, body in sequence)
    n, cursor = varint(first, 0)
    display_id, cursor = varint(first, cursor)
    display_type, cursor = varint(first, cursor)
    if n != 1 or display_type != 3 or len(first) < cursor + 3 or first[-1] != 0:
        raise ValueError("expected a single incremental stonecutter display")
    n, cursor = varint(taken, 0)
    removed_id, cursor = varint(taken, cursor)
    if n != 1 or cursor != len(taken) or removed_id != display_id:
        raise ValueError("removal did not address exactly the added display")
    if first != second:
        raise ValueError("re-unlock did not send the same display payload")
    return display_id


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("registry", type=Path, help="matching engine assets/packets.json")
    args = parser.parse_args()
    if args.capture.stat().st_size > MAX_WINDOW:
        parser.error("capture is too large")
    with args.registry.open(encoding="utf-8") as stream:
        registry = json.load(stream)
    try:
        display = verify(args.capture.read_bytes(), registry)
    except ValueError as error:
        parser.error(str(error))
    print(f"Client received add, remove and identical re-unlock for stonecutter display {display}.")


if __name__ == "__main__":
    main()
