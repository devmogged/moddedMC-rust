"""Read local additive loot definitions or generate native component transfers for released block self-drops."""

import argparse
import hashlib
import json
import re
import zipfile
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


def selected_components(table, block, fields, native_functions):
    """Select after the pool rolls: only one literal same-block item, no alternatives or
    conditional component copy. Other reviewed functions stay with their native owners."""
    if not object_keys(table, ("type", "pools"), ("random_sequence", "functions")) or table["type"] != "minecraft:block":
        raise ValueError("review non-block, conditional, or unsupported loot table")
    pools = table["pools"]
    if not isinstance(pools, list) or len(pools) != 1:
        raise ValueError("review multiple or missing loot pools")
    pool = pools[0]
    if not object_keys(pool, ("rolls", "entries"), ("name", "bonus_rolls", "conditions", "functions", "modifier")):
        raise ValueError("review conditional or unsupported loot pool")
    rolls = pool["rolls"]
    one = type(rolls) in (float, int) and rolls == 1
    if (not one and not (isinstance(rolls, dict) and object_keys(rolls, ("type", "min", "max"))
            and rolls["type"] == "minecraft:uniform" and type(rolls["min"]) is int
            and type(rolls["max"]) is int and rolls["min"] == rolls["max"] == 1)):
        raise ValueError("review non-unit block roll")
    if (type(pool.get("bonus_rolls", 0)) not in (float, int) or pool.get("bonus_rolls", 0) != 0
            or pool.get("conditions", []) not in ([], [{"condition": "minecraft:survives_explosion"}])):
        raise ValueError("review pool conditions or bonus rolls")
    entries = pool["entries"]
    if not isinstance(entries, list) or len(entries) != 1 or not object_keys(entries[0], ("type", "name"), ("functions",)):
        raise ValueError("review ambiguous or conditional output")
    entry = entries[0]
    if entry["type"] != "minecraft:item" or key(entry["name"]) != block:
        raise ValueError("expected this block's own item")
    found = set()
    for container, slot, discriminator in ((entry, "functions", "function"), (pool, "functions", "function"),
                                           (pool, "modifier", "type"), (table, "functions", "function")):
        if not isinstance(container.get(slot, []), list):
            raise ValueError("review malformed loot function list")
        for op in container.get(slot, []):
            if not isinstance(op, dict) or discriminator not in op:
                raise ValueError("review unknown loot function dialect")
            tag = op[discriminator]
            if tag == "minecraft:copy_name" and op == {discriminator: tag, "source": "block_entity"}:
                components = ["minecraft:custom_name"]
            elif (tag == "minecraft:copy_components" and object_keys(op, (discriminator, "source", "include"))
                  and op["source"] == "block_entity" and isinstance(op["include"], list) and op["include"]):
                components = [key(c) for c in op["include"]]
            elif op in native_functions:
                continue
            else:
                raise ValueError("review conditional, unknown or non-block component copy")
            for component in components:
                if component not in fields:
                    if op in native_functions:
                        continue
                    raise ValueError(f"no native owner for {component}")
                if component in found:
                    raise ValueError(f"duplicate component copy for {component}")
                found.add(component)
    if found != set(fields):
        raise ValueError("release does not select the requested fields")


def block_projection(jar, rules):
    """Generate the port's positive admission set. Source hashes are release-specific:
    upgrading or widening the saved-entity adapter requires an explicit review."""
    if not object_keys(rules, ("sha256", "namespace", "fields", "groups", "native_functions")):
        raise ValueError("invalid component projection policy")
    fields = rules["fields"]
    if (not isinstance(fields, dict) or not fields or len(fields) > 32
            or any(key(c) != c or not isinstance(f, str) or not re.fullmatch("[A-Za-z0-9_.:-]{1,128}", f)
                   for c, f in fields.items()) or len(set(fields.values())) != len(fields)):
        raise ValueError("invalid component/saved field mapping")
    ns = rules["namespace"]
    if not isinstance(ns, str) or not re.fullmatch("[a-z0-9_.-]+", ns):
        raise ValueError("invalid block namespace")
    if (not isinstance(rules["groups"], list) or not 1 <= len(rules["groups"]) <= 128
            or not isinstance(rules["native_functions"], list) or len(rules["native_functions"]) > 128
            or any(not isinstance(op, dict) for op in rules["native_functions"])):
        raise ValueError("invalid or oversized family/function policy")
    ids = set()
    for group in rules["groups"]:
        if (not object_keys(group, ("templates", "values"))
                or not isinstance(group["templates"], list) or not isinstance(group["values"], list)
                or not 1 <= len(group["templates"]) <= 128 or not 1 <= len(group["values"]) <= 128):
            raise ValueError("invalid block families")
        for template in group["templates"]:
            if not isinstance(template, str) or not re.fullmatch(r"[a-z0-9_]*\{\}[a-z0-9_]*", template):
                raise ValueError("invalid block path template")
            for v in group["values"]:
                if not isinstance(v, str) or not re.fullmatch("[a-z0-9_]*", v):
                    raise ValueError("invalid block path part")
                block = key(f"{ns}:{template.replace('{}', v)}")
                if block in ids or len(ids) >= 2048:
                    raise ValueError("duplicate or oversized block set")
                ids.add(block)
    with safe_path(jar).open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != rules["sha256"]:
            raise ValueError("review changed release SHA-256")
        with zipfile.ZipFile(f) as z:
            names = z.namelist()
            for block in sorted(ids):
                path = location(block, "loot_table/blocks")
                candidates = [f"data/{path}", f"data/{path.replace('/loot_table/', '/loot_tables/', 1)}"]
                members = [p for p in candidates if p in names]
                if len(members) != 1 or names.count(members[0]) != 1 or z.getinfo(members[0]).file_size > MAX_MEMBER:
                    raise ValueError(f"{block}: missing, duplicated or oversized block table")
                table, _ = decode(z.read(members[0]), members[0])
                try:
                    selected_components(table, block, fields, rules["native_functions"])
                except ValueError as err:
                    raise ValueError(f"{block}: {err}") from err
    lines = ["//! Generated from the exact release's self-drop tables; do not edit by hand.",
             "use moddedmc_block_components::Projection;", "", "pub(crate) const PLAN: Projection<'static> = Projection {",
             "    blocks: &["]
    lines += [f"        {json.dumps(b)}," for b in sorted(ids)]
    lines.extend(["    ],", "    fields: &[" + ", ".join(f"({json.dumps(c)}, {json.dumps(fields[c])})"
                  for c in sorted(fields)) + "],", "};", ""])
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--check", type=Path, help="compare a reviewed injection receipt or the generated component module")
    parser.add_argument("--native-data", type=Path, help="verify the proven shapes in a local native data tree")
    parser.add_argument("--block-components", type=Path, help="emit native Rust for the reviewed saved-item component policy")
    args = parser.parse_args()
    try:
        if args.block_components:
            if args.native_data:
                raise ValueError("choose block-component codegen or loot-injection checks")
            rules, _ = decode(safe_path(args.block_components).read_bytes(), args.block_components)
            rust = block_projection(args.jar, rules)
            if args.check:
                if safe_path(args.check).read_text(encoding="utf-8") != rust:
                    raise ValueError("regenerate the changed block-component module")
            else:
                print(rust, end="")
            return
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
