"""Exact stock 26.3 configuration cache receipt (future/live proof needs separate approval).

Decode every received registry entry and tag boundary. Compare semantics, not
internal cache hits, vanilla resource loading, or older-client translation.
Never read assets or media: metadata inputs are pinned packet/item/block/effect
JSON from the already authorized engine checkout.
"""
import argparse
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct

MAX_CAPTURE = 32 * 1024 * 1024
MAX_TOTAL_CAPTURE = 128 * 1024 * 1024
MAX_LOG = 64 * 1024 * 1024
MAX_METADATA = 16 * 1024 * 1024
MAX_REGISTRIES = 128
MAX_ENTRIES = 16_384
MAX_TAGS = 8192
MAX_HOLDERS = 65_536
MAX_NODES = 600_000
MAX_NBT_ENTRY = 2 * 1024 * 1024
MAX_DEPTH = 64
PROTOCOL = 777
VERSION = "26.3"
ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
PAINT = "minecraft:painting_variant"
CHAT = "minecraft:chat_type"
MARK = "fixture:cache_marker"
CONTROL = "fixture:cache_control"
VANILLA = "minecraft:kebab"
KINDS = ("minecraft:block", "minecraft:item", "minecraft:mob_effect")
NAMES = {
    "minecraft:block": ("stone", "cobblestone", "dirt"),
    "minecraft:item": ("apple", "bread", "clay_ball"),
    "minecraft:mob_effect": ("night_vision", "water_breathing", "jump_boost"),
}
GROUPS = {
    "A": ("ka_e1", "ka_c1", "ka_e2", "ka_c2"),
    "B": ("kb_e1", "kb_c1", "kb_e2", "kb_c2"),
    "C": ("kc_e1", "kc_c1"),
}
PRIMARY = ("ka_e1", "ka_c1")
PLAYERS = tuple(name for group in GROUPS.values() for name in group)
PREFIX = b"K622_"


class ReceiptError(ValueError):
    pass


def require(value, message):
    if not value:
        raise ReceiptError(message)


def canonical_id(value):
    require(isinstance(value, str) and 0 < len(value) <= 512, "registry ID length")
    if ":" not in value:
        value = "minecraft:" + value
    require(ID.fullmatch(value) is not None, "invalid registry ID")
    return value


def mode(name):
    require(name in PLAYERS, "unknown fixture bot")
    return "empty" if "_e" in name else "advertised-core"


def unique_json(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "duplicate metadata JSON key")
        result[key] = value
    return result


def regular_bytes(path, maximum):
    """Read one bounded regular file, refusing a linked or changing input."""
    flags = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW
    with os.fdopen(os.open(path, flags), "rb") as stream:
        before = os.fstat(stream.fileno())
        require(stat.S_ISREG(before.st_mode) and 0 < before.st_size <= maximum,
                "empty, nonregular or oversized input")
        data = stream.read(before.st_size + 1)
        after = os.fstat(stream.fileno())
        require(len(data) == before.st_size and
                (before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns)
                == (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns, after.st_ctime_ns),
                "truncated, growing or changing input")
    return data


class Budget:
    def __init__(self):
        self.nodes = 0

    def add(self, count=1):
        require(0 <= count <= MAX_NODES - self.nodes, "receipt node limit")
        self.nodes += count


