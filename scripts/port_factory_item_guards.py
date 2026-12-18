"""Trace the exclusive branch of a literal side list in a block-to-item registration pass."""

import re
from collections import Counter

from port_factory_variants import LOCATION, REFERENCE, STRING, SUPPLIER, holders

ITEM = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "ITEM",
        "Lnet/minecraft/core/DefaultedRegistry;")
ID_PATH = ("INVOKEVIRTUAL", LOCATION[1:-1], "getPath", "()" + STRING)
HAS_NEXT = ("INVOKEINTERFACE", "java/util/Iterator", "hasNext", "()Z")
NEXT = ("INVOKEINTERFACE", "java/util/Iterator", "next", "()Ljava/lang/Object;")
CONTAINS = ("INVOKEINTERFACE", "java/util/List", "contains", "(Ljava/lang/Object;)Z")


def item_holders(methods):
    for (owner, name, desc), code in methods.items():
        if (name != "<clinit>" or desc != "()V" or ITEM not in code
                or any(op[0] in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
                       or op[0].startswith(("IF", "GOTO")) for op in code)):
            continue
        writes = Counter(op[1:] for op in code if op[0] == "PUTSTATIC")
        final = {(owner, *op[1:]) for op in methods.get((owner, "<fields>", "-"), ()) if op[0] == "STATIC"}
        for _, field, namespace in holders(code, {f for f in final if writes[f] == 1}, ITEM):
            yield field, namespace


def item_registration(body, caller, registry, entry):
    """Confirm that the guarded call forwards the same entry's path to the item registry."""
    if body[:4] == [("STATIC",), ("LOAD", "1"), ("IFNONNULL", "3"), ("RETURN",)]:
        ops = body[4:]
    elif body and body[0] == ("STATIC",):
        ops = body[1:]
    else:
        return
    if not (len(ops) == 9 and ops[:5] == [
            ("LOAD", "0"), ("LOAD", "1"), ("INVOKEINTERFACE", entry[1:-1], "getId", "()" + LOCATION),
            ID_PATH, ("LOAD", "1")]):
        return
    handle = ops[5]
    if (len(handle) == 7 and handle[:5] == ("LAMBDA", "get", f"({entry}){SUPPLIER}", "STATIC", caller)
            and re.fullmatch(rf"\({re.escape(entry)}\){REFERENCE}", handle[6])
            and "?" not in handle and ops[6:] == [
                ("INVOKEINTERFACE", registry[1:-1], "register", f"({STRING}{SUPPLIER}){entry}"), ("POP",), ("RETURN",)]):
        return handle[4:]


def loop(code, start, source, mask, entry):
    """A single iterator, an exact membership test, and its unambiguous bypass edge."""
    if len(code) - start < 22:
        return
    ops = code[start:start + 22]
    if ops[:3] != [("GETSTATIC", *source),
                   ("INVOKEINTERFACE", source[2][1:-1], "getEntries", "()Ljava/util/Collection;"),
                   ("INVOKEINTERFACE", "java/util/Collection", "iterator", "()Ljava/util/Iterator;")]:
        return
    if ops[3][0] != "STORE" or ops[10][0] != "STORE":
        return
    iterator, current = ("LOAD", ops[3][1]), ("LOAD", ops[10][1])
    if (iterator == current or ops[4:6] != [iterator, HAS_NEXT]
            or ops[7:11] != [iterator, NEXT, ("CHECKCAST", entry[1:-1]), ("STORE", current[1])]):
        return
    if ops[11:16] != [("GETSTATIC", *mask), current,
                      ("INVOKEINTERFACE", entry[1:-1], "getId", "()" + LOCATION), ID_PATH, CONTAINS]:
        return
    again = ("GOTO", str(start + 4))
    if ops[16:18] == [("IFEQ", str(start + 18)), again]:
        call_start = start + 18
    elif ops[16] == ("IFNE", str(start + 4)):
        call_start = start + 17
    else:
        return
    dest, same, call, back = code[call_start:call_start + 4]
    stop = call_start + 4
    if (dest[0] != "GETSTATIC" or same != current or call[0] != "INVOKESTATIC" or back != again
            or ops[6] != ("IFEQ", str(stop)) or stop >= len(code)):
        return
    # A jump elsewhere in the same method cannot enter after the membership test.
    for i, op in enumerate(code):
        if start <= i < stop:
            continue
        if op[0] in {"TABLESWITCH", "LOOKUPSWITCH", "JSR", "JSR_W", "RET"}:
            return
        if op[0].startswith(("IF", "GOTO")):
            target = int(op[1])
            if not 0 <= target < len(code) or start < target < stop:
                return
    return dest[1:], call[1:], start + 15, call_start + 2


def guarded_items(families, methods, hashes):
    masks = {}
    for family in families:
        append = family.get("side_list_append")
        if not append:
            continue
        entry = family["register"][2].rpartition(")")[2]
        for variant in family["variants"]:
            key = variant["id"]
            namespace, path = key.split(":")
            mask = family["registry"], append["field"], entry, namespace
            matched = masks.setdefault(mask, set())
            if variant["arguments"][append["argument"]] == path:
                matched.add(key)
    if not masks:
        return []
    destinations = set(item_holders(methods))
    guards = []
    for caller, body in sorted(methods.items()):
        if not body or body[0] != ("STATIC",):
            continue
        ops = body[1:]  # Table jump offsets count instructions, not the metadata token.
        for i, op in enumerate(ops):
            for source, mask, entry, namespace in sorted(masks):
                if op != ("GETSTATIC", *source):
                    continue
                hit = loop(ops, i, source, mask, entry)
                if not hit:
                    continue
                item, helper, test_at, register_at = hit
                if ((item, namespace) not in destinations or helper[0] != caller[0]
                        or helper[2] != f"({item[2]}{entry})V"):
                    continue
                target = item_registration(methods.get(helper, ()), helper[0], item[2], entry)
                source_sha = hashes.get(("class", caller[0] + ".class"))
                if target and source_sha:
                    guards.append(dict(kind="skip_if_id_path_in_list", caller=caller, source_sha256=source_sha,
                                       block_registry=source, item_registry=item, path_list=mask, helper=helper,
                                       item_factory=target, test_at=test_at, register_at=register_at,
                                       matched_ids=sorted(masks[source, mask, entry, namespace])))
    return guards
