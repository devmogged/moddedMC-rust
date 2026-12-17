#!/usr/bin/env python3
"""Extract literal Forge and NeoForge configuration defaults for reviewed native ports."""

import argparse
import json
import math
import re
from collections import Counter
from pathlib import Path

import port_settings_probe
from port_items import Registrations, method_groups
from port_jar import Release, changed_files, decode, safe_path, write_files

OUTPUT = "src/release_settings.rs"
SPECS = ("net/neoforged/neoforge/common/ModConfigSpec", "net/minecraftforge/common/ForgeConfigSpec")
LIMITS = {"u8": 255, "u16": 65535, "u32": 2**32 - 1, "u64": 2**64 - 1, "usize": 2**31 - 1}
STRING = "Ljava/lang/String;"


def constructor(methods, owner, desc):
    code = methods.get((owner, "<init>", desc), [])
    if (not code or code[0] != ("INSTANCE",) or code[-1] != ("RETURN",)
            or any(op[0].startswith(("IF", "GOTO", "JSR")) or op[0] in {
                "STORE", "INC", "RETURN", "ATHROW", "RET", "TABLESWITCH", "LOOKUPSWITCH"
            } for op in code[:-1])):
        raise ValueError(f"{owner}: missing, conditional or computed constructor {desc}")
    fields = {entry[1:] for entry in methods[owner, "<fields>", "-"] if entry[0] == "INSTANCE"}
    writes = Counter(op[2] for op in code if op[:2] == ("PUTFIELD", owner))
    return code, {name: kind for name, kind in fields if writes[name] == 1}


def definition(code, i, spec, *, parameter=False):
    """Match the entire assignment, including the builder receiver and the default operand."""
    builder = spec + "$Builder"
    name, kind = code[i][2:]
    boolean = kind == f"L{spec}$BooleanValue;"
    double = kind == f"L{spec}$DoubleValue;" and not parameter
    literal = "DOUBLE" if double else "INT"
    number = float if double else int
    if boolean and not parameter:
        call = ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){kind}")
        start, bounds = i - 3, []
    elif double or kind == f"L{spec}$IntValue;":
        params = "DDD" if double else "III"
        call = ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}{params}){kind}")
        start = i - 5
        if start < 2 or any(op[0] != literal for op in code[i-3:i-1]):
            raise ValueError(f"{name}: nonliteral bounds")
        bounds = [number(code[i-3][1]), number(code[i-2][1])]
    else:
        raise ValueError(f"{name}: unsupported type {kind}")
    if (start < 2 or code[i-1] != call or code[start][0] != "STRING" or len(code[start]) < 2
            or parameter and code[start] != ("STRING", name)
            or code[start+1][0] != ("LOAD" if parameter else literal)):
        raise ValueError(f"{name}: expected key and direct default for {call[2]}")
    # In --settings, STRING preserves words separated by a single space.
    # TEXT is deliberately opaque: never substitute a field name or comment.
    key = " ".join(code[start][1:])
    value = number(code[start+1][1])
    if double and not all(map(math.isfinite, [value, *bounds])):
        raise ValueError(f"{name}: expected finite double literals")
    while start >= 2 and code[start-1] in (
            ("INVOKEVIRTUAL", builder, "comment", f"({STRING})L{builder};"),
            ("INVOKEVIRTUAL", builder, "translation", f"({STRING})L{builder};")):
        if code[start-2][0] not in ("TEXT", "STRING"):
            raise ValueError(f"{name}: computed builder metadata")
        start -= 2
    if start < 2 or code[start-2:start] != [("LOAD", "0"), ("LOAD", "1")]:
        raise ValueError(f"{name}: unknown builder")
    if not parameter and not (bounds[0] <= value <= bounds[1] if bounds else value in (0, 1)):
        raise ValueError(f"{name}: default outside declared range")
    return dict(key=key, operand=value if bounds else bool(value), bounds=bounds)


def group(methods, child, spec, desc):
    code, fields = constructor(methods, child, desc)
    params, copies = [], []
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", child):
            continue
        if fields.get(op[2]) != op[3]:
            raise ValueError(f"{child}.{op[2]}: expected one final assignment")
        if op[3] == "I" and code[i-2] == ("LOAD", "0") and code[i-1][0] == "LOAD":
            # Some implementations store a second copy of each constructor argument.
            copies.append((op[2], int(code[i-1][1])))
            continue
        params.append(definition(code, i, spec, parameter=True))
    if [p["operand"] for p in params] != [3, 4]:
        raise ValueError(f"{child}: expected two ordered integer defaults")
    if copies and copies != [(p["key"] + "Default", p["operand"]) for p in params]:
        raise ValueError(f"{child}: unrecognized copies of defaults")
    return dict(descriptor=desc, parameters=params, fields={})


