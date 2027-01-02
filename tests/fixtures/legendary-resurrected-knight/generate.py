"""Build original single-knight platforms. No release structure, JAR or art.

Recreate or verify the committed fixture beside this script. No downloads.
Only tests structure NBT handoff, not natural Collapsed Kingdom placement.
"""
import argparse
import gzip
import json
import struct
from pathlib import Path


def text(value):
    raw = value.encode("ascii")
    return struct.pack(">H", len(raw)) + raw


def integer(name, value):
    return b"\x03" + text(name) + struct.pack(">i", value)


def string(name, value):
    return b"\x08" + text(name) + text(value)


def vector(name, xyz, *, doubles=False):
    kind, fmt = (6, ">ddd") if doubles else (3, ">iii")
    return b"\x09" + text(name) + struct.pack(">bi", kind, 3) + struct.pack(fmt, *xyz)


def rows(name, items):
    return b"\x09" + text(name) + struct.pack(">bi", 10, len(items)) + b"".join(item + b"\0" for item in items)


def platform(kind, health, variant):
    # Nonzero sentinel values distinguish actual round-tripping from a reset.
    mob = (string("id", f"legendary_monsters:{kind}_knight")
           + b"\x01" + text("is_Sleep") + b"\x01"
           + integer("texture_variant", variant)
           + b"\x05" + text("Health") + struct.pack(">f", health))
    actor = (vector("pos", (4.5, 1., 4.5), doubles=True) + vector("blockPos", (4, 1, 4))
             + b"\x0a" + text("nbt") + mob + b"\0")
    blocks = [vector("pos", (x, 0, z)) + integer("state", 0) for x in range(9) for z in range(9)]
    payload = (b"\x0a\0\0" + integer("DataVersion", 5023) + vector("size", (9, 4, 9))
               + rows("palette", [string("Name", "minecraft:polished_deepslate")])
               + rows("blocks", blocks) + rows("entities", [actor]) + b"\0")
    return gzip.compress(payload, mtime=0)


def create(kind):
    label, health, variant, output_dir = KNIGHTS[kind]
    namespace = f"{kind}_probe"
    name = f"{namespace}:platform"
    folder = Path(__file__).resolve().parent / output_dir
    files = {
        "pack.mcmeta": {"pack": {"description": f"Single-mob {label} Knight sleep probe (synthetic)",
                                 "min_format": [121, 0], "max_format": [121, 0]}},
        f"data/{namespace}/worldgen/structure/platform.json": {
            "type": "minecraft:jigsaw", "start_pool": name, "biomes": "#minecraft:is_overworld",
            "step": "surface_structures", "terrain_adaptation": "none", "size": 1,
            "start_height": {"absolute": 164}, "max_distance_from_center": 24,
            "use_expansion_hack": False, "spawn_overrides": {},
        },
        f"data/{namespace}/worldgen/template_pool/platform.json": {
            "fallback": "minecraft:empty",
            "elements": [{"weight": 1, "element": {"element_type": "minecraft:single_pool_element",
                          "location": name, "projection": "rigid", "processors": "minecraft:empty"}}],
        },
        f"data/{namespace}/worldgen/structure_set/platform.json": {
            "structures": [{"structure": name, "weight": 1}],
            "placement": {"type": "minecraft:random_spread", "spacing": 32, "separation": 31, "salt": 27},
        },
    }
    output = {path: (json.dumps(data, indent=2) + "\n").encode("ascii") for path, data in files.items()}
    output[f"data/{namespace}/structure/platform.nbt"] = platform(kind, health, variant)
    for relative, data in output.items():
        path = folder / relative
        if path.exists():
            # Compare the payload, not zlib version or OS-specific gzip bytes.
            matches = (gzip.decompress(path.read_bytes()) == gzip.decompress(data)
                       if path.suffix == ".nbt" else path.read_text(encoding="ascii") == data.decode("ascii"))
            if not matches:
                raise ValueError(f"Refusing to replace a different file: {path}")
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as handle:
            handle.write(data)
    print(f"Wrote or verified {len(output)} test files in {folder}")


KNIGHTS = {
    "resurrected": ("Resurrected", 190.0, 2, "datapack"),
    "beheaded": ("Beheaded", 195.0, 1, "beheaded-datapack"),
}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--knight", choices=KNIGHTS, default="resurrected")
    create(parser.parse_args().knight)
