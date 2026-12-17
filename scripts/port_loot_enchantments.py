"""Migrate reviewed Fabric 1.20.1 ore predicates on already staged block loot.

This is deliberately opt-in, not part of the default JAR import. The scope is
one conditional item followed by its unconditional alternative. Unknown
predicates, nested functions, edited files and mixed schemas stop the batch.
"""

import argparse
import copy
import json
import zipfile
from pathlib import Path

import port_jar
from port_crafting import item


def fields(value, keys):
    if not isinstance(value, dict) or value.keys() != keys:
        raise ValueError(f"expected exactly {sorted(keys)}")
    return value


def only(values):
    if not isinstance(values, list) or len(values) != 1:
        raise ValueError("expected exactly one entry")
    return values[0]


def convert(table):
    """Preserve the original event, item order, fallback functions and level range."""
    result = copy.deepcopy(table)
    if fields(result, {"type", "pools"})["type"] != "minecraft:block":
        raise ValueError("expected a block table")
    pool = fields(only(result["pools"]), {"rolls", "bonus_rolls", "entries"})
    if any(type(pool[k]) is not int or pool[k] != v for k, v in (("rolls", 1), ("bonus_rolls", 0))):
        raise ValueError("expected one roll and no bonus rolls")
    entry = fields(only(pool["entries"]), {"type", "children"})
    children = entry["children"]
    if entry["type"] != "minecraft:alternatives" or not isinstance(children, list) or len(children) != 2:
        raise ValueError("expected two alternatives")
    first = fields(children[0], {"type", "name", "conditions"})
    fallback = fields(children[1], {"type", "name", "functions"})
    for child in (first, fallback):
        if child["type"] != "minecraft:item":
            raise ValueError("expected a literal item")
        item(child["name"])
    functions = fallback["functions"]
    if not isinstance(functions, list) or len(functions) != 2:
        raise ValueError("expected ore bonus followed by explosion decay")
    bonus = fields(functions[0], {"function", "enchantment", "formula"})
    if (bonus["function"] != "minecraft:apply_bonus" or bonus["formula"] != "minecraft:ore_drops"
            or functions[1] != {"function": "minecraft:explosion_decay"}):
        raise ValueError("unsupported ore drop function")
    item(bonus["enchantment"])
    condition = fields(only(first["conditions"]), {"condition", "predicate"})
    if condition["condition"] != "minecraft:match_tool":
        raise ValueError("expected match_tool")
    predicate = fields(condition["predicate"], {"enchantments"})
    req = fields(only(predicate["enchantments"]), {"enchantment", "levels"})
    levels = req["levels"]
    if (not isinstance(levels, dict) or not levels or levels.keys() - {"min", "max"}
            or any(type(n) is not int or not 1 <= n <= 255 for n in levels.values())
            or levels.get("min", 1) > levels.get("max", 255)):
        raise ValueError("unsupported enchantment range")
    modern = {"enchantments": item(req["enchantment"]), "levels": levels}
    condition["predicate"] = {"predicates": {"minecraft:enchantments": [modern]}}
    return result


def prepare(jar, port, paths):
    if not paths or len(paths) != len(set(paths)):
        raise ValueError("select distinct, exact block loot paths")
    if not port_jar.safe_path(port / "Cargo.toml").is_file():
        raise ValueError("expected an existing Rust port")
    release = port_jar.Release(jar, normalize=False)
    with zipfile.ZipFile(jar) as archive:
        if "fabric.mod.json" not in archive.namelist():
            raise ValueError("expected Fabric metadata")
        metadata = port_jar.decode(archive.read("fabric.mod.json"), "fabric.mod.json")[0]
        if (not isinstance(metadata, dict) or type(metadata.get("schemaVersion")) is not int
                or metadata["schemaVersion"] != 1 or not isinstance(metadata.get("depends"), dict)
                or metadata["depends"].get("minecraft") != "1.20.1"):
            raise ValueError("expected an exact Fabric Minecraft 1.20.1 dependency")
    for path in paths:
        if (port_jar.canonical(path) != path or path.split("/")[1:3] != ["loot_table", "blocks"]
                or not path.endswith(".json") or path not in release.data or path in release.issues):
            raise ValueError(f"expected unambiguous block loot: {path}")
        target = convert(release.data[path][0])
        raw = (json.dumps(target, indent=2, ensure_ascii=False) + "\n").encode()
        release.data[path] = (target, raw)
        release.converted[path] = port_jar.decode(raw, path)[1]
    pending = {}
    for row, local in port_jar.plan(release, None, port, paths, set()):
        if not local or row["status"] not in {"update", "match"}:
            raise ValueError(f"{row['path']}: expected an exact staged source or conversion ({row['status']})")
        if row["status"] == "update":
            pending[local] = release.data[row["path"]][1]
    return pending


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, required=True)
    parser.add_argument("--select", action="append", required=True, help="exact canonical data path, repeatable")
    actions = parser.add_mutually_exclusive_group(required=True)
    actions.add_argument("--check", action="store_true")
    actions.add_argument("--write", action="store_true")
    args = parser.parse_args(argv)
    try:
        changes = prepare(args.jar, args.port, args.select)
        if args.write:
            port_jar.write_files(changes)
        print(f"{len(args.select)} selected; {len(changes)} {'updated' if args.write else 'pending'}")
        return int(args.check and bool(changes))
    except (ValueError, OSError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