def forwarded(methods, code, i, builder):
    """Report arguments at the call site. Only reviewed policy supplies their meaning and bounds."""
    name, kind = code[i][2:]
    child = kind[1:-1]
    call = code[i-1]
    prefix = f"(L{builder};{STRING}{STRING}"
    if len(call) != 4 or not call[-1].startswith(prefix):
        return None
    factory = call[0] == "INVOKESTATIC"
    result = kind if factory else "V"
    suffix = call[-1][len(prefix):]
    if not re.fullmatch("I{1,3}\\)" + re.escape(result), suffix):
        raise ValueError(f"{name}: expected one to three forwarded integers")
    count = suffix.index(")")
    desc = prefix + "I" * count + ")V"
    constructor_call = ("INVOKESPECIAL", child, "<init>", desc)
    new = [("NEW", child), ("DUP",)]
    if factory:
        body = [("STATIC",), *new, *(("LOAD", str(k)) for k in range(count + 3)),
                constructor_call, ("ARETURN",)]
        if methods.get(call[1:]) != body:
            raise ValueError(f"{name}: unresolved or computed settings factory")
    elif call != constructor_call:
        raise ValueError(f"{name}: expected direct settings constructor")
    receiver = [("LOAD", "0"), *([] if factory else new), ("LOAD", "1")]
    start = i - count - 3
    if (start < len(receiver) or code[start-len(receiver):start] != receiver
            or code[start][0] != "STRING" or code[start+1] != ("STRING", name)
            or any(op[0] != "INT" for op in code[start+2:i-1])):
        raise ValueError(f"{name}: expected literal label, matching settings path and defaults")
    return dict(group=child, descriptor=desc, factory=list(call[1:]) if factory else None,
                label=" ".join(code[start][1:]), defaults=[int(op[1]) for op in code[start+2:i-1]])


