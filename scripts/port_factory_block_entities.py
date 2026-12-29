"""Trace an exact block-entity builder through an archive-local service declaration."""

from collections import Counter, defaultdict
import hashlib
import json
import re
import struct
import zipfile

from port_classfile import read_classes
from port_factory_named_sources import literal_registration_sites, registrations, sealed_initializer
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
        anchors = set(literal_registration_sites(tables, sites, ROOT))
        counts = Counter(name for _, _, name in anchors)
        for row, pc, name, field in candidates:
            if row["factory"] not in builders:
                continue
            supply, invoke, uses = builders[row["factory"]]
            sam = ("SAM", str(pc), "()Ljava/lang/Object;", FACTORY_DESC)
            owner = invoke[0]
            if (counts[name] != 1 or (row["caller"], pc, name) not in anchors
                    or sam not in sites.get(row["caller"], ())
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
    # A first field can follow one ordinary Registrate creative-tab setup.
    # The discarded result is not a block holder or a substitute builder:
    # the actual direct chain must reread the exact same registry field.
    tab = "Lnet/neoforged/neoforge/registries/DeferredHolder;"
    set_tab = ("INVOKEVIRTUAL", REGISTRATE, "setCreativeTab", f"({tab})L{REGISTRATE};")
    if (len(chain) >= 9 and chain[0] == chain[4] and len(chain[0]) == 4
            and chain[0][0] == "GETSTATIC" and chain[0][3] == f"L{REGISTRATE};"
            and len(chain[1]) == 4 and chain[1][:2] == ("GETSTATIC", chain[0][1])
            and chain[1][3] == tab and chain[2:4] == [set_tab, ("POP",)]):
        chain = chain[4:]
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
    if (not isinstance(policy, dict) or not required <= policy.keys() <= required | {"archive", "capabilities", "fabric", "registration", "native_block_suffix",
                                                                  "native_registration_unions"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+", policy["namespace"])
            or not isinstance(policy["owner"], str) or not OWNER.fullmatch(policy["owner"])
            or not isinstance(policy["groups"], list) or not 1 <= len(policy["groups"]) <= 16
            or not all(isinstance(k, str) and re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}", k) for k in policy["groups"])
            or len(set(policy["groups"])) != len(policy["groups"])
            or policy.get("registration", "registrate") not in ("registrate", "deferred", "fabric_direct", "fabric_callback")):
        raise ValueError("expected a reviewed machine owner and distinct machine fields")
    namespace, owner = policy["namespace"], policy["owner"]
    suffix = policy.get("native_block_suffix", "")
    if not isinstance(suffix, str) or suffix and not re.fullmatch(r"_[a-z0-9_]{1,23}", suffix):
        raise ValueError("expected an explicit Rust native block ID suffix")
    caps = capability_policy(policy.get("capabilities", {}), policy["groups"])
    style = policy.get("registration", "registrate")
    uses_fabric = style in {"fabric_direct", "fabric_callback"}
    if ("fabric" in policy) != uses_fabric or uses_fabric and caps:
        raise ValueError("expected a Fabric registration policy separate from NeoForge capabilities")
    fabric_policy = policy.get("fabric")
    if isinstance(fabric_policy, dict) and "item_ports" in fabric_policy:
        ports = fabric_policy["item_ports"]
        if not isinstance(ports, list) or any(port not in policy["groups"] for port in ports):
            raise ValueError("Fabric item port fields must name selected physical machines")
    if "archive" in policy:
        from port_hooks import reviewed_gameplay_archive
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    release = Release.members(jar)
    if release.sha256 != expected or java_ids(jar, hashes=release.hashes) != {namespace}:
        raise ValueError("machine owner release or namespace changed")
    results = {}
    with zipfile.ZipFile(jar) as archive:
        mode = PRIVATE_TABLES if caps else "--typed-tables" if uses_fabric else "--tables"
        index = ClassIndex(archive, release.hashes, {mode: "<type>"})
        index.tables["--tables"] = index.tables[mode]
        index.add({owner, *(rule[key][0] for rule in caps.values() for key in ("entry", "site"))})
        active = active_capability_entries(index, namespace, caps.values())
        code = index.tables["--tables"].get((owner, "<clinit>", "()V"), [])
        fabric = (fabric_direct if style == "fabric_direct" else fabric_callback)(
            index, namespace, owner, policy["fabric"]) if uses_fabric else None
        for field in policy["groups"]:
            bindings = {}
            if fabric is not None:
                result = fabric(field)
                if not result:
                    raise ValueError(f"{owner}.{field}: review changed Fabric machine factory")
                target, ids, bindings = result
            elif style == "deferred":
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
            elif bindings:
                results[field]["capabilities"] = bindings
    if "native_registration_unions" in policy:
        native_registration_unions(results, policy)
    return results


def rust_string_array_lines(name, values):
    """Canonical static Rust strings, matching the reviewed rustfmt array layout."""
    prefix = f"pub(crate) const {name}: [&str; {len(values)}] ="
    value = "[" + ", ".join(map(json.dumps, values)) + "];"
    if len(prefix) + 1 + len(value) <= 100:
        return [prefix + " " + value]
    if len(values) == 1 or len(value) - 1 <= 60:
        # A short array literal fits rustfmt's default array_width on the continuation.
        return [prefix, "    " + value]
    return [prefix + " [", *(f"    {json.dumps(ident)}," for ident in values), "];"]


def native_registration_unions(rows, policy):
    """Expand only whole proven machine groups or existing capability aliases in native caller order."""
    if "native_registration_unions" not in policy:
        return {}
    selection = policy["native_registration_unions"]
    if not isinstance(selection, dict) or not 1 <= len(selection) <= 16:
        raise ValueError("expected bounded native machine registration unions")
    available = {}
    for name, row in rows.items():
        ids = row.get("native_blocks", row["blocks"])
        for source in [name, *(f"{name}_{kind.upper()}_PORTS" for kind in row.get("capabilities", {}))]:
            if source in available:
                raise ValueError("ambiguous prior machine group or capability alias")
            available[source] = ids
    result = {}
    for name, references in selection.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}_NATIVE_IDS", name)
                or name in available or not isinstance(references, list) or not 1 <= len(references) <= 16
                or any(not isinstance(source, str) or source not in available for source in references)
                or len(set(references)) != len(references)):
            raise ValueError("expected named unions of distinct whole machine groups or aliases")
        entries, occupied = [], set()
        for source in references:
            for index, ident in enumerate(available[source]):
                if ident in occupied:
                    raise ValueError("native machine union has a duplicate physical ID")
                occupied.add(ident)
                entries.append(f"{source}[{index}]")
        if not 1 <= len(entries) <= 64:
            raise ValueError("native machine union exceeds its physical ID bound")
        result[name] = entries
    return result


