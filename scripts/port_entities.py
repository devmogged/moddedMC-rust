"""Recover registered entity IDs, factories, dimensions and attribute defaults without loading a mod."""

import math
import re
import struct
import zipfile
from collections import defaultdict
from pathlib import Path

import port_eggs
from port_classfile import initializers
from port_factory_receivers import ClassIndex, OWNER
from port_items import FORGE, NEO, MAX_REGISTRATION_BYTES, method_groups
from port_jar import Release
from port_spawns import resource

ENTITY = "net/minecraft/world/entity/"
TYPE = ENTITY + "EntityType"
BUILDER = TYPE + "$Builder"
BLOCK = "net/minecraft/world/level/block/Block"
FACTORY = TYPE + "$EntityFactory"
CATEGORY = ENTITY + "MobCategory"
ATTR = ENTITY + "ai/attributes/"
SUPPLIER = ATTR + "AttributeSupplier"
ATTR_BUILDER = SUPPLIER + "$Builder"
MARKERS = [s.encode() for s in (BUILDER, ATTR_BUILDER, "/event/entity/EntityAttributeCreationEvent",
                                "/event/entity/SpawnPlacementRegisterEvent", "/event/entity/RegisterSpawnPlacementsEvent",
                                "ENTITY_TYPE", "SpawnEggItem", "(L" + TYPE + ";", port_eggs.HELPER_DESC,
                                port_eggs.ARGUMENTS + port_eggs.SUPPLIER, f"L{port_eggs.ARCH_HOLDER};")]
STRING = "Ljava/lang/String;"
JAVA_SUPPLIER = "java/util/function/Supplier"
LOCATION = "net/minecraft/resources/ResourceLocation"
ARCH = port_eggs.ARCH + "DeferredRegister"
HOLDERS = {ARCH: port_eggs.ARCH_HOLDER,
           FORGE: "net/minecraftforge/registries/RegistryObject",
           NEO: "net/neoforged/neoforge/registries/DeferredHolder"}
EVENTS = {root + "/event/entity/EntityAttributeCreationEvent"
          for root in ("net/minecraftforge", "net/neoforged/neoforge")}
CREATE = f"()L{ATTR_BUILDER};"
ATTRIBUTES = {
    "MAX_HEALTH", "MOVEMENT_SPEED", "FOLLOW_RANGE", "KNOCKBACK_RESISTANCE", "FLYING_SPEED",
    "ATTACK_DAMAGE", "ATTACK_KNOCKBACK", "ATTACK_SPEED", "ARMOR", "ARMOR_TOUGHNESS", "LUCK",
    "STEP_HEIGHT", "JUMP_STRENGTH", "EXPLOSION_KNOCKBACK_RESISTANCE", "ENTITY_INTERACTION_RANGE",
    "SPAWN_REINFORCEMENTS", "GRAVITY", "SCALE", "SAFE_FALL_DISTANCE", "FALL_DAMAGE_MULTIPLIER",
}
# Forge 1.20.1 net.minecraft.world.entity.ai.attributes.Attributes.
SRG = dict(zip((f"f_{i}_" for i in range(22276, 22286)),
               ("MAX_HEALTH", "FOLLOW_RANGE", "KNOCKBACK_RESISTANCE", "MOVEMENT_SPEED", "FLYING_SPEED",
                "ATTACK_DAMAGE", "ATTACK_KNOCKBACK", "ATTACK_SPEED", "ARMOR", "ARMOR_TOUGHNESS"), strict=True))
SRG["SPAWN_REINFORCEMENTS_CHANCE"] = "SPAWN_REINFORCEMENTS"
FORGE_GRAVITY = [
    ("GETSTATIC", "net/minecraftforge/common/ForgeMod", "ENTITY_GRAVITY", f"L{HOLDERS[FORGE]};"),
    ("INVOKEVIRTUAL", HOLDERS[FORGE], "get", "()Ljava/lang/Object;"),
    ("CHECKCAST", ATTR + "Attribute"),
]


class EntityMethods:
    def __init__(self):
        self.classes = bytearray()
        self.paths = set()

    def __call__(self, kind, name, raw):
        if kind != "class" or name.startswith("META-INF/") or not any(m in raw for m in MARKERS):
            return
        if len(self.classes) + 4 + len(raw) > MAX_REGISTRATION_BYTES:
            raise ValueError("entity classes exceed 64 MiB")
        self.classes.extend(struct.pack(">I", len(raw)))
        self.classes.extend(raw)
        self.paths.add(name.removesuffix(".class"))


