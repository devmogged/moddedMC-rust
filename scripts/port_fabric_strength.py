"""Review-only material probes for immediate Fabric block suppliers.

Aliases: net.fabricmc:yarn:1.20.1+build.10:v2, mappings/mappings.tiny
SHA-256 of the mapping jar: 5444b470f35b892862908bb27314c0b5b325369fd60896d8d809e635d5371bea.
Do not infer an inherited strength, mod loading order, or runtime service selection.
"""

import hashlib
import re
import zipfile

import port_blocks as blocks
import port_factory_strength as strength
from port_classfile import class_members, constructor
from port_conditions import MOD_ID
from port_items import Registrations, method_groups
from port_jar import MAX_MEMBER, decode, identifier

FABRIC = "fabric.mod.json"
VERSION = "1.20.1"
# The version and digest describe the closed alias vocabulary already reviewed
# in the source. No mapping archive is loaded or fetched by this reader.
MAPPING_REFERENCE = "net.fabricmc:yarn:1.20.1+build.10:v2"
MAPPING_REFERENCE_SHA256 = "5444b470f35b892862908bb27314c0b5b325369fd60896d8d809e635d5371bea"
OBJ = "Ljava/lang/Object;"
STR = "Ljava/lang/String;"
SUP = "Ljava/util/function/Supplier;"
CLASS = "Ljava/lang/Class;"
LOADER = "java/util/ServiceLoader"
LOAD = f"({CLASS}){OBJ}"
BLOCK = "net/minecraft/class_2248"
PROPS = "net/minecraft/class_4970$class_2251"
COLOR = "net/minecraft/class_3620"
REG = "net/minecraft/class_2378"
KEY = "Lnet/minecraft/class_5321;"
ID = "net/minecraft/class_2960"
BLOCK_KEY = ("GETSTATIC", "net/minecraft/class_7924", "field_41254", KEY)
BLOCK_REG = ("GETSTATIC", "net/minecraft/class_7923", "field_41175", "Lnet/minecraft/class_7922;")
REGISTER = f"({STR}{SUP}){SUP}"
CREATE = f"({KEY}{SUP}{STR})"
INIT = f"(L{REG};{STR})V"
CALL = ("INVOKESTATIC", REG, "method_10230", f"(L{REG};L{ID};{OBJ}){OBJ}")
L0, L1, L2, L3, L4 = (("LOAD", str(i)) for i in range(5))
P = blocks.SETTINGS

# Translate a closed vocabulary of exact operands into the existing literal
# checker. Neither copy nor mapColor is evidence of an explicit strength.
ALIASES = {
    ("NEW", BLOCK): ("NEW", blocks.BLOCK),
    ("DUP",): ("DUP",),
    ("GETSTATIC", "net/minecraft/class_2246", "field_22108", f"L{BLOCK};"):
        ("GETSTATIC", blocks.BASE + "Blocks", "NETHERITE_BLOCK", f"L{blocks.BLOCK};"),
    ("INVOKESTATIC", PROPS, "method_9630", f"(Lnet/minecraft/class_4970;)L{PROPS};"):
        ("INVOKESTATIC", P, "ofFullCopy", f"(L{blocks.BEHAVIOUR};)L{P};"),
    ("INVOKESTATIC", PROPS, "method_9637", f"()L{PROPS};"): ("INVOKESTATIC", P, "of", f"()L{P};"),
    ("GETSTATIC", COLOR, "field_16020", f"L{COLOR};"):
        ("GETSTATIC", blocks.COLOR, "COLOR_RED", f"L{blocks.COLOR};"),
    ("INVOKEVIRTUAL", PROPS, "method_31710", f"(L{COLOR};)L{PROPS};"):
        ("INVOKEVIRTUAL", P, "mapColor", f"(L{blocks.COLOR};)L{P};"),
    ("INVOKEVIRTUAL", PROPS, "method_29292", f"()L{PROPS};"):
        ("INVOKEVIRTUAL", P, "requiresCorrectToolForDrops", f"()L{P};"),
    ("INVOKEVIRTUAL", PROPS, "method_9632", f"(F)L{PROPS};"):
        ("INVOKEVIRTUAL", P, "strength", f"(F)L{P};"),
    ("INVOKEVIRTUAL", PROPS, "method_9629", f"(FF)L{PROPS};"):
        ("INVOKEVIRTUAL", P, "strength", f"(FF)L{P};"),
    ("INVOKESPECIAL", BLOCK, "<init>", f"(L{PROPS};)V"):
        ("INVOKESPECIAL", blocks.BLOCK, "<init>", strength.CTOR),
    ("ARETURN",): ("ARETURN",),
}


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def literal(body):
    require(body[:2] == [("STATIC",), ("NEW", BLOCK)], "not a direct vanilla block supplier")
    require(any(len(step) >= 3 and step[:2] == ("INVOKEVIRTUAL", PROPS) and step[2] in {"method_9632", "method_9629"}
                for step in body), "no literal strength override")
    ops = [op if op[0] == "FLOAT" else ALIASES.get(op, ("?",)) for op in body[1:]]
    require(("?",) not in ops, "unmapped Fabric block operand")
    return strength.literal(ops, {})