def profiles(methods, owner, spec, writes):
    builder = spec + "$Builder"
    desc = f"(L{builder};)V"
    pair = f"(L{builder};{STRING}II)V"
    result = dict(descriptor=desc, groups={}, values={}, initializers={}, forwarded={}, review={})
    try:
        code, fields = constructor(methods, owner, desc)
    except ValueError as error:
        result["review"][owner] = str(error)
        return result
    scalars = {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner):
            continue
        name, kind = op[2:]
        scalar = kind in (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;")
        child = kind[1:-1]
        try:
            if not scalar:
                args = forwarded(methods, code, i, builder) if kind.startswith("L") else None
                if args is not None:
                    if fields.get(name) != kind:
                        raise ValueError(f"{name}: expected one final assignment")
                    result["forwarded"][name] = args
                    continue
                if (child, "<init>", pair) not in methods:
                    continue
            mutable = scalar and ("MUTABLE", name, kind) in methods[owner, "<fields>", "-"]
            if mutable:
                if writes[name, kind] != 1:
                    raise ValueError(f"{name}: additional or ambiguous settings writer")
            elif fields.get(name) != kind:
                raise ValueError(f"{name}: expected one final assignment")
            if scalar:
                scalars[name] = (kind, mutable, definition(code, i, spec), list(code[i-1][1:]))
                continue
            if child not in result["groups"]:
                result["groups"][child] = group(methods, child, spec, pair)
            row = result["groups"][child]
            if (i < 8 or code[i-8:i-4] != [("LOAD", "0"), ("NEW", child), ("DUP",), ("LOAD", "1")]
                    or code[i-4][0] != "STRING" or code[i-3][0] != "INT" or code[i-2][0] != "INT"
                    or code[i-1] != ("INVOKESPECIAL", child, "<init>", pair)):
                raise ValueError(f"{name}: expected literal profile name and defaults")
            values = [int(code[i-3][1]), int(code[i-2][1])]
            for param, value in zip(row["parameters"], values, strict=True):
                low, high = param["bounds"]
                if not low <= value <= high:
                    raise ValueError(f"{name}.{param['key']}: default outside declared range")
            row["fields"][name] = dict(label=" ".join(code[i-4][1:]), defaults=values)
        except ValueError as error:
            result["review"][name] = dict(type=kind, reason=str(error))
    # Only the original, field-matched Boolean/Int contract can feed select().
    # These are leaf keys, not resolved config paths: refuse duplicates even
    # if separate push/pop scopes might disambiguate them at runtime.
    counts = Counter(value["key"] for _, _, value, _ in scalars.values())
    for name, (kind, mutable, value, factory) in scalars.items():
        key = value["key"]
        if counts[key] != 1:
            result["review"][name] = dict(type=kind, reason=f"{name}: ambiguous settings key {key!r}")
        elif name != key or kind == f"L{spec}$DoubleValue;":
            result["review"][name] = dict(type=kind, reason=f"{name}: review literal key and type",
                                          literal=dict(factory=factory, **value))
        else:
            result["initializers" if mutable else "values"][name] = value
    return result


def scan(jar, expected=None):
    reg = Registrations()
    reg.markers = tuple((spec + suffix).encode() for spec in SPECS
                        for suffix in ("$Builder", "$IntValue;", "$BooleanValue;", "$DoubleValue;"))

    def visit(kind, name, raw):
        if kind != "class":
            return
        if name.startswith("META-INF/") and any(marker in raw for marker in reg.markers):
            raise ValueError(f"{name}: review version-specific settings")
        reg(kind, name, raw)

    release = Release(jar, visit, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("release changed during settings analysis")
    methods = next(method_groups([reg], "--settings"))
    # The owner of a field reference can be a subclass. Refuse name/type
    # collisions rather than assuming an unexamined inheritance path is safe.
    writes = Counter(op[2:] for (_, name, _), body in methods.items()
                     if name == "<writes>" for op in body)
    roots = {f"(L{spec}$Builder;)V": spec for spec in SPECS}
    owners = {}
    for owner, name, desc in sorted(methods):
        if name == "<init>" and desc in roots:
            if owner in owners:
                raise ValueError(f"{owner}: ambiguous configuration builder")
            owners[owner] = profiles(methods, owner, roots[desc], writes)
    blockstates = sorted(f"{m[1]}:{m[2]}" for kind, path in release.hashes
                         if kind == "assets" and (m := re.fullmatch(r"assets/([^/]+)/blockstates/(.+)\.json", path)))
    return dict(sha256=release.sha256, owners=owners, blockstates=blockstates)


def native_type(param, rule):
    if not isinstance(rule, list) or not rule or not isinstance(rule[0], str):
        raise ValueError(f"{param['key']}: expected Rust type and accepted bounds")
    bounds = param["bounds"]
    if (rule[1:] != bounds or any(type(n) != int for n in rule[1:])
            or (not bounds and rule[0] != "bool")
            or (bounds and (bounds[0] < 0 or bounds[1] > LIMITS.get(rule[0], -1)))):
        raise ValueError(f"{param['key']}: review bounds {bounds} and native type")
    return rule[0]


def select_forwarded(row, child, schema):
    if (not isinstance(schema, dict) or schema.keys() != {"fields", "parameters"}
            or not isinstance(schema["fields"], list) or not schema["fields"]
            or not isinstance(schema["parameters"], list) or not 1 <= len(schema["parameters"]) <= 3):
        raise ValueError(f"{child}: expected reviewed field names and constructor parameters")
    keys, types, bounds = [], [], []
    for rule in schema["parameters"]:
        if (not isinstance(rule, list) or len(rule) != 4 or not isinstance(rule[0], str)
                or not re.fullmatch("[a-zA-Z_][a-zA-Z0-9_]*", rule[0]) or rule[0] in keys
                or any(type(n) is not int for n in rule[2:]) or rule[2] > rule[3]):
            raise ValueError(f"{child}: expected unique parameter name, type and range")
        keys.append(rule[0])
        types.append(native_type(dict(key=rule[0], bounds=rule[2:]), rule[1:]))
        bounds.append(rule[2:])
    for name in schema["fields"]:
        if not isinstance(name, str):
            raise ValueError(f"{child}: expected settings field name")
        arg = row["forwarded"].get(name)
        if not arg or arg["group"] != child or len(arg["defaults"]) != len(keys):
            reason = row["review"].get(name, {}).get("reason", "missing or changed settings call")
            raise ValueError(f"{child}.{name}: {reason}")
        for key, value, (low, high) in zip(keys, arg["defaults"], bounds, strict=True):
            if not low <= value <= high:
                raise ValueError(f"{name}.{key}: forwarded value outside reviewed range")
        yield name, dict(keys=keys, types=types, **arg)


def select(report, policy):
    maps = ("groups", "values", "initializers", "additional_values", "forwarded")
    if (not isinstance(policy, dict) or set(policy) - {"owner", "blocks", *maps}
            or not isinstance(policy.get("owner"), str)
            or not all(isinstance(policy.get(k, {}), dict) for k in maps)):
        raise ValueError("expected settings owner, groups or values")

    def builder(name):
        row = report["owners"].get(name)
        if not row or name in row["review"]:
            raise ValueError(f"{name}: missing or unsupported settings constructor")
        return row

    owner = policy["owner"]
    row = builder(owner)
    chosen = {}
    for child, schema in policy.get("groups", {}).items():
        for error in row["review"].values():
            if error["type"] == f"L{child};":
                raise ValueError(error["reason"])
        group = row["groups"].get(child)
        if not group or not group["fields"] or not isinstance(schema, list) or len(schema) != 2:
            raise ValueError(f"{child}: expected a reviewed pair of settings")
        keys, types = [], []
        for param, rule in zip(group["parameters"], schema, strict=True):
            if not isinstance(rule, list) or not rule or rule[0] != param["key"]:
                raise ValueError(f"{child}: review order or name of {param['key']}")
            keys.append(param["key"])
            types.append(native_type(param, rule[1:]))
        for name, entry in group["fields"].items():
            chosen[name] = dict(group=child, keys=keys, types=types, **entry)
    for child, schema in policy.get("forwarded", {}).items():
        for name, entry in select_forwarded(row, child, schema):
            if name in chosen:
                raise ValueError(f"{child}.{name}: duplicate settings field")
            chosen[name] = entry
    sources = [(owner, kind, policy.get(kind, {})) for kind in ("values", "initializers")]
    for child, fields in policy.get("additional_values", {}).items():
        if child == owner or not isinstance(fields, dict) or not fields:
            raise ValueError(f"{child}: expected final fields from a separate settings owner")
        sources.append((child, "values", fields))
    for declaring, source, fields in sources:
        config = builder(declaring)
        for name, rule in fields.items():
            if name in chosen:
                raise ValueError(f"{declaring}.{name}: duplicate settings field")
            if name not in config[source]:
                reason = config["review"].get(name, {}).get("reason", "missing or unsupported scalar setting")
                raise ValueError(f"{declaring}.{name}: {reason}")
            value = config[source][name]
            chosen[name] = dict(group=None, keys=[name], types=[native_type(value, rule)], defaults=[value["operand"]])
    if not chosen:
        raise ValueError("select at least one settings field")
    if "blocks" in policy:
        port_settings_probe.bind(chosen, policy, set(report["blockstates"]))
    return chosen


def check_update(before, after):
    for name in sorted(before.keys() | after.keys()):
        if name not in before or name not in after:
            raise ValueError(f"review new or retired settings field {name}")
        old, new = before[name], after[name]
        if any(old.get(key) != new.get(key) for key in ("group", "label", "descriptor", "factory")):
            raise ValueError(f"review reclassified settings field {name}")
        if old["group"] and any(a > b for a, b in zip(old["defaults"], new["defaults"], strict=True)):
            raise ValueError(f"review saved data before reducing {name}")


def module(chosen):
    lines = ["// Generated by scripts/port_settings.py from reviewed release defaults."]
    names = set()
    previous = None
    for field, row in sorted(chosen.items(), key=lambda pair: (pair[1]["group"] or "", pair[0])):
        name = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", field).upper()
        if not re.fullmatch(r"[A-Z][A-Z0-9_]*", name) or name in names:
            raise ValueError(f"invalid or ambiguous settings identifier {field}")
        names.add(name)
        values = [str(v).lower() for v in row["defaults"]]
        if row["group"]:
            if previous != row["group"]:
                previous = row["group"]
                lines.extend(["", "// " + ", ".join(row["keys"])])
        if len(values) > 1:
            kind, title = "(" + ", ".join(row["types"]) + ")", "(" + ", ".join(values) + ")"
        else:
            kind, title = row["types"][0], values[0]
        lines.append(f"pub(crate) const {name}: {kind} = {title};")
    return ("\n".join(lines) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    parser.add_argument("--port", type=Path, help="select using settings-rules.json")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a new reviewed module")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--scenario", type=Path, help="create a block settings and restart check")
    args = parser.parse_args()
    if (args.write or args.check or args.scenario) and not args.port:
        parser.error("expected --port")
    try:
        report = scan(args.jar)
        if not args.port:
            del report["blockstates"]
            print(json.dumps(report, indent=2, sort_keys=True))
            return 0
        rules = safe_path(args.port / "settings-rules.json")
        chosen = select(report, decode(rules.read_bytes(), rules)[0])
        path = args.port / OUTPUT
        changes = changed_files({path: module(chosen)}, {}, args.write)
        if args.write:
            write_files(changes)
        if args.scenario:
            from port_probe import package_name
            if changes or args.scenario.suffix != ".txt" or safe_path(args.scenario).exists():
                raise ValueError("expected a matching module and new .txt scenario")
            write_files({args.scenario: port_settings_probe.scenario(chosen, package_name(args.port))})
        print(f"{len(chosen)} fields, {sum(len(s['defaults']) for s in chosen.values())} defaults, "
              f"{len(changes)} files changed.")
        return int(args.check and bool(changes))
    except (OSError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    raise SystemExit(main())
