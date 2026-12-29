"""Read Fabric boolean feature declarations and metadata overrides without loading mods."""

import argparse
import hashlib
import json
import re
import zipfile
from pathlib import Path

from port_classfile import class_members
from port_conditions import MOD_ID, predicate
from port_crafting import (TYPES, crafting_steps, ingredient, item, opening, recipe,
                           simple_result, smithing_steps, tag_examples)
from port_items import Registrations, method_groups
from port_jar import CONDITIONS, Release, decode, safe_path, write_files

RULES = "feature-rules.json"
FEATURE = "create_dragons_plus:config_feature"
BASE = "plus/dragons/createdragonsplus/config/FeaturesConfig"
TYPE = f"L{BASE}$ConfigFeature;"


def declarations(methods, *, hashes=None):
    """Recognize a literal feature(boolean, path, comments) stored directly in a field."""
    result = {}
    # Registrations intentionally reads base classes only. Retain the decoded
    # declaration, but mark a direct owner whose versioned body is unknown.
    shadowed = class_members(hashes).numeric_shadows if hashes is not None else ()
    for (owner, name, desc), code in methods.items():
        if (name != "<init>" or desc != "()V" or len(code) < 5
                or code[:2] != [("INSTANCE",), ("LOAD", "0")] or code[2][0] != "STRING"
                or code[3] != ("INVOKESPECIAL", BASE, "<init>", "(Ljava/lang/String;)V")):
            continue
        if any(op[0].startswith(("IF", "GOTO")) or op[0] in ("?", "LOOKUPSWITCH", "TABLESWITCH") for op in code):
            raise ValueError(f"{owner}: conditional feature declarations")
        for i, op in enumerate(code):
            if op != ("INVOKEVIRTUAL", owner, "feature", f"(ZLjava/lang/String;[Ljava/lang/String;){TYPE}"):
                continue
            # One literal comment, or no comments. Reject computed defaults and aliases.
            start = i - 6 if code[i - 1] == ("AASTORE",) else i - 2
            comment = code[start:i]
            if (start < 4 or code[start - 4:start - 2] != [("LOAD", "0"), ("LOAD", "0")]
                    or code[start - 2] not in (("INT", "0"), ("INT", "1")) or code[start - 1][0] != "STRING"
                    or not (comment == [("INT", "0"), ("ARRAY", "java/lang/String")]
                            or (len(comment) == 6 and comment[:4] == [("INT", "1"), ("ARRAY", "java/lang/String"),
                                                                     ("DUP",), ("INT", "0")]
                                and comment[4][0] in ("TEXT", "STRING") and comment[5] == ("AASTORE",)))):
                raise ValueError(f"{owner}: unsupported feature constructor")
            key = item(f"{code[2][1]}:{code[start - 1][1]}")
            j = i + 1
            aliases = []
            while (j + 1 < len(code) and code[j][0] == "STRING"
                   and code[j + 1] == ("INVOKEVIRTUAL", TYPE[1:-1], "addAlias", f"(Ljava/lang/String;){TYPE}")):
                aliases.append(item(f"{code[2][1]}:{code[j][1]}"))
                j += 2
            if (j >= len(code) or code[j][:2] != ("PUTFIELD", owner) or code[j][3:] != (TYPE,)
                    or code.count(code[j]) != 1 or key in result):
                raise ValueError(f"{key}: missing or ambiguous feature field")
            result[key] = dict(field=f"{owner}#{code[j][2]}", default=code[start - 2][1] == "1", aliases=aliases)
            if owner in shadowed:
                result[key]["versioned_owner"] = owner
    return result


