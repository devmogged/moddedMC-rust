"""Review literal component codec inputs and generate proven scalar bindings."""

import zipfile
from collections import Counter

from port_classfile import owner_method_items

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


# Released scalar item components. Verify real registration and original
# scalar codec together; native stack custody/legacy defaults remain callers.
SCALAR_COMPONENT_MODULE = "src/release_scalar_components.rs"
_DC = TYPE
_DCB = BUILDER
_CODEC = "com/mojang/serialization/Codec"
_STREAM = "net/minecraft/network/codec/StreamCodec"
_BYTE_CODECS = "net/minecraft/network/codec/ByteBufCodecs"
_SUP = "java/util/function/Supplier"
_DEFERRED = "net/neoforged/neoforge/registries/DeferredRegister"
_DEFERRED_DC = _DEFERRED + "$DataComponents"
_DEFERRED_HOLDER = "net/neoforged/neoforge/registries/DeferredHolder"
_BUS = "net/neoforged/bus/api/IEventBus"
_REGISTRY = "net/minecraft/core/Registry"
_BUILTIN = "net/minecraft/core/registries/BuiltInRegistries"
_REGISTRIES = "net/minecraft/core/registries/Registries"
_RKEY = "net/minecraft/resources/ResourceKey"
_IDENT = "net/minecraft/resources/Identifier"


def scalar_load(slot):
    return "LOAD", str(slot)


def scalar_codecs(kind, code, style):
    # Reuse the existing production component builder operand reader. Its
    # DFU PrimitiveCodec descriptor support is essential for INT/LONG.
    if style == "operator":
        if code[:2] != [("STATIC",), scalar_load(0)] or code[-1:] != [("ARETURN",)]:
            raise ValueError("unproved scalar builder operator receiver")
        code = [*START, *code[2:-1], *END]
    elif code[:len(NEW) if style == "new" else len(START)] != (NEW if style == "new" else START):
        raise ValueError("unproved scalar fresh builder")
    parsed = operands(code)
    codec, field, network = {
        "int": (_CODEC, "INT", "INT"),
        "bool": (_CODEC, "BOOL", "BOOL"),
        "non_negative_int": ("net/minecraft/util/ExtraCodecs", "NON_NEGATIVE_INT", "VAR_INT"),
        "long": (_CODEC, "LONG", "VAR_LONG"),
    }[kind]
    persisted = {(codec, field, f"L{_CODEC};")}
    if codec == _CODEC:
        persisted.add((codec, field, PRIMITIVE))
    if (parsed is None or parsed[1] or parsed[0].keys() != {"persistent", "network"}
            or not isinstance(parsed[0]["persistent"], tuple) or parsed[0]["persistent"] not in persisted
            or parsed[0]["network"] != (_BYTE_CODECS, network, f"L{_STREAM};")):
        raise ValueError("unproved scalar component factory or codec")


def scalar_body(methods, owner, name, desc, mode):
    from port_classfile import straight_line
    body = methods.get((owner, name, desc), ())
    if (body[:1] != [(mode,)] or len(body) > 4096 or not straight_line(body[1:])
            or body[-1:] not in [[("RETURN",)], [("ARETURN",)]]):
        raise ValueError("unproved linear scalar component registration")
    return body[1:]


def scalar_lambda_code(methods, owner, op, argument, desc):
    if (len(op) != 7 or op[:5] != ("LAMBDA", argument[0], argument[1], "STATIC", owner)
            or op[6] != desc):
        raise ValueError("unproved scalar component factory or codec")
    return methods.get((owner, op[5], op[6]), [])


def scalar_lambda(methods, owner, op, argument, desc, body):
    if scalar_lambda_code(methods, owner, op, argument, desc) != [("STATIC",), *body]:
        raise ValueError("unproved scalar component factory or codec")


