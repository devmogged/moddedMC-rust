"""Exact consumer, preferred default and fallback operands of a holder serializer."""

from collections import defaultdict
import hashlib

from port_factory_named_sources import sealed_initializer
from port_factory_receivers import MAX_RECEIVER_CLASS
from port_factory_serializers import KEY, LOC, NAME, SER, STR, SUP, initialized, valid_path
from port_jar import identifier

DATA = "net/minecraft/network/syncher/SynchedEntityData"
ACCESSOR = "Lnet/minecraft/network/syncher/EntityDataAccessor;"
BUILDER = DATA + "$Builder"
DEFINE = ("INVOKESTATIC", DATA, "defineId", f"(Ljava/lang/Class;{SER}){ACCESSOR}")
METHOD = "defineSynchedData"
DESC = f"(L{BUILDER};)V"
REG = "Lnet/minecraft/core/Registry;"
ACCESS = "Lnet/minecraft/core/RegistryAccess;"
OPT = "Ljava/util/Optional;"
GET_ANY = ("LAMBDA", "get", f"({REG}){SUP}", "INTERFACE_VIRTUAL", REG[1:-1], "getAny", "()" + OPT)
ENTRY = ("INVOKESTATIC", KEY[1:-1], "create", f"({KEY}{LOC}){KEY}")


def accessor_fields(owner, tables, sites):
    code, fields = sealed_initializer(tables, sites, (owner, "<clinit>", "()V"))
    for i in range(1, len(code) - 3):
        literal, read, call, put = code[i:i + 4]
        if (literal == ("CLASS", f"L{owner};") and read[0] == "GETSTATIC" and read[3] == SER
                and call == DEFINE and put[0] == "PUTSTATIC" and put[1:] in fields and put[3] == ACCESSOR):
            yield read[1:], put[1:]


def preferred_field(owner, parent, accessor, root, tables, sites):
    key = owner, METHOD, DESC
    code = tables.get(key, ())
    if not 27 <= len(code) <= 45 or code[-1] != ("RETURN",):
        return
    if any(op[0] in {"?", "TABLESWITCH", "LOOKUPSWITCH", "ATHROW"}
           or op[0].startswith(("IF", "GOTO", "JSR", "RET")) for op in code[1:-1]):
        return
    if code[:6] != [
            ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("INVOKESPECIAL", parent, METHOD, DESC),
            ("LOAD", "0"), ("INVOKEVIRTUAL", owner, "registryAccess", "()" + ACCESS)]:
        return
    save_access, save_registry = code[6], code[10]
    if (save_access[0] != "STORE" or save_registry[0] != "STORE" or save_access[1] == save_registry[1]
            or not all(x[1].isdigit() and 2 <= int(x[1]) <= 15 for x in (save_access, save_registry))):
        return
    reg = ("LOAD", save_registry[1])
    if code[7:14] != [("LOAD", save_access[1]), ("GETSTATIC", *root),
                       ("INVOKEINTERFACE", ACCESS[1:-1], "registryOrThrow", f"({KEY}){REG}"),
                       save_registry, ("LOAD", "1"), ("GETSTATIC", *accessor), reg]:
        return
    field = code[14]
    if field[0] != "GETSTATIC" or field[3] != KEY:
        return
    if code[15:26] != [
            ("INVOKEINTERFACE", REG[1:-1], "getHolder", f"({KEY}){OPT}"), reg, ("DUP",),
            ("INVOKESTATIC", "java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;"),
            ("POP",), GET_ANY, ("INVOKEVIRTUAL", OPT[1:-1], "or", f"({SUP}){OPT}"),
            ("INVOKEVIRTUAL", OPT[1:-1], "orElseThrow", "()Ljava/lang/Object;"),
            ("CHECKCAST", "net/minecraft/core/Holder"),
            ("INVOKEVIRTUAL", BUILDER, "define", f"({ACCESSOR}Ljava/lang/Object;)L{BUILDER};"), ("POP",)]:
        return
    if ("SAM", "19", "()Ljava/lang/Object;", "()" + OPT) not in sites.get(key, ()):
        return
    if any(op in (("GETSTATIC", *accessor), ("PUTSTATIC", *accessor)) for op in code[26:]):
        return
    return field[1:]


def preferred_value(field, root, tables, sites):
    code, fields = sealed_initializer(tables, sites, (field[0], "<clinit>", "()V"))
    if field not in fields:
        return
    assignment = code.index(("PUTSTATIC", *field))
    literal_field = field
    if assignment >= 2 and code[assignment - 1][0] == "GETSTATIC":
        literal_field = code[assignment - 1][1:]
        if literal_field not in fields or code.index(("PUTSTATIC", *literal_field)) >= assignment:
            return
    ops = initialized(literal_field, 2, tables, sites)
    if (not ops or ops[0][0] != "STRING" or not valid_path(ops[0][1])
            or ops[1][:2] != ("INVOKESTATIC", field[0]) or ops[1][3] != f"({STR}){KEY}"):
        return
    factory = ops[1][1:]
    body = tables.get(factory, ())
    if (len(body) == 7 and body[:2] == [("STATIC",), ("GETSTATIC", *root)] and body[2][0] == "STRING"
            and identifier(body[2][1]) and body[3:] == [("LOAD", "0"), NAME, ENTRY, ("ARETURN",)]):
        return f"{body[2][1]}:{ops[0][1]}", literal_field, factory


def attach(archive, release, index, rows):
    if not rows:
        return
    owners = tuple(sorted({r["serializer"][0].encode() for r in rows}))
    candidate = set()
    for member in archive.infolist():
        name = member.filename
        if not name.endswith(".class") or name.startswith("META-INF/") or member.file_size > MAX_RECEIVER_CLASS:
            continue
        raw = archive.read(member)
        if b"defineId" in raw and b"defineSynchedData" in raw and any(owner in raw for owner in owners):
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("class", name)):
                raise ValueError("release changed during serializer consumer analysis")
            candidate.add(name[:-6])
    if not candidate or len(candidate) > 16:
        return
    index.add(candidate)
    tables, sites = index.tables["--tables"], index.tables["--factory-services"]
    by_serializer = defaultdict(list)
    for row in rows:
        by_serializer[row["serializer"]].append(row)
    for owner in sorted(candidate):
        parent = [k[2] for k in tables if k[:2] == (owner, "<type>")]
        if len(parent) != 1:
            continue
        for serializer, field in accessor_fields(owner, tables, sites):
            for row in by_serializer.get(serializer, ()):
                root = row["holder_key"]
                default = preferred_field(owner, parent[0], field, root, tables, sites)
                if not default:
                    continue
                index.add([default[0]])
                value = preferred_value(default, root, tables, sites)
                if not value or value[0] not in row["packaged_entries"]:
                    continue
                row.setdefault("consumers", []).append(dict(
                    entity_class=owner, accessor=field, initialize=(owner, METHOD, DESC), preferred_field=default,
                    preferred=value[0], preferred_alias=value[1], key_factory=value[2],
                    fallback=dict(operation=GET_ANY[4:], order="unresolved", empty="throws"),
                    source=release.hashes["class", owner + ".class"],
                    preferred_source=release.hashes["class", default[0] + ".class"]))
