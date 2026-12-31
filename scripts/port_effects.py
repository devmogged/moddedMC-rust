"""Link item behavior and literal effect holders to explicitly trusted dependencies."""

import hashlib
import json
import re
import zipfile
from collections import Counter

import port_item_profiles
from port_classfile import class_members, constructor, method_descriptor, straight_line
from port_food import EFFECT_IDS, EFFECT_INSTANCE, effect_instance
from port_items import FORGE, NEO, PROPS, Registrations, method_groups
from port_jar import Release, identifier, native_manifest

HOLDER = "Lnet/minecraft/core/Holder;"
REGISTER = f"L{NEO};"
KEY = "Lnet/minecraft/resources/ResourceKey;"
CREATE = ("INVOKESTATIC", NEO, "create", f"({KEY}Ljava/lang/String;){REGISTER}")
ADD = ("INVOKEVIRTUAL", NEO, "register",
       "(Ljava/lang/String;Ljava/util/function/Supplier;)Lnet/neoforged/neoforge/registries/DeferredHolder;")


def property_class_names(release):
    """A version-specific class can shadow the base class on another JVM."""
    yield from class_members(release.hashes).logical_paths


class Providers(dict):
    """Effect fields retain their mapping interface; verified class profiles are separate."""

    def __init__(self):
        super().__init__()
        self.drinks = {}
        self.plain_properties = {}
        self.native_pins = {}


def declarations(methods, namespaces):
    """Accept a complete static initializer for one registry with direct constructor references."""
    for (owner, method, desc), code in methods.items():
        if (method != "<clinit>" or desc != "()V" or len(code) < 10 or len(code) % 5
                or code[-1] != ("RETURN",) or owner.startswith("net/minecraft/")
                or code[0] != ("GETSTATIC", "net/minecraft/core/registries/Registries", "MOB_EFFECT", KEY)
                or code[1][0] != "STRING" or code[1][1] not in namespaces or code[2] != CREATE
                or code[3][:2] != ("PUTSTATIC", owner) or code[3][3] != REGISTER
                or (owner, "<constant>", code[3][2]) not in methods):
            continue
        namespace = code[1][1]
        found = []
        for i in range(4, len(code) - 1, 5):
            load, name, factory, call, store = code[i:i + 5]
            if (load != ("GETSTATIC", *code[3][1:]) or name[0] != "STRING"
                    or len(namespace) + 1 + len(name[1]) > 256 or not all(map(identifier, name[1].split("/")))
                    or factory[0] != "NEW_SUPPLIER" or factory[1] == "?" or call != ADD
                    or store[:2] != ("PUTSTATIC", owner) or store[3] != HOLDER
                    or (owner, "<constant>", store[2]) not in methods):
                break
            found.append((store[1:], f"{namespace}:{name[1]}", factory[1]))
        else:
            yield from found


DIGEST = re.compile(r"[0-9a-f]{64}")


def sha256_file(path):
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def plain_property_pins(specs, packages):
    """Verify explicit Java/native package locks without trusting an archive filename."""
    locked = {}
    for spec in specs:
        parts = spec.split(":")
        if (len(parts) != 3 or not identifier(parts[0]) or parts[0] == "minecraft"
                or not all(DIGEST.fullmatch(d) for d in parts[1:]) or parts[0] in locked):
            raise ValueError("expected a distinct MOD_ID:JAVA_SHA256:MMC_SHA256 provider pin")
        identity, java_hash, native_hash = parts
        matches = [p for p in packages if p.suffix == ".mmc" and p.stem == identity]
        if len(matches) != 1:
            raise ValueError(f"{identity}: expected one canonical pinned native package")
        package = matches[0]
        if not package.is_file() or sha256_file(package) != native_hash:
            raise ValueError(f"{identity}: native package is missing or differs from the expected SHA-256")
        if native_manifest(package).get("id") != identity or sha256_file(package) != native_hash:
            raise ValueError(f"{identity}: native package identity changed during verification")
        locked[identity] = (java_hash, native_hash)
    return locked


