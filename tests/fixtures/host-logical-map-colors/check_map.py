"""Check the actual stopped neutral map raster and exact assigned vanilla wire.

Only the fresh fixture-owned run's map data, carrier/variant JSON and log are
read. No rendering, addon, arbitrary saved-world conversion or packet parsing.
"""
import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import struct
import zipfile

LIMIT = 1 << 20
# Explicit saved-world DataVersion and actual clientbound map_item_data ID.
# Preserve the historical 26.3 profile for its exact retained fixture.
PROFILES = {"26.3": (5023, 52), "26.4.1": (5141, 53)}
# Preserve the already-reviewed historical guard for the historical profile.
# Current pinned native save errors are different from normal client-packet
# disconnect flush warnings; a wrapper exit code alone cannot exclude them.
CURRENT_NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to join map save task:", "Failed to join map save task during shutdown:",
    "Failed flushing chunk data:", "Failed flushing entity data:",
    "Failed flushing due regions:", "Failed syncing idle regions:",
    "Failed writing Chunk to disk ", "Failed writing region file:",
)
NATIVE_STOP_FAILURES = (
    "Failed to save", "Failed to flush", "Failed to write chunk", "Failed to write region",
    *CURRENT_NATIVE_STOP_FAILURES[1:],
)


def profile(version):
    if version not in PROFILES:
        raise ValueError("unsupported map receipt Minecraft version")
    return PROFILES[version]

CENTER = (370, 371)
STONE = "minecraft:block/stone"
LEAF = "minecraft:block/jungle_leaves"
VARIANTS = "assets/minecraft/blockstates/jungle_leaves.json"
# (label, first sampled x,z, expected final base color). Each probe uses a
# 2x2 subarea of a flat 4x4 patch so normal brightness is a separate check.
SAMPLES = (
    ("unchanged_logical_red", 357, 367, 28),
    ("repainted_near_blue", 361, 367, 25),
    ("unchanged_logical_blue", 366, 367, 25),
    ("stock_red", 371, 367, 28),
    ("stock_blue", 376, 367, 25),
    ("stock_stone", 381, 367, 11),
    ("stock_leaf", 371, 373, 7),
    ("retained_distant_red", 401, 367, 28),
    ("retained_distant_blue", 406, 367, 25),
)


class Nbt:
    """Bounded named-compound reader for the fresh native saved map schema."""

    def __init__(self, raw):
        if not 0 < len(raw) <= LIMIT:
            raise ValueError("invalid saved-map NBT size")
        self.stream = io.BytesIO(raw)
        self.items = 0

    def take(self, n):
        if not 0 <= n <= LIMIT:
            raise ValueError("invalid NBT length")
        data = self.stream.read(n)
        if len(data) != n:
            raise ValueError("truncated NBT")
        return data

    def number(self, fmt):
        return struct.unpack(">" + fmt, self.take(struct.calcsize(fmt)))[0]

    def string(self):
        return self.take(self.number("H")).decode("utf-8")

    def value(self, tag, depth):
        self.items += 1
        if depth > 8 or self.items > 2048:
            raise ValueError("NBT depth/item limit")
        if tag in (1, 2, 3, 4, 5, 6):
            return self.number({1: "b", 2: "h", 3: "i", 4: "q", 5: "f", 6: "d"}[tag])
        if tag == 7:
            return self.take(self.number("i"))
        if tag == 8:
            return self.string()
        if tag == 9:
            kind, count = self.number("B"), self.number("i")
            if not 0 <= count <= 512 or (kind == 0 and count):
                raise ValueError("invalid map NBT list")
            return [self.value(kind, depth + 1) for _ in range(count)]
        if tag == 10:
            children = {}
            while kind := self.number("B"):
                name = self.string()
                if name in children:
                    raise ValueError(f"duplicate NBT field {name}")
                children[name] = (kind, self.value(kind, depth + 1))
            return children
        if tag in (11, 12):
            count = self.number("i")
            if not 0 <= count <= 512:
                raise ValueError("invalid map NBT array")
            return [self.number("i" if tag == 11 else "q") for _ in range(count)]
        raise ValueError(f"unsupported saved-map NBT tag {tag}")

    def root(self):
        if self.number("B") != 10 or self.string() != "":
            raise ValueError("expected unnamed root compound")
        result = self.value(10, 0)
        if self.stream.read(1):
            raise ValueError("trailing saved-map NBT bytes")
        return result