def registries(methods):
    """Identify a final DeferredRegister for the entity type registry, not block entities."""
    for code in initializers(methods):
        for i in range(3, len(code)):
            source, namespace, call, field = code[i-3:i+1]
            if call[:2] == ("INVOKESTATIC", ARCH):
                # Architectury takes the namespace before the registry, unlike Forge.
                source, namespace = namespace, source
            if (call[0] != "INVOKESTATIC" or call[1] not in HOLDERS or call[2] != "create"
                    or namespace[0] != "STRING" or namespace[1] == "minecraft"
                    or field[0] != "PUTSTATIC" or field[2] == "?" or field[3] != f"L{call[1]};"
                    or (field[1], "<register>", field[2]) not in methods):
                continue
            if call[1] == FORGE:
                registry = "Lnet/minecraftforge/registries/IForgeRegistry;"
                expected = ("GETSTATIC", "net/minecraftforge/registries/ForgeRegistries", "ENTITY_TYPES", registry)
            elif call[1] == ARCH or source[1:3] == ("net/minecraft/core/registries/Registries", "ENTITY_TYPE"):
                registry = "Lnet/minecraft/resources/ResourceKey;"
                expected = ("GETSTATIC", "net/minecraft/core/registries/Registries", "ENTITY_TYPE", registry)
            else:
                registry = "Lnet/minecraft/core/Registry;"
                expected = ("GETSTATIC", "net/minecraft/core/registries/BuiltInRegistries",
                            "ENTITY_TYPE", "Lnet/minecraft/core/DefaultedRegistry;")
            signature = STRING + registry if call[1] == ARCH else registry + STRING
            if source == expected and call[3] == f"({signature})L{call[1]};":
                yield field[1:], (call[1], namespace[1])


def declarations(methods):
    registers = dict(registries(methods))
    for code in initializers(methods):
        for i in range(4, len(code)):
            source, name, supplier, call, field = code[i-4:i+1]
            if source[0] != "GETSTATIC" or source[1:] not in registers or name[0] != "STRING":
                continue
            loader, namespace = registers[source[1:]]
            holder = HOLDERS[loader]
            key = namespace + ":" + name[1]
            if (not resource(key) or field[0] != "PUTSTATIC" or field[2] == "?"
                    or field[3] not in {f"L{holder};", f"L{JAVA_SUPPLIER};"}
                    or (field[1], "<holder>", field[2]) not in methods
                    or call != ("INVOKEVIRTUAL", loader, "register", f"({STRING}L{JAVA_SUPPLIER};)L{holder};")):
                continue
            yield key, field[1:], supplier


def entity_holder(field, get, cast):
    """A static loader holder dereferenced as an EntityType."""
    if field[0] == "GETSTATIC":
        owner = field[3][1:-1]
        invoke = "INVOKEINTERFACE" if owner in {JAVA_SUPPLIER, HOLDERS[ARCH]} else "INVOKEVIRTUAL"
        if (owner in {*HOLDERS.values(), JAVA_SUPPLIER} and field[3] == f"L{owner};"
                and get == (invoke, owner, "get", "()Ljava/lang/Object;") and cast == ("CHECKCAST", TYPE)):
            return field[1:]


def forwarded_attributes(methods, event, code):
    """Prove an event -> BiConsumer -> holder/attribute table, never a naming convention."""
    if len(code) != 4 or code[0] != ("ALOAD_0",) or code[-1] != ("RETURN",):
        return
    callback, helper = code[1:3]
    consumer = "java/util/function/BiConsumer"
    if (callback[:4] != ("LAMBDA", "accept", f"(L{event};)L{consumer};", "STATIC")
            or callback[6] != f"(L{event};L{TYPE};L{ATTR_BUILDER};)V"
            or helper[0] != "INVOKESTATIC" or helper[3] != f"(L{consumer};)V"):
        return
    if methods.get(callback[4:]) != [
            ("ALOAD_0",), ("ALOAD_1",), ("ALOAD_2",),
            ("INVOKEVIRTUAL", ATTR_BUILDER, "build", f"()L{SUPPLIER};"),
            ("INVOKEVIRTUAL", event, "put", f"(L{TYPE};L{SUPPLIER};)V"), ("RETURN",)]:
        return
    rows = methods.get(helper[1:], [])
    if not rows or rows[-1] != ("RETURN",) or (len(rows) - 1) % 6:
        return
    bindings = []
    for i in range(0, len(rows) - 1, 6):
        receiver, field, get, cast, create, accept = rows[i:i+6]
        if (receiver != ("ALOAD_0",) or not (holder := entity_holder(field, get, cast))
                or create[0] != "INVOKESTATIC" or create[3] != CREATE
                or accept != ("INVOKEINTERFACE", consumer, "accept", "(Ljava/lang/Object;Ljava/lang/Object;)V")):
            return
        bindings.append((holder, create[1:]))
    yield from bindings