def machine_module(rows, policy=None):
    lines = ["// Generated by scripts/port_factory_block_entities.py from released machine factories.", ""]
    for name, row in sorted(rows.items()):
        ids = row.get("native_blocks", row["blocks"])
        lines.extend(rust_string_array_lines(name, ids))
        for kind in sorted(row.get("capabilities", {})):
            alias = f"pub(crate) const {name}_{kind.upper()}_PORTS: [&str; {len(ids)}] ="
            lines.extend([f"{alias} {name};"] if len(alias) + len(name) + 2 <= 100 else [alias, f"    {name};"])
    for name, entries in sorted(native_registration_unions(rows, policy or {}).items()):
        lines.extend(["", "#[rustfmt::skip]", f"pub(crate) const {name}: [&str; {len(entries)}] = [",
                      *(f"    {entry}," for entry in entries), "];"])
    return ("\n".join(lines) + "\n").encode()


def render_locked_native_machine_owner_unions(raw, prior, reviewed):
    """Render named native unions from the exact prior compiled owner/alias arrays, not Java extraction."""
    key = "native_registration_unions"
    required = {"namespace", "owner", "groups"}
    if (not isinstance(prior, dict) or not isinstance(reviewed, dict)
            or not required <= prior.keys() <= required | {"registration", "capabilities"}
            or reviewed.keys() != prior.keys() | {key}
            or any(reviewed[name] != value for name, value in prior.items())
            or not isinstance(prior["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+", prior["namespace"])
            or not isinstance(prior["owner"], str) or not OWNER.fullmatch(prior["owner"])
            or prior.get("registration", "registrate") not in ("registrate", "deferred")
            or not isinstance(prior["groups"], list) or not 1 <= len(prior["groups"]) <= 16
            or any(not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,39}", name)
                   for name in prior["groups"])
            or len(set(prior["groups"])) != len(prior["groups"])):
        raise ValueError("retained native machine unions need the unchanged primary compiled owner policy")
    caps = capability_policy(prior.get("capabilities", {}), prior["groups"])
    rows = {}
    # The locked compiled module has no Java factory bodies. Reconstruct only
    # the exact physical arrays and capability alias spelling, then round-trip
    # the complete old emitter. The caller independently verifies its Git digest.
    text = raw.decode("ascii")
    pattern = r"pub\(crate\) const ([A-Z][A-Z0-9_]{0,39}): \[&str; ([1-9][0-9]{0,2})\] =\s*(\[[^;]*\]);\n"
    for name, width, value in re.findall(pattern, text):
        ids = json.loads(re.sub(r",\s*\]$", "]", value))
        if (name not in prior["groups"] or name in rows or not isinstance(ids, list)
                or not 1 <= len(ids) <= 64 or len(ids) != int(width)
                or any(not isinstance(ident, str)
                       or not re.fullmatch(re.escape(prior["namespace"]) + r":[a-z0-9_]+", ident) for ident in ids)
                or len(set(ids)) != len(ids)):
            raise ValueError("invalid retained compiled machine owner array")
        row = {"blocks": ids}
        if name in caps:
            row["capabilities"] = dict.fromkeys(caps[name]["kinds"], {})
        rows[name] = row
    if rows.keys() != set(prior["groups"]) or machine_module(rows) != raw:
        raise ValueError("cannot reproduce the exact retained compiled machine owner module")
    result = machine_module(rows, reviewed)
    if not result.startswith(raw):
        raise ValueError("retained machine registration unions changed prior generated arrays")
    return result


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


def literal_block_array(ops, member, limit=10):
    """Read zero-based array stores; the caller proves each actual block operand."""
    if len(ops) < 6 or ops[0][0] != "INT" or ops[1] != ("ARRAY", BLOCK):
        return
    rows, start = [], 2
    for end in range(2, len(ops)):
        if ops[end] != ("AASTORE",):
            continue
        if ops[start:start + 2] != [("DUP",), ("INT", str(len(rows)))]:
            return
        if (value := member(ops[start + 2:end])) is None or value in rows:
            return
        rows.append(value)
        start = end + 1
    if start == len(ops) and 1 <= len(rows) <= limit and ops[0] == ("INT", str(len(rows))):
        return rows


def builder_supplier(factory, sam, result):
    if (len(factory) == 7 and factory[:4] == ("LAMBDA", sam, result, "CONSTRUCTOR")
            and factory[-2:] == ("<init>", INIT_ARGS + "V")):
        return factory[4]


def deferred_machine_builder(code):
    """Resolve one literal released Forge or NeoForge machine constructor."""
    args = f"(L{MAKE};[L{BLOCK};)"
    neo_end = [("INVOKESPECIAL", TYPE, "<init>", args + "V"), ("ARETURN",)]
    forge_end = [("INVOKESTATIC", BUILDER, "m_155273_", args + f"L{BUILDER};"), ("ACONST_NULL",),
                 ("INVOKEVIRTUAL", BUILDER, "m_58966_", f"(Lcom/mojang/datafixers/types/Type;)L{TYPE};"),
                 ("ARETURN",)]
    if not 10 <= len(code) <= 72 or code[:1] != [("STATIC",)]:
        return
    if code[1:3] == [("NEW", TYPE), ("DUP",)] and code[-2:] == neo_end:
        span, method, holder_types = code[3:-2], "create", {NEO_BLOCK_HOLDER, NEO_HOLDER, SUPPLIER}
    elif code[-4:] == forge_end:
        span, method, holder_types = code[1:-4], "m_155267_", {FORGE_HOLDER}
    else:
        return

    def holder(ops):
        if len(ops) != 3:
            return
        field, get, cast = ops
        if (len(field) == 4 and field[0] == "GETSTATIC" and field[3] in holder_types
                and get == ("INVOKEINTERFACE" if field[3] == SUPPLIER else "INVOKEVIRTUAL",
                            field[3][1:-1], "get", "()Ljava/lang/Object;")
                and cast == ("CHECKCAST", BLOCK)):
            return field[1:]

    if span and (target := builder_supplier(span[0], method, CREATOR_DESC)) and (rows := literal_block_array(span[1:], holder)):
        return target, rows


