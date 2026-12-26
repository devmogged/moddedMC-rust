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
MAX_EVENTS = 16
MARKERS = ("ready", "give", "take", "regive", "missing")
PHASES = ("prelude", "give", "take", "regive", "missing", "after")
MARKER_PREFIX = b"moddedmc_recipe_probe_"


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


def describe_event(kind, payload, phase, add):
    """Bounded diagnostics for unexpected actual book frames (not filtering)."""
    label = "add" if kind == add else "remove"
    try:
        count, cursor = varint(payload, 0)
        detail = f"count={count}"
        if count:
            display, cursor = varint(payload, cursor)
            detail += f",first_id={display}"
            if kind == add:
                display_type, _ = varint(payload, cursor)
                detail += f",first_type={display_type}"
        if kind == add:
            detail += f",replace={payload[-1]}"
    except (ValueError, IndexError) as error:
        detail = f"malformed={error}"
    return f"{PHASES[phase]}:{label}({detail},bytes={len(payload)})"


def verify(capture, registry, *, segmented=False, initialized=False):
    if initialized and not segmented:
        raise ValueError("initialization requires the actual command markers")
    if len(capture) > MAX_WINDOW:
        raise ValueError("capture exceeds the bot's 32 MiB limit")
    if registry["version"] != 777:
        raise ValueError("this check is for Java 26.3 protocol 777")
    ids = registry["clientbound"]["play"]
    add, remove = ids["recipe_book_add"], ids["recipe_book_remove"]
    sequence = []
    phase = 0
    chat = ids["system_chat"] if segmented else None
    offset = 0
    while offset < len(capture):
        if len(capture) - offset < 8:
            raise ValueError("truncated capture header")
        kind, length = struct.unpack_from(">iI", capture, offset)
        offset += 8
        if length > len(capture) - offset:
            raise ValueError("truncated capture body")
        body = capture[offset:offset + length]
        if segmented and kind == chat:
            markers = [name for name in MARKERS if MARKER_PREFIX + name.encode() in body]
            if markers:
                if len(markers) != 1 or phase >= len(MARKERS) or markers[0] != MARKERS[phase]:
                    raise ValueError("recipe-book command markers are missing, repeated or out of order")
                phase += 1
        if kind in (add, remove):
            if len(sequence) >= MAX_EVENTS:
                descriptions = "; ".join(describe_event(k, p, at, add) for k, p, at in sequence)
                raise ValueError(f"extra recipe book event inside the fenced window (more than {MAX_EVENTS}): {descriptions}")
            sequence.append((kind, body, phase))
        offset += length
    descriptions = "; ".join(describe_event(k, p, at, add) for k, p, at in sequence)
    expected_events = 4 if initialized else 3
    if len(sequence) > expected_events:
        raise ValueError(f"extra recipe book event inside the fenced window: {descriptions}")
    if segmented and phase != len(MARKERS):
        raise ValueError("missing recipe-book command marker")
    initial = None
    if initialized:
        # The first full replacement is a required observation, not an ignored
        # extra event. No other packet is accepted before the ready marker.
        if len(sequence) != expected_events or sequence[0][0] != add or sequence[0][2] != 0:
            raise ValueError(f"expected exactly one full initialization before ready: {descriptions}")
        initial = sequence[0][1]
        count, initial_start = varint(initial, 0)
        first_id, cursor = varint(initial, initial_start)
        first_type, cursor = varint(initial, cursor)
        if count <= 1 or first_id != 0 or first_type != 1 or len(initial) < cursor + 3 or initial[-1] != 1:
            raise ValueError(f"invalid full initialization receipt: {descriptions}")
        sequence = sequence[1:]
    if [kind for kind, _, _ in sequence] != [add, remove, add]:
        raise ValueError(f"expected exactly one add, remove, add in order: {descriptions}")
    if segmented and [at for _, _, at in sequence] != [1, 2, 3]:
        raise ValueError(f"recipe-book event did not follow its command marker: {descriptions}")
    first, taken, second = (body for _, body, _ in sequence)
    n, entry_start = varint(first, 0)
    display_id, cursor = varint(first, entry_start)
    display_type, cursor = varint(first, cursor)
    if n != 1 or display_type != 3 or len(first) < cursor + 3 or first[-1] != 0:
        raise ValueError("expected a single incremental stonecutter display")
    n, cursor = varint(taken, 0)
    removed_id, cursor = varint(taken, cursor)
    if n != 1 or cursor != len(taken) or removed_id != display_id:
        raise ValueError("removal did not address exactly the added display")
    if first != second:
        raise ValueError("re-unlock did not send the same display payload")
    if initialized:
        # On full replacement the same encoder writes the entry with flags 0.
        # Find the unique complete normalized entry bytes in the real full
        # payload, not the count byte or final replace marker. The separate
        # engine codec tests decode entry boundaries and individual fields.
        if first[-2] not in (2, 3):
            raise ValueError("incremental entry does not carry the highlight flag")
        entry = first[entry_start:-2] + bytes([0])
        full_entries = initial[initial_start:-1]
        found = full_entries.find(entry)
        if found == -1 or full_entries.find(entry, found + 1) != -1:
            raise ValueError("full initialization does not contain exactly one matching normalized stonecutter entry")
        print(f"Client received full replacement ({count} entries) with the matching stonecutter entry before ready.")
    return display_id


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("registry", type=Path, help="matching engine assets/packets.json")
    parser.add_argument("--segmented", action="store_true",
                        help="require observed command markers and one book event per command")
    parser.add_argument("--initialized", action="store_true",
                        help="require the observed full replacement before the command window")
    args = parser.parse_args()
    if args.capture.stat().st_size > MAX_WINDOW:
        parser.error("capture is too large")
    with args.registry.open(encoding="utf-8") as stream:
        registry = json.load(stream)
    try:
        display = verify(args.capture.read_bytes(), registry, segmented=args.segmented, initialized=args.initialized)
    except ValueError as error:
        parser.error(str(error))
    print(f"Client received add, remove and identical re-unlock for stonecutter display {display}.")


if __name__ == "__main__":
    main()