def field(values, name, tag):
    item = values.get(name)
    if item is None or item[0] != tag:
        raise ValueError(f"missing/wrong type map field {name}")
    return item[1]


def map_pixels(raw, version="26.3"):
    data_version, _ = profile(version)
    root = Nbt(raw).root()
    if field(root, "DataVersion", 3) != data_version:
        raise ValueError("invalid map DataVersion")
    data = field(root, "data", 10)
    if (field(data, "dimension", 8) != "minecraft:overworld"
            or (field(data, "xCenter", 3), field(data, "zCenter", 3)) != CENTER
            or field(data, "scale", 1) != 0 or field(data, "locked", 1) != 0):
        raise ValueError("wrong map dimension, center, scale or lock")
    colors = field(data, "colors", 7)
    if len(colors) != 128 * 128:
        raise ValueError("expected complete 128x128 saved raster")
    return colors


def index(x, z):
    px, pz = x - CENTER[0] + 64, z - CENTER[1] + 64
    if not 0 <= px < 128 or not 0 <= pz < 128:
        raise ValueError("probe outside map")
    return pz * 128 + px


def verify_pixels(colors):
    rows = []
    for label, x, z, base in SAMPLES:
        expected = base * 4 + 2
        values = [colors[index(x + dx, z + dz)] for dz in (0, 1) for dx in (0, 1)]
        if values != [expected] * 4:
            raise ValueError(f"{label}: expected four {expected} map bytes, observed {values}")
        rows.append({"label": label, "world_xz": [x, z], "actual": values})
    return rows


def unique(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError(f"duplicate JSON key {key}")
        out[key] = value
    return out


def decode(raw):
    if len(raw) > LIMIT:
        raise ValueError("oversized metadata")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique)


def safe_file(root, path, cap):
    if not path.is_relative_to(root) or path.resolve(strict=True) != path:
        raise ValueError("redirected/outside fixture file")
    if not path.is_file() or not 0 < path.stat().st_size <= cap:
        raise ValueError("missing or oversized fixture file")
    return path


def variant(text):
    pairs = [part.split("=", 1) for part in text.split(",")]
    if len(pairs) != 3 or any(len(pair) != 2 for pair in pairs):
        raise ValueError("invalid leaf state selector")
    props = dict(pairs)
    if (set(props) != {"distance", "persistent", "waterlogged"}
            or props["distance"] not in "1 2 3 4 5 6 7".split()
            or props["persistent"] not in ("true", "false")
            or props["waterlogged"] not in ("true", "false")):
        raise ValueError("invalid leaf state properties")
    return tuple(sorted(props.items()))


def verify_wire(assignments, document, log):
    if set(assignments) != {STONE + "|0|0"}:
        raise ValueError("expected one shared isolated stone look")
    wire = assignments[STONE + "|0|0"]
    if type(wire) is not int or not 0 <= wire <= 65535:
        raise ValueError("invalid issued wire")
    found = []
    ordinary = False
    for text, value in document["variants"].items():
        props = dict(variant(text))
        model = value["model"]
        if model == STONE:
            if props["distance"] == "7" or props["waterlogged"] != "false":
                raise ValueError("stone look allocated outside the reserved dry leaf pool")
            found.append(variant(text))
        elif model != LEAF:
            raise ValueError("unexpected other leaf model")
        ordinary |= (props["distance"] == "7" and props["persistent"] == "true"
                     and props["waterlogged"] == "false" and model == LEAF)
    if len(found) != 1 or not ordinary:
        raise ValueError("missing exact reserved or ordinary leaf witness")
    candidates = re.findall(r"\bINFO\s+abi map carrier raw=(\d+) state=minecraft:jungle_leaves\[([a-z0-9_=,]+)\]\s*$",
                            log, re.MULTILINE)
    ids = {int(i): variant(text) for i, text in candidates}
    expected_candidates = {
        variant(f"distance={d},persistent={p},waterlogged=false")
        for d in range(1, 7) for p in ("false", "true")
    }
    if len(candidates) != 12 or len(ids) != 12 or set(ids.values()) != expected_candidates:
        raise ValueError("missing actual pinned vanilla carrier-ID observations")
    if ids.get(wire) != found[0]:
        raise ValueError("issued wire does not match its actual vanilla selector")
    return {"wire_id": wire, "block": "minecraft:jungle_leaves", "properties": dict(found[0])}