FABRIC_BUILDER = "net/fabricmc/fabric/api/object/builder/v1/block/entity/FabricBlockEntityTypeBuilder"
FABRIC_CTOR = f"L{FABRIC_BUILDER}$Factory;"
FABRIC_TAIL = [
    ("INVOKESTATIC", FABRIC_BUILDER, "create", f"({FABRIC_CTOR}[L{BLOCK};)L{FABRIC_BUILDER};"),
    ("INVOKEVIRTUAL", FABRIC_BUILDER, "build", f"()L{TYPE};"),
]


def fabric_builder(fragment):
    def member(ops):
        if (len(ops) == 1 and len(ops[0]) == 4 and ops[0][0] == "INVOKESTATIC"
                and ops[0][3] == f"()L{BLOCK};"):
            return ops[0][1:]
    if (9 <= len(fragment) <= 65 and fragment[-2:] == FABRIC_TAIL
            and (target := builder_supplier(fragment[0], "create", "()" + FABRIC_CTOR))
            and (rows := literal_block_array(fragment[1:-2], member))):
        return target, rows


IDENT = "Lnet/minecraft/resources/Identifier;"
BLOCK_OUT = f"()L{BLOCK};"
REGISTRY = "Lnet/minecraft/core/Registry;"
BLOCK_ROOT = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "BLOCK", "Lnet/minecraft/core/DefaultedRegistry;")
REGISTRY_PUT = ("INVOKESTATIC", REGISTRY[1:-1], "register",
                f"({REGISTRY}{IDENT}Ljava/lang/Object;)Ljava/lang/Object;")
MINECRAFT_CONTAINER_BASES = {
    ENTITY, ENTITY.rsplit("/", 1)[0] + "/BaseContainerBlockEntity",
    *(ENTITY.rsplit("/", 1)[0] + "/" + name + "BlockEntity" for name in
      ("Chest", "Barrel", "ShulkerBox", "Brushable", "DecoratedPot", "RandomizableContainer")),
}


def fabric_entry(index, namespace):
    from port_jar import decode
    try:
        info = index.archive.getinfo("fabric.mod.json")
        if info.file_size > 65536:
            return
        spec, _ = decode(index.archive.read(info), info.filename)
    except (KeyError, ValueError):
        return
    entrypoints = spec.get("entrypoints") if isinstance(spec, dict) else None
    entries = entrypoints.get("main", []) if isinstance(entrypoints, dict) else []
    if (not isinstance(entries, list) or len(entries) != 1 or not isinstance(entries[0], str)
            or spec.get("id") != namespace or spec.get("environment") == "client"):
        return
    owner = entries[0].replace(".", "/")
    if not OWNER.fullmatch(owner):
        return
    index.add([owner])
    body = index.tables["--tables"].get((owner, "onInitialize", "()V"))
    if body and body[:1] == [("INSTANCE",)]:
        return owner, body


def field_identifier(index, namespace, field):
    tail = deferred_fragment(index, field)
    call = ("INVOKESTATIC", IDENT[1:-1], "fromNamespaceAndPath", f"({STRING}{STRING}){IDENT}")
    if len(tail) == 2 and len(tail[1]) == 4 and tail[1][0] == "INVOKESTATIC" and tail[1][3] == f"({STRING}){IDENT}":
        helper = tail[1][1:]
        index.add([helper[0]])
        if index.tables["--tables"].get(helper) == [("STATIC",), ("STRING", namespace), ("LOAD", "0"), call, ("ARETURN",)]:
            tail = [("STRING", namespace), tail[0], call]
    if (len(tail) == 3 and tail[0] == ("STRING", namespace) and tail[2] == call
            and len(tail[1]) == 2 and tail[1][0] == "STRING" and re.fullmatch(r"[a-z0-9_]+", tail[1][1])):
        return tail[1][1]


def fabric_direct_values(index, namespace, entry, root, register):
    call = ("INVOKESTATIC", *register, "()V")
    if entry.count(call) != 1 or not before_route(entry, entry.index(call), "0", converges=True):
        raise ValueError("Fabric registration was not reached on the main entrypoint")
    index.add([register[0]])
    body = index.tables["--tables"].get(call[1:], [])
    if body[:1] != [("STATIC",)] or body[-1:] != [("RETURN",)] or (len(body) - 2) % 5:
        raise ValueError("expected a literal Fabric registry population")
    rows = {}
    for i in range(1, len(body) - 1, 5):
        registry, key, source, put, end = body[i:i + 5]
        if (registry != root or len(key) != 4 or key[0] != "GETSTATIC" or key[3] != IDENT
                or len(source) != 4 or source[0] != "GETSTATIC" or put != REGISTRY_PUT or end != ("POP",)
                or source[1:] in rows or not (ident := field_identifier(index, namespace, key[1:]))):
            raise ValueError("unverified static Fabric registry value")
        rows[source[1:]] = ident
    if len(rows) != len(set(rows.values())):
        raise ValueError("ambiguous Fabric registry")
    return rows


def main_allocated_receiver(index, entry, slot):
    declared = ("PUTSTATIC", *slot)
    count = entry.count(declared)
    end = entry.index(declared) if count == 1 else 0
    if end < 4 or not before_route(entry, end - 3, "0"):
        return
    make, dup, init = entry[end - 3:end]
    if (len(make) != 2 or make[0] != "NEW" or dup != ("DUP",)
            or init != ("INVOKESPECIAL", make[1], "<init>", "()V")):
        return
    index.add([make[1]])
    tables = index.tables["--tables"]
    if init[1:] in tables and any(("IMPLEMENTS", slot[2][1:-1]) in ops
                                 for k, ops in tables.items() if k[:2] == (make[1], "<type>")):
        return make[1]


