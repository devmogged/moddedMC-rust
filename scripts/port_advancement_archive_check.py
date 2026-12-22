"""Compare original and sealed native advancement definitions, not gameplay or client rendering."""

import argparse
import copy
import hashlib
import json
import math
import re
from collections import Counter
from decimal import Decimal
from pathlib import Path
from zipfile import BadZipFile, ZipFile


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
    if not re.fullmatch(r"[a-z0-9_][a-z0-9_.-]*", namespace) or namespace in (".", ".."):
        raise ValueError("supply one resource namespace")
    prefix = f"data/{namespace}/"
    result = {}
    total = 0
    with Path(path).open("rb") as file:
        if hashlib.file_digest(file, "sha256").hexdigest() != digest.lower():
            raise ValueError(f"SHA-256 differs for {path}")
        file.seek(0)
        with ZipFile(file) as archive:
            for info in archive.infolist():
                if not info.filename.startswith(prefix):
                    continue
                family, _, rest = info.filename[len(prefix):].partition("/")
                if family not in ("advancements", "advancement") or not rest.endswith(".json"):
                    continue
                name = rest[:-5]
                if not all(re.fullmatch(r"[a-z0-9_.-]+", p) and p not in (".", "..")
                           for p in name.split("/")):
                    raise ValueError(f"invalid advancement name: {name}")
                if name in result:
                    raise ValueError(f"ambiguous advancement: {name}")
                total += info.file_size
                if (info.file_size > MAX_JSON_BYTES or total > MAX_TOTAL_BYTES
                        or len(result) >= MAX_DEFINITIONS):
                    raise ValueError("advancement archive limit exceeded")
                value = json.loads(archive.read(info), object_pairs_hook=unique_fields,
                                   parse_constant=reject_constant, parse_float=finite_fraction)
                if not isinstance(value, dict) or not isinstance(value.get("criteria"), dict) or not value["criteria"]:
                    raise ValueError(f"missing advancement criteria: {name}")
                if not all(isinstance(c, dict) and isinstance(c.get("trigger"), str)
                           for c in value["criteria"].values()):
                    raise ValueError(f"invalid advancement criterion: {name}")
                result[name] = value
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
    except (OSError, BadZipFile, ValueError) as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(report, sort_keys=True, indent=2))
    raise SystemExit(int(bool(report["different"] or report["missing"] or report["extra"])))