def scalar_field(methods, owner, field, desc, body):
    site = ("PUTSTATIC", owner, field, desc)
    if (("STATIC", field, desc) not in methods.get((owner, "<fields>", "-"), [])
            or body.count(site) != 1
            or sum(code.count(site) for _, code in owner_method_items(methods, owner)) != 1):
        raise ValueError("missing, mutable or repeated scalar registration field")
    return body.index(site)


def scalar_path(op, namespace):
    import re
    if (len(op) != 2 or op[0] != "STRING" or not re.fullmatch(r"[a-z0-9_]+", op[1])):
        raise ValueError("expected released literal component path")
    return namespace + ":" + op[1]


def deferred_scalar(methods, rule, namespace):
    owner, field, kind = rule["owner"], rule["field"], rule["kind"]
    wrapped = rule["dialect"] == "builder_operator"
    holder_class = _DEFERRED_DC if wrapped else _DEFERRED
    holder = ("GETSTATIC", owner, rule["registry"], f"L{holder_class};")
    body = scalar_body(methods, owner, "<clinit>", "()V", "STATIC")
    end = scalar_field(methods, owner, rule["registry"], holder[3], body)
    if wrapped:
        initializer = [("GETSTATIC", _REGISTRIES, "DATA_COMPONENT_TYPE", f"L{_RKEY};"),
                       ("STRING", namespace),
                       ("INVOKESTATIC", _DEFERRED, "createDataComponents",
                        f"(L{_RKEY};Ljava/lang/String;)L{holder_class};")]
    else:
        initializer = [("GETSTATIC", _BUILTIN, "DATA_COMPONENT_TYPE", f"L{_REGISTRY};"),
                       ("STRING", namespace),
                       ("INVOKESTATIC", _DEFERRED, "create", f"(L{_REGISTRY};Ljava/lang/String;)L{holder_class};")]
    if end < 3 or body[end - 3:end] != initializer:
        raise ValueError("scalar holder is not the released data-component registry")
    attachment = scalar_body(methods, owner, "register", f"(L{_BUS};)V", "STATIC")
    if (len(attachment) != 4 or attachment[:2] != [holder, scalar_load(0)]
            or attachment[2] not in {("INVOKEVIRTUAL", declared, "register", f"(L{_BUS};)V")
                                     for declared in {_DEFERRED, holder_class}}
            or attachment[-1] != ("RETURN",)):
        raise ValueError("unproved released data-component registry attachment")
    if wrapped:
        # Create-style wrapper registers exactly the built/captured result.
        wrapper_desc = f"(Ljava/lang/String;Ljava/util/function/UnaryOperator;)L{_DC};"
        wrapper = scalar_body(methods, owner, "register", wrapper_desc, "STATIC")
        head = [scalar_load(1), ("INVOKESTATIC", _DC, "builder", f"()L{_DCB};")]
        build = [("CHECKCAST", _DCB), ("INVOKEVIRTUAL", _DCB, "build", f"()L{_DC};"),
                 ("STORE", "2"), holder, scalar_load(0), scalar_load(2)]
        register = {("INVOKEVIRTUAL", declared, "register",
                     f"(Ljava/lang/String;L{_SUP};)L{_DEFERRED_HOLDER};")
                    for declared in {_DEFERRED, holder_class}}
        if (len(wrapper) != 14 or wrapper[:2] != head
                or wrapper[2] not in {("INVOKEINTERFACE", facade, "apply", "(Ljava/lang/Object;)Ljava/lang/Object;")
                                      for facade in {"java/util/function/UnaryOperator", "java/util/function/Function"}}
                or wrapper[3:9] != build or wrapper[10] not in register
                or wrapper[11:] != [("POP",), scalar_load(2), ("ARETURN",)]):
            raise ValueError("unproved scalar registry forwarding wrapper")
        result = wrapper[9]
        if (len(result) != 7 or result[6] not in {f"(L{_DC};)L{_DC};", f"(L{_DC};)Ljava/lang/Object;"}):
            raise ValueError("unproved captured scalar registration result")
        scalar_lambda(methods, owner, result, ("get", f"(L{_DC};)L{_SUP};"),
                      result[6], [scalar_load(0), ("ARETURN",)])
        site = scalar_field(methods, owner, field, f"L{_DC};", body)
        if (site < 3 or site <= end or
                body[site - 1] != ("INVOKESTATIC", owner, "register", wrapper_desc)):
            raise ValueError("missing actual scalar wrapper registration")
        path = scalar_path(body[site - 3], namespace)
        factory = scalar_lambda_code(methods, owner, body[site - 2],
                                     ("apply", "()Ljava/util/function/UnaryOperator;"),
                                     f"(L{_DCB};)L{_DCB};")
        scalar_codecs(kind, factory, "operator")
    else:
        site = scalar_field(methods, owner, field, f"L{_SUP};", body)
        if (site < 4 or site <= end or body[site - 4] != holder
                or body[site - 1] != ("INVOKEVIRTUAL", _DEFERRED, "register",
                                      f"(Ljava/lang/String;L{_SUP};)L{_DEFERRED_HOLDER};")):
            raise ValueError("missing actual deferred scalar registration")
        path = scalar_path(body[site - 3], namespace)
        factory = scalar_lambda_code(methods, owner, body[site - 2], ("get", f"()L{_SUP};"), f"()L{_DC};")
        scalar_codecs(kind, factory, "new")
    if body.count(("STRING", path.split(":", 1)[1])) != 1:
        raise ValueError("ambiguous released scalar component path")
    return path