def attribute_events(methods):
    """Join an attribute builder to the exact registered holder passed to the loader event."""
    events = defaultdict(list)
    for (_, _, desc), code in methods.items():
        for event in EVENTS:
            if desc == f"(L{event};)V":
                for holder, create in forwarded_attributes(methods, event, code):
                    events[holder].append(create)
        for i in range(6, len(code)):
            op = code[i]
            if (op[0] != "INVOKEVIRTUAL" or op[1] not in EVENTS or desc != f"(L{op[1]};)V"
                    or op[2:] != ("put", f"(L{TYPE};L{SUPPLIER};)V")):
                continue
            event, field, get, cast, create, build = code[i-6:i]
            if (event != ("ALOAD_0",) or not (holder := entity_holder(field, get, cast))
                    or create[0] != "INVOKESTATIC" or create[3] != CREATE
                    or build[:2] != ("INVOKEVIRTUAL", ATTR_BUILDER) or build[2] not in {"build", "m_22265_"}
                    or build[3] != f"()L{SUPPLIER};"):
                continue
            events[holder].append(create[1:])
    return events


class SourceAttributes(ValueError):
    """The whole literal table is proven, but not every operand is suitable for native bindings."""

    def __init__(self, values, blocked, registry_defaults=()):
        reasons = []
        if blocked:
            reasons.append("source-only attribute: " + ", ".join(sorted(blocked)))
        if registry_defaults:
            reasons.append("release registry defaults need review: " + ", ".join(sorted(registry_defaults)))
        super().__init__("; ".join(reasons))
        self.values = values
        self.blocked = blocked
        self.registry_defaults = sorted(registry_defaults)


# Keep these exact Java 1.21+ operands separate from the native attribute allowlist.
SOURCE_ONLY = {"WATER_MOVEMENT_EFFICIENCY"}


def attributes(code):
    """Only explicit overrides belong to the release. Carrier defaults are a separate review."""
    if (len(code) < 2 or code[0][0] != "INVOKESTATIC" or code[0][3] != CREATE
            or code[0][1] not in {ENTITY + name for name in ("monster/Monster", "Mob", "LivingEntity", "animal/Animal")}
            or (code[0][1] == ENTITY + "animal/Animal" and code[0][2] != "createLivingAttributes")
            or code[0][2] not in {"createLivingAttributes", "createMobAttributes", "createMonsterAttributes",
                                  "m_33035_", "m_21552_"} or code[-1] != ("ARETURN",)):
        raise ValueError("review inherited, conditional or custom attribute builder")
    values, blocked, registry_defaults = {}, {}, set()
    index = 1
    while index < len(code) - 1:
        field = code[index]
        # The 1.20.1 Forge gravity attribute became a built-in living attribute.
        if code[index:index+3] == FORGE_GRAVITY:
            field = ("GETSTATIC", ATTR + "Attributes", "GRAVITY", f"L{ATTR}Attribute;")
            index += 2
        if field[:2] != ("GETSTATIC", ATTR + "Attributes") or field[3] not in {
                f"L{ATTR}Attribute;", "Lnet/minecraft/core/Holder;"}:
            raise ValueError("custom or computed attribute")
        key = SRG.get(field[2], field[2])
        name = "minecraft:" + key.lower()
        if ((key not in ATTRIBUTES and key not in SOURCE_ONLY) or key in values
                or name in registry_defaults or index + 2 >= len(code)):
            raise ValueError("unknown or repeated attribute")
        if key in SOURCE_ONLY and field[3] != "Lnet/minecraft/core/Holder;":
            raise ValueError(f"unexpected source attribute descriptor {key}")
        # A one-operand add declares that the source registry supplies the base.
        # Never substitute the target registry's number or the carrier's base.
        if code[index+1] == ("INVOKEVIRTUAL", ATTR_BUILDER, "add", f"({field[3]})L{ATTR_BUILDER};"):
            registry_defaults.add(name)
            index += 2
            continue
        if index + 3 >= len(code):
            raise ValueError(f"nonliteral or custom attribute {key}")
        number, call = code[index+1:index+3]
        if (number[0] != "DOUBLE" or not math.isfinite(float(number[1]))
                or call[:2] != ("INVOKEVIRTUAL", ATTR_BUILDER) or call[2] not in {"add", "m_22268_"}
                or call[3] != f"({field[3]}D)L{ATTR_BUILDER};"):
            raise ValueError(f"nonliteral or custom attribute {key}")
        values[key] = float(number[1])
        if key in SOURCE_ONLY:
            blocked[name] = values[key]
        index += 3
    if not values and not registry_defaults:
        raise ValueError("no literal attribute overrides")
    source = {"minecraft:" + k.lower(): v for k, v in values.items()}
    if blocked or registry_defaults:
        raise SourceAttributes(source, blocked, registry_defaults)
    return source


