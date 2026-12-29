#!/usr/bin/env python3
"""Offline check of future moving-view actor lifecycle receipts for exact registry versions."""

import argparse
from collections import Counter
import hashlib
import json
import math
from pathlib import Path
import re
import struct

from check_native_brewing_revision import boot_logs, expectation, lines, read, steps

FIXTURE = Path(__file__).resolve().parents[1] / "tests/fixtures/tracker-moving-view/scenario.txt"
PACKET_LIMIT = 32 << 20
REGISTRY_LIMIT = 8 << 20
# Exact packet/entity registry metadata from #618 (777) and d06740eb (778).
# Keep the historical maps unchanged; no inference from capture bytes.
PACKETS = {"add_entity": 1, "forget_level_chunk": 38, "login": 50,
           "remove_entities": 78, "respawn": 84, "set_chunk_cache_center": 96,
           "set_chunk_cache_radius": 97, "system_chat": 124}
KINDS = {"item": 72, "experience_orb": 50}
PACKETS_778 = {"add_entity": 1, "forget_level_chunk": 39, "login": 51,
               "remove_entities": 79, "respawn": 85, "set_chunk_cache_center": 97,
               "set_chunk_cache_radius": 98, "system_chat": 125}
KINDS_778 = {"item": 74, "experience_orb": 50}
REGISTRIES = {777: (PACKETS, KINDS), 778: (PACKETS_778, KINDS_778)}
REGIONS = {"park": (71, 64), "west": (64, 64), "east": (78, 64)}
PHASES = {
    "watch_a": (("park", "park"), ("west", "west"), ("a_east", "east"),
                ("a_west", "west"), ("b_east", "west"), ("swap", "east")),
    "watch_b": (("park", "park"), ("west", "west"), ("a_east", "west"),
                ("a_west", "west"), ("b_east", "east"), ("swap", "west")),
    "cold_a": (("start", "west"), ("swap", "east"), ("a_west", "west")),
    "cold_b": (("start", "east"), ("swap", "west"), ("a_west", "west")),
}
ACTORS = {
    struct.pack(">4i", 618, index, 0, offset): (region, kind, (x + delta, 300, 1032.5))
    for index, region, x in ((1, "west", 1024), (2, "east", 1248))
    for offset, kind, delta in ((1, "item", 8.5), (2, "experience_orb", 11.5))
}
MARKER = re.compile(r"tracker618_probe_[a-z_]+$")
TIME_QUERY = "execute in minecraft:overworld run time query gametime"
CLOCK = re.compile(r"The game time is ([0-9]+) tick\(s\)$")
SPRINT = re.compile(r"cmd tick sprint ([0-9]+)t$")
PASS = re.compile(r"all checks passed; log: .+[/\\]scenario\.log$")


def bounded_read(path, limit):
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if not 0 < len(data) <= limit:
        raise ValueError(f"missing or oversized input: {path.name}")
    return data


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate registry field")
        result[key] = value
    return result


def registry_layout(version):
    if type(version) is not int or version not in REGISTRIES:
        raise ValueError("expected exact packet registry metadata version 777 or 778")
    return REGISTRIES[version]


def validate_registries(packet_data, entity_data):
    packets = json.loads(packet_data, object_pairs_hook=unique_object)
    entities = json.loads(entity_data, object_pairs_hook=unique_object)
    version = packets["version"]
    packet_ids, kind_ids = registry_layout(version)
    play = packets["clientbound"]["play"]
    if any(type(play[name]) is not int or play[name] != number
           for name, number in packet_ids.items()):
        raise ValueError("unexpected packet registry")
    if any(type(entities[name]["id"]) is not int or entities[name]["id"] != number
           for name, number in kind_ids.items()):
        raise ValueError("unexpected actor registry")
    return version


class Reader:
    def __init__(self, data):
        self.data = memoryview(data)
        self.pos = 0

    def take(self, size):
        if size < 0 or self.pos + size > len(self.data):
            raise ValueError("truncated packet field")
        result = self.data[self.pos:self.pos + size]
        self.pos += size
        return result

    def byte(self):
        return self.take(1)[0]

    def boolean(self):
        value = self.byte()
        if value not in (0, 1):
            raise ValueError("invalid boolean")
        return bool(value)

    def varint(self):
        value = 0
        for index in range(5):
            byte = self.byte()
            if index == 4 and byte > 15:
                raise ValueError("overlong VarInt")
            value |= (byte & 127) << (7 * index)
            if byte < 128:
                if index and byte == 0:
                    raise ValueError("noncanonical VarInt")
                return value - (1 << 32) if value & (1 << 31) else value
        raise ValueError("overlong VarInt")

    def count(self, maximum):
        value = self.varint()
        if not 0 <= value <= maximum:
            raise ValueError("invalid packet count")
        return value

    def string(self):
        return self.take(self.count(32767)).tobytes().decode("utf-8")

    def done(self):
        if self.pos != len(self.data):
            raise ValueError("unexpected trailing packet data")


