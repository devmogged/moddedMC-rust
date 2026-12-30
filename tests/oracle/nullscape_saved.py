"""Compare every 26.4.1 saved block state and biome in four 3x3 Nullscape grids.

    python tests/oracle/nullscape_saved.py run/nullscape-native run/nullscape-java

Run the paired nullscape-terrain.txt fixture first; use Anvil with ZLib for
native (set [world.chunk] type="anvil", [world.chunk.compression] algorithm="ZLib"
in a fresh native run's pumpkin.toml before boot; keep the seed, 127.0.0.1 binding
and offline settings). Keep the original Java versions/26.4.1 directory. This
checker only reads retained runs. Requires seed 12345 in both separately saved
26.4.1 worlds, plus matching run settings and probe logs. No launcher or pack download.
The Rust biome CLI reads the overworld and its area parser stops at Y=319.
This pack changes the End to Y=0..383; the four selected 3x3 areas must be
FULL on both sides, including the all-air sections and border decorations.

With --east, use the additional fixture from nullscape_terrain.py east-fixture.
Also require FULL saves in both overlapping 5x5 windows. The centered window
covers the chorus seam. The shifted one reaches the sculk and vine boundary at
Z=-320. Report the windows separately; their counts must not be summed.
"""
import argparse
from collections import Counter
import gzip
import hashlib
import io
from pathlib import Path
import struct
import zlib

from nullscape_seed import SEED
import nullscape_terrain as terrain

# Inner versions/26.4.1 server in Mojang's 20079a472e74225dc17f924ae69eb7710b372f58 bundle.
JAVA_2641 = "806f583879ef42ce53b9f2bc27d4af5334168e1d1a6ce39112cfa5c9421aca5f"
DATA_VERSION = 5141
TARGETS = {"central": (0, 0), "east": (122, -17), "west": (-256, 144), "north": (-399, -77)}
REGION = "world/dimensions/minecraft/the_end/region"
MAX_NBT = 8 << 20


def compound(data):
    """Read one bounded, named Java NBT compound. Reject duplicate fields."""
    source = io.BytesIO(data)

    def take(size):
        buf = source.read(size)
        if len(buf) != size:
            raise ValueError("truncated NBT")
        return buf

    def number(fmt):
        return struct.unpack(">" + fmt, take(struct.calcsize(">" + fmt)))[0]

    def string():
        return take(number("H")).replace(b"\xc0\x80", b"\0").decode("utf-8", "surrogatepass")

    def count():
        size = number("i")
        if size < 0 or size > min(len(data), 1 << 20):
            raise ValueError("invalid NBT length")
        return size

    def value(kind, depth):
        if depth > 64:
            raise ValueError("NBT too deeply nested")
        if 1 <= kind <= 6:
            return number("bhiqfd"[kind - 1])
        if kind == 7:
            return take(count())
        if kind == 8:
            return string()
        if kind == 9:
            child = number("B")
            return [value(child, depth + 1) for _ in range(count())]
        if kind == 10:
            fields = {}
            while tag := number("B"):
                name = string()
                if name in fields:
                    raise ValueError("duplicate NBT field")
                fields[name] = value(tag, depth + 1)
            return fields
        if kind in (11, 12):
            size = count()
            fmt = f">{size}" + ("i" if kind == 11 else "q")
            return struct.unpack(fmt, take(struct.calcsize(fmt)))
        raise ValueError(f"unknown tag {kind}")

    if number("B") != 10:
        raise ValueError("expected named root compound")
    string()
    result = value(10, 0)
    if source.read(1):
        raise ValueError("trailing NBT")
    return result


def anvil_record(folder, x, z, *, sparse=False):
    path = folder / f"r.{x >> 5}.{z >> 5}.mca"
    try:
        region = path.open("rb")
    except FileNotFoundError:
        if sparse:
            return None
        raise
    with region:
        # Validate ownership of the indexed sectors before reading NBT. Two
        # slots can point at the same valid payload after a damaged save index.
        header = region.read(8192)
        if len(header) != 8192:
            raise ValueError(f"truncated Anvil header for chunk {x} {z}")
        locations = struct.unpack(">1024I", header[:4096])
        slot = (x & 31) + 32 * (z & 31)
        offset, sectors = divmod(locations[slot], 256)
        if not offset and not sectors:
            if sparse:
                return None
            raise ValueError(f"missing chunk {x} {z}")
        if offset < 2 or not sectors:
            raise ValueError(f"invalid Anvil location for chunk {x} {z}")
        for other_slot, location in enumerate(locations):
            other_offset, other_sectors = divmod(location, 256)
            if (other_slot != slot and other_offset >= 2 and other_sectors
                    and offset < other_offset + other_sectors
                    and other_offset < offset + sectors):
                raise ValueError(f"overlapping Anvil sectors for chunk {x} {z}: slot {slot} and {other_slot}")
        region.seek(offset * 4096)
        length = int.from_bytes(region.read(4), "big")
        codec = region.read(1)
        if not 1 < length <= sectors * 4096 - 4 or codec not in (b"\1", b"\2"):
            raise ValueError("expected an inline gzip or zlib chunk")
        raw = region.read(length - 1)
        reader = zlib.decompressobj(31 if codec == b"\1" else 15)
        data = reader.decompress(raw, MAX_NBT)
        if len(raw) != length - 1 or not reader.eof or reader.unused_data:
            raise ValueError("truncated, over-limit or trailing compressed data")
    return compound(data)


