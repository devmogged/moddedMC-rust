#!/usr/bin/env python3
"""Compare released recipe definitions to a sealed native pack, not to a working tree.

A match is a data-format check, not proof a native station executes the recipe.
"""

import argparse
import hashlib
import json
import re
from collections import Counter
from zipfile import ZipFile

from port_crafting import crafting_grid, simple_result
from port_recipe_probe import alternatives


def definitions(archive, namespace):
    """Treat plural source and singular native paths alike; ambiguous IDs cannot pass."""
    result = {}
    for entry in archive.infolist():
        head = f"data/{namespace}/"
        if not entry.filename.startswith(head) or not entry.filename.endswith(".json"):
            continue
        family, sep, tail = entry.filename[len(head) :].partition("/")
        if not sep or family not in ("recipe", "recipes"):
            continue
        key = tail[:-5]
        if key in result:
            raise ValueError(f"duplicate recipe ID {namespace}:{key}")
        if entry.file_size > 2_000_000:
            raise ValueError(f"recipe JSON exceeds 2 MB: {namespace}:{key}")
        result[key] = json.loads(archive.read(entry))
    return result


def meaning(value, direct_types):
    kind = value["type"]
    if kind in direct_types:
        # Treat a custom serializer as opaque. No guess about field defaults or order.
        return "identical-json", json.dumps(
            value, sort_keys=True, separators=(",", ":")
        )
    if kind == "minecraft:crafting_shaped":
        grid = crafting_grid(value)
        top = min(i // 3 for i in grid)
        left = min(i % 3 for i in grid)
        cells = {(i // 3 - top, i % 3 - left): alternatives(v) for i, v in grid.items()}
        return (
            kind,
            cells,
            simple_result(value),
            {
                k: v
                for k, v in value.items()
                if k not in {"type", "pattern", "key", "result"}
            },
        )
    if kind in {
        "minecraft:campfire_cooking",
        "minecraft:smelting",
        "minecraft:smoking",
        "minecraft:blasting",
    }:
        result = value["result"]
        if isinstance(result, str):
            result = {"id": result}
        return (
            kind,
            alternatives(value["ingredient"]),
            simple_result({"result": result}),
            {
                k: v
                for k, v in value.items()
                if k not in {"type", "ingredient", "result"}
            },
        )
    raise ValueError(f"unsupported serializer: {kind}")


def compare(source, package, direct_types=()):
    counts, different, missing, unsupported = Counter(), [], [], {}
    for key, expected in sorted(source.items()):
        if key not in package:
            missing.append(key)
            continue
        try:
            a, b = meaning(expected, direct_types), meaning(package[key], direct_types)
        except (KeyError, TypeError, ValueError) as error:
            unsupported[key] = str(error)
            continue
        if a == b:
            counts[expected["type"]] += 1
        else:
            different.append(key)
    return {
        "matched": dict(counts),
        "missing": missing,
        "different": different,
        "unverified": unsupported,
        "extra_in_package": sorted(package.keys() - source.keys()),
    }


def checked_definitions(path, digest, namespace):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", digest):
        raise ValueError("expected complete SHA-256")
    with open(path, "rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest.lower():
            raise ValueError(f"wrong archive digest: {path}")
        stream.seek(0)
        with ZipFile(stream) as archive:
            return definitions(archive, namespace)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("source")
    ap.add_argument("package")
    ap.add_argument("namespace")
    ap.add_argument("--source-sha256", required=True)
    ap.add_argument("--package-sha256", required=True)
    ap.add_argument(
        "--unchanged-type",
        action="append",
        default=[],
        help="compare the entire JSON of this custom serializer without translation",
    )
    args = ap.parse_args()
    a = checked_definitions(args.source, args.source_sha256, args.namespace)
    b = checked_definitions(args.package, args.package_sha256, args.namespace)
    if not a:
        ap.error("no source recipes in the requested namespace")
    result = compare(a, b, args.unchanged_type)
    print(json.dumps(result, indent=2, sort_keys=True))
    return bool(result["missing"] or result["different"] or result["unverified"])


if __name__ == "__main__":
    raise SystemExit(main())