def frames(data):
    if not 0 < len(data) <= PACKET_LIMIT:
        raise ValueError("empty or oversized packet capture")
    reader = Reader(data)
    while reader.pos < len(data):
        packet, size = struct.unpack(">iI", reader.take(8))
        if packet < 0:
            raise ValueError("invalid packet number")
        yield packet, reader.take(size)


def view_login(payload, registry_version=777):
    """Decode the selected exact LOGIN through its final flags, not guessed offsets."""
    registry_layout(registry_version)
    r = Reader(payload)
    if struct.unpack(">i", r.take(4))[0] <= 0:
        raise ValueError("invalid player entity ID")
    r.boolean()  # hardcore
    dimensions = [r.string() for _ in range(r.count(1024))]
    if "minecraft:overworld" not in dimensions:
        raise ValueError("missing overworld")
    if r.varint() < 1 or r.varint() != 3 or r.varint() != 3:
        raise ValueError("unexpected player limit/view/simulation distance")
    for _ in range(3):
        r.boolean()  # reduced debug, enabled respawn, limited crafting
    r.count(1024)  # synced dimension-type ID
    if r.string() != "minecraft:overworld":
        raise ValueError("unexpected login dimension")
    # The d06740eb CLogin writer omits hashed seed and debug from V_26_4.
    # The raw scenario seed remains independently checked.
    if registry_version == 777:
        r.take(8)  # hashed seed
    r.count(3)  # game mode
    r.count(4)  # optional previous mode
    if registry_version == 777:
        r.boolean()  # debug
    r.boolean()  # flat
    if r.boolean():
        r.string()
        r.take(8)
    r.varint()  # portal cooldown
    r.varint()  # sea level
    r.boolean()  # online mode
    r.boolean()  # enforce secure chat
    r.done()


def spawn(payload):
    r = Reader(payload)
    entity_id, identity, kind = r.varint(), r.take(16).tobytes(), r.varint()
    position = struct.unpack(">3d", r.take(24))
    # LpVector3d: zero is a single 0 byte; otherwise six bytes with an
    # optional scale VarInt. Never guess the following rotation offsets.
    first = r.byte()
    if first:
        r.take(5)
        if first & 4:
            r.count(0x7fff_ffff)
    r.take(3)  # packed pitch, yaw, head yaw
    r.varint()  # spawn data
    r.done()
    if entity_id <= 0 or kind < 0 or not all(map(math.isfinite, position)):
        raise ValueError("invalid actor spawn")
    return entity_id, identity, kind, position


def removals(payload):
    r = Reader(payload)
    ids = [r.varint() for _ in range(r.count(65536))]
    r.done()
    if any(value <= 0 for value in ids) or len(set(ids)) != len(ids):
        raise ValueError("invalid removal IDs")
    return ids


def center(payload):
    r = Reader(payload)
    result = r.varint(), r.varint()
    r.done()
    return result


def marker(payload):
    # Exact plain unnamed NBT String plus the false overlay flag, not a
    # substring in an arbitrary chat component or client command echo.
    raw = payload.tobytes()
    if b"tracker618_probe_" not in raw:
        return None
    if len(raw) < 4 or raw[0] != 8 or raw[-1] != 0:
        raise ValueError("malformed phase-marker component")
    size = struct.unpack(">H", raw[1:3])[0]
    if size != len(raw) - 4:
        raise ValueError("malformed phase-marker length")
    value = raw[3:-1].decode("ascii")
    if not MARKER.fullmatch(value):
        raise ValueError("malformed phase-marker identity")
    return value


def identities_at(region):
    return {identity for identity, actor in ACTORS.items() if actor[0] == region}


