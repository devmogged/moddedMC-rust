"""Recognize Create Registrate item builders in a static registration index."""

import re

CREATE = "com/simibubi/create/Create"
REGISTRATE = "com/simibubi/create/foundation/data/CreateRegistrate"
API = "com/tterrag/registrate"
BUILDER = API + "/builders/ItemBuilder"
ENTRY = API + "/util/entry/ItemEntry"
TAG = "Lnet/minecraft/tags/TagKey;"
ITEM = ("INVOKEVIRTUAL", REGISTRATE, "item",
        f"(Ljava/lang/String;L{API}/util/nullness/NonNullFunction;)L{BUILDER};")
PROPERTIES = ("INVOKEVIRTUAL", BUILDER, "properties",
              f"(L{API}/util/nullness/NonNullUnaryOperator;)L{BUILDER};")
TAGS = ("INVOKEVIRTUAL", BUILDER, "tag", f"([{TAG})L{BUILDER};")
REGISTER = ("INVOKEVIRTUAL", BUILDER, "register", f"()L{ENTRY};")


def registries(initializers):
    """Follow a literal CreateRegistrate.create call through the standard tab and tooltip setup."""
    result, aliases = {}, {}
    for code in initializers:
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC" or op[3] != f"L{REGISTRATE};" or i == 0:
                continue
            if code[i - 1] == ("INVOKESTATIC", CREATE, "registrate", f"()L{REGISTRATE};"):
                # Create.registrate guards callers by package before returning its REGISTRATE field.
                if op[1].startswith("com/simibubi/create/"):
                    aliases[op[1:]] = (CREATE, "REGISTRATE", op[3])
                continue
            end = i
            if (end >= 2 and code[end - 2][0] == "FACTORY"
                    and code[end - 1] == ("INVOKEVIRTUAL", REGISTRATE, "setTooltipModifierFactory",
                                           f"(Ljava/util/function/Function;)L{REGISTRATE};")):
                end -= 2
            if end >= 4 and code[end - 4:end] == [
                ("ACONST_NULL",), ("CHECKCAST",),
                ("INVOKEVIRTUAL", REGISTRATE, "defaultCreativeTab",
                 f"(Lnet/minecraft/resources/ResourceKey;)L{API}/AbstractRegistrate;"),
                ("CHECKCAST",),
            ]:
                end -= 4
            if (end >= 2 and code[end - 2][0] == "STRING"
                    and code[end - 1] == ("INVOKESTATIC", REGISTRATE, "create",
                                           f"(Ljava/lang/String;)L{REGISTRATE};")):
                ns = code[end - 2][1]
                if ns != "minecraft" and re.fullmatch("[a-z0-9_.-]+", ns):
                    result[op[1:]] = ns
    for field, source in aliases.items():
        if source in result:
            result[field] = result[source]
    return result


def tag_array(code, i):
    """Only accept an array literal of tag fields. Tags themselves come from release data."""
    if i + 1 >= len(code) or code[i][0] != "INT" or code[i + 1] != ("ANEWARRAY", TAG[1:-1]):
        return None
    count = int(code[i][1])
    if not 0 <= count <= 64:
        return None
    i += 2
    for index in range(count):
        if i + 3 >= len(code) or code[i:i + 2] != [("DUP",), ("INT", str(index))] or code[i + 2][0] != "GETSTATIC":
            return None
        i += 3
        if code[i][0] == "GETFIELD":
            i += 1
        if code[i - 1][3] != TAG or i >= len(code) or code[i] != ("AASTORE",):
            return None
        i += 1
    return i


def builder(code, i):
    properties = []
    while i < len(code):
        if code[i] == REGISTER:
            return properties
        if code[i][0] == "FACTORY" and i + 1 < len(code) and code[i + 1] == PROPERTIES:
            properties.append(code[i][1:])
            i += 2
            continue
        end = tag_array(code, i)
        if end is None or end >= len(code) or code[end] != TAGS:
            break
        i = end + 1
    return None


def declarations(methods, initializers):
    registers = registries(initializers)
    if not registers:
        return
    # A helper may supply the holder, constructor and an optional tag vararg.
    helpers = {}
    for key, body in methods.items():
        if (len(body) in (6, 8) and body[0][0] == "GETSTATIC" and body[1] == ("ALOAD_0",)
                and body[2][0] == "FACTORY" and body[3] == ITEM and body[-2:] == [REGISTER, ("ARETURN",)]
                and body[4:-2] in ([], [("ALOAD_1",), TAGS])):
            args = "[" + TAG if len(body) == 8 else ""
            if key[2] == f"(Ljava/lang/String;{args})L{ENTRY};":
                helpers[key] = (body[0][1:], body[2][1:])
    for code in initializers:
        for i, op in enumerate(code):
            if op[0] != "STRING" or not re.fullmatch(r"[a-z0-9_./-]+", op[1]):
                continue
            if (i > 0 and i + 2 < len(code) and code[i - 1][0] == "GETSTATIC"
                    and code[i + 1][0] == "FACTORY" and code[i + 2] == ITEM):
                holder, factory = code[i - 1][1:], code[i + 1][1:]
                properties = builder(code, i + 3)
            elif helpers and i + 1 < len(code):
                end = i + 1 if code[i + 1][0] == "INVOKESTATIC" else tag_array(code, i + 1)
                if end is None or end >= len(code) or code[end][0] != "INVOKESTATIC" or code[end][1:] not in helpers:
                    continue
                holder, factory = helpers[code[end][1:]]
                properties = []
            else:
                continue
            if holder in registers:
                yield registers[holder], op[1], factory, properties