def provider(methods, read, interface):
    name = "META-INF/services/" + interface.replace("/", ".")
    value = read(name).decode("utf-8").strip()
    require(re.fullmatch(r"[A-Za-z_$][\w$]*(?:\.[A-Za-z_$][\w$]*)*", value, re.ASCII),
            "missing or ambiguous declared provider")
    impl = value.replace(".", "/")
    require(methods.get((impl, "<type>", "java/lang/Object")) == [("IMPLEMENTS", interface)]
            and methods.get((impl, "<init>", "()V")) == [
                ("INSTANCE",), L0, ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"), ("RETURN",)]
            and (impl, "<clinit>", "()V") not in methods, "unverified declared provider")
    return impl


def service_chain(methods, classes, read, field, getter, helper):
    """Prove a top-level service declaration, not what a running loader selects."""
    require(field[0] == "GETSTATIC" and getter[0] == "INVOKEINTERFACE", "dynamic registry service")
    owner, platform = field[1], getter[1]
    require(field[3] == f"L{platform};" and getter[2:] == ("getRegistryHelper", f"()L{helper};")
            and ("STATIC", *field[2:]) in methods.get((owner, "<fields>", "-"), [])
            and classes.get((owner, "<clinit>", "()V")) == [
                ("CLASS", field[3]), ("INVOKESTATIC", owner, "load", LOAD),
                ("CHECKCAST", platform), ("PUTSTATIC", *field[1:]), ("RETURN",)], "unverified service literal")
    loader = methods.get((owner, "load", LOAD), [])
    require(len(loader) == 8 and loader[:5] == [
        ("STATIC",), L0, ("INVOKESTATIC", LOADER, "load", f"({CLASS})L{LOADER};"),
        ("INVOKEVIRTUAL", LOADER, "findFirst", "()Ljava/util/Optional;"), L0]
        and loader[5][:5] == ("LAMBDA", "get", f"({CLASS}){SUP}", "STATIC", owner)
        and loader[5][-1] == f"({CLASS})Ljava/lang/IllegalStateException;"
        and loader[6:] == [("INVOKEVIRTUAL", "java/util/Optional", "orElseThrow", f"({SUP}){OBJ}"),
                           ("ARETURN",)], "unverified service lookup")
    impl, factory = provider(methods, read, platform), provider(methods, read, helper)
    body = methods.get((impl, *getter[2:]), [])
    require(len(body) == 12 and body[2][:2] == ("GETFIELD", impl)
            and body[2][3] == f"L{factory};" and body == [
                ("INSTANCE",), L0, body[2], ("IFNONNULL", "8"), L0, *constructor(factory),
                ("PUTFIELD", *body[2][1:]), L0, body[2], ("ARETURN",)], "unverified helper dispatch")
    writes = sum(op == body[8] for ops in methods.values() for op in ops)
    require(writes == 1, "ambiguous helper dispatch")
    return factory, body[2]


def verify_helper_writes(inventory, read, field):
    """Check direct top-level writes and constant setter handles, not reflection."""
    _, owner, field_name, descriptor = field
    require(re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]*", field_name, re.ASCII)
            and descriptor.isascii(), "unverified helper field encoding")
    name_marker, type_marker = field_name.encode("ascii"), descriptor.encode("ascii")
    selected = Registrations()
    # A writer outside the registry marker classes must still have the exact
    # field name/descriptor in its constant pool. Select both (including owner
    # aliases) rather than looking only for a direct PlatformImpl owner.
    selected.markers = (type_marker,)
    for name in inventory.paths:
        if name.startswith("META-INF/"):
            continue
        raw = read(name, "class", MAX_MEMBER)
        if name_marker in raw and type_marker in raw:
            selected("class", name, raw)
    rows, = method_groups([selected], "--settings")
    # The existing settings reader scans PUTFIELD and constant REF_putField
    # handles independently of branch/exception-handler normalization.
    writes = [op for (_owner, name, _descriptor), ops in rows.items() if name == "<writes>"
              for op in ops if op[0] in {"PUTFIELD", "SETTER"} and op[2:] == (field_name, descriptor)]
    require(writes == [("PUTFIELD", owner, field_name, descriptor)],
            "ambiguous helper dispatch across top-level field writes")


