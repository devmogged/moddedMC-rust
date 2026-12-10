"""Stage local 2.0.2 catalog assets for the 26.3 companion."""

import argparse
import hashlib
import json
from pathlib import Path
import struct
import zlib
from zipfile import ZIP_DEFLATED, ZipFile

from alexscaves_equipment_assets import write_equipment

RELEASE_SHA256 = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"
CLIENT_SHA1 = "0c3ec587af28e5a785c0b4a7b8a30f9a8f78f838"
PREFIX = "assets/alexscaves/"
QUARRY_MODEL = PREFIX + "models/block/quarry.json"
PNG = b"\x89PNG\r\n\x1a\n"
EGG_WIDTH = 16
EGG_HEADER = struct.pack(">IIBBBBB", EGG_WIDTH, EGG_WIDTH, 8, 6, 0, 0, 0)
# ACItemRegistry.spawnEgg in the pinned Alex's Caves release.
EGG_COLORS = {
    "atlatitan": ("b67000", "bfbaa4"),
    "boundroid": ("bb1919", "ffffff"),
    "brainiac": ("3e5136", "e87c9e"),
    "candicorn": ("e86b00", "ffef57"),
    "caniac": ("f9f0ff", "ff3f56"),
    "caramel_cube": ("cc8015", "b86a0d"),
    "corrodent": ("351a14", "593b33"),
    "deep_one": ("0d2547", "0a843b"),
    "deep_one_knight": ("472c3b", "d4ccc3"),
    "deep_one_mage": ("96def6", "d1ff00"),
    "ferrouslime": ("26272d", "53556c"),
    "forsaken": ("000000", "110909"),
    "gammaroach": ("56682a", "2a2b19"),
    "gingerbread_man": ("bb581d", "ffffff"),
    "gloomoth": ("5e463d", "ebd3be"),
    "gossamer_worm": ("c8f1ff", "96def6"),
    "grottoceratops": ("ac3b03", "d39b4e"),
    "gum_worm": ("92ffd9", "ffa1dc"),
    "gumbeeper": ("ff2b44", "e7baff"),
    "gummy_bear": ("ff463f", "fda09e"),
    "hullbreaker": ("182538", "76fffd"),
    "lanternfish": ("182538", "eca500"),
    "licowitch": ("681182", "ff6cd7"),
    "luxtructosaurus": ("1f0e15", "b30c03"),
    "magnetron": ("ff002a", "203070"),
    "mine_guardian": ("404253", "e62008"),
    "notor": ("5f5369", "c6c6c6"),
    "nucleeper": ("95a1a5", "00ff00"),
    "radgill": ("43302c", "e8e400"),
    "raycat": ("67ff00", "030a00"),
    "relicheirus": ("6ae4f9", "5b2152"),
    "sea_pig": ("ffa3b9", "f88672"),
    "subterranodon": ("00b1b2", "fff11c"),
    "sweetish_fish": ("e9132c", "ff364d"),
    "teletor": ("433b4a", "0060ef"),
    "tremorsaurus": ("53780e", "dfa211"),
    "tremorzilla": ("574d2f", "8cff08"),
    "trilocaris": ("713e0d", "8b2010"),
    "tripodfish": ("34529d", "81a1cf"),
    "underzealot": ("291c17", "f27c68"),
    "vallumraptor": ("22389a", "eee5ab"),
    "vesper": ("884e2a", "a54a6b"),
    "watcher": ("291c17", "ec1900"),
}


def verify_artifact(path: Path, algorithm: str, expected: str):
    with path.open("rb") as source:
        if hashlib.file_digest(source, algorithm).hexdigest() != expected:
            raise ValueError(f"Unexpected release artifact: {path}")


def egg_layer(sprite: bytes) -> list[tuple[int, ...]]:
    """Decode the two pinned client sprites, which use unfiltered RGBA rows."""
    if sprite[:8] != PNG or sprite[12:16] != b"IHDR" or sprite[16:29] != EGG_HEADER:
        raise ValueError("Unexpected vanilla spawn egg PNG format")
    offset = 8
    compressed = bytearray()
    while offset < len(sprite):
        length, kind = struct.unpack_from(">I4s", sprite, offset)
        if kind == b"IDAT":
            compressed.extend(sprite[offset + 8:offset + 8 + length])
        offset += 12 + length
    data = zlib.decompress(compressed)
    stride = 1 + 4 * EGG_WIDTH
    if len(data) != stride * EGG_WIDTH or any(data[::stride]):
        raise ValueError("Unexpected vanilla spawn egg rows")
    return list(struct.iter_unpack("4B", b"".join(
        data[offset + 1:offset + stride] for offset in range(0, len(data), stride)
    )))


def png_chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def colored_egg(layers, colors) -> bytes:
    base, overlay = layers
    base_tint, overlay_tint = map(bytes.fromhex, colors)
    rgba = bytearray()
    for below, above in zip(base, overlay, strict=True):
        pixel, tint = (above, overlay_tint) if above[3] else (below, base_tint)
        rgba.extend(channel * tint[index] // 255 for index, channel in enumerate(pixel[:3]))
        rgba.append(pixel[3])
    stride = 4 * EGG_WIDTH
    rows = b"".join(b"\0" + rgba[offset:offset + stride] for offset in range(0, len(rgba), stride))
    return (PNG + png_chunk(b"IHDR", EGG_HEADER)
            + png_chunk(b"IDAT", zlib.compress(rows)) + png_chunk(b"IEND", b""))


def stage(release: Path, client: Path, output: Path):
    verify_artifact(release, "sha256", RELEASE_SHA256)
    verify_artifact(client, "sha1", CLIENT_SHA1)
    eggs = {f"spawn_egg_{name}": colors for name, colors in EGG_COLORS.items()}
    with ZipFile(client) as vanilla:
        layers = [
            egg_layer(vanilla.read(f"assets/minecraft/textures/item/{path}.png"))
            for path in ("spawn_egg", "spawn_egg_overlay")
        ]
    with ZipFile(release) as reference:
        egg_models = {
            Path(entry).stem for entry in reference.namelist()
            if entry.startswith(PREFIX + "models/item/spawn_egg_") and entry.endswith(".json")
        }
        if not egg_models or eggs.keys() != egg_models:
            raise ValueError("The pinned color table does not match the release spawn eggs")

        quarry = json.loads(reference.read(QUARRY_MODEL))
        for element in quarry["elements"]:
            # Blockbench leaves untextured faces in the old model as #missing.
            element["faces"] = {
                name: face for name, face in element["faces"].items() if face["texture"] != "#missing"
            }
        output.parent.mkdir(parents=True, exist_ok=True)
        with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
            replaced = {QUARRY_MODEL, *(PREFIX + f"models/item/{name}.json" for name in eggs)}
            for entry in reference.infolist():
                if not entry.is_dir() and entry.filename.startswith(PREFIX) and entry.filename not in replaced:
                    pack.writestr(entry.filename, reference.read(entry))
            pack.writestr(QUARRY_MODEL, json.dumps(quarry))
            write_equipment(reference, pack)
            for name, colors in eggs.items():
                model = {
                    "parent": "minecraft:item/generated",
                    "textures": {"layer0": f"alexscaves:item/{name}"},
                }
                pack.writestr(PREFIX + f"models/item/{name}.json", json.dumps(model))
                pack.writestr(PREFIX + f"textures/item/{name}.png", colored_egg(layers, colors))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("vanilla_1_20_1_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.vanilla_1_20_1_client_jar, args.local_asset_pack)