def direct_registry_callback(methods, owner, entry, callback, direct, namespace, metadata):
    """Shared exact Fabric entrypoint and actual direct registry callback proof."""
    if (metadata.get("id") != namespace or metadata.get("entrypoints", {}).get("main") != [entry.replace("/", ".")]
            or ("IMPLEMENTS", "net/fabricmc/api/ModInitializer") not in methods.get((entry, "<type>", owner), [])
            or ("IMPLEMENTS", callback) not in methods.get((direct, "<type>", "java/lang/Record"), [])):
        raise ValueError("missing actual Fabric scalar component entrypoint")
    callback_desc = f"(L{_IDENT};L{_SUP};)L{_SUP};"
    call_desc = f"(L{callback};)V"
    if methods.get((callback, "register", callback_desc)) != [("?",)]:
        raise ValueError("unproved released component registry callback signature")
    callback_ctor = scalar_body(methods, direct, "<init>", f"(L{_REGISTRY};)V", "INSTANCE")
    registry_ref = ("GETFIELD", direct, "registry", f"L{_REGISTRY};")
    if (("INSTANCE", "registry", registry_ref[3]) not in methods.get((direct, "<fields>", "-"), [])
            or callback_ctor != [scalar_load(0), ("INVOKESPECIAL", "java/lang/Record", "<init>", "()V"),
                                 scalar_load(0), scalar_load(1), ("PUTFIELD", *registry_ref[1:]), ("RETURN",)]):
        raise ValueError("unproved direct registry callback constructor")
    forwarding = scalar_body(methods, direct, "register", callback_desc, "INSTANCE")
    if (len(forwarding) != 10 or forwarding[:8] != [
            scalar_load(0), registry_ref, scalar_load(1), scalar_load(2),
            ("INVOKEINTERFACE", _SUP, "get", "()Ljava/lang/Object;"),
            ("INVOKESTATIC", _REGISTRY, "register", f"(L{_REGISTRY};L{_IDENT};Ljava/lang/Object;)Ljava/lang/Object;"),
            ("STORE", "3"), scalar_load(3)] or forwarding[-1] != ("ARETURN",)):
        raise ValueError("unproved direct scalar registry callback")
    scalar_lambda(methods, direct, forwarding[8], ("get", f"(Ljava/lang/Object;)L{_SUP};"),
                  "(Ljava/lang/Object;)Ljava/lang/Object;", [scalar_load(0), ("ARETURN",)])
    return callback_desc, call_desc