def finish(code, methods):
    method = code[-2]
    build = {("INVOKEVIRTUAL", BUILDER, name, f"({STRING})L{TYPE};") for name in ("build", "m_20712_")}
    if method not in build:
        if method[0] != "INVOKESTATIC" or method[3] != f"(L{BUILDER};{STRING})L{TYPE};":
            raise ValueError("custom entity builder")
        body = methods.get(method[1:], [])
        if (len(body) != 4 or body[:2] != [("ALOAD_0",), ("ALOAD_1",)]
                or body[2] not in build or body[-1] != ("ARETURN",)):
            raise ValueError("custom entity builder helper")
    if code[-3][0] == "STRING":
        return code[3:-3]
    if (len(code) >= 9 and code[-6][0] == code[-5][0] == "STRING"
            and code[-4] == ("INVOKESTATIC", LOCATION, "fromNamespaceAndPath", f"({STRING}{STRING})L{LOCATION};")
            and code[-3] == ("INVOKEVIRTUAL", LOCATION, "toString", f"(){STRING}")):
        return code[3:-6]
    raise ValueError("custom entity build key")


def builder_options(code):
    """Keep block immunity visible even when the port only needs the identity of the factory."""
    i = 0
    while i < len(code):
        if (i + 6 < len(code) and code[i] == ("INT", "1") and code[i+1:i+4] == [
                ("ANEWARRAY", BLOCK), ("DUP",), ("INT", "0")]
                and code[i+4][:2] == ("GETSTATIC", BLOCK + "s") and code[i+4][3] == f"L{BLOCK};"
                and code[i+5] == ("AASTORE",)
                and code[i+6] in {("INVOKEVIRTUAL", BUILDER, name, f"([L{BLOCK};)L{BUILDER};")
                                 for name in ("immuneTo", "m_20714_")}):
            yield ("IMMUNE_TO", ".".join(code[i+4][1:3]))
            i += 7
        else:
            yield code[i]
            i += 1


def geometry(methods, supplier):
    code = methods.get(supplier[1:], [])
    if (supplier[0] != "SUPPLIER" or "?" in supplier or supplier[3] != f"()L{TYPE};" or len(code) < 9
            or any("?" in op for op in code)
            or code[0][0] != "ENTITY_FACTORY" or code[0][2:] != ("<init>", f"(L{TYPE};Lnet/minecraft/world/level/Level;)V")
            or code[1][0] != "GETSTATIC" or code[1][3] != f"L{CATEGORY};"
            or code[2][:2] != ("INVOKESTATIC", BUILDER) or code[2][2] not in {"of", "m_20704_"}
            or code[2][3] != f"(L{FACTORY};L{CATEGORY};)L{BUILDER};" or code[-1] != ("ARETURN",)):
        raise ValueError("custom, conditional or missing entity factory")
    result = {"class": code[0][1], "category": ".".join(code[1][1:3]), "options": []}
    args = []
    for op in builder_options(finish(code, methods)):
        if op[0] == "IMMUNE_TO" and not args:
            result["options"].append(["immuneTo", op[1]])
            continue
        if op[0] in {"FLOAT", "INT", "GETSTATIC"}:
            args.append(op)
            continue
        if op[:2] != ("INVOKEVIRTUAL", BUILDER):
            raise ValueError("custom builder arguments")
        name, desc = op[2:]
        if name in {"sized", "m_20699_", "eyeHeight"}:
            field, count = ("eyes", 1) if name == "eyeHeight" else ("size", 2)
            if (field in result or len(args) != count or desc != f"({'F' * count})L{BUILDER};"
                    or any(a[0] != "FLOAT" or not 0 < float(a[1]) <= 256 for a in args)):
                raise ValueError("dynamic or repeated entity dimensions")
            values = [float(a[1]) for a in args]
            result[field] = values[0] if count == 1 else values
        elif (name in {"fireImmune", "m_20719_", "canSpawnFarFromPlayer"}
              and not args and desc == f"()L{BUILDER};"):
            result["options"].append([name])
        elif (name in {"setTrackingRange", "clientTrackingRange", "m_20702_", "setUpdateInterval",
                       "updateInterval", "m_20717_", "setShouldReceiveVelocityUpdates"}
              and len(args) == 1 and args[0][0] == "INT"
              and desc == f"({'Z' if name == 'setShouldReceiveVelocityUpdates' else 'I'})L{BUILDER};"):
            result["options"].append([name, int(args[0][1])])
        elif (name == "vehicleAttachment" and len(args) == 1 and args[0][0] == "GETSTATIC"
              and args[0][3] == "Lnet/minecraft/world/phys/Vec3;" and desc == f"({args[0][3]})L{BUILDER};"):
            result["options"].append([name, ".".join(args[0][1:3])])
        else:
            raise ValueError(f"unsupported entity builder operation {name}")
        args = []
    if args or "size" not in result:
        raise ValueError("missing entity dimensions")
    return result


