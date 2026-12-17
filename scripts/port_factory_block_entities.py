"""Trace an exact block-entity builder through an archive-local service declaration."""

from collections import Counter, defaultdict
import hashlib
import re
import zipfile

from port_arch_factories import final_fields
from port_factory_receivers import ClassIndex, MAX_DEPTH, OWNER
from port_factory_variants import REFERENCE, STRING, SUPPLIER, holders
from port_jar import identifier

BLOCK = "net/minecraft/world/level/block/Block"
ENTITY = "net/minecraft/world/level/block/entity/BlockEntity"
TYPE = ENTITY + "Type"
BUILDER = TYPE + "$Builder"
MAKE = TYPE + "$BlockEntitySupplier"
FACTORY_DESC = f"()L{TYPE};"
CREATOR_DESC = f"()L{MAKE};"
INIT_ARGS = "(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;)"
ROOT = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "BLOCK_ENTITY_TYPE",
        "Lnet/minecraft/core/Registry;")
TAIL = [("INVOKESTATIC", BUILDER, "of", f"(L{MAKE};[L{BLOCK};)L{BUILDER};"), ("ACONST_NULL",),
        ("INVOKEVIRTUAL", BUILDER, "build", f"(Lcom/mojang/datafixers/types/Type;)L{TYPE};"), ("ARETURN",)]
LOAD_DESC = "(Ljava/lang/Class;)Ljava/lang/Object;"
LOAD = [("STATIC",), ("LOAD", "0"),
        ("INVOKESTATIC", "java/util/ServiceLoader", "load", "(Ljava/lang/Class;)Ljava/util/ServiceLoader;"),
        ("INVOKEVIRTUAL", "java/util/ServiceLoader", "findFirst", "()Ljava/util/Optional;"),
        ("INVOKEVIRTUAL", "java/util/Optional", "orElseThrow", "()Ljava/lang/Object;")]


def block_holders(families):
    """Use exact proven fields and held-out blockstate assets, never path/name similarity."""
    fields = defaultdict(list)
    for family in families:
        result = family["register"][2].rpartition(")")[2]
        if re.fullmatch(REFERENCE, result):
            for member in family["variants"]:
                key = (family["wrapper"][0], member["field"], result)
                fields[key].append(dict(id=member["id"], field=key, asset_sha256=member["asset_sha256"],
                                        field_source=family["factory_source"]))
    return {key: rows[0] for key, rows in fields.items() if len(rows) == 1}


def builder(code, blocks):
    """One untouched supplier and one literal array of block holder gets."""
    if (not 15 <= len(code) <= 57 or code[0] != ("STATIC",) or code[-4:] != TAIL
            or code[1][0] != "GETSTATIC" or code[2][0] != "INVOKEINTERFACE"
            or code[2][3] != CREATOR_DESC or code[1][3] != f"L{code[2][1]};"):
        return
    slots, mark = code[5:-4], code[3:5]
    count, rem = divmod(len(slots), 6)
    if rem or not 1 <= count <= 8 or mark != [("INT", str(count)), ("ARRAY", BLOCK)]:
        return
    selected = []
    for i in range(count):
        dup, offset, read, take, cast, store = slots[i * 6:i * 6 + 6]
        if (dup != ("DUP",) or offset != ("INT", str(i)) or read[0] != "GETSTATIC" or read[1:] not in blocks
                or take != ("INVOKEINTERFACE", read[3][1:-1], "get", "()Ljava/lang/Object;")
                or cast != ("CHECKCAST", BLOCK) or store != ("AASTORE",)):
            return
        selected.append(blocks[read[1:]])
    if len({block["id"] for block in selected}) == count:
        return code[1][1:], code[2][1:], selected


def class_literals(code, sparse):
    """Only reify known constant instructions, keeping all other opaque instructions."""
    code = list(code)
    for site in sparse:
        if len(site) == 3 and site[0] == "LITERAL" and re.fullmatch(REFERENCE, site[2]):
            i = 1 + int(site[1])
            if 1 <= i < len(code) and code[i] == ("?",):
                code[i] = ("CLASS", site[2])
    return code


