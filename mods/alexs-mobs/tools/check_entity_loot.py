"""Compare a packaged mod's entity loot against the original Alex's Mobs 1.22.9 JAR."""

import argparse
import hashlib
import json
from decimal import Decimal
from pathlib import Path
from zipfile import ZipFile


RELEASE = "16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c"


def tables(path, directory):
    prefix = f"data/alexsmobs/{directory}/entities/"
    result = {}
    with ZipFile(path) as archive:
        for entry in archive.infolist():
            if entry.filename.startswith(prefix) and entry.filename.endswith(".json"):
                key = entry.filename[len(prefix):-5]
                if key in result:
                    raise ValueError(f"duplicate table: {key}")
                table = json.loads(archive.read(entry), parse_float=Decimal)
                if directory == "loot_tables":
                    table = modern(table)
                if table.pop("type", "minecraft:entity") != "minecraft:entity":
                    raise ValueError(f"incorrect table type: {key}")
                pools = table.pop("pools", [])
                if table:
                    raise ValueError(f"unexpected table fields in {key}: {table}")
                for pool in pools:
                    pool.pop("name", None)  # Forge pool labels have no effect on a roll.
                    for item in pool["entries"]:
                        item.setdefault("weight", 1)
                        item.setdefault("functions", [])
                        # An item starts with one unit. Only a leading unconditional
                        # constant set_count(1) can be omitted without changing the roll.
                        functions = item["functions"]
                        if functions and functions[0] == {"function": "minecraft:set_count", "count": 1}:
                            functions.pop(0)
                result[key] = pools
    return result


def modern(value):
    """Translate the release syntax while retaining pool, condition and function order."""
    if isinstance(value, list):
        return [modern(v) for v in value]
    if not isinstance(value, dict):
        return value
    out = {key: modern(v) for key, v in value.items()}
    for key in ("condition", "function", "type"):
        if key in out and ":" not in out[key]:
            out[key] = "minecraft:" + out[key]
    if out.get("condition") == "minecraft:random_chance_with_looting":
        chance = out.pop("chance")
        step = out.pop("looting_multiplier")
        out.update(condition="minecraft:random_chance_with_enchanted_bonus",
                   enchantment="minecraft:looting", unenchanted_chance=chance,
                   enchanted_chance={"type": "minecraft:linear", "base": chance + step,
                                     "per_level_above_first": step})
    if out.get("function") == "minecraft:looting_enchant":
        out.update(function="minecraft:enchanted_count_increase", enchantment="minecraft:looting")
    if isinstance(out.get("count"), dict):
        count = out["count"]
        if count["min"] == count["max"]:
            out["count"] = count["min"]
        else:
            count["type"] = "minecraft:uniform"
    return out


def check(release, package):
    if hashlib.sha256(release.read_bytes()).hexdigest() != RELEASE:
        raise ValueError("expected Alex's Mobs 1.22.9")
    expected = tables(release, "loot_tables")
    actual = tables(package, "loot_table")
    # Two additional registered species have no release table and must drop nothing.
    expected.update(alligator_snapping_turtle=[], mantis_shrimp=[])
    for name in sorted(expected.keys() | actual.keys()):
        if expected.get(name) != actual.get(name):
            raise ValueError(f"{name}: expected {expected.get(name)}, got {actual.get(name)}")
    print(f"{len(actual)} entity tables matched, {sum(map(len, actual.values()))} pools")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("release", type=Path)
    parser.add_argument("package", type=Path)
    args = parser.parse_args()
    check(args.release, args.package)