def direct_scalar(methods, rule, namespace, metadata):
    # Fabric callback proof includes the real main entry and registry kind.
    (owner, entry, callback, direct, holder, ident, field, setter, kind) = (
        rule[key] for key in ("owner", "entry", "callback", "direct", "holder", "identifier",
                             "field", "setter", "kind"))
    callback_desc, call_desc = direct_registry_callback(methods, owner, entry, callback, direct, namespace, metadata)
    content = scalar_body(methods, entry, "registerContent", "()V", "INSTANCE")
    selected = [i for i, op in enumerate(content) if len(op) == 4 and
                op[0] == "INVOKEVIRTUAL" and op[1] in {entry, owner} and op[2:] == ("registerDataComponents", call_desc)]
    prefix = [scalar_load(0), ("NEW", direct), ("DUP",),
              ("GETSTATIC", _BUILTIN, "DATA_COMPONENT_TYPE", f"L{_REGISTRY};"),
              ("INVOKESPECIAL", direct, "<init>", f"(L{_REGISTRY};)V")]
    if len(selected) != 1 or selected[0] < 5 or content[selected[0]-5:selected[0]] != prefix:
        raise ValueError("unproved actual Fabric data-component callback admission")
    initialize = scalar_body(methods, entry, "onInitialize", "()V", "INSTANCE")
    sites = [i for i, op in enumerate(initialize) if op in {
        (call, entry, "registerContent", "()V") for call in ("INVOKESPECIAL", "INVOKEVIRTUAL")}]
    if len(sites) != 1 or sites[0] == 0 or initialize[sites[0]-1] != scalar_load(0):
        raise ValueError("unproved main initializer component registration")
    identifier = scalar_body(methods, ident, "createIdentifier", f"(Ljava/lang/String;)L{_IDENT};", "STATIC")
    if identifier != [("STRING", namespace), scalar_load(0),
                      ("INVOKESTATIC", _IDENT, "fromNamespaceAndPath",
                       f"(Ljava/lang/String;Ljava/lang/String;)L{_IDENT};"), ("ARETURN",)]:
        raise ValueError("unproved scalar component namespace")
    binding = scalar_body(methods, holder, setter, f"(L{_SUP};)V", "INSTANCE")
    if (("STATIC", "INSTANCE", f"L{holder};") not in methods.get((holder, "<fields>", "-"), [])
            or binding != [scalar_load(0), scalar_load(1), ("PUTFIELD", holder, field, f"L{_SUP};"), ("RETURN",)]):
        raise ValueError("unproved scalar component setter")
    body = scalar_body(methods, owner, "registerDataComponents", call_desc, "INSTANCE")
    set_call = ("INVOKEVIRTUAL", holder, setter, f"(L{_SUP};)V")
    if body.count(set_call) != 1:
        raise ValueError("missing or repeated scalar component callback")
    end = body.index(set_call)
    if (end < 6 or body[end-6:end-4] != [("GETSTATIC", holder, "INSTANCE", f"L{holder};"), scalar_load(1)]
            or body[end-3] != ("INVOKESTATIC", ident, "createIdentifier", f"(Ljava/lang/String;)L{_IDENT};")
            or body[end-1] != ("INVOKEINTERFACE", callback, "register", callback_desc)):
        raise ValueError("unproved scalar call-site receiver")
    path = scalar_path(body[end-4], namespace)
    factory = scalar_lambda_code(methods, owner, body[end-2], ("get", f"()L{_SUP};"), f"()L{_DC};")
    scalar_codecs(kind, factory, "static")
    if body.count(("STRING", path.split(":", 1)[1])) != 1:
        raise ValueError("ambiguous released scalar component path")
    return path


SCALAR_OWNER_KEYS = {"owner", "entry", "callback", "direct", "holder", "identifier"}


