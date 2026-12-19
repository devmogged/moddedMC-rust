"""Report a mob bucket's exact source registrations; never generate capture or release."""

import argparse
import json
from collections import Counter
from pathlib import Path

import port_entities as entities
import port_mob_bucket_use
from port_arch_factories import final_fields
from port_classfile import constructor
from port_crop_interactions import versioned_classes
from port_eggs import ARCH_HOLDER, ARCH_TAB, SUPPLIER, STRING
from port_factories import discover
from port_items import NEO, PROPS, Registrations, method_groups
from port_jar import Release, identifier

MC = "net/minecraft/"
BUCKET = MC + "world/item/MobBucketItem"
MATERIAL = MC + "world/level/material/"
SOUNDS = MC + "sounds/"
COMPONENT = MC + "core/component/DataComponentType"
CUSTOM = MC + "world/item/component/CustomData"
REGISTRY = MC + "core/registries/Registries"
KEY = f"L{MC}resources/ResourceKey;"
HOLDER = NEO.rsplit("/", 1)[0] + "/DeferredHolder"
REG = f"L{NEO};"
CTOR = f"(L{entities.TYPE};L{MATERIAL}Fluid;L{SOUNDS}SoundEvent;L{PROPS};)V"
BRIDGE = f"({STRING}{SUPPLIER}){SUPPLIER}"
REGISTER = ("INVOKEVIRTUAL", NEO, "register", f"({STRING}{SUPPLIER})L{HOLDER};")


def load(slot):
    return "LOAD", str(slot)


def item_registry(methods, bridge):
    """Resolve one optional pure forwarding wrapper to a final NeoForge item registry."""
    if bridge[2] != BRIDGE:
        return
    target = bridge
    code = methods.get(bridge, [])
    if (len(code) == 5 and code[:3] == [("STATIC",), load(0), load(1)] and code[3][0] == "INVOKESTATIC"
            and code[3][3] == BRIDGE and code[4] == ("ARETURN",)):
        target = code[3][1:]
        code = methods.get(target, [])
    if (len(code) != 6 or code[0] != ("STATIC",) or code[1][0] != "GETSTATIC" or code[1][3] != REG
            or code[2:] != [load(0), load(1), REGISTER, ("ARETURN",)]):
        return
    field = code[1][1:]
    owner = field[0], "<clinit>", "()V"
    if field not in final_fields(methods, owner):
        return
    init = methods[owner]
    for i in range(1, len(init) - 3):
        key, ns, call, put = init[i:i+4]
        if (key == ("GETSTATIC", REGISTRY, "ITEM", KEY)
                and ns[0] == "STRING" and ns[1] != "minecraft" and identifier(ns[1])
                and call == ("INVOKESTATIC", NEO, "create", f"({KEY}{STRING}){REG}")
                and put == ("PUTSTATIC", *field)):
            return ns[1], field, target


def bucket_arguments(code, owner):
    """Require direct entity, fluid and sound operands, and a known properties chain."""
    if (len(code) not in (18, 20) or code[:3] != [("STATIC",), ("NEW", owner), ("DUP",)]
            or code[3][0] != "GETSTATIC" or code[3][3] != f"L{ARCH_HOLDER};"
            or code[4:6] != [("INVOKEINTERFACE", ARCH_HOLDER, "get", "()Ljava/lang/Object;"),
                             ("CHECKCAST", entities.TYPE)]
            or code[6][:2] != ("GETSTATIC", MATERIAL + "Fluids")
            or code[6][3] not in {f"L{MATERIAL}Fluid;", f"L{MATERIAL}FlowingFluid;"}
            or code[7][:2] != ("GETSTATIC", SOUNDS + "SoundEvents") or code[7][3] != f"L{SOUNDS}SoundEvent;"
            or code[8:11] != constructor(PROPS)
            or code[-2:] != [("INVOKESPECIAL", owner, "<init>", CTOR), ("ARETURN",)]
            or code[11][0] != "INT" or not 1 <= int(code[11][1]) <= 64
            or code[12] != ("INVOKEVIRTUAL", PROPS, "stacksTo", f"(I)L{PROPS};")):
        return
    if code[13:16] != [
            ("GETSTATIC", MC + "core/component/DataComponents", "BUCKET_ENTITY_DATA", f"L{COMPONENT};"),
            ("GETSTATIC", CUSTOM, "EMPTY", f"L{CUSTOM};"),
            ("INVOKEVIRTUAL", PROPS, "component", f"(L{COMPONENT};Ljava/lang/Object;)L{PROPS};")]:
        return
    prop = dict(entity_holder=code[3][1:], fluid_operand=code[6][1:], sound_operand=code[7][1:],
                stack_limit=int(code[11][1]), component_default=code[14][1:])
    if len(code) == 20:
        if (code[16][0] != "GETSTATIC" or code[16][3] not in (ARCH_TAB, f"L{ARCH_HOLDER};")
                or code[17] != ("INVOKEVIRTUAL", PROPS, "arch$tab", f"({ARCH_TAB})L{PROPS};")):
            return
        prop["creative_tab_field"] = code[16][1:]
    return prop