def chunk(folder, x, z, *, status="minecraft:full"):
    obj = anvil_record(folder, x, z)
    if (obj.get("xPos"), obj.get("zPos")) != (x, z):
        raise ValueError(f"misplaced chunk {x} {z}")
    # Java 26.4.1 writes "status", Pumpkin still writes "Status". Reject ambiguous records.
    stages = [obj[key] for key in ("status", "Status") if key in obj]
    if stages != [status] or obj.get("DataVersion") != DATA_VERSION:
        raise ValueError(f"expected {status} 26.4.1 chunk at {x} {z}")
    return obj


def state(entry):
    # Java may wrap a bare ID in the empty-name field of a mixed list.
    if isinstance(entry, dict) and entry.keys() == {""}:
        entry = entry[""]
    if isinstance(entry, str) and entry:
        return (entry, ())
    if not isinstance(entry, dict):
        raise ValueError("invalid block")
    for key, prop in (("Name", "Properties"), ("id", "properties")):
        if key in entry and entry.keys() <= {key, prop}:
            fields = entry.get(prop, {})
            if (isinstance(entry[key], str) and entry[key] and isinstance(fields, dict)
                    and all(isinstance(v, str) for v in fields.values())):
                return (entry[key], tuple(sorted(fields.items())))
    raise ValueError("invalid block state")


