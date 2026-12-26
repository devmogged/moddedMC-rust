"""Future stock Java 26.3 recipe-revision receipt, not a benchmark or GUI test.

Decode complete book entries at their actual boundaries. A warmed same-version
join/append must be byte-equivalent to its earlier same-revision counterpart.
This checks externally observable correctness, not internal cache-hit counts.
"""
from collections import Counter
from dataclasses import dataclass
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct

MAX_WINDOW = 32 * 1024 * 1024
MAX_EVENTS = 256
MAX_ENTRIES = 8192
MAX_ITEMS = 4096
PREFIX = "moddedmc_revision_probe_"
MAIN = ("a_ready", "a_all", "a_give", "a_take", "a_regive", "a_craft",
        "a_missing", "a_paid", "b_ready", "b_all", "b_give", "b_take",
        "b_regive", "b_craft", "b_missing", "b_paid")
WARM_A = ("wa_ready", "wa_all")
WARM_B = ("wb_ready", "wb_all")
COLD = ("c_ready", "c_all", "c_give", "c_take", "c_regive", "c_craft", "c_missing")
CAPTURES = {"revmain": MAIN, "revwarm_a": WARM_A,
            "revwarm_b": WARM_B, "revcold": COLD}
ITEMS = ("crying_obsidian", "yellow_stained_glass", "cyan_stained_glass",
         "amethyst_shard",
         "clay_ball", "green_glazed_terracotta", "stonecutter", "crafting_table")


def require(condition, message):
    if not condition:
        raise ValueError(message)


class Reader:
    def __init__(self, data):
        self.data = data
        self.pos = 0

    def take(self, n):
        require(0 <= n <= len(self.data) - self.pos, "truncated field")
        start = self.pos
        self.pos += n
        return self.data[start:self.pos]

    def byte(self):
        return self.take(1)[0]

    def boolean(self):
        value = self.byte()
        require(value in (0, 1), "noncanonical boolean")
        return bool(value)

    def varint(self):
        value = 0
        for i in range(5):
            byte = self.byte()
            require(i != 4 or byte <= 7, "nonnegative signed VarInt overflow")
            value |= (byte & 127) << (7 * i)
            if byte < 128:
                require(i == 0 or byte != 0, "noncanonical VarInt")
                return value
        raise ValueError("unterminated VarInt")

    def count(self, limit, *, minimum=0):
        value = self.varint()
        require(minimum <= value <= limit, "list size outside fixture bounds")
        return value

    def slot(self, depth=0):
        require(depth <= 8, "slot-display recursion limit")
        kind = self.varint()
        if kind in (0, 1):
            return (kind,)
        if kind == 4:
            return (kind, self.varint())
        if kind == 5:
            # Pinned 26.3 ItemStackTemplateSerializer: item, positive count,
            # added patch count, removed patch count. The fixture is stock only;
            # the engine writes ordinary vanilla stacks without component patches.
            item = self.varint()
            require(item > 0, "air is not a stock stack template")
            count = self.count(99, minimum=1)
            require(self.varint() == 0 and self.varint() == 0,
                    "non-stock stack components in recipe-book fixture")
            return (kind, item, count)
        if kind == 10:
            count = self.count(MAX_ITEMS)
            return (kind, tuple(self.slot(depth + 1) for _ in range(count)))
        raise ValueError(f"unsupported stock slot-display kind {kind}")

    def end(self):
        require(self.pos == len(self.data), "trailing packet bytes")


@dataclass(frozen=True)
class Entry:
    display: int
    kind: int
    dimensions: tuple
    inputs: tuple
    result: tuple
    station: tuple
    duration: tuple
    group: int
    category: int
    requirements: tuple | None
    flags: int
    raw: bytes  # complete actual entry excluding only its final flags byte

    @property
    def semantic(self):
        return (self.kind, self.dimensions, self.inputs, self.result,
                self.station, self.duration, self.group, self.category,
                self.requirements)


@dataclass(frozen=True)
class Add:
    replace: bool
    entries: tuple
    raw: bytes


@dataclass(frozen=True)
class Remove:
    ids: tuple


@dataclass(frozen=True)
class Full:
    entries: tuple
    chunks: tuple

    @property
    def normalized(self):
        return tuple(entry.raw for entry in self.entries)


