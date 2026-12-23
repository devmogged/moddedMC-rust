"""Trace an exact block-entity builder through an archive-local service declaration."""

from collections import Counter, defaultdict
import hashlib
import re
import zipfile

from port_factory_named_sources import registrations, sealed_initializer
from port_factory_receivers import ClassIndex, MAX_DEPTH, OWNER
from port_factory_variants import REFERENCE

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
    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "owner", "groups"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+", policy["namespace"])
            or not isinstance(policy["owner"], str) or not OWNER.fullmatch(policy["owner"])
            or not isinstance(policy["groups"], list) or not 1 <= len(policy["groups"]) <= 16
            or not all(isinstance(k, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}", k) for k in policy["groups"])
            or len(set(policy["groups"])) != len(policy["groups"])):
        raise ValueError("expected a reviewed machine owner and distinct machine fields")
    namespace, owner = policy["namespace"], policy["owner"]
    release = Release(jar, normalize=False)
    if release.sha256 != expected or java_ids(jar) != {namespace}:
        raise ValueError("machine owner release or namespace changed")
    results = {}
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add([owner])
        code = index.tables["--tables"].get((owner, "<clinit>", "()V"), [])
        for field in policy["groups"]:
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
    return results


def machine_module(rows):
    import json
    lines = ["// Generated by scripts/port_factory_block_entities.py from released machine factories.", ""]
    for name, row in sorted(rows.items()):
        ids = row["blocks"]
        prefix = f"pub(crate) const {name}: [&str; {len(ids)}] ="
        value = "[" + ", ".join(map(json.dumps, ids)) + "];"
        if len(prefix) + 1 + len(value) <= 100:
            lines.append(prefix + " " + value)
        elif len(ids) == 1:
            lines.extend([prefix, "    " + value])
        else:
            lines.extend([prefix + " [", *(f"    {json.dumps(ident)}," for ident in ids), "];"])
    return ("\n".join(lines) + "\n").encode()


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
    if (len(provider) != 7 or provider[:4] != ("LAMBDA", "getCapability", "()" + CAP_PROVIDER, "STATIC")
            or not re.fullmatch(r"\(L[\w/$]+;" + DIRECTION + r"\)" + layout[1], provider[6])):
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
        if (event != receiver or len(holder) != 4 or holder[0] != "GETSTATIC" or holder[3] != REG_ENTRY
                or get != ENTRY_GET or cast != ("CHECKCAST", TYPE) or put != CAP_PUT
                or (call := capability_call(cap, provider)) is None):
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
