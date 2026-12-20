"""Bind literal spawn selectors to packaged tag definitions, not live biome pools."""

import hashlib
import re

from port_jar import decode, identifier

MODIFIER = re.compile(r"([^/]+)/(forge|neoforge)/biome_modifier/(.+)\.json")
SPAWNER = {"type", "weight", "minCount", "maxCount"}
MAX_TAG_MEMBERS = 256
MAX_REPORT_MEMBERS = 16_384


def resource(name):
    if isinstance(name, str) and len(name) <= 256 and name.count(":") == 1:
        namespace, path = name.split(":")
        return identifier(namespace) and all(map(identifier, path.split("/")))
    return False


def receipt(release, path):
    if path in release.issues or path not in release.data:
        return None
    _, raw = release.data[path]
    try:
        value, normalized = decode(raw, path)
    except ValueError:
        return None
    # The archive scanner uses normalized JSON hashes for comparisons; the
    # receipt itself pins the exact original (including formatting) bytes.
    if normalized == release.hashes.get(("data", path)):
        return value, dict(path=path, sha256=hashlib.sha256(raw).hexdigest())
    return None


def tag_definition(value):
    """Preserve direct declarations, including optional and nested entries."""
    if (not isinstance(value, dict) or not value.keys() <= {"replace", "values"}
            or type(replace := value.get("replace", False)) is not bool
            or not isinstance(values := value.get("values"), list) or len(values) > MAX_TAG_MEMBERS):
        return None
    declared = []
    for entry in values:
        if isinstance(entry, dict):
            if not entry.keys() <= {"id", "required"}:
                return None
            name, required = entry.get("id"), entry.get("required", True)
        else:
            name, required = entry, True
        if (not isinstance(name, str) or not resource(name.removeprefix("#")) or type(required) is not bool):
            return None
        declared.append(dict(id=name, required=required))
    return dict(replace=replace, declared=declared)


def spawners(value, namespace):
    entries = [value] if isinstance(value, dict) else value
    if not isinstance(entries, list) or not 1 <= len(entries) <= 64:
        return None
    result, seen = [], set()
    for entry in entries:
        if not isinstance(entry, dict) or entry.keys() != SPAWNER:
            return None
        mob, weight, low, high = (entry[k] for k in ("type", "weight", "minCount", "maxCount"))
        if (not resource(mob) or not mob.startswith(namespace + ":") or mob in seen
                or not all(type(n) is int for n in (weight, low, high))
                or not 1 <= weight < 2**31 or not 1 <= low <= high <= 1024):
            return None
        seen.add(mob)
        result.append(dict(mob=mob, weight=weight, min_count=low, max_count=high))
    return result


def select(release):
    links = []
    budget = MAX_REPORT_MEMBERS
    for path in sorted(release.data):
        if not (match := MODIFIER.fullmatch(path)) or not (source := receipt(release, path)):
            continue
        namespace, loader, _ = match.groups()
        value, modifier = source
        if (namespace == "minecraft" or not isinstance(value, dict)
                or value.keys() != {"type", "biomes", "spawners"} or value["type"] != loader + ":add_spawns"
                or not isinstance(selector := value["biomes"], str) or not selector.startswith("#")
                or not resource(tag := selector[1:]) or not tag.startswith(namespace + ":")
                or not (rows := spawners(value["spawners"], namespace))):
            continue
        tag_path = f"{namespace}/tags/worldgen/biome/{tag.split(':', 1)[1]}.json"
        definition = receipt(release, tag_path)
        if not definition or (data := tag_definition(definition[0])) is None:
            continue
        budget -= len(rows) + len(data["declared"]) + 1
        if budget < 0:
            return []
        links.append(dict(
            loader=loader, modifier=modifier, selector=selector, tag_definition=definition[1] | data,
            spawners=rows, status="source_only", effective_membership="not_evaluated",
        ))
    return links