def sealed_initializer(methods, sites, key):
    code = class_literals(methods.get(key, ()), sites.get(key, ()))
    marker = key[0], "<fields>", "-"
    fields = set() if any(op[0].startswith(("JSR", "RET")) for op in code[1:-1]) else final_fields(
        {key: code, marker: methods.get(marker, ())}, key)
    return code, fields


def registrations(methods, sites, rows):
    """Require the original supplier to feed a loader-registry field created for this key."""
    for row in rows:
        factory, caller, register = row["factory"], row["caller"], row["register"]
        if (factory[2] != FACTORY_DESC or factory[0] != caller[0]
                or row["opcode"] != "INVOKEINTERFACE"
                or not all(identifier(part) for part in row["path"].split("/"))):
            continue
        body, fields = sealed_initializer(methods, sites, caller)
        exact = []
        for at, registry, namespace in holders(body, fields, ROOT):
            entry = re.fullmatch(rf"\({STRING}{SUPPLIER}\)({REFERENCE})", register[2])
            if not entry or registry[2] != f"L{register[0]};" or register[1] != "register":
                continue
            sequence = [("GETSTATIC", *registry), ("STRING", row["path"]),
                        ("LAMBDA", "get", "()" + SUPPLIER, "STATIC", *factory), ("INVOKEINTERFACE", *register)]
            for i in range(at + 1, len(body) - 4):
                put = body[i + 4]
                if (body[i:i + 4] == sequence and put[0] == "PUTSTATIC" and put[1:] in fields
                        and put[3] == entry[1]):
                    exact.append((i + 1, f"{namespace}:{row['path']}", put[1:]))
        if len(exact) == 1:
            yield row, *exact[0]


def literal_provider(archive, hashes, interface):
    """Read exactly one declared provider; never infer external class-path selection."""
    if not OWNER.fullmatch(interface):
        return
    path = "META-INF/services/" + interface.replace("/", ".")
    digest = hashes.get(("other", path))
    if not digest:
        return
    info = archive.getinfo(path)
    if info.file_size > 4096:
        return
    raw = archive.read(info)
    if hashlib.sha256(raw).hexdigest() != digest:
        raise ValueError("release changed during service declaration analysis")
    try:
        entries = [head.replace(".", "/") for line in raw.decode("utf-8").splitlines()
                   if (head := line.split("#", 1)[0].strip(" \t"))]
    except UnicodeDecodeError:
        return
    if len(entries) == 1 and OWNER.fullmatch(entries[0]):
        return entries[0], path, digest


def loader(field, interface, methods, sites):
    """Resolve an exact final field from one Class literal and ServiceLoader.findFirst()."""
    owner = field[0]
    key = owner, "<clinit>", "()V"
    code, fields = sealed_initializer(methods, sites, key)
    if field not in fields:
        return
    for i, op in enumerate(code):
        if op != ("PUTSTATIC", *field) or i < 3:
            continue
        literal, call, cast = code[i - 3:i]
        if (literal != ("CLASS", f"L{interface};") or cast != ("CHECKCAST", interface)
                or call[:2] != ("INVOKESTATIC", owner) or call[3] != LOAD_DESC):
            return
        body = methods.get(call[1:], ())
        if body in (LOAD + [("ARETURN",)], LOAD + [("STORE", "1"), ("LOAD", "1"), ("ARETURN",)]):
            return call[1:]


def ancestry(index, start, goal):
    path = [start]
    for _ in range(MAX_DEPTH):
        if path[-1] == goal:
            return path
        index.add([path[-1]])
        edges = [k[2] for k in index.tables["--tables"] if k[:2] == (path[-1], "<type>")]
        if len(edges) != 1 or edges[0] in path:
            return
        path.append(edges[0])