# 1.20.1 Entity.getEyeHeight and 1.21.1 EntityDimensions.defaultEyeHeight.
# Only these vanilla parents have been checked for inherited standing dimensions.
DEFAULT_BOUNDS = {ENTITY + name for name in (
    "Mob", "PathfinderMob", "monster/Monster", "animal/Animal", "AgeableMob",
    "TamableAnimal", "animal/WaterAnimal", "FlyingMob",
)}


def lineage(row, parents):
    owner = row["class"]
    chain, custom = [], []
    while owner in parents:
        if owner in chain or len(chain) >= 64:
            raise ValueError("invalid entity inheritance chain")
        chain.append(owner)
        parent, methods = parents[owner]
        custom.extend(f"{owner}.{method}" for _, method in methods)
        owner = parent
    if owner != row["class"]:
        row["ancestors"] = chain[1:] + [owner]
        if custom:
            row["geometry_methods"] = custom
        elif owner in DEFAULT_BOUNDS and "eyes" not in row:
            row["default_eyes"] = round(row["size"][1] * 0.85, 10)


def catalog(methods, hashes=None):
    events = attribute_events(methods)
    parents = {owner: (parent, code) for (owner, name, parent), code in methods.items() if name == "<parent>"}
    entities, review, factory_review = {}, {}, {}
    declared, fields = set(), {}
    for key, field, supplier in declarations(methods):
        if key in declared or field in fields:
            raise ValueError(f"repeated entity ID or holder for {key}")
        declared.add(key)
        fields[field] = key
        if len(events[field]) != 1:
            review[key] = "no unique attribute event, possibly a nonliving entity"
            continue
        try:
            row = geometry(methods, supplier)
            lineage(row, parents)
            builder, = events[field]
            # javac may qualify an inherited static call with the concrete species.
            # Follow only its recorded superclass chain and stop at the first
            # declaration, even when its body is conditional or otherwise opaque.
            if builder not in methods and builder[0] == row["class"]:
                for parent in row.get("ancestors", ()):
                    inherited = (parent, *builder[1:])
                    if inherited in methods:
                        row["attribute_reference"] = ".".join(builder[:2])
                        builder = inherited
                        break
            row["holder"] = ".".join(field[:2])
            row["attribute_builder"] = ".".join(builder[:2])
            row["attributes"] = attributes(methods.get(builder, []))
            entities[key] = row
        except SourceAttributes as error:
            factory_review[key] = dict(row, supplier=supplier[1:], source_attributes=error.values,
                                       blocked_attributes=error.blocked)
            if error.registry_defaults:
                factory_review[key]["source_registry_defaults"] = error.registry_defaults
            review[key] = str(error)
        except ValueError as error:
            review[key] = str(error)
    result = dict(supported=entities, review=review, eggs=port_eggs.analyze(methods, fields, hashes))
    if factory_review:
        result["factory_review"] = factory_review
    return result


NAMED_FACTORY = (TYPE, BUILDER, FACTORY, CATEGORY, "net/minecraft/world/level/Level", "of", "build",
                 {"sized": "FF", "clientTrackingRange": "I", "updateInterval": "I",
                  "fireImmune": "", "noSave": "", "noSummon": ""})
INTERMEDIARY_FACTORY = ("net/minecraft/class_1299", "net/minecraft/class_1299$class_1300",
                        "net/minecraft/class_1299$class_4049", "net/minecraft/class_1311",
                        "net/minecraft/class_1937", "method_5903", "method_5905",
                        {"method_17687": "FF", "method_27299": "I", "method_27300": "I",
                         "method_5901": "", "method_5903": ""})


def literal_entity_factory(code, dialect, index):
    """Match one factory without conflating its spawn category and inherited abilities."""
    kind, builder, factory, category, world, create, finish, setters = dialect
    if not 5 <= len(code) <= 70:
        return
    allocate, group, make = code[:3]
    if (len(allocate) != 7 or allocate[:3] != ("LAMBDA", "create", f"()L{factory};")
            or len(group) != 4 or group[:2] != ("GETSTATIC", category) or group[3] != f"L{category};"
            or make != ("INVOKESTATIC", builder, create, f"(L{factory};L{category};)L{builder};")
            or len(code[-2]) != 2 or code[-2][0] != "STRING" or not re.fullmatch(r"[a-z0-9_]+", code[-2][1])
            or code[-1] != ("INVOKEVIRTUAL", builder, finish, f"({STRING})L{kind};")):
        return
    mode, target, member, desc = allocate[3:]
    ctor = f"(L{kind};L{world};)V"
    index.add([target])
    methods = index.tables["--tables"]
    if (target, "<init>", ctor) not in methods:
        return
    if mode == "STATIC":
        if (desc != ctor[:-1] + f"L{target};" or methods.get((target, member, desc)) != [
                ("STATIC",), ("NEW", target), ("DUP",), ("LOAD", "0"), ("LOAD", "1"),
                ("INVOKESPECIAL", target, "<init>", ctor), ("ARETURN",),
            ]):
            return
    elif (mode, member, desc) != ("CONSTRUCTOR", "<init>", ctor):
        return

    body = code[3:-2]
    start, named = 0, set()
    for n, op in enumerate(body):
        if op[:2] != ("INVOKEVIRTUAL", builder):
            continue
        descriptor = setters.get(op[2])
        if (descriptor is None or op[2] in named or op[3] != f"({descriptor})L{builder};"
                or len(body[start:n]) != len(descriptor)
                or any(len(val) != 2 or val[0] != {"F": "FLOAT", "I": "INT"}[arg]
                       for val, arg in zip(body[start:n], descriptor, strict=True))):
            return
        start = n + 1
        named.add(op[2])
    if start == len(body):
        return code[-2][1], allocate[4]


