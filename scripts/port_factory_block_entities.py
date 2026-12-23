"""Trace an exact block-entity builder through an archive-local service declaration."""

from collections import Counter, defaultdict
import hashlib
import json
import re
import struct
import zipfile

from port_classfile import read_classes
from port_factory_named_sources import registrations, sealed_initializer
from port_factory_receivers import ClassIndex, MAX_DEPTH, OWNER
from port_factory_variants import REFERENCE, STRING, SUPPLIER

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
        candidates = list(registrations(methods, sites, [r for r in rows if r["caller"][0] in callers], ROOT, FACTORY_DESC))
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
            if (sites.get((provider, "<factory-service>", "-"), ())[:2] != [("CLASS",), ("PUBLIC",)]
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


# Registrate binds the type to its valid physical blocks separately from the
# constructor. Keep the released order, not field-name guesses or client art.
MACHINE_OUTPUT = "src/release_machine_owners.rs"
REG_API = "com/tterrag/registrate"
REG_BUILDER = REG_API + "/builders/BlockEntityBuilder"
CREATE_BUILDER = "com/simibubi/create/foundation/data/CreateBlockEntityBuilder"
REG_SUPPLIER = REG_API + "/util/nullness/NonNullSupplier"
REG_FACTORY = f"L{REG_BUILDER}$BlockEntityFactory;"
REG_ENTRY = f"L{REG_API}/util/entry/BlockEntityEntry;"
REG_BLOCK_ENTRY = f"L{REG_API}/util/entry/BlockEntry;"
REG_ARGS = f"(L{TYPE};" + INIT_ARGS[1:]
REG_MAKE = f"(Ljava/lang/String;{REG_FACTORY})L{CREATE_BUILDER};"
REG_VALID = ("INVOKEVIRTUAL", CREATE_BUILDER, "validBlocks", f"([L{REG_SUPPLIER};)L{REG_BUILDER};")
REG_REGISTER = ("INVOKEVIRTUAL", REG_BUILDER, "register", "()" + REG_ENTRY)


def initializer_field(code, owner, field, desc):
    site = ("PUTSTATIC", owner, field, desc)
    if code[:1] != [("STATIC",)] or code.count(site) != 1:
        return []
    end = code.index(site)
    start = next((n + 1 for n in range(end - 1, 0, -1) if code[n][0] == "PUTSTATIC"), 1)
    return code[start:end]


def presentation(body, owner, method, *, boolean=False):
    call = ("INVOKEVIRTUAL", owner, method, f"(L{REG_SUPPLIER};)L{owner};")
    if len(body) >= 2 and body[0][:4] == ("LAMBDA", "get", f"()L{REG_SUPPLIER};", "STATIC"):
        if body[1] == call:
            return body[2:]
        if (boolean and len(body) >= 3 and body[1] in {("INT", "0"), ("INT", "1")}
                and body[2] == (*call[:3], f"(L{REG_SUPPLIER};Z)L{owner};")):
            return body[3:]
    return body


def registrate_machine_chain(code, owner, field):
    """Read a constructor reference and literal validBlocks, ignoring only client decoration."""
    chain = initializer_field(code, owner, field, REG_ENTRY)
    if not 11 <= len(chain) <= 80:
        return
    registry, name, factory, create, *rest = chain
    if (len(registry) != 4 or registry[0] != "GETSTATIC" or name[0] != "STRING"
            or not re.fullmatch(r"[a-z][a-z0-9_]*", name[1]) or len(factory) != 7
            or factory[:3] != ("LAMBDA", "create", "()" + REG_FACTORY) or len(create) != 4
            or create[:1] != ("INVOKEVIRTUAL",) or create[2:] != ("blockEntity", REG_MAKE)
            or registry[3] != f"L{create[1]};"):
        return
    rest = presentation(rest, CREATE_BUILDER, "visual", boolean=True)
    if (len(rest) < 8 or rest[0][0] != "INT"
            or rest[1] != ("ARRAY", REG_SUPPLIER) or not 1 <= (count := int(rest[0][1])) <= 16):
        return
    rest = rest[2:]
    if len(rest) < 4 * count + 2:
        return
    fields = []
    for n in range(count):
        dup, offset, read, put = rest[n * 4:n * 4 + 4]
        if (dup != ("DUP",) or offset != ("INT", str(n)) or put != ("AASTORE",)
                or len(read) != 4 or read[0] != "GETSTATIC" or read[3] != REG_BLOCK_ENTRY):
            return
        fields.append(read[1:])
    rest = rest[4 * count:]
    if (len(set(fields)) != count or rest[0] != REG_VALID
            or presentation(rest[1:], REG_BUILDER, "renderer") != [REG_REGISTER]):
        return
    return {"name": name[1], "registry": registry, "factory": factory, "blocks": fields}


def machine_target(index, factory):
    _, _, _, dispatch, owner, method, desc = factory
    index.add([owner])
    methods = index.tables["--tables"]
    if dispatch == "CONSTRUCTOR" and method == "<init>" and desc == REG_ARGS + "V" and methods.get((owner, method, desc)):
        return owner
    result = desc.removeprefix(REG_ARGS)
    if dispatch != "STATIC" or not desc.startswith(REG_ARGS) or not re.fullmatch(REFERENCE, result):
        return
    target = result[1:-1]
    index.add([target])
    body = methods.get((owner, method, desc), [])
    if (6 <= len(body) <= 19 and body[:3] == [("STATIC",), ("NEW", target), ("DUP",)]
            and body[-1] == ("ARETURN",) and body[-2][:3] == ("INVOKESPECIAL", target, "<init>")
            and methods.get(body[-2][1:]) and all(op[0] in {"LOAD", "INT", "FLOAT", "DOUBLE", "GETSTATIC"}
                                              for op in body[3:-2])):
        return target


def inherited_registry(index, holder, name, desc):
    """The release-local subtype may not override the Registrate entry point."""
    from port_registrate import REGISTRATE
    owner = holder[3][1:-1]
    index.add([holder[1], owner])
    if owner == REGISTRATE:
        return True
    methods = index.tables["--tables"]
    return ((owner, "<type>", REGISTRATE) in methods and (owner, name, desc) not in methods
            and all(not (cls == owner and method == name) for cls, method, _ in methods))


def machine_registry_namespace(index, holder):
    from port_registrate import CREATE, REGISTRATE, registered_namespace
    methods = index.tables["--tables"]
    index.add([holder[1], CREATE])
    if holder[3] == f"L{REGISTRATE};":
        return registered_namespace(methods, holder)
    subtype = holder[3][1:-1]
    init = initializer_field(methods.get((holder[1], "<clinit>", "()V"), []), *holder[1:])
    if (len(init) == 4 and init[:2] == [("NEW", subtype), ("DUP",)] and init[2][0] == "STRING"
            and init[3] == ("INVOKESPECIAL", subtype, "<init>", "(Ljava/lang/String;)V")):
        body = methods.get((subtype, "<init>", "(Ljava/lang/String;)V"), [])
        if body[:4] == [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"),
                       ("INVOKESPECIAL", REGISTRATE, "<init>", "(Ljava/lang/String;)V")]:
            return init[2][1]


def machine_block(index, holder, namespace):
    from port_registrate import BLOCK_BUILDER, BLOCK_REGISTER, REGISTRATE, registered_block_chains
    index.add([holder[0]])
    methods = index.tables["--tables"]
    key = holder[0], "<clinit>", "()V"
    code = methods.get(key, [])
    chain = initializer_field(code, *holder)
    block = f"(Ljava/lang/String;L{REG_API}/util/nullness/NonNullFunction;)L{BLOCK_BUILDER};"
    if not 5 <= len(chain) <= 200 or chain[-1] != BLOCK_REGISTER:
        return
    registry = chain[0]
    rest = chain[1:]
    tooltip = ("INVOKEVIRTUAL", REGISTRATE, "setTooltipModifierFactory",
               f"(Ljava/util/function/Function;)L{REGISTRATE};")
    if len(rest) >= 5 and rest[0][:4] == ("LAMBDA", "apply", "()Ljava/util/function/Function;", "STATIC") and rest[1] == tooltip:
        rest = rest[2:]
    name, factory, build = rest[:3]
    if (len(registry) != 4 or registry[0] != "GETSTATIC" or name[0] != "STRING"
            or factory[:3] != ("LAMBDA", "apply", f"()L{REG_API}/util/nullness/NonNullFunction;")
            or build != ("INVOKEVIRTUAL", registry[3][1:-1], "block", block)
            or not inherited_registry(index, registry, "block", block)
            or machine_registry_namespace(index, registry) != namespace):
        return
    # Preserve the already-reviewed block builder rules; normalize only this proved inherited call.
    canonical = ("INVOKEVIRTUAL", REGISTRATE, "block", block)
    view = {key: [canonical if op == build else op for op in code]}
    if name[1] in registered_block_chains(view, holder[0], [name[1]]):
        return name[1]


def machine_owners(jar, policy, *, expected):
    """Resolve machine owners to the released block holders used by real native registration."""
    from port_jar import Release
    from port_probe import java_ids
    required = {"namespace", "owner", "groups"}
    if (not isinstance(policy, dict) or not required <= policy.keys() <= required | {"archive", "capabilities", "registration", "native_block_suffix"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+", policy["namespace"])
            or not isinstance(policy["owner"], str) or not OWNER.fullmatch(policy["owner"])
            or not isinstance(policy["groups"], list) or not 1 <= len(policy["groups"]) <= 16
            or not all(isinstance(k, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}", k) for k in policy["groups"])
            or len(set(policy["groups"])) != len(policy["groups"])
            or policy.get("registration", "registrate") not in ("registrate", "deferred")):
        raise ValueError("expected a reviewed machine owner and distinct machine fields")
    namespace, owner = policy["namespace"], policy["owner"]
    suffix = policy.get("native_block_suffix", "")
    if not isinstance(suffix, str) or suffix and not re.fullmatch(r"_[a-z0-9_]{1,23}", suffix):
        raise ValueError("expected an explicit Rust native block ID suffix")
    caps = capability_policy(policy.get("capabilities", {}), policy["groups"])
    deferred = policy.get("registration") == "deferred"
    if "archive" in policy:
        from port_hooks import reviewed_gameplay_archive
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release(jar, normalize=False)
    if release.sha256 != expected or java_ids(jar) != {namespace}:
        raise ValueError("machine owner release or namespace changed")
    results = {}
    with zipfile.ZipFile(jar) as archive:
        mode = PRIVATE_TABLES if caps else "--tables"
        index = ClassIndex(archive, release.hashes, {mode: "<type>"})
        index.tables["--tables"] = index.tables[mode]
        index.add({owner, *(rule[key][0] for rule in caps.values() for key in ("entry", "site"))})
        active = active_capability_entries(index, namespace, caps.values())
        code = index.tables["--tables"].get((owner, "<clinit>", "()V"), [])
        for field in policy["groups"]:
            if deferred:
                result = deferred_machine(index, namespace, owner, field)
                if result is None:
                    raise ValueError(f"{owner}.{field}: review changed deferred machine factory")
                target, ids = result
            else:
                chain = registrate_machine_chain(code, owner, field)
                if (not chain or not inherited_registry(index, chain["registry"], "blockEntity", REG_MAKE)
                        or machine_registry_namespace(index, chain["registry"]) != namespace
                        or not (target := machine_target(index, chain["factory"]))):
                    raise ValueError(f"{owner}.{field}: review changed machine factory")
                ids = [machine_block(index, holder, namespace) for holder in chain["blocks"]]
            if (not all(ids) or len(set(ids)) != len(ids) or any(
                    ("assets", f"assets/{namespace}/blockstates/{block}.json") not in release.hashes for block in ids)):
                raise ValueError(f"{owner}.{field}: unproved valid block owner")
            results[field] = {"blocks": [f"{namespace}:{block}" for block in ids], "factory": target}
            if suffix:
                results[field]["native_blocks"] = [f"{namespace}:{block}{suffix}" for block in ids]
            if field in caps:
                results[field]["capabilities"] = registered_capabilities(index, active, caps[field], owner, field, target)
    return results


def machine_module(rows):
    lines = ["// Generated by scripts/port_factory_block_entities.py from released machine factories.", ""]
    for name, row in sorted(rows.items()):
        ids = row.get("native_blocks", row["blocks"])
        prefix = f"pub(crate) const {name}: [&str; {len(ids)}] ="
        value = "[" + ", ".join(map(json.dumps, ids)) + "];"
        if len(prefix) + 1 + len(value) <= 100:
            lines.append(prefix + " " + value)
        elif len(ids) == 1:
            lines.extend([prefix, "    " + value])
        else:
            lines.extend([prefix + " [", *(f"    {json.dumps(ident)}," for ident in ids), "];"])
        for kind in sorted(row.get("capabilities", {})):
            alias = f"pub(crate) const {name}_{kind.upper()}_PORTS: [&str; {len(ids)}] ="
            lines.extend([f"{alias} {name};"] if len(alias) + len(name) + 2 <= 100 else [alias, f"    {name};"])
    return ("\n".join(lines) + "\n").encode()


FORGE_DEFERRED = "net/minecraftforge/registries/DeferredRegister"
NEO_DEFERRED = "net/neoforged/neoforge/registries/DeferredRegister"
FORGE_HOLDER = "Lnet/minecraftforge/registries/RegistryObject;"
NEO_HOLDER = "Lnet/neoforged/neoforge/registries/DeferredHolder;"
NEO_BLOCK_HOLDER = "Lnet/neoforged/neoforge/registries/DeferredBlock;"
FUNCTION = "Ljava/util/function/Function;"
RESOURCE_KEY = "Lnet/minecraft/resources/ResourceKey;"
FORGE_REGISTRY = "Lnet/minecraftforge/registries/IForgeRegistry;"
CONTROL = ("IF", "GOTO", "LOOKUPSWITCH", "TABLESWITCH", "ATHROW", "RET", "JSR")


def deferred_fragment(index, field):
    """One final static holder, assigned once without branching before its declaration."""
    owner, name, desc = field
    index.add([owner])
    methods = index.tables["--tables"]
    if ("STATIC", name, desc) not in methods.get((owner, "<fields>", "-"), ()):
        return []
    code = methods.get((owner, "<clinit>", "()V"), [])
    chain = initializer_field(code, *field)
    if not chain or any(op[0].startswith(CONTROL) for op in code[1:code.index(("PUTSTATIC", *field))]):
        return []
    return chain


def deferred_kind_namespace(chain, desc, kind):
    """Verify the registered resource kind as well as the literal namespace."""
    if kind == "block" and chain[-1:] == [
        ("INVOKESTATIC", NEO_DEFERRED, "createBlocks", f"({STRING})L{NEO_DEFERRED}$Blocks;")
    ] and len(chain) == 2 and desc == f"L{NEO_DEFERRED}$Blocks;":
        name = chain[0]
    elif len(chain) == 3:
        source, name, call = chain
        if desc == f"L{FORGE_DEFERRED};":
            registry = "BLOCK_ENTITY_TYPES" if kind == "entity" else "BLOCKS"
            roots = {("GETSTATIC", "net/minecraftforge/registries/ForgeRegistries", registry, FORGE_REGISTRY)}
        elif desc == f"L{NEO_DEFERRED};":
            registry = "BLOCK_ENTITY_TYPE" if kind == "entity" else "BLOCK"
            roots = {("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", registry, "Lnet/minecraft/core/Registry;"),
                     ("GETSTATIC", "net/minecraft/core/registries/Registries", registry, RESOURCE_KEY)}
        else:
            return
        if (source not in roots
                or call != ("INVOKESTATIC", desc[1:-1], "create", f"({source[3]}{STRING}){desc}")):
            return
    else:
        return
    if len(name) == 2 and name[0] == "STRING" and re.fullmatch(r"[a-z0-9_]+", name[1]) and name[1] != "minecraft":
        return name[1]


def deferred_machine_builder(code):
    """Find the real block-entity constructor and its exact physical holder array."""
    args = f"(L{MAKE};[L{BLOCK};)"
    neo_end = [("INVOKESPECIAL", TYPE, "<init>", args + "V"), ("ARETURN",)]
    forge_end = [("INVOKESTATIC", BUILDER, "m_155273_", args + f"L{BUILDER};"), ("ACONST_NULL",),
                 ("INVOKEVIRTUAL", BUILDER, "m_58966_", f"(Lcom/mojang/datafixers/types/Type;)L{TYPE};"),
                 ("ARETURN",)]
    if not 10 <= len(code) <= 72 or code[:1] != [("STATIC",)]:
        return
    if code[1:3] == [("NEW", TYPE), ("DUP",)] and code[-2:] == neo_end:
        span, member, holder_types = code[3:-2], "create", {NEO_BLOCK_HOLDER, NEO_HOLDER, SUPPLIER}
    elif code[-4:] == forge_end:
        span, member, holder_types = code[1:-4], "m_155267_", {FORGE_HOLDER}
    else:
        return
    if len(span) < 9:
        return
    factory, count, array, *slots = span
    size, leftover = divmod(len(slots), 6)
    if (len(factory) != 7 or factory[:4] != ("LAMBDA", member, CREATOR_DESC, "CONSTRUCTOR")
            or factory[-2:] != ("<init>", INIT_ARGS + "V")
            or leftover or not 1 <= size <= 10
            or count != ("INT", str(size)) or array != ("ARRAY", BLOCK)):
        return
    result = []
    for i in range(size):
        dup, offset, field, get, cast, store = slots[i * 6:i * 6 + 6]
        if (dup != ("DUP",) or offset != ("INT", str(i)) or len(field) != 4
                or field[0] != "GETSTATIC" or field[3] not in holder_types
                or get != ("INVOKEINTERFACE" if field[3] == SUPPLIER else "INVOKEVIRTUAL",
                           field[3][1:-1], "get", "()Ljava/lang/Object;")
                or cast != ("CHECKCAST", BLOCK) or store != ("AASTORE",)):
            return
        result.append(field[1:])
    if len(set(result)) == size:
        return factory[4], result


def deferred_name(call, owner, name, desc, store):
    return (len(call) == 4 and call[0] == "INVOKEVIRTUAL" and call[1:3] == (owner, name)
            and call[3] == desc and store in {SUPPLIER, desc.rpartition(")")[2]})


def forge_block_helper(index, key):
    """A block-and-item helper must return the original typed block holder."""
    methods = index.tables["--tables"]
    code = methods.get(key, [])
    signature = f"({STRING}{SUPPLIER}I){FORGE_HOLDER}"
    saved = ("STORE", "3")
    if (key[2] != signature or len(code) != 15 or code[:1] != [("STATIC",)]
            or len(code[1]) != 4 or code[1][0] != "GETSTATIC"
            or code[2:6] != [("LOAD", "0"), ("LOAD", "1"), ("INVOKEVIRTUAL", FORGE_DEFERRED, "register",
                              f"({STRING}{SUPPLIER}){FORGE_HOLDER}"), saved]
            or code[-2:] != [("LOAD", "3"), ("ARETURN",)]):
        return
    item_registry, load_name, load_flag, load_holder, make_item, append_item, discard = code[6:13]
    register = ("INVOKEVIRTUAL", FORGE_DEFERRED, "register", f"({STRING}{SUPPLIER}){FORGE_HOLDER}")
    if (len(item_registry) != 4 or item_registry[0] != "GETSTATIC" or item_registry[3] != f"L{FORGE_DEFERRED};"
            or item_registry == code[1]
            or (load_name, load_flag, load_holder, append_item, discard)
                != (("LOAD", "0"), ("LOAD", "2"), ("LOAD", "3"), register, ("POP",))
            or len(make_item) != 4 or make_item[:2] != ("INVOKESTATIC", key[0])
            or make_item[3] != f"(I{FORGE_HOLDER}){SUPPLIER}"):
        return
    return code[1][1:]


def deferred_block(index, namespace, holder):
    chain = deferred_fragment(index, holder)
    if len(chain) not in (4, 5):
        return
    registry, name, factory, *arguments, call = chain
    if registry[:1] == ("STRING",):
        name, factory, flag = registry, name, factory
        if (arguments or holder[2] != FORGE_HOLDER or flag[:1] != ("INT",) or len(call) != 4
                or call[:2] != ("INVOKESTATIC", holder[0])
                or (source := forge_block_helper(index, call[1:])) is None):
            return
    else:
        if len(registry) != 4 or registry[0] != "GETSTATIC":
            return
        source = registry[1:]
        recv = source[2][1:-1]
        forge = not arguments and recv == FORGE_DEFERRED and deferred_name(
            call, recv, "register", f"({STRING}{SUPPLIER}){FORGE_HOLDER}", holder[2])
        modern = False
        if recv == NEO_DEFERRED + "$Blocks" and holder[2] in {NEO_BLOCK_HOLDER, NEO_HOLDER, SUPPLIER}:
            if arguments:
                properties, = arguments
                props = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"
                modern = (factory[1:3] == ("apply", "()" + FUNCTION)
                          and len(properties) == 7 and properties[:4] == ("LAMBDA", "get", "()" + SUPPLIER, "STATIC")
                          and properties[6] == "()" + props
                          and deferred_name(call, recv, "registerBlock",
                                            f"({STRING}{FUNCTION}{SUPPLIER}){NEO_BLOCK_HOLDER}", NEO_BLOCK_HOLDER))
            else:
                modern = any(deferred_name(call, recv, method, f"({STRING}{FUNCTION}){NEO_BLOCK_HOLDER}",
                                           NEO_BLOCK_HOLDER) for method in ("register", "registerBlock"))
        if not (forge or modern):
            return
    if (len(name) != 2 or name[0] != "STRING" or not re.fullmatch(r"[a-z0-9_]+", name[1])
            or len(factory) != 7 or factory[0] != "LAMBDA" or factory[3] not in {"STATIC", "CONSTRUCTOR"}
            or factory[1:3] not in {("get", "()" + SUPPLIER), ("apply", "()" + FUNCTION)}
            or deferred_kind_namespace(deferred_fragment(index, source), source[2], "block") != namespace):
        return
    return name[1]


def deferred_machine(index, namespace, owner, field):
    index.add([owner])
    methods = index.tables["--tables"]
    descriptors = [op[2] for op in methods.get((owner, "<fields>", "-"), ())
                   if op[:2] == ("STATIC", field) and op[2] in {FORGE_HOLDER, NEO_HOLDER, SUPPLIER}]
    if len(descriptors) != 1:
        return
    desc = descriptors[0]
    chain = deferred_fragment(index, (owner, field, desc))
    if len(chain) != 4:
        return
    registry, name, factory, call = chain
    if len(registry) != 4 or registry[0] != "GETSTATIC":
        return
    root, recv = registry[1:], registry[3][1:-1]
    if recv not in {FORGE_DEFERRED, NEO_DEFERRED}:
        return
    handle = FORGE_HOLDER if recv == FORGE_DEFERRED else NEO_HOLDER
    surface = f"({STRING}{SUPPLIER}){handle}"
    if (not deferred_name(call, recv, "register", surface, desc)
            or len(name) != 2 or name[0] != "STRING" or not re.fullmatch(r"[a-z0-9_]+", name[1])
            or len(factory) != 7 or factory[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC")
            or factory[4] != owner or factory[6] != FACTORY_DESC
            or deferred_kind_namespace(deferred_fragment(index, root), root[2], "entity") != namespace
            or (body := deferred_machine_builder(methods.get(factory[4:], []))) is None):
        return
    target, holders = body
    index.add([target])
    container_base = ENTITY.rsplit("/", 1)[0] + "/BaseContainerBlockEntity"
    if ((target, "<init>", INIT_ARGS + "V") not in methods
            or not any(ancestry(index, target, base) for base in (ENTITY, container_base))):
        return
    return target, [deferred_block(index, namespace, holder) for holder in holders]


# A NeoForge capability belongs to the type held by this exact field, not to
# a similarly named block. The provider can still deny a real side or offer.
CAP_PACKAGE = "net/neoforged/neoforge/capabilities"
CAP_EVENT = CAP_PACKAGE + "/RegisterCapabilitiesEvent"
CAP_TYPE = f"L{CAP_PACKAGE}/BlockCapability;"
CAP_PROVIDER = f"L{CAP_PACKAGE}/ICapabilityProvider;"
CAP_EVENT_DESC = f"(L{CAP_EVENT};)V"
CAP_PUT = ("INVOKEVIRTUAL", CAP_EVENT, "registerBlockEntity",
           f"({CAP_TYPE}L{TYPE};{CAP_PROVIDER})V")
ENTRY_GET = ("INVOKEVIRTUAL", REG_ENTRY[1:-1], "get", "()Ljava/lang/Object;")
DIRECTION = "Lnet/minecraft/core/Direction;"
CAP_TEMPLATES = {
    "Item": ("item", "Lnet/neoforged/neoforge/transfer/ResourceHandler;"),
    "Fluid": ("fluid", "Lnet/neoforged/neoforge/transfer/ResourceHandler;"),
    "Energy": ("energy", "Lnet/neoforged/neoforge/transfer/energy/EnergyHandler;"),
    "ItemHandler": ("item", "Lnet/neoforged/neoforge/items/IItemHandler;"),
    "FluidHandler": ("fluid", "Lnet/neoforged/neoforge/fluids/capability/IFluidHandler;"),
    "EnergyStorage": ("energy", "Lnet/neoforged/neoforge/energy/IEnergyStorage;"),
}


def capability_call(field, provider):
    names = CAP_PACKAGE + "/Capabilities$"
    if (len(field) != 4 or not field[1].startswith(names)
            or (layout := CAP_TEMPLATES.get(field[1][len(names):])) is None
            or field != ("GETSTATIC", field[1], "BLOCK", CAP_TYPE)):
        return
    if len(provider) != 7 or provider[:3] != ("LAMBDA", "getCapability", "()" + CAP_PROVIDER):
        return
    mode = provider[3]
    args = {"STATIC": r"\(L[\w/$]+;", "VIRTUAL": r"\("}.get(mode)
    if args is None or not re.fullmatch(args + DIRECTION + r"\)" + layout[1], provider[6]):
        return
    return layout[0], provider[4:]


def direct_capability_sites(body):
    """Static or instance event method with only direct typed registration calls."""
    if not 9 <= len(body) <= 240 or body[0] not in {("STATIC",), ("INSTANCE",)} or body[-1] != ("RETURN",):
        return []
    span = body[1:-1]
    if len(span) % 7:
        return []
    receiver = ("LOAD", "0" if body[0] == ("STATIC",) else "1")
    sites = []
    seen = set()
    for o in range(0, len(span), 7):
        event, cap, holder, get, cast, provider, put = span[o:o + 7]
        if (event != receiver or len(holder) != 4 or holder[0] != "GETSTATIC"
                or holder[3] not in {REG_ENTRY, NEO_HOLDER, SUPPLIER}
                or get != ("INVOKEINTERFACE" if holder[3] == SUPPLIER else "INVOKEVIRTUAL",
                           holder[3][1:-1], "get", "()Ljava/lang/Object;")
                or cast != ("CHECKCAST", TYPE) or put != CAP_PUT
                or len(cap) != 4 or cap[0] != "GETSTATIC" or cap[3] != CAP_TYPE):
            return []
        if not cap[1].startswith(CAP_PACKAGE + "/Capabilities$"):
            # The mod's private network/automation capabilities are not the
            # shared item, fluid and energy surfaces. Don't export them.
            continue
        if (call := capability_call(cap, provider)) is None:
            return []
        site = holder[1:], call[0]
        if site in seen:
            return []
        seen.add(site)
        sites.append((*site, call[1]))
    return sites


CAP_HELPER_DESC = f"(L{CAP_EVENT};L{TYPE};)V"
PRIVATE_TABLES = ("--tables", "--private-members")


def propagated_capability_sites(body, owner, methods):
    """Follow the exact same private helper receiving the event and a literal holder."""
    if body[:1] != [("INSTANCE",)] or len(body) > 240:
        return []
    sites, helpers = [], set()
    rest = body[1:]
    while len(rest) >= 6:
        self_, event, holder, get, cast, call = rest[:6]
        if (self_ != ("LOAD", "0") or event != ("LOAD", "1") or len(holder) != 4
                or holder[0] != "GETSTATIC" or holder[3] != REG_ENTRY or get != ENTRY_GET
                or cast != ("CHECKCAST", TYPE) or len(call) != 4
                or call[:2] != ("INVOKEVIRTUAL", owner) or call[3] != CAP_HELPER_DESC):
            break
        if (owner, "<private>", call[2] + call[3]) not in methods:
            return []
        helper = methods.get(call[1:], [])
        if (len(helper) != 7 or helper[:2] != [("INSTANCE",), ("LOAD", "1")]
                or helper[3] != ("LOAD", "2") or helper[-2:] != [CAP_PUT, ("RETURN",)]
                or (binding := capability_call(helper[2], helper[4])) is None):
            return []
        sites.append((holder[1:], *binding))
        helpers.add(call)
        rest = rest[6:]
    if (any(op in helpers for op in rest)
            or len({(holder, kind) for holder, kind, _ in sites}) != len(sites)):
        return []
    return sites

NEO_MOD = "Lnet/neoforged/fml/common/Mod;"
NEO_SUBSCRIBER = "Lnet/neoforged/fml/common/EventBusSubscriber;"
NEO_SUBSCRIBE = "Lnet/neoforged/bus/api/SubscribeEvent;"
NEO_BUS = "net/neoforged/bus/api/IEventBus"
MOD_CONSTRUCTOR = f"(L{NEO_BUS};Lnet/neoforged/fml/ModContainer;)V"
CONSUMER = "Ljava/util/function/Consumer;"


def capability_policy(caps, groups):
    kinds = {kind for kind, _ in CAP_TEMPLATES.values()}
    required = {"site", "kinds"}
    if isinstance(caps, list):
        shared = {}
        for rule in caps:
            names = rule.get("groups") if isinstance(rule, dict) else None
            if (not isinstance(names, list) or not names or not all(isinstance(name, str) and name in groups for name in names)
                    or len(set(names)) != len(names) or set(names) & shared.keys()):
                raise ValueError("expected distinct capability groups over proven machine fields")
            for name in names:
                shared[name] = {k: v for k, v in rule.items() if k != "groups"}
        caps = shared
    if not isinstance(caps, dict) or not caps.keys() <= set(groups):
        raise ValueError("capabilities must select proven machine fields")
    normalized = {}
    for name, rule in caps.items():
        if (not isinstance(rule, dict) or not required <= rule.keys() <= required | {"entry", "listener", "via"}
                or not isinstance(rule["kinds"], list) or not 1 <= len(rule["kinds"]) <= len(kinds)
                or not all(isinstance(k, str) and k in kinds for k in rule["kinds"])
                or len(set(rule["kinds"])) != len(rule["kinds"])
                or ("listener" in rule and (not isinstance(rule["listener"], str) or not OWNER.fullmatch(rule["listener"])))):
            raise ValueError("expected a server event and distinct item, fluid or energy capabilities")
        via = rule.get("via", [])
        if not isinstance(via, list) or len(via) > 3 or (via and "listener" not in rule):
            raise ValueError("expected up to three release-local mod-bus forwarders")
        entry = rule.get("entry", rule["site"])
        for binding in [entry, rule["site"], *via]:
            if (not isinstance(binding, list) or len(binding) != 2 or not all(isinstance(k, str) for k in binding)
                    or not OWNER.fullmatch(binding[0]) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}", binding[1])):
                raise ValueError("expected one exact archive-local capability method")
        if len(set(map(tuple, via))) != len(via):
            raise ValueError("expected a non-repeating mod-bus route")
        normalized[name] = {**rule, "entry": entry}
    return normalized


def forwards_capability_event(body, site):
    """One unmodified event passed to an exact archive-local static declaration."""
    if body[:1] != [("STATIC",)] or not 4 <= len(body) <= 120:
        return False
    expected = ("INVOKESTATIC", *site)
    if body.count(expected) != 1:
        return False
    for load, call in zip(body[1::2], body[2::2]):
        if load != ("LOAD", "0") or len(call) != 4 or call[0] != "INVOKESTATIC" or call[3] != CAP_EVENT_DESC:
            return False
        if call == expected:
            return True
    return False


def before_route(body, end, local, *, converges=False):
    """The original bus reaches this site on all explicit forward paths."""
    for pos, op in enumerate(body[1:end], 1):
        if op in {("STORE", local), ("STORE", "0"), ("?",), ("RETURN",), ("ATHROW",)}:
            return False
        if op[0].startswith(CONTROL):
            if (not converges or not op[0].startswith(("IF", "GOTO")) or len(op) != 2
                    or not op[1].isdigit() or not pos < int(op[1]) + 1 <= end):
                return False
    return True


def listener_registration(owner, body, entry):
    """Recognize a nonconditional callback on the original NeoForge mod bus."""
    if not 5 <= len(body) <= 600 or body[0] not in {("STATIC",), ("INSTANCE",)}:
        return
    local = "0" if body[0] == ("STATIC",) else "1"
    bus, receiver = ("LOAD", local), ("LOAD", "0")
    literal = ("CLASS", f"L{CAP_EVENT};")
    base = ("INVOKEINTERFACE", NEO_BUS, "addListener")
    static = ("LAMBDA", "accept", "()" + CONSUMER, "STATIC", *entry)
    bound = ("LAMBDA", "accept", f"(L{owner};)" + CONSUMER, "VIRTUAL", *entry)
    slots = [n for n, op in enumerate(body) if op in {static, bound}]
    if len(slots) != 1:
        return
    n = slots[0]
    direct = f"({CONSUMER})V"
    for prior, lambda_, desc, allowed in (
        ([bus, literal], static, f"(Ljava/lang/Class;{CONSUMER})V", True),
        ([bus], static, direct, True),
        ([bus, receiver], bound, direct, entry[0] == owner and local == "1"),
    ):
        start = n - len(prior)
        call = (*base, desc)
        if allowed and start >= 1 and before_route(body, start, local) and body[start:n + 2] == prior + [lambda_, call]:
            return call


def capability_hooks(index, owners):
    frames, selected = bytearray(), []
    for owner in sorted(owners):
        if (body := index.read_class(owner)) is not None:
            frames.extend(struct.pack(">I", len(body)))
            frames.extend(body)
            selected.append(owner)
    return {
        owner: row for owner, line in zip(selected, read_classes("ReadPortHooks", frames), strict=True)
        if (row := json.loads(line)).get("owner") == owner
    } if frames else {}


def server_event(owner, annotations):
    from port_hooks import client_only, client_target, many

    return (not client_target(owner) and not client_only(owner, annotations, {})
            and all(many(a.get("dist")) != ["CLIENT"] and many(a.get("value")) != ["CLIENT"]
                    for a in annotations if a["@"] in {NEO_MOD, NEO_SUBSCRIBER}))


BUS_ARG = f"(L{NEO_BUS};)V"
MOD_ENTRY_CTORS = {BUS_ARG, MOD_CONSTRUCTOR, f"(L{NEO_BUS};Lnet/neoforged/api/distmarker/Dist;Lnet/neoforged/fml/ModContainer;)V"}


def bus_forwarder(body, caller, callee, tables):
    if not body or body[0] not in {("STATIC",), ("INSTANCE",)}:
        return False
    local = "0" if body[0] == ("STATIC",) else "1"
    next_body = tables.get(callee, [])
    if not next_body or next_body[0] not in {("STATIC",), ("INSTANCE",)}:
        return False
    static = next_body[0] == ("STATIC",)
    invoke = ("INVOKESTATIC" if static else "INVOKEVIRTUAL", *callee)
    if body.count(invoke) != 1:
        return False
    end = body.index(invoke)
    bus = ("LOAD", local)
    if static:
        return end >= 2 and body[end - 1] == bus and before_route(body, end - 1, local, converges=True)
    if (caller[1] != "<init>" or end < 4 or body[end - 3] != ("LOAD", "0") or body[end - 1] != bus
            or not before_route(body, end - 3, local, converges=True)):
        return False
    read = body[end - 2]
    if (len(read) != 4 or read[:2] != ("GETFIELD", caller[0]) or read[3] != f"L{callee[0]};"
            or ("INSTANCE", *read[2:]) not in tables.get((caller[0], "<fields>", "-"), ())):
        return False
    save = ("PUTFIELD", *read[1:])
    if body.count(save) != 1 or (at := body.index(save)) < 5 or at >= end - 3:
        return False
    return body[at - 4:at] == [
        ("LOAD", "0"), ("NEW", callee[0]), ("DUP",), ("INVOKESPECIAL", callee[0], "<init>", "()V")
    ] and not any(op[0].startswith(CONTROL) for op in body[:at])


def mod_bus_bindings(hooks, tables, listener, via, key, annotated):
    """Follow an archive-local bus route, never the globally registered game bus."""
    match = [k for k in tables if k[:2] == (listener, "<init>") and k[2] in MOD_ENTRY_CTORS]
    if len(match) != 1:
        return False
    cursor = match[0]
    for forwarder in via:
        if (next_ := (*forwarder, BUS_ARG)) == cursor:
            return False
        target = hooks.get(forwarder[0])
        labels = [] if not target else [
            a for m in target.get("methods", []) if m["method"] == next_[1] + next_[2]
            for a in m.get("annotations", [])
        ]
        if (not target or not server_event(forwarder[0], target.get("annotations", []) + labels)
                or not bus_forwarder(tables[cursor], cursor, next_, tables)):
            return False
        cursor = next_
    body = tables[cursor]
    if add := listener_registration(cursor[0], body, key):
        listed = [row for m in hooks[cursor[0]].get("methods", []) if m["method"] == cursor[1] + cursor[2]
                  for row in m.get("listeners", [])]
        return listed.count([f"{add[1]}.{add[2]}{add[3]}", f"L{CAP_EVENT};",
                             f"L{key[0]};{key[1]}{CAP_EVENT_DESC}"]) == 1
    if not annotated:
        return False
    call = ("INVOKEINTERFACE", NEO_BUS, "register", "(Ljava/lang/Object;)V")
    local = "0" if body[:1] == [("STATIC",)] else "1"
    pattern = [("LOAD", local), ("CLASS", f"L{key[0]};"), call]
    hits = [n for n in range(1, len(body) - 2) if body[n:n + 3] == pattern]
    return len(hits) == 1 and before_route(body, hits[0], local)


def cap_binding(rule):
    return tuple(rule["entry"]), tuple(rule["site"]), rule.get("listener"), tuple(map(tuple, rule.get("via", ())))


def active_capability_entries(index, namespace, rules):
    """Separate a reachable server mod-bus callback from a method that only looks like one."""
    candidates = set(map(cap_binding, rules))
    listeners = {owner for _, _, listener, via in candidates if listener for owner in [listener, *(x[0] for x in via)]}
    hooks = capability_hooks(index, {owner for entry, site, _, _ in candidates for owner in (entry[0], site[0])} | listeners)
    typed = ClassIndex(index.archive, index.hashes, {"--typed-tables": "<type>"})
    typed.add(listeners)
    methods = index.tables["--tables"]
    active = set()
    for (owner, member), site, listener, via in candidates:
        key = owner, member, CAP_EVENT_DESC
        if key not in methods or owner not in hooks or site[0] not in hooks:
            continue
        local = hooks[site[0]]
        site_labels = next((m.get("annotations", []) for m in local["methods"]
                            if m["method"] == site[1] + CAP_EVENT_DESC), [])
        if not server_event(site[0], local.get("annotations", []) + site_labels):
            continue
        cls = hooks[owner]
        annotations = cls.get("annotations", [])
        method = next((m for m in cls.get("methods", []) if m["method"] == member + CAP_EVENT_DESC), {})
        declared = method.get("annotations", [])
        if not server_event(owner, annotations + declared):
            continue
        if listener:
            source = hooks.get(listener, {})
            labels = source.get("annotations", [])
            if (not server_event(listener, labels) or not any(a["@"] == NEO_MOD and a.get("value") == namespace
                                                             for a in labels)
                    or (owner != listener and methods[key][:1] != [("STATIC",)])
                    or not mod_bus_bindings(hooks, typed.tables["--typed-tables"], listener, via, key,
                                            any(a["@"] == NEO_SUBSCRIBE for a in declared))):
                continue
        elif (methods[key][:1] != [("STATIC",)] or not any(a["@"] == NEO_SUBSCRIBE for a in declared)
              or not any(a["@"] == NEO_SUBSCRIBER and a.get("modid", namespace) in (namespace, "")
                         and a.get("bus", "MOD") == "MOD" for a in annotations)):
            continue
        active.add(((owner, member), site, listener, via))
    return active


def registered_capabilities(index, active, rule, owner, field, target):
    entry, site, listener, via = cap_binding(rule)
    methods = index.tables["--tables"]
    key = (*site, CAP_EVENT_DESC)
    body = methods.get(key, [])
    found = [(kind, callback) for holder, kind, callback in
             direct_capability_sites(body) + propagated_capability_sites(body, site[0], methods)
             if holder[:2] == (owner, field) and ("STATIC", field, holder[2]) in methods.get((owner, "<fields>", "-"), ())]
    observed = dict(found)
    error = f"{owner}.{field}: review changed or inactive capability registration"
    if ((entry, site, listener, via) not in active or len(found) != len(observed) or not set(rule["kinds"]) <= observed.keys()
            or (entry != site and (body[:1] != [("STATIC",)] or not forwards_capability_event(
                methods.get((*entry, CAP_EVENT_DESC), []), key)))):
        raise ValueError(error)
    index.add(observed[kind][0] for kind in rule["kinds"])
    for kind in rule["kinds"]:
        binding = observed[kind]
        method = methods.get(binding, [])
        static = method[:1] == [("STATIC",)] and binding[2].startswith((f"(L{target};", f"(L{ENTITY};"))
        bound = method[:1] == [("INSTANCE",)] and binding[0] == target and binding[2].startswith(f"({DIRECTION})")
        if (not (static or bound) or method[1:] == [("ACONST_NULL",), ("ARETURN",)]):
            raise ValueError(error)
    return {kind: {"entry": entry, "site": site, "listener": listener, "provider": observed[kind]}
            for kind in rule["kinds"]}
