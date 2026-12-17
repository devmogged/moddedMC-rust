"""Review-only codec field inputs for literal Java data-component builders."""

import zipfile
from collections import Counter

from port_factory_named_sources import registrations
from port_factory_receivers import ClassIndex

TYPE = "net/minecraft/core/component/DataComponentType"
BUILDER = TYPE + "$Builder"
DESC = f"()L{TYPE};"
ROOT = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "DATA_COMPONENT_TYPE",
        "Lnet/minecraft/core/Registry;")
START = [("STATIC",), ("INVOKESTATIC", TYPE, "builder", f"()L{BUILDER};")]
END = [("INVOKEVIRTUAL", BUILDER, "build", DESC), ("ARETURN",)]
CACHE = ("INVOKEVIRTUAL", BUILDER, "cacheEncoding", f"()L{BUILDER};")
KINDS = {
    ("INVOKEVIRTUAL", BUILDER, "persistent", f"(Lcom/mojang/serialization/Codec;)L{BUILDER};"):
        ("persistent", "Lcom/mojang/serialization/Codec;"),
    ("INVOKEVIRTUAL", BUILDER, "networkSynchronized", f"(Lnet/minecraft/network/codec/StreamCodec;)L{BUILDER};"):
        ("network", "Lnet/minecraft/network/codec/StreamCodec;"),
}


def operands(code):
    if not 6 <= len(code) <= 9 or code[:2] != START or code[-2:] != END:
        return
    fields = {}
    cache = False
    ops = code[2:-2]
    while ops:
        if ops[0] == CACHE and not cache:
            cache, ops = True, ops[1:]
            continue
        if len(ops) < 2 or ops[1] not in KINDS:
            return
        kind, want = KINDS[ops[1]]
        field = ops[0]
        if len(field) != 4 or field[0] != "GETSTATIC" or field[3] != want or kind in fields:
            return
        fields[kind] = field[1:]
        ops = ops[2:]
    if fields:
        return fields, cache


def resolve(release, methods, rows):
    builders = {row["factory"]: found for row in rows if row["factory"][2] == DESC
                and (found := operands(methods.get(row["factory"], ())))}
    if not builders:
        return []
    callers = {key[0] for key in builders}
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add(callers | {field[0] for fields, _ in builders.values() for field in fields.values()})
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        entries = list(registrations(methods, sites, [r for r in rows if r["caller"][0] in callers], ROOT, DESC))
        counts = Counter(name for _, _, name, _ in entries)
        witnesses = []
        for row, pc, name, field in entries:
            sam = ("SAM", str(pc), "()Ljava/lang/Object;", DESC)
            if (counts[name] != 1 or row["factory"] not in builders or sam not in sites.get(row["caller"], ())):
                continue
            codecs, cached = builders[row["factory"]]
            if not all(("STATIC", *source[1:]) in tables.get((source[0], "<fields>", "-"), ())
                       for source in codecs.values()):
                continue
            witnesses.append(dict(id=name, field=field, factory=row["factory"],
                                  source=release.hashes["class", row["caller"][0] + ".class"],
                                  codecs={kind: dict(field=source, sha256=release.hashes["class", source[0] + ".class"])
                                          for kind, source in codecs.items()},
                                  cache_encoding=cached, review="explicit builder operands only; codec schemas unresolved"))
    return sorted(witnesses, key=lambda x: x["id"])