def zeta_entity_factory(index, namespace, module, field):
    """Follow the original Zeta registration event and its physical target, not a field name."""
    zeta = "org/violetmoon/zeta/Zeta"
    reg = "org/violetmoon/zeta/registry/ZetaRegistry"
    init = "org/violetmoon/zetaimplforge/ForgeZeta"
    desc = "(Lorg/violetmoon/zeta/event/load/ZRegister;)V"
    code = index.tables["--tables"].get((module, "register", desc), [])
    destination = (module, field, f"L{TYPE};")
    store = ("PUTSTATIC", *destination)
    if code[:1] != [("INSTANCE",)] or code.count(store) != 1:
        return
    end = code.index(store)
    # Earlier item callbacks in the same listener are harmless only when
    # allocation and registration lie on its bounded, straight-line prefix.
    restricted = ("IF", "GOTO", "RETURN", "ATHROW", "JSR", "TABLESWITCH", "LOOKUPSWITCH")
    if any(op[0].startswith(restricted) or op[0].endswith("RETURN") for op in code[1:end]):
        return
    starts = [at for at in range(max(1, end - 70), end) if code[at][0] == "LAMBDA"]
    if not starts or not (factory := literal_entity_factory(code[starts[-1]:end], NAMED_FACTORY, index)):
        return
    ident, target = factory
    registration = code[end+1:end+7]
    if len(registration) != 6 or len(registration[0]) != 4:
        return
    root = registration[0]
    if (root[0] != "GETSTATIC" or root[3] != f"L{zeta};"
            or registration[1:] != [
                ("GETFIELD", zeta, "registry", f"L{reg};"), ("GETSTATIC", *destination), ("STRING", ident),
                ("GETSTATIC", "net/minecraft/core/registries/Registries", "ENTITY_TYPE",
                 "Lnet/minecraft/resources/ResourceKey;"),
                ("INVOKEVIRTUAL", reg, "register",
                 f"(Ljava/lang/Object;{STRING}Lnet/minecraft/resources/ResourceKey;)V"),
            ]):
        return
    index.add([root[1], target])
    rows = index.tables["--tables"]
    namespace_store = ("PUTSTATIC", *root[1:])
    origin = rows.get((root[1], "<clinit>", "()V"), [])
    if origin.count(namespace_store) != 1:
        return
    at = origin.index(namespace_store)
    logger = "Lorg/apache/logging/log4j/Logger;"
    tail = origin[at-6:at]
    if (len(tail) != 6 or tail[:3] != [("NEW", init), ("DUP",), ("STRING", namespace)]
            or tail[3][0] not in ("STRING", "TEXT") or tail[4:] != [
                ("INVOKESTATIC", "org/apache/logging/log4j/LogManager", "getLogger", f"({STRING}){logger}"),
                ("INVOKESPECIAL", init, "<init>", f"({STRING}{logger})V"),
            ] or any(op[0].startswith(("IF", "GOTO", "RETURN", "ATHROW", "JSR", "TABLESWITCH", "LOOKUPSWITCH"))
                     for op in origin[1:at])):
        return
    if (target, "<init>", f"(L{TYPE};Lnet/minecraft/world/level/Level;)V") in rows:
        return ident, target