def check_capture(name, data, registry_version=777):
    """Exact entering/leaving deltas per interval, guarding stationary pairings."""
    packet_ids, kind_ids = registry_layout(registry_version)
    schedule = PHASES[name]
    ids = {}
    reverse = {}
    active = set()
    adds = Counter()
    drops = Counter()
    forgets = Counter()
    markers = 0
    logged_in = False
    view = None
    previous = None
    for packet, payload in frames(data):
        if packet == packet_ids["login"]:
            if logged_in:
                raise ValueError("second login in one connection")
            view_login(payload, registry_version)
            logged_in = True
        elif packet == packet_ids["respawn"]:
            raise ValueError("respawn could clear the tracked actors")
        elif packet == packet_ids["set_chunk_cache_radius"]:
            r = Reader(payload)
            if r.varint() != 3:
                raise ValueError("unexpected view distance change")
            r.done()
        elif packet == packet_ids["set_chunk_cache_center"]:
            view = center(payload)
        elif packet == packet_ids["forget_level_chunk"]:
            z, x = struct.unpack(">2i", payload)
            if (x, z) in REGIONS.values():
                forgets[x, z] += 1
        elif packet == packet_ids["add_entity"]:
            entity_id, identity, kind, pos = spawn(payload)
            if entity_id in reverse and reverse[entity_id] != identity:
                raise ValueError("known runtime ID reused by a different actor")
            if identity not in ACTORS:
                continue
            if not logged_in or identity in active:
                raise ValueError("unpaired login or duplicate marker spawn")
            if identity in ids and ids[identity] != entity_id:
                raise ValueError("runtime identity changed within one native boot")
            _, expected_kind, expected_pos = ACTORS[identity]
            if kind != kind_ids[expected_kind] or math.dist(pos, expected_pos) > 1.5:
                raise ValueError("wrong actual marker kind or position")
            ids[identity] = entity_id
            reverse[entity_id] = identity
            active.add(identity)
            adds[identity] += 1
        elif packet == packet_ids["remove_entities"]:
            for entity_id in removals(payload):
                identity = reverse.get(entity_id)
                if identity is None:
                    continue
                if identity not in active:
                    raise ValueError("duplicate or unmatched marker removal")
                active.remove(identity)
                drops[identity] += 1
        elif packet == packet_ids["system_chat"]:
            value = marker(payload)
            if value is None:
                continue
            if markers >= len(schedule):
                raise ValueError("extra phase marker")
            phase, region = schedule[markers]
            if value != f"tracker618_probe_{name}_{phase}" or not logged_in:
                raise ValueError("unexpected or out-of-order phase marker")
            wanted = identities_at(region)
            old = identities_at(previous)
            if view != REGIONS[region] or active != wanted:
                raise ValueError("wrong actual center or paired marker set")
            if adds != Counter(wanted - old) or drops != Counter(old - wanted):
                raise ValueError("missing/extra marker enter or leave packet")
            if previous is not None and previous != region:
                if not forgets[REGIONS[previous]]:
                    raise ValueError("old decoded view did not receive a forget packet")
            if forgets[REGIONS[region]]:
                raise ValueError("current view was unexpectedly forgotten")
            adds.clear()
            drops.clear()
            forgets.clear()
            markers += 1
            previous = region
    if not logged_in or markers != len(schedule) or adds or drops:
        raise ValueError("incomplete phase sequence or actor churn after final barrier")
    if forgets[REGIONS[previous]] or view != REGIONS[previous]:
        raise ValueError("view changed after final barrier")
    return ids


def check_captures(captures, registry_version=777):
    if set(captures) != set(PHASES):
        raise ValueError("expected exactly four independent connection captures")
    by_viewer = {name: check_capture(name, data, registry_version) for name, data in captures.items()}
    for left, right in (("watch_a", "watch_b"), ("cold_a", "cold_b")):
        combined = dict(by_viewer[left])
        for identity, entity_id in by_viewer[right].items():
            if identity in combined and combined[identity] != entity_id:
                raise ValueError("viewers disagree on same-boot actor ID")
            combined[identity] = entity_id
        if set(combined) != set(ACTORS) or len(set(combined.values())) != len(ACTORS):
            raise ValueError("wrong combined same-boot actor identities")
    # All four fixed UUIDs must be present in both boots. Runtime IDs need not
    # be the same across process restarts.
    return by_viewer