def constructor(index, provider, invoke):
    tables, sites = index.tables["--tables"], index.tables["--factory-services"]
    key = provider, *invoke[1:]
    ops = tables.get(key, ())
    if (len(ops) != 3 or ops[0] != ("INSTANCE",) or ops[2] != ("ARETURN",)
            or ops[1][:4] != ("LAMBDA", "create", CREATOR_DESC, "CONSTRUCTOR") or ops[1][-2:] != ("<init>", INIT_ARGS + "V")
            or ("PUBLIC",) not in sites.get(key, ())):
        return
    sam = [op[3] for op in sites[key] if op[:3] == ("SAM", "0", INIT_ARGS + f"L{ENTITY};")]
    if len(sam) != 1 or not sam[0].startswith(INIT_ARGS) or not re.fullmatch(REFERENCE, sam[0][len(INIT_ARGS):]):
        return
    result, owner = sam[0][len(INIT_ARGS) + 1:-1], ops[1][4]
    index.add([owner, result])
    if (owner, "<init>", INIT_ARGS + "V") not in tables:
        return
    to_result = ancestry(index, owner, result)
    from_result = ancestry(index, result, ENTITY)
    if to_result and from_result:
        return dict(method=key, owner=owner, descriptor=INIT_ARGS + "V", instantiated=result,
                    local_hierarchy=to_result + from_result[1:])


def resolve(release, methods, rows, families):
    blocks = block_holders(families)
    if not blocks or ("class", "module-info.class") in release.hashes:
        return []
    builders = {row["factory"]: parts for row in rows if row["factory"][2] == FACTORY_DESC
                and (parts := builder(methods.get(row["factory"], ()), blocks))}
    if not builders:
        return []
    results = []
    with zipfile.ZipFile(release.source_path) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>", "--factory-services": "<factory-service>"})
        index.add({name for factory, (field, invoke, _) in builders.items() for name in (factory[0], field[0], invoke[0])})
        tables, sites = index.tables["--tables"], index.tables["--factory-services"]
        callers = {factory[0] for factory in builders}
        candidates = list(registrations(methods, sites, [r for r in rows if r["caller"][0] in callers]))
        counts = Counter(name for _, _, name, _ in candidates)
        for row, pc, name, field in candidates:
            if row["factory"] not in builders:
                continue
            supply, invoke, uses = builders[row["factory"]]
            sam = ("SAM", str(pc), "()Ljava/lang/Object;", FACTORY_DESC)
            owner = invoke[0]
            if (counts[name] != 1 or sam not in sites.get(row["caller"], ())
                    or sites.get((owner, "<factory-service>", "-"), ())[:1] != [("INTERFACE",)]
                    or ("PUBLIC",) not in sites.get(invoke, ()) or tables.get(invoke) != [("?",)]
                    or not (finder := loader(supply, owner, tables, sites))
                    or not (listed := literal_provider(archive, release.hashes, owner))):
                continue
            provider, path, digest = listed
            index.add([provider])
            if (sites.get((provider, "<factory-service>", "-")) != [("CLASS",), ("PUBLIC",)]
                    or ("PUBLIC",) not in sites.get((provider, "<init>", "()V"), ())
                    or not any(("IMPLEMENTS", owner) in detail for key, detail in tables.items()
                               if key[:2] == (provider, "<type>"))
                    or not (target := constructor(index, provider, invoke))):
                continue
            sources = {name: release.hashes["class", name + ".class"]
                       for name in {row["caller"][0], supply[0], owner, provider, *target["local_hierarchy"][:-1]}}
            results.append(dict(id=name, field=field, factory=row["factory"], blocks=uses, supplier=invoke,
                                builder=TAIL[0][1:], terminal_build=TAIL[2][1:],
                                service_field=supply, loader=finder, provider=provider, constructor=target,
                                service_declaration=dict(path=path, sha256=digest), sources=sources,
                                review="archive-local declaration only; external selection and behavior unresolved"))
    return sorted(results, key=lambda x: x["id"])