def fabric_entity_factories(index, namespace, module, holder):
    """Physical class-keyed Fabric registration using the same entity builder operands."""
    kind = INTERMEDIARY_FACTORY[0]
    identifier = "net/minecraft/class_2960"
    registry = "net/minecraft/class_2378"
    desc = f"({STRING}L{kind};)L{kind};"
    register = ("INVOKESTATIC", module, "register", desc)
    methods = index.tables["--tables"]
    if methods.get(register[1:]) != [
        ("STATIC",), ("GETSTATIC", "net/minecraft/class_7923", "field_41177", "Lnet/minecraft/class_7922;"),
        ("NEW", identifier), ("DUP",), ("STRING", namespace), ("LOAD", "0"),
        ("INVOKESPECIAL", identifier, "<init>", f"({STRING}{STRING})V"), ("LOAD", "1"),
        ("INVOKESTATIC", registry, "method_10230", f"(L{registry};L{identifier};Ljava/lang/Object;)Ljava/lang/Object;"),
        ("CHECKCAST", kind), ("ARETURN",),
    ]:
        return {}
    body = methods.get((module, "<clinit>", "()V"), [])
    root = module, holder, "Ljava/util/Map;"
    make_rows = [("STATIC",), ("NEW", "java/util/HashMap"), ("DUP",),
                 ("INVOKESPECIAL", "java/util/HashMap", "<init>", "()V"), ("PUTSTATIC", *root)]
    if (body[:5] != make_rows or body[-1:] != [("RETURN",)]
            or ("STATIC", holder, root[2]) not in methods.get((module, "<fields>", "-"), ())):
        return {}
    pos, rows = 5, {}
    put = ("INVOKEINTERFACE", "java/util/Map", "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
    while pos < len(body) - 1:
        if body[pos:pos+1] != [("GETSTATIC", *root)] or pos + 3 >= len(body):
            return {}
        end = next((n for n in range(pos+7, min(len(body), pos+78)) if body[n] == register), None)
        if end is None or body[end+1:end+3] != [put, ("POP",)]:
            return {}
        if not (factory := literal_entity_factory(body[pos+3:end], INTERMEDIARY_FACTORY, index)):
            return {}
        ident, target = factory
        if (body[pos+1:pos+3] != [("CLASS", f"L{target};"), ("STRING", ident)]
                or ident in rows or target in rows.values()):
            return {}
        rows[ident] = target
        pos = end + 3
    return rows if pos == len(body) - 1 else {}


TRAITS_OUTPUT = "src/release_entity_traits.rs"
VANILLA_ENEMY = ENTITY + "monster/Enemy"
ENEMY_ROOTS = {ENTITY + name: value for value, names in (
    (True, ("monster/Monster", "monster/Slime", "monster/Zombie", "monster/Skeleton",
            "monster/AbstractSkeleton", "monster/Witch", "monster/Guardian", "monster/Creeper",
            "monster/Ghast", "monster/Phantom", "monster/Vex", "monster/EnderMan")),
    (False, ("Entity", "LivingEntity", "Mob", "PathfinderMob", "TamableAnimal", "AgeableMob",
             "AmbientCreature", "animal/Animal", "animal/WaterAnimal", "animal/Wolf",
             "animal/AbstractFish", "animal/AbstractSchoolingFish", "PlayerRideableJumping",
             "Saddleable", "FlyingMob", "FlyingAnimal")),
) for name in names}


def inheritance_edges(tables):
    return {cls: (parent, *(op[1] for op in ops if len(op) == 2 and op[0] == "IMPLEMENTS"))
            for (cls, key, parent), ops in tables.items() if key == "<type>"}


def released_trait(index, owner, marker, roots, *, local=False, graph=None):
    """Follow actual inheritance. An unexamined external edge is not a negative."""
    observed = {}

    def visit(node, trail):
        if node == marker:
            return True
        if node in roots:
            return roots[node]
        # The JDK and Minecraft cannot implement an interface defined by a mod
        # loaded afterwards. This does not certify a missing peer mod's graph.
        if node == "java/lang/Object" or (local and node.startswith(("java/", "net/minecraft/"))):
            return False
        if node in trail or len(trail) >= 16 or len(observed) >= 64:
            return None
        if node in observed:
            return observed[node]
        if graph is None:
            index.add([node])
        parents = (graph if graph is not None else inheritance_edges(index.tables["--tables"])).get(node)
        if not parents:
            return None
        saw_unknown = False
        for edge in parents:
            value = visit(edge, (*trail, node))
            if value is True:
                observed[node] = True
                return True
            saw_unknown |= value is None
        observed[node] = None if saw_unknown else False
        return observed[node]

    return visit(owner, ())


def select_traits(path, policy, parsed_entities, *, expected=None):
    """Emit closed trait membership from the selected *registered* allocations."""
    from port_hooks import reviewed_gameplay_archive

    if (not isinstance(policy, dict) or set(policy) - {"namespace", "traits", "factories", "ids", "archive"}
            or not {"namespace", "traits", "factories", "ids"} <= policy.keys()):
        raise ValueError("expected entity trait namespace, named traits, factories and ids")
    namespace, traits, factories, ids = (policy[k] for k in ("namespace", "traits", "factories", "ids"))
    if (not isinstance(namespace, str) or not re.fullmatch(r"[a-z0-9_.-]+", namespace)
            or not isinstance(traits, dict) or not 1 <= len(traits) <= 16
            or any(not re.fullmatch(r"[a-z][a-z0-9_]+", key) or not isinstance(mark, str)
                   or not OWNER.fullmatch(mark) for key, mark in traits.items())
            or not isinstance(ids, list) or not 1 <= len(ids) <= 96
            or any(not isinstance(key, str) or not re.fullmatch(r"[a-z0-9_]+", key) for key in ids)
            or len(set(ids)) != len(ids) or not isinstance(factories, dict) or len(factories) != 1):
        raise ValueError("invalid entity trait selection")

    if "archive" in policy:
        archive_path, pinned = reviewed_gameplay_archive(path, policy["archive"])
        if archive_path != Path(path):
            # Existing Forge holder evidence is tied to the analyzed primary
            # archive. Independent callers use only directory-local selection.
            parsed_entities = {}
        path, expected = archive_path, pinned
    release = Release(path, normalize=False)
    if expected and release.sha256 != expected:
        raise ValueError("entity trait archive changed")
    with zipfile.ZipFile(path) as archive:
        index = ClassIndex(archive, release.hashes, {"--typed-tables": "<type>"}, max_classes=512)
        index.tables["--tables"] = index.tables["--typed-tables"]
        kind, source = next(iter(factories.items()))
        if kind == "registered" and source is True:
            rows = {k.removeprefix(namespace + ":"): row["class"]
                    for k, row in (parsed_entities.get("factory_review", {}) |
                                   parsed_entities.get("supported", {})).items()
                    if k.startswith(namespace + ":")}
        elif kind == "zeta" and isinstance(source, dict) and 1 <= len(source) <= 32:
            rows = {}
            for owner, field in source.items():
                if (not OWNER.fullmatch(owner) or not isinstance(field, str)
                        or not re.fullmatch(r"[A-Za-z0-9_$]+", field)):
                    raise ValueError("invalid Zeta module field")
                index.add([owner])
                row = zeta_entity_factory(index, namespace, owner, field)
                if not row or row[0] in rows:
                    raise ValueError(f"unproved or duplicate registration at {owner}.{field}")
                rows[row[0]] = row[1]
        elif (kind == "fabric_class_map" and isinstance(source, dict) and source.keys() == {"owner", "field"}
              and all(isinstance(value, str) for value in source.values())
              and OWNER.fullmatch(source["owner"]) and re.fullmatch(r"[A-Za-z0-9_$]+", source["field"])):
            index.add([source["owner"]])
            rows = fabric_entity_factories(index, namespace, source["owner"], source["field"])
        else:
            raise ValueError("unknown entity factory selection")
        if missing := set(ids) - rows.keys():
            raise ValueError(f"missing allocated entity {namespace}:{min(missing)}")
        if any(marker != VANILLA_ENEMY and ("class", marker + ".class") not in release.hashes
               for marker in traits.values()):
            raise ValueError("trait is not a known platform root or owned release type")

        pending = {rows[key] for key in ids}
        for _ in range(16):
            if not pending:
                break
            index.add(pending)
            graph = inheritance_edges(index.tables["--tables"])
            pending = {edge for cls in pending for edge in graph.get(cls, ())
                       if edge not in index.loaded and ("class", edge + ".class") in release.hashes}
        graph = inheritance_edges(index.tables["--tables"])
        if pending or any(rows[key] not in graph for key in ids):
            raise ValueError("entity inheritance exceeds decoder limits")
        selected = {}
        for trait, marker in sorted(traits.items()):
            roots = ENEMY_ROOTS if marker == VANILLA_ENEMY else {}
            selected[trait] = {}
            for key in sorted(ids):
                value = released_trait(index, rows[key], marker, roots, local=not roots, graph=graph)
                selected[trait][f"{namespace}:{key}"] = value
            if not any(value is not None for value in selected[trait].values()):
                raise ValueError(f"no resolved inheritance for trait {trait}")
    return selected


def traits_module(traits):
    lines = ["// @generated by scripts/port_entities.py; do not edit.", "",
             "const MEMBERS: &[(&str, &str, bool)] = &["]
    for name, rows in sorted(traits.items()):
        for key, value in sorted(rows.items()):
            if value is not None:
                _, path = key.split(":", 1)
                lines.append(f'    ("{name}", "{path}", {str(value).lower()}),')
    lines.extend(("];", "", "/// Query a trait on this release's local entity path; None is unobserved.",
                  "pub(crate) fn contains(id: &str, trait_id: &str) -> Option<bool> {",
                  "    let index = MEMBERS",
                  "        .binary_search_by_key(&(trait_id, id), |row| (row.0, row.1))",
                  "        .ok()?;",
                  "    Some(MEMBERS[index].2)", "}", ""))
    return "\n".join(lines).encode()


def scan(path):
    visitor = EntityMethods()
    release = Release(path, visitor)
    methods, = method_groups([visitor], "--entities")
    return release, catalog(methods, release.hashes)


def extract(path):
    release, result = scan(path)
    return release, result["supported"], result["review"]