def providers(jars, packages, *, plain_pins=()):
    """Only matching Java IDs and explicitly trusted packages may supply evidence."""
    from port_probe import java_ids

    jars, packages = list(jars), list(packages)
    locked = plain_property_pins(plain_pins, packages)
    found = set()
    native = {p.stem for p in packages if p.suffix == ".mmc"} - {"minecraft"}
    result, seen, fields, ids = Providers(), set(), set(), set()
    classes, property_classes = Counter(), Counter()
    for path in jars:
        reg = Registrations()
        reg.markers = (b"MOB_EFFECT",)
        candidates = port_item_profiles.Candidates()
        props = Registrations()
        props.markers = (f"()L{PROPS};".encode(),)

        def visit(kind, name, raw):
            reg(kind, name, raw)
            candidates(kind, name, raw)
            if locked:
                props(kind, name, raw)

        release = Release(path, visit, normalize=False)
        matching = java_ids(path, hashes=release.hashes) & native
        if not matching:
            raise ValueError(f"{path} requires a matching native --dependency")
        if overlap := seen & matching:
            raise ValueError(f"ambiguous dependency releases for {sorted(overlap)}")
        seen.update(matching)
        classes.update(name for kind, name in release.hashes if kind == "class")
        property_classes.update(property_class_names(release))
        if candidates.classes and release.hashes.get(
                ("class", port_item_profiles.CONSUMABLE + ".class")) == port_item_profiles.REVIEWED_PARENT:
            methods, = method_groups([candidates], "--tables")
            profiles = port_item_profiles.reviewed(methods, release.hashes)
            if conflict := result.drinks.keys() & profiles.keys():
                raise ValueError(f"ambiguous dependency item class {min(conflict)}")
            result.drinks.update(profiles)
        selected = locked.keys() & matching
        if selected:
            if len(selected) != 1:
                raise ValueError(f"{path}: ambiguous pinned plain-properties identities")
            identity = next(iter(selected))
            java_hash, native_hash = locked[identity]
            if release.sha256 != java_hash or sha256_file(path) != java_hash:
                raise ValueError(f"{identity}: Java release differs from the expected SHA-256")
            found.add(identity)
            prop_methods, = method_groups([props], "--plain-properties")
            for method, code in prop_methods.items():
                class_hash = release.hashes.get(("class", method[0] + ".class"))
                if (class_hash and method[2] == f"()L{PROPS};" and
                        code == [("STATIC",), *constructor(PROPS), ("ARETURN",)]):
                    result.plain_properties[method] = dict(provider=identity, jar_sha256=java_hash,
                                                           class_sha256=class_hash, native_sha256=native_hash)
        shadowed = class_members(release.hashes).numeric_shadows
        for key, effect, factory in declarations(reg.methods(), matching):
            if key in fields or effect in ids:
                raise ValueError(f"ambiguous effect registration {key} or {effect}")
            fields.add(key)
            ids.add(effect)
            if (("class", factory + ".class") not in release.hashes
                    or key[0] in shadowed or factory in shadowed):
                continue
            result[key] = dict(id=effect, owner=key[0], field=key[1], descriptor=key[2],
                               factory=factory, sha256=release.sha256)
    if missing := locked.keys() - found:
        raise ValueError("missing pinned Java provider: " + ", ".join(sorted(missing)))
    result.native_pins = {identity: native_hash for identity, (_, native_hash) in locked.items()}
    # A second trusted JAR can still shadow a supported class or its parent.
    result.plain_properties = {method: proof for method, proof in result.plain_properties.items()
                               if property_classes[method[0] + ".class"] == 1}
    if classes[port_item_profiles.CONSUMABLE + ".class"] != 1:
        result.drinks.clear()
    else:
        result.drinks = {name: profile for name, profile in result.drinks.items()
                         if classes[name + ".class"] == 1}
    return result


def bindings(providers, release):
    # A base or numeric versioned class shipped by the consumer can shadow
    # a dependency's exact registrar or constructor class.
    shadowed = class_members(release.hashes).numeric_shadows
    return {key: row["id"] for key, row in providers.items()
            if ("class", key[0] + ".class") not in release.hashes
            and ("class", row["factory"] + ".class") not in release.hashes
            and key[0] not in shadowed and row["factory"] not in shadowed}


