"""Read pre-substitution model references from an opt-in native server run."""

import re
from fnmatch import fnmatchcase

from port_jar import MAX_ENTRIES, MAX_MEMBER, decode, identifier, safe_path

SIGNS = {"sign", "hanging_sign"}


def valid_id(value):
    if not isinstance(value, str) or len(value) > 1024 or value.count(":") != 1:
        return False
    namespace, path = value.split(":")
    return all(identifier(part) for part in (namespace, *path.split("/")))


class ReportTooLarge(ValueError):
    """A caller may retry with a smaller selection of state IDs."""


def read(path, served_sha256=None):
    if safe_path(path).stat().st_size > MAX_MEMBER:
        raise ReportTooLarge("oversized native model report")
    row = decode(path.read_bytes(), str(path))[0]
    fields = {"version", "pack_sha256", "blocks", "items", "special", "chests", "packaged_only"}
    if isinstance(row, dict) and row.get("version") == 2:
        fields.add("states")
    if (not isinstance(row, dict)
            or set(row) != fields
            or type(row["packaged_only"]) is not bool
            or type(row["version"]) is not int or row["version"] not in (1, 2)
            or not isinstance(row["pack_sha256"], str) or not re.fullmatch("[a-f0-9]{64}", row["pack_sha256"])
            or not isinstance(row["blocks"], dict) or not isinstance(row["items"], dict)
            or not isinstance(row["special"], dict) or not isinstance(row["chests"], dict)):
        raise ValueError("invalid native model report")
    if served_sha256 and served_sha256 != row["pack_sha256"]:
        raise ValueError("native model report belongs to a different server pack")
    blocks, items = row["blocks"], row["items"]
    keys = blocks.keys() | items.keys()
    if (len(keys) > MAX_ENTRIES or not all(map(valid_id, keys))
            or not all(isinstance(group, list) and all(map(valid_id, group)) for group in blocks.values())
            or not all(value == "" or valid_id(value) for value in items.values())
            or not all(key in blocks and isinstance(ids, list) and ids
                       and all(type(i) is int and 0 <= i < 2**32 for i in ids)
                       and len(set(ids)) == len(ids) for key, ids in row["chests"].items())
            or not all(key in blocks and isinstance(kind, str) and identifier(kind)
                       for key, kind in row["special"].items())):
        raise ValueError("invalid native model registration")
    if row["version"] == 2:
        validate_states(row["states"], blocks)
    return row


def selection(path, patterns, served_sha256=None):
    row = read(path, served_sha256)
    keys = row["blocks"].keys() | row["items"].keys()
    if not patterns:
        raise ValueError("select registrations by ID, for example --select 'demo:*'")
    chosen = set()
    for pattern in patterns:
        if not valid_id(pattern.replace("*", "x")) or "*" in pattern.split(":")[0]:
            raise ValueError(f"invalid registration pattern {pattern!r}")
        matched = ({key for key in keys if fnmatchcase(key, pattern)}
                   if "*" in pattern else keys.intersection({pattern}))
        if not matched:
            raise ValueError(f"no native registration matches {pattern!r}")
        chosen.update(matched)
    return row, sorted(chosen)


def validate_states(states, blocks):
    """A state body must be one of this registration's actual model roots."""
    if not isinstance(states, dict) or states.keys() - blocks.keys():
        raise ValueError("invalid native model state owners")
    count = 0
    for key, entries in states.items():
        roots = set(blocks[key])
        seen = set()
        if not isinstance(entries, list) or not entries:
            raise ValueError(f"{key}: missing native model states")
        for pair in entries:
            count += 1
            if count > MAX_ENTRIES:
                raise ReportTooLarge("too many native model states")
            if (not isinstance(pair, list) or len(pair) != 2
                    or not isinstance(pair[0], dict) or not isinstance(pair[1], str)
                    or (pair[1] and pair[1] not in roots)
                    or not all(k and isinstance(v, str) and v for k, v in pair[0].items())):
                raise ValueError(f"{key}: invalid native model state")
            identity = tuple(sorted(pair[0].items()))
            if identity in seen:
                raise ValueError(f"{key}: duplicate native model state")
            seen.add(identity)


def references(row, key, override):
    """Separate the block's state models from the default model in its inventory definition."""
    if (key in row["blocks"] and row["special"].get(key) not in SIGNS
            and not (set(row["blocks"][key]) - {"moddedmc:block/empty"})):
        raise ValueError("no ordinary block model registered")
    item = None if override else row["items"].get(key)
    if item in {"", "moddedmc:block/empty"}:
        raise ValueError("no ordinary item model registered")
    roots = set(row["blocks"].get(key, []))
    if item:
        roots.add(item)
    if "moddedmc:block/placeholder" in roots:
        raise ValueError("placeholder registered as a model")
    return sorted(roots), item