def item_sites(tables):
    """Count literal call sites even when their supplier is opaque or result discarded."""
    routes, counts = {}, Counter()
    for code in tables.values():
        for i, call in enumerate(code):
            if i < 2 or call[0] != "INVOKESTATIC" or call[3] != BRIDGE:
                continue
            key = code[i-2]
            if key[0] != "STRING" or not all(identifier(part) for part in key[1].split("/")):
                continue
            if call[1:] not in routes:
                routes[call[1:]] = item_registry(tables, call[1:])
            if route := routes[call[1:]]:
                counts[route[0] + ":" + key[1]] += 1
    return routes, counts


def catalog(release, tables, entity_methods, use_methods):
    known = list(entities.declarations(entity_methods))
    count_by_id = Counter(name for name, _, _ in known)
    count_by_field = Counter(field for _, field, _ in known)
    bound = {field: (key, supplier[1:]) for key, field, supplier in known
             if count_by_id[key] == 1 and count_by_field[field] == 1}
    routes, counts = item_sites(tables)
    shadows = versioned_classes(release.hashes)
    report = {}
    for row in discover(tables):
        if not (route := routes.get(row["register"])):
            continue
        ns, registry, target = route
        key = f"{ns}:{row['path']}"
        owner = row.get("constructor")
        if (counts[key] != 1 or row.get("shape") != "supplier" or row.get("review") or row["opcode"] != "INVOKESTATIC"
                or (owner, "<type>", BUCKET) not in tables
                or tables.get((owner, "<init>", CTOR)) != [
                    ("INSTANCE",), *(load(i) for i in range(5)),
                    ("INVOKESPECIAL", BUCKET, "<init>", CTOR), ("RETURN",)]):
            continue
        args = bucket_arguments(tables.get(row["factory"], []), owner)
        if not args or args["entity_holder"] not in bound:
            continue
        entity, entity_factory = bound[args["entity_holder"]]
        if not entity.startswith(ns + ":"):
            continue
        caller = row["caller"]
        final = final_fields(tables, caller)
        path = ("STRING", row["path"])
        handle = ("LAMBDA", "get", "()" + SUPPLIER, "STATIC", *row["factory"])
        register = ("INVOKESTATIC", *row["register"])
        code = tables[caller]
        holders = [put[1:] for literal, factory, call, put in zip(code, code[1:], code[2:], code[3:])
                   if (literal, factory, call) == (path, handle, register)
                   and put[0] == "PUTSTATIC" and put[3] == SUPPLIER and put[1:] in final]
        owners = {owner, caller[0], row["factory"][0], row["register"][0], target[0], registry[0],
                  args["entity_holder"][0], entity_factory[0]}
        if "creative_tab_field" in args:
            owners.add(args["creative_tab_field"][0])
        if (len(holders) != 1 or shadows.intersection(owners | {BUCKET, entities.TYPE})
                or ("class", BUCKET + ".class") in release.hashes):
            continue
        sources = {name: release.hashes.get(("class", name + ".class")) for name in sorted(owners)}
        if not all(sources.values()):
            continue
        overrides = sorted(name + desc for (cls, name, desc) in tables if cls == owner and not name.startswith("<"))
        report[key] = dict(args, bucket_class=owner, item_holder=holders[0], registry=registry,
                           entity=entity, entity_factory=entity_factory, factory=row["factory"],
                           declared_methods=overrides, source_sha256=sources,
                           review="source-only operands; custom use, capture, payload and release are not verified")
        use = use_methods.get((owner, "use", port_mob_bucket_use.USE))
        if use:
            names = {name for cls, name, _ in tables if cls == owner}
            if interaction := port_mob_bucket_use.audit(owner, use, names, release.hashes, shadows):
                report[key]["guarded_use"] = interaction
    return report


def source_tables(reader, mode, hashes):
    """Bind each parsed class to the bytes of its canonical archive member."""
    tables, = method_groups([reader], mode, "--source-digest")
    owners = {owner for (owner, name, desc), row in tables.items()
              if (name, desc) == ("<source-frame>", "-")
              and (digest := hashes.get(("class", owner + ".class")))
              and row == [("SHA256", digest)]}
    return {key: body for key, body in tables.items() if key[0] in owners and key[1] != "<source-frame>"}


def scan(path):
    reader = Registrations()
    reader.markers = (*reader.markers, b"MobBucketItem", b"Item$Properties", b"RegistrySupplier")
    mobs = entities.EntityMethods()

    def visit(*entry):
        reader(*entry)
        mobs(*entry)

    release = Release(path, visit, normalize=False)
    tables = source_tables(reader, "--tables", release.hashes)
    if not any(k[1:] == ("<type>", BUCKET) for k in tables):
        return dict(sha256=release.sha256, buckets={})
    entity_methods = source_tables(mobs, "--entities", release.hashes)
    use_methods = source_tables(reader, "--guarded-item-use", release.hashes)
    return dict(sha256=release.sha256, buckets=catalog(release, tables, entity_methods, use_methods))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args(argv)
    print(json.dumps(scan(args.jar), indent=2, sort_keys=True))


if __name__ == "__main__":
    main()
