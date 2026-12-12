"""Create legacy spawn egg definitions from locally provided Minecraft layers."""

import json
from zipfile import ZipFile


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
