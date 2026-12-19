"""Trace literal primitive calls to packaged cross-loader settings interfaces."""

import hashlib
import math
import re
import zipfile

from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS, OWNER

STRING = "Ljava/lang/String;"
KEY = re.compile(r"[A-Za-z_][A-Za-z_0-9]{0,127}")
BOUNDED_PATH = re.compile(r"[A-Za-z0-9_-]+(?:/[A-Za-z0-9_-]+)*\.toml")
TYPES = (("defineBoolean", "Z", "BooleanValue", "INT"),
         ("defineInt", "III", "IntValue", "INT"),
         ("defineDouble", "DDD", "DoubleValue", "DOUBLE"))


def reference(kind):
    if kind.startswith("L") and kind.endswith(";") and OWNER.fullmatch(kind[1:-1]):
        return kind[1:-1]
    return None


def call(op, owner, name, args):
    if (len(op) == 4 and op[:3] == ("INVOKEINTERFACE", owner, name) and op[3].startswith(args)
            and (target := reference(op[3][len(args):]))):
        return target
    return None


def bootstrap(code):
    if (not 18 <= len(code) <= 4096 or code[0] != ("STATIC",) or len(code[1]) != 4
            or code[1][0] != "GETSTATIC" or not OWNER.fullmatch(code[1][1]) or not KEY.fullmatch(code[1][2])
            or not (platform := reference(code[1][3])) or not (helper := call(code[2], platform, "getConfigHelper", "()"))
            or len(code[3]) != 2 or code[3][0] != "STRING" or not BOUNDED_PATH.fullmatch(code[3][1])
            or len(code[3][1]) > 256 or not (builder := call(code[4], helper, "commonBuilder", f"({STRING})"))
            or code[5] != ("STORE", "0")):
        return None
    return builder, helper, platform, code[3][1]


def forwarded(caller, helper, recipe, tables, primitive, builder):
    if len(recipe) != 4 or recipe[:2] != ("INVOKESTATIC", caller) or not KEY.fullmatch(recipe[2]):
        return False
    direct = helper[3]
    if recipe[3] != f"(L{builder};{direct[1:]}":
        return False
    slots = range(2 + len(primitive)) if primitive[0] != "D" else (0, 1, 2, 4, 6)
    return tables.get(recipe[1:]) == [
        ("STATIC",), *(("LOAD", str(slot)) for slot in slots), helper, ("ARETURN",),
    ]


def literals(owner, code, tables):
    """Accept a complete one-local script, not isolated calls inside a branch."""
    root = bootstrap(code)
    if not root:
        return None
    builder, helper, platform, config = root
    field_owner = code[1][1]
    required_owners = {owner, builder, helper, platform, field_owner}
    if len(required_owners) != 5 or any(n.startswith(("java/", "net/minecraft/")) for n in required_owners):
        return None
    load = ("LOAD", "0")
    push = ("INVOKEINTERFACE", builder, "push", f"({STRING})V")
    pop = ("INVOKEINTERFACE", builder, "pop", "()V")
    build = ("INVOKEINTERFACE", builder, "build", "()V")
    if code[-3:] != [load, build, ("RETURN",)]:
        return None
    declarations = {op[1:] for op in (code[2], code[4], build)}
    scopes, paths, fields, seen_sections, rows = [], set(), set(), set(), []
    i = 6
    while i < len(code) - 3:
        if code[i] != load or i + 2 >= len(code):
            return None
        token = code[i+1]
        if token == pop:
            if not scopes:
                return None
            scopes.pop()
            declarations.add(pop[1:])
            i += 2
            continue
        if len(token) != 2 or token[0] != "STRING" or not KEY.fullmatch(token[1]):
            return None
        if code[i+2] == push:
            scopes.append(token[1])
            if len(scopes) > 8 or tuple(scopes) in seen_sections or tuple(scopes) in paths:
                return None
            seen_sections.add(tuple(scopes))
            declarations.add(push[1:])
            i += 3
            continue
        path = (*scopes, token[1])
        for name, primitive, wrapper, number in TYPES:
            end = i + 2 + len(primitive)
            if end + 1 >= len(code) - 3:
                continue
            args = code[i+2:end]
            write = code[end+1]
            result = f"L{helper}${wrapper};"
            direct = ("INVOKEINTERFACE", builder, name, f"({STRING}{primitive}){result}")
            invocation = code[end]
            if (len(write) != 4 or write[:2] != ("PUTSTATIC", owner) or write[3] != result
                    or any(len(op) != 2 or op[0] != number for op in args)
                    or not (invocation == direct or forwarded(owner, direct, invocation, tables, primitive, builder))):
                continue
            if not KEY.fullmatch(write[2]) or write[2] in fields or path in paths or path in seen_sections:
                return None
            try:
                values = [(float if number == "DOUBLE" else int)(a[1]) for a in args]
            except ValueError:
                return None
            if (number == "DOUBLE" and not all(map(math.isfinite, values))
                    or number == "INT" and any(not -(2**31) <= n < 2**31 for n in values)
                    or primitive == "Z" and values[0] not in (0, 1)
                    or len(values) == 3 and not values[1] <= values[0] <= values[2]):
                return None
            rows.append(dict(path=path, field=write[2], operand=bool(values[0]) if primitive == "Z" else values[0],
                             bounds=values[1:], declaration=direct[1:],
                             wrapper=invocation[1:] if invocation != direct else None))
            declarations.add(direct[1:])
            fields.add(write[2])
            paths.add(path)
            i = end + 2
            break
        else:
            return None
    if scopes or i != len(code) - 3 or not any(row["wrapper"] for row in rows):
        return None
    return dict(config_path=config, rows=rows), declarations, required_owners, code[1][1:]
