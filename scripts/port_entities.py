"""Recover registered entity IDs, factories, dimensions and attribute defaults without loading a mod."""

import math
import struct
from collections import defaultdict

import port_eggs
from port_classfile import initializers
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

    def __init__(self, values, blocked):
        super().__init__("source-only attribute: " + ", ".join(sorted(blocked)))
        self.values = values
        self.blocked = blocked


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
    values, blocked = {}, {}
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
        if (key not in ATTRIBUTES and key not in SOURCE_ONLY) or key in values or index + 3 >= len(code):
            raise ValueError("unknown or repeated attribute")
        number, call = code[index+1:index+3]
        if (number[0] != "DOUBLE" or not math.isfinite(float(number[1]))
                or call[:2] != ("INVOKEVIRTUAL", ATTR_BUILDER) or call[2] not in {"add", "m_22268_"}
                or call[3] != f"({field[3]}D)L{ATTR_BUILDER};"):
            raise ValueError(f"nonliteral or custom attribute {key}")
        values[key] = float(number[1])
        if key in SOURCE_ONLY:
            if field[3] != "Lnet/minecraft/core/Holder;":
                raise ValueError(f"unexpected source attribute descriptor {key}")
            blocked["minecraft:" + key.lower()] = values[key]
        index += 3
    if not values:
        raise ValueError("no literal attribute overrides")
    source = {"minecraft:" + k.lower(): v for k, v in values.items()}
    if blocked:
        raise SourceAttributes(source, blocked)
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


def catalog(methods):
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
            review[key] = str(error)
        except ValueError as error:
            review[key] = str(error)
    result = dict(supported=entities, review=review, eggs=port_eggs.analyze(methods, fields))
    if factory_review:
        result["factory_review"] = factory_review
    return result


def scan(path):
    visitor = EntityMethods()
    release = Release(path, visitor)
    methods, = method_groups([visitor], "--entities")
    return release, catalog(methods)


def extract(path):
    release, result = scan(path)
    return release, result["supported"], result["review"]
