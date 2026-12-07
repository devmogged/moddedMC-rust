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
TIERS = ("backpack", "copper_backpack", "iron_backpack", "gold_backpack",
         "diamond_backpack", "netherite_backpack")
PARTS = ("base", "front_pouch", "left_pouch", "right_pouch", "straps")


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def stage(jar, output):
    if jar.resolve() == output.resolve():
        raise ValueError("Output must differ from source JAR")
    with jar.open("rb") as stream:
        if file_digest(stream, "sha256").hexdigest() != SHA256:
            raise ValueError("Expected Sophisticated Backpacks 26.3-3.26.23.2266")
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
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(output, "w", ZIP_DEFLATED) as archive:
        for name, data in sorted(files.items()):
            archive.writestr(name, data)
    return len(files)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    print(f"Staged {stage(args.jar, args.output)} release resources")