def read_entry(reader):
    start = reader.pos
    display, kind = reader.varint(), reader.varint()
    dimensions = ()
    duration = ()
    if kind == 0:
        count = reader.count(9, minimum=1)
    elif kind == 1:
        width = reader.count(3, minimum=1)
        height = reader.count(3, minimum=1)
        dimensions = (width, height)
        count = reader.count(9, minimum=1)
        require(count == width * height, "shaped display dimensions mismatch")
    elif kind == 2:
        count = 2  # ingredient and any-fuel display
    elif kind == 3:
        count = 1
    else:
        raise ValueError(f"unsupported stock recipe-display kind {kind}")
    inputs = tuple(reader.slot() for _ in range(count))
    result, station = reader.slot(), reader.slot()
    if kind == 2:
        time = reader.varint()
        experience = reader.take(4)
        require(math.isfinite(struct.unpack(">f", experience)[0]),
                "nonfinite furnace experience")
        duration = (time, experience)
    group, category = reader.varint(), reader.varint()
    requirements = None
    if reader.boolean():
        sets = []
        for _ in range(reader.count(9)):
            count = reader.count(MAX_ITEMS + 1, minimum=1) - 1
            sets.append(tuple(reader.varint() for _ in range(count)))
        requirements = tuple(sets)
    raw = reader.data[start:reader.pos]
    flags = reader.byte()
    require(flags in (0, 2, 3), "unexpected recipe-display flags")
    return Entry(display, kind, dimensions, inputs, result, station, duration,
                 group, category, requirements, flags, raw)


def read_add(payload):
    reader = Reader(payload)
    count = reader.count(MAX_ENTRIES)
    entries = tuple(read_entry(reader) for _ in range(count))
    replace = reader.boolean()
    reader.end()
    require(len({entry.display for entry in entries}) == count,
            "duplicate display ID in book add")
    return Add(replace, entries, payload)


def read_remove(payload):
    reader = Reader(payload)
    ids = tuple(reader.varint() for _ in range(reader.count(MAX_ENTRIES)))
    reader.end()
    require(len(set(ids)) == len(ids), "duplicate removal ID")
    return Remove(ids)


def marker_payload(payload):
    # Plain tellraw has style and children absent: Java 26.3 TextComponent
    # writes an unnamed NBT string tag (8, u16 BE UTF-8 length, text), then
    # CSystemChatMessage writes the false overlay byte. Refuse lookalike or
    # nested/partial prefixes, not a substring match in arbitrary chat NBT.
    prefix = PREFIX.encode("ascii")
    if prefix not in payload:
        return None
    require(len(payload) >= 4 and payload[0] == 8 and payload[-1] == 0,
            "malformed marker NBT or overlay")
    length = struct.unpack_from(">H", payload, 1)[0]
    require(length + 4 == len(payload), "marker NBT length/trailing data")
    value = payload[3:-1]
    require(value.startswith(prefix), "marker embedded in other chat")
    return value[len(prefix):].decode("ascii")


def collect(capture, registry, markers):
    require(0 < len(capture) <= MAX_WINDOW, "empty/oversized capture")
    require(registry["version"] == 777, "expected Java 26.3 protocol 777")
    ids = registry["clientbound"]["play"]
    relevant = {ids["recipe_book_add"], ids["recipe_book_remove"], ids["system_chat"]}
    require(len(relevant) == 3, "colliding packet registry IDs")
    reader = Reader(capture)
    phases = {key: [] for key in (*markers, "after")}
    index = 0
    events = 0
    while reader.pos < len(capture):
        packet, size = struct.unpack(">iI", reader.take(8))
        require(packet >= 0, "negative packet ID")
        payload = reader.take(size)
        if packet == ids["system_chat"]:
            name = marker_payload(payload)
            if name is not None:
                require(index < len(markers) and name == markers[index],
                        f"unexpected or repeated marker {name}")
                index += 1
        elif packet in (ids["recipe_book_add"], ids["recipe_book_remove"]):
            events += 1
            require(events <= MAX_EVENTS, "too many actual recipe book events")
            event = read_add(payload) if packet == ids["recipe_book_add"] else read_remove(payload)
            phases[markers[index] if index < len(markers) else "after"].append(event)
    require(index == len(markers), "missing capture phase markers")
    require(not phases["after"], "unexpected recipe-book frames after terminal marker")
    return phases


