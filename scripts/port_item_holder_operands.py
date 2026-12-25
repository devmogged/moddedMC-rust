"""Review a directly stored item-registry reference; never generate gameplay.

Accept only literal Chameleon ITEM sites in one initializer, including an
explicit null. This records reference identity and the properties operand, not
loader execution, computed IDs, or everything a constructed item does.
"""

import argparse
import hashlib
import json
import re
import zipfile
from collections import Counter
from pathlib import Path

from port_classfile import constructor
from port_crop_interactions import versioned_classes
from port_factory_crafting_serializers import CHAMELEON, REGISTER, SERVICE
from port_factory_named_sources import sealed_initializer
from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS
from port_factory_variants import REFERENCE, SUPPLIER, holders
from port_items import PROPS
from port_jar import Release, identifier

ITEM = "net/minecraft/world/item/Item"
ITEMS = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "ITEM",
         "Lnet/minecraft/core/DefaultedRegistry;")
ENTRY = REGISTER[2].rpartition(")")[2]
MAKE = f"({ENTRY}L{PROPS};)V"
STACK = ("INVOKEVIRTUAL", PROPS, "stacksTo", f"(I)L{PROPS};")
API = {SERVICE[1], SERVICE[3][1:-1], CHAMELEON, ENTRY[1:-1]}
VANILLA = {ITEM, PROPS, ITEMS[1], ITEMS[3][1:-1], "net/minecraft/core/Registry"}


def registration_sites(tables, sites):
    """Count observed literal starts even if a later supplier or holder is unresolved."""
    counts, candidates = Counter(), []
    for caller in tables:
        if caller[1:] != ("<clinit>", "()V"):
            continue
        body, finals = sealed_initializer(tables, sites, caller)
        if any(op[0].endswith("RETURN") for op in body[1:-1]):
            continue
        roots = {field: (start, ns) for start, field, ns in holders(body, finals, ITEMS)
                 if field[2] == f"L{CHAMELEON};"}
        for i, (read, key) in enumerate(zip(body, body[1:])):
            if (read[0] != "GETSTATIC" or read[1:] not in roots or key[0] != "STRING"
                    or not all(identifier(part) for part in key[1].split("/"))):
                continue
            start, ns = roots[read[1:]]
            if i <= start:
                continue
            item_id = f"{ns}:{key[1]}"
            counts[item_id] += 1
            if body[start - 4] != SERVICE or i + 5 > len(body):
                continue
            handle, call, target = body[i + 2:i + 5]
            if (len(handle) != 7 or handle[:5] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC", caller[0])
                    or not re.fullmatch(rf"\(\){REFERENCE}", handle[6]) or "?" in handle
                    or ("SAM", str(i + 1), "()Ljava/lang/Object;", handle[6]) not in sites.get(caller, ())
                    or call != ("INVOKEINTERFACE", *REGISTER) or target[0] != "PUTSTATIC"
                    or target[3] != ENTRY or target[1:] not in finals):
                continue
            candidates.append((item_id, caller, i, read[1:], target[1:], handle[4:]))
    return [row for row in candidates if counts[row[0]] == 1]


def allocation(factory, code):
    """Recognize a holder/null followed by exactly one fresh vanilla properties chain."""
    owner = factory[2][3:-1]
    if (len(code) != 11 or code[:3] != [("STATIC",), ("NEW", owner), ("DUP",)]
            or code[4:7] != constructor(PROPS) or code[8:] != [
                STACK, ("INVOKESPECIAL", owner, "<init>", MAKE), ("ARETURN",)]):
        return
    operand, limit = code[3], code[7]
    if (operand != ("ACONST_NULL",)
            and (len(operand) != 4 or operand[0] != "GETSTATIC" or operand[3] != ENTRY or "?" in operand)):
        return
    if (len(limit) == 2 and limit[0] == "INT" and re.fullmatch(r"[1-9][0-9]?", limit[1])
            and 1 <= int(limit[1]) <= 64):
        return owner, operand[1:] or None, int(limit[1])