def fabric_getter(index, entry, key, values):
    index.add([key[0]])
    methods = index.tables["--tables"]
    getter = methods.get(key, [])
    if len(getter) != 4 or getter[:1] != [("STATIC",)] or getter[-1:] != [("ARETURN",)]:
        return
    root, call = getter[1:3]
    if (len(root) != 4 or root[0] != "GETSTATIC" or call != ("INVOKEINTERFACE", root[3][1:-1], key[1], key[2])
            or not (owner := main_allocated_receiver(index, entry, root[1:]))):
        return
    actual = methods.get((owner, *key[1:]), [])
    if (len(actual) == 3 and actual[:1] == [("INSTANCE",)] and actual[1][0] == "GETSTATIC"
            and actual[-1:] == [("ARETURN",)]):
        return values.get(actual[1][1:])


def fabric_direct(index, namespace, owner, rule):
    if (not isinstance(rule, dict) or rule.keys() != {"entities", "blocks"} or not isinstance(rule["entities"], str)
            or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}", rule["entities"])
            or not isinstance(rule["blocks"], list) or len(rule["blocks"]) != 2
            or not all(isinstance(v, str) and OWNER.fullmatch(v) for v in rule["blocks"])):
        raise ValueError("expected a Fabric main-entrypoint block and block-entity registrar")
    if not (main := fabric_entry(index, namespace)):
        raise ValueError("unknown Fabric main entrypoint")
    _, entry = main
    entities = fabric_direct_values(index, namespace, entry, ROOT, (owner, rule["entities"]))
    blocks = fabric_direct_values(index, namespace, entry, BLOCK_ROOT, rule["blocks"])
    if entry.index(("INVOKESTATIC", *rule["blocks"], "()V")) >= entry.index(("INVOKESTATIC", owner, rule["entities"], "()V")):
        raise ValueError("Fabric physical blocks must be registered first")

    def bind(field):
        slot = (owner, field, f"L{TYPE};")
        if slot not in entities or not (built := fabric_builder(deferred_fragment(index, slot))):
            return
        target, getters = built
        index.add([target])
        methods = index.tables["--tables"]
        if ((target, "<init>", INIT_ARGS + "V") not in methods
                or not any(ancestry(index, target, base) for base in MINECRAFT_CONTAINER_BASES)):
            return
        return target, [fabric_getter(index, entry, key, blocks) for key in getters], {}
    return bind


GET_SUPPLIER = ("INVOKEINTERFACE", SUPPLIER[1:-1], "get", "()Ljava/lang/Object;")
NON_NULL = ("INVOKESTATIC", "java/util/Objects", "requireNonNull", "(Ljava/lang/Object;)Ljava/lang/Object;")
REG_CALLBACK_DESC = f"({IDENT}{SUPPLIER}){SUPPLIER}"


def interface_record_projection(index, target, interface):
    index.add([target])
    return any(("IMPLEMENTS", interface) in ops for k, ops in index.tables["--tables"].items()
               if k[:2] == (target, "<type>"))


def direct_callback(index, common, actual):
    """The supplier registers under the original key and gives back that exact object."""
    if not interface_record_projection(index, actual, common):
        return False
    methods = index.tables["--tables"]
    body = methods.get((actual, "register", REG_CALLBACK_DESC), [])
    if len(body) != 11:
        return False
    field, hold = body[2], body[9]
    if (len(field) != 4 or field[:2] != ("GETFIELD", actual) or field[3] != REGISTRY
            or len(hold) != 7 or hold[:5] != ("LAMBDA", "get", "(Ljava/lang/Object;)" + SUPPLIER, "STATIC", actual)
            or hold[6] != "(Ljava/lang/Object;)Ljava/lang/Object;"):
        return False
    init = methods.get((actual, "<init>", f"({REGISTRY})V"), [])
    return (body == [("INSTANCE",), ("LOAD", "0"), field, ("LOAD", "1"), ("LOAD", "2"), GET_SUPPLIER,
                     REGISTRY_PUT, ("STORE", "3"), ("LOAD", "3"), hold, ("ARETURN",)]
            and methods.get(hold[4:]) == [("STATIC",), ("LOAD", "0"), ("ARETURN",)]
            and len(init) == 7 and init[:2] == [("INSTANCE",), ("LOAD", "0")]
            and init[2] in {("INVOKESPECIAL", parent, "<init>", "()V") for parent in ("java/lang/Record", "java/lang/Object")}
            and init[3:] == [("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", *field[1:]), ("RETURN",)])


def registration_reached(body, site, local):
    """Ignore complete earlier loops; none may branch past this registration or replace its bus."""
    for n, op in enumerate(body[1:], 1):
        if n < site and op in {("STORE", local), ("STORE", "0"), ("?",), ("ATHROW",), ("RETURN",)}:
            return False
        if op[0].startswith(CONTROL) and op[0] not in {"ATHROW", "RETURN"}:
            if len(op) != 2 or not op[1].isdigit():
                return False
            dest = int(op[1]) + 1    # Absolute instruction index includes the method header.
            if (n < site < dest) or (dest <= site < n):
                return False
    return True


def supplier_rows(index, body, registrar):
    consume = ("INVOKEINTERFACE", registrar, "register", REG_CALLBACK_DESC)
    results = []
    for n in range(5, len(body) - 1):
        make, setter = body[n - 1], body[n + 1]
        if body[n] != consume or len(make) != 7 or make[:2] != ("LAMBDA", "get") or len(setter) != 4:
            continue
        captured = make[2].partition(")")[0].count(";")
        start = n - 4 - captured
        if start < 1 or setter[0] != "INVOKEVIRTUAL" or setter[3] != f"({SUPPLIER})V":
            continue
        inst, bus, key, *args = body[start:n - 1]
        if (inst != ("GETSTATIC", setter[1], "INSTANCE", f"L{setter[1]};") or bus != ("LOAD", "1")
                or len(key) != 4 or key[0] != "GETSTATIC" or key[3] != IDENT
                or args != [("LOAD", str(j)) for j in range(2, 2 + captured)]
                or not registration_reached(body, start, "1")):
            continue
        index.add([setter[1]])
        store = index.tables["--tables"].get(setter[1:], [])
        if (len(store) != 5 or store[:3] != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1")]
                or len(store[3]) != 4 or store[3][:2] != ("PUTFIELD", setter[1]) or store[3][3] != SUPPLIER
                or store[-1] != ("RETURN",)):
            continue
        results.append((key[1:], store[3][1:], make))
    return results