def scalar_component_policy(policy):
    import re

    from port_factory_receivers import OWNER

    if (not isinstance(policy, dict)
            or policy.keys() - {"archive", "sha256", "namespace", "bindings", "native_stack_bindings"}
            or ("archive" in policy and "sha256" in policy)
            or not isinstance(policy.get("namespace"), str)
            or not re.fullmatch(r"[a-z][a-z0-9_]*", policy["namespace"])
            or policy["namespace"] == "minecraft" or not isinstance(policy.get("bindings"), dict)
            or not 1 <= len(policy["bindings"]) <= 64):
        raise ValueError("expected bounded released scalar component bindings")
    if "archive" in policy:
        archive = policy["archive"]
        if (not isinstance(archive, dict) or archive.keys() != {"file", "sha256"}
                or not isinstance(archive.get("file"), str)
                or not re.fullmatch(r"[a-zA-Z0-9_+.-]{1,126}\.jar", archive["file"])
                or not isinstance(archive.get("sha256"), str)
                or not re.fullmatch(r"[a-f0-9]{64}", archive["sha256"])):
            raise ValueError("invalid separate gameplay archive")
    base = {"owner", "field", "kind", "dialect"}
    for name, rule in policy["bindings"].items():
        if (not isinstance(name, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", name)
                or not isinstance(rule, dict) or not all(isinstance(value, str) for value in rule.values())
                or rule.get("kind") not in {"int", "non_negative_int", "long", "bool"}
                or rule.get("dialect") not in {"builder_operator", "deferred_supplier", "direct_callback"}
                or rule.keys() != (base | (SCALAR_OWNER_KEYS | {"setter"} if rule["dialect"] == "direct_callback" else {"registry"}))
                or any(not OWNER.fullmatch(rule[key]) for key in SCALAR_OWNER_KEYS & rule.keys())
                or any(not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", rule[key])
                       for key in {"field", "registry", "setter"} & rule.keys())):
            raise ValueError("invalid reviewed scalar component rule")
    if "native_stack_bindings" not in policy:
        return {}
    bindings = policy["native_stack_bindings"]
    if (not isinstance(bindings, dict) or not bindings or not bindings.keys() <= policy["bindings"].keys()):
        raise ValueError("expected native stack policies for reviewed scalar component bindings")
    if any(f"stack_{name}" in policy["bindings"] for name in bindings):
        raise ValueError("native scalar stack accessor name collides with an existing scalar binding")
    for spec in bindings.values():
        if (not isinstance(spec, dict) or spec.keys() not in ({"write"}, {"read", "write"})
                or spec.get("write") not in ("existing_only", "ensure_preserve", "ensure_revive")
                or ("read" in spec and (spec["read"] != "optional_compounds"
                                       or spec["write"] != "ensure_preserve"))):
            raise ValueError("invalid reviewed native scalar stack policy")
    return bindings


def released_scalar_components_module(jar, policy, expected=None):
    import hashlib
    import re
    import zipfile

    from port_factory_receivers import ClassIndex
    from port_hooks import reviewed_gameplay_archive
    from port_jar import MAX_MEMBER, Release, decode

    native_stack_bindings = scalar_component_policy(policy)
    namespace = policy["namespace"]
    if "archive" in policy:
        jar, pin = reviewed_gameplay_archive(jar, policy["archive"])
    else:
        # The existing module receipt supplies a primary source pin for
        # normal --against reproduction. A new standalone caller without a
        # receipt can instead explicitly pin its first reviewed source.
        pin = policy.get("sha256", expected)
        if (not isinstance(pin, str) or not re.fullmatch(r"[0-9a-f]{64}", pin)
                or expected is not None and expected != pin):
            raise ValueError("review exact scalar component release")
    release = Release(jar, normalize=False)
    if release.sha256 != pin:
        raise ValueError("changed scalar component release")
    selected = {}
    with zipfile.ZipFile(jar) as archive:
        proof = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"},
                           max_classes=64, max_member=MAX_MEMBER)
        owners = {rule[key] for rule in policy["bindings"].values() for key in SCALAR_OWNER_KEYS & rule.keys()}
        external = {_DC, _DCB, _CODEC, _STREAM, _BYTE_CODECS, _SUP, _DEFERRED, _DEFERRED_DC,
                    _DEFERRED_HOLDER, _BUS, _REGISTRY, _BUILTIN, _REGISTRIES, _RKEY, _IDENT,
                    "net/minecraft/util/ExtraCodecs", "net/fabricmc/api/ModInitializer",
                    "com/mojang/serialization/codecs/PrimitiveCodec",
                    "java/util/function/Function", "java/util/function/UnaryOperator",
                    "java/lang/Object", "java/lang/Record"}
        if owners & external or any(("class", name + ".class") in release.hashes or name in proof.versioned
                                    for name in external):
            raise ValueError("release shadows the reviewed scalar component API")
        proof.require(owners)
        methods = proof.tables["--typed-tables"]
        metadata = {}
        if any(rule["dialect"] == "direct_callback" for rule in policy["bindings"].values()):
            if ("other", "fabric.mod.json") not in release.hashes:
                raise ValueError("missing actual Fabric scalar component manifest")
            manifest = archive.getinfo("fabric.mod.json")
            if manifest.file_size > 64 << 10:
                raise ValueError("oversized scalar component loader manifest")
            raw = archive.read(manifest)
            if hashlib.sha256(raw).hexdigest() != release.hashes.get(("other", "fabric.mod.json")):
                raise ValueError("changed scalar component loader manifest")
            metadata, _ = decode(raw, manifest.filename)
            if not isinstance(metadata, dict) or not isinstance(metadata.get("entrypoints"), dict):
                raise ValueError("invalid scalar component loader manifest")
        for name, rule in sorted(policy["bindings"].items()):
            if rule["dialect"] == "direct_callback":
                path = direct_scalar(methods, rule, namespace, metadata)
            else:
                path = deferred_scalar(methods, rule, namespace)
            if any(row["id"] == path for row in selected.values()):
                raise ValueError("duplicate released scalar component binding")
            selected[name] = dict(id=path, kind=rule["kind"], owner=rule["owner"],
                                  field=rule["field"], dialect=rule["dialect"])
    return scalar_components_rust(selected, native_stack_bindings), selected