def full(events, replace):
    require(events and all(isinstance(event, Add) for event in events),
            "expected complete recipe-book add chunks")
    require(tuple(event.replace for event in events) ==
            (replace,) + (False,) * (len(events) - 1),
            "wrong full replace/append chunk flags")
    entries = tuple(entry for event in events for entry in event.entries)
    require(1000 < len(entries) <= MAX_ENTRIES, "received recipe book is not stock-sized")
    require(all(event.entries for event in events), "empty full chunk")
    ids = tuple(entry.display for entry in entries)
    require(ids == tuple(sorted(set(ids))), "unordered or duplicate full-book IDs")
    allowed = (0,) if replace else (2, 3)
    require(all(entry.flags in allowed for entry in entries),
            "full-book entry flags do not match replace/append mode")
    return Full(entries, tuple(event.raw for event in events))


def initial(events, item_ids):
    # The join announcement follows the full send. A fresh player also receives
    # the stock crafting-table advancement reward, possibly before or after it.
    # The scenario waits for that exact advancement to be completed before ready.
    replacements = []
    grants = []
    for event in events:
        require(isinstance(event, Add) and event.entries,
                "unexpected startup recipe-book frame")
        if all(entry.flags == 0 for entry in event.entries):
            replacements.append(event)
        else:
            grants.append(event)
    book = full(replacements, True)
    require(len(grants) == 1 and not grants[0].replace and
            len(grants[0].entries) == 1, "expected one stock startup grant")
    grant = grants[0].entries[0]
    matches = [entry for entry in book.entries
               if entry.kind == 1 and entry.result == (5, item_ids["crafting_table"], 1)]
    require(len(matches) == 1 and grant.raw == matches[0].raw and grant.flags in (2, 3),
            "startup grant is not the actual stock crafting-table entry")
    return book


def append(events, book, explicit=()):
    candidate = full(events, False)
    require(candidate.normalized == book.normalized, "append differs from current full book")
    ids = {entry.display for entry in explicit}
    require(all(entry.flags == 3 for entry in candidate.entries if entry.display in ids),
            "explicit synthetic append lost notification/highlight flags")
    return candidate


def synthetic(book, item_ids, revision):
    i = lambda name: (4, item_ids[name])
    out = lambda name, n: (5, item_ids[name], n)
    cut_a = (3, (), (i("crying_obsidian"),), out("yellow_stained_glass", 2),
             i("stonecutter"), (), 0, 10, ((item_ids["crying_obsidian"],),))
    cut_b = (3, (), (i("crying_obsidian"),), out("cyan_stained_glass", 3),
             i("stonecutter"), (), 0, 10, ((item_ids["crying_obsidian"],),))
    craft = (0, (), (i("amethyst_shard"), i("clay_ball")),
             out("green_glazed_terracotta", 2), i("crafting_table"), (), 0, 0,
             ((item_ids["amethyst_shard"],), (item_ids["clay_ball"],)))
    def matches(spec):
        return [entry for entry in book.entries if entry.semantic == spec]
    active, stale = (cut_a, cut_b) if revision == "a" else (cut_b, cut_a)
    cut_matches, craft_matches = matches(active), matches(craft)
    require(len(cut_matches) == len(craft_matches) == 1 and not matches(stale),
            f"revision {revision}: stale/missing/duplicate cut or unrelated craft")
    return cut_matches[0], craft_matches[0]


def single(events, entry):
    require(len(events) == 1 and isinstance(events[0], Add) and
            not events[0].replace and len(events[0].entries) == 1 and
            events[0].entries[0].flags == 3 and
            events[0].entries[0].raw == entry.raw,
            f"single unlock differs from full display {entry.display}")
    return events[0].raw


def remove(events, entry):
    require(len(events) == 1 and isinstance(events[0], Remove) and
            events[0].ids == (entry.display,),
            "removal did not address exactly the current display")


def controls(phases, prefix, book, item_ids, revision):
    cut, craft = synthetic(book, item_ids, revision)
    first = single(phases[prefix + "_give"], cut)
    remove(phases[prefix + "_take"], cut)
    require(single(phases[prefix + "_regive"], cut) == first,
            "re-unlock changed complete wire packet")
    single(phases[prefix + "_craft"], craft)
    require(not phases[prefix + "_missing"], "unknown recipe emitted a book event")
    return cut, craft


def paid(events, book, test_entries):
    # Inventory changes can legitimately award vanilla recipes. Decode and
    # validate every such received event, but the synthetic recipes have no
    # advancement rewards; no extra synthetic grant, full sync or removal is
    # allowed within either paid-gameplay phase.
    allowed = {entry.raw for entry in book.entries} - {
        entry.raw for entry in test_entries if entry is not None}
    for event in events:
        require(isinstance(event, Add) and not event.replace and event.entries and
                len(event.entries) < len(book.entries) and
                all(entry.flags in (2, 3) and entry.raw in allowed for entry in event.entries),
                "unexpected book mutation during paid gameplay")


