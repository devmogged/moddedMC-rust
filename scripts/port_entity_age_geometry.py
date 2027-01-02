"""Trace a bounded age-dependent dimensions method without generating a native geometry policy."""

import argparse
import hashlib
import json
import math
import struct
import zipfile
from collections import Counter
from pathlib import Path

import port_entities as entities
from port_crop_interactions import versioned_classes
from port_factory_receivers import ClassIndex, MAX_RECEIVER_CLASS
from port_jar import Release
from port_mob_bucket_sources import source_tables

NAME = "getDefaultDimensions"
POSE = entities.ENTITY + "Pose"
DIMENSIONS = entities.ENTITY + "EntityDimensions"
DESC = f"(L{POSE};)L{DIMENSIONS};"
ANIMAL = entities.ENTITY + "animal/Animal"
BASICS = {ANIMAL, POSE, DIMENSIONS, entities.TYPE, *(entities.ENTITY + name for name in (
    "Entity", "LivingEntity", "AgeableMob", "Mob", "PathfinderMob",
))}
CP_BYTES = {3: 4, 4: 4, 5: 8, 6: 8, 7: 2, 8: 2, 9: 4, 10: 4, 11: 4,
            12: 4, 15: 3, 16: 2, 17: 4, 18: 4, 19: 2, 20: 2}


def method_access(raw, name=NAME, descriptor=DESC):
    """Read access flags only; the JDK separately verifies the canonical owner and method body."""
    view, cursor = memoryview(raw), 0

    def take(n):
        nonlocal cursor
        if cursor + n > len(view):
            raise ValueError("truncated class")
        start, cursor = cursor, cursor + n
        return view[start:cursor]

    def u2():
        return struct.unpack(">H", take(2))[0]

    def attributes():
        for _ in range(u2()):
            take(2)
            take(struct.unpack(">I", take(4))[0])

    if take(4) != b"\xca\xfe\xba\xbe":
        return
    take(4)
    end = u2()
    i, utf = 1, {}
    while i < end:
        tag = take(1)[0]
        if tag == 1:
            # Only ASCII equality for the exact name and descriptor is needed.
            utf[i] = take(u2())
        else:
            take(CP_BYTES[tag])
        i += 2 if tag in (5, 6) else 1
    if i != end:
        return
    take(6)
    take(2 * u2())
    for _ in range(u2()):
        take(6)
        attributes()
    hits = []
    for _ in range(u2()):
        flags, n, desc = struct.unpack(">HHH", take(6))
        if utf.get(n) == name.encode() and utf.get(desc) == descriptor.encode():
            hits.append(flags)
        attributes()
    if len(hits) != 1:
        return
    flag = hits[0]
    # Public or protected only; exclude private/static/bridge/native/abstract/synthetic forms.
    visibility = flag & 0x0007
    if visibility in (0x0001, 0x0004) and not flag & 0x1548:
        return "public" if visibility == 0x0001 else "protected"


def age_scale(code, owner, parent):
    """Accept one direct super call and only a guarded scale of that same result."""
    if len(code) != 14 or code[:9] != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("INVOKESPECIAL", parent, NAME, DESC),
            ("STORE", "2"), ("LOAD", "0"), ("INVOKEVIRTUAL", owner, "isBaby", "()Z"),
            ("IFEQ", "11"), ("LOAD", "2")]:
        return
    factor = code[9]
    if (len(factor) != 2 or factor[0] != "FLOAT"
            or code[10] != ("INVOKEVIRTUAL", DIMENSIONS, "scale", f"(F)L{DIMENSIONS};")
            or code[11] not in (("GOTO", "12"), ("ARETURN",))
            or code[12:] != [("LOAD", "2"), ("ARETURN",)]):
        return
    try:
        scale = float(factor[1])
    except ValueError:
        return
    if math.isfinite(scale) and 0 < scale <= 32:
        return scale


def registry_for(key, field, supplier, methods):
    """Bind the admitted registration to the exact namespace-bearing holder used at the site."""
    pairs = list(entities.registries(methods))
    root_counts = Counter(field for field, _ in pairs)
    registers = {field: value for field, value in pairs if root_counts[field] == 1}
    namespace, literal = key.split(":", 1)
    hits = []
    writes = Counter(op[1:] for code in entities.initializers(methods)
                     for op in code if op[0] == "PUTSTATIC")
    if writes[field] != 1:
        return
    for code in entities.initializers(methods):
        for i in range(4, len(code)):
            source, item, factory, call, put = code[i-4:i+1]
            if (source[0] != "GETSTATIC" or source[1:] not in registers
                    or item != ("STRING", literal) or factory != supplier or put != ("PUTSTATIC", *field)):
                continue
            loader, owner_namespace = registers[source[1:]]
            args = entities.STRING + f"L{entities.JAVA_SUPPLIER};"
            if (owner_namespace == namespace and call == ("INVOKEVIRTUAL", loader, "register",
                                                          f"({args})L{entities.HOLDERS[loader]};")):
                hits.append(source[1:])
    if len(hits) == 1 and writes[hits[0]] == 1:
        return hits[0]


def known_parent(parents, hashes, shadows):
    """Only the demonstrated direct Animal chain; no generic inheritance resolution."""
    if (parents == [ANIMAL] and not shadows & BASICS
            and not any(("class", c + ".class") in hashes for c in BASICS)):
        return ANIMAL


def report(release, methods):
    shadows = versioned_classes(release.hashes)
    methods = {key: body for key, body in methods.items() if key[0] not in shadows}
    catalog = entities.catalog(methods)
    declarations = {key: (field, supplier) for key, field, supplier in entities.declarations(methods)}
    candidates = {key: row for key, row in catalog["supported"].items()
                  if row.get("geometry_methods") == [f'{row["class"]}.{NAME}']}
    if not candidates:
        return {}
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add(row["class"] for row in candidates.values())
        tables = index.tables["--tables"]
        results = {}
        for key, row in sorted(candidates.items()):
            owner = row["class"]
            parents = [p for c, n, p in tables if c == owner and n == "<type>"]
            parent = known_parent(parents, release.hashes, shadows)
            if not parent:
                continue
            frame = (owner, NAME, DESC)
            if (owner, "isBaby", "()Z") in tables or (factor := age_scale(tables.get(frame, []), owner, parent)) is None:
                continue
            path = owner + ".class"
            info = archive.getinfo(path)
            if info.file_size > MAX_RECEIVER_CLASS:
                continue
            raw = archive.read(info)
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("class", path)):
                raise ValueError("geometry class changed during source analysis")
            try:
                visibility = method_access(raw)
            except (ValueError, KeyError):
                continue
            if not visibility:
                continue
            field, supplier = declarations[key]
            registry = registry_for(key, field, supplier, methods)
            if not registry:
                continue
            sources = {c: release.hashes.get(("class", c + ".class"))
                       for c in sorted({owner, field[0], supplier[1], registry[0]})}
            if not all(sources.values()):
                continue
            results[key] = dict(method=frame, visibility=visibility, parent=(parent, NAME, DESC),
                                condition=(owner, "isBaby", "()Z"), baby_parent_scale=factor,
                                adult="same_parent_result", holder=field, type_registry=registry,
                                supplier=supplier[1:], class_sources=sources, status="source_only",
                                runtime="not_evaluated", native_dimensions="not_generated")
    return results


def scan(path):
    visitor = entities.EntityMethods()
    release = Release(path, visitor, normalize=False)
    return dict(archive_sha256=release.sha256,
                dimensions=report(release, source_tables(visitor, "--entities", release.hashes)))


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