def verify_run_log(log, version="26.3"):
    _, packet_id = profile(version)
    stop_failures = CURRENT_NATIVE_STOP_FAILURES if version == "26.4.1" else NATIVE_STOP_FAILURES
    if any(marker in log for marker in stop_failures):
        raise ValueError("native boot log reports save or flush failure")
    boots = re.findall(r"(?m)^\[scenario\] packaged-assets-only=1 boot=(\d+)\s*$", log)
    stops = re.findall(r"(?m)^\[scenario\] normal-stop exit-code=(\d+)\s*$", log)
    if boots != ["1", "2"] or stops != ["0", "0"]:
        raise ValueError("missing two packaged-only normal boots")
    if re.search(r"moddedmc: (?:cannot read local asset JAR|using local )", log, re.IGNORECASE):
        raise ValueError("unexpected local asset JAR admission or failure")
    boots_text = re.split(r"(?m)^\[scenario\] packaged-assets-only=1 boot=\d+\s*$", log)
    if len(boots_text) != 3:
        raise ValueError("unexpected packaged-only boot log shape")

    def marker(name):
        return rf"\bINFO\s+\[Not Secure\]\s+\[Server\]\s+{name}\s*$"

    def loaded(phase):
        return rf"\bINFO\s+abi map colors phase={phase} passed=true "

    traffic = rf'\[bot\] traffic .*"{packet_id}":\[[1-9]\d*,[1-9]\d*\]'
    for epoch, witnesses in zip(boots_text[1:], (
        (loaded(0), marker("MAP_PAID_0"), traffic, marker("MAP_STOWED_0")),
        (marker("MAP_COLD_0"), marker("MAP_COLD_EMPTY_HAND"), loaded(1),
         marker("MAP_RETURNED_0"), marker("MAP_COLD_SELECTED"), traffic,
         marker("MAP_STILL_PAID_0")),
    )):
        for witness in (*witnesses, r"(?m)^\[scenario\] normal-stop exit-code=0\s*$"):
            match = re.search(witness, epoch, re.MULTILINE)
            if match is None:
                raise ValueError(f"missing/late actual map witness {witness}")
            epoch = epoch[match.end():]


def proof(run, version="26.3"):
    profile(version)
    run = run.resolve(strict=True)
    maps = list(run.glob("*/data/minecraft/maps/0.dat"))
    if len(maps) != 1 or set(maps[0].parent.glob("*.dat")) != {maps[0]}:
        raise ValueError("expected exactly one saved paid map ID 0")
    path = safe_file(run, maps[0], LIMIT)
    with path.open("rb") as source:
        compressed = source.read(LIMIT + 1)
    if len(compressed) > LIMIT:
        raise ValueError("oversize compressed map")
    with gzip.GzipFile(fileobj=io.BytesIO(compressed), mode="rb") as source:
        raw = source.read(LIMIT + 1)
    colors = map_pixels(raw, version)
    rows = verify_pixels(colors)
    log = safe_file(run, run / "scenario.log", 16 << 20).read_text(encoding="utf-8-sig")
    verify_run_log(log, version)
    registries = list(run.glob("*/moddedmc/carriers.json"))
    archives = list((run / "cache" / "moddedmc").glob("resource-pack-*.zip"))
    if len(registries) != 1 or len(archives) != 1:
        raise ValueError("expected one carrier registry and generated resource pack")
    assignments = decode(safe_file(run, registries[0], LIMIT).read_bytes())
    archive = safe_file(run, archives[0], 128 << 20)
    with archive.open("rb") as source:
        sha1 = hashlib.file_digest(source, "sha1").hexdigest()
    if archive.name != f"resource-pack-{sha1}.zip":
        raise ValueError("pack filename disagrees with actual bytes")
    advertised = re.findall(r"serving resource pack on port \d+ \(SHA-1 ([a-f0-9]{40})\)", log)
    if advertised != [sha1, sha1]:
        raise ValueError("expected the same actual pack on both normal boots")
    with zipfile.ZipFile(archive) as pack:
        members = [m for m in pack.infolist() if m.filename == VARIANTS]
        if len(members) != 1 or members[0].orig_filename != VARIANTS or members[0].is_dir() or members[0].file_size > LIMIT:
            raise ValueError("missing/duplicate/oversized leaf variant metadata")
        with pack.open(members[0]) as source:
            document = decode(source.read(LIMIT + 1))
        wire = verify_wire(assignments, document, log)
    print(json.dumps({
        "map_id": 0, "center": CENTER, "scale": 0, "wire": wire,
        "map_file_sha256": hashlib.sha256(compressed).hexdigest(),
        "raster_sha256": hashlib.sha256(colors).hexdigest(),
        "pack_sha1": sha1, "both_boots_advertised": True, "samples": rows,
        "scope": "actual server saved map bytes, no client/Xaero pixel claim",
    }, sort_keys=True))