def callback_factory(index, factory):
    methods = index.tables["--tables"]
    arg = f"[L{BLOCK};"
    candidates = [(k, b) for k, b in methods.items() if k[:2] == (factory, "create") and k[2].endswith(f"{arg})L{TYPE};")]
    if len(candidates) != 1:
        return
    key, body = candidates[0]
    provider = key[2][1:-len(f"{arg})L{TYPE};")]
    if not re.fullmatch(r"L[\w/$]+;", provider):
        return
    link = ("LAMBDA", "create", f"({provider}){FABRIC_CTOR}", "INTERFACE_VIRTUAL", provider[1:-1], "create",
            INIT_ARGS + f"L{ENTITY};")
    if body == [("INSTANCE",), ("LOAD", "1"), ("DUP",), NON_NULL, ("POP",), link, ("LOAD", "2"),
                *FABRIC_TAIL, ("ARETURN",)]:
        return provider


def callback_block_getter(index, ops, block_rows, namespace):
    if len(ops) != 2 or len(ops[1]) != 4:
        return
    root, call = ops
    owner = call[1]
    if (root != ("GETSTATIC", owner, "INSTANCE", f"L{owner};") or call[0] != "INVOKEVIRTUAL"
            or not call[3].startswith("()L")):
        return
    index.add([owner])
    terminal = call[3][3:-1]
    body = index.tables["--tables"].get(call[1:], [])
    if (len(body) != 8 or body[:2] != [("INSTANCE",), ("LOAD", "0")] or len(body[2]) != 4
            or body[2][:2] != ("GETFIELD", owner) or body[2][3] != SUPPLIER
            or body[3:] != [NON_NULL, ("CHECKCAST", SUPPLIER[1:-1]), GET_SUPPLIER,
                            ("CHECKCAST", terminal), ("ARETURN",)]):
        return
    bindings = [(key, make) for key, slot, make in block_rows if slot == body[2][1:]]
    if len(bindings) != 1:
        return
    key, make = bindings[0]
    if make == ("LAMBDA", "get", "()" + SUPPLIER, "CONSTRUCTOR", terminal, "<init>", "()V"):
        return field_identifier(index, namespace, key)


FABRIC_LOOKUP = "net/fabricmc/fabric/api/lookup/v1/block/BlockApiLookup"
FABRIC_ITEM_STORAGE = "net/fabricmc/fabric/api/transfer/v1/item/ItemStorage"
FABRIC_CONTAINER_STORAGE = "net/fabricmc/fabric/api/transfer/v1/item/ContainerStorage"
FABRIC_STORAGE = "Lnet/fabricmc/fabric/api/transfer/v1/storage/Storage;"
FABRIC_PREDICATE = "Ljava/util/function/Predicate;"
FABRIC_FUNCTION_ARGS = FABRIC_PREDICATE + FUNCTION * 2
FABRIC_ITEM_ADAPTER_DESC = f"({FABRIC_FUNCTION_ARGS}L{TYPE};)V"
FABRIC_LOOKUP_PROVIDER = f"L{FABRIC_LOOKUP}$BlockEntityApiProvider;"
CONTAINER = "Lnet/minecraft/world/Container;"


def fabric_item_storage_adapter(methods, adapter):
    """Check the actual sided wrapper, not a method name that suggests item storage."""
    if adapter[2] != FABRIC_ITEM_ADAPTER_DESC:
        return False
    body = methods.get(adapter, [])
    if len(body) != 14:
        return False
    forward = body[5]
    if (len(forward) != 7
            or forward[:5] != ("LAMBDA", "find", f"({FABRIC_FUNCTION_ARGS}){FABRIC_LOOKUP_PROVIDER}",
                               "STATIC", adapter[0])
            or forward[6] != f"({FABRIC_FUNCTION_ARGS}L{ENTITY};{DIRECTION}){FABRIC_STORAGE}"):
        return False
    if body != [
        ("INSTANCE",), ("GETSTATIC", FABRIC_ITEM_STORAGE, "SIDED", f"L{FABRIC_LOOKUP};"),
        ("LOAD", "1"), ("LOAD", "2"), ("LOAD", "3"), forward,
        ("INT", "1"), ("ARRAY", TYPE), ("DUP",), ("INT", "0"), ("LOAD", "4"), ("AASTORE",),
        ("INVOKEINTERFACE", FABRIC_LOOKUP, "registerForBlockEntities", f"({FABRIC_LOOKUP_PROVIDER}[L{TYPE};)V"),
        ("RETURN",),
    ]:
        return False
    apply = ("INVOKEINTERFACE", FUNCTION[1:-1], "apply", "(Ljava/lang/Object;)Ljava/lang/Object;")
    return methods.get(forward[4:]) == [
        ("STATIC",), ("LOAD", "0"), ("LOAD", "3"),
        ("INVOKEINTERFACE", FABRIC_PREDICATE[1:-1], "test", "(Ljava/lang/Object;)Z"), ("IFEQ", "16"),
        ("LOAD", "1"), ("LOAD", "3"), apply, ("CHECKCAST", ENTITY), ("STORE", "5"),
        ("LOAD", "2"), ("LOAD", "5"), apply, ("CHECKCAST", CONTAINER[1:-1]), ("LOAD", "4"),
        ("INVOKESTATIC", FABRIC_CONTAINER_STORAGE, "of", f"({CONTAINER}{DIRECTION})L{FABRIC_CONTAINER_STORAGE};"),
        ("ARETURN",), ("ACONST_NULL",), ("ARETURN",),
    ]


