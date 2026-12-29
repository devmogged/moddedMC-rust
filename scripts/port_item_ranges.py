"""Translate reviewed block-item range selectors without loading release code."""

import json
import struct

from port_classfile import class_members
from port_jar import decode
from port_model_report import valid_id


def binding(rule, release):
    """Only reviewed numeric properties can read a native block's saved amount."""
    if (not isinstance(rule, dict)
            or rule.keys() != {"property", "classes", "key", "capacity_index", "empty"}
            or not valid_id(rule["property"]) or rule["property"].startswith("minecraft:")
            or not isinstance(rule["key"], str) or not 1 <= len(rule["key"].encode()) <= 128
            or type(rule["capacity_index"]) is not int or not 0 <= rule["capacity_index"] < 64
            or type(rule["empty"]) not in (int, float) or not 0 <= rule["empty"] <= 1
            or not isinstance(rule["classes"], dict) or not rule["classes"]):
        raise ValueError("expected a reviewed block entity fraction and source class hashes")
    shadows = class_members(release.hashes).numeric_shadows
    for name, digest in rule["classes"].items():
        if (not name.endswith(".class") or not isinstance(digest, str)
                or release.hashes.get(("class", name)) != digest):
            raise ValueError(f"review changed or missing item property class {name}")
        # A matching base digest cannot prove a version-specific implementation.
        if name.removesuffix(".class") in shadows:
            raise ValueError(f"review version-specific item property class {name}")
    return dict(property="moddedmc:block_entity_fraction", scale=1, key=rule["key"],
                capacity_index=rule["capacity_index"], empty=rule["empty"])


def inspect(key, raw, states):
    """Recover selector order from the actual branch models, independent of JSON key order."""
    if raw is None:
        raise ValueError(f"{key}: missing release item definition")
    source = decode(raw, key)[0]
    model = source.get("model") if isinstance(source, dict) else None
    if (not isinstance(model, dict) or len(source) != 1
            or model.keys() != {"type", "property", "entries", "fallback"}
            or model["type"] != "minecraft:range_dispatch" or not valid_id(model["property"])
            or not isinstance(model["entries"], list) or not 1 <= len(model["entries"]) <= 10
            or len(model["entries"]) + 1 != len(states)):
        raise ValueError(f"{key}: review item range property or branch count")
    by_model = {value: selector for selector, value in states.items()}
    if len(by_model) != len(states):
        raise ValueError(f"{key}: ambiguous item branch models")

    def take(branch):
        if (not isinstance(branch, dict) or branch.keys() != {"model", "type"}
                or branch["type"] != "minecraft:model" or not isinstance(branch["model"], str)
                or branch["model"] not in by_model):
            raise ValueError(f"{key}: review item branch model")
        return by_model.pop(branch["model"])

    order = [take(model["fallback"])]
    previous = 0
    for entry in model["entries"]:
        if not isinstance(entry, dict) or entry.keys() != {"model", "threshold"}:
            raise ValueError(f"{key}: review item branch model")
        order.append(take(entry["model"]))
        threshold = entry["threshold"]
        if type(threshold) not in (float, int) or not 0 < threshold <= 1:
            raise ValueError(f"{key}: invalid fraction threshold")
        # The game decodes thresholds as floats. Distinct JSON numbers can still collide.
        value = struct.unpack(">f", struct.pack(">f", threshold))[0]
        if value <= previous:
            raise ValueError(f"{key}: non-increasing fraction thresholds")
        previous = value
    return model, order


def suggest(spec, release, model, order):
    key, index, empty, classes = spec
    hashes = {}
    for owner in classes:
        path = owner.replace(".", "/") + ".class"
        if ("class", path) not in release.hashes:
            raise ValueError(f"missing item property class {owner}")
        hashes[path] = release.hashes["class", path]
    rule = dict(property=model["property"], key=key, capacity_index=index, empty=empty, classes=hashes)
    binding(rule, release)
    return dict(states=order, item_range=rule)


def definition(key, model, order, keys, rule, native):
    if order != keys or model["property"] != rule["property"]:
        raise ValueError(f"{key}: review item property or branch order")
    return (json.dumps(dict(model=model | native), sort_keys=True, separators=(",", ":")) + "\n").encode()


def path(key):
    namespace, name = key.split(":")
    return f"resources/assets/{namespace}/moddedmc/item_definitions/{name}.json"
