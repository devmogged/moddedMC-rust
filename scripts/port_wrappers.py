"""Resolve common registry wrappers from their argument flow and returned holder."""

import re
from collections import defaultdict

from port_classfile import initializers

LOCATION = "net/minecraft/resources/ResourceLocation"
PUZZLES = "fuzs/puzzleslib/api/init/v3/registry/RegistryManager"
NEO = "net/neoforged/neoforge/registries/DeferredRegister"
STRING = "Ljava/lang/String;"
SUPPLIER = "Ljava/util/function/Supplier;"
ITEM = "Lnet/neoforged/neoforge/registries/DeferredItem;"
HOLDER = "Lnet/neoforged/neoforge/registries/DeferredHolder;"
DEFERRED_BLOCK = "net/neoforged/neoforge/registries/DeferredBlock"
REFERENCE = "Lnet/minecraft/core/Holder$Reference;"
PATH = ("INVOKEVIRTUAL", LOCATION, "getPath", "()" + STRING)
PARAMS = f"({STRING}{SUPPLIER})"


def location_namespace(call, methods):
    """Follow only immutable path forwarding to ResourceLocation.fromNamespaceAndPath."""
    for _ in range(4):
        if call[0] != "INVOKESTATIC" or call[3] != f"({STRING})L{LOCATION};":
            break
        body = methods.get(call[1:], [])
        if (len(body) == 4 and body[0][0] == "STRING" and body[1:] == [
                ("ALOAD_0",), ("INVOKESTATIC", LOCATION, "fromNamespaceAndPath",
                               f"({STRING}{STRING})L{LOCATION};"), ("ARETURN",)]):
            return body[0][1]
        if len(body) != 3 or body[0] != ("ALOAD_0",) or body[2] != ("ARETURN",):
            break
        call = body[1]


def constants(methods, owner):
    values = defaultdict(list)
    for code in initializers(methods):
        for i, op in enumerate(code):
            if (op[0] != "PUTSTATIC" or op[3] != f"L{owner};"
                    or (op[1], "<constant>", op[2]) not in methods):
                continue
            value = None
            if i >= 2 and code[i - 2][0] == "STRING":
                literal, call = code[i - 2][1], code[i - 1]
                if owner == LOCATION and (ns := location_namespace(call, methods)):
                    value = ns, literal
                elif owner == PUZZLES and call == ("INVOKESTATIC", PUZZLES, "from", f"({STRING})L{PUZZLES};"):
                    if literal != "minecraft" and re.fullmatch("[a-z0-9_.-]+", literal):
                        value = literal
            values[op[1:]].append(value)
    return {k: v[0] for k, v in values.items() if len(v) == 1 and v[0]}


def puzzles_items(methods):
    registries = constants(methods, PUZZLES)
    if not registries:
        return
    for code in initializers(methods):
        for i, call in enumerate(code):
            if i < 3 or call != ("INVOKEINTERFACE", PUZZLES, "registerItem", PARAMS + REFERENCE):
                continue
            field, key, factory = code[i-3:i]
            if (field[0] == "GETSTATIC" and field[1:] in registries and key[0] == "STRING"
                    and factory[0] == "SUPPLIER"):
                yield registries[field[1:]], key[1], factory[1:], []


def tab_registries(methods, registers):
    """A literal string, supplier and creative groups forwarded to DeferredRegister.Items."""
    wrappers = {}
    for key, body in methods.items():
        if (len(body) != 12 or body[0][0] != "GETSTATIC" or body[0][1:] not in registers
                or (body[0][1], "<constant>", body[0][2]) not in methods
                or not key[2].startswith(f"({STRING}{SUPPLIER}[L") or not key[2].endswith(";)" + ITEM)):
            continue
        if (body[1:5] == [("ALOAD_0",), ("ALOAD_1",), ("INVOKEVIRTUAL", NEO + "$Items", "register",
                                                       PARAMS + ITEM), ("ASTORE_3",)]
                and body[5][0] == "GETSTATIC" and body[5][3] == "Ljava/util/LinkedHashMap;"
                and body[6:] == [("ALOAD_3",), ("ALOAD_2",), ("INVOKEVIRTUAL", "java/util/LinkedHashMap",
                                 "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;"),
                                 ("POP",), ("ALOAD_3",), ("ARETURN",)]):
            wrappers[key] = registers[body[0][1:]]
    return wrappers