def forwarding(methods, factory, create, interface):
    """Require registry.get(), new Wrapper(registry, namespace) and immediate registration."""
    require(create[2:] == ("create", CREATE + f"L{interface};"), "unknown registry constructor")
    body = methods.get((factory, *create[2:]), [])
    require(len(body) == 11 and body[5][0] == "NEW", "unknown registry wrapper")
    impl = body[5][1]
    require(body == [("INSTANCE",), L2, blocks.GET, ("CHECKCAST", REG), ("STORE", "4"),
                    ("NEW", impl), ("DUP",), L4, L3, ("INVOKESPECIAL", impl, "<init>", INIT),
                    ("ARETURN",)] and methods.get((impl, "<type>", "java/lang/Object")) == [
                        ("IMPLEMENTS", interface)] and (impl, "<clinit>", "()V") not in methods,
            "unverified registry forwarding")
    ctor = methods.get((impl, "<init>", INIT), [])
    require(len(ctor) == 10 and ctor[5][:2] == ctor[8][:2] == ("PUTFIELD", impl)
            and ctor[5][3] == f"L{REG};" and ctor[8][3] == STR
            and ctor == [("INSTANCE",), L0, ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
                         L0, L1, ctor[5], L0, L2, ctor[8], ("RETURN",)]
            and all(("INSTANCE", *op[2:]) in methods.get((impl, "<fields>", "-"), [])
                    for op in (ctor[5], ctor[8])), "mutable registry or namespace")
    code = methods.get((impl, "register", REGISTER), [])
    require(len(code) == 20 and code[:-2] == [
        ("INSTANCE",), ("NEW", ID), ("DUP",), L0, ("GETFIELD", *ctor[8][1:]), L1,
        ("INVOKESPECIAL", ID, "<init>", f"({STR}{STR})V"), ("STORE", "3"),
        L2, blocks.GET, ("STORE", "4"), L0, ("GETFIELD", *ctor[5][1:]), L3, L4,
        CALL, ("POP",), L4] and code[-1] == ("ARETURN",)
        and code[-2][:5] == ("LAMBDA", "get", f"({OBJ}){SUP}", "STATIC", impl)
        and code[-2][-1] == f"({OBJ}){OBJ}" and methods.get(code[-2][4:]) == [
            ("STATIC",), L0, ("ARETURN",)], "not an immediate identity registration")
    return impl


def declarations(methods, classes, read, ns):
    tables = [(owner, code) for (owner, name, desc), code in methods.items()
              if (name, desc) == ("<clinit>", "()V") and BLOCK_KEY in code]
    require(len(tables) == 1, "missing or ambiguous block table")
    owner, code = tables[0]
    require(len(code) >= 14 and (len(code) - 9) % 5 == 0 and code[0] == ("STATIC",)
            and code[3] == BLOCK_KEY and code[5] == ("STRING", ns) and code[-1] == ("RETURN",)
            and not any("?" in op for op in code), "dynamic block table")
    reg, create, saved = code[4], code[6], code[7]
    require(reg[:5] == ("LAMBDA", "get", "()" + SUP, "STATIC", owner)
            and reg[-1] == f"()L{REG};"
            and methods.get(reg[4:]) == [("STATIC",), BLOCK_REG, ("ARETURN",)]
            and create[0] == "INVOKEINTERFACE" and saved[:2] == ("PUTSTATIC", owner),
            "registry supplier is not the block registry")
    interface = saved[3][1:-1]
    fields = set(methods.get((owner, "<fields>", "-"), []))
    require(saved[3] == f"L{interface};" and ("STATIC", *saved[2:]) in fields, "mutable wrapper")
    factory, helper_field = service_chain(methods, classes, read, code[1], code[2], create[1])
    wrapper = forwarding(methods, factory, create, interface)
    sources = [key for key, ops in methods.items() if BLOCK_REG in ops]
    require(sources == [reg[4:]], "multiple block registry sources")
    # Some loader abstractions expose a second, deferred register() method.
    # If the holder is passed there too, only a verifiable no-op is safe.
    get = ("GETSTATIC", *saved[1:])
    for key, ops in methods.items():
        if get in ops and key != (owner, "<clinit>", "()V"):
            require(ops == [("STATIC",), get, ("INVOKEINTERFACE", interface, "register", "()V"),
                            ("RETURN",)] and methods.get((wrapper, "register", "()V")) == [
                                ("INSTANCE",), ("RETURN",)], "additional wrapper operation")
    seen, rows = set(), {}
    for i in range(8, len(code) - 1, 5):
        source, name, supplier, call, target = code[i:i + 5]
        require(source == get and name[0] == "STRING"
                and supplier[:5] == ("LAMBDA", "get", "()" + SUP, "STATIC", owner)
                and supplier[-1] == f"()L{BLOCK};"
                and call == ("INVOKEINTERFACE", interface, "register", REGISTER)
                and target[:2] == ("PUTSTATIC", owner) and target[3] == SUP
                and ("STATIC", *target[2:]) in fields, "dynamic block declaration")
        key = f"{ns}:{name[1]}"
        require(len(key) <= 256 and all(map(identifier, name[1].split("/"))), "invalid block ID")
        require(key not in rows and target not in seen, "ambiguous block registration")
        rows[key] = supplier[4:]
        seen.add(target)
    return wrapper, rows, helper_field