def drink_bindings(providers, release):
    parent = port_item_profiles.CONSUMABLE
    shadowed = class_members(release.hashes).numeric_shadows
    if ("class", parent + ".class") in release.hashes or parent in shadowed:
        return {}
    return {name: profile for name, profile in getattr(providers, "drinks", {}).items()
            if ("class", name + ".class") not in release.hashes and name not in shadowed}


def used(providers, items):
    effects = {effect["id"] for item in items.values()
               for action in item["components"].get("minecraft:consumable", {}).get("on_consume_effects", ())
               for effect in action["effects"]}
    return [row for _, row in sorted(providers.items()) if row["id"] in effects]


def plain_property_bindings(providers, release):
    """Never substitute a dependency for a class also supplied by the consumer."""
    methods = getattr(providers, "plain_properties", {})
    if not methods:
        return {}
    shadowed = set(property_class_names(release))
    return {method: proof for method, proof in methods.items() if method[0] + ".class" not in shadowed}


# Direct native effect application bindings share the same exact MobEffectInstance
# constructor parser used above by food components. Caller policy still owns
# actual hit/transport/target admission, timing and entity lifetime.
EFFECT_APPLICATIONS = "src/release_effects.rs"
LIVING = "net/minecraft/world/entity/LivingEntity"
ADD_EFFECT = {("INVOKEVIRTUAL", LIVING, name, f"(L{EFFECT_INSTANCE};)Z")
              for name in ("addEffect", "m_7292_")}


def direct_effect_application(code, expected_effect):
    """One reachable, immediately consumed, ignored-result literal effect instance."""
    if not 1 < len(code) <= 8192 or code[0] not in {("STATIC",), ("INSTANCE",)}:
        raise ValueError("missing bounded effect application method")
    body = code[1:]
    edges, predecessors = [], [set() for _ in body]
    for pc, op in enumerate(body):
        kind = op[0]
        if kind.startswith(("IF", "GOTO")):
            if len(op) != 2 or not op[1].isdigit() or not 0 <= int(op[1]) < len(body):
                raise ValueError("invalid effect application control flow")
            targets = (int(op[1]), pc + 1) if kind.startswith("IF") else (int(op[1]),)
        elif kind.endswith("RETURN") or kind == "ATHROW":
            targets = ()
        elif kind.endswith("SWITCH") or kind.startswith(("JSR", "RET")):
            raise ValueError("unsupported effect application control flow")
        else:
            targets = (pc + 1,)
        if any(target >= len(body) for target in targets):
            raise ValueError("effect application control flow falls out of method")
        edges.append(targets)
        for target in targets:
            predecessors[target].add(pc)
    reachable, pending = set(), [0]
    while pending:
        pc = pending.pop()
        if pc not in reachable:
            reachable.add(pc)
            pending.extend(edges[pc])
    uses = [pc for pc, op in enumerate(body) if op in ADD_EFFECT]
    if len(uses) != 1:
        raise ValueError("expected one actual LivingEntity.addEffect site")
    end, = uses
    if end + 1 >= len(body) or body[end + 1] != ("POP",):
        raise ValueError("effect application result is not discarded")
    # Prove the allocation is the argument of this call, not a nearby unused
    # constant. No branch can enter between the local receiver, constructor
    # operands, actual call and discarded result.
    for width in (5, 6, 8):
        start = end - width
        if start < 1 or start - 1 not in reachable:
            continue
        local = body[start - 1]
        if (len(local) != 2 or local[0] != "LOAD" or not re.fullmatch(r"[0-9]+", local[1])
                or any(predecessors[pc] != {pc - 1} for pc in range(start, end + 2))):
            continue
        try:
            value = effect_instance(body[start:end])
        except ValueError:
            continue
        if value["id"] == expected_effect:
            return value
    raise ValueError("unproved literal effect application operand")


