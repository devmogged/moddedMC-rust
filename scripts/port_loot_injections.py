"""Survey local NeoForge add_table definitions and separate listed from unlisted loot."""

import argparse
import hashlib
import json
import re
from pathlib import Path

from port_crafting import item
from port_jar import MAX_MEMBER, Release, decode, safe_path

LIST = "neoforge/loot_modifiers/global_loot_modifiers.json"
MODIFIER = re.compile(r"([a-z0-9_.-]+)/loot_modifiers/(.+)\.json")
FLAG = re.compile(r"[a-z][a-z0-9_]{0,63}")
FUNCTIONS = ("minecraft:set_count", "minecraft:apply_bonus", "minecraft:limit_count", "minecraft:explosion_decay")


def key(value):
    if not isinstance(value, str) or len(value) > 256:
        raise ValueError("expected a bounded loot resource ID")
    return item(value)


def location(value, kind):
    namespace, path = key(value).split(":")
    return f"{namespace}/{kind}/{path}.json"


def object_keys(value, required, optional=()):
    return isinstance(value, dict) and set(required) <= value.keys() <= set(required) | set(optional)


def listed(value):
    if (not object_keys(value, ("replace", "entries")) or value["replace"] is not False
            or not isinstance(value["entries"], list) or len(value["entries"]) > 512):
        raise ValueError("review replacing, oversized or unsupported global modifier list")
    entries = [key(entry) for entry in value["entries"]]
    if len(set(entries)) != len(entries) or LIST in {location(x, "loot_modifiers") for x in entries}:
        raise ValueError("duplicate or self-referential global modifier list")
    return entries


def bounds(value, *, uniform=False):
    expected = ("min", "max", "type") if uniform else ("min", "max")
    if (not object_keys(value, expected) or uniform and value["type"] != "minecraft:uniform"
            or type(value["min"]) is not int or type(value["max"]) is not int
            or not 1 <= value["min"] <= value["max"] <= 64):
        raise ValueError("review nonliteral or unsupported item count range")
    return [value["min"], value["max"]]


def gate(conditions):
    if conditions == []:
        return None
    if (not isinstance(conditions, list) or len(conditions) != 1
            or not object_keys(conditions[0], ("type", "flag")) or conditions[0]["type"] != "zeta:flag"
            or not isinstance(conditions[0]["flag"], str) or not FLAG.fullmatch(conditions[0]["flag"])):
        raise ValueError("review compound or unknown load condition")
    return conditions[0]["flag"]


def tool_guard(conditions):
    if conditions == []:
        return None
    if not isinstance(conditions, list) or len(conditions) != 1:
        raise ValueError("review compound item conditions")
    rule = conditions[0]
    if not object_keys(rule, ("condition", "term")) or rule["condition"] != "minecraft:inverted":
        raise ValueError("expected one inverted tool predicate")
    term = rule["term"]
    if not object_keys(term, ("condition", "predicate")) or term["condition"] != "minecraft:match_tool":
        raise ValueError("expected an exact tool predicate")
    predicate = term["predicate"]
    if not object_keys(predicate, ("predicates",)) or not object_keys(predicate["predicates"], ("minecraft:enchantments",)):
        raise ValueError("review extra tool components or predicate conditions")
    tests = predicate["predicates"]["minecraft:enchantments"]
    if (not isinstance(tests, list) or len(tests) != 1 or not object_keys(tests[0], ("enchantments", "levels"))
            or not object_keys(tests[0]["levels"], ("min",)) or type(tests[0]["levels"]["min"]) is not int
            or not 1 <= tests[0]["levels"]["min"] <= 255):
        raise ValueError("expected one minimum enchantment level")
    return dict(enchantment=key(tests[0]["enchantments"]), min_level=tests[0]["levels"]["min"])


def functions(raw):
    if not isinstance(raw, list) or len(raw) > len(FUNCTIONS):
        raise ValueError("expected a small item quantity chain")
    ops, previous = [], -1
    for row in raw:
        operation = row.get("function") if isinstance(row, dict) else None
        if operation not in FUNCTIONS or FUNCTIONS.index(operation) <= previous:
            raise ValueError("review unknown, repeated or reordered loot functions")
        previous = FUNCTIONS.index(operation)
        if operation == "minecraft:set_count" and object_keys(row, ("function", "count")):
            value = row["count"]
            count = [value, value] if type(value) is int and 1 <= value <= 64 else bounds(value, uniform=True)
            ops.append(dict(op="set_count", range=count))
        elif (operation == "minecraft:apply_bonus" and object_keys(row, ("function", "formula", "enchantment", "parameters"))
              and row["formula"] == "minecraft:uniform_bonus_count"
              and object_keys(row["parameters"], ("bonusMultiplier",))
              and type(row["parameters"]["bonusMultiplier"]) is int
              and 0 <= row["parameters"]["bonusMultiplier"] <= 64):
            ops.append(dict(op="uniform_bonus_count", enchantment=key(row["enchantment"]),
                            multiplier=row["parameters"]["bonusMultiplier"]))
        elif operation == "minecraft:limit_count" and object_keys(row, ("function", "limit")):
            ops.append(dict(op="limit_count", range=bounds(row["limit"])))
        elif operation == "minecraft:explosion_decay" and object_keys(row, ("function",)):
            ops.append(dict(op="explosion_decay"))
        else:
            raise ValueError("review computed or conditional loot function")
    return ops


