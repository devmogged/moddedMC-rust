"""Stage the original legacy spawn egg layers for the Alex's Caves 2.0.2 port.

Original Minecraft artwork stays in the ignored, local asset pack. Colors are
the integer arguments to ACItemRegistry.spawnEgg in the pinned release.
"""

import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile


RELEASE_SHA256 = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"
PREFIX = "assets/alexscaves"
MODEL = "alexscaves:item/moddedmc/legacy_spawn_egg"
COLORS = {
    "teletor": (4406090, 24815),
    "magnetron": (16711722, 2109552),
    "boundroid": (12261657, 16777215),
    "ferrouslime": (2500397, 5461356),
    "notor": (6247273, 13027014),
    "subterranodon": (45490, 16773404),
    "vallumraptor": (2242714, 15656363),
    "grottoceratops": (11287299, 13867854),
    "trilocaris": (7421453, 9117712),
    "tremorsaurus": (5470222, 14656017),
    "relicheirus": (7005433, 5972306),
    "luxtructosaurus": (2035221, 11734019),
    "atlatitan": (11956224, 12565156),
    "nucleeper": (9806245, 65280),
    "radgill": (4403244, 15262720),
    "brainiac": (4084022, 15236254),
    "gammaroach": (5662762, 2763545),
    "raycat": (6815488, 199168),
    "tremorzilla": (5721391, 9240328),
    "lanternfish": (1582392, 15508736),
    "sea_pig": (16753593, 16287346),
    "hullbreaker": (1582392, 7798781),
    "gossamer_worm": (13169151, 9887478),
    "tripodfish": (3429021, 8495567),
    "deep_one": (861511, 689211),
    "deep_one_knight": (4664379, 13946051),
    "deep_one_mage": (9887478, 13762304),
    "mine_guardian": (4211283, 15081480),
    "gloomoth": (6178365, 15455166),
    "underzealot": (2694167, 15891560),
    "watcher": (2694167, 15472896),
    "corrodent": (3480084, 5847859),
    "vesper": (8932906, 10832491),
    "forsaken": (0, 1116425),
    "sweetish_fish": (15274796, 16725581),
    "caniac": (16380159, 16727894),
    "gumbeeper": (16722756, 15186687),
    "candicorn": (15231744, 16772951),
    "gum_worm": (9633753, 16753116),
    "caramel_cube": (13402133, 12085773),
    "gummy_bear": (16729663, 16621726),
    "licowitch": (6820226, 16739543),
    "gingerbread_man": (12277789, 16777215),
}


def stage(release_jar, legacy_client, output, base_pack=None):
    with release_jar.open("rb") as release:
        if hashlib.file_digest(release, "sha256").hexdigest() != RELEASE_SHA256:
            raise ValueError("Expected the original Alex's Caves 2.0.2 JAR")
    catalog = Path(__file__).resolve().parents[1] / "mods/alexscaves/src/mob_catalog_2_0_2.json"
    eggs = {row["egg"]["id"] for row in json.loads(catalog.read_text()) if row.get("egg")}
    expected = {f"alexscaves:spawn_egg_{species}" for species in COLORS}
    if eggs != expected:
        raise ValueError(f"Spawn egg catalog mismatch: {eggs ^ expected}")
    files = {}
    if base_pack is not None:
        with ZipFile(base_pack) as base:
            files.update((name, base.read(name)) for name in base.namelist() if not name.endswith("/"))
    with ZipFile(legacy_client) as java:
        if json.loads(java.read("version.json"))["id"] != "1.20.1":
            raise ValueError("Expected the original Minecraft 1.20.1 client JAR")
        for layer, source in enumerate(("spawn_egg", "spawn_egg_overlay")):
            files[f"{PREFIX}/textures/item/moddedmc/legacy_spawn_egg_{layer}.png"] = java.read(
                f"assets/minecraft/textures/item/{source}.png"
            )
    files[f"{PREFIX}/models/item/moddedmc/legacy_spawn_egg.json"] = json.dumps({
        "parent": "minecraft:item/generated",
        "textures": {f"layer{layer}": f"alexscaves:item/moddedmc/legacy_spawn_egg_{layer}" for layer in (0, 1)},
    })
    for species, colors in COLORS.items():
        files[f"{PREFIX}/moddedmc/item_definitions/spawn_egg_{species}.json"] = json.dumps({
            "model": {"type": "minecraft:model", "model": MODEL,
                      "tints": [{"type": "minecraft:constant", "value": color} for color in colors]},
        })
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
        for name, data in sorted(files.items()):
            pack.writestr(name, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("legacy_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    parser.add_argument("--base-pack", type=Path)
    args = parser.parse_args()
    stage(args.release_jar, args.legacy_client_jar, args.local_asset_pack, args.base_pack)