def final_assignment(tables, sites, owner):
    """The admitted direct Item constructor stores the same argument into its final field."""
    frame = owner, "<init>", MAKE
    code = tables.get(frame, [])
    if (len(code) != 8 or code[:6] != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"),
            ("INVOKESPECIAL", ITEM, "<init>", f"(L{PROPS};)V"), ("LOAD", "0"), ("LOAD", "1")]
            or code[-1] != ("RETURN",) or len(code[6]) != 4
            or code[6][:2] != ("PUTFIELD", owner) or code[6][3] != ENTRY or "?" in code[6]
            or (owner, "<type>", ITEM) not in tables
            or ("PUBLIC",) not in sites.get(frame, ())
            or ("CLASS",) not in sites.get((owner, "<factory-service>", "-"), ())):
        return
    field = code[6][1:]
    if ("INSTANCE", *field[1:]) not in tables.get((owner, "<fields>", "-"), ()):
        return
    if sum(op == ("PUTFIELD", *field) for (cls, _, _), body in tables.items()
           if cls == owner for op in body) == 1:
        return field


def link(rows, allocations, tables, sites, hashes):
    by_field = {row[4]: row for row in rows}
    result = {}
    for row in rows:
        name, caller, at, registry, holder, factory = row
        if not (made := allocations.get(factory)):
            continue
        owner, dependency, limit = made
        if not (field := final_assignment(tables, sites, owner)):
            continue
        target = by_field.get(dependency) if dependency else None
        if dependency and (not target or target[1] != caller or target[2] >= at or target[3] != registry):
            continue
        used = {caller[0], owner, *API}
        seals = {cls: hashes.get(("class", cls + ".class")) for cls in sorted(used)}
        if not all(seals.values()):
            continue
        result[name] = dict(registration_field=holder, register_instruction=at + 2, registry=registry,
                            factory=factory, constructor=(owner, "<init>", MAKE), stored_field=field,
                            reference_id=target[0] if target else None, reference_holder=dependency,
                            stacks_to_operand=limit, class_sources=seals,
                            status="source_only", runtime="not_evaluated", native_generation="not_generated")
    return result


def is_api(tables, sites, signatures):
    create = (SERVICE[3][1:-1], "create", f"(Lnet/minecraft/core/Registry;Ljava/lang/String;)L{CHAMELEON};")
    return (("STATIC", *SERVICE[2:]) in tables.get((SERVICE[1], "<fields>", "-"), ())
            and all(("INTERFACE",) in sites.get((name, "<factory-service>", "-"), ()) for name in API - {SERVICE[1]})
            and all(signatures.get(key) == [("INTERFACE_INSTANCE",)] for key in (create, REGISTER)))


def scan(path):
    release = Release(path, normalize=False)
    result = dict(archive_sha256=release.sha256, item_holder_operands={})
    shadows = versioned_classes(release.hashes)
    if shadows & (API | VANILLA) or any(("class", c + ".class") in release.hashes for c in VANILLA):
        return result
    with zipfile.ZipFile(path) as archive:
        owners = set()
        for member in archive.infolist():
            name = member.filename
            if not name.endswith(".class") or name.startswith("META-INF/") or member.file_size > MAX_RECEIVER_CLASS:
                continue
            raw = archive.read(member)
            if not (CHAMELEON.encode() in raw and ITEMS[1].encode() in raw and b"ITEM" in raw):
                continue
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("class", name)):
                raise ValueError("release changed during holder factory analysis")
            owners.add(name[:-6])
        if not owners or len(owners) > 12 or owners & shadows:
            return result
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add(owners | API)
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        signatures = ClassIndex(archive, release.hashes, {"--settings-facades": "<settings-facade>"})
        signatures.add(API)
        if not is_api(tables, sites, signatures.tables["--settings-facades"]):
            return result
        rows = registration_sites(tables, sites)
        allocations = {f: value for *_, f in rows if (value := allocation(f, tables.get(f, [])))
                       and value[0] not in shadows}
        index.add({value[0] for value in allocations.values()})
        result["item_holder_operands"] = link(rows, allocations, tables, sites, release.hashes)
        return result


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args(argv)
    try:
        print(json.dumps(scan(args.jar), indent=2, sort_keys=True))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
