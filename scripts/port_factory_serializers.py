"""Trace NeoForge entity-data serializer suppliers to exact holder registry keys."""

from collections import Counter
import hashlib
import zipfile

from port_factory_named_sources import sealed_initializer
from port_factory_receivers import ClassIndex
from port_items import Registrations, method_groups
from port_jar import identifier
from port_wrappers import NEO

SERIALIZER = "net/minecraft/network/syncher/EntityDataSerializer"
SER = f"L{SERIALIZER};"
STREAM = "Lnet/minecraft/network/codec/StreamCodec;"
KEY = "Lnet/minecraft/resources/ResourceKey;"
LOC = "Lnet/minecraft/resources/ResourceLocation;"
SUP = "Ljava/util/function/Supplier;"
STR = "Ljava/lang/String;"
REG = f"L{NEO};"
HOLDER = f"L{NEO.rsplit('/', 1)[0]}/DeferredHolder;"
CALL = f"({STR}{SUP}){SUP}"
ROOT = ("GETSTATIC", "net/neoforged/neoforge/registries/NeoForgeRegistries",
        "ENTITY_DATA_SERIALIZERS", "Lnet/minecraft/core/Registry;")
CREATE = ("INVOKESTATIC", NEO, "create", f"(Lnet/minecraft/core/Registry;{STR}){REG}")
REGISTER = ("INVOKEVIRTUAL", NEO, "register", f"({STR}{SUP}){HOLDER}")
VALUE = ("INVOKESTATIC", SERIALIZER, "forValueType", f"({STREAM}){SER}")
NET_HOLDER = ("INVOKESTATIC", "net/minecraft/network/codec/ByteBufCodecs", "holder", f"({KEY}{STREAM}){STREAM}")
NAME = ("INVOKESTATIC", LOC[1:-1], "fromNamespaceAndPath", f"({STR}{STR}){LOC}")
AS_KEY = ("INVOKESTATIC", KEY[1:-1], "createRegistryKey", f"({LOC}){KEY}")


def valid_path(path):
    return all(identifier(part) for part in path.split("/"))


def initialized(field, length, tables, sites):
    code, fields = sealed_initializer(tables, sites, (field[0], "<clinit>", "()V"))
    if field in fields:
        at = code.index(("PUTSTATIC", *field))
        if at > length:
            return code[at - length:at]


def namespace(index, wrap):
    if wrap[2] != CALL:
        return
    tables, sites = index.tables["--tables"], index.tables["--factory-services"]
    code = tables.get(wrap, ())
    forwarded = [("STATIC",), ("LOAD", "0"), ("LOAD", "1")]
    latest = wrap
    if (len(code) == 5 and code[:3] == forwarded and code[-1] == ("ARETURN",)
            and code[3][0] == "INVOKESTATIC" and code[3][3] == CALL and code[3][1:] != wrap):
        latest = code[3][1:]
        index.add([latest[0]])
        code = tables.get(latest, ())
    if (len(code) == 6 and code[0] == ("STATIC",) and code[1][0] == "GETSTATIC"
            and code[1][1] == latest[0] and code[1][3] == REG
            and code[2:] == forwarded[1:] + [REGISTER, ("ARETURN",)]):
        head = initialized(code[1][1:], 3, tables, sites)
        if head and head[0] == ROOT and head[1][0] == "STRING" and identifier(head[1][1]) and head[2] == CREATE:
            return head[1][1], code[1][1:], latest


