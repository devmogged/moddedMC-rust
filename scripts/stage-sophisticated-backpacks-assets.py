"""Stage the authorized original Sophisticated Backpacks release for pack-mod."""

import argparse
import copy
from hashlib import file_digest
import json
from pathlib import Path
import re
from zipfile import ZIP_DEFLATED, ZipFile


PREFIX = "assets/sophisticatedbackpacks/"
DATA = "data/sophisticatedbackpacks/registry/"
SHA256 = "5038ab1218abf240fe9ee8ec8bc173dfa51764cc620bf6a49bfddcd8e6927422"
PREVIEW_SHA256 = "eea39fac54d5b07b2f9c957e9ad7462717a9a9cf6225f0ac08131e797fc0353d"
PREVIEW_ITEM = "sleeping_bag_preview"
PREVIEW_MODEL = "sophisticatedbackpacks:item/" + PREVIEW_ITEM
PREVIEW_TEXTURE = PREFIX + "textures/block/sleeping_bag.png"
PREVIEW_COLOR = 0xff6f8598 - (1 << 32)  # opaque upstream default, signed ARGB
TIERS = ("backpack", "copper_backpack", "iron_backpack", "gold_backpack",
         "diamond_backpack", "netherite_backpack")
PARTS = ("base", "front_pouch", "left_pouch", "right_pouch", "straps")


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def verify_release(jar, expected, version):
    with jar.open("rb") as stream:
        if file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"Expected Sophisticated Backpacks {version}")


def stage_preview(jar):
    # Read only the exact preview definition and its two asset dependencies.
    # Do not copy a newer release's unrelated registries, models, or upgrade assets.
    verify_release(jar, PREVIEW_SHA256, "26.3-3.26.26.2276 for the sleeping bag preview")
    original = PREFIX + f"items/{PREVIEW_ITEM}.json"
    model = PREFIX + f"models/item/{PREVIEW_ITEM}.json"
    with ZipFile(jar) as source:
        item, geometry, texture = (source.read(path) for path in (original, model, PREVIEW_TEXTURE))
    definition = json.loads(item)
    expected = {"type": "minecraft:model", "model": PREVIEW_MODEL,
                "tints": [{"type": "sophisticatedbackpacks:sleeping_bag"}]}
    if definition.get("model") != expected:
        raise ValueError("Unexpected sleeping bag preview model")
    definition["model"]["tints"] = [
        {"type": "minecraft:custom_model_data", "index": 0, "default": PREVIEW_COLOR},
    ]
    return {
        model: geometry,
        PREVIEW_TEXTURE: texture,
        PREFIX + f"moddedmc/item_definitions/{PREVIEW_ITEM}.json": encode(definition),
    }


def stage(jar, output, preview_jar=None):
    sources = (jar,) if preview_jar is None else (jar, preview_jar)
    if any(source.resolve() == output.resolve() for source in sources):
        raise ValueError("Output must differ from source JAR")
    verify_release(jar, SHA256, "26.3-3.26.23.2266")
    files = {}
    with ZipFile(jar) as source:
        for info in source.infolist():
            name = info.filename
            if info.is_dir() or not (name.startswith(PREFIX) or name.startswith(DATA)):
                continue
            if (not re.fullmatch(r"(?:assets|data)/[a-z0-9_.-]+(?:/[a-z0-9_.-]+)+", name)
                    or any(part in (".", "..") for part in name.split("/"))
                    or name in files or info.file_size > 8 * 1024 * 1024):
                raise ValueError(f"Invalid release resource: {name}")
            files[name] = source.read(info)

    def model(name):
        return json.loads(files[PREFIX + "models/block/" + name + ".json"])

    parts = [model("backpack_" + part) for part in PARTS]
    geometry = [element for part in parts for element in part["elements"]]
    base = model("backpack")
    transforms = {key: value for key, value in base["display"].items() if ":" not in key}
    for tier in TIERS:
        metal = tier.removesuffix("_backpack") if tier != "backpack" else "leather"
        textures = copy.deepcopy(parts[0]["textures"])
        textures["clips"] = "sophisticatedbackpacks:block/" + metal + "_clips"
        path = "block/moddedmc/" + tier
        files[PREFIX + "models/" + path + ".json"] = encode({
            "textures": textures, "elements": geometry, "display": transforms,
        })
        release_item = json.loads(files[PREFIX + "items/" + tier + ".json"])
        tints = [
            {"type": "minecraft:custom_model_data", "index": index,
             "default": tint["default"]}
            for index, tint in enumerate(release_item["model"]["tints"])
        ]
        files[PREFIX + "moddedmc/item_definitions/" + tier + ".json"] = encode({
            "model": {"type": "minecraft:model",
                      "model": "sophisticatedbackpacks:" + path, "tints": tints},
        })

    # The Java-specific backpack item loader is replaced above with an equivalent
    # vanilla cuboid model. Other release item definitions already use vanilla.
    for name, raw in list(files.items()):
        if not name.startswith(PREFIX + "items/") or not name.endswith(".json"):
            continue
        item = name.removeprefix(PREFIX + "items/").removesuffix(".json")
        if item in TIERS:
            continue
        value = json.loads(raw)
        if value.get("model", {}).get("type") != "minecraft:model":
            raise ValueError(f"Unsupported release item model: {item}")
        files[PREFIX + "moddedmc/item_definitions/" + item + ".json"] = raw
    if preview_jar is not None:
        preview = stage_preview(preview_jar)
        if preview.keys() & files.keys():
            raise ValueError("Sleeping bag preview collides with existing asset")
        files.update(preview)
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "w", ZIP_DEFLATED) as archive:
        for name, data in sorted(files.items()):
            archive.writestr(name, data)
    return len(files)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sleeping-preview-jar", type=Path)
    args = parser.parse_args()
    print(f"Staged {stage(args.jar, args.output, args.sleeping_preview_jar)} release resources")
