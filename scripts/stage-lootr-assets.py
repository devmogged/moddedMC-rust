"""Stage authorized Lootr Fabric artwork without committing it."""

import argparse
import json
import os
from pathlib import Path
import tempfile
from zipfile import ZipFile, ZIP_DEFLATED

PREFIX = "assets/lootr/"
CHESTS = ("normal", "trapped", "copper", "copper_exposed", "copper_weathered", "copper_oxidized")
SPRITES = {
    "chests": [f"entity/chest/{kind}{suffix}" for kind in CHESTS for suffix in ("", "_opened")],
    "shulker_boxes": ["entity/shulker_box/normal", "entity/shulker_box/normal_opened"],
    "decorated_pot": ["entity/pot/normal", "entity/pot/normal_opened"],
    "blocks": [f"block/{prefix}barrel_{face}" for prefix in ("", "opened_")
               for face in ("bottom", "side", "top", "top_open")]
              + ["block/gold_planks", "block/silver_planks", "block/suspicious_sand_open",
                 "block/suspicious_gravel_open"],
    "gui": ["gui/sprites/toast/container_alert", "gui/sprites/toast/decay",
            "gui/sprites/toast/refresh"],
}


def read(source, name):
    matches = [entry for entry in source.infolist() if entry.filename == name]
    if len(matches) != 1 or matches[0].is_dir() or matches[0].file_size > 8 * 1024 * 1024:
        raise ValueError(f"Missing, duplicate or oversized resource: {name}")
    return source.read(matches[0])


def stage(jar, output):
    if jar.resolve() == output.resolve():
        raise ValueError("Output must differ from input")
    files = {}
    with ZipFile(jar) as source:
        metadata = json.loads(read(source, "fabric.mod.json"))
        if (metadata.get("id"), metadata.get("version")) != ("lootr", "1.26.43.126"):
            raise ValueError("Expected Lootr Fabric 1.26.43.126")
        textures = sorted({f"textures/{sprite}.png" for values in SPRITES.values() for sprite in values})
        for texture in textures:
            data = read(source, PREFIX + texture)
            if not data.startswith(b"\x89PNG\r\n\x1a\n"):
                raise ValueError(f"Invalid PNG: {texture}")
            files[PREFIX + texture] = data
        # Vanilla's GUI atlas names sprites without the gui/sprites prefix.
        # Its directory source already includes the three GUI textures.
        files[PREFIX + "moddedmc/local_client_assets.json"] = json.dumps({
            "textures": textures,
            "atlas_sprites": {atlas: values for atlas, values in SPRITES.items()
                              if atlas not in ("gui", "blocks")},
            "translations": ["stat.lootr.looted_stat", "entity.lootr.chest_minecart"] + [
                f"lootr.toast.{kind}.{part}" for kind in ("decay", "refresh")
                for part in ("start", "ongoing", "complete", "message")
            ] + ["lootr.toast.refresh.complete_message"],
        }).encode()
        # Resource-pack models are vanilla-compatible; the upstream item
        # definitions use Lootr's own Java model codecs and cannot be copied.
        # Preserve the released barrel model's textures using a native cube.
        files[PREFIX + "models/block/barrel_release.json"] = json.dumps({
            "parent": "minecraft:block/cube_bottom_top",
            "textures": {"particle": "lootr:block/barrel_top", "top": "lootr:block/barrel_top",
                         "side": "lootr:block/barrel_side", "bottom": "lootr:block/barrel_bottom"},
        }).encode()
        names = {
            "chest": "normal", "trapped_chest": "trapped", "copper_chest": "copper",
            "exposed_copper_chest": "copper_exposed", "weathered_copper_chest": "copper_weathered",
            "oxidized_copper_chest": "copper_oxidized", "shulker_box": "normal",
        }
        for item, texture in names.items():
            kind = "shulker_box" if item == "shulker_box" else "chest"
            files[PREFIX + f"moddedmc/item_definitions/{item}.json"] = json.dumps({
                "model": {"type": "minecraft:special", "base": f"minecraft:item/{item}",
                          "model": {"type": f"minecraft:{kind}", "texture": f"lootr:{texture}"}},
            }).encode()
        for name in source.namelist():
            if name.startswith(PREFIX + "lang/") and name.endswith(".json"):
                locale = name.removeprefix(PREFIX + "lang/").removesuffix(".json")
                if locale and all(c in "abcdefghijklmnopqrstuvwxyz_0123456789" for c in locale):
                    files[name] = read(source, name)
    output.parent.mkdir(parents=True, exist_ok=True)
    fd, temporary = tempfile.mkstemp(dir=output.parent, suffix=".zip")
    os.close(fd)
    try:
        with ZipFile(temporary, "w", ZIP_DEFLATED) as target:
            for name, data in sorted(files.items()):
                target.writestr(name, data)
        os.replace(temporary, output)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)
    print(f"Staged {len(files)} authorized Lootr resources")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--authorized", action="store_true", required=True)
    args = parser.parse_args()
    stage(args.jar, args.output)
