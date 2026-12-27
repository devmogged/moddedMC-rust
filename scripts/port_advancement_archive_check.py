"""Compare pinned local release/native advancement definitions, not gameplay or rendering.

Reports only selected namespace definition equivalence and trigger counts.
No archive is fetched, extracted or executed. Each actual input SHA-256 must
match before parsing its selected advancement JSON from that same file handle.
"""

import argparse
import copy
import hashlib
import json
import math
import re
import stat
from collections import Counter
from decimal import Decimal, DecimalException
from pathlib import Path
from zipfile import BadZipFile, ZipFile

from port_jar import MAX_ENTRIES, MAX_TOTAL, _release_stamp, identifier, safe_path


MAX_JSON_BYTES = 512 * 1024
MAX_TOTAL_BYTES = 32 * 1024 * 1024
MAX_DEFINITIONS = 16384


def reject_constant(value):
    raise ValueError(f"invalid JSON number: {value}")


def finite_fraction(value):
    number = float(value)
    if not math.isfinite(number):
        return reject_constant(value)
    return Decimal(value)


def unique_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON field: {key}")
        result[key] = value
    return result


def table(path, digest, namespace):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
        raise ValueError("supply a complete SHA-256")
    if not re.fullmatch(r"[a-z0-9_][a-z0-9_.-]*", namespace) or not identifier(namespace):
        raise ValueError("supply one resource namespace")
    prefix = f"data/{namespace}/"
    result = {}
    total = 0
    with safe_path(Path(path)).open("rb") as file:
        stamp = _release_stamp(file)
        if hashlib.file_digest(file, "sha256").hexdigest() != digest.lower():
            raise ValueError(f"SHA-256 differs for {path}")
        if _release_stamp(file) != stamp:
            raise ValueError("advancement archive changed during digest")
        file.seek(0)
        with ZipFile(file) as archive:
            members = archive.infolist()
            if len(members) > MAX_ENTRIES or sum(info.file_size for info in members) > MAX_TOTAL:
                raise ValueError("advancement archive limit exceeded")
            for info in members:
                member = info.orig_filename
                if not member.startswith(prefix):
                    continue
                family, _, rest = member[len(prefix):].partition("/")
                if family not in ("advancements", "advancement"):
                    continue
                if len(member) > 1024 or member != info.filename or "\0" in member or "\\" in member:
                    raise ValueError("invalid advancement member name")
                if info.is_dir() or not rest.endswith(".json"):
                    continue
                name = rest[:-5]
                if not all(identifier(part) for part in name.split("/")):
                    raise ValueError(f"invalid advancement name: {name}")
                if name in result:
                    raise ValueError(f"ambiguous advancement: {name}")
                if info.create_system == 3 and stat.S_IFMT(info.external_attr >> 16) not in (0, stat.S_IFREG):
                    raise ValueError(f"nonregular advancement member: {name}")
                total += info.file_size
                if (info.file_size > MAX_JSON_BYTES or total > MAX_TOTAL_BYTES
                        or len(result) >= MAX_DEFINITIONS):
                    raise ValueError("advancement archive limit exceeded")
                with archive.open(info) as selected:
                    raw = selected.read(MAX_JSON_BYTES + 1)
                if len(raw) != info.file_size or len(raw) > MAX_JSON_BYTES:
                    raise ValueError("advancement member length differs")
                value = json.loads(raw, object_pairs_hook=unique_fields,
                                   parse_constant=reject_constant, parse_float=finite_fraction)
                if not isinstance(value, dict) or not isinstance(value.get("criteria"), dict) or not value["criteria"]:
                    raise ValueError(f"missing advancement criteria: {name}")
                if not all(isinstance(c, dict) and isinstance(c.get("trigger"), str)
                           for c in value["criteria"].values()):
                    raise ValueError(f"invalid advancement criterion: {name}")
                result[name] = value
        if _release_stamp(file) != stamp:
            raise ValueError("advancement archive changed during analysis")
    if not result:
        raise ValueError(f"no advancements in {namespace}")
    return result


def equivalent(source, native):
    # Normalize only the modern icon key and the observed equal-value recipe alias.
    # Any other field (requirements, rewards, display flags, criteria or conditions) matters.
    def canonical(value):
        value = copy.deepcopy(value)
        display = value.get("display")
        icon = display.get("icon") if isinstance(display, dict) else None
        if isinstance(icon, dict) and "item" in icon and "id" not in icon:
            icon["id"] = icon.pop("item")
        for criterion in value["criteria"].values():
            if criterion.get("trigger") != "minecraft:recipe_crafted":
                continue
            conditions = criterion.get("conditions")
            if (isinstance(conditions, dict) and isinstance(conditions.get("recipe_id"), str)
                    and conditions.get("recipe") == conditions["recipe_id"]):
                del conditions["recipe"]
        # Preserve numeric precision and keep JSON booleans distinct from integers.
        def typed(node):
            if isinstance(node, dict):
                return ("object", tuple((k, typed(v)) for k, v in sorted(node.items())))
            if isinstance(node, list):
                return ("array", tuple(typed(v) for v in node))
            return (type(node), node)

        return typed(value)

    return canonical(source) == canonical(native)


def compare(source, native):
    matched = sorted(k for k in source.keys() & native.keys() if equivalent(source[k], native[k]))
    return {
        "matched": len(matched),
        "trigger_counts": dict(sorted(Counter(c["trigger"] for k in matched for c in source[k]["criteria"].values()).items())),
        "different": sorted((source.keys() & native.keys()) - set(matched)),
        "missing": sorted(source.keys() - native.keys()),
        "extra": sorted(native.keys() - source.keys()),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("source", "source-sha256", "package", "package-sha256", "namespace"):
        parser.add_argument(f"--{name}", required=True)
    args = parser.parse_args()
    try:
        report = compare(table(args.source, args.source_sha256, args.namespace),
                         table(args.package, args.package_sha256, args.namespace))
    except (OSError, BadZipFile, ValueError, RuntimeError, DecimalException) as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(report, sort_keys=True, indent=2))
    raise SystemExit(int(bool(report["different"] or report["missing"] or report["extra"])))