def scalar_components_rust(selected, native_stack_bindings=None):
    lines = ["// Generated from original typed scalar component registrations.",
             "// Accessors operate on the caller's existing native custom-data compound.",
             "// Physical stack ownership, defaults and malformed/legacy policy remain caller-owned.",
             "use fastnbt::Value;", "use std::collections::HashMap;", ""]
    for name, row in selected.items():
        kind = row["kind"]
        rust, variant = ("i64", "Long") if kind == "long" else ("i32", "Int")
        read = [f"        Some(Value::{variant}(value)) => Some(Some(*value)),"]
        write = f"Value::{variant}(value)"
        if kind == "bool":
            rust = "bool"
            read = ["        Some(Value::Byte(0)) => Some(Some(false)),",
                    "        Some(Value::Byte(1)) => Some(Some(true)),"]
            write = "Value::Byte(if value { 1 } else { 0 })"
        lines.extend([f"/// Release codec profile: {kind}. Distinguish absent from malformed native values.",
                      f'pub(crate) const {name.upper()}: &str = "{row["id"]}";',
                      f"pub(crate) fn read_{name}(data: &HashMap<String, Value>) -> Option<Option<{rust}>> {{",
                      f"    match data.get({name.upper()}) {{",
                      "        None => Some(None),", *read,
                      "        _ => None,", "    }", "}",
                      f"pub(crate) fn write_{name}(data: &mut HashMap<String, Value>, value: {rust}) {{",
                      f"    data.insert({name.upper()}.into(), {write});",
                      "}", ""])
    prior = ("\n".join(lines).rstrip() + "\n").encode()
    if not native_stack_bindings:
        return prior

    # Append only the explicitly selected native access paths. The original
    # registration/codec accessors above remain byte-identical.
    lines = []
    for name, spec in sorted(native_stack_bindings.items()):
        kind = selected[name]["kind"]
        rust = {"bool": "bool", "long": "i64"}.get(kind, "i32")
        if "read" in spec:
            lines.extend([
                "/// Absent compounds are absent data; malformed compounds/values are refused.",
                f"pub(crate) fn read_stack_{name}(stack: &HashMap<String, Value>) -> Option<Option<{rust}>> {{",
                '    let components = match stack.get("components") {',
                "        None => return Some(None),",
                "        Some(Value::Compound(parts)) => parts,",
                "        _ => return None,",
                "    };",
                '    let data = match components.get("minecraft:custom_data") {',
                "        None => return Some(None),",
                "        Some(Value::Compound(data)) => data,",
                "        _ => return None,",
                "    };",
                f"    read_{name}(data)",
                "}", "",
            ])
        mode = spec["write"]
        lines.extend([
            f"/// Native custom-data write path: {mode}. Item identity and payment remain caller-owned.",
            f"pub(crate) fn stack_custom_data_mut_{name}(",
            "    stack: &mut HashMap<String, Value>,",
            ") -> Option<&mut HashMap<String, Value>> {",
        ])
        if mode == "existing_only":
            lines.extend([
                '    let Value::Compound(components) = stack.get_mut("components")? else {',
                "        return None;",
                "    };",
                '    let Value::Compound(data) = components.get_mut("minecraft:custom_data")? else {',
                "        return None;",
                "    };",
            ])
        else:
            lines.extend([
                "    let Value::Compound(components) = stack",
                '        .entry("components".into())',
                "        .or_insert_with(|| Value::Compound(HashMap::new()))",
                "    else {",
                "        return None;",
                "    };",
            ])
            if mode == "ensure_revive":
                lines.append('    components.remove("!minecraft:custom_data");')
            lines.extend([
                "    let Value::Compound(data) = components",
                '        .entry("minecraft:custom_data".into())',
                "        .or_insert_with(|| Value::Compound(HashMap::new()))",
                "    else {",
                "        return None;",
                "    };",
            ])
        lines.extend([
            "    Some(data)", "}", "",
            f"pub(crate) fn write_stack_{name}(",
            "    stack: &mut HashMap<String, Value>,",
            f"    value: {rust},",
            ") -> Option<&mut HashMap<String, Value>> {",
            f"    let data = stack_custom_data_mut_{name}(stack)?;",
            f"    write_{name}(data, value);",
            "    Some(data)", "}", "",
        ])
    return prior + ("\n" + "\n".join(lines).rstrip() + "\n").encode()


