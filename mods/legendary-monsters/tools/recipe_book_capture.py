"""Check the actual add/remove/add frames received for one incremental book unlock (Java 26.3 or 26.4.1).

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


def collect(capture, registry, *, segmented=False):
    if len(capture) > MAX_WINDOW:
        raise ValueError("capture exceeds the bot's 32 MiB limit")
    startup_display(registry)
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
    return add, remove, sequence, phase, descriptions


def full_body_entries(initial, descriptions):
    count, start = varint(initial, 0)
    first_id, cursor = varint(initial, start)
    first_type, cursor = varint(initial, cursor)
    if count <= 1 or first_id != 0 or first_type != 1 or len(initial) < cursor + 3 or initial[-1] != 1:
        raise ValueError(f"invalid full initialization receipt: {descriptions}")
    return count, initial[start:-1]


def normalized_entry(incremental):
    count, start = varint(incremental, 0)
    display, cursor = varint(incremental, start)
    kind, cursor = varint(incremental, cursor)
    if count != 1 or len(incremental) < cursor + 3 or incremental[-1] != 0 or incremental[-2] not in (2, 3):
        raise ValueError("invalid single incremental highlighted entry")
    return display, kind, incremental[start:-2] + bytes([0])


def unique_entry(full_entries, entry, label):
    # The separate engine codec tests decode entry boundaries. This checks an
    # exact, unique normalized sequence within the actual full wire payload.
    found = full_entries.find(entry)
    if found == -1 or full_entries.find(entry, found + 1) != -1:
        raise ValueError(f"full initialization does not contain exactly one matching normalized {label} entry")


def verify(capture, registry, *, segmented=False, initialized=False):
    if initialized and not segmented:
        raise ValueError("initialization requires the actual command markers")
    add, remove, sequence, phase, descriptions = collect(capture, registry, segmented=segmented)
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
        count, full_entries = full_body_entries(initial, descriptions)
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
        _, _, entry = normalized_entry(first)
        unique_entry(full_entries, entry, "stonecutter")
        print(f"Client received full replacement ({count} entries) with the matching stonecutter entry before ready.")
    return display_id


# Pinned stock catalogs: vanilla_crafting_displays() assigns the exact
# minecraft:crafting_table ID in each supported packet-registry version.
# Its compact advancement grants it on Tick (unlock_right_away).
# Engine 283a0a10 (26.3) recipes blob 18ccbf21: 228.
# Engine 86539027 (26.4.1) recipes blob 5dd762eb: 233.
CRAFTING_TABLE_DISPLAYS = {777: 228, 778: 233}


def startup_display(registry):
    version = registry.get("version")
    if type(version) is not int or version not in CRAFTING_TABLE_DISPLAYS:
        raise ValueError("this check supports only packet-registry versions 777 (Java 26.3) and 778 (Java 26.4.1)")
    return CRAFTING_TABLE_DISPLAYS[version]


def verify_windows(initial_capture, command_capture, registry):
    # Actual fence 1 is only opened after receiving the full replacement and
    # the one source-proven startup grant. The scheduling order can vary.
    kind_add, _, initial, phase, details = collect(initial_capture, registry, segmented=True)
    if phase != 0:
        raise ValueError("command marker appeared before the initialization fence")
    if len(initial) != 2 or any(kind != kind_add for kind, _, _ in initial):
        raise ValueError(f"expected one full replacement and one startup crafting-table grant: {details}")
    full = [body for _, body, _ in initial if body and body[-1] == 1]
    grants = [body for _, body, _ in initial if body and body[-1] == 0]
    if len(full) != 1 or len(grants) != 1:
        raise ValueError(f"expected a distinct full replacement and incremental startup grant: {details}")
    count, full_entries = full_body_entries(full[0], details)
    grant_id, grant_kind, grant_entry = normalized_entry(grants[0])
    if (grant_id, grant_kind) != (startup_display(registry), 1):
        raise ValueError(f"unexpected startup recipe grant: {details}")
    unique_entry(full_entries, grant_entry, "crafting-table startup grant")
    # The second real fence retains only the active command interval. No
    # extra prelude or post-ready book packet is allowed by the old strict mode.
    display = verify(command_capture, registry, segmented=True)
    _, _, commands, _, _ = collect(command_capture, registry, segmented=True)
    _, _, target_entry = normalized_entry(commands[0][1])
    if display == grant_id:
        raise ValueError("command target collided with the vanilla startup recipe")
    unique_entry(full_entries, target_entry, "stonecutter")
    print(f"Client received full replacement ({count} entries) and stock crafting-table unlock {grant_id} "
          "before the command fence, with both normalized entries in the full payload.")
    return display


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture", type=Path)
    parser.add_argument("registry", type=Path, help="matching engine assets/packets.json")
    parser.add_argument("--segmented", action="store_true",
                        help="require observed command markers and one book event per command")
    parser.add_argument("--initialized", action="store_true",
                        help="require the observed full replacement before the command window")
    parser.add_argument("--initial-window", type=Path,
                        help="separate captured login window, including actual full book and crafting-table grant")
    args = parser.parse_args()
    if args.initial_window is not None and (not args.segmented or args.initialized):
        parser.error("a separate initialization window requires --segmented, not --initialized")
    if args.capture.stat().st_size > MAX_WINDOW or (
            args.initial_window is not None and args.initial_window.stat().st_size > MAX_WINDOW):
        parser.error("capture is too large")
    with args.registry.open(encoding="utf-8") as stream:
        registry = json.load(stream)
    try:
        if args.initial_window is not None:
            display = verify_windows(args.initial_window.read_bytes(), args.capture.read_bytes(), registry)
        else:
            display = verify(args.capture.read_bytes(), registry, segmented=args.segmented, initialized=args.initialized)
    except ValueError as error:
        parser.error(str(error))
    print(f"Client received add, remove and identical re-unlock for stonecutter display {display}.")


if __name__ == "__main__":
    main()