def rule(read, modifier):
    data = read(location(modifier, "loot_modifiers"))
    if (not object_keys(data, ("type", "table", "conditions")) or data["type"] != "neoforge:add_table"
            or not isinstance(data["conditions"], list) or len(data["conditions"]) != 1):
        raise ValueError("expected add_table with exactly one target")
    condition, = data["conditions"]
    if (not object_keys(condition, ("condition", "loot_table_id"))
            or condition["condition"] != "neoforge:loot_table_id"):
        raise ValueError("review nonliteral or compound target condition")
    target, subtable = key(condition["loot_table_id"]), key(data["table"])
    if target == subtable or modifier.split(":")[0] != subtable.split(":")[0]:
        raise ValueError("expected a separate, release-owned subtable")
    table = read(location(subtable, "loot_table"))
    if (not object_keys(table, ("type", "pools"), ("neoforge:conditions",)) or table["type"] != "minecraft:block"
            or not target.split(":")[1].startswith("blocks/")
            or not isinstance(table["pools"], list) or len(table["pools"]) != 1):
        raise ValueError("review non-block or multi-pool loot")
    pool, = table["pools"]
    if (not object_keys(pool, ("rolls", "entries"), ("functions", "conditions"))
            or type(pool["rolls"]) is not int or pool["rolls"] != 1 or pool.get("conditions", []) != []
            or not isinstance(pool["entries"], list) or len(pool["entries"]) != 1):
        raise ValueError("expected one unconditional roll of a literal item")
    entry, = pool["entries"]
    if (not object_keys(entry, ("type", "name"), ("conditions", "functions")) or entry["type"] != "minecraft:item"
            or entry.get("functions", []) != []):
        raise ValueError("review nonliteral item or entry-specific functions")
    return dict(target=target, subtable=subtable, item=key(entry["name"]),
                rule=dict(flag=gate(table.get("neoforge:conditions", [])),
                          excludes_tool=tool_guard(entry.get("conditions", [])),
                          functions=functions(pool.get("functions", []))))


def scan(jar):
    release = Release(jar, normalize=False)

    def read(name):
        if name in release.issues or name not in release.data:
            raise ValueError(f"missing or unsupported resource {name}")
        return release.data[name][0]

    names = sorted(key(match[1] + ":" + match[2]) for name in release.data
                   if name != LIST and (match := MODIFIER.fullmatch(name)))
    active = listed(read(LIST)) if LIST in release.data else []
    profiles, routes, review = {}, {}, {}
    for name in active:
        try:
            result = rule(read, name)
        except ValueError as error:
            review[name] = str(error)
            continue
        profile = result.pop("rule")
        fingerprint = hashlib.sha256(json.dumps(profile, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
        profiles[fingerprint] = profile
        routes[name] = dict(**result, profile=fingerprint)
    return dict(sha256=release.sha256, listed=active, routes=routes, profiles=profiles,
                unlisted=sorted(set(names) - set(active)), review=review)


def check_native(report, data_dir):
    def read(path):
        source = safe_path(data_dir / path)
        if source.stat().st_size > MAX_MEMBER:
            raise ValueError(f"oversized native loot resource {path}")
        value, _ = decode(source.read_bytes(), source)
        return value

    if listed(read(LIST)) != report["listed"]:
        raise ValueError("review changed native modifier list or order")
    for name, target in report["routes"].items():
        expected = {k: v for k, v in target.items() if k != "profile"}
        expected["rule"] = report["profiles"][target["profile"]]
        found = rule(read, name)
        if found != expected:
            raise ValueError(f"{name}: review changed native modifier target, gate or rolls")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", type=Path, help="compare a reviewed source receipt")
    parser.add_argument("--native-data", type=Path, help="verify the proven shapes in a local native data tree")
    args = parser.parse_args()
    try:
        report = scan(args.jar)
        if args.check:
            expected, _ = decode(safe_path(args.check).read_bytes(), args.check)
            if (not report["routes"]
                    or json.dumps(report, sort_keys=True) != json.dumps(expected, sort_keys=True)):
                raise ValueError("review changed static loot-injection receipt")
        if args.native_data:
            if not report["routes"]:
                raise ValueError("no proven injection to compare")
            check_native(report, safe_path(args.native_data, directory=True))
        if args.check or args.native_data:
            print(f"{len(report['routes'])} declared injections verified; {len(report['unlisted'])} unlisted; "
                  f"{len(report['review'])} reviewed but not lowered")
        else:
            print(json.dumps(report, indent=2))
    except (ValueError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
