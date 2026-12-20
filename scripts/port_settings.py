#!/usr/bin/env python3
"""Extract reviewed Forge, NeoForge and annotated primitive configuration defaults."""

import argparse
import json
import math
import re
from collections import Counter
from pathlib import Path

import port_config_static
import port_settings_probe
import port_settings_provider as provider
from port_items import Registrations, method_groups
from port_jar import Release, changed_files, decode, safe_path, write_files

OUTPUT = "src/release_settings.rs"
SPECS = port_config_static.SPECS
LIMITS = {"u8": 255, "u16": 65535, "u32": 2**32 - 1, "u64": 2**64 - 1, "usize": 2**31 - 1}
STRING = "Ljava/lang/String;"
# JVM method descriptors allow 255 slots including the instance, builder, label and path.
MAX_FORWARDED = 255 - 4
CATNIP = "net/createmod/catnip/config/ConfigBase"
CATNIP_BOOL = f"L{CATNIP}$ConfigBool;"


def catnip_bools(methods, owner, writes):
    """Read literal ConfigBase.b calls in a direct, straight-line constructor."""
    code, fields = constructor(methods, owner, "()V")
    if (code[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", CATNIP, "<init>", "()V")]
            or any(name == "<init>" and desc != "()V" or name == "b"
                   for declaring, name, desc in methods if declaring == owner)):
        return {}
    definition = ("INVOKEVIRTUAL", owner, "b", f"(Z{STRING}[{STRING}){CATNIP_BOOL}")
    values = {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner) or op[3] != CATNIP_BOOL or code[i-1] != definition:
            continue
        field = op[2]
        if fields.get(field) != CATNIP_BOOL or writes[(field, CATNIP_BOOL)] != 1:
            continue
        for count in range(17):
            start = i - (7 + 4 * count)
            if start < 3:
                break
            operands = code[start:i-1]
            if (operands[:2] != [("LOAD", "0"), ("LOAD", "0")]
                    or operands[2] not in (("INT", "0"), ("INT", "1"))
                    or operands[3][0] != "STRING"
                    or operands[4:6] != [("INT", str(count)), ("ARRAY", "java/lang/String")]
                    or any(operands[6+4*n:8+4*n] != [("DUP",), ("INT", str(n))]
                           or (operands[8+4*n][0] not in ("TEXT", "STRING")
                               and operands[8+4*n] != ("GETSTATIC", owner + "$Comments", field, STRING))
                           or operands[9+4*n] != ("AASTORE",) for n in range(count))):
                continue
            values[field] = (operands[3][1], operands[2][1] == "1")
            break
    return values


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


def definition(code, i, spec, *, parameter=False, receiver=None, review_key=False, exact_instance=False, reviewed=False):
    """Match the entire assignment, including the builder receiver and the default operand."""
    builder = spec + "$Builder"
    name, kind = code[i][2:]
    minimum = 1 if receiver is not None else 2
    generic = kind == f"L{spec}$ConfigValue;"
    bool_kind, int_kind = f"L{spec}$BooleanValue;", f"L{spec}$IntValue;"
    boolean = kind == bool_kind or (generic and i > 0
                                   and code[i-1] == ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){bool_kind}"))
    double_kind = f"L{spec}$DoubleValue;"
    double = not parameter and (kind == double_kind or (
        generic and i > 0
        and code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}DDD){double_kind}")
    ))
    integer = kind == int_kind or (generic and i > 0 and
                                  code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}III){int_kind}"))
    literal = "DOUBLE" if double else "INT"
    if boolean and not parameter:
        call = ("INVOKEVIRTUAL", builder, "define", f"({STRING}Z){bool_kind}")
        start, bounds = i - 3, []
    elif double or integer:
        primitive = "DDD" if double else "III"
        returned = double_kind if double else int_kind
        call = ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}{primitive}){returned}")
        start = i - 5
        if start < minimum or any(len(op) != 2 or op[0] != literal for op in code[i-3:i-1]):
            raise ValueError(f"{name}: nonliteral bounds")
        parse = float if double else int
        bounds = [parse(code[i-3][1]), parse(code[i-2][1])]
    else:
        raise ValueError(f"{name}: unsupported type {kind}")
    if (start < minimum or code[i-1] != call or len(code[start]) < 2
            or (not reviewed and len(code[start]) != 2) or code[start][0] != "STRING"
            or receiver is None and not review_key and not double and not reviewed and code[start][1] != name
            or len(code[start+1]) != 2
            or code[start+1][0] != ("LOAD" if parameter else literal)):
        raise ValueError(f"{name}: expected key and direct default for {call[2]}")
    key, value = " ".join(code[start][1:]), (float if double else int)(code[start+1][1])
    if double and (not all(math.isfinite(n) for n in (value, *bounds))
                   or (not reviewed and not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", key))):
        raise ValueError(f"{name}: expected finite bounds and a literal key")
    if reviewed and not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*(?: [A-Za-z0-9_]+)*", key):
        raise ValueError(f"{name}: unsupported reviewed key")
    while start >= 2:
        if code[start-1] in (
                ("INVOKEVIRTUAL", builder, "comment", f"({STRING})L{builder};"),
                ("INVOKEVIRTUAL", builder, "translation", f"({STRING})L{builder};")):
            if code[start-2][0] not in ("TEXT", "STRING"):
                raise ValueError(f"{name}: computed builder metadata")
            start -= 2
        elif double and code[start-1] == ("INVOKEVIRTUAL", builder, "comment", f"([{STRING})L{builder};"):
            for count in range(1, 17):
                base = start - (3 + 4 * count)
                if (base >= minimum and code[base:base+2] == [
                        ("INT", str(count)), ("ARRAY", "java/lang/String")]
                        and all(code[base+2+4*n:base+4+4*n] == [("DUP",), ("INT", str(n))]
                                and code[base+4+4*n][0] in ("TEXT", "STRING")
                                and code[base+5+4*n] == ("AASTORE",) for n in range(count))):
                    start = base
                    break
            else:
                raise ValueError(f"{name}: computed comment array")
        else:
            break
    if receiver is not None:
        if code[:start] != [receiver]:
            raise ValueError(f"{name}: expected original static builder")
    elif exact_instance and start != 2:
        raise ValueError(f"{name}: expected exact startup builder receiver prefix")
    elif start < 2 or code[start-2:start] != [("LOAD", "0"), ("LOAD", "1")]:
        raise ValueError(f"{name}: unknown builder")
    if not parameter and not (bounds[0] <= value <= bounds[1] if bounds else value in (0, 1)):
        raise ValueError(f"{name}: default outside declared range")
    return dict(key=key, operand=value if bounds else bool(value), bounds=bounds)


def startup_constructor(code, owner, spec, fields, writes):
    """Read a plain constructor's balanced native settings sections and leaf assignments."""
    builder = spec + "$Builder"
    kind = f"L{builder};"
    if code[1:3] != [("LOAD", "0"), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V")]:
        raise ValueError("expected plain settings constructor")
    push = ("INVOKEVIRTUAL", builder, "push", f"({STRING}){kind}")
    pop = ("INVOKEVIRTUAL", builder, "pop", f"(){kind}")
    comment = ("INVOKEVIRTUAL", builder, "comment", f"({STRING}){kind}")
    scopes, seen, sections, rows = [], set(), set(), {}
    start = 3
    for end in range(start, len(code) - 1):
        op = code[end]
        if op[0] not in ("POP", "PUTFIELD"):
            continue
        step = code[start:end+1]
        start = end + 1
        if len(step) > 3 and step[:2] == [("LOAD", "1"), pop] and scopes:
            scopes.pop()
            step = step[:1] + step[2:]
        if step == [("LOAD", "1"), pop, ("POP",)] and scopes:
            scopes.pop()
        elif (len(step) >= 4 and step[0] == ("LOAD", "1") and step[-3][0] == "STRING"
                and step[-2:] == [push, ("POP",)] and (len(step) - 4) % 2 == 0
                and all(step[n][0] in ("TEXT", "STRING") and step[n+1] == comment
                        for n in range(1, len(step)-3, 2))):
            section = " ".join(step[-3][1:])
            if len(scopes) == 16 or not re.fullmatch(r"[A-Za-z0-9_ -]+", section) or (*scopes, section) in seen:
                raise ValueError("ambiguous instance settings section")
            scopes.append(section)
            sections.add(tuple(scopes))
        elif op[:2] == ("PUTFIELD", owner) and fields.get(op[2]) == op[3] and writes[op[2:]] == 1:
            row = definition(step, len(step)-1, spec, review_key=True, exact_instance=True)
            key = (*scopes, row["key"])
            if not port_config_static.ID.fullmatch(key[-1]) or key in seen or key in sections:
                raise ValueError("ambiguous instance setting")
            seen.add(key)
            rows[op[2]] = dict(row, path=list(key), signature="INSTANCE:" + op[3], builder="argument 1", spec=spec)
        else:
            raise ValueError("unknown code in settings constructor")
    if scopes or start != len(code) - 1:
        raise ValueError("incomplete instance settings sections")
    return rows


def group(methods, child, spec, desc, slots=(3, 4)):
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
    if [p["operand"] for p in params] != list(slots):
        raise ValueError(f"{child}: expected {len(slots)} ordered integer defaults")
    if copies and copies != [(p["key"] + "Default", p["operand"]) for p in params]:
        raise ValueError(f"{child}: unrecognized copies of defaults")
    return dict(descriptor=desc, parameters=params, fields={})


def forwarded(methods, code, i, spec):
    """Prove call-site arguments and check local range definitions when available."""
    builder = spec + "$Builder"
    name, kind = code[i][2:]
    child = kind[1:-1]
    call = code[i-1]
    prefix = f"(L{builder};{STRING}{STRING}"
    if len(call) != 4 or not call[-1].startswith(prefix):
        return None
    factory = call[0] == "INVOKESTATIC"
    result = kind if factory else "V"
    suffix = call[-1][len(prefix):]
    if suffix == ")" + result:
        # A library may define the defaults itself. Keep the unresolved route
        # under review until an explicitly pinned provider proves its body.
        receiver = [("LOAD", "0"), *([] if factory else [("NEW", child), ("DUP",)]), ("LOAD", "1")]
        if (i < 3 + len(receiver) or (child, "<fields>", "-") in methods or call[1] != child
                or not factory and call[:3] != ("INVOKESPECIAL", child, "<init>")
                or code[i-3-len(receiver):i-3] != receiver or code[i-3][0] != "STRING"
                or code[i-2] != ("STRING", name)):
            raise ValueError(f"{name}: unverified provider path")
        return dict(group=child, descriptor=prefix + ")V", factory=list(call[1:]) if factory else None,
                    label=" ".join(code[i-3][1:]))
    if not re.fullmatch(rf"I{{1,{MAX_FORWARDED}}}\)" + re.escape(result), suffix):
        raise ValueError(f"{name}: expected forwarded integer defaults")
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
    entry = dict(group=child, descriptor=desc, factory=list(call[1:]) if factory else None,
                 label=" ".join(code[start][1:]), defaults=[int(op[1]) for op in code[start+2:i-1]])
    if (child, "<fields>", "-") in methods:
        entry["parameters"] = group(methods, child, spec, desc, range(4, count + 4))["parameters"]
    return entry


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
    try:
        result["startup_scalars"] = startup_constructor(code, owner, spec, fields, writes)
    except ValueError as error:
        result["startup_review"] = str(error)
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner):
            continue
        name, kind = op[2:]
        scalar = kind in (f"L{spec}$BooleanValue;", f"L{spec}$IntValue;", f"L{spec}$DoubleValue;") or (
            kind == f"L{spec}$ConfigValue;" and i > 0
            and code[i-1] == ("INVOKEVIRTUAL", builder, "defineInRange", f"({STRING}DDD)L{spec}$DoubleValue;")
        )
        child = kind[1:-1]
        try:
            if not scalar:
                args = forwarded(methods, code, i, spec) if kind.startswith("L") else None
                if args is not None:
                    if fields.get(name) != kind:
                        raise ValueError(f"{name}: expected one final assignment")
                    if "defaults" in args:
                        result["forwarded"][name] = args
                    else:
                        result["review"][name] = dict(type=kind, reason="requires settings provider", call=args)
                    continue
                if (child, "<init>", pair) not in methods:
                    continue
            if scalar and ("MUTABLE", name, kind) in methods[owner, "<fields>", "-"]:
                if writes[name, kind] != 1:
                    raise ValueError(f"{name}: additional or ambiguous settings writer")
                result["initializers"][name] = definition(code, i, spec)
                continue
            if fields.get(name) != kind or (scalar and kind in (f"L{spec}$DoubleValue;", f"L{spec}$ConfigValue;")
                                            and writes[name, kind] != 1):
                raise ValueError(f"{name}: expected one final assignment")
            if scalar:
                result["values"][name] = definition(code, i, spec)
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

    # Reviewed policies identify an unqualified key. Count every recognized
    # direct literal assignment in this constructor, including strict and
    # mutable rows, without changing the legacy selection maps or reasons.
    kinds = tuple(f"L{spec}${suffix}Value;" for suffix in ("Boolean", "Int", "Double"))
    recognized = (*kinds, f"L{spec}$ConfigValue;")
    counts, candidates = Counter(), {}
    for i, op in enumerate(code):
        if op[:2] != ("PUTFIELD", owner) or op[3] not in recognized:
            continue
        name, kind = op[2:]
        try:
            value = definition(code, i, spec, reviewed=True)
        except ValueError:
            continue
        counts[value["key"]] += 1
        if (kind in kinds and name in result["review"] and fields.get(name) == kind
                and writes[name, kind] == 1):
            candidates[name] = dict(factory=list(code[i-1][1:]), **value)
    for name, value in candidates.items():
        key = value["key"]
        if counts[key] == 1:
            result["review"][name]["literal"] = value
        else:
            result["review"][name]["reviewed_blocker"] = f"ambiguous settings key {key!r}"
    return result


def section_parameter(methods, owner, child, desc):
    """An inner settings object stores its boxed integer via parent[.field...].define."""
    code, _ = constructor(methods, child, desc)
    if len(code) < 9 or code[-2][:2] != ("PUTFIELD", child):
        raise ValueError("expected a single stored setting")
    field, kind = code[-2][2:]
    key, call = code[-6], code[-3]
    if (len(key) != 2 or key[0] != "STRING" or not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", key[1])
            or not any(f[0] != "STATIC" and f[1:] == (field, kind) for f in methods[child, "<fields>", "-"])
            or not kind.startswith("L") or len(call) != 4 or call[0] not in ("INVOKEINTERFACE", "INVOKEVIRTUAL")
            or call[2:] != ("define", f"({STRING}Ljava/lang/Object;){kind}")
            or code[-5:-3] != [("LOAD", "3"),
                               ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")]):
        raise ValueError("expected a named integer passed directly to define")
    receiver = call[1]
    i = len(code) - 7
    while i >= 0 and code[i][0] == "GETFIELD" and code[i][3] == f"L{receiver};":
        receiver = code[i][1]
        i -= 1
    if (i < 1 or receiver != owner or code[i-1:i+1] != [("LOAD", "0"), ("LOAD", "1")]
            or any(op[0] == "PUTFIELD" and op[3] != f"L{owner};" for op in code[:i-1])):
        raise ValueError("expected the section's parent as builder source")
    # The key passed to the provider need not equal the Java backing field.
    # Preserve both so changing either invalidates an update.
    return dict(key=key[1], field=field, operand=3, bounds=None, provider=list(call[1:]),
                path=[list(op[1:]) for op in code[i+1:-6]]), kind


def section_call(code, i, child, desc, bodies, base):
    """Only accept a literal profile with empty trailing varargs and no object substitution."""
    factory = None
    if code[i-1][:2] == ("INVOKEVIRTUAL", child):
        _, _, method, result = code[i-1]
        factory = [child, method, result]
        finish = [("LOAD", "0"), ("ARETURN",)]
        if result != f"()L{child};" or bodies.get(tuple(factory)) not in (
                [("INSTANCE",), *finish],
                [("INSTANCE",), ("LOAD", "0"), ("INVOKESPECIAL", base, method, f"()L{base};"),
                 ("POP",), *finish]):
            raise ValueError("expected a finalizer returning the original section")
        i -= 1
    if (i < 9 or code[i-9:i-5] != [("LOAD", "0"), ("NEW", child), ("DUP",), ("LOAD", "0")]
            or code[i-5][0] != "STRING" or code[i-4][0] != "INT"
            or code[i-3:i] != [("INT", "0"), ("ARRAY", "java/lang/String"),
                               ("INVOKESPECIAL", child, "<init>", desc)]):
        raise ValueError("expected literal section label, integer and empty string array")
    return dict(group=child, descriptor=desc, factory=factory, label=" ".join(code[i-5][1:]),
                defaults=[int(code[i-4][1])])


def nested_profiles(jar, digest, sections):
    """Find parent-owned sections independently of the Forge builder classes."""
    if not sections.classes:
        return {}
    methods = next(method_groups([sections], "--settings"))
    children = {}
    for child, name, desc in methods:
        if name == "<init>" and (m := re.fullmatch(r"\(L([^;]+);Ljava/lang/String;I\[Ljava/lang/String;\)V", desc)):
            owner = m[1]
            if any(f[0] != "STATIC" and f[2] == f"L{child};"
                   for f in methods.get((owner, "<fields>", "-"), ())):
                children.setdefault(owner, {})[child] = desc
    if not children:
        return {}

    # Mutable fields can also be written by helpers which never invoke a
    # constructor. Re-read all references to each section and entry type.
    refs = Registrations()
    markers = set()
    for group_types in children.values():
        for child, desc in group_types.items():
            markers.add(f"L{child};")
            code = methods[child, "<init>", desc]
            if len(code) >= 2 and code[-2][:2] == ("PUTFIELD", child) and code[-2][3].startswith("L"):
                markers.add(code[-2][3])
    if len(markers) > 256:
        raise ValueError("too many nested settings types to verify")
    refs.markers = tuple(t.encode() for t in markers)

    def visit(kind, name, raw):
        if kind == "class":
            if name.startswith("META-INF/") and any(marker in raw for marker in refs.markers):
                raise ValueError(f"{name}: review version-specific section")
            refs(kind, name, raw)

    if Release(jar, visit, normalize=False).sha256 != digest:
        raise ValueError("release changed during section analysis")
    index = next(method_groups([refs], "--settings"))
    writes = Counter(op[2:] for (_, name, _), body in index.items() if name == "<writes>" for op in body)
    bodies = next(method_groups([sections], "--tables"))
    bases = {c: t for c, n, t in bodies if n == "<type>"}
    owners = {}
    for owner, group_types in children.items():
        roots = [d for c, n, d in methods if (c, n) == (owner, "<init>")]
        if len(roots) != 1:
            continue
        try:
            code, _ = constructor(methods, owner, roots[0])
        except ValueError:
            continue
        row = dict(descriptor=roots[0], groups={}, values={}, initializers={}, forwarded={}, review={})
        for i, op in enumerate(code):
            if op[:2] != ("PUTFIELD", owner) or (child := op[3][1:-1]) not in group_types:
                continue
            field, kind = op[2:]
            try:
                desc = group_types[child]
                param, entry = section_parameter(methods, owner, child, desc)
                if (not any(f[0] != "STATIC" and f[1:] == (field, kind)
                            for f in methods[owner, "<fields>", "-"])
                        or writes[field, kind] != 1 or writes[param["field"], entry] != 1):
                    raise ValueError("additional or ambiguous section writer")
                binding = section_call(code, i, child, desc, bodies, bases.get(child))
                row["forwarded"][field] = dict(binding, parameters=[param])
            except ValueError as error:
                row["review"][field] = dict(type=kind, reason=str(error))
        if row["forwarded"] or row["review"]:
            owners[owner] = row
    return owners


def scan(jar, expected=None, *, source_facades=False):
    import port_config_fields
    import port_settings_facades
    facade_owners = set()
    annotated = Registrations()
    annotated.markers = port_config_fields.MARKERS
    sections = Registrations()
    sections.markers = (b"Ljava/lang/String;I[Ljava/lang/String;)V",)
    reg = Registrations()
    reg.markers = tuple((spec + suffix).encode() for spec in SPECS
                        for suffix in ("$Builder", "$IntValue;", "$BooleanValue;", "$DoubleValue;", "$ConfigValue;")) + (
                            CATNIP_BOOL.encode(),)

    def visit(kind, name, raw):
        if kind != "class":
            return
        if name.startswith("META-INF/") and any(marker in raw for marker in reg.markers + sections.markers + annotated.markers):
            raise ValueError(f"{name}: review version-specific settings")
        if source_facades and port_settings_facades.candidate(name, raw):
            facade_owners.add(name.removesuffix(".class"))
        reg(kind, name, raw)
        sections(kind, name, raw)
        annotated(kind, name, raw)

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
    for owner, row in nested_profiles(jar, release.sha256, sections).items():
        if owner not in owners:
            owners[owner] = row
            continue
        # A Forge builder can also delegate to a parent-bound section.
        config = owners[owner]
        if (config["descriptor"] != row["descriptor"]
                or (config["forwarded"].keys() | config["review"].keys())
                & (row["forwarded"].keys() | row["review"].keys())):
            raise ValueError(f"{owner}: ambiguous configuration section")
        for key in ("forwarded", "review"):
            config[key].update(row[key])
    for owner, config in port_config_fields.profiles(jar, release.sha256, annotated).items():
        if owner in owners:
            raise ValueError(f"{owner}: ambiguous builder and annotated settings")
        owners[owner] = config
    port_config_static.attach(owners, jar, release.sha256, reg, methods, definition)
    for declaring, name, desc in methods:
        if name != "<init>" or desc != "()V" or declaring in owners:
            continue
        try:
            literals = catnip_bools(methods, declaring, writes)
        except ValueError:
            continue
        if literals:
            owners[declaring] = dict(descriptor=desc, review={}, catnip_bools=literals)
    blockstates = sorted(f"{m[1]}:{m[2]}" for kind, path in release.hashes
                         if kind == "assets" and (m := re.fullmatch(r"assets/([^/]+)/blockstates/(.+)\.json", path)))
    report = dict(sha256=release.sha256, owners=owners, blockstates=blockstates)
    if source_facades:
        report["source_facade_operands"] = port_settings_facades.resolve(release, facade_owners)
    return report


def native_type(param, rule):
    if not isinstance(rule, list) or not rule or not isinstance(rule[0], str):
        raise ValueError(f"{param['key']}: expected Rust type and accepted bounds")
    bounds = param["bounds"]
    if (rule[0] == "f64" and len(rule) == 3 and rule[1:] == bounds
            and all(type(n) is float and math.isfinite(n) for n in (*bounds, *rule[1:]))):
        return rule[0]
    if (rule[1:] != bounds or any(type(n) != int for n in rule[1:])
            or (not bounds and rule[0] != "bool")
            or (bounds and (bounds[0] < 0 or bounds[1] > LIMITS.get(rule[0], -1)))):
        raise ValueError(f"{param['key']}: review bounds {bounds} and native type")
    return rule[0]


def startup_scalar(owner, row, name, policy):
    value = row.get("startup_scalars", {}).get(name)
    if value is None:
        reason = row.get("startup_review") or row["review"].get("<clinit>", {}).get("reason") \
            or "unsupported startup scalar"
        raise ValueError(f"{owner}.{name}: {reason}")
    if not isinstance(policy, dict) or policy.keys() != {"path", "rule"} or policy["path"] != value["path"]:
        raise ValueError(f"{owner}.{name}: review exact startup configuration path")
    rule, bounds = policy["rule"], value["bounds"]
    if (type(value["operand"]) is int and rule
            and isinstance(rule, list) and rule[0] in ("i32", "i64")):
        if rule[1:] != bounds or any(type(n) is not int for n in rule[1:]) \
                or not -(2**31) <= bounds[0] <= bounds[1] < 2**31:
            raise ValueError(f"{owner}.{name}: review exact signed bounds")
        kind = rule[0]
    else:
        kind = native_type(value, rule)
    return dict(group=None, keys=[value["key"]], types=[kind], defaults=[value["operand"]],
                declaring=owner, config_path=value["path"], builder=value["builder"], spec=value["spec"],
                descriptor=value["signature"], startup=True, **({"bounds": bounds} if bounds else {}))


def select_forwarded(row, child, schema):
    if (not isinstance(schema, dict) or schema.keys() != {"fields", "parameters"}
            or not isinstance(schema["fields"], list) or not schema["fields"]
            or not isinstance(schema["parameters"], list) or not 1 <= len(schema["parameters"]) <= MAX_FORWARDED):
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
        if "parameters" in arg:
            for param, key, limits in zip(arg["parameters"], keys, bounds, strict=True):
                if param["key"] != key or (param["bounds"] is not None and param["bounds"] != limits):
                    raise ValueError(f"{name}.{key}: review local parameter name, order or bounds")
        for key, value, (low, high) in zip(keys, arg["defaults"], bounds, strict=True):
            if not low <= value <= high:
                raise ValueError(f"{name}.{key}: forwarded value outside reviewed range")
        yield name, dict(keys=keys, types=types, **arg)


def select_reviewed_leaves(owner, row, schema):
    """Opt in to exact, uniquely proved direct boolean defaults with display keys."""
    for name, rule in schema.items():
        if (not isinstance(rule, dict) or set(rule) != {"key", "factory", "expected"}
                or not isinstance(rule["key"], str) or not rule["key"]
                or not isinstance(rule["factory"], list) or len(rule["factory"]) != 3
                or not all(isinstance(value, str) for value in rule["factory"])
                or type(rule["expected"]) is not bool):
            raise ValueError(f"{owner}.{name}: expected reviewed boolean key, factory and default")
        value = row["review"].get(name, {}).get("literal")
        spec = next((s for s in SPECS if row["descriptor"] == f"(L{s}$Builder;)V"), None)
        if (not value or spec is None or not isinstance(value.get("operand"), bool)
                or value["bounds"] or value["key"] != rule["key"]
                or value["factory"] != rule["factory"]
                or value["factory"] != [f"{spec}$Builder", "define",
                                        f"({STRING}Z)L{spec}$BooleanValue;"]
                or value["operand"] is not rule["expected"]):
            raise ValueError(f"{owner}.{name}: missing or changed reviewed boolean leaf")
        yield name, dict(group=None, keys=[name], types=["bool"], defaults=[value["operand"]],
                         label=value["key"], descriptor=row["descriptor"], factory=value["factory"])


def select(report, policy, *, proof=None):
    import port_config_fields

    # A native package can consume settings from independent upstream config
    # classes. Each part keeps its own constructor/field verifier; never flatten
    # two different owners onto one Rust key.
    if isinstance(policy, dict) and set(policy) == {"sections"}:
        sections = policy["sections"]
        if (not isinstance(sections, list) or not 2 <= len(sections) <= 32
                or any(not isinstance(s, dict) or not isinstance(s.get("owner"), str)
                       or "provider" in s or "sections" in s for s in sections)):
            raise ValueError("expected independent, non-provider settings selections")
        chosen = {}
        for section in sections:
            fields = select(report, section)
            if chosen.keys() & fields.keys():
                raise ValueError("ambiguous field from multiple settings owners")
            chosen.update(fields)
        return chosen
    maps = ("groups", "values", "initializers", "literals", "static_specs", "ranged_static_specs",
            "additional_values", "forwarded", "additional_forwarded", "catnip_bools",
            "startup_scalars", "reviewed_leaves")
    if (not isinstance(policy, dict) or set(policy) - {"owner", "blocks", "provider", "startup_reader", *maps}
            or not isinstance(policy.get("owner"), str)
            or not all(isinstance(policy.get(k, {}), dict) for k in maps)):
        raise ValueError("expected settings owner, groups or values")

    if "startup_reader" in policy and (policy["startup_reader"] != "toml" or not policy.get("startup_scalars")):
        raise ValueError("TOML startup reader requires selected startup scalars")

    def builder(name):
        row = report["owners"].get(name)
        if not row or name in row["review"]:
            raise ValueError(f"{name}: missing or unsupported settings constructor")
        return row

    owner = policy["owner"]
    row = builder(owner)
    chosen = {}
    if "catnip_bools" in row:
        if set(policy) != {"owner", "catnip_bools"} or not policy["catnip_bools"]:
            raise ValueError(f"{owner}: select exact Catnip field and key pairs")
        keys = [key for key, _ in row["catnip_bools"].values()]
        for field, key in policy["catnip_bools"].items():
            if (not isinstance(key, str) or not re.fullmatch(r"[a-z][A-Za-z0-9]*", key)
                    or keys.count(key) != 1 or row["catnip_bools"].get(field, (None,))[0] != key):
                raise ValueError(f"{owner}.{field}: missing or ambiguous exact Catnip boolean {key}")
            chosen[key] = dict(group=None, keys=[key], types=["bool"],
                               defaults=[row["catnip_bools"][field][1]])
        return chosen
    if "catnip_bools" in policy:
        raise ValueError(f"{owner}: missing Catnip constructor")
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
    forwarded = [(owner, policy.get("forwarded", {}))]
    for declaring, groups in policy.get("additional_forwarded", {}).items():
        if declaring == owner or not isinstance(groups, dict) or not groups:
            raise ValueError(f"{declaring}: expected profiles from a separate settings owner")
        forwarded.append((declaring, groups))
    for declaring, groups in forwarded:
        for child, schema in groups.items():
            for name, entry in select_forwarded(builder(declaring), child, schema):
                if name in chosen:
                    raise ValueError(f"{child}.{name}: duplicate settings field")
                chosen[name] = entry
    if "provider" in policy:
        for name, entry in provider.resolve(row, policy["provider"], proof, native_type):
            if name in chosen:
                raise ValueError(f"{name}: duplicate settings field")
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
            if type(value["operand"]) is float:
                if not isinstance(rule, dict) or rule.keys() != {"key", "rule"} or rule["key"] != value["key"]:
                    raise ValueError(f"{declaring}.{name}: review exact setting key")
                kind = native_type(value, rule["rule"])
                chosen[name] = dict(group=None, keys=[value["key"]], types=[kind], defaults=[value["operand"]],
                                    bounds=value["bounds"], declaring=declaring)
                continue
            chosen[name] = dict(group=None, keys=[name], types=[native_type(value, rule)], defaults=[value["operand"]])
    for name, field in select_reviewed_leaves(owner, row, policy.get("reviewed_leaves", {})):
        if name in chosen:
            raise ValueError(f"{owner}.{name}: duplicate settings field")
        chosen[name] = field
    for source in ("static_specs", "ranged_static_specs"):
        for name, field in port_config_static.select(owner, row, policy.get(source, {}), native_type, source=source):
            if name in chosen:
                raise ValueError(f"{owner}.{name}: duplicate settings field")
            chosen[name] = field
    for name, binding in policy.get("startup_scalars", {}).items():
        if name in chosen:
            raise ValueError(f"{owner}.{name}: duplicate startup setting")
        chosen[name] = startup_scalar(owner, row, name, binding)
        if "startup_reader" in policy:
            if chosen[name]["types"] not in (["bool"], ["i32"], ["i64"], ["f64"]):
                raise ValueError(f"{name}: unsupported TOML scalar type")
            chosen[name]["startup_reader"] = "toml"
    for name, field in port_config_fields.select(row, policy.get("literals", {}), LIMITS):
        if name in chosen:
            raise ValueError(f"{name}: duplicate settings field")
        chosen[name] = dict(field, declaring=owner)
    if not chosen:
        raise ValueError("select at least one settings field")
    if "blocks" in policy:
        port_settings_probe.bind(chosen, policy, set(report["blockstates"]))
    return chosen


def check_update(before, after):
    for name in sorted(before.keys() | after.keys()):
        if name not in before or name not in after:
            raise ValueError(f"review new or retired settings field {name}")
        provider.check_lists(name, before[name], after[name])
        old, new = before[name], after[name]
        identity = ("group", "label", "descriptor", "factory", "parameters")
        if "config_path" in old or "config_path" in new:
            identity += ("declaring", "keys", "types", "config_path", "builder", "spec", "startup")
        if "bounds" in old or "bounds" in new:
            identity += ("declaring", "keys", "types", "bounds")
        if any(old.get(key) != new.get(key) for key in identity):
            raise ValueError(f"review reclassified settings field {name}")
        if old["group"] and any(a > b for a, b in zip(old["defaults"], new["defaults"], strict=True)):
            raise ValueError(f"review saved data before reducing {name}")


def module(chosen):
    lines = ["// Generated by scripts/port_settings.py from reviewed release defaults."]
    if any(row.get("startup_reader") for row in chosen.values()):
        lines.extend(("", "pub(crate) use moddedmc_startup_settings::StartupScalar;", ""))
    elif any(row.get("startup") for row in chosen.values()):
        lines.extend((
            "",
            "#[derive(Clone, Copy)]",
            "pub(crate) struct StartupScalar<T> {",
            "    pub(crate) section: &'static [&'static str],",
            "    pub(crate) key: &'static str,",
            "    pub(crate) default: T,",
            "    pub(crate) bounds: Option<(T, T)>,",
            "}",
            "",
        ))
    names = set()
    previous = None
    for field, row in sorted(chosen.items(), key=lambda pair: (pair[1]["group"] or "", pair[0])):
        name = re.sub(r"(?<=[a-z0-9])(?=[A-Z])", "_", field).upper()
        emitted = {name, name + "_MIN", name + "_MAX"} if "bounds" in row and not row.get("startup") else {name}
        if not re.fullmatch(r"[A-Z][A-Z0-9_]*", name) or emitted & names:
            raise ValueError(f"invalid or ambiguous settings identifier {field}")
        names.update(emitted)
        values = [str(v).lower() for v in row["defaults"]]
        if row["group"]:
            if previous != row["group"]:
                previous = row["group"]
                lines.extend(["", "// " + ", ".join(row["keys"])])
            if "&[&str]" in row["types"]:
                lines.append(provider.render_lists(name, row))
                continue
        if len(values) > 1:
            kind, title = "(" + ", ".join(row["types"]) + ")", "(" + ", ".join(values) + ")"
        else:
            kind, title = row["types"][0], values[0]
        if row.get("startup"):
            *section, leaf = row["config_path"]
            limits = "None"
            if "bounds" in row:
                low, high = row["bounds"]
                limits = f"Some(({low}, {high}))"
            lines.extend((
                f"pub(crate) const {name}: StartupScalar<{kind}> = StartupScalar {{",
                f"    section: &{json.dumps(section)},",
                f"    key: {json.dumps(leaf)},",
                f"    default: {title},",
                f"    bounds: {limits},",
                "};",
            ))
            continue
        lines.append(f"pub(crate) const {name}: {kind} = {title};")
        if "bounds" in row:
            low, high = row["bounds"]
            lines.extend((f"pub(crate) const {name}_MIN: {kind} = {low};",
                          f"pub(crate) const {name}_MAX: {kind} = {high};"))
    return ("\n".join(lines) + "\n").encode()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    destination = parser.add_mutually_exclusive_group()
    destination.add_argument("--port", type=Path, help="select using settings-rules.json")
    destination.add_argument("--source-facades", action="store_true",
                             help="include literal cross-loader arguments in read-only inspection")
    parser.add_argument("--provider", type=Path, help="verify and capture an exact library settings release")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--write", action="store_true", help="create a new reviewed module")
    mode.add_argument("--check", action="store_true")
    mode.add_argument("--scenario", type=Path, help="create a block settings and restart check")
    args = parser.parse_args()
    if (args.write or args.check or args.scenario or args.provider) and not args.port:
        parser.error("expected --port")
    try:
        report = scan(args.jar, source_facades=args.source_facades)
        if not args.port:
            del report["blockstates"]
            print(json.dumps(report, indent=2, sort_keys=True))
            return 0
        rules = safe_path(args.port / "settings-rules.json")
        policy = decode(rules.read_bytes(), rules)[0]
        outputs = {}
        proof = None
        if args.provider:
            if not isinstance(policy, dict) or "provider" not in policy or not isinstance(policy.get("owner"), str):
                raise ValueError("expected a reviewed provider policy and owner")
            owner = report["owners"].get(policy["owner"])
            if not owner:
                raise ValueError("missing provider settings owner")
            proof = provider.capture(args.provider, owner, policy["provider"])
            outputs[args.port / provider.RECEIPT] = provider.encode(proof)
        elif isinstance(policy, dict) and "provider" in policy:
            proof = provider.load(args.port)
        chosen = select(report, policy, proof=proof)
        outputs[args.port / OUTPUT] = module(chosen)
        changes = changed_files(outputs, {}, args.write)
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