def chest(key, states, read, served, catalog):
    """Trace all three release sprites and the client atlas aliases assigned to each state."""
    namespace, path = key.split(":")
    name = f"assets/{namespace}/moddedmc/chests/{path}.json"
    material = decode(read(name, definition=True), name)[0]
    if not isinstance(material, list) or len(material) != 3 or not all(map(valid_id, material)):
        raise ValueError(f"invalid chest materials in {name}")
    images = []
    for sprite in material:
        ns, texture = sprite.split(":")
        prefix = "entity/chest/" if served else ""
        images.append(f"assets/{ns}/textures/{prefix}{texture}.png")
    if served:
        if not catalog:
            name = "assets/moddedmc/moddedmc/chest_materials.json"
            values = decode(read(name), name)[0]
            if not isinstance(values, dict) or not values:
                raise ValueError("invalid server chest material catalog")
            catalog.update(values)
        if any(catalog.get(str(state)) != material for state in states):
            raise ValueError(f"server substituted chest materials for {key}")
    return material[0], images


def multipart(kind, key, read):
    """Read the source models for each arm or condition, including non-default states."""
    ns, path = key.split(":")
    name = (f"assets/{ns}/blockstates/{path}.json" if kind
            else f"assets/minecraft/blockstates/{path}.json")
    doc = decode(read(name), name)[0]
    parts = doc.get("multipart") if isinstance(doc, dict) else None
    if not isinstance(parts, list) or not 1 <= len(parts) <= 64:
        raise ValueError(f"missing multipart definition in {name}")
    models = set()
    for part in parts:
        apply = part.get("apply") if isinstance(part, dict) else None
        if (not isinstance(apply, dict) or not valid_id(apply.get("model"))
                or type(apply.get("uvlock", False)) is not bool
                or not all(type(apply.get(a, 0)) is int and apply.get(a, 0) in (0, 90, 180, 270)
                           for a in ("x", "y"))
                or apply["model"] in {"moddedmc:block/placeholder", "moddedmc:block/empty"}):
            raise ValueError(f"unsupported multipart model in {name}")
        models.add(apply["model"])
    return sorted(models)


def pane_conditions(key, read):
    """Read the ordered PanePart conditions from the trusted native package or port."""
    namespace, path = key.split(":")
    name = f"assets/{namespace}/blockstates/{path}.json"
    raw = read(name, optional=True, definition=True)
    if raw is None:
        return None
    data = decode(raw, name)[0]
    parts = data.get("multipart") if isinstance(data, dict) else None
    if not isinstance(parts, list) or not 1 <= len(parts) <= 64:
        raise ValueError(f"missing pane conditions in {name}")
    sides = ("north", "east", "south", "west")
    conditions = []
    for part in parts:
        when = part.get("when", {}) if isinstance(part, dict) else None
        if (not isinstance(when, dict) or when.keys() - set(sides)
                or any(type(value) is not bool and value not in ("true", "false") for value in when.values())):
            raise ValueError(f"unsupported pane condition in {name}")
        conditions.append([(sides.index(side), value is True or value == "true")
                           for side, value in when.items()])
    return conditions


def projected(kind, key, read, model_ids):
    """Check the generated display definitions, or the actual stock carrier for a pane."""
    ns, path = key.split(":")
    if kind.endswith("_bars"):
        return multipart(None, f"minecraft:{kind}", read)
    if kind not in {"pane", "multipart", "wall"}:
        raise ValueError(f"unknown projection {kind!r} for {key}")
    if kind == "pane" and path.endswith("_bars"):
        kind = "bars"
    prefix = f"moddedmc/{kind}/{path}"
    variants = [f"{prefix}/{i}" for i in range(16)] if kind in {"bars", "pane"} else [prefix]
    conditions = pane_conditions(key, read) if kind in {"bars", "pane"} else None
    models = set()
    for mask, variant in enumerate(variants):
        name = f"assets/{ns}/items/{variant}.json"
        data = decode(read(name), name)[0]
        model = data.get("model") if isinstance(data, dict) else None
        if not isinstance(model, dict) or model.get("type") != "minecraft:composite":
            raise ValueError(f"missing projected parts in {name}")
        parts = list(model_ids(model))
        if kind in {"pane", "bars"}:
            pattern = re.escape(f"{ns}:{prefix}/part_") + r"[0-9]+"
            if not parts or not all(re.fullmatch(pattern, part) for part in parts):
                raise ValueError(f"invalid pane geometry in {name}")
            if conditions is not None:
                # Native display composites preserve the source part order and
                # select only parts visible for this exact N/E/S/W mask.
                expected = [f"{ns}:{prefix}/part_{i}" for i, flags in enumerate(conditions)
                            if all(bool(mask & (1 << bit)) == connected for bit, connected in flags)]
                # A nested selector may flatten to the same list while hiding a
                # part at render time. The host emits direct model leaves.
                direct = all(child["type"] in {"minecraft:model", "model"}
                             for child in model["models"])
                if not direct or parts != expected:
                    raise ValueError(f"substituted pane parts for mask {mask} in {name}")
        elif kind == "multipart":
            if not parts or parts != [f"{ns}:{prefix}/{i}" for i in range(len(model["models"]))]:
                raise ValueError(f"invalid multipart geometry in {name}")
        models.update(parts)
    if kind == "wall":
        for direction in ("north", "east", "south", "west"):
            for height in ("low", "tall"):
                if f"{ns}:{prefix}_{direction}_{height}" not in models:
                    raise ValueError(f"missing {direction} {height} arm for {key}")
    return sorted(models)
