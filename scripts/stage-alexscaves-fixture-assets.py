"""Stage local Alex's Caves sign textures and multipart fixture models."""

import argparse
from copy import deepcopy
from functools import lru_cache
import hashlib
from itertools import product
import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

RELEASE_SHA256 = "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0"
FIXTURES = {
    "pewen_fence": ("north", "east", "south", "west"),
    "thornwood_fence": ("north", "east", "south", "west"),
    "candy_cane_pole": ("north", "east", "south", "west"),
    "stripped_candy_cane_pole": ("north", "east", "south", "west"),
    "metal_rebar": ("connect_x", "connect_y", "connect_z"),
    "rusty_rebar": ("connect_x", "connect_y", "connect_z"),
    "depth_glass": ("down", "up", "north", "south", "west", "east"),
}
DIRECTIONS = {
    "down": (0, -1, 0),
    "up": (0, 1, 0),
    "north": (0, 0, -1),
    "south": (0, 0, 1),
    "west": (-1, 0, 0),
    "east": (1, 0, 0),
}
UV_AXES = {
    "down": ("east", "north"),
    "up": ("east", "south"),
    "north": ("west", "down"),
    "south": ("east", "down"),
    "west": ("south", "down"),
    "east": ("north", "down"),
}


def resource_id(name):
    parts = name.split(":", 1)
    return parts if len(parts) == 2 else ("minecraft", name)


def matches(conditions, state):
    return all(
        any(matches(branch, state) for branch in value) if key == "OR"
        else state[key] == (value is True or value == "true")
        for key, value in conditions.items()
    )


def rotated(point, turns_x, turns_y, origin=8):
    x, y, z = point
    for _ in range(turns_x):
        y, z = z, 2 * origin - y
    for _ in range(turns_y):
        x, z = 2 * origin - z, x
    return x, y, z


def rotated_face(face, turns_x, turns_y):
    normal = rotated(DIRECTIONS[face], turns_x, turns_y, origin=0)
    return next(name for name, vector in DIRECTIONS.items() if vector == normal)


def resolve_texture(textures, name):
    for _ in range(len(textures) + 1):
        if not name.startswith("#"):
            return ":".join(resource_id(name))
        name = textures[name[1:]]
    raise ValueError("Cyclic model texture reference")


def oriented_element(element, textures, x, y, uvlock):
    result = deepcopy(element)
    points = [rotated(point, x, y) for point in product(*zip(element["from"], element["to"]))]
    result["from"] = [min(axis) for axis in zip(*points)]
    result["to"] = [max(axis) for axis in zip(*points)]
    rotation = result.pop("rotation", None)
    if rotation and rotation["angle"] != 0:
        raise ValueError("Unexpected element rotation in a fixture model")
    result["faces"] = {}
    for face, value in element["faces"].items():
        direction = rotated_face(face, x, y)
        definition = {**value, "texture": resolve_texture(textures, value["texture"])}
        if "cullface" in definition:
            definition["cullface"] = rotated_face(definition["cullface"], x, y)
        if not uvlock and "uv" in definition:
            old_u = rotated_face(UV_AXES[face][0], x, y)
            u, v = UV_AXES[direction]
            reversed_u = tuple(-step for step in DIRECTIONS[u])
            reversed_v = tuple(-step for step in DIRECTIONS[v])
            axes = [DIRECTIONS[u], DIRECTIONS[v], reversed_u, reversed_v]
            rotation = definition.get("rotation", 0) + 90 * axes.index(DIRECTIONS[old_u])
            definition["rotation"] = rotation % 360
        result["faces"][direction] = definition
    return result


def bind_sprites(model, jar, files):
    # Source parts can use the same slot name for different sprites. Bind by
    # resolved resource ID after combining them so the pack sees every dependency.
    slots = {model["textures"]["particle"]: "particle"}
    for element in model["elements"]:
        for face in element["faces"].values():
            slot = slots.setdefault(face["texture"], f"face{len(slots)}")
            face["texture"] = f"#{slot}"
    for sprite, slot in slots.items():
        model["textures"][slot] = sprite
        namespace, path = resource_id(sprite)
        if namespace == "alexscaves":
            key = f"assets/{namespace}/textures/{path}.png"
            if key not in files:
                files[key] = jar.read(key)


def stage(source, client, output, base_pack):
    with source.open("rb") as release:
        if hashlib.file_digest(release, "sha256").hexdigest() != RELEASE_SHA256:
            raise ValueError("Expected the original Alex's Caves 2.0.2 JAR")
    output.parent.mkdir(parents=True, exist_ok=True)
    with ZipFile(source) as jar, ZipFile(client) as java:
        version = json.loads(java.read("version.json"))
        if version["id"] != "26.3":
            raise ValueError("Expected a Minecraft 26.3 client JAR")

        @lru_cache
        def model(model_id):
            namespace, path = resource_id(model_id)
            if namespace == "minecraft" and path == "block/block":
                return {}, []
            archive = java if namespace == "minecraft" else jar
            definition = json.loads(archive.read(f"assets/{namespace}/models/{path}.json"))
            textures, elements = model(definition.get("parent", "minecraft:block/block"))
            return {**textures, **definition.get("textures", {})}, definition.get("elements", elements)

        files = {}
        if base_pack is not None:
            with ZipFile(base_pack) as base:
                files.update((name, base.read(name)) for name in base.namelist() if not name.endswith("/"))
        for path, keys in FIXTURES.items():
            multipart = json.loads(jar.read(f"assets/alexscaves/blockstates/{path}.json"))["multipart"]
            for mask in range(1 << len(keys)):
                state = {key: bool(mask & (1 << bit)) for bit, key in enumerate(keys)}
                combined = {"parent": "minecraft:block/block", "textures": {}, "elements": []}
                for part in multipart:
                    if not matches(part.get("when", {}), state):
                        continue
                    apply = part["apply"]
                    textures, elements = model(apply["model"])
                    particle = textures.get("particle", next(iter(textures.values())))
                    combined["textures"].setdefault("particle", resolve_texture(textures, particle))
                    combined["elements"].extend(
                        oriented_element(element, textures, apply.get("x", 0) // 90, apply.get("y", 0) // 90, apply.get("uvlock", False))
                        for element in elements
                    )
                if not combined["elements"]:
                    raise ValueError(f"{path} has no model for connections {mask:x}")
                bind_sprites(combined, jar, files)
                files[f"assets/alexscaves/models/block/moddedmc/connected/{path}_{mask:x}.json"] = json.dumps(combined)
        for wood in ("pewen", "thornwood"):
            for local, original in (("standing", ""), ("hanging", "hanging/")):
                files[f"assets/alexscaves/textures/block/sign/{local}/{wood}.png"] = jar.read(
                    f"assets/alexscaves/textures/entity/signs/{original}{wood}.png"
                )
            for path in (f"entity/signs/{wood}", f"gui/hanging_signs/{wood}"):
                key = f"assets/alexscaves/textures/{path}.png"
                files[key] = jar.read(key)
    with ZipFile(output, "x", compression=ZIP_DEFLATED) as pack:
        for name, data in sorted(files.items()):
            pack.writestr(name, data)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release_jar", type=Path)
    parser.add_argument("java_client_jar", type=Path)
    parser.add_argument("local_asset_pack", type=Path)
    parser.add_argument("--base-pack", type=Path, help="Include an existing local equipment asset ZIP")
    args = parser.parse_args()
    stage(args.release_jar, args.java_client_jar, args.local_asset_pack, args.base_pack)
