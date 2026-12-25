"""Trace exact holder variant NBT callbacks, not native save/load behavior."""

import argparse
import json
import re
import zipfile
from pathlib import Path

from port_crop_interactions import versioned_classes
from port_factories import discover
from port_factory_receivers import ClassIndex
from port_factory_serializer_consumers import ACCESS, ACCESSOR, DATA, OPT, REG, accessor_fields
from port_factory_serializers import KEY, LOC, STR, resolve
from port_items import Registrations, method_groups
from port_jar import Release

MC = "net/minecraft/"
HOLDER = f"L{MC}core/Holder;"
REF = HOLDER[:-1] + "$Reference;"
TAG = f"L{MC}nbt/CompoundTag;"
FN = "Ljava/util/function/Function;"
CONSUMER = "Ljava/util/function/Consumer;"
OBJECT = "Ljava/lang/Object;"
DESC = f"({TAG})V"
SAVE = "addAdditionalSaveData"
LOAD = "readAdditionalSaveData"
PLATFORM = {v[1:-1] for v in (HOLDER, REF, TAG, KEY, LOC, ACCESS, ACCESSOR, REG, OPT, FN, CONSUMER, OBJECT)}
PLATFORM.update((DATA, f"{MC}world/entity/animal/Animal", f"{MC}world/entity/Entity"))


def virtual(owner, method, desc):
    return "INVOKEVIRTUAL", owner[1:-1] if owner.startswith("L") and owner.endswith(";") else owner, method, desc


def iface(owner, method, desc):
    return "INVOKEINTERFACE", owner[1:-1], method, desc


def static(owner, method, desc):
    return "INVOKESTATIC", owner[1:-1], method, desc


def method_handle(op, *, owner, dispatch, label, capture, sig, sam, at, sites):
    if (len(op) == 7 and op[:5] == ("LAMBDA", label, capture, dispatch, owner)
            and op[6] == sig and "?" not in op and ("SAM", str(at), *sam) in sites):
        return op[4:]