def fabric_item_provider(index, loader, entry, body, holder, target):
    """Bind a reached callback to the same supplier registered as this physical machine."""
    methods = index.tables["--tables"]
    owner = holder[0]
    index.add([owner])
    marker = ("CLASS", f"L{target};")
    prefix = [marker, ("DUP",), NON_NULL, ("POP",)]
    type_check = ("LAMBDA", "test", f"(Ljava/lang/Class;){FABRIC_PREDICATE}", "VIRTUAL",
                  "java/lang/Class", "isInstance", "(Ljava/lang/Object;)Z")
    cast = ("LAMBDA", "apply", f"(Ljava/lang/Class;){FUNCTION}", "VIRTUAL",
            "java/lang/Class", "cast", "(Ljava/lang/Object;)Ljava/lang/Object;")
    bound = [("LOAD", "0"), *prefix, type_check, *prefix, cast]
    matches = []
    for pos in range(14, len(body)):
        call = body[pos]
        if (len(call) != 4 or call[:2] != ("INVOKEVIRTUAL", loader)
                or call[3] != FABRIC_ITEM_ADAPTER_DESC or body[pos-14:pos-3] != bound):
            continue
        provider, receiver, getter = body[pos - 3:pos]
        if (len(getter) != 4 or getter[:2] != ("INVOKEVIRTUAL", owner)
                or getter[3] != f"()L{TYPE};" or receiver != ("GETSTATIC", owner, "INSTANCE", f"L{owner};")
                or methods.get(getter[1:]) != [
                    ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", *holder), NON_NULL,
                    ("CHECKCAST", SUPPLIER[1:-1]), GET_SUPPLIER, ("CHECKCAST", TYPE), ("ARETURN",),
                ]):
            continue
        if (len(provider) != 7
                or provider[:5] != ("LAMBDA", "apply", "()" + FUNCTION, "VIRTUAL", target)
                or provider[6] != "()" + CONTAINER or provider[4:] not in methods
                or not before_route(body, pos - 14, "0", converges=True)
                or not fabric_item_storage_adapter(methods, call[1:])):
            return
        matches.append({"entry": entry, "site": call[1:], "provider": provider[4:]})
    if len(matches) == 1:
        return matches[0]