def registration(row, tables, sites):
    caller = row["caller"]
    code = tables.get(caller, ())
    if (caller[1].startswith("<") or not code or code[0] != ("STATIC",) or code[-1] != ("RETURN",)
            or any(op[0] in {"?", "RETURN", "ARETURN", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW", "RET"}
                   or op[0].startswith(("IF", "JSR", "GOTO")) for op in code[1:-1])):
        return
    exact = [("STRING", row["path"]), ("LAMBDA", "get", "()" + SUP, "STATIC", *row["factory"]),
             ("INVOKESTATIC", *row["register"]), ("POP",)]
    found = [i for i in range(1, len(code) - 3) if code[i:i + 4] == exact
             and ("SAM", str(i), "()Ljava/lang/Object;", "()" + SER) in sites.get(caller, ())]
    if len(found) == 1:
        return caller


def unique_literal_registration(row, tables, terminal):
    """Count direct same-path operands only on this caller's already-proven route."""
    code = tables.get(row["caller"], ())
    routes = {("INVOKESTATIC", *method) for method in (row["register"], terminal)}
    anchors = []
    for i in range(1, len(code) - 3):
        key, supplier, call, result = code[i:i + 4]
        if key != ("STRING", row["path"]) or call not in routes or result != ("POP",):
            continue
        if (supplier[:3] == ("LAMBDA", "get", "()" + SUP)
                or len(supplier) == 4 and supplier[0] == "GETSTATIC" and supplier[3] == SUP):
            anchors.append(i)
    return len(anchors) == 1 and code[anchors[0] + 1:anchors[0] + 3] == [
        ("LAMBDA", "get", "()" + SUP, "STATIC", *row["factory"]),
        ("INVOKESTATIC", *row["register"]),
    ]


def key_literal(field, tables, sites):
    expression = initialized(field, 2, tables, sites)
    mutable = False
    if not expression:
        marker = sites.get((field[0], "<factory-service>", "-"), ())
        code, _ = sealed_initializer(tables, sites, (field[0], "<clinit>", "()V"))
        put = ("PUTSTATIC", *field)
        if (("MUTABLE_KEY", *field[1:]) not in marker or len(code) < 5 or code[0] != ("STATIC",)
                or code[-1] != ("RETURN",) or code.count(put) != 1
                or any(op[0] in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
                       or op[0].startswith(("IF", "GOTO", "JSR", "RET")) for op in code[1:-1])):
            return
        at = code.index(put)
        if at < 3:
            return
        expression, mutable = code[at - 2:at], True
    name, factory = expression
    if (name[0] != "STRING" or not valid_path(name[1]) or factory[:2] != ("INVOKESTATIC", field[0])
            or factory[3] != f"({STR}){KEY}"):
        return
    code = tables.get(factory[1:], ())
    if len(code) not in (6, 11) or code[-5][0] != "STRING" or code[-4:] != [("LOAD", "0"), NAME, AS_KEY, ("ARETURN",)]:
        return
    prefix = code[:-5]
    if prefix != [("STATIC",)] and not (
            len(prefix) == 6 and prefix[0] == ("STATIC",) and prefix[1][0] == "GETSTATIC"
            and prefix[1][3] == "Lorg/slf4j/Logger;"
            and prefix[2] == ("INVOKEINTERFACE", "org/slf4j/Logger", "atInfo", "()Lorg/slf4j/spi/LoggingEventBuilder;")
            and prefix[3] == ("LOAD", "0") and prefix[4][0] in ("?", "CONCAT")
            and ("TEXT_CONCAT", "3") in sites.get(factory[1:], ())
            and prefix[5] == ("INVOKEINTERFACE", "org/slf4j/spi/LoggingEventBuilder", "log", f"({STR})V")):
        return
    if identifier(code[-5][1]) and code[-5][1] != "minecraft":
        return code[-5][1], name[1], factory[1:], mutable


def stream_holder(index, field):
    tables, sites = index.tables["--tables"], index.tables["--factory-services"]
    expression = initialized(field, 2, tables, sites)
    if not expression or expression[0][0] != "GETSTATIC" or expression[0][3] != STREAM or expression[1] != VALUE:
        return
    stream = expression[0][1:]
    index.add([stream[0]])
    content = initialized(stream, 3, tables, sites)
    if (not content or content[0][0] != "GETSTATIC" or content[0][3] != KEY or content[1][0] != "GETSTATIC"
            or content[1][1] != stream[0] or content[1][3] != STREAM or content[1][1:] == stream or content[2] != NET_HOLDER):
        return
    _, fields = sealed_initializer(tables, sites, (stream[0], "<clinit>", "()V"))
    if content[1][1:] not in fields:
        return
    key = content[0][1:]
    index.add([key[0]])
    if literal := key_literal(key, tables, sites):
        return stream, content[1][1:], key, literal


def direct_writes(archive, hashes, keys):
    """Use the bounded write/handle reader to exclude additional in-archive writers."""
    if not keys:
        return set()
    reader = Registrations()
    reader.markers = tuple(sorted({key[1].encode() for key in keys}))
    for member in archive.infolist():
        path = member.filename
        if not path.endswith(".class") or path.startswith("META-INF/"):
            continue
        raw = archive.read(member)
        if any(marker in raw for marker in reader.markers):
            if hashlib.sha256(raw).hexdigest() != hashes.get(("class", path)):
                raise ValueError("release changed during resource-key writer analysis")
            reader("class", path, raw)
    writes = next(method_groups([reader], "--config-writes"))
    counts = Counter((owner, *op) for (owner, _, _), ops in writes.items()
                     for op in ops if op[0] in {"PUTSTATIC", "SETTER"} and op[3] == KEY)
    # Even a same-name symbolic owner is ambiguous: a field reference may name a subclass.
    return {key for key in keys if counts[key[0], "PUTSTATIC", *key] == 1
            and sum(n for op, n in counts.items() if op[-2:] == key[1:]) == 1}


def packaged_entries(release, namespace, path):
    relation = f"{namespace}/{path}/"
    entries = {}
    for (kind, file), digest in release.hashes.items():
        entry_ns, _, tail = file.partition("/")
        if (kind == "data" and identifier(entry_ns) and tail.startswith(relation)
                and tail.endswith(".json") and file not in release.issues):
            leaf = tail[len(relation):-5]
            if valid_path(leaf):
                entries[f"{entry_ns}:{leaf}"] = digest
    return entries


def resolve(release, rows):
    from port_factory_serializer_consumers import attach

    if (("other", "META-INF/neoforge.mods.toml") not in release.hashes
            or ("other", "fabric.mod.json") in release.hashes):
        return []
    candidates = [r for r in rows if r.get("shape") == "review-field" and r["factory"][2] == "()" + SER
                  and r["return_site"][:2] == ("GETSTATIC", r["factory"][0])
                  and r["factory"][0] == r["caller"][0] and valid_path(r["path"])
                  and r["opcode"] == "INVOKESTATIC" and r["register"][2] == CALL]
    if not candidates:
        return []
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add({owner for r in candidates for owner in (r["caller"][0], r["register"][0])})
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        matches = []
        for row in candidates:
            if (not registration(row, tables, sites) or not (route := namespace(index, row["register"]))
                    or not unique_literal_registration(row, tables, route[2])
                    or not (binding := stream_holder(index, row["return_site"][1:]))):
                continue
            ns, registry, last = route
            stream, direct, key, (key_ns, key_path, key_factory, mutable) = binding
            data = packaged_entries(release, key_ns, key_path)
            if not data or len(data) > 256:
                continue
            source = {c: release.hashes["class", c + ".class"]
                      for c in {row["caller"][0], row["register"][0], last[0], stream[0], key[0]}}
            matches.append(dict(id=f"{ns}:{row['path']}", caller=row["caller"], serializer=row["return_site"][1:],
                                register=row["register"], deferred=last, registry=registry, stream=stream, direct_stream=direct,
                                holder_key=key, initial_holder_registry=f"{key_ns}:{key_path}",
                                key_factory=key_factory, mutable_key=mutable,
                                packaged_entries=data, sources=source,
                                review="registered source operands only; no wire ID, payload or runtime selection inferred"))
        guarded = direct_writes(archive, release.hashes, {r["holder_key"] for r in matches if r["mutable_key"]})
        counts = Counter(r["id"] for r in matches)
        selected = sorted((r for r in matches if counts[r["id"]] == 1
                           and (not r["mutable_key"] or r["holder_key"] in guarded)), key=lambda r: r["id"])
        attach(archive, release, index, selected)
        return selected
