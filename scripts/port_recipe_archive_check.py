#!/usr/bin/env python3
"""Check source-recipe coverage against a pinned local native package.

Only existing reviewed shaped/shapeless/cooking conversions and explicitly identical
serializer JSON are compared. Extra package recipes are reported separately;
this is source coverage, not an exact whole-set claim or station execution.
No archive is fetched, extracted or executed.
"""

import argparse
import hashlib
import json
import re
import stat
from collections import Counter
from decimal import DecimalException
from pathlib import Path
from zipfile import BadZipFile, ZipFile

from port_advancement_archive_check import finite_fraction, reject_constant, unique_fields
from port_crafting import crafting_grid, simple_result
from port_jar import MAX_ENTRIES, MAX_TOTAL, _release_stamp, identifier, safe_path
from port_recipe_probe import alternatives


MAX_RECIPE_JSON_BYTES = 2_000_000


def definitions(archive, namespace):
    """Read selected plural/singular recipe paths; ambiguous IDs cannot pass."""
    if not identifier(namespace):
        raise ValueError("expected one recipe namespace")
    members = archive.infolist()
    if len(members) > MAX_ENTRIES or sum(entry.file_size for entry in members) > MAX_TOTAL:
        raise ValueError("recipe archive limit exceeded")
    result = {}
    head = f"data/{namespace}/"
    for entry in members:
        name = entry.orig_filename
        if not name.startswith(head):
            continue
        family, sep, tail = name[len(head) :].partition("/")
        if not sep or family not in ("recipe", "recipes"):
            continue
        if len(name) > 1024 or name != entry.filename or "\0" in name or "\\" in name:
            raise ValueError("invalid recipe member name")
        if entry.is_dir() or not tail.endswith(".json"):
            continue
        key = tail[:-5]
        if not all(identifier(part) for part in key.split("/")):
            raise ValueError(f"invalid recipe ID {namespace}:{key}")
        if key in result:
            raise ValueError(f"duplicate recipe ID {namespace}:{key}")
        if entry.create_system == 3 and stat.S_IFMT(entry.external_attr >> 16) not in (0, stat.S_IFREG):
            raise ValueError(f"nonregular recipe member: {namespace}:{key}")
        if entry.file_size > MAX_RECIPE_JSON_BYTES:
            raise ValueError(f"recipe JSON exceeds 2 MB: {namespace}:{key}")
        with archive.open(entry) as selected:
            raw = selected.read(MAX_RECIPE_JSON_BYTES + 1)
        if len(raw) != entry.file_size or len(raw) > MAX_RECIPE_JSON_BYTES:
            raise ValueError("recipe member length differs")
        result[key] = json.loads(raw, object_pairs_hook=unique_fields,
                                 parse_constant=reject_constant, parse_float=finite_fraction)
    return result


def typed(value):
    # Only the explicit recipe-format conversions below may erase a
    # representation difference. Keep other fields type- and precision-exact.
    if isinstance(value, dict):
        return ("object", tuple((k, typed(v)) for k, v in sorted(value.items())))
    if isinstance(value, list):
        return ("array", tuple(typed(v) for v in value))
    return (type(value), value)


def meaning(value, direct_types):
    kind = value["type"]
    if kind in direct_types:
        # Treat a custom serializer as opaque. No guess about field defaults or order.
        return "identical-json", typed(value)
    if kind == "minecraft:crafting_shaped":
        grid = crafting_grid(value)
        top = min(i // 3 for i in grid)
        left = min(i % 3 for i in grid)
        cells = {(i // 3 - top, i % 3 - left): alternatives(v) for i, v in grid.items()}
        return (
            kind,
            cells,
            simple_result(value),
            typed({
                k: v
                for k, v in value.items()
                if k not in {"type", "pattern", "key", "result"}
            }),
        )
    if kind == "minecraft:crafting_shapeless":
        # The recipe has no cell order, but repeated ingredient entries each
        # require a separate stack. Keep a multiset of complete item/tag
        # alternatives, not a set or a flattened union across entries.
        cells = tuple(sorted(alternatives(v) for v in crafting_grid(value).values()))
        return (
            kind,
            cells,
            simple_result(value),
            typed({
                k: v
                for k, v in value.items()
                if k not in {"type", "ingredients", "result"}
            }),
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
            typed({
                k: v
                for k, v in value.items()
                if k not in {"type", "ingredient", "result"}
            }),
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
    with safe_path(Path(path)).open("rb") as stream:
        stamp = _release_stamp(stream)
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest.lower():
            raise ValueError(f"wrong archive digest: {path}")
        if _release_stamp(stream) != stamp:
            raise ValueError("recipe archive changed during digest")
        stream.seek(0)
        with ZipFile(stream) as archive:
            result = definitions(archive, namespace)
        if _release_stamp(stream) != stamp:
            raise ValueError("recipe archive changed during analysis")
        return result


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
    try:
        a = checked_definitions(args.source, args.source_sha256, args.namespace)
        b = checked_definitions(args.package, args.package_sha256, args.namespace)
        if not a:
            ap.error("no source recipes in the requested namespace")
        result = compare(a, b, args.unchanged_type)
    except (OSError, BadZipFile, ValueError, RuntimeError, DecimalException) as error:
        ap.error(str(error))
    print(json.dumps(result, indent=2, sort_keys=True))
    # Source coverage deliberately allows separately reported package extras.
    return bool(result["missing"] or result["different"] or result["unverified"])


if __name__ == "__main__":
    raise SystemExit(main())
