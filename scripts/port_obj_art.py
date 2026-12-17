"""Audit the bounded OBJ display parts converted by the native host."""

import math
import re

from port_jar import decode
from port_model_report import valid_id

MAX_OBJ = 2 << 20
MAX_FACES = 8192
MAX_MATERIALS = 32
EMPTY_ITEM = {"model": {"type": "minecraft:model", "model": "moddedmc:block/empty"}}
ITEM_CONTEXTS = {
    "gui", "ground", "fixed", "head", "firstperson_lefthand", "firstperson_righthand",
    "thirdperson_lefthand", "thirdperson_righthand",
}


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


def item_transforms(model):
    """Normalize authored context vectors without changing rotation, UV or scale."""
    if not isinstance(model, dict):
        raise ValueError("invalid OBJ item model")
    display = model.get("display", {})
    if not isinstance(display, dict) or not display.keys() <= ITEM_CONTEXTS:
        raise ValueError("invalid OBJ item display contexts")
    for transform in display.values():
        if not isinstance(transform, dict) or not transform.keys() <= {"rotation", "translation", "scale"}:
            raise ValueError("invalid OBJ item display transform")
        for key, vector in transform.items():
            limit = {"rotation": 360, "translation": 80, "scale": 4}[key]
            if (not isinstance(vector, list) or len(vector) != 3
                    or any(type(value) not in (int, float) or not -limit <= value <= limit
                           for value in vector)):
                raise ValueError("invalid OBJ item display vector")
    return display


def release_item_materials(model, part, read):
    """Match each native OBJ material to the release MTL's resolved texture alias."""
    obj = asset(part["obj"], "models", ".obj")
    lines = read(obj, stage=False).decode("utf-8").splitlines()
    libraries = [line.split() for line in lines if line.split()[:1] == ["mtllib"]]
    if not libraries:
        return
    if (len(libraries) != 1 or len(libraries[0]) != 2
            or not re.fullmatch(r"[a-z0-9_-]+\.mtl", libraries[0][1])):
        raise ValueError(f"unsupported OBJ material library in {obj}")
    material_file = obj.rsplit("/", 1)[0] + "/" + libraries[0][1]
    maps = {}
    current = None
    for line in read(material_file, stage=False).decode("utf-8").splitlines():
        tokens = line.split()
        if tokens[:1] == ["newmtl"]:
            if len(tokens) != 2 or tokens[1] in maps:
                raise ValueError(f"invalid OBJ material in {material_file}")
            current = tokens[1]
            maps[current] = None
        elif tokens[:1] == ["map_Kd"]:
            if len(tokens) != 2 or current is None or maps[current] is not None:
                raise ValueError(f"invalid OBJ diffuse map in {material_file}")
            maps[current] = tokens[1]

    textures = {}
    seen = set()
    while True:
        current_textures = model.get("textures", {})
        if not isinstance(current_textures, dict):
            raise ValueError("invalid OBJ item texture table")
        for key, value in current_textures.items():
            textures.setdefault(key, value)
        parent = model.get("parent")
        if not isinstance(parent, str) or ":" not in parent or parent.startswith("minecraft:"):
            break
        if not valid_id(parent) or parent in seen or len(seen) >= 16:
            raise ValueError("invalid OBJ item texture inheritance")
        seen.add(parent)
        namespace, path = parent.split(":", 1)
        parent_file = f"assets/{namespace}/models/{path}.json"
        model = decode(read(parent_file, stage=False), parent_file)[0]
        if not isinstance(model, dict):
            raise ValueError(f"invalid OBJ item parent {parent_file}")

    for material, expected in part["textures"].items():
        value = maps.get(material)
        aliases = set()
        while isinstance(value, str) and value.startswith("#"):
            if value in aliases or len(aliases) >= 32:
                raise ValueError(f"circular OBJ item texture alias {value}")
            aliases.add(value)
            value = textures.get(value[1:])
        if isinstance(value, str) and ":" not in value:
            value = "minecraft:" + value
        if not valid_id(value):
            raise ValueError(f"unresolved OBJ item texture for {material} in {material_file}")
        namespace, path = value.split(":", 1)
        if f"{namespace}:textures/{path}.png" != expected:
            raise ValueError(f"release OBJ item texture differs for {material} in {material_file}")


def check_items(namespace, read, visit, served, client, selected=None):
    """An opt-in inventory mesh must resolve to a shared native part and a vanilla fallback."""
    base = f"assets/{namespace}"
    name = f"{base}/moddedmc/item_meshes.json"
    native = read(name, optional=True, definition=True)
    if native is None:
        return 0
    items = decode(native, name)[0]
    if not isinstance(items, dict) or not 1 <= len(items) <= 256:
        raise ValueError(f"invalid item mesh catalog {name}")
    if selected is not None:
        items = {key: value for key, value in items.items() if key == selected}
        if not items:
            return 0
    parts_name = f"{base}/moddedmc/display_parts.json"
    parts = decode(read(parts_name, definition=True), parts_name)[0]
    if not isinstance(parts, dict):
        raise ValueError(f"invalid display parts {parts_name}")
    for item, row in sorted(items.items()):
        if not valid_id(f"{namespace}:{item}") or not isinstance(row, dict) or set(row) != {
                "part", "source", "fallback"}:
            raise ValueError(f"invalid item mesh entry in {name}: {item}")
        key = row["part"]
        if key != item:
            raise ValueError(f"invalid item mesh part in {name}: {item}")
        if row["fallback"] != f"{namespace}:block/moddedmc/mesh_item/{item}":
            raise ValueError(f"item mesh fallback must use the opt-in path in {name}: {item}")
        part = parts.get(key)
        if not isinstance(part, dict) or "obj" not in part:
            raise ValueError(f"unknown OBJ item mesh part in {name}: {key}")
        refs = []
        for field in ("source", "fallback"):
            value = row[field]
            if not valid_id(value) or not value.startswith(namespace + ":"):
                raise ValueError(f"invalid item mesh {field} in {name}: {item}")
            refs.append(f"{base}/models/{value.split(':', 1)[1]}.json")
        source, fallback = refs
        stock = decode(read(fallback, definition=True), fallback)[0]
        transforms = item_transforms(stock)
        if "loader" in stock:
            raise ValueError(f"non-vanilla item mesh fallback {fallback}")
        check(part, namespace, key, read, visit, served, client)
        if served:
            item_name = f"{base}/items/{item}.json"
            expected = {"model": {"type": "minecraft:model", "model": row["fallback"]}}
            if decode(read(item_name), item_name)[0] != expected:
                raise ValueError(f"server substituted OBJ item fallback in {item_name}")
            if item_transforms(decode(read(fallback), fallback)[0]) != transforms:
                raise ValueError(f"server substituted OBJ item transforms in {fallback}")
        else:
            # Upstream loader JSON verifies provenance, but is never staged into a
            # vanilla resource pack. The fallback retains its authored transforms.
            wrapper = f"{base}/models/item/{item}.json"
            reference = decode(read(wrapper, stage=False), wrapper)[0]
            if not isinstance(reference, dict) or reference.get("parent") != row["source"]:
                raise ValueError(f"release item does not reference {source}")
            model = decode(read(source, stage=False), source)[0]
            if (item_transforms(model) != transforms or model.get("model") != part["obj"]
                    or model.get("loader") not in {"forge:obj", "neoforge:obj"} or model.get("flip_v") is not True):
                raise ValueError(f"release OBJ item source or transforms differ in {source}")
            release_item_materials(model, part, read)
        visit(fallback, name)
    return len(items)