def released_effect_applications(jar, policy, expected):
    """Read exact selected methods from a pinned release, never run mod code."""
    from port_factory_receivers import ClassIndex, OWNER

    if (not isinstance(policy, dict) or policy.keys() != {"profiles"}
            or not isinstance(policy["profiles"], dict) or not 1 <= len(policy["profiles"]) <= 32
            or not isinstance(expected, str) or not DIGEST.fullmatch(expected)):
        raise ValueError("invalid pinned effect application policy")
    profiles = policy["profiles"]
    sources = []
    for key, row in profiles.items():
        if (not isinstance(key, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", key)
                or not isinstance(row, dict) or row.keys() != {"sources", "effect"}
                or not isinstance(row["sources"], list) or not 1 <= len(row["sources"]) <= 8
                or row["effect"] not in EFFECT_IDS.values()):
            raise ValueError("invalid effect application binding")
        for source in row["sources"]:
            if (not isinstance(source, dict) or source.keys() != {"owner", "method"}
                    or not isinstance(source["owner"], str) or not OWNER.fullmatch(source["owner"])
                    or not isinstance(source["method"], list) or len(source["method"]) != 2
                    or not isinstance(source["method"][0], str)
                    or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,255}", source["method"][0])
                    or method_descriptor(source["method"][1]) is None):
                raise ValueError("invalid effect application source method")
            sources.append((source["owner"], *source["method"]))
    if len(set(sources)) != len(sources):
        raise ValueError("duplicate effect application method binding")
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("effect application release changed; review its source")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.require(owner for owner, _, _ in sources)
        methods = index.tables["--tables"]
    selected = {}
    for key, row in sorted(profiles.items()):
        values = [direct_effect_application(methods.get((source["owner"], *source["method"]), []), row["effect"])
                  for source in row["sources"]]
        # A shared native callback can serve several released classes only
        # when each actual source site proves the exact same tuple.
        if any(value != values[0] for value in values[1:]):
            raise ValueError("equivalent released effect applications differ: " + key)
        selected[key] = values[0]
    return selected


def effect_applications_module(profiles):
    lines = ["// @generated by scripts/port_native.py --effect-applications. Do not edit.",
             "use moddedmc_api::entities::Entity;", ""]
    for key, value in sorted(profiles.items()):
        # The existing Entity::add_effect exposes ambient and visible; its
        # default icon follows particles, exactly as the reviewed overloads.
        if value["show_icon"] != value["show_particles"]:
            raise ValueError("effect application requires independent icon control")
        ambient = str(value["ambient"]).lower()
        visible = str(value["show_particles"]).lower()
        lines.extend([f"pub(crate) fn apply_{key}(target: Entity<'_>) {{",
                      f"    target.add_effect({json.dumps(value['id'])}, {value['duration']}, "
                      f"{value['amplifier']}, {ambient}, {visible});",
                      "}", ""])
    return "\n".join(lines).encode()