def analyze(release):
    """Only inspect exact 1.20.1 top-level classes; never put a jar on the class path."""
    if ("other", FABRIC) not in release.hashes:
        return {}, {}
    checks, review = {}, {}
    inventory = class_members(release.hashes)
    # A versioned member can alter our proof of unique top-level registration.
    # This reader deliberately does not infer version-dependent service selection.
    if inventory.conservative_shadows:
        return {}, {FABRIC: "versioned class members require separate review"}
    with release.source_path.open("rb") as source:
        if hashlib.file_digest(source, "sha256").hexdigest() != release.sha256:
            raise ValueError("release changed before material analysis")
        source.seek(0)
        with zipfile.ZipFile(source) as jar:
            def read(name, kind="other", limit=65536):
                try:
                    info = jar.getinfo(name)
                except KeyError as error:
                    raise ValueError("missing " + name) from error
                require((kind, name) in release.hashes and info.orig_filename == name
                        and info.filename == name and info.file_size <= limit, "unknown or oversized " + name)
                raw = jar.read(name)
                if hashlib.sha256(raw).hexdigest() != release.hashes[kind, name]:
                    raise ValueError("release changed during material analysis")
                return raw

            manifest, _ = decode(read(FABRIC), FABRIC)
            deps = manifest.get("depends") if isinstance(manifest, dict) else None
            if not isinstance(deps, dict) or deps.get("minecraft") != VERSION:
                return {}, {FABRIC: "expected exact Minecraft 1.20.1"}
            ns = manifest.get("id")
            if not isinstance(ns, str) or not MOD_ID.fullmatch(ns) or not identifier(ns) or ns == "minecraft":
                return {}, {FABRIC: "invalid mod ID"}
            tables, classes = Registrations(), Registrations()
            classes.markers = (LOADER.encode(),)
            tables.markers = (*classes.markers, CREATE.encode(), REGISTER.encode(), PROPS.encode(),
                              b"getRegistryHelper", BLOCK_KEY[2].encode(), BLOCK_REG[2].encode())
            for name in inventory.paths:
                if not name.startswith("META-INF/"):
                    raw = read(name, "class", MAX_MEMBER)
                    tables("class", name, raw)
                    classes("class", name, raw)
            methods, = method_groups([tables], "--tables")
            # Only the straight-line reader preserves the service's Class literal.
            literals, = method_groups([classes], "--goals")
            try:
                wrapper, rows, helper_field = declarations(methods, literals, read, ns)
                verify_helper_writes(inventory, read, helper_field)
            except ValueError as error:
                return {}, {ns + ":*": str(error)}
        source.seek(0)
        if hashlib.file_digest(source, "sha256").hexdigest() != release.sha256:
            raise ValueError("release changed after material analysis")
    for key, factory in rows.items():
        try:
            expected, overload = literal(methods.get(factory, []))
        except ValueError as error:
            review[key] = str(error)
            continue
        checks[key] = dict(path=key, expected=expected, factory_strength=dict(
            factory=list(factory), constructor=BLOCK, arguments=overload, wrapper=wrapper,
            mapping_reference=MAPPING_REFERENCE, mapping_reference_sha256=MAPPING_REFERENCE_SHA256,
            basis=("Fabric 1.20.1 top-level service declaration and direct field writes only; "
                   "dynamic or runtime selection unverified")))
    return checks, review