def callbacks(tables, sites, owner, parent, accessor, key):
    """Prove the exact post-super blocks and the callback bodies they reference."""
    save, read = (owner, SAVE, DESC), (owner, LOAD, DESC)
    get, put = (owner, "getVariant", "()" + HOLDER), (owner, "setVariant", f"({HOLDER})V")
    if any(("PUBLIC",) not in sites.get(k, ()) for k in (save, read, get, put)):
        return
    field = ("GETFIELD", owner, "entityData", "L" + DATA + ";")
    prefix = [("INSTANCE",), ("LOAD", "0"), field, ("GETSTATIC", *accessor)]
    if (tables.get(get) != prefix + [virtual("L" + DATA + ";", "get", f"({ACCESSOR}){OBJECT}"),
                                      ("CHECKCAST", HOLDER[1:-1]), ("ARETURN",)]
            or tables.get(put) != prefix + [("LOAD", "1"), virtual("L" + DATA + ";", "set", f"({ACCESSOR}{OBJECT})V"),
                                            ("RETURN",)]):
        return
    a, b = tables.get(save, ()), tables.get(read, ())
    start = [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1")]
    present = virtual(OPT, "ifPresent", f"({CONSUMER})V")
    if (len(a) != 11 or a[:8] != start + [
            ("INVOKESPECIAL", parent, SAVE, DESC), ("LOAD", "0"), virtual(*get),
            iface(HOLDER, "unwrapKey", "()" + OPT), ("LOAD", "1")] or a[9:] != [present, ("RETURN",)]
            or len(b) != 18 or b[:5] != start + [("INVOKESPECIAL", parent, LOAD, DESC), ("LOAD", "1")]
            or b[6:9] != [
                virtual(TAG, "getString", f"({STR}){STR}"), static(LOC, "tryParse", f"({STR}){LOC}"),
                static(OPT, "ofNullable", f"({OBJECT}){OPT}")]
            or b[10:12] != [virtual(OPT, "map", f"({FN}){OPT}"), ("LOAD", "0")]
            or b[13:15] != [virtual(OPT, "flatMap", f"({FN}){OPT}"), ("LOAD", "0")]
            or b[16:] != [present, ("RETURN",)]):
        return
    literal = b[5]
    if len(literal) != 2 or literal[0] != "STRING" or not re.fullmatch(r"[a-zA-Z_][a-zA-Z0-9_]{0,47}", literal[1]):
        return
    captured = f"(L{owner};)"
    w = method_handle(a[8], owner=owner, dispatch="STATIC", label="accept", capture=f"({TAG}){CONSUMER}",
                      sig=f"({TAG}{KEY})V", sam=(f"({OBJECT})V", f"({KEY})V"), at=7, sites=sites[save])
    make = method_handle(b[9], owner=owner, dispatch="STATIC", label="apply", capture="()" + FN,
                         sig=f"({LOC}){KEY}", sam=(f"({OBJECT}){OBJECT}", f"({LOC}){KEY}"), at=8, sites=sites[read])
    pick = method_handle(b[12], owner=owner, dispatch="VIRTUAL", label="apply", capture=captured + FN,
                         sig=f"({KEY}){OPT}", sam=(f"({OBJECT}){OBJECT}", f"({KEY}){OPT}"), at=11, sites=sites[read])
    install = method_handle(b[15], owner=owner, dispatch="VIRTUAL", label="accept", capture=captured + CONSUMER,
                            sig=put[2], sam=(f"({OBJECT})V", f"({REF})V"), at=14, sites=sites[read])
    if not w or not make or not pick or install != put:
        return
    root = ("GETSTATIC", *key)
    if (tables.get(w) != [("STATIC",), ("LOAD", "0"), literal, ("LOAD", "1"),
                          virtual(KEY, "location", "()" + LOC), virtual(LOC, "toString", "()" + STR),
                          virtual(TAG, "putString", f"({STR}{STR})V"), ("RETURN",)]
            or tables.get(make) != [("STATIC",), root, ("LOAD", "0"), static(KEY, "create", f"({KEY}{LOC}){KEY}"),
                                    ("ARETURN",)]
            or tables.get(pick) != [
                ("INSTANCE",), ("LOAD", "0"), virtual(owner, "registryAccess", "()" + ACCESS),
                root, iface(ACCESS, "registryOrThrow", f"({KEY}){REG}"), ("LOAD", "1"),
                iface(REG, "getHolder", f"({KEY}){OPT}"), ("ARETURN",)]):
        return
    return dict(nbt_string_key=literal[1], save=save, load=read, accessor=accessor, holder_registry_field=key,
                serialized_with=("unwrapKey", "location", "toString"), callbacks=dict(write=w, key=make, lookup=pick, set=put),
                empty_resolution="no_post_super_variant_setter",
                status="source_only", native_persistence="not_generated", runtime="not_evaluated")


def reviewed(release, rows):
    shadows = versioned_classes(release.hashes)
    if shadows & PLATFORM or any(("class", c + ".class") in release.hashes for c in PLATFORM):
        return {}
    owners = {consumer["entity_class"] for row in rows for consumer in row.get("consumers", ())}
    if not owners or len(owners) > 12:
        return {}
    result, ambiguous = {}, set()
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add(owners - shadows)
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        for row in rows:
            for consumer in row.get("consumers", ()):
                owner, root, accessor = consumer["entity_class"], row["holder_key"], consumer["accessor"]
                parents = [key[2] for key in tables if key[:2] == (owner, "<type>")]
                if len(parents) != 1:
                    continue
                parent, = parents
                names = set(row["sources"]) | {owner, root[0], consumer["preferred_field"][0]}
                if parent not in PLATFORM:
                    names.add(parent)
                if names & shadows:
                    continue
                sources = {n: release.hashes.get(("class", n + ".class")) for n in sorted(names)}
                init = tables.get((owner, "<clinit>", "()V"), ())
                if (not all(sources.values()) or any(op[0].endswith("RETURN") for op in init[1:-1])
                        or (row["serializer"], accessor) not in set(accessor_fields(owner, tables, sites))):
                    continue
                if hit := callbacks(tables, sites, owner, parent, accessor, root):
                    if owner in result:
                        ambiguous.add(owner)
                    result[owner] = dict(hit, serializer_id=row["id"], holder_registry=row["initial_holder_registry"],
                                         source_sha256=sources)
    return {owner: row for owner, row in result.items() if owner not in ambiguous}


def scan(path):
    visitor = Registrations()
    visitor.markers = (b"(Ljava/lang/String;Ljava/util/function/",)
    release = Release(path, visitor, normalize=False)
    methods, = method_groups([visitor], "--tables")
    return dict(archive_sha256=release.sha256,
                holder_persistence=reviewed(release, resolve(release, list(discover(methods)))))


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("jar", type=Path)
    try:
        print(json.dumps(scan(p.parse_args(argv).jar), sort_keys=True, indent=2))
    except (OSError, ValueError, zipfile.BadZipFile) as error:
        p.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