# Actual native effect declarations. The registration owns identity and the
# selected constructor owns category/color. Only reviewed literal base-class
# attribute modifiers are generated; effect ticks and other policy stay native.
EFFECT_DEFINITIONS = "src/release_effect_definitions.rs"
MOB_EFFECT_CLASS = "net/minecraft/world/effect/MobEffect"
CATEGORY = MOB_EFFECT_CLASS + "Category"
ATTRIBUTE = "net/minecraft/world/entity/ai/attributes/Attribute"
ATTRIBUTES_CLASS = ATTRIBUTE + "s"
OPERATION = ATTRIBUTE + "Modifier$Operation"
RESOURCE_LOCATION = "net/minecraft/resources/ResourceLocation"
RESOURCE_KEY = "net/minecraft/resources/ResourceKey"
CATEGORY_COLOR = f"(L{CATEGORY};I)V"
FORGE_REGISTRY = "net/minecraftforge/registries/IForgeRegistry"
FORGE_HOLDER = "net/minecraftforge/registries/RegistryObject"
NEOFORGE_HOLDER = "net/neoforged/neoforge/registries/DeferredHolder"
MODIFIER_OPERATIONS = {
    "ADDITION": "AddValue", "ADD_VALUE": "AddValue",
    "MULTIPLY_BASE": "AddMultipliedBase", "ADD_MULTIPLIED_BASE": "AddMultipliedBase",
    "MULTIPLY_TOTAL": "AddMultipliedTotal", "ADD_MULTIPLIED_TOTAL": "AddMultipliedTotal",
}
EFFECT_CATEGORIES = {"BENEFICIAL": "Beneficial", "HARMFUL": "Harmful", "NEUTRAL": "Neutral"}
MODIFIER_ID = re.compile(r"[a-z0-9_.-]+:[a-z0-9_./-]+")
LEGACY_MODIFIER_ID = re.compile(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")


def _effect_initializer(methods, owner):
    code = methods.get((owner, "<clinit>", "()V"), [])
    if not 2 <= len(code) <= 16384 or code[:1] != [("STATIC",)] or code[-1:] != [("RETURN",)] or not straight_line(code):
        raise ValueError("unproved effect registration initializer: " + owner)
    return code[1:-1]


def _effect_store(methods, code, field, descriptor):
    if methods.get((field[0], "<static-final>", field[1])) != [("FIELD", descriptor)]:
        raise ValueError("effect registration field is not static final: " + field[1])
    positions = [i for i, op in enumerate(code) if op[:3] == ("PUTSTATIC", *field)]
    if len(positions) != 1 or code[positions[0]] != ("PUTSTATIC", *field, descriptor):
        raise ValueError("ambiguous or missing effect registration field: " + field[1])
    return positions[0]


def _effect_registered_supplier(methods, namespace, path, row):
    """Locate the exact stored effect holder, not a nearby constructor."""
    from port_registrate import REGISTRATE, API, registered_namespace

    holder, registrar = tuple(row["holder"]), tuple(row["registry"])
    owner, _ = holder
    dialect = row["dialect"]
    code = _effect_initializer(methods, owner)
    if dialect in {"forge", "neoforge"}:
        root = FORGE if dialect == "forge" else NEO
        returned = FORGE_HOLDER if dialect == "forge" else NEOFORGE_HOLDER
        root_code = _effect_initializer(methods, registrar[0])
        root_index = _effect_store(methods, root_code, registrar, f"L{root};")
        if dialect == "forge":
            key = ("GETSTATIC", "net/minecraftforge/registries/ForgeRegistries", "MOB_EFFECTS",
                   f"L{FORGE_REGISTRY};")
        else:
            key = ("GETSTATIC", "net/minecraft/core/registries/Registries", "MOB_EFFECT", f"L{RESOURCE_KEY};")
        create = ("INVOKESTATIC", root, "create", f"({key[3]}Ljava/lang/String;)L{root};")
        if root_index < 3 or root_code[root_index - 3:root_index] != [key, ("STRING", namespace), create]:
            raise ValueError("unproved effect registrar identity")
        end = _effect_store(methods, code, holder, f"L{returned};")
        op = ("INVOKEVIRTUAL", root, "register",
              f"(Ljava/lang/String;Ljava/util/function/Supplier;)L{returned};")
        if (end < 4 or code[end - 4:end - 2] != [
                ("GETSTATIC", *registrar, f"L{root};"), ("STRING", path)]
                or code[end - 1] != op):
            raise ValueError("unproved deferred effect supplier")
        return code[end - 2], "java/util/function/Supplier"

    abstract = API + "/AbstractRegistrate"
    entry = API + "/util/entry/RegistryEntry"
    supplier = API + "/util/nullness/NonNullSupplier"
    root = ("GETSTATIC", *registrar, f"L{REGISTRATE};")
    root_code = _effect_initializer(methods, registrar[0])
    _effect_store(methods, root_code, registrar, f"L{REGISTRATE};")
    if registered_namespace(methods, root) != namespace:
        raise ValueError("unproved Registrate effect namespace")
    end = _effect_store(methods, code, holder, f"L{entry};")
    # The generic object() returns AbstractRegistrate; javac may retain a
    # CreateRegistrate checkcast before invoking the inherited simple() method.
    object_calls = {("INVOKEVIRTUAL", cls, "object",
                     f"(Ljava/lang/String;)L{abstract};") for cls in (REGISTRATE, abstract)}
    simple_calls = {("INVOKEVIRTUAL", cls, "simple",
                     f"(L{RESOURCE_KEY};L{supplier};)L{entry};") for cls in (REGISTRATE, abstract)}
    key = ("GETSTATIC", "net/minecraft/core/registries/Registries", "MOB_EFFECT", f"L{RESOURCE_KEY};")
    for cast in ([], [("CHECKCAST", REGISTRATE)]):
        start = end - 6 - len(cast)
        if (start >= 0 and code[start:start + 2] == [root, ("STRING", path)]
                and code[start + 2] in object_calls
                and code[start + 3:start + 3 + len(cast)] == cast
                and code[end - 3] == key and code[end - 1] in simple_calls):
            return code[end - 2], supplier
    raise ValueError("unproved Registrate simple MOB_EFFECT supplier")


def _effect_supplier_code(methods, supplier, iface, cls):
    if (len(supplier) != 7 or supplier[:3] != ("LAMBDA", "get", f"()L{iface};")
            or "?" in supplier):
        raise ValueError("unproved effect supplier identity")
    source = supplier[4:]
    if supplier[3] == "CONSTRUCTOR" and source == (cls, "<init>", "()V"):
        return constructor(cls) + [("ARETURN",)]
    if supplier[3] != "STATIC" or source[2] not in {f"()L{cls};", f"()L{MOB_EFFECT_CLASS};"}:
        raise ValueError("effect supplier is not a reviewed static allocation")
    code = methods.get(source, [])
    if not 5 <= len(code) <= 128 or code[:1] != [("STATIC",)] or code[-1:] != [("ARETURN",)] or not straight_line(code):
        raise ValueError("unproved effect supplier body")
    return code[1:]


def _effect_category_color(category, color):
    if (len(category) != 4 or category[:2] != ("GETSTATIC", CATEGORY)
            or category[3] != f"L{CATEGORY};" or category[2] not in EFFECT_CATEGORIES
            or len(color) != 2 or color[0] != "INT"):
        raise ValueError("unproved effect category/color")
    rgb = int(color[1])
    if not 0 <= rgb <= 0xffffff:
        raise ValueError("invalid effect RGB")
    return EFFECT_CATEGORIES[category[2]], rgb


def _effect_modifier(methods, namespace, row, body):
    """Consume a single literal inherited MobEffect.addAttributeModifier call."""
    import math
    from port_entities import ATTRIBUTES, SRG

    if len(body) < 5:
        raise ValueError("incomplete effect modifier")
    attr = body[0]
    if (len(attr) != 4 or attr[:2] != ("GETSTATIC", ATTRIBUTES_CLASS)
            or attr[3] not in {f"L{ATTRIBUTE};", HOLDER}
            or (attribute := SRG.get(attr[2], attr[2])) not in ATTRIBUTES):
        raise ValueError("unproved effect modifier attribute")
    i = 1
    if attr[3] == HOLDER:
        helper = row.get("resource_owner")
        resource = ("INVOKESTATIC", RESOURCE_LOCATION, "fromNamespaceAndPath",
                    f"(Ljava/lang/String;Ljava/lang/String;)L{RESOURCE_LOCATION};")
        desc = f"(Ljava/lang/String;)L{RESOURCE_LOCATION};"
        if (not helper or len(body) < 6 or len(body[i]) != 2 or body[i][0] != "STRING"
                or body[i + 1] != ("INVOKESTATIC", helper, "asResource", desc)
                or methods.get((helper, "asResource", desc)) != [
                    ("STATIC",), ("STRING", namespace), ("LOAD", "0"), resource, ("ARETURN",)]):
            raise ValueError("unproved effect modifier ResourceLocation")
        source_id = namespace + ":" + body[i][1]
        if not MODIFIER_ID.fullmatch(source_id):
            raise ValueError("invalid effect modifier ResourceLocation")
        i += 2
        id_type = f"L{RESOURCE_LOCATION};"
    else:
        if len(body[i]) != 2 or body[i][0] != "STRING" or not LEGACY_MODIFIER_ID.fullmatch(body[i][1]):
            raise ValueError("unproved legacy effect modifier UUID")
        source_id = body[i][1]
        i += 1
        id_type = "Ljava/lang/String;"
    amount, operation, call = body[i:i + 3]
    desc = f"({attr[3]}{id_type}DL{OPERATION};)L{MOB_EFFECT_CLASS};"
    cls = row["class"]
    if (len(amount) != 2 or amount[0] != "DOUBLE" or not math.isfinite(value := float(amount[1]))
            or len(operation) != 4 or operation[:2] != ("GETSTATIC", OPERATION)
            or operation[3] != f"L{OPERATION};" or operation[2] not in MODIFIER_OPERATIONS
            or len(call) != 4 or call[0] != "INVOKEVIRTUAL" or call[1] not in {cls, MOB_EFFECT_CLASS}
            or call[2] not in {"addAttributeModifier", "m_19472_"} or call[3] != desc
            or (cls, call[2], desc) in methods):
        raise ValueError("unproved inherited effect modifier")
    if source_id not in row["modifier_ids"]:
        raise ValueError("unreviewed effect modifier identity")
    if attr[3] == HOLDER and row["modifier_ids"][source_id] != source_id:
        raise ValueError("modern effect modifier identity must remain unchanged")
    return dict(source_id=source_id, id=row["modifier_ids"][source_id],
                attribute="minecraft:" + attribute.lower(), amount=value,
                operation=MODIFIER_OPERATIONS[operation[2]]), i + 3


def _effect_definition(methods, namespace, path, row):
    cls = row["class"]
    if (cls, "<type>", MOB_EFFECT_CLASS) not in methods:
        raise ValueError("effect class is not a direct MobEffect subclass")
    supplier, iface = _effect_registered_supplier(methods, namespace, path, row)
    allocation = _effect_supplier_code(methods, supplier, iface, cls)
    if allocation[:2] != [("NEW", cls), ("DUP",)]:
        raise ValueError("registered effect supplier does not allocate the selected class")
    if allocation[2:3] == [("INVOKESPECIAL", cls, "<init>", "()V")]:
        signature, end = "()V", 3
    elif allocation[4:5] == [("INVOKESPECIAL", cls, "<init>", CATEGORY_COLOR)]:
        signature, end = CATEGORY_COLOR, 5
    else:
        raise ValueError("unproved effect allocation constructor")
    ctor = methods.get((cls, "<init>", signature), [])
    base = ("INVOKESPECIAL", MOB_EFFECT_CLASS, "<init>", CATEGORY_COLOR)
    if (not 6 <= len(ctor) <= 128 or ctor[:2] != [("INSTANCE",), ("LOAD", "0")]
            or ctor[4] != base or ctor[-1:] != [("RETURN",)] or not straight_line(ctor)):
        raise ValueError("unproved effect superclass constructor")
    if signature == "()V":
        category, color = _effect_category_color(*ctor[2:4])
    else:
        if ctor[2:4] != [("LOAD", "1"), ("LOAD", "2")]:
            raise ValueError("effect category/color arguments are not forwarded")
        category, color = _effect_category_color(*allocation[2:4])
    modifiers, suffix = [], ctor[5:-1]
    while suffix:
        if suffix[0] != ("LOAD", "0"):
            raise ValueError("effect constructor modifies something other than this")
        value, n = _effect_modifier(methods, namespace, row, suffix[1:])
        if suffix[n + 1:n + 2] != [("POP",)]:
            raise ValueError("effect constructor modifier result not discarded")
        modifiers.append(value)
        suffix = suffix[n + 2:]
    suffix = allocation[end:-1]
    # A fluent base modifier call returns the same MobEffect in the reviewed
    # source API. The chain can be the actual deferred supplier's returned value.
    while suffix:
        value, n = _effect_modifier(methods, namespace, row, suffix)
        modifiers.append(value)
        suffix = suffix[n:]
    keys = [value["source_id"] for value in modifiers]
    if len(set(keys)) != len(keys) or set(keys) != row["modifier_ids"].keys():
        raise ValueError("effect modifier membership changed")
    return dict(id=namespace + ":" + path, category=category, color=color, modifiers=modifiers)


def released_effect_definitions(jar, policy, expected):
    from port_factory_receivers import ClassIndex, OWNER

    if (not isinstance(policy, dict) or policy.keys() != {"namespace", "effects"}
            or not isinstance(policy["namespace"], str) or not identifier(policy["namespace"])
            or policy["namespace"] == "minecraft" or not isinstance(expected, str) or not DIGEST.fullmatch(expected)
            or not isinstance(policy["effects"], dict) or not 1 <= len(policy["effects"]) <= 32):
        raise ValueError("invalid pinned effect definition policy")
    namespace, rows = policy["namespace"], policy["effects"]
    owners, holders = set(), set()
    for path, row in rows.items():
        required = {"dialect", "holder", "registry", "class", "modifier_ids"}
        if (not isinstance(path, str) or not re.fullmatch(r"[a-z][a-z0-9_]{0,63}", path)
                or not isinstance(row, dict) or not required <= row.keys() <= required | {"resource_owner"}
                or not isinstance(row["dialect"], str) or row["dialect"] not in {"forge", "neoforge", "registrate"}
                or not isinstance(row["class"], str) or not OWNER.fullmatch(row["class"])
                or not isinstance(row["modifier_ids"], dict) or len(row["modifier_ids"]) > 8):
            raise ValueError("invalid effect definition binding")
        for field in (row["holder"], row["registry"]):
            if (not isinstance(field, list) or len(field) != 2
                    or not isinstance(field[0], str) or not OWNER.fullmatch(field[0])
                    or not isinstance(field[1], str) or not re.fullmatch(r"[A-Za-z_$][A-Za-z0-9_$]{0,255}", field[1])):
                raise ValueError("invalid effect definition field")
            owners.add(field[0])
        if tuple(row["holder"]) in holders:
            raise ValueError("duplicate effect definition holder")
        holders.add(tuple(row["holder"]))
        owners.add(row["class"])
        if "resource_owner" in row:
            if not isinstance(row["resource_owner"], str) or not OWNER.fullmatch(row["resource_owner"]):
                raise ValueError("invalid effect modifier resource helper")
            owners.add(row["resource_owner"])
        for source, native in row["modifier_ids"].items():
            if (not isinstance(source, str) or not (MODIFIER_ID.fullmatch(source) or LEGACY_MODIFIER_ID.fullmatch(source))
                    or not isinstance(native, str) or not MODIFIER_ID.fullmatch(native)
                    or native.split(":", 1)[0] != namespace):
                raise ValueError("invalid effect modifier id mapping")
        if len(set(row["modifier_ids"].values())) != len(row["modifier_ids"]):
            raise ValueError("duplicate native effect modifier identity")
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("effect definition release changed; review its source")
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--final-field-tables": "<type>"})
        index.require(owners)
        methods = index.tables["--final-field-tables"]
    return {path: _effect_definition(methods, namespace, path, row) for path, row in sorted(rows.items())}


def effect_definitions_module(rows):
    # Core effect IDs and typed registration data are generated. Real callback
    # functions remain in the respective ports and are supplied by their caller.
    extras = ", EffectModifier, EffectModifierOperation" if any(row["modifiers"] for row in rows.values()) else ""
    lines = ["// @generated by scripts/port_native.py --effect-definitions. Do not edit.",
             "use moddedmc_api::{", "    RegistrationError, Registry,",
             f"    effects::{{CustomEffectTick, EffectCategory{extras}, Effects}},", "};", ""]
    for name, row in sorted(rows.items()):
        upper = name.upper()
        lines.extend([f"pub(crate) const {upper}_ID: &str = {json.dumps(row['id'])};",
                      f"pub(crate) const {upper}_COLOR: u32 = 0x{row['color']:06x};",
                      f"pub(crate) fn register_{name}(",
                      "    effects: Effects,", "    registry: &mut Registry<'_>,", "    tick: CustomEffectTick,",
                      ") -> Result<(), RegistrationError> {",
                      "    effects.register_custom_effect(", "        registry,", f"        {upper}_ID,",
                      f"        EffectCategory::{row['category']},", f"        {upper}_COLOR,"])
        if not row["modifiers"]:
            lines.append("        &[],")
        else:
            single = len(row["modifiers"]) == 1
            indent = "        " if single else "            "
            if not single:
                lines.append("        &[")
            for modifier in row["modifiers"]:
                lines.extend([indent + ("&[EffectModifier {" if single else "EffectModifier {"),
                              f"{indent}    attribute: {json.dumps(modifier['attribute'])},",
                              f"{indent}    id: {json.dumps(modifier['id'])},",
                              f"{indent}    amount: {modifier['amount']!r},",
                              f"{indent}    operation: EffectModifierOperation::{modifier['operation']},",
                              indent + ("}]," if single else "},")])
            if not single:
                lines.append("        ],")
        lines.extend(["        tick,", "    )", "}", ""])
    return "\n".join(lines).encode()