def check_console(scene, transcript, raw):
    """Verify the exact scenario and every acknowledged read in its own boot."""
    expected = steps(scene)
    boots = boot_logs(raw.decode("utf-8-sig"))
    seen = starts = stops = passes = cursor = 0
    active = pending = before = sprint = None
    ticks = []
    for line in lines(transcript):
        if line.startswith("FAIL:") or "check(s) failed;" in line:
            raise ValueError("scenario transcript failed")
        if line.startswith("> "):
            if pending is not None or seen >= len(expected) or line[2:] != expected[seen]:
                raise ValueError("missing acknowledgement or modified scenario")
            step = line[2:]
            seen += 1
            if step == "start":
                if active is not None or starts >= len(boots):
                    raise ValueError("unexpected start")
                active, cursor = boots[starts], 0
                starts += 1
            elif step == "stop":
                if active is None or before is not None or sprint is not None:
                    raise ValueError("unexpected stop")
                active = None
                stops += 1
            elif step.startswith("reject-log "):
                pending = ("reject", None, None)
            elif match := SPRINT.fullmatch(step):
                if active is None or before is None or sprint is not None:
                    raise ValueError("sprint lacks measured initial clock")
                sprint = int(match[1])
            elif check := expectation(step):
                if active is None:
                    raise ValueError("query outside boot")
                pending = ("await", *check)
        elif line.startswith("ok: "):
            if pending is None:
                raise ValueError("unexpected acknowledgement")
            kind, pattern, query = pending
            pending = None
            response = line[4:]
            if kind == "reject":
                if response != "none":
                    raise ValueError("whole-log rejection failed")
                continue
            if not re.search(pattern, response, re.IGNORECASE):
                raise ValueError("invalid actual acknowledgement")
            while cursor < len(active) and active[cursor] != response:
                cursor += 1
            if cursor == len(active):
                raise ValueError("missing/reordered raw acknowledgement")
            cursor += 1
            if query == TIME_QUERY:
                match = CLOCK.fullmatch(response)
                if match is None:
                    raise ValueError("invalid actual clock")
                now = int(match[1])
                if before is None:
                    before = now
                else:
                    if sprint is None or now - before != sprint:
                        raise ValueError("actual sprint tick count differs")
                    ticks.append(sprint)
                    before = sprint = None
        elif PASS.fullmatch(line):
            if active is not None or seen != len(expected) or pending is not None:
                raise ValueError("premature scenario success")
            passes += 1
    if (seen != len(expected) or starts != 2 or stops != 2 or passes != 1
            or active is not None or pending is not None or before is not None or sprint is not None
            or ticks != [int(m[1]) for step in expected if (m := SPRINT.fullmatch(step))]):
        raise ValueError("incomplete scenario")
    return ticks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("captures", type=Path, help="fresh directory with four bot-NAME.packets")
    parser.add_argument("packets", type=Path, help="actual engine's assets/packets.json")
    parser.add_argument("entities", type=Path, help="actual engine's assets/entities.json")
    parser.add_argument("transcript", type=Path)
    parser.add_argument("log", type=Path)
    args = parser.parse_args()
    try:
        registry_bytes = [bounded_read(path, REGISTRY_LIMIT) for path in (args.packets, args.entities)]
        registry_version = validate_registries(*registry_bytes)
        files = {path.name: path for path in args.captures.glob("bot-*.packets")}
        if set(files) != {f"bot-{name}.packets" for name in PHASES}:
            raise ValueError("unexpected/missing captured connection files")
        captured = {name: bounded_read(files[f"bot-{name}.packets"], PACKET_LIMIT)
                    for name in PHASES}
        raw, console = read(args.log), read(args.transcript)
        ticks = check_console(FIXTURE.read_text(encoding="utf-8"), console.decode("utf-8-sig"), raw)
        receipt = check_captures(captured, registry_version)
    except (OSError, ValueError, KeyError, TypeError, RuntimeError, struct.error) as exc:
        parser.exit(1, f"Receipt refused: {exc}\n")
    for name, data in captured.items():
        print(f"{name}: {len(PHASES[name])} wire phases, {len(receipt[name])} unique actor identities, "
              f"SHA256={hashlib.sha256(data).hexdigest()}")
    print(f"Two native boots; actual sprint ticks {ticks}; raw log SHA256={hashlib.sha256(raw).hexdigest()}; "
          f"transcript SHA256={hashlib.sha256(console).hexdigest()}")
    print("Packet/entity registry SHA256: " + ", ".join(hashlib.sha256(x).hexdigest() for x in registry_bytes))


if __name__ == "__main__":
    main()
