"""Audit the bounded OBJ display parts converted by the native host."""

import math

from port_jar import decode
from port_model_report import valid_id

MAX_OBJ = 2 << 20
MAX_FACES = 8192
MAX_MATERIALS = 32
EMPTY_ITEM = {"model": {"type": "minecraft:model", "model": "moddedmc:block/empty"}}


def asset(value, folder, suffix):
    if not valid_id(value):
        raise ValueError(f"invalid OBJ asset reference {value!r}")
    namespace, path = value.split(":")
    if not path.startswith(folder + "/") or not path.endswith(suffix):
        raise ValueError(f"invalid OBJ {folder} reference {value!r}")
    return f"assets/{namespace}/{path}"


def coordinates(fields, width, bound):
    if len(fields) != width:
        raise ValueError("invalid OBJ coordinates")
    if not all(math.isfinite(number) and abs(number) <= bound for number in map(float, fields)):
        raise ValueError("invalid OBJ coordinate range")


def check_source(raw, materials):
    if len(raw) > MAX_OBJ:
        raise ValueError("display OBJ exceeds host limit")
    counts = {"v": 0, "vt": 0}
    used = set()
    selected = None
    faces = 0
    for line in raw.decode("utf-8").splitlines():
        tokens = line.partition("#")[0].split()
        if not tokens:
            continue
        opcode, *fields = tokens
        if opcode in counts:
            counts[opcode] += 1
            if counts[opcode] > 4 * MAX_FACES:
                raise ValueError("display OBJ exceeds vertex limit")
            coordinates(fields, 3 if opcode == "v" else 2, 256 if opcode == "v" else 63)
        elif opcode == "usemtl":
            if len(fields) != 1 or fields[0] not in materials:
                raise ValueError("undeclared OBJ material")
            selected = fields[0]
        elif opcode == "f":
            faces += 1
            if selected is None or len(fields) not in (3, 4) or faces > MAX_FACES:
                raise ValueError("invalid OBJ face or missing face material")
            for field in fields:
                pair = field.split("/")
                if (len(pair) not in (2, 3) or not pair[0].isascii() or not pair[1].isascii()
                        or not pair[0].isdigit() or not pair[1].isdigit()
                        or not 1 <= int(pair[0]) <= counts["v"] or not 1 <= int(pair[1]) <= counts["vt"]
                        or (len(pair) == 3 and (not pair[2].isascii() or not pair[2].isdigit() or int(pair[2]) == 0))):
                    raise ValueError("invalid OBJ face index")
            used.add(selected)
        elif opcode not in {"vn", "mtllib", "o", "g", "s"}:
            raise ValueError(f"unsupported OBJ statement {opcode!r}")
    if not faces or used != materials.keys():
        raise ValueError("display OBJ has no faces or an unused declared material")


def check_served(raw, textures):
    document = decode(raw, "served OBJ mesh")[0]
    if not isinstance(document, dict) or document.get("version") != 1:
        raise ValueError("invalid served OBJ mesh")
    layers = document.get("layers")
    if not isinstance(layers, list) or not 1 <= len(layers) <= MAX_MATERIALS:
        raise ValueError("invalid served OBJ layers")
    faces, seen = 0, set()
    for layer in layers:
        texture = layer.get("texture") if isinstance(layer, dict) else None
        if not isinstance(texture, str) or texture not in textures or texture in seen:
            raise ValueError("server substituted OBJ texture")
        seen.add(texture)
        quads = layer.get("quads")
        if not isinstance(quads, list) or not quads:
            raise ValueError("invalid served OBJ quads")
        faces += len(quads)
        if faces > MAX_FACES:
            raise ValueError("served OBJ exceeds face limit")
        for quad in quads:
            if not isinstance(quad, list) or len(quad) != 4:
                raise ValueError("invalid served OBJ quad")
            for point in quad:
                if (not isinstance(point, list) or len(point) != 5 or any(
                        type(number) not in (int, float) or not -bound <= number <= bound
                        for number, bound in zip(point, (256, 256, 256, 64, 64)))):
                    raise ValueError("invalid served OBJ vertex")
    if seen != textures:
        raise ValueError("server omitted OBJ texture")


def check(part, namespace, key, read, visit, served, client):
    if not valid_id(f"{namespace}:moddedmc/parts/{key}") or part.keys() != {"obj", "textures"}:
        raise ValueError("invalid OBJ display part")
    source = asset(part["obj"], "models", ".obj")
    materials = part["textures"]
    if (not isinstance(materials, dict) or not 1 <= len(materials) <= MAX_MATERIALS
            or any(not name or len(name) > 128 or len(name.split()) != 1 or "#" in name
                   for name in materials)):
        raise ValueError("invalid OBJ material table")
    if any(not isinstance(value, str) for value in materials.values()):
        raise ValueError("invalid OBJ texture reference")
    textures = {value: asset(value, "textures", ".png") for value in materials.values()}
    base = f"assets/{namespace}"
    if served:
        item_name = f"{base}/items/moddedmc/parts/{key}.json"
        if decode(read(item_name), item_name)[0] != EMPTY_ITEM:
            raise ValueError(f"server substituted OBJ item in {item_name}")
        mesh_name = f"{base}/moddedmc/meshes/moddedmc/parts/{key}.json"
        check_served(read(mesh_name), textures.keys())
    else:
        check_source(read(source), materials)
    for texture in sorted(textures.values()):
        if texture.startswith("assets/minecraft/"):
            if client and texture not in client.names:
                raise ValueError(f"missing stock OBJ texture {texture}")
        else:
            visit(texture, source)