def read_capture(path):
    require(path.is_file() and not path.is_symlink(), "capture must be a regular file")
    with path.open("rb") as stream:
        data = stream.read(MAX_WINDOW + 1)
    require(0 < len(data) <= MAX_WINDOW, "empty or oversized capture")
    return data


def read_json(path, limit):
    require(path.is_file() and not path.is_symlink(), "registry must be a regular file")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    require(0 < len(data) <= limit, "invalid registry size")
    return json.loads(data)


def verify(captures, registry, item_ids):
    primary = collect(captures["revmain"], registry, MAIN)
    wa = collect(captures["revwarm_a"], registry, WARM_A)
    wb = collect(captures["revwarm_b"], registry, WARM_B)
    cold = collect(captures["revcold"], registry, COLD)

    a = initial(primary["a_ready"], item_ids)
    a_test = controls(primary, "a", a, item_ids, "a")
    a_append = append(primary["a_all"], a, a_test)
    paid(primary["a_paid"], a, a_test)

    a_warm = initial(wa["wa_ready"], item_ids)
    require(a_warm.chunks == a.chunks, "same-revision A warm join changed bytes")
    require(append(wa["wa_all"], a_warm, a_test).chunks == a_append.chunks,
            "same-revision A warm append changed bytes")

    b = full(primary["b_ready"], True)
    require(len(b.entries) == len(a.entries) and b.normalized != a.normalized,
            "same-count revision failed to change the full replacement")
    b_test = controls(primary, "b", b, item_ids, "b")
    b_append = append(primary["b_all"], b, b_test)
    paid(primary["b_paid"], b, b_test)
    require(Counter(entry.semantic for entry in a.entries if entry != a_test[0]) ==
            Counter(entry.semantic for entry in b.entries if entry != b_test[0]),
            "an unrelated book display changed across recipe revision")

    b_warm = initial(wb["wb_ready"], item_ids)
    require(b_warm.chunks == b.chunks, "same-revision B warm join changed bytes")
    require(append(wb["wb_all"], b_warm, b_test).chunks == b_append.chunks,
            "same-revision B warm append changed bytes")

    b_cold = initial(cold["c_ready"], item_ids)
    require(len(b_cold.entries) == len(b.entries), "cold B book count changed")
    cold_test = controls(cold, "c", b_cold, item_ids, "b")
    append(cold["c_all"], b_cold, cold_test)
    require(Counter(entry.semantic for entry in b_cold.entries) ==
            Counter(entry.semantic for entry in b.entries), "cold B catalog changed")
    # IDs may be assigned in a different dynamic order on cold startup. Require
    # exact full/append/single/remove consistency within each observed catalog,
    # not numeric equality across separate processes.
    return {"a_count": len(a.entries), "b_count": len(b.entries),
            "a_cut": a_test[0].display, "b_cut": b_test[0].display,
            "cold_cut": cold_test[0].display,
            "a_craft": a_test[1].display, "b_craft": b_test[1].display,
            "cold_craft": cold_test[1].display}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("capture_dir", type=Path)
    parser.add_argument("packets", type=Path, help="exact engine assets/packets.json")
    parser.add_argument("items", type=Path, help="exact engine assets/items.json")
    args = parser.parse_args()
    try:
        registry = read_json(args.packets, 64 * 1024)
        items = read_json(args.items, 8 * 1024 * 1024)
        item_ids = {name: items[name]["id"] for name in ITEMS}
        require(all(type(value) is int and 0 < value < 32768 for value in item_ids.values())
                and len(set(item_ids.values())) == len(item_ids), "invalid stock item IDs")
        captures = {name: read_capture(args.capture_dir / f"bot-{name}.packets")
                    for name in CAPTURES}
        result = verify(captures, registry, item_ids)
    except (OSError, ValueError, KeyError, TypeError, struct.error) as error:
        parser.error(str(error))
    print(json.dumps(result, sort_keys=True))
    for name, capture in captures.items():
        print(f"{name} capture SHA256={hashlib.sha256(capture).hexdigest()}")
    print("recipe revision wire receipt passed (not a cache-hit, GUI, payment or benchmark claim)")


if __name__ == "__main__":
    main()