def render_locked_native_scalar_stack_bindings(previous, before, after):
    """Reproduce the exact locked native scalar facts, then append opt-in stack paths."""
    import re

    old_bindings = scalar_component_policy(before)
    bindings = scalar_component_policy(after)
    if (old_bindings or not bindings
            or {key: value for key, value in after.items() if key != "native_stack_bindings"} != before):
        raise ValueError("retained native scalar stack bindings require the unchanged prior registration policy")
    if not isinstance(previous, bytes):
        raise ValueError("expected exact prior scalar component bytes")
    selected = {}
    text = previous.decode("utf-8")
    namespace = before["namespace"]
    for name, rule in sorted(before["bindings"].items()):
        prefix = f'pub(crate) const {name.upper()}: &str = "'
        pattern = rf'^{re.escape(prefix)}({re.escape(namespace)}:[a-z0-9_]+)";$'
        found = re.findall(pattern, text, re.MULTILINE)
        if len(found) != 1 or any(row["id"] == found[0] for row in selected.values()):
            raise ValueError("retained scalar component IDs differ from the prior compiled policy")
        selected[name] = dict(id=found[0], kind=rule["kind"], owner=rule["owner"],
                              field=rule["field"], dialect=rule["dialect"])
    if scalar_components_rust(selected) != previous:
        raise ValueError("retained scalar component bytes are not the canonical prior generated module")
    return scalar_components_rust(selected, bindings)