def group_end(code, start):
    """Skip a complete array literal of static group constants, with no arbitrary instructions."""
    if start + 1 >= len(code) or code[start][0] != "INT" or code[start+1][0] != "ANEWARRAY":
        return
    count = int(code[start][1])
    end = start + 2 + 4 * count
    if not 0 <= count <= 64 or end >= len(code):
        return
    for n in range(count):
        i = start + 2 + n * 4
        if (code[i:i+2] != [("DUP",), ("INT", str(n))] or code[i+2][0] != "GETSTATIC"
                or code[i+2][3] != f"L{code[start+1][1]};" or code[i+3] != ("AASTORE",)):
            return
    return end


def tab_items(methods, registers):
    wrappers = tab_registries(methods, registers)
    if not wrappers:
        return
    for code in initializers(methods):
        for i, op in enumerate(code):
            if i == 0 or op[0] != "SUPPLIER" or code[i-1][0] != "STRING":
                continue
            end = group_end(code, i+1)
            if end and code[end][0] == "INVOKESTATIC" and (ns := wrappers.get(code[end][1:])):
                yield ns, code[i-1][1], op[1:], []


def tab_blocks(methods, registers):
    """A captured block holder supplies both the item name and the constructor argument."""
    wrappers = tab_registries(methods, registers)
    blocks = {}
    for key, body in methods.items():
        if (len(body) != 10 or body[8][0] != "INVOKESTATIC" or body[8][1:] not in wrappers
                or body[6][0] != "CAPTURE"):
            continue
        ns = wrappers[body[8][1:]]
        if (key[2] == body[8][3].replace(STRING + SUPPLIER, f"L{DEFERRED_BLOCK};", 1)
                and body[:6] == [("ALOAD_0",), ("INVOKEVIRTUAL", DEFERRED_BLOCK, "getRegisteredName", "()" + STRING),
                                 ("NAMESPACE_PREFIX", ns), ("EMPTY_STRING",),
                                 ("INVOKEVIRTUAL", "java/lang/String", "replaceFirst", f"({STRING}{STRING}){STRING}"),
                                 ("ALOAD_0",)]
                and body[7] == ("ALOAD_1",) and body[9] == ("ARETURN",)):
            blocks[key] = ns, methods.get(body[6][1:], [])
    result = defaultdict(list)
    if blocks:
        for code in initializers(methods):
            for i, op in enumerate(code):
                if op[0] != "GETSTATIC" or op[3] != f"L{DEFERRED_BLOCK};":
                    continue
                end = group_end(code, i+1)
                if end and code[end][0] == "INVOKESTATIC" and code[end][1:] in blocks:
                    result[op[1:]].append(blocks[code[end][1:]])
    return result


def locations(methods, registers):
    """A wrapper uses a static resource's path and the namespace of its own registry."""
    names = constants(methods, LOCATION)
    if not names:
        return
    for code in initializers(methods):
        for i, call in enumerate(code):
            if (i < 2 or call[0] != "INVOKESTATIC" or call[3] != f"(L{LOCATION};{SUPPLIER}){SUPPLIER}"
                    or code[i-2][0] != "GETSTATIC" or code[i-1][0] != "SUPPLIER"):
                continue
            body = methods.get(call[1:], [])
            if (len(body) < 6 or body[0][0] != "GETSTATIC" or body[0][1:] not in registers
                    or (body[0][1], "<constant>", body[0][2]) not in methods
                    or body[1:5] != [("ALOAD_0",), PATH, ("ALOAD_1",),
                                     ("INVOKEVIRTUAL", NEO, "register", PARAMS + HOLDER)]):
                continue
            if body[5:] != [("ARETURN",)] and not creative_set(body[5:]):
                continue
            name = names.get(code[i-2][1:])
            if name and name[0] == registers[body[0][1:]]:
                field = code[i+1][1:] if i+1 < len(code) and code[i+1][0] == "PUTSTATIC" else None
                yield name[0], name[1], code[i-1][1:], field


def creative_set(tail):
    return (len(tail) == 7 and tail[0] == ("ASTORE_2",) and tail[1][0] == "GETSTATIC"
            and tail[1][3] == "Ljava/util/LinkedHashSet;" and tail[2] == ("ALOAD_2",)
            and tail[3] == ("INVOKEVIRTUAL", "java/util/LinkedHashSet", "add", "(Ljava/lang/Object;)Z")
            and tail[4:] == [("POP",), ("ALOAD_2",), ("ARETURN",)])
