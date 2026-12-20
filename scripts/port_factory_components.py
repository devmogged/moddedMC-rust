"""Review-only codec field inputs for literal Java data-component builders."""

import zipfile
from collections import Counter

from port_factory_component_readers import attach as attach_literal_reads
from port_factory_named_sources import literal_registration_sites, registrations
from port_factory_receivers import ClassIndex

TYPE = "net/minecraft/core/component/DataComponentType"
BUILDER = TYPE + "$Builder"
DESC = f"()L{TYPE};"
ROOT = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "DATA_COMPONENT_TYPE",
        "Lnet/minecraft/core/Registry;")
START = [("STATIC",), ("INVOKESTATIC", TYPE, "builder", f"()L{BUILDER};")]
NEW = [("STATIC",), ("NEW", BUILDER), ("DUP",), ("INVOKESPECIAL", BUILDER, "<init>", "()V")]
PRIMITIVE = "Lcom/mojang/serialization/codecs/PrimitiveCodec;"
ENUM_CODEC = "Lnet/minecraft/util/StringRepresentable$EnumCodec;"
INT_RANGE = ("INVOKESTATIC", "com/mojang/serialization/Codec", "intRange", "(II)Lcom/mojang/serialization/Codec;")
END = [("INVOKEVIRTUAL", BUILDER, "build", DESC), ("ARETURN",)]
CACHE = ("INVOKEVIRTUAL", BUILDER, "cacheEncoding", f"()L{BUILDER};")
KINDS = {
    ("INVOKEVIRTUAL", BUILDER, "persistent", f"(Lcom/mojang/serialization/Codec;)L{BUILDER};"):
        ("persistent", "Lcom/mojang/serialization/Codec;"),
    ("INVOKEVIRTUAL", BUILDER, "networkSynchronized", f"(Lnet/minecraft/network/codec/StreamCodec;)L{BUILDER};"):
        ("network", "Lnet/minecraft/network/codec/StreamCodec;"),
}


def operands(code):
    begin = len(START) if code[:2] == START else len(NEW) if code[:4] == NEW else 0
    if not begin or not begin + 4 <= len(code) <= begin + 9 or code[-2:] != END:
        return
    fields = {}
    cache = False
    ops = code[begin:-2]
    while ops:
        if ops[0] == CACHE and not cache:
            cache, ops = True, ops[1:]
            continue
        if (len(ops) >= 4 and ops[0][0] == ops[1][0] == "INT" and ops[2] == INT_RANGE
                and KINDS.get(ops[3], (None,))[0] == "persistent"):
            low, high = int(ops[0][1]), int(ops[1][1])
            if not -(2 ** 31) <= low <= high < 2 ** 31 or "persistent" in fields:
                return
            fields["persistent"] = dict(factory=INT_RANGE[1:], arguments=[low, high],
                                        unresolved="library codec implementation not in this archive")
            ops = ops[4:]
            continue
        if len(ops) < 2 or ops[1] not in KINDS:
            return
        kind, want = KINDS[ops[1]]
        field = ops[0]
        if len(field) != 4 or field[0] != "GETSTATIC" or kind in fields:
            return
        if field[3] != want and not (kind == "persistent" and (field[3] == ENUM_CODEC
                or field[1] == "com/mojang/serialization/Codec" and field[3] == PRIMITIVE)):
            return
        fields[kind] = field[1:]
        ops = ops[2:]
    if fields:
        return fields, cache


def proven_fields(codecs, release, tables, *, deferred=False):
    """Separate verified local declarations from symbolic operands outside the archive."""
    known = {}
    for kind, source in codecs.items():
        if isinstance(source, dict):
            known[kind] = source
            continue
        digest = release.hashes.get(("class", source[0] + ".class"))
        declarations = tables.get((source[0], "<fields>", "-"), ())
        if digest:
            if ("STATIC", *source[1:]) not in declarations:
                return
            known[kind] = dict(field=source, sha256=digest)
        elif deferred:
            known[kind] = dict(field=source, unresolved="external field declaration not in this archive")
        else:
            return
    return known


def resolve(release, methods, rows):
    builders = {row["factory"]: found for row in rows if row["factory"][2] == DESC
                and (found := operands(methods.get(row["factory"], ())))}
    if not builders:
        return []
    callers = {key[0] for key in builders}
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add(callers | {field[0] for fields, _ in builders.values() for field in fields.values()
                             if not isinstance(field, dict)})
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        candidates = [r for r in rows if r["caller"][0] in callers]
        entries = list(registrations(methods, sites, candidates, ROOT, DESC))
        anchors = set(literal_registration_sites(tables, sites, ROOT))
        if ("other", "META-INF/neoforge.mods.toml") in release.hashes and ("other", "fabric.mod.json") not in release.hashes:
            entries.extend(registrations(methods, sites, candidates, ROOT, DESC, deferred=True))
            anchors.update(literal_registration_sites(tables, sites, ROOT, deferred=True))
        counts = Counter(name for _, _, name in anchors)
        witnesses = []
        for row, pc, name, field in entries:
            sam = ("SAM", str(pc), "()Ljava/lang/Object;", DESC)
            if (counts[name] != 1 or (row["caller"], pc, name) not in anchors
                    or row["factory"] not in builders or sam not in sites.get(row["caller"], ())):
                continue
            codecs, cached = builders[row["factory"]]
            direct = row["opcode"] == "INVOKEVIRTUAL"
            proven = proven_fields(codecs, release, tables, deferred=direct)
            if not proven:
                continue
            witness = dict(id=name, field=field, factory=row["factory"],
                           source=release.hashes["class", row["caller"][0] + ".class"], codecs=proven,
                           cache_encoding=cached, review="explicit builder operands only; codec schemas unresolved")
            if direct:
                witness["registration"] = "neoforge_deferred_register"
            witnesses.append(witness)
        attach_literal_reads(archive, release, witnesses)
    return sorted(witnesses, key=lambda x: x["id"])