def self_test():
    def string(text):
        data = text.encode()
        return struct.pack(">H", len(data)) + data

    def named(kind, key, value):
        return bytes([kind]) + string(key) + value

    def image(colors, cx=CENTER[0], data_version=5023):
        children = (
            named(8, "dimension", string("minecraft:overworld"))
            + named(3, "xCenter", struct.pack(">i", cx))
            + named(3, "zCenter", struct.pack(">i", CENTER[1]))
            + named(1, "scale", b"\x00") + named(1, "locked", b"\x00")
            + named(7, "colors", struct.pack(">i", len(colors)) + colors) + b"\x00"
        )
        return b"\x0a\x00\x00" + named(3, "DataVersion", struct.pack(">i", data_version)) + named(10, "data", children) + b"\x00"

    # Independent offsets bind row-major world axes, not just a self-inverse oracle.
    assert index(357, 367) == 7731 and index(357, 368) == 7859
    assert index(401, 367) == 7775 and index(358, 367) == 7732
    colors = bytearray(128 * 128)
    for _, x, z, color in SAMPLES:
        for dz in (0, 1):
            for dx in (0, 1):
                colors[index(x + dx, z + dz)] = color * 4 + 2
    raw = image(bytes(colors))
    assert len(verify_pixels(map_pixels(raw))) == len(SAMPLES)

    def refuse(fn):
        try:
            fn()
        except ValueError:
            return
        raise AssertionError("invalid synthetic saved map accepted")

    # Exact current and historical saved versions are independent profiles.
    current_raw = image(bytes(colors), data_version=5141)
    assert len(verify_pixels(map_pixels(current_raw, "26.4.1"))) == len(SAMPLES)
    assert len(verify_pixels(map_pixels(raw, "26.3"))) == len(SAMPLES)
    refuse(lambda: map_pixels(current_raw))
    refuse(lambda: map_pixels(raw, "26.4.1"))
    refuse(lambda: map_pixels(raw, "26.4"))

    for x, z, wrong in ((361, 367, 114), (401, 367, 102), (401, 367, 0), (371, 373, 46)):
        bad = bytearray(colors)
        bad[index(x, z)] = wrong
        refuse(lambda: verify_pixels(map_pixels(image(bytes(bad)))))
    transposed = bytes(colors[(i % 128) * 128 + i // 128] for i in range(128 * 128))
    refuse(lambda: verify_pixels(map_pixels(image(transposed))))
    refuse(lambda: map_pixels(image(bytes(colors), cx=CENTER[0] + 1)))
    old_version = raw.replace(struct.pack(">i", 5023), struct.pack(">i", 5022), 1)
    refuse(lambda: map_pixels(old_version))
    refuse(lambda: map_pixels(image(bytes(colors[:-1]))))
    refuse(lambda: map_pixels(raw[:-1]))
    refuse(lambda: map_pixels(raw + b"\x00"))
    duplicate = raw[:-1] + named(3, "DataVersion", struct.pack(">i", 1)) + b"\x00"
    refuse(lambda: map_pixels(duplicate))
    # Discriminating raw-ID/variant check uses actual selector receipts, never a fixed id guess.
    variants = {
        "distance=1,persistent=true,waterlogged=false": {"model": STONE},
        "distance=7,persistent=true,waterlogged=false": {"model": LEAF},
    }
    observations = "\n".join(
        f"00:00:00 INFO abi map carrier raw={d*2 + (p=='true')} state=minecraft:jungle_leaves[distance={d},persistent={p},waterlogged=false]"
        for d in range(1, 7) for p in ("false", "true")
    )
    assert verify_wire({STONE + "|0|0": 3}, {"variants": variants}, observations)["wire_id"] == 3
    refuse(lambda: verify_wire({STONE + "|0|0": 2}, {"variants": variants}, observations))
    refuse(lambda: verify_wire({STONE + "|0|0": 3}, {"variants": variants}, observations + "\n" + observations))
    good_log = "\n".join((
        "[scenario] packaged-assets-only=1 boot=1",
        "00:00:00 INFO abi map colors phase=0 passed=true heights=[301]",
        "00:00:00 INFO [Not Secure] [Server] MAP_PAID_0",
        '[bot] traffic {"52":[1,16400]}',
        "00:00:00 INFO [Not Secure] [Server] MAP_STOWED_0",
        "[scenario] normal-stop exit-code=0",
        "[scenario] packaged-assets-only=1 boot=2",
        "00:00:00 INFO [Not Secure] [Server] MAP_COLD_0",
        "00:00:00 INFO [Not Secure] [Server] MAP_COLD_EMPTY_HAND",
        "00:00:00 INFO abi map colors phase=1 passed=true heights=[301]",
        "00:00:00 INFO [Not Secure] [Server] MAP_RETURNED_0",
        "00:00:00 INFO [Not Secure] [Server] MAP_COLD_SELECTED",
        '[bot] traffic {"52":[1,16400]}',
        "00:00:00 INFO [Not Secure] [Server] MAP_STILL_PAID_0",
        "[scenario] normal-stop exit-code=0",
    ))
    verify_run_log(good_log)
    assert good_log.count('"52":') == 2
    current_log = good_log.replace('"52":', '"53":')
    verify_run_log(current_log, "26.4.1")
    refuse(lambda: verify_run_log(current_log))
    refuse(lambda: verify_run_log(good_log, "26.4.1"))
    refuse(lambda: verify_run_log(current_log.replace('"53":', '"52":', 1), "26.4.1"))
    refuse(lambda: verify_run_log(good_log.replace('"52":', '"53":', 1), "26.3"))
    refuse(lambda: verify_run_log(good_log, "26.4"))
    # Both exact receipt profiles must refuse a native stop failure even if a
    # successful wrapper exit and all other witnesses are still present.
    stop = "[scenario] normal-stop exit-code=0"
    for version, valid in (("26.3", good_log), ("26.4.1", current_log)):
        verify_run_log(valid, version)
        epochs = valid.split(stop)
        assert len(epochs) == 3
        failures = CURRENT_NATIVE_STOP_FAILURES if version == "26.4.1" else NATIVE_STOP_FAILURES
        for marker in failures:
            for boot in (0, 1):
                for suffix in ("", " synthetic stop failure"):
                    bad = epochs.copy()
                    bad[boot] += f"00:00:00 ERROR {marker}{suffix}\n"
                    refuse(lambda: verify_run_log(stop.join(bad), version))
        # The current engine has both of these normal-close network warnings;
        # only the explicitly historical profile retains its earlier broad guard.
        for warning in ("Failed to flush packet for client 1: closed",
                        "Failed to flush packets for client 1: closed"):
            for boot in (0, 1):
                warned = epochs.copy()
                warned[boot] += f"00:00:00 WARN {warning}\n"
                joined = stop.join(warned)
                if version == "26.4.1":
                    verify_run_log(joined, version)
                else:
                    refuse(lambda: verify_run_log(joined, version))
        # Preserve case-sensitive spelling and avoid rejecting unrelated logs.
        for unrelated in (
            "failed to save", "failed to join map save task:",
            "Failed flushing network packets:", "Failed to join unrelated background task:",
            "Failed writing chunk to disk: wrong spelling",
        ):
            verify_run_log(valid.replace(stop, f"00:00:00 INFO {unrelated}\n" + stop, 1), version)

    refuse(lambda: verify_run_log(good_log.replace("MAP_COLD_0", "unrelated")))
    phase1 = "00:00:00 INFO abi map colors phase=1 passed=true heights=[301]"
    returned = "00:00:00 INFO [Not Secure] [Server] MAP_RETURNED_0"
    early_read = good_log.replace(phase1 + "\n" + returned, returned + "\n" + phase1)
    assert early_read != good_log and phase1 in early_read and returned in early_read
    refuse(lambda: verify_run_log(early_read))
    refuse(lambda: verify_run_log(good_log.replace("[scenario] normal-stop exit-code=0", "")))
    refuse(lambda: verify_run_log(good_log + "\nmoddedmc: using local asset JAR"))
    print("Neutral map receipt synthetic checks passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, nargs="?")
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--minecraft-version", choices=tuple(PROFILES), default="26.3",
                        help="exact saved-map and packet profile (default: historical 26.3)")
    args = parser.parse_args()
    if args.self_test and args.run is None:
        self_test()
    elif args.run is not None and not args.self_test:
        proof(args.run, args.minecraft_version)
    else:
        parser.error("specify a stopped run or --self-test")