class Reader:
    def __init__(self, data, budget=None):
        self.data = data
        self.pos = 0
        self.budget = budget if budget is not None else Budget()

    def take(self, size):
        require(0 <= size <= len(self.data) - self.pos, "truncated field")
        start = self.pos
        self.pos += size
        return self.data[start:self.pos]

    def byte(self):
        return self.take(1)[0]

    def boolean(self):
        value = self.byte()
        require(value in (0, 1), "noncanonical boolean")
        return bool(value)

    def varint(self):
        value = 0
        for index in range(5):
            byte = self.byte()
            require(index != 4 or byte <= 7, "negative/overflow VarInt")
            value |= (byte & 127) << (7 * index)
            if byte < 128:
                require(index == 0 or byte != 0, "noncanonical VarInt")
                return value
        raise ReceiptError("unterminated VarInt")

    def count(self, maximum):
        value = self.varint()
        require(value <= maximum, "list size outside fixture bounds")
        return value

    def string(self):
        return self.take(self.count(512)).decode("utf-8", "strict")

    def identifier(self):
        return canonical_id(self.string())

    def i32(self):
        return struct.unpack(">i", self.take(4))[0]

    def nbt_string(self):
        raw = self.take(struct.unpack(">H", self.take(2))[0])
        # Pinned Java NBT writer uses modified UTF-8 (CESU-8), including
        # surrogate pairs for supplementary scalars and C0 80 for U+0000.
        require(0 not in raw and not any(byte >= 0xf0 for byte in raw),
                "noncanonical Java NBT string")
        decoded = raw.replace(b"\xc0\x80", b"\x00").decode("utf-8", "surrogatepass")
        return decoded.encode("utf-16-be", "surrogatepass").decode("utf-16-be", "strict")

    def nbt(self, kind, depth=0):
        require(1 <= kind <= 12 and depth <= MAX_DEPTH, "invalid NBT type/depth")
        self.budget.add()
        if kind in (1, 2, 3, 4):
            width = (1, 2, 4, 8)[kind - 1]
            value = int.from_bytes(self.take(width), "big", signed=True)
        elif kind in (5, 6):
            # Preserve exact float bits, including signed zero; never compare NaNs as Python floats.
            value = self.take(4 if kind == 5 else 8)
        elif kind in (7, 11, 12):
            size = self.i32()
            width = {7: 1, 11: 4, 12: 8}[kind]
            require(0 <= size <= MAX_NBT_ENTRY // width, "invalid NBT array length")
            value = self.take(size * width)
        elif kind == 8:
            value = self.nbt_string()
        elif kind == 9:
            item_kind = self.byte()
            size = self.i32()
            require(0 <= size <= MAX_HOLDERS and 0 <= item_kind <= 12
                    and (item_kind != 0 or size == 0), "invalid NBT list")
            value = (item_kind, tuple(self.nbt(item_kind, depth + 1) for _ in range(size)))
        else:
            compound = {}
            while (child := self.byte()) != 0:
                key = self.nbt_string()
                require(key not in compound, "duplicate NBT compound key")
                compound[key] = self.nbt(child, depth + 1)
            value = tuple(sorted(compound.items()))
        return kind, value

    def end(self):
        require(self.pos == len(self.data), "trailing bytes")


def frames(data):
    require(0 < len(data) <= MAX_CAPTURE, "empty/oversized capture")
    reader = Reader(data)
    count = 0
    while reader.pos < len(data):
        packet_id, size = struct.unpack(">iI", reader.take(8))
        require(packet_id >= 0, "negative frame ID")
        count += 1
        require(count <= 65_536, "too many captured packets")
        yield packet_id, reader.take(size)


@dataclass(frozen=True)
class Entry:
    name: str
    digest: str | None
    selected: tuple | None = None


@dataclass(frozen=True)
class Config:
    offer: tuple
    registries: dict
    tags: dict


def offer(payload):
    r = Reader(payload)
    result = tuple((r.string(), r.string(), r.string()) for _ in range(r.count(64)))
    r.end()
    require(all(all(part for part in row) for row in result) and len(set(result)) == len(result),
            "empty/duplicate known-packs tuple")
    require(result.count(("minecraft", "core", VERSION)) == 1, "exact known-core offer absent")
    return result


def registry(payload, budget):
    r = Reader(payload, budget)
    name = r.identifier()
    entries = []
    seen = set()
    size = r.count(MAX_ENTRIES)
    budget.add(size)
    for _ in range(size):
        key = r.identifier()
        require(key not in seen, "duplicate registry entry")
        seen.add(key)
        digest = None
        selected = None
        if r.boolean():
            start = r.pos
            nbt = r.nbt(r.byte())
            require(r.pos - start <= MAX_NBT_ENTRY, "registry NBT entry too large")
            # The canonical typed tree sorts compound fields but retains list order and
            # number/list types. Hash only this tree, not incidental hash-map field order.
            digest = hashlib.sha256(repr(nbt).encode("utf-8")).hexdigest()
            if name == PAINT and key in (MARK, CONTROL, VANILLA):
                selected = nbt
        entries.append(Entry(key, digest, selected))
    r.end()
    return name, tuple(entries)


def tags(payload, budget=None):
    r = Reader(payload, budget)
    sections = {}
    for _ in range(r.count(MAX_REGISTRIES)):
        reg = r.identifier()
        require(reg not in sections, "duplicate tag registry")
        section = {}
        for _ in range(r.count(MAX_TAGS)):
            key = r.identifier()
            require(key not in section, "duplicate tag")
            size = r.count(MAX_HOLDERS)
            r.budget.add(size + 1)
            ids = tuple(r.varint() for _ in range(size))
            require(all(i <= 65535 for i in ids) and len(set(ids)) == len(ids),
                    "invalid or duplicate tag holder")
            # Loom indices intentionally preserve banner-pattern tag holder order.
            section[key] = ids if reg == "minecraft:banner_pattern" else tuple(sorted(ids))
        sections[reg] = section
    r.end()
    return sections


def packet_ids(metadata):
    require(metadata["version"] == PROTOCOL, "wrong pinned protocol")
    client = metadata["clientbound"]
    config = {key: client["config"][key]
              for key in ("select_known_packs", "registry_data", "update_tags", "finish_configuration")}
    play = {key: client["play"][key] for key in ("update_tags", "system_chat")}
    for ids in (config, play):
        require(all(type(i) is int and i >= 0 for i in ids.values())
                and len(set(ids.values())) == len(ids), "invalid pinned packet IDs")
    return config, play


def configuration(data, ids):
    state = 0
    advertised = ()
    registries = {}
    received_tags = {}
    budget = Budget()
    for packet_id, payload in frames(data):
        if packet_id == ids["select_known_packs"] and state == 0:
            advertised = offer(payload)
            state = 1
        elif packet_id == ids["registry_data"] and state == 1:
            name, entries = registry(payload, budget)
            require(name not in registries and len(registries) < MAX_REGISTRIES,
                    "duplicate/too many registry frames")
            registries[name] = entries
        elif packet_id == ids["update_tags"] and state == 1 and registries:
            received_tags = tags(payload, budget)
            state = 2
        elif packet_id == ids["finish_configuration"] and state == 2 and not payload:
            state = 3
        else:
            raise ReceiptError("unexpected/malformed configuration frame")
    require(state == 3, "missing configuration finish")
    # Guard against a consistently tiny/partial receipt, not an independent
    # inventory of every extracted vanilla dynamic registry entry.
    required = {PAINT, CHAT, "minecraft:worldgen/biome", "minecraft:dimension_type",
                "minecraft:trim_material", "minecraft:trim_pattern", "minecraft:banner_pattern",
                "minecraft:wolf_variant", "minecraft:enchantment", "minecraft:instrument"}
    require(required <= registries.keys() and all(registries[name] for name in required),
            "missing ordinary stock registry controls")
    require(set(KINDS) <= received_tags.keys(), "missing expected tag sections")
    return Config(advertised, registries, received_tags)


def entry(config, registry_name, key):
    return next((item for item in config.registries[registry_name] if item.name == key), None)


def expected_paint(title):
    return (10, (("asset_id", (8, "minecraft:kebab")), ("height", (3, 1)),
                 ("title", (10, (("text", (8, title)),))), ("width", (3, 1))))


def controls(config, revision, core, holder_ids):
    for key, label in ((MARK, "Registry A" if revision == "A" else "Registry B"),
                       (CONTROL, "Registry Control")):
        item = entry(config, PAINT, key)
        require(item is not None and item.selected == expected_paint(label),
                "stale or omitted authored painting metadata")
    kebab = entry(config, PAINT, VANILLA)
    require(kebab is not None, "missing original-namespaced painting entry")
    if revision != "A":
        require(kebab.selected == expected_paint("Registry Override"),
                "changed original-namespaced painting data omitted/stale")
    elif not core:
        require(kebab.digest is not None and kebab.selected != expected_paint("Registry Override"),
                "original painting data not present before overlay")
    raw = entry(config, CHAT, "minecraft:raw")
    ordinary = entry(config, CHAT, "minecraft:chat")
    require(raw is not None and raw.digest is not None and ordinary is not None
            and (ordinary.digest is None) == core, "ordinary/raw chat known-core discriminator")
    for category, names in NAMES.items():
        marker = holder_ids[category][names[0 if revision == "A" else 1]]
        control = holder_ids[category][names[2]]
        actual = config.tags[category]
        require(actual.get(MARK) == (marker,) and actual.get(CONTROL) == (control,),
                "stale, omitted or wrong typed tag holders")


def compare_modes(full, core):
    require(full.offer == core.offer and full.tags == core.tags
            and full.registries.keys() == core.registries.keys(), "cache-key registry/tag mismatch")
    omitted = 0
    for name, complete in full.registries.items():
        compressed = core.registries[name]
        require(tuple(item.name for item in complete) == tuple(item.name for item in compressed),
                "known-core changed registry entry IDs/order")
        for old, new in zip(complete, compressed, strict=True):
            if new.digest is None:
                omitted += old.digest is not None
            else:
                require(old == new, "known-core nonempty registry entry differs")
    require(omitted > 0, "known-core response did not elide any ordinary data")


def compare_revision(before, later):
    require(before.offer == later.offer and before.registries.keys() == later.registries.keys()
            and before.tags.keys() == later.tags.keys(), "unexpected catalog/known-pack shape change")
    for name, old_entries in before.registries.items():
        new_entries = later.registries[name]
        require(tuple(e.name for e in old_entries) == tuple(e.name for e in new_entries),
                "registry entry index/identity changed across same-key reload")
        for old, new in zip(old_entries, new_entries, strict=True):
            if name == PAINT and old.name in (MARK, VANILLA):
                require(old.digest != new.digest and new.digest is not None,
                        "same-key registry revision did not change")
            else:
                require(old == new, "unrelated registry entry changed")
    for category, old_tags in before.tags.items():
        new_tags = later.tags[category]
        require(old_tags.keys() == new_tags.keys(), "unexpected tag set/name change")
        for name, holders in old_tags.items():
            if category in KINDS and name == MARK:
                require(holders != new_tags[name], "same-name tag membership did not change")
            else:
                require(holders == new_tags[name], "unrelated tag changed")


def play_update(data, ids, name, expected):
    phase = 0
    updates = 0
    markers = (f"K622_{name}_A", f"K622_{name}_B")
    for packet_id, payload in frames(data):
        if packet_id == ids["system_chat"] and PREFIX in payload:
            r = Reader(payload)
            require(r.byte() == 8, "malformed play marker NBT")
            marker = r.nbt_string()
            require(not r.boolean(), "marker is an overlay")
            r.end()
            require(phase < 2 and marker == markers[phase], "unexpected/duplicate play marker")
            phase += 1
        elif packet_id == ids["update_tags"]:
            require(phase == 1 and not updates, "missing fence or extra play tag update")
            require(tags(payload) == {"minecraft:mob_effect": expected},
                    "live effect-tag update differs from revised configuration")
            updates += 1
    require(phase == 2 and updates == 1, "missing live effect update or markers")


def holders(blocks, items, effects):
    names = {entry["name"]: entry for entry in blocks["blocks"]}
    require(len(names) == len(blocks["blocks"]), "duplicate block metadata name")
    sources = dict(zip(KINDS, (names, items, effects), strict=True))
    result = {}
    for category, members in NAMES.items():
        selected = {key: sources[category][key]["id"] for key in members}
        require(all(type(i) is int and 0 <= i <= 65535 for i in selected.values())
                and len(set(selected.values())) == len(members), "invalid/duplicate metadata holder ID")
        result[category] = selected
    return result


def verify_log(data):
    text = data.decode("utf-8-sig", "strict")
    joined = []
    ready = stops = fences = 0
    running = False
    for line in text.splitlines():
        lowered = line.lower()
        require("moddedmc: using local " not in lowered
                and "moddedmc: cannot read local asset jar" not in lowered
                and not line.startswith("[mods] SHA256 ")
                and "[bot] fetched content resource pack" not in line,
                "local asset fallback, staged archive or resource-pack offer in stock receipt")
        if re.match(r"^(?:\d{2}:\d{2}:\d{2}(?:\.\d+)?\s+INFO\s+)?Started server; took(?:\s|$)", line):
            require(not running and ready == stops and ready < 2, "unexpected server boot")
            ready += 1
            running = True
        elif line.startswith("[scenario] normal-stop exit-code="):
            require(running and line == "[scenario] normal-stop exit-code=0", "non-normal stop")
            running = False
            stops += 1
        elif line.startswith("[bot] joined as "):
            match = re.fullmatch(r"\[bot\] joined as ([a-z_0-9]+) at .+", line)
            require(running and match and match[1] in PLAYERS
                    and (match[1] in GROUPS["C"]) == (ready == 2), "unknown/out-of-boot join")
            joined.append(match[1])
        elif line == "[bot] moddedmc_harness_packet_fence_1":
            require(running and ready == 1, "unexpected packet-fence boot")
            fences += 1
    require(ready == stops == 2 and not running and tuple(joined) == PLAYERS and fences == 2,
            "incomplete or reordered scenario log")


def verify(directory, metadata, holder_ids, log):
    config_ids, play_ids = packet_ids(metadata)
    expected_names = {f"bot-{name}.{mode(name)}.config.packets" for name in PLAYERS}
    expected_names.update(f"bot-{name}.packets" for name in PRIMARY)
    require({path.name for path in directory.glob("bot-*.packets")} == expected_names,
            "unexpected/missing configuration or play capture")
    total = 0
    receipts = {}

    def read(name):
        nonlocal total
        data = regular_bytes(directory / name, min(MAX_CAPTURE, MAX_TOTAL_CAPTURE - total))
        total += len(data)
        receipts[name] = hashlib.sha256(data).hexdigest()
        return data

    revisions = {}
    for revision, names in GROUPS.items():
        per_mode = {}
        for name in names:
            answer = mode(name)
            config = configuration(read(f"bot-{name}.{answer}.config.packets"), config_ids)
            controls(config, revision, answer == "advertised-core", holder_ids)
            if answer in per_mode:
                require(per_mode[answer] == config, "warmed same-mode configuration differs")
            else:
                per_mode[answer] = config
        compare_modes(per_mode["empty"], per_mode["advertised-core"])
        revisions[revision] = per_mode
    for answer in ("empty", "advertised-core"):
        compare_revision(revisions["A"][answer], revisions["B"][answer])
        require(revisions["B"][answer] == revisions["C"][answer], "cold revised catalog differs")
    expected_effects = revisions["B"]["empty"].tags["minecraft:mob_effect"]
    for name in PRIMARY:
        play_update(read(f"bot-{name}.packets"), play_ids, name, expected_effects)
    verify_log(log)
    return receipts


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("capture_dir", type=Path)
    parser.add_argument("raw_log", type=Path)
    parser.add_argument("assets_dir", type=Path, help="already authorized pinned engine metadata directory")
    args = parser.parse_args()
    try:
        def metadata(name):
            return json.loads(regular_bytes(args.assets_dir / name, MAX_METADATA), object_pairs_hook=unique_json)
        ids = holders(metadata("blocks.json"), metadata("items.json"), metadata("effect.json"))
        log = regular_bytes(args.raw_log, MAX_LOG)
        result = verify(args.capture_dir, metadata("packets.json"), ids, log)
    except ReceiptError as exc:
        # Only our constant diagnostic, never source values or raw NBT.
        parser.exit(1, f"registry receipt refused: {exc}\n")
    except (ValueError, OSError, KeyError, TypeError) as exc:
        parser.exit(1, f"registry receipt refused: {type(exc).__name__}\n")
    print(f"stock #622: ten config peers, two live revised effect-tag updates, two normal boots; log_sha256={hashlib.sha256(log).hexdigest()}")
    for name, digest in sorted(result.items()):
        print(f"{name} sha256={digest}")


if __name__ == "__main__":
    main()