def fabric_outline_materials(index, namespace, common, ids, rule, bindings, outline_properties):
    """Follow real Fabric Block and Item registry callbacks to the same full-outline holder.

    Keep the existing callback/identifier/holder recognition shared with machine factories.
    A new arbitrary subclass or an unrelated item with the same textual name is not a donor.
    """
    if (not isinstance(rule, dict) or set(rule) != {"load", "blocks", "items", "simple_items"}
            or any(not isinstance(v, str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}", v)
                   for v in rule.values())
            or not isinstance(bindings, dict) or set(bindings) != set(ids)
            or any(not isinstance(b, dict) or set(b) != {"field", "getter"}
                   or any(not isinstance(v, str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}", v)
                          for v in b.values()) for b in bindings.values())
            or not (main := fabric_entry(index, namespace))):
        raise ValueError("invalid Fabric outline material policy or entrypoint")
    loader, boot = main
    invoke = ("INVOKEVIRTUAL", loader, rule["load"], "()V")
    if (boot.count(invoke) != 1 or boot[boot.index(invoke) - 1] != ("LOAD", "0")
            or not before_route(boot, boot.index(invoke) - 1, "0", converges=True)
            or not ancestry(index, loader, common)):
        raise ValueError("unverified Fabric outline entrypoint")
    index.require([loader, common])
    methods = index.tables["--tables"]
    route = methods.get(invoke[1:], [])
    calls = {}
    for name in ("blocks", "items"):
        hits = [(n, op) for n, op in enumerate(route)
                if len(op) == 4 and op[:3] == ("INVOKEVIRTUAL", loader, rule[name])]
        if len(hits) != 1:
            raise ValueError("unverified Fabric " + name + " registration")
        calls[name] = hits[0]
    bn, bc = calls["blocks"]
    prefix = route[bn - 6:bn]
    args = re.fullmatch(r"\((L[\w/$]+;)(L[\w/$]+;)\)V", bc[3])
    if (len(prefix) != 6 or prefix[0] != ("LOAD", "0") or prefix[1][0] != "NEW"
            or not args or prefix[5][:1] != ("GETSTATIC",) or prefix[5][-1] != args[2]
            or not before_route(route, bn - 6, "0", converges=True)):
        raise ValueError("unverified block registry route")
    callback = prefix[1][1]
    ctor = ("INVOKESPECIAL", callback, "<init>", f"({REGISTRY})V")
    registrar = args[1][1:-1]
    index.require([callback])
    if (prefix[1:5] != [("NEW", callback), ("DUP",), BLOCK_ROOT, ctor]
            or not direct_callback(index, registrar, callback)):
        raise ValueError("block callback did not forward its registry and supplier")
    block_rows = supplier_rows(index, methods.get((common, *bc[2:]), []), registrar)
    n, call = calls["items"]
    prefix = route[n - 7:n]
    item_root = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries", "ITEM",
                 "Lnet/minecraft/core/DefaultedRegistry;")
    desc = f"(L{registrar};)V"
    if (n <= bn or len(prefix) != 7 or call[3] != desc
            or prefix[:4] != [("NEW", callback), ("DUP",), item_root, ctor]
            or prefix[4][:1] != ("STORE",) or prefix[5:] != [("LOAD", "0"), ("LOAD", prefix[4][1])]
            or not before_route(route, n - 7, "0", converges=True)):
        raise ValueError("unverified item registry route")
    items = methods.get((common, *call[2:]), [])
    simple = [(n, op) for n, op in enumerate(items)
              if len(op) == 4 and op[0] in {"INVOKEVIRTUAL", "INVOKESPECIAL"}
              and op[1:] == (common, rule["simple_items"], desc)]
    if (len(simple) != 1 or items[simple[0][0] - 2:simple[0][0]] != [("LOAD", "0"), ("LOAD", "1")]
            or not registration_reached(items, simple[0][0] - 2, "1")):
        raise ValueError("unverified ordinary item registration route")
    item_body = methods.get((common, rule["simple_items"], desc), [])
    consume = ("INVOKEINTERFACE", registrar, "register", REG_CALLBACK_DESC)
    props = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"
    item_props = "Lnet/minecraft/world/item/Item$Properties;"
    block_item = "net/minecraft/world/item/BlockItem"
    component = "Lnet/minecraft/network/chat/Component;"
    resource = "Lnet/minecraft/resources/ResourceKey;"

    def plain_block(clazz):
        index.require([clazz])
        ctor = (clazz, "<init>", f"({IDENT})V")
        methods_only = {k for k in methods if k[0] == clazz and (not k[1].startswith("<") or k[1] == "<clinit>")}
        code = methods.get(ctor, [])
        if (ancestry(index, clazz, BLOCK) != [clazz, BLOCK] or methods_only or len(code) != 6
                or code[:3] != [("INSTANCE",), ("LOAD", "0"), ("LOAD", "1")]
                or code[3][:1] != ("INVOKESTATIC",) or code[3][-1] != f"({IDENT}){props}"
                or code[4:] != [("INVOKESPECIAL", BLOCK, "<init>", f"({props})V"), ("RETURN",)]):
            return False
        index.require([code[3][1]])
        provider = methods.get(code[3][1:], [])
        return (provider[:1] == [("STATIC",)] and provider[-1:] == [("ARETURN",)]
                and outline_properties(provider[1:-1], fresh=True, identifier=True))

    def plain_block_item(clazz):
        index.require([clazz])
        # The selected concrete item may add display/tooltip behavior, but
        # must inherit native BlockItem#getBlock and pass the same block to super.
        if ancestry(index, clazz, block_item) != [clazz, block_item] or any(
                k[0] == clazz and k[1] == "getBlock" for k in methods):
            return False
        desc1 = f"({IDENT}L{BLOCK};)V"
        desc2 = f"({IDENT}L{BLOCK};{component})V"
        desc3 = f"(L{BLOCK};{item_props}{component})V"
        return (methods.get((clazz, "<init>", desc1)) == [
                    ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"), ("ACONST_NULL",),
                    ("INVOKESPECIAL", clazz, "<init>", desc2), ("RETURN",)]
                and methods.get((clazz, "<init>", desc2)) == [
                    ("INSTANCE",), ("LOAD", "0"), ("LOAD", "2"), ("NEW", item_props[1:-1]), ("DUP",),
                    ("INVOKESPECIAL", item_props[1:-1], "<init>", "()V"),
                    ("INVOKEVIRTUAL", item_props[1:-1], "useBlockDescriptionPrefix", f"(){item_props}"),
                    ("LOAD", "2"), ("INVOKEVIRTUAL", BLOCK, "getDescriptionId", "()Ljava/lang/String;"),
                    ("INVOKEVIRTUAL", item_props[1:-1], "overrideDescription", f"(Ljava/lang/String;){item_props}"),
                    ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", resource), ("LOAD", "1"),
                    ("INVOKESTATIC", resource[1:-1], "create", f"({resource}{IDENT}){resource}"),
                    ("INVOKEVIRTUAL", item_props[1:-1], "setId", f"({resource}){item_props}"), ("LOAD", "3"),
                    ("INVOKESPECIAL", clazz, "<init>", desc3), ("RETURN",)]
                and methods.get((clazz, "<init>", desc3), []) == [
                    ("INSTANCE",), ("LOAD", "0"), ("LOAD", "1"), ("LOAD", "2"),
                    ("INVOKESPECIAL", block_item, "<init>", f"(L{BLOCK};{item_props})V"),
                    ("LOAD", "0"), ("LOAD", "1"), ("PUTFIELD", clazz, "block", f"L{BLOCK};"),
                    ("LOAD", "0"), ("LOAD", "3"), ("PUTFIELD", clazz, "helpText", component), ("RETURN",)])

    for name in ids:
        rule = bindings[name]
        selected = [(key, holder, make) for key, holder, make in block_rows if key[1] == rule["field"]]
        if len(selected) != 1:
            raise ValueError("ambiguous block material registration: " + name)
        key, holder, make = selected[0]
        index.require([key[0], holder[0], make[4]])
        if field_identifier(index, namespace, key) != name or make[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC"):
            raise ValueError("unverified original block material key: " + name)
        body = methods.get(make[4:], [])
        if len(body) != 6 or body[1][:1] != ("NEW",):
            raise ValueError("unverified block material factory: " + name)
        clazz = body[1][1]
        if (body != [("STATIC",), ("NEW", clazz), ("DUP",), ("GETSTATIC", *key),
                     ("INVOKESPECIAL", clazz, "<init>", f"({IDENT})V"), ("ARETURN",)]
                or not plain_block(clazz)):
            raise ValueError("unproved block material outline: " + name)
        getter = ("INVOKEVIRTUAL", holder[0], rule["getter"], f"()L{clazz};")
        if methods.get(getter[1:], []) != [
                ("INSTANCE",), ("LOAD", "0"), ("GETFIELD", *holder), NON_NULL,
                ("CHECKCAST", SUPPLIER[1:-1]), GET_SUPPLIER, ("CHECKCAST", clazz), ("ARETURN",)]:
            raise ValueError("unverified exact block material holder: " + name)

        sites = [i for i, op in enumerate(item_body) if op == consume and i >= 3
                 and item_body[i - 2] == ("GETSTATIC", *key)]
        if len(sites) != 1:
            raise ValueError("ambiguous item material registration: " + name)
        n = sites[0]
        make = item_body[n - 1]
        if (item_body[n - 3] != ("LOAD", "1") or make[:4] != ("LAMBDA", "get", "()" + SUPPLIER, "STATIC")
                or item_body[n + 1:n + 2] != [("POP",)]
                or not registration_reached(item_body, n - 3, "1")):
            raise ValueError("unverified original item material key: " + name)
        index.require([make[4]])
        body = methods.get(make[4:], [])
        if len(body) != 8 or body[1][:1] != ("NEW",):
            raise ValueError("unverified item material factory: " + name)
        item = body[1][1]
        if (body != [("STATIC",), ("NEW", item), ("DUP",), ("GETSTATIC", *key),
                     ("GETSTATIC", holder[0], "INSTANCE", f"L{holder[0]};"), getter,
                     ("INVOKESPECIAL", item, "<init>", f"({IDENT}L{BLOCK};)V"), ("ARETURN",)]
                or not plain_block_item(item)):
            raise ValueError("unproved native block item material: " + name)


def callback_block_registration(index, rows, namespace, selected):
    """The exact live block callback binds this literal key to this constructor."""
    field, path, owner = selected
    matches = [(key, make) for key, _, make in rows if key[1] == field]
    if len(matches) != 1:
        raise ValueError("missing or ambiguous selected Fabric block registration")
    key, make = matches[0]
    if (make != ("LAMBDA", "get", "()" + SUPPLIER, "CONSTRUCTOR", owner, "<init>", "()V")
            or field_identifier(index, namespace, key) != path):
        raise ValueError("unproved selected Fabric block constructor or key")
    return key


def fabric_callback(index, namespace, common, rule, *, selected_block=None):
    required = {"load", "blocks", "entities"}
    extra = {"capabilities", "item_ports"}
    if (not isinstance(rule, dict) or rule.keys() not in (required, required | extra)
            or any(not isinstance(rule[k], str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,127}", rule[k])
                   for k in rule.keys() - {"item_ports"})
            or ("item_ports" in rule and (not isinstance(rule["item_ports"], list)
                                         or not 1 <= len(rule["item_ports"]) <= 16
                                         or not all(isinstance(group, str) for group in rule["item_ports"])
                                         or len(set(rule["item_ports"])) != len(rule["item_ports"])))
            or not (main := fabric_entry(index, namespace))):
        raise ValueError("expected a Fabric callback registration route")
    loader, boot = main
    invoke = ("INVOKEVIRTUAL", loader, rule["load"], "()V")
    if (boot.count(invoke) != 1 or boot[boot.index(invoke)-1] != ("LOAD", "0")
            or not before_route(boot, boot.index(invoke)-1, "0", converges=True) or not ancestry(index, loader, common)):
        raise ValueError("unverified Fabric register-content entrypoint")
    # ancestry proves the edge to the reviewed common owner, but stops on
    # that goal before loading its class. Callers need not pre-seed it.
    index.require({common})
    methods = index.tables["--tables"]
    route = methods.get(invoke[1:], [])
    capabilities = None
    if "item_ports" in rule:
        link = ("INVOKEVIRTUAL", loader, rule["capabilities"], "()V")
        if (boot.count(link) != 1 or boot.index(link) <= boot.index(invoke)
                or boot[boot.index(link)-1] != ("LOAD", "0")
                or not before_route(boot, boot.index(link)-1, "0", converges=True)
                or not (capabilities := methods.get(link[1:]))):
            raise ValueError("unverified Fabric sided capability entrypoint")
    found = {}
    for marker, root, n_ops in (("blocks", BLOCK_ROOT, 6), ("entities", ROOT, 10)):
        sites = [(n, call) for n, call in enumerate(route)
                 if len(call) == 4 and call[:3] == ("INVOKEVIRTUAL", loader, rule[marker])]
        if len(sites) != 1:
            raise ValueError("unverified Fabric callback registration method")
        n, call = sites[0]
        prefix = route[n - n_ops:n]
        if (n < n_ops or prefix[:1] != [("LOAD", "0")] or prefix[1][0] != "NEW"
                or not before_route(route, n - n_ops, "0", converges=True)):
            raise ValueError("conditional or unknown Fabric registry routing")
        callback = prefix[1][1]
        if prefix[1:5] != [("NEW", callback), ("DUP",), root, ("INVOKESPECIAL", callback, "<init>", f"({REGISTRY})V")]:
            raise ValueError("Fabric callback is attached to the wrong registry")
        args = re.fullmatch(r"\((L[\w/$]+;)(L[\w/$]+;)?(L[\w/$]+;)\)V", call[3])
        if not args or not direct_callback(index, args[1][1:-1], callback):
            raise ValueError("registry callback did not preserve its requested registry and supplier")
        registrars = args[1][1:-1]
        found[marker] = supplier_rows(index, methods.get((common, *call[2:]), []), registrars)
        if marker == "blocks":
            if args[2]:
                raise ValueError("invalid Fabric block callback arguments")
        else:
            if not args[2] or prefix[5][0] != "NEW":
                raise ValueError("missing physical Fabric factory")
            made = prefix[5][1]
            dispatch = args[2][1:-1]
            if (prefix[5:9] != [("NEW", made), ("DUP",), ("LOAD", "0"),
                               ("INVOKESPECIAL", made, "<init>", f"(L{loader};)V")]
                    or not interface_record_projection(index, made, dispatch) or not (provider := callback_factory(index, made))):
                raise ValueError("Fabric factory did not forward the original provider and block array")

    if selected_block is not None:
        return callback_block_registration(index, found["blocks"], namespace, selected_block)

    def bind(field):
        selected = [(key, holder, factory) for key, holder, factory in found["entities"] if key[1] == field]
        if len(selected) != 1:
            return
        key, holder, make = selected[0]
        if not field_identifier(index, namespace, key):
            return
        body = methods.get(make[4:], [])
        finish = [("INVOKEINTERFACE", dispatch, "create", f"({provider}[L{BLOCK};)L{TYPE};"), ("ARETURN",)]
        if len(body) < 11 or body[:2] != [("STATIC",), ("LOAD", "0")] or body[-2:] != finish:
            return
        target = builder_supplier(body[2], "create", "()" + provider)
        read = lambda ops: callback_block_getter(index, ops, found["blocks"], namespace)
        if not target or not (rows := literal_block_array(body[3:-2], read)):
            return
        index.add([target])
        if ((target, "<init>", INIT_ARGS + "V") in methods
                and any(ancestry(index, target, base) for base in MINECRAFT_CONTAINER_BASES)):
            bindings = {}
            if field in rule.get("item_ports", ()):
                evidence = fabric_item_provider(index, loader, link[1:], capabilities, holder, target)
                if evidence is None:
                    raise ValueError(f"{common}.{field}: unproved sided Fabric item provider")
                bindings["item"] = evidence
            return target, rows, bindings
    return bind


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
