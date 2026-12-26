"""Create legacy spawn egg definitions from locally provided Minecraft layers."""

import hashlib
import json
import re
from pathlib import Path
from zipfile import ZipFile


def release_colors_with_digest(port, namespace, release):
    """Use the generated palette and return the exact verified archive digest."""
    path = Path(__file__).resolve().parents[1] / "mods" / port / "release-egg-colors.json"
    palette = json.loads(path.read_text(encoding="utf-8"))
    with release.open("rb") as jar:
        digest = hashlib.file_digest(jar, "sha256").hexdigest()
        if digest != palette["sha256"]:
            raise ValueError(f"{port}: jar does not match the generated spawn egg colors")
    result = {}
    for key, colors in palette["colors"].items():
        owner, _, item = key.partition(":")
        if (not re.fullmatch(r"[a-z0-9_./-]+", item) or any(s in ("", ".", "..") for s in item.split("/"))
                or not isinstance(colors, list) or len(colors) != 2
                or any(type(n) is not int or not 0 <= n <= 0xffffff for n in colors)):
            raise ValueError(f"{key}: invalid egg or layer colors")
        if owner == namespace:
            result[item] = colors
    if not result:
        raise ValueError(f"{port}: no colors for {namespace}")
    return result, digest


def release_colors(port, namespace, release):
    """Use the generated palette without requiring Java at pack time."""
    return release_colors_with_digest(port, namespace, release)[0]


def egg_assets(namespace, eggs, client, version):
    """Map item paths to (base, overlay) RGB pairs using the original two layers."""
    prefix = f"assets/{namespace}"
    model = f"{namespace}:item/moddedmc/legacy_spawn_egg"
    files = {}
    with ZipFile(client) as java:
        if json.loads(java.read("version.json"))["id"] != version:
            raise ValueError(f"Expected the original Minecraft {version} client JAR")
        for layer, source in enumerate(("spawn_egg", "spawn_egg_overlay")):
            files[f"{prefix}/textures/item/moddedmc/legacy_spawn_egg_{layer}.png"] = java.read(
                f"assets/minecraft/textures/item/{source}.png"
            )
    files[f"{prefix}/models/item/moddedmc/legacy_spawn_egg.json"] = json.dumps({
        "parent": "minecraft:item/generated",
        "textures": {f"layer{i}": f"{model}_{i}" for i in (0, 1)},
    })
    for item, colors in eggs.items():
        files[f"{prefix}/moddedmc/item_definitions/{item}.json"] = json.dumps({
            "model": {"type": "minecraft:model", "model": model,
                      "tints": [{"type": "minecraft:constant", "value": color} for color in colors]},
        })
    return files