def cells(section, *, biome):
    # A 26.4.1 "biomes" section stores a biome per block. The separate
    # 4x4x4 "noise_biomes" palette is not a substitute for the final result.
    count = 4096
    minimum = 1 if biome else 4
    palette = section["palette"]
    if not isinstance(palette, list) or not 1 <= len(palette) <= count:
        raise ValueError("invalid palette size")
    if biome:
        if not all(isinstance(p, str) and p for p in palette):
            raise ValueError("invalid biome ID")
    else:
        palette = list(map(state, palette))
    if len(palette) == 1:
        if section.get("data"):
            raise ValueError("unexpected data for singleton palette")
        return palette * count
    bits = max(minimum, (len(palette) - 1).bit_length())
    width = 64 // bits
    words = section["data"]
    if not isinstance(words, tuple) or len(words) != (count + width - 1) // width:
        raise ValueError("wrong packed length")
    try:
        return [palette[(words[i // width] >> (bits * (i % width))) & ((1 << bits) - 1)]
                for i in range(count)]
    except IndexError as exc:
        raise ValueError("palette index out of range") from exc


def sections(record):
    result = {}
    for section in record["sections"]:
        y = section["Y"]
        if y in (-1, 24) and not (section.keys() & {"block_states", "biomes"}):
            continue  # Java can store boundary lighting in a separate section.
        if y in result or y not in range(24):
            raise ValueError(f"unexpected section {y}")
        result[y] = section
    if len(result) != 24:
        raise ValueError("missing End section")
    return result


BASALT_DEFAULT = {("minecraft:basalt", ()), ("minecraft:basalt", (("axis", "y"),))}


def differences(subject, reference):
    """Separate encoded defaults from gameplay differences, never discard other properties."""
    counts = Counter()
    first = {}
    for y in range(24):
        for kind in ("block_states", "biomes"):
            a = cells(subject[y][kind], biome=kind == "biomes")
            b = cells(reference[y][kind], biome=kind == "biomes")
            counts[kind] += len(a)
            for i, (actual, expected) in enumerate(zip(a, b, strict=True)):
                if actual == expected:
                    continue
                if kind == "block_states":
                    counts["raw_states"] += 1
                    # Mojang 26.4.1 Blocks.BASALT registers RotatedPillarBlock with default AXIS=Y.
                    if {actual, expected} == BASALT_DEFAULT:
                        counts["default_basalt"] += 1
                        continue
                counts["different_" + kind] += 1
                first.setdefault(kind, (i % 16, y * 16 + i // 256, (i // 16) % 16, actual, expected))
    return counts, first


def saved_identity(run):
    """Require matching saved 26.4.1 metadata, not an inferred config seed."""
    world = run.resolve() / "world"

    def read(path):
        if path.resolve() != path:
            raise ValueError(f"{path}: linked save metadata")
        with gzip.open(path, "rb") as file:
            raw = file.read(MAX_NBT + 1)
        if len(raw) > MAX_NBT:
            raise ValueError(f"{path}: oversized metadata")
        return compound(raw)

    data = read(world / "level.dat").get("Data")
    if not isinstance(data, dict) or data.get("DataVersion") != DATA_VERSION:
        raise ValueError(f"{run}: expected 26.4.1 level.dat")

    seeds = []
    legacy = data.get("WorldGenSettings")
    if legacy is not None:
        if not isinstance(legacy, dict):
            raise ValueError(f"{run}: invalid legacy settings")
        seeds.append(legacy.get("seed"))
    for folder in ("data/minecraft", "dimensions/minecraft/overworld/data/minecraft"):
        path = world / folder / "world_gen_settings.dat"
        if path.is_symlink():
            raise ValueError(f"{path}: linked save metadata")
        if not path.exists():
            continue
        settings = read(path)
        versions = [settings["DataVersion"]] if "DataVersion" in settings else []
        wrapped = [settings[key] for key in ("data", "Data") if key in settings]
        if wrapped:
            if len(wrapped) != 1 or "seed" in settings or not isinstance(wrapped[0], dict):
                raise ValueError(f"{path}: invalid or ambiguous settings")
            settings = wrapped[0]
            if "DataVersion" in settings:
                versions.append(settings["DataVersion"])
        if not versions or any(type(value) is not int or value != DATA_VERSION for value in versions):
            raise ValueError(f"{path}: missing, conflicting or unexpected world generation settings version")
        seeds.append(settings.get("seed"))
    if not seeds or any(type(value) is not int or value != SEED for value in seeds):
        raise ValueError(f"{run}: missing, conflicting or incorrect saved seed")


def check_matching_worlds(native, java):
    """Fail before reading regions when either capture identity is unproven."""
    if (native / REGION).resolve() == (java / REGION).resolve():
        raise ValueError("native and Java saves must be separate")
    for run in (native, java):
        saved_identity(run)


def check_jar(java):
    with (java / "versions/26.4.1/server-26.4.1.jar").open("rb") as jar:
        if hashlib.file_digest(jar, "sha256").hexdigest() != JAVA_2641:
            raise ValueError("expected Mojang 26.4.1 server")


def compare(native, java, *, east=False):
    check_matching_worlds(native, java)
    pack = terrain.pinned_pack()
    terrain.compare(terrain.read_run(native, pack, java=False), terrain.read_run(java, pack, java=True))
    check_jar(java)
    compare_grids(native, java, east=east)


def compare_grids(native, java, *, east):
    """Compare each FULL chunk once, retaining separate totals for overlapping grids."""
    checked = {}

    def grid(name, cx, cz, radius):
        result = Counter()
        for x in range(cx - radius, cx + radius + 1):
            for z in range(cz - radius, cz + radius + 1):
                if (x, z) not in checked:
                    sides = (sections(chunk(world / REGION, x, z)) for world in (native, java))
                    counts, first = differences(*sides)
                    checked[x, z] = counts
                    for kind, (dx, y, dz, actual, expected) in first.items():
                        position = (x * 16 + dx, y, z * 16 + dz)
                        print(f"{name} chunk ({x},{z}): {counts['different_' + kind]} differing {kind}; "
                              f"first {position}: native={actual}, Java={expected}")
                result.update(checked[x, z])
        return result

    total = Counter()
    for name, (cx, cz) in TARGETS.items():
        total.update(grid(name, cx, cz, 1))
    print(f"{total['block_states']} block states: {total['raw_states']} raw differences; "
          f"{total['default_basalt']} implicit basalt defaults; {total['different_block_states']} semantic")
    print(f"{total['biomes']} biome cells: {total['different_biomes']} differences")
    if east:
        for name, (cx, cz) in (("east centered", TARGETS["east"]), ("east shifted", (123, -18))):
            counts = grid(name, cx, cz, 2)
            print(f"{name}: 25 FULL chunks, {counts['different_block_states']} state and "
                  f"{counts['different_biomes']} biome differences")
    if any(c["different_block_states"] or c["different_biomes"] for c in checked.values()):
        raise ValueError("saved Nullscape terrain does not match the reference")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("native", type=Path)
    parser.add_argument("java", type=Path)
    parser.add_argument("--east", action="store_true", help="also compare both FULL eastern 5x5 grids")
    args = parser.parse_args()
    try:
        compare(args.native, args.java, east=args.east)
    except (OSError, ValueError, TypeError, KeyError, zlib.error) as exc:
        raise SystemExit(str(exc)) from exc