def inspect(jar, expected=None):
    reg = Registrations()
    reg.markers = (TYPE.encode(),)
    release = Release(jar, reg, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during feature analysis")
    return declarations(next(method_groups([reg], "--tables")), hashes=release.hashes)


def metadata(jar, *, optional=False, expected_sha256=None):
    with zipfile.ZipFile(jar) as archive:
        files = [f for f in archive.infolist() if f.filename == "fabric.mod.json"]
        if optional and not files and expected_sha256 is None:
            return {}
        if len(files) != 1 or files[0].file_size > 1 << 20:
            raise ValueError(f"{jar}: expected one bounded fabric.mod.json")
        raw = archive.read(files[0])
        if expected_sha256 is not None and hashlib.sha256(raw).hexdigest() != expected_sha256:
            raise ValueError(f"{jar}: Fabric metadata differs from verified release")
        value, _ = decode(raw, "fabric.mod.json")
    if not isinstance(value, dict) or not isinstance(value.get("custom", {}), dict):
        raise ValueError(f"{jar}: invalid Fabric metadata")
    return {k: v for k, v in value.get("custom", {}).items() if type(v) is bool}


def peers(entries):
    if not any((Path(e["port"]) / RULES).is_file() for e in entries):
        return None
    from port_probe import package_name
    packages = {}
    for entry in entries:
        package = package_name(Path(entry["port"]))
        custom = metadata(entry["jar"], optional=True)
        prior = packages.setdefault(package, {})
        for key, value in custom.items():
            if prior.setdefault(key, value) is not value:
                prior[key] = None  # Reject conflicting providers only when this flag is used.
    return packages


def bindings(release, port, peers=None):
    path = port / RULES
    if not path.exists():
        return {}
    rules = decode(safe_path(path).read_bytes(), path)[0]
    if not isinstance(rules, dict) or not rules:
        raise ValueError(f"{path}: expected reviewed feature bindings")
    found = inspect(release.source_path, release.sha256)
    # inspect verified the declaration source, but the independent metadata
    # read may reopen a changed path. Bind only the exact verified member.
    metadata_sha256 = release.hashes.get(("other", "fabric.mod.json"))
    if metadata_sha256 is None:
        raise ValueError(f"{release.source_path}: verified release has no fabric.mod.json")
    local = metadata(release.source_path, expected_sha256=metadata_sha256)
    nodes = {}
    for key, rule in rules.items():
        row = found.get(key)
        if (not row or not isinstance(rule, dict) or row["field"] != rule.get("field")
                or row["default"] is not rule.get("default") or key in local):
            raise ValueError(f"{key}: review changed feature, default or override")
        if row.get("versioned_owner") == row["field"].split("#", 1)[0]:
            raise ValueError(f"{key}: review versioned feature declaration owner {row['versioned_owner']}")
        extra = rule.keys() - {"field", "default"}
        if (extra == {"config"} and not row["default"] and isinstance(rule["config"], str)
                and re.fullmatch("[a-z][a-z0-9_]*", rule["config"])):
            nodes[key] = ("config", rule["config"])
        elif (extra == {"enabled_by"} and not row["default"] and isinstance(rule["enabled_by"], str)
              and MOD_ID.fullmatch(rule["enabled_by"])):
            nodes[key] = ("mod", rule["enabled_by"])
        elif not extra and row["default"]:
            nodes[key] = None
        else:
            raise ValueError(f"{key}: expected an enabled default, native config or enabling package")
        if peers is not None:
            actual = {name: values[key] for name, values in peers.items() if key in values}
            expected = {rule["enabled_by"]: True} if "enabled_by" in rule else {}
            if actual != expected and not (nodes[key] is None and all(actual.values())):
                raise ValueError(f"{key}: review feature overrides {actual}")
    return nodes


def condition(value, nodes):
    if not value.keys() & CONDITIONS:
        return None
    for root, kind in (("fabric:load_conditions", "condition"), ("conditions", "type")):
        rules = value.get(root)
        if (value.keys() & CONDITIONS == {root} and isinstance(rules, list)
                and len(rules) == 1 and isinstance(rules[0], dict) and rules[0].keys() == {kind, "feature"}
                and rules[0][kind] == FEATURE and isinstance(rules[0]["feature"], str)
                and rules[0]["feature"] in nodes):
            return nodes[rules[0]["feature"]]
    return predicate(value)


def scenario(release, port, feature, mods, enabled, fixture=None):
    """Exercise every guarded workbench and smithing recipe, or require absence by ID."""
    lines = [*opening(mods), "cmd fill 3 151 1 5 151 4 minecraft:stone",
             "cmd fill 3 152 1 5 154 4 minecraft:air", "cmd gamemode survival crafter"]
    if fixture:
        if not all(re.fullmatch(r"[a-zA-Z0-9_./-]+", part) for part in fixture):
            raise ValueError("invalid scenario fixture path")
        lines.insert(1, "config-file " + " ".join(fixture))
    tags = tag_examples(port)
    selected = []
    for name, (value, _) in sorted(release.data.items()):
        if name.split("/")[1] != "recipe" or not isinstance(value, dict):
            continue
        if value.get("fabric:load_conditions") != [{"condition": FEATURE, "feature": feature}]:
            continue
        if name in release.issues or value.keys() & CONDITIONS != {"fabric:load_conditions"}:
            raise ValueError(f"{name}: review ambiguous recipe")
        if not safe_path(port / "resources/data" / name).is_file():
            raise ValueError(f"{name}: no staged recipe to check")
        selected.append(name)
        namespace, _, path = name.split("/", 2)
        key = f"{namespace}:{path.removesuffix('.json')}"
        if not enabled:
            lines.extend([f"# {name}", f"cmd recipe give crafter {key}", "await 5 Unknown recipe"])
        elif isinstance(value.get("type"), str) and value["type"] in TYPES:
            grid, output, count = recipe(value, tags)
            lines.append("cmd setblock 4 152 3 minecraft:crafting_table")
            lines.extend(crafting_steps(name, grid, output, count, key, False))
        elif value.get("type") == "minecraft:smithing_transform":
            inputs = [ingredient(value.get(k), tags) for k in ("template", "base", "addition")]
            output, count = simple_result(value)
            lines.append("cmd setblock 4 152 3 minecraft:smithing_table")
            lines.extend(smithing_steps([dict(path=name, inputs=inputs, output=output, count=count)]))
        else:
            raise ValueError(f"{name}: unsupported feature test station")
    if not selected:
        raise ValueError(f"{feature}: no guarded recipes")
    return ("\n".join([*lines, "bot quit", "stop"]) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--peer", nargs=2, action="append", default=[], metavar=("PACKAGE", "JAR"))
    parser.add_argument("--check", type=Path, metavar="PORT")
    parser.add_argument("--scenario", type=Path)
    parser.add_argument("--feature", help="guarded feature to test in --scenario")
    parser.add_argument("--mod", action="append", default=[], help="native dependency to load in --scenario")
    parser.add_argument("--enable-with", nargs=2, metavar=("FIXTURE", "CONFIG"),
                        help="enable a reviewed config switch using a scenario fixture")
    args = parser.parse_args()
    try:
        peers = {}
        for package, path in args.peer:
            if not MOD_ID.fullmatch(package) or package in peers:
                raise ValueError(f"invalid or duplicate package {package}")
            peers[package] = metadata(path)
        if (args.scenario or args.enable_with or args.feature or args.mod) and not (args.scenario and args.check and args.feature):
            parser.error("scenario generation needs --scenario, --check and --feature")
        if args.check:
            release = Release(args.jar, normalize=False)
            nodes = bindings(release, args.check, peers)
            if not nodes:
                raise ValueError("missing feature bindings")
            if args.scenario:
                node = nodes.get(args.feature)
                if args.feature not in nodes or args.enable_with and (not node or node[0] != "config"):
                    raise ValueError("select a bound switch, --enable-with only applies to a native config")
                if safe_path(args.scenario).exists():
                    raise ValueError("choose a new scenario path")
                mods = [*args.mod, args.check.name]
                active = node is None or (node[1] in mods if node[0] == "mod" else bool(args.enable_with))
                test = scenario(release, args.check, args.feature, mods, active, args.enable_with)
                write_files({args.scenario: test})
            print(json.dumps(nodes, sort_keys=True))
        else:
            features = inspect(args.jar)
            for key, row in features.items():
                row["overrides"] = {k: v[key] for k, v in peers.items() if key in v}
            print(json.dumps(features, sort_keys=True, indent=2))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
