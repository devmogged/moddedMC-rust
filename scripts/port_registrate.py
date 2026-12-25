"""Recognize Create Registrate item builders in a static registration index."""

import re

CREATE = "com/simibubi/create/Create"
REGISTRATE = "com/simibubi/create/foundation/data/CreateRegistrate"
API = "com/tterrag/registrate"
BUILDER = API + "/builders/ItemBuilder"
ENTRY = API + "/util/entry/ItemEntry"
TAG = "Lnet/minecraft/tags/TagKey;"
ITEM = ("INVOKEVIRTUAL", REGISTRATE, "item",
        f"(Ljava/lang/String;L{API}/util/nullness/NonNullFunction;)L{BUILDER};")
PROPERTIES = ("INVOKEVIRTUAL", BUILDER, "properties",
              f"(L{API}/util/nullness/NonNullUnaryOperator;)L{BUILDER};")
TAGS = ("INVOKEVIRTUAL", BUILDER, "tag", f"([{TAG})L{BUILDER};")
REGISTER = ("INVOKEVIRTUAL", BUILDER, "register", f"()L{ENTRY};")


def registries(initializers):
    """Follow a literal CreateRegistrate.create call through the standard tab and tooltip setup."""
    result, aliases = {}, {}
    for code in initializers:
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC" or op[3] != f"L{REGISTRATE};" or i == 0:
                continue
            if code[i - 1] == ("INVOKESTATIC", CREATE, "registrate", f"()L{REGISTRATE};"):
                # Create.registrate guards callers by package before returning its REGISTRATE field.
                if op[1].startswith("com/simibubi/create/"):
                    aliases[op[1:]] = (CREATE, "REGISTRATE", op[3])
                continue
            end = i
            if (end >= 2 and code[end - 2][0] == "FACTORY"
                    and code[end - 1] == ("INVOKEVIRTUAL", REGISTRATE, "setTooltipModifierFactory",
                                           f"(Ljava/util/function/Function;)L{REGISTRATE};")):
                end -= 2
            if end >= 4 and code[end - 4:end] == [
                ("ACONST_NULL",), ("CHECKCAST",),
                ("INVOKEVIRTUAL", REGISTRATE, "defaultCreativeTab",
                 f"(Lnet/minecraft/resources/ResourceKey;)L{API}/AbstractRegistrate;"),
                ("CHECKCAST",),
            ]:
                end -= 4
            if (end >= 2 and code[end - 2][0] == "STRING"
                    and code[end - 1] == ("INVOKESTATIC", REGISTRATE, "create",
                                           f"(Ljava/lang/String;)L{REGISTRATE};")):
                ns = code[end - 2][1]
                if ns != "minecraft" and re.fullmatch("[a-z0-9_.-]+", ns):
                    result[op[1:]] = ns
    for field, source in aliases.items():
        if source in result:
            result[field] = result[source]
    return result


def registered_namespace(methods, holder):
    """Resolve one stored CreateRegistrate through its original initializer, including Create aliases."""
    if len(holder) != 4 or holder[0] != "GETSTATIC" or holder[3] != f"L{REGISTRATE};":
        return None
    root = methods.get((holder[1], "<clinit>", "()V"), [])
    if root.count(("PUTSTATIC", *holder[1:])) != 1:
        return None
    bodies = [root]
    if ("INVOKESTATIC", CREATE, "registrate", f"()L{REGISTRATE};") in root:
        bodies.append(methods.get((CREATE, "<clinit>", "()V"), []))
    # The registration recognizer ordinarily receives compact class-file operations.
    def compact(op):
        if op[0] == "LAMBDA":
            return ("FACTORY", *op[4:])
        return ("CHECKCAST",) if op[0] == "CHECKCAST" else op
    return registries([[compact(op) for op in body] for body in bodies]).get(holder[1:])


def tag_array(code, i):
    """Only accept an array literal of tag fields. Tags themselves come from release data."""
    if i + 1 >= len(code) or code[i][0] != "INT" or code[i + 1] not in {("ANEWARRAY", TAG[1:-1]), ("ARRAY", TAG[1:-1])}:
        return None
    count = int(code[i][1])
    if not 0 <= count <= 64:
        return None
    i += 2
    for index in range(count):
        if i + 3 >= len(code) or code[i:i + 2] != [("DUP",), ("INT", str(index))] or code[i + 2][0] != "GETSTATIC":
            return None
        i += 3
        if code[i][0] == "GETFIELD":
            i += 1
        if code[i - 1][3] != TAG or i >= len(code) or code[i] != ("AASTORE",):
            return None
        i += 1
    return i


def builder(code, i):
    properties = []
    while i < len(code):
        if code[i] == REGISTER:
            return properties
        if code[i][0] == "FACTORY" and i + 1 < len(code) and code[i + 1] == PROPERTIES:
            properties.append(code[i][1:])
            i += 2
            continue
        end = tag_array(code, i)
        if end is None or end >= len(code) or code[end] != TAGS:
            break
        i = end + 1
    return None


def declarations(methods, initializers):
    registers = registries(initializers)
    if not registers:
        return
    # A helper may supply the holder, constructor and an optional tag vararg.
    helpers = {}
    for key, body in methods.items():
        if (len(body) in (6, 8) and body[0][0] == "GETSTATIC" and body[1] == ("ALOAD_0",)
                and body[2][0] == "FACTORY" and body[3] == ITEM and body[-2:] == [REGISTER, ("ARETURN",)]
                and body[4:-2] in ([], [("ALOAD_1",), TAGS])):
            args = "[" + TAG if len(body) == 8 else ""
            if key[2] == f"(Ljava/lang/String;{args})L{ENTRY};":
                helpers[key] = (body[0][1:], body[2][1:])
    for code in initializers:
        for i, op in enumerate(code):
            if op[0] != "STRING" or not re.fullmatch(r"[a-z0-9_./-]+", op[1]):
                continue
            if (i > 0 and i + 2 < len(code) and code[i - 1][0] == "GETSTATIC"
                    and code[i + 1][0] == "FACTORY" and code[i + 2] == ITEM):
                holder, factory = code[i - 1][1:], code[i + 1][1:]
                properties = builder(code, i + 3)
            elif helpers and i + 1 < len(code):
                end = i + 1 if code[i + 1][0] == "INVOKESTATIC" else tag_array(code, i + 1)
                if end is None or end >= len(code) or code[end][0] != "INVOKESTATIC" or code[end][1:] not in helpers:
                    continue
                holder, factory = helpers[code[end][1:]]
                properties = []
            else:
                continue
            if holder in registers:
                yield registers[holder], op[1], factory, properties


def proven_item_tag(methods, owner, field):
    """The exact released enum member, not a name guessed from an asset path."""
    tag_init = methods.get((owner, "<clinit>", "()V"), [])
    field_type = f"L{owner};"
    if not any(op == ("PUTSTATIC", owner, field, field_type)
               and tag_init[i - 3] == ("STRING", field)
               for i, op in enumerate(tag_init) if i >= 3):
        return None
    return [("INT", "1"), ("ARRAY", "net/minecraft/tags/TagKey"),
            ("DUP",), ("INT", "0"), ("GETSTATIC", owner, field, field_type),
            ("GETFIELD", owner, "tag", TAG), ("AASTORE",), TAGS]


def tagged_block_item_factory(methods, entry, tag_owner, tag_field, owner, resolve_factory):
    """An explicitly tagged block-item builder completed on its parent block registration."""
    expected_tag = proven_item_tag(methods, tag_owner, tag_field)
    if expected_tag is None:
        return False
    code = methods.get(entry, [])
    block_item = ("INVOKEVIRTUAL", BLOCK_BUILDER, "item",
                  f"(L{API}/util/nullness/NonNullBiFunction;)L{BUILDER};")
    model = ("INVOKEVIRTUAL", BUILDER, "model",
             f"(L{API}/util/nullness/NonNullBiConsumer;)L{BUILDER};")
    complete = [("INVOKEVIRTUAL", BUILDER, "build", "()Ljava/lang/Object;"),
                ("CHECKCAST", BLOCK_BUILDER), BLOCK_REGISTER, ("ARETURN",)]
    for i, op in enumerate(code[1:], 1):
        if op != block_item or BLOCK_FACTORY not in code[:i]:
            continue
        factory = code[i - 1]
        if factory[:2] != ("LAMBDA", "apply") or factory[3] not in {"STATIC", "CONSTRUCTOR"}:
            continue
        if resolve_factory(methods, factory[4:]) != owner:
            continue
        j = i + 1
        if code[j:j + 1] and code[j][0] == "LOAD" and code[j + 2:j + 3] == [model]:
            if code[j + 1][:2] != ("LAMBDA", "accept"):
                continue
            j += 3
        if code[j:] != expected_tag + complete:
            continue
        # A selected family callback must really be wired into an initialized
        # collection, not merely look like a block function in the class file.
        supplier = ("LAMBDA", "apply", "()Ljava/util/function/Function;", "STATIC", *entry)
        for body in (body for (_, name, _), body in methods.items() if name == "<clinit>"):
            for k, token in enumerate(body):
                if token != supplier or k < 2 or k + 2 >= len(body):
                    continue
                alloc, dup = body[k - 2:k]
                if alloc[0] != "NEW" or dup != ("DUP",):
                    continue
                typ = alloc[1]
                if (body[k + 1] == ("INVOKESPECIAL", typ, "<init>", "(Ljava/util/function/Function;)V")
                        and body[k + 2][0] == "PUTSTATIC" and body[k + 2][3] == f"L{typ};"):
                    return True
    return False

def tagged_item_factory(methods, entry, tag_owner, tag_field, owner, resolve_factory):
    """Recognize the declared ItemBuilder -> tag -> register path for a generated family."""
    code = methods.get(entry, [])
    expected_tag = proven_item_tag(methods, tag_owner, tag_field)
    if expected_tag is None:
        return False
    expected = ("INVOKESTATIC", CREATE, "registrate", f"()L{REGISTRATE};")
    candidate = False
    for i, op in enumerate(code):
        if op != ITEM or i < 6:
            continue
        holder, arg, name, path, captured, factory = code[i - 6:i]
        if (holder != expected or arg != captured or arg[0] != "LOAD"
                or name[0] != "INVOKEVIRTUAL" or name[2:] != (
                    "getItemId", "()Lnet/minecraft/resources/ResourceLocation;")
                or path != ("INVOKEVIRTUAL", "net/minecraft/resources/ResourceLocation",
                            "getPath", "()Ljava/lang/String;")
                or factory[:2] != ("LAMBDA", "apply") or factory[3] not in {"STATIC", "CONSTRUCTOR"}
                or resolve_factory(methods, factory[4:]) != owner):
            continue
        j = i + 1
        if code[j:j + 1] and code[j][0] == "LAMBDA" and code[j + 1:j + 2] == [PROPERTIES]:
            j += 2
        if code[j:j + len(expected_tag)] == expected_tag and code[-1:] == [("ARETURN",)]:
            candidate = True
    if not candidate:
        return False
    for (caller, method, _), body in methods.items():
        if method != "<clinit>" or caller == entry[0]:
            continue
        for i, op in enumerate(body[:-1]):
            if op != ("INVOKESTATIC", *entry) or body[i + 1][0] != "STORE":
                continue
            slot = body[i + 1][1]
            for j in range(i + 2, min(i + 40, len(body) - 1)):
                if body[j] == ("STORE", slot):
                    break
                if body[j:j + 2] == [("LOAD", slot), REGISTER]:
                    return True
    return False


BLOCK_BUILDER = API + "/builders/BlockBuilder"
BLOCK_ENTRY = "L" + API + "/util/entry/BlockEntry;"
BLOCK_FACTORY_DESCRIPTOR = f"(Ljava/lang/String;L{API}/util/nullness/NonNullFunction;)L{BLOCK_BUILDER};"
BLOCK_FACTORY = ("INVOKEVIRTUAL", REGISTRATE, "block", BLOCK_FACTORY_DESCRIPTOR)
BLOCK_TRANSFORM = ("INVOKEVIRTUAL", BLOCK_BUILDER, "transform",
                   f"(L{API}/util/nullness/NonNullFunction;)L{API}/builders/Builder;")
BLOCK_REGISTER = ("INVOKEVIRTUAL", BLOCK_BUILDER, "register", "()" + BLOCK_ENTRY)
STRESS_API = "com/simibubi/create/api/stress/BlockStressValues"
STRESS_SETTINGS = "com/simibubi/create/infrastructure/config/CStress"
REGISTRY = "com/simibubi/create/api/registry/SimpleRegistry"
SUPPLIER = "Ljava/util/function/DoubleSupplier;"


def stress_callback(methods, owner, callback, constructor):
    """Only the actual constructed block, immediately registered with this exact supplier."""
    if callback[:5] != ("LAMBDA", "accept", f"()L{API}/util/nullness/NonNullConsumer;", "STATIC", owner):
        return
    if callback[-1] != f"(L{constructor};)V":
        return
    body = methods.get(callback[4:], [])
    if len(body) != 6 or body[0] != ("STATIC",) or body[2] != ("LOAD", "0"):
        return
    role = {"IMPACTS": "impact", "CAPACITIES": "capacity"}.get(body[1][2]) if len(body[1]) == 4 else None
    if not role or body[1] != ("GETSTATIC", STRESS_API, body[1][2], "L" + REGISTRY + ";"):
        return
    func = body[3]
    if (func[:5] != ("LAMBDA", "getAsDouble", "()" + SUPPLIER, "STATIC", owner)
            or func[-1] != "()D" or body[4:] != [
                ("INVOKEINTERFACE", REGISTRY, "register", "(Ljava/lang/Object;Ljava/lang/Object;)V"), ("RETURN",)]):
        return
    code = methods.get(func[4:], [])
    value = "net/neoforged/neoforge/common/ModConfigSpec$IntValue"
    if (len(code) < 7 or code[0] != ("STATIC",) or len(code[1]) != 4 or code[1][0] != "GETSTATIC"
            or code[1][3] != "L" + value + ";" or code[2:5] != [
                ("INVOKEVIRTUAL", value, "get", "()Ljava/lang/Object;"), ("CHECKCAST", "java/lang/Integer"),
                ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I")]):
        raise ValueError("review kinetic supplier source")
    if code[5:] == [("I2D",), ("DRETURN",)]:
        divisor = None
    elif (len(code) == 10 and code[5] == ("I2F",) and code[6][0] == "FLOAT"
          and code[7:] == [("FDIV",), ("F2D",), ("DRETURN",)] and 0 < float(code[6][1]) <= 65536):
        divisor = float(code[6][1])
    else:
        raise ValueError("review kinetic supplier arithmetic")
    return role, (code[1][1], code[1][2], divisor)


def verify_stress_transform(methods, owner, field, setting):
    """Follow the actual builder transform and its supplier, not a lambda name convention."""
    block = f"L{BLOCK_BUILDER};"
    transform = f"(D)L{API}/util/nullness/NonNullUnaryOperator;"
    ty = "setImpact" if field == "IMPACTS" else "setCapacity"
    make = methods.get((owner, ty, transform), [])
    if (len(make) != 4 or make[:2] != [("STATIC",), ("LOAD", "0")] or make[-1] != ("ARETURN",)
            or make[2][:5] != ("LAMBDA", "apply", transform, "STATIC", owner)
            or make[2][-1] != f"(D{block}){block}"):
        raise ValueError("review kinetic transform factory")
    body = methods.get(make[2][4:], [])
    if setting:
        if body != [("STATIC",), ("LOAD", "2"), ("INVOKESTATIC", owner, "assertFromCreate", f"({block})V"),
                    ("LOAD", "2"), ("INVOKEVIRTUAL", BLOCK_BUILDER, "getName", "()Ljava/lang/String;"),
                    ("INVOKESTATIC", CREATE, "asResource", "(Ljava/lang/String;)Lnet/minecraft/resources/ResourceLocation;"),
                    ("STORE", "3"), ("GETSTATIC", owner, "DEFAULT_" + field, "Lit/unimi/dsi/fastutil/objects/Object2DoubleMap;"),
                    ("LOAD", "3"), ("LOAD", "0"), ("INVOKEINTERFACE", "it/unimi/dsi/fastutil/objects/Object2DoubleMap",
                                                  "put", "(Ljava/lang/Object;D)D"), ("POP2",), ("LOAD", "2"), ("ARETURN",)]:
            raise ValueError("review per-block kinetic setting default")
        return
    if (len(body) != 9 or body[:4] != [("STATIC",), ("GETSTATIC", owner, "doLater", "Ljava/util/LinkedList;"),
                                        ("LOAD", "2"), ("LOAD", "0")]
            or body[4][:5] != ("LAMBDA", "run", f"({block}D)Ljava/lang/Runnable;", "STATIC", owner)
            or body[4][-1] != f"({block}D)V" or body[5:] != [("INVOKEVIRTUAL", "java/util/LinkedList", "add",
                                                              "(Ljava/lang/Object;)Z"), ("POP",), ("LOAD", "2"), ("ARETURN",)]):
        raise ValueError("review deferred stress registration")
    callback = methods.get(body[4][4:], [])
    if (len(callback) != 9 or callback[:6] != [("STATIC",), ("GETSTATIC", STRESS_API, field, f"L{REGISTRY};"),
            ("LOAD", "0"), ("INVOKEVIRTUAL", BLOCK_BUILDER, "getEntry", "()Ljava/lang/Object;"),
            ("CHECKCAST", "net/minecraft/world/level/block/Block"), ("LOAD", "1")]
            or callback[6][:5] != ("LAMBDA", "getAsDouble", "(D)" + SUPPLIER, "STATIC", owner)
            or callback[6][-1] != "(D)D" or callback[7:] != [("INVOKEINTERFACE", REGISTRY, "register",
                                                               "(Ljava/lang/Object;Ljava/lang/Object;)V"), ("RETURN",)]
            or methods.get(callback[6][4:]) != [("STATIC",), ("LOAD", "0"), ("DRETURN",)]):
        raise ValueError("review registered kinetic constant supplier")


def registered_block_chains(methods, owner, requested, *, namespace=None):
    """Reviewed, unambiguous direct block registrations, shared by independent property projections."""
    if (not isinstance(requested, list) or not 1 <= len(requested) <= 256 or
            any(not isinstance(b, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", b) for b in requested)
            or len(set(requested)) != len(requested)):
        raise ValueError("expected distinct reviewed blocks")
    block = BLOCK_FACTORY
    class_init = methods.get((owner, "<clinit>", "()V"), [])
    rows, registry_ids = {}, {}
    for i, op in enumerate(class_init):
        if (op != block or i < 2 or class_init[i-2][0] != "STRING" or class_init[i-2][1] not in requested):
            continue
        name = class_init[i-2][1]
        if namespace is not None:
            holder = class_init[i-3] if i >= 3 else ()
            if (i >= 5 and holder == ("INVOKEVIRTUAL",REGISTRATE,"setTooltipModifierFactory",
                                      f"(Ljava/util/function/Function;)L{REGISTRATE};")
                    and class_init[i-4][:3] == ("LAMBDA","apply","()Ljava/util/function/Function;")):
                holder = class_init[i-5]
            if holder[:1] != ("GETSTATIC",) or holder[-1] != "L"+REGISTRATE+";":
                raise ValueError("missing material registry owner: " + name)
            if holder not in registry_ids:
                registry_ids[holder] = registered_namespace(methods, holder)
            if registry_ids[holder] != namespace:
                raise ValueError("material registry does not own " + namespace + ":" + name)
        factory = class_init[i-1]
        if factory[:3] != ("LAMBDA", "apply", f"()L{API}/util/nullness/NonNullFunction;"):
            raise ValueError("review block factory: " + name)
        end = next((k for k in range(i+1, min(len(class_init),i+256)) if class_init[k][0] == "PUTSTATIC"), None)
        if (not end or class_init[end-1] != BLOCK_REGISTER or class_init[end][1] != owner
                or class_init[end][3] != BLOCK_ENTRY or name in rows):
            raise ValueError("ambiguous block registration: " + name)
        segments = class_init[i+1:end]
        presentation = {
            ("INVOKEVIRTUAL", BLOCK_BUILDER, "lang", f"(Ljava/lang/String;)L{BLOCK_BUILDER};"),
            ("INVOKEVIRTUAL", BLOCK_BUILDER, "clientExtension", f"(L{API}/util/nullness/NonNullSupplier;)L{BLOCK_BUILDER};"),
            ("INVOKEVIRTUAL", BUILDER, "model", f"(L{API}/util/nullness/NonNullBiConsumer;)L{BUILDER};"),
            ("INVOKEVIRTUAL", BLOCK_BUILDER, "loot", f"(L{API}/util/nullness/NonNullBiConsumer;)L{BLOCK_BUILDER};"),
        }
        presentation.add(("INVOKEVIRTUAL", BLOCK_BUILDER, "onRegisterAfter",
                          f"(Lnet/minecraft/resources/ResourceKey;L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;"))
        # javac emits this canonical null-check before a bound supplier; it
        # consumes only the duplicated capture, never the underlying builder.
        null_check = [("DUP",),("INVOKESTATIC","java/util/Objects","requireNonNull",
                               "(Ljava/lang/Object;)Ljava/lang/Object;"),("POP",)]
        capture_checks = {i for j in range(1,len(segments)-3) if segments[j:j+3] == null_check
                          and segments[j-1][0] == "GETSTATIC" and segments[j+3][:2] == ("LAMBDA","get")
                          for i in range(j,j+3)}
        segments = [t for j,t in enumerate(segments) if j not in capture_checks]
        lang = ("INVOKEVIRTUAL", BLOCK_BUILDER, "lang", f"(Ljava/lang/String;)L{BLOCK_BUILDER};")
        # The compact class reader hides arbitrary localized text. It is not a
        # literal block ID or a stress argument; admit it only as the lang argument.
        segments = [("STRING", "") if t == ("TEXT",) and segments[j+1:j+2] == [lang] else t
                    for j,t in enumerate(segments)]
        if any(t == block or t[0] not in {"INVOKEVIRTUAL", "INVOKESTATIC", "CHECKCAST", "LAMBDA", "INT", "DOUBLE",
                                            "DUP", "GETSTATIC", "ARRAY", "GETFIELD", "AASTORE", "NEW", "INVOKESPECIAL",
                                            "STRING", "ACONST_NULL"} for t in segments):
            raise ValueError("review non-linear block registration: " + name)
        # Additional unrelated suppliers inside a builder are common (tags, models,
        # item properties). A foreign builder or fresh builder returned by a helper
        # is not authority for the block that eventually reaches register().
        builder_types = {f"L{t};" for t in (BLOCK_BUILDER, BUILDER, API + "/builders/Builder")}
        for t in segments:
            if (t[0] == "NEW" and "L" + t[1] + ";" in builder_types
                    or len(t) == 4 and t[0] in ("GETFIELD", "GETSTATIC") and t[3] in builder_types
                    or len(t) == 4 and t[0].startswith("INVOKE") and t[3].partition(")")[2] in builder_types
                    and t not in presentation
                    and not (t[0] == "INVOKEVIRTUAL" and t[1] in (BLOCK_BUILDER, BUILDER)
                             and t[2] in ("transform","item","addLayer","blockstate","initialProperties",
                                          "onRegister","properties","simpleItem","tag"))):
                raise ValueError("review foreign block builder: " + name)
        rows[name] = (factory, segments)
    if rows.keys() != set(requested):
        raise ValueError("missing block registrations: " + ", ".join(sorted(set(requested)-rows.keys())))
    return rows


def block_tag_transform(methods, factory):
    """A returned operator that adds only literal block tags to its incoming builder."""
    builder = f"L{BLOCK_BUILDER};"
    body = methods.get(factory[1:], [])
    if (len(body) != 3 or body[0] != ("STATIC",) or body[-1] != ("ARETURN",)
            or body[1][:2] != ("LAMBDA", "apply") or body[1][3] != "STATIC"
            or body[1][-1] != f"({builder}){builder}"):
        return False
    applied = methods.get(body[1][4:], [])
    if applied[:2] != [("STATIC",), ("LOAD", "0")] or applied[-1:] != [("ARETURN",)]:
        return False
    tags = applied[2:-1]
    while len(tags) >= 7:
        if (tags[:4] != [("INT", "1"), ("ARRAY", TAG[1:-1]), ("DUP",), ("INT", "0")]
                or tags[4][:2] != ("GETSTATIC", "net/minecraft/tags/BlockTags") or tags[4][-1] != TAG
                or tags[5:7] != [("AASTORE",), ("INVOKEVIRTUAL", BLOCK_BUILDER, "tag", f"([{TAG}){builder}")]):
            return False
        tags = tags[7:]
    return not tags


def item_model_transform(methods, factory):
    """Confirm a data-model callback cannot replace the item builder's parent block."""
    function = f"L{API}/util/nullness/NonNullFunction;"
    consumer = f"L{API}/util/nullness/NonNullBiConsumer;"
    maker = methods.get(factory[1:], [])
    if (len(maker) != 3 or maker[0] != ("STATIC",) or maker[-1] != ("ARETURN",)
            or maker[1][:4] != ("LAMBDA", "apply", f"(){function}", "STATIC")):
        return False
    callback = methods.get(maker[1][4:], [])
    return (len(callback) == 6 and callback[:2] == [("STATIC",), ("LOAD", "0")]
            and callback[2][:3] == ("LAMBDA", "accept", f"(){consumer}")
            and callback[3:] == [
                ("INVOKEVIRTUAL", BUILDER, "model", f"({consumer})L{BUILDER};"),
                ("INVOKEVIRTUAL", BUILDER, "build", "()Ljava/lang/Object;"),
                ("ARETURN",),
            ])


def tag_item_transform(methods, factory):
    """Prove the exact map->tags->child item chain; the tracked parent never changes."""
    owner = "com/simibubi/create/foundation/data/TagGen"
    pair = "com/simibubi/create/foundation/data/recipe/CommonMetal$ItemLikeTag"
    mapper = "Ljava/util/Map;"
    fn = f"L{API}/util/nullness/NonNullFunction;"
    desc = f"({mapper}){fn}"
    direct = ("INVOKESTATIC", owner, "tagBlockAndItem", desc)
    get = methods.get(factory[1:], [])
    if factory != direct:
        if factory != ("INVOKESTATIC", owner, "tagBlockAndItem", f"(L{pair};){fn}") or get != [
                ("STATIC",), ("LOAD", "0"), ("INVOKEVIRTUAL", pair, "blocks", f"(){TAG}"),
                ("LOAD", "0"), ("INVOKEVIRTUAL", pair, "items", f"(){TAG}"),
                ("INVOKESTATIC", "java/util/Map", "of", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/util/Map;"),
                direct, ("ARETURN",),
        ]:
            return False
        get = methods.get(direct[1:], [])
    if (len(get) != 4 or get[:2] != [("STATIC",), ("LOAD", "0")] or get[-1] != ("ARETURN",)
            or get[2][:5] != ("LAMBDA", "apply", desc, "STATIC", owner)
            or get[2][-1] != f"({mapper}L{BLOCK_BUILDER};)L{BUILDER};"):
        return False

    def iteration(collection, java_type, local, tag_local, builder_local, builder, loop, done):
        return [
            ("LOAD", "0"), ("INVOKEINTERFACE", "java/util/Map", collection, f"()L{java_type};"),
            ("INVOKEINTERFACE", java_type, "iterator", "()Ljava/util/Iterator;"),
            ("STORE", local), ("LOAD", local),
            ("INVOKEINTERFACE", "java/util/Iterator", "hasNext", "()Z"), ("IFEQ", done),
            ("LOAD", local), ("INVOKEINTERFACE", "java/util/Iterator", "next", "()Ljava/lang/Object;"),
            ("CHECKCAST", TAG[1:-1]), ("STORE", tag_local), ("LOAD", builder_local),
            ("INT", "1"), ("ARRAY", TAG[1:-1]), ("DUP",), ("INT", "0"), ("LOAD", tag_local), ("AASTORE",),
            ("INVOKEVIRTUAL", builder, "tag", f"([{TAG})L{builder};"), ("POP",), ("GOTO", loop),
        ]

    return methods.get(get[2][4:], []) == [
        ("STATIC",), *iteration("keySet", "java/util/Set", "2", "3", "1", BLOCK_BUILDER, "4", "21"),
        ("LOAD", "1"), ("INVOKEVIRTUAL", BLOCK_BUILDER, "item", f"()L{BUILDER};"), ("STORE", "2"),
        *iteration("values", "java/util/Collection", "3", "4", "2", BUILDER, "28", "45"),
        ("LOAD", "2"), ("ARETURN",),
    ]


def plain_terrain_registrations(methods, owners, namespaces, *, decorations=None):
    """Discover direct Registrate block classes independent of item class or artwork."""
    from collections import Counter
    from port_blocks import BASE, BLOCK, SETTINGS

    constructors = {BLOCK, BASE + "GrassBlock"}
    allowed, roots, records = set(namespaces), {}, []
    fn = f"()L{API}/util/nullness/NonNullFunction;"
    ctor = f"(L{SETTINGS};)V"
    for owner in sorted(owners):
        code = methods.get((owner, "<clinit>", "()V"), [])
        for i, op in enumerate(code):
            if (op != BLOCK_FACTORY or i < 3 or code[i-2][0] != "STRING" or len(code[i-2]) != 2
                    or not re.fullmatch(r"[a-z][a-z0-9_]*", code[i-2][1])):
                continue
            holder, (_, name), factory = code[i-3:i]
            if holder[:1] != ("GETSTATIC",) or holder[-1] != f"L{REGISTRATE};":
                continue
            if holder not in roots:
                try:
                    roots[holder] = registered_namespace(methods, holder)
                except ValueError:
                    roots[holder] = None
            if (namespace := roots[holder]) in allowed:
                records.append((namespace, name, owner, factory))
    ids = Counter((namespace, name) for namespace, name, _, _ in records)
    for namespace, name, owner, factory in records:
        if (ids[namespace, name] != 1 or factory[:4] != ("LAMBDA", "apply", fn, "CONSTRUCTOR")
                or factory[-2:] != ("<init>", ctor) or factory[4] not in constructors):
            continue
        try:
            proven, steps = registered_block_chains(methods, owner, [name], namespace=namespace)[name]
            if proven != factory:
                continue
            source = decorations or methods
            for i, op in enumerate(steps):
                if op[:1] == ("INVOKEVIRTUAL",) and op[1] in (BLOCK_BUILDER, BUILDER):
                    if op[2] in {"onRegister", "onRegisterAfter"}:
                        break
                    if op[2] == "transform":
                        prev = steps[i-1] if i else ()
                        if prev[:1] != ("INVOKESTATIC",):
                            break
                        if op[1] == BLOCK_BUILDER:
                            if not (block_tag_transform(source, prev) or tag_item_transform(source, prev)):
                                break
                        elif not item_model_transform(source, prev):
                            break
            else:
                yield f"{namespace}:{name}"
        except ValueError:
            # An unproved namespace or a foreign replacement builder is not terrain.
            continue


def helper_chain(methods, key, helpers, seen=()):
    """Follow a returned typed builder operator, preserving its one incoming BlockBuilder.

    The builder is neither duplicated, replaced nor conditionally applied. Constructor
    state/model decoration can vary before it is loaded; no jump can skip its use.
    """
    block = f"L{BLOCK_BUILDER};"
    code = methods.get(key, [])
    if (key in seen or len(seen) >= 6 or not code or code[0] != ("STATIC",)
            or code[-1] != ("ARETURN",)):
        raise ValueError("review kinetic helper return: " + key[1])
    if key[2].endswith(f")L{API}/util/nullness/NonNullUnaryOperator;"):
        callback = code[-2]
        if (not all(t[0] == "LOAD" for t in code[1:-2])
                or callback[:2] != ("LAMBDA", "apply") or callback[3:5] != ("STATIC", key[0])
                or not callback[-1].endswith(f"{block}){block}")):
            raise ValueError("review returned kinetic operator: " + key[1])
        return helper_chain(methods, callback[4:], helpers, seen + (key,))

    # These reviewed block-builder helpers take references and single-slot primitive
    # captures only. Do not mistake the second JVM local of a wide value for a builder.
    args, _, returned = key[2][1:].partition(")")
    args = re.findall(r"\[*L[^;]+;|\[*[BCDFIJSZ]", args)
    if returned != block or args.count(block) != 1 or "D" in args or "J" in args:
        raise ValueError("review projected kinetic receiver: " + key[1])
    receiver = ("LOAD", str(args.index(block)))
    if code.count(receiver) != 1:
        raise ValueError("review aliased kinetic receiver: " + key[1])
    seed = code.index(receiver)
    # Java instruction offsets in this compact stream omit the STATIC marker.
    for i,t in enumerate(code[1:seed],1):
        if ((t[0] in ("IFEQ", "GOTO") and i <= int(t[1])+1 <= seed)
                or t[0] in ("LOAD","STORE","STRING","TEXT","CONCAT")
                or t == ("INVOKEVIRTUAL","java/lang/String","equals","(Ljava/lang/Object;)Z")):
            continue
        raise ValueError("review conditional kinetic receiver: " + key[1])

    chain, data = [], f"{CREATE.rsplit('/',1)[0]}/foundation/data/"
    for i,t in enumerate(code[seed+1:-1],seed+1):
        if t[0] in ("LOAD","LAMBDA","INT","STRING","DOUBLE","CONCAT","AASTORE","ARRAY"):
            chain.append(t)
            continue
        if t[0] == "DUP" and i and code[i-1][0] in ("ARRAY","AASTORE","NEW"):
            continue
        if t[0] == "NEW" and t[1].endswith("Generator") and t[1].startswith("com/simibubi/create/"):
            continue
        if t[0] == "INVOKESPECIAL" and t[2] == "<init>" and t[1].endswith("Generator"):
            continue
        if t == ("CHECKCAST", BLOCK_BUILDER) and code[i-1][:2] in (
                ("INVOKEVIRTUAL",BLOCK_BUILDER), ("INVOKEVIRTUAL",BUILDER)):
            continue
        if t[0] == "INVOKEVIRTUAL" and (
                t[1] == BLOCK_BUILDER and t[2] in ("initialProperties","properties","blockstate","loot",
                                                     "addLayer","transform","onRegister","item")
                or t[1] == BUILDER and t[2] in ("transform","model","build")
                or t[2:] == ("getSerializedName","()Ljava/lang/String;")):
            chain.append(t)
            continue
        if t[0] == "INVOKESTATIC":
            if t[1] in helpers and t[3].startswith("("+block) and t[3].endswith(")"+block):
                chain.extend(helper_chain(methods,t[1:],helpers,seen+(key,)))
                continue
            if (t[1] == STRESS_SETTINGS or (t[1],t[2]) in {
                    (data+"TagGen","pickaxeOnly"),(data+"ModelGen","customItemModel"),
                    (data+"AssetLookup","customBlockItemModel"),(REGISTRATE,"connectedTextures"),
                    (REGISTRATE,"casingConnectivity")}):
                chain.append(t)
                continue
        raise ValueError("review non-fluent kinetic helper: " + key[1])
    return chain


def verified_helpers(policy):
    helpers = policy.get("helpers",{})
    if (not isinstance(helpers,dict) or len(helpers)>16
            or any(not isinstance(h,str) or not re.fullmatch(r"[A-Za-z0-9_$/]+",h) or not isinstance(names,list)
                   or not 1 <= len(names) <= 32 or any(not isinstance(n,str) or not n.isidentifier() for n in names)
                   or len(names)!=len(set(names)) for h,names in helpers.items())):
        raise ValueError("invalid builder helper owners")
    return helpers


def expand_builder_helpers(methods, steps, helpers):
    """Inline the operator and its single application, not an extra outer transform."""
    if not helpers:
        return steps
    out, i = [], 0
    while i < len(steps):
        t = steps[i]
        if t[:1] == ("INVOKESTATIC",) and t[2] in helpers.get(t[1], ()) and steps[i+1:i+2] == [BLOCK_TRANSFORM]:
            out.extend(helper_chain(methods, t[1:], helpers))
            i += 2
        else:
            out.append(t)
            i += 1
    return out


def stress_rows(methods, policy):
    """Read direct Registrate block builders, not constants elsewhere in a registry class."""
    owner, dialect = policy["owner"], policy["source"]
    if dialect not in ("create_settings", "registered_constants", "registered_settings"):
        raise ValueError("unknown kinetic provider")
    hook = ("INVOKEVIRTUAL", BLOCK_BUILDER, "onRegister", f"(L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;")
    rows = {}
    for name, (factory, segments) in registered_block_chains(methods, owner, policy["blocks"], namespace=policy.get("namespace")).items():
        found = []
        literal_owner = STRESS_SETTINGS if dialect == "create_settings" else owner
        segments = expand_builder_helpers(methods, segments, policy.get("helpers",{}))
        for k, t in enumerate(segments):
            if dialect == "registered_settings":
                if k and t == hook and factory[3] == "CONSTRUCTOR":
                    binding = stress_callback(methods, owner, segments[k-1], factory[4])
                    if binding:
                        found.append(binding)
                continue
            if t[:2] == ("INVOKESTATIC", literal_owner) and t[2] in ("setImpact", "setCapacity", "setNoImpact"):
                zero = t[2] == "setNoImpact"
                if (segments[k+1:k+2] != [BLOCK_TRANSFORM] or t[3] !=
                        f"({'' if zero else 'D'})L{API}/util/nullness/NonNullUnaryOperator;"
                        or (not zero and (not k or segments[k-1][0] != "DOUBLE"))):
                    raise ValueError("review computed kinetic transform: " + name)
                if zero and dialect != "create_settings":
                    raise ValueError("unknown zero impact provider")
                value = 0.0 if zero else float(segments[k-1][1])
                if not 0 <= value <= 2**24:
                    raise ValueError("out of range kinetic literal")
                found.append(("capacity" if t[2] == "setCapacity" else "impact", value))
        if not found or len(set(found)) != 1:
            raise ValueError("missing or ambiguous kinetic binding: " + name)
        rows[name] = found[0]
    return rows


def stress_index(out, rows, dialect, namespace):
    """The port selects its own namespace. Match the placed local registry path,
    not its shared block-entity class, presentation carrier, or geometry.
    """
    settings = dialect == "registered_settings"
    out.extend(["", "pub(crate) fn impact(path: &str" +
                (", settings: &crate::config::Settings" if settings else "") + ") -> f32 {",
                f'    match path.strip_prefix("{namespace}:").unwrap_or(path) {{'])
    for name, (role, _) in sorted(rows.items()):
        if role != "impact":
            continue
        symbol = name + "_impact"
        term = symbol + "(settings)" if settings else symbol.upper()
        if dialect == "create_settings":
            term += ".value()"
        out.append(f'        "{name}" => {term},')
    out.extend(["        _ => 0.0,", "    }", "}"])


# Fold only reversible, state-local shaft queries. No world lookup, placement,
# tick, speed modifier or drive provider is inferred from a shaft rule.
_KBASE = "com/simibubi/create/content/kinetics/base/"
_PROPS = "net/minecraft/world/level/block/state/properties/"
_STATE = "net/minecraft/world/level/block/state/BlockState"
_DIR = "net/minecraft/core/Direction"
_AXIS = _DIR + "$Axis"
_AXIS_DESC = f"(L{_STATE};)L{_AXIS};"
_FACE_DESC = f"(Lnet/minecraft/world/level/LevelReader;Lnet/minecraft/core/BlockPos;L{_STATE};L{_DIR};)Z"
_GET_AXIS = ("INVOKEVIRTUAL", _DIR, "getAxis", f"()L{_AXIS};")
_GET_VALUE = ("INVOKEVIRTUAL", _STATE, "getValue", f"(L{_PROPS}Property;)Ljava/lang/Comparable;")
_PROP_BASES = {"FACING": ("DirectionalKineticBlock", "DirectionProperty", "DirectionProperty"),
               "HORIZONTAL_FACING": ("HorizontalKineticBlock", "Property", "DirectionProperty"),
               "AXIS": ("RotatedPillarKineticBlock", "EnumProperty", "EnumProperty")}


def kinetic_factory(methods, factory):
    """Use the allocated block, not a factory's declared (possibly wider) result."""
    kind, owner, name, sig = factory[3:]
    props = "Lnet/minecraft/world/level/block/state/BlockBehaviour$Properties;"
    if kind == "CONSTRUCTOR" and name == "<init>" and sig == f"({props})V":
        return owner
    if kind != "STATIC":
        raise ValueError("unsupported stationary block factory")
    body = methods.get((owner,name,sig), [])
    if (len(body) < 6 or body[0] != ("STATIC",) or body[1][:1] != ("NEW",)
            or body[2] != ("DUP",) or body[-1] != ("ARETURN",)):
        raise ValueError("review stationary factory allocation")
    block = body[1][1]
    ctor = body[-2]
    if (sig != f"({props})L{block};" or ctor[:3] != ("INVOKESPECIAL",block,"<init>")
            or not ctor[3].startswith("(") or not ctor[3].endswith(")V")):
        raise ValueError("stationary factory returned a different constructor")
    # A verified JVM class can pass a concrete variant as its declared interface.
    # No opaque operation, control flow, or reassignment of the actual return object.
    args = re.findall(r"L[^;]+;|[IZ]",ctor[3][1:-2])
    if args.count(props) != 1 or len(args)>9 or ctor[3] != "("+"".join(args)+")V":
        raise ValueError("unsupported stationary factory parameters")
    seq = iter(body[3:-2])
    for typ in args:
        op = next(seq, ())
        if typ == props:
            if op != ("LOAD","0"): raise ValueError("changed stationary factory properties")
            continue
        if typ == "Z" and op in (("INT","0"),("INT","1")): continue
        if typ == "I" and op[:1] == ("INT",): continue
        if typ.startswith("L") and op[:1] == ("GETSTATIC",) and op[3] == typ: continue
        if (typ.startswith("L") and op[:1] == ("NEW",) and next(seq,()) == ("DUP",)
                and next(seq,()) == ("INVOKESPECIAL",op[1],"<init>","()V")): continue
        raise ValueError("unsupported stationary factory argument")
    if next(seq, None) is not None:
        raise ValueError("unsupported stationary factory side effect")
    return block


def shaft_profile(methods, cls):
    axis = methods.get((cls,"getRotationAxis",_AXIS_DESC), [])
    if len(axis) not in (6,7) or axis[:2] != [("INSTANCE",),("LOAD","1")] or axis[2][:2] != ("GETSTATIC",cls):
        raise ValueError("review rotation axis in " + cls)
    field = axis[2]
    prop = field[2]
    if prop not in _PROP_BASES:
        raise ValueError("unsupported kinetic state property")
    base, alias_type, state_type = _PROP_BASES[prop]
    base = _KBASE + base
    alias_type, state_type = (f"L{_PROPS}{t};" for t in (alias_type,state_type))
    # Inherited field resolution is exact. A subclass shadow, including a mutable
    # one, is distinct even if its field key has the same spelling.
    if (field[3] != alias_type or methods.get((cls,"<type>",base)) is None
            or any(t[1:] == (prop,alias_type) for t in methods.get((cls,"<fields>","-"),[]))
            or any(t[1:] == (prop,alias_type) for t in methods.get((cls,"<mutable-properties>","-"),[]))
            or ("STATIC",prop,alias_type) not in methods.get((base,"<fields>","-"),[])
            or methods.get((base,"<clinit>","()V")) != [("STATIC",),
                    ("GETSTATIC",_PROPS+"BlockStateProperties",prop,state_type),("PUTSTATIC",base,prop,alias_type),("RETURN",)]):
        raise ValueError("unresolved stationary property owner: " + cls)
    at = [field,_GET_VALUE]
    axis_state = prop == "AXIS"
    receiver = [("CHECKCAST",_AXIS)] if axis_state else [("CHECKCAST",_DIR),_GET_AXIS]
    if axis[2:] != at + receiver + [("ARETURN",)]:
        raise ValueError("unsupported stationary axis computation")
    towards = methods.get((cls,"hasShaftTowards",_FACE_DESC), [])
    if not towards or towards[0] != ("INSTANCE",):
        raise ValueError("missing stationary face predicate: " + cls)
    # Accept only an exact bool returned by a reference equality, including both
    # branch destinations. Check the operand identities, not an opcode substring.
    mid = towards[1:-5]
    if towards[-5:] != [("IF_ACMPNE",str(len(mid)+3)),("INT","1"),("GOTO",str(len(mid)+4)),("INT","0"),("IRETURN",)]:
        raise ValueError("unsupported stationary face branch: " + cls)
    state, side = [("LOAD","3"),*at], [("LOAD","4")]
    opposite = [("CHECKCAST",_DIR),("INVOKEVIRTUAL",_DIR,"getOpposite",f"()L{_DIR};")]
    if not axis_state and mid == side + state: style = "front"
    elif not axis_state and mid == side + state + opposite: style = "back"
    elif mid in (side + [_GET_AXIS] + state + ([] if axis_state else receiver),
                 side + [_GET_AXIS,("LOAD","0"),("LOAD","3"),("INVOKEVIRTUAL",cls,"getRotationAxis",_AXIS_DESC)]): style = "axial"
    else: raise ValueError("world-dependent or unrecognized stationary shaft: " + cls)
    axes = (0,1,2) if axis_state else (1,1,2,2,0,0)
    return prop, tuple((a, (48,3,12)[a] if style == "axial" else 1 << (i ^ int(style == "back")))
                       for i,a in enumerate(axes))


def shaft_index(out, methods, policy):
    chains = registered_block_chains(methods,policy["owner"],policy["shafts"],namespace=policy["namespace"])
    collapse = policy.get("horizontal_axis", [])
    if (not isinstance(collapse, list) or any(not isinstance(n,str) or n not in chains for n in collapse)
            or len(collapse) != len(set(collapse))):
        raise ValueError("unknown axis-only native block")
    for name,(factory,_) in sorted(chains.items()):
        prop, rows = shaft_profile(methods,kinetic_factory(methods,factory))
        if prop == "HORIZONTAL_FACING":
            # Indices 0–1 are not representable on a horizontal block state.
            rows = ((1,0),(1,0),*rows[2:])
        if name in collapse:
            if prop != "HORIZONTAL_FACING" or rows[2] != rows[3] or rows[4] != rows[5]:
                raise ValueError("native horizontal axis loses directional shaft identity")
            prop, rows = "horizontal axis", (rows[4],(1,0),rows[2])
        payload = ", ".join(f"({axis}, {mask})" for axis,mask in rows)
        decl = f"pub(crate) const {name.upper()}_SHAFT: [(u8, u8); {len(rows)}] ="
        value = f"[{payload}];"
        out.extend(["", f"/// Released {prop} state -> (rotation axis, stationary shaft face bits)."])
        out.extend([f"{decl} {value}"] if len(decl)+1+len(value) <= 100 else [decl, "    "+value])


_PLACE_CTX = "net/minecraft/world/item/context/BlockPlaceContext"
_PLACE_PLAYER = "net/minecraft/world/entity/player/Player"
_PLACE = f"(L{_PLACE_CTX};)L{_STATE};"
_PREF = f"(L{_PLACE_CTX};)L{_DIR};"
_OWN = _KBASE + "DirectionalKineticBlock"
_HORIZ = _KBASE + "HorizontalKineticBlock"


def placement_words(body, cls, base, prop):
    """Normalize reviewed calls by full JVM identity, keeping branch destinations and local slots."""
    preference = "getPreferredHorizontalFacing" if prop == "HORIZONTAL_FACING" else "getPreferredFacing"
    names = {
        ("INVOKEVIRTUAL", cls, preference, _PREF): "preferred",
        ("INVOKESPECIAL", base, preference, _PREF): "base_preferred",
        ("INVOKESPECIAL", base, "getStateForPlacement", _PLACE): "base_place",
        ("INVOKEVIRTUAL", cls, "defaultBlockState", f"()L{_STATE};"): "default",
        ("GETSTATIC", cls, prop, f"L{_PROPS}{'Property' if prop == 'HORIZONTAL_FACING' else 'DirectionProperty'};"): "property",
        ("INVOKEVIRTUAL", _STATE, "setValue", f"(L{_PROPS}Property;Ljava/lang/Comparable;)Ljava/lang/Object;"): "set",
        ("CHECKCAST", _STATE): "state",
        ("INVOKEVIRTUAL", _PLACE_CTX, "getPlayer", f"()L{_PLACE_PLAYER};"): "player",
        ("INVOKEVIRTUAL", _PLACE_PLAYER, "isShiftKeyDown", "()Z"): "sneaking",
        ("INVOKEVIRTUAL", _PLACE_CTX, "getNearestLookingDirection", f"()L{_DIR};"): "look",
        ("INVOKEVIRTUAL", _PLACE_CTX, "getHorizontalDirection", f"()L{_DIR};"): "horizontal",
        ("INVOKEVIRTUAL", _DIR, "getOpposite", f"()L{_DIR};"): "opposite",
    }
    return " ".join(names.get(op, ":".join(op)) for op in body)


_PLACE_BASE = ("INSTANCE LOAD:0 LOAD:1 preferred STORE:2 LOAD:2 IFNULL:13 "
               "LOAD:1 player IFNULL:33 LOAD:1 player sneaking IFEQ:33 LOAD:1 look STORE:3 "
               "LOAD:0 default property LOAD:1 player IFNULL:28 LOAD:1 player sneaking IFEQ:28 "
               "LOAD:3 GOTO:30 LOAD:3 opposite set state ARETURN "
               "LOAD:0 default property LOAD:2 opposite set state ARETURN")
_PLACE_DELEGATE = ("INSTANCE LOAD:0 LOAD:1 preferred STORE:2 LOAD:1 player IFNULL:11 "
                   "LOAD:1 player sneaking IFNE:13 LOAD:2 IFNONNULL:17 LOAD:0 LOAD:1 base_place "
                   "ARETURN LOAD:0 default property LOAD:2 set state ARETURN")
_PLACE_HORIZONTAL = ("INSTANCE LOAD:0 LOAD:1 preferred STORE:2 LOAD:2 IFNULL:14 "
                     "LOAD:0 default property LOAD:2 opposite set state ARETURN "
                     "LOAD:0 default property LOAD:1 horizontal opposite set state ARETURN")
_INVERT_PREF = ("INSTANCE LOAD:0 LOAD:1 base_preferred STORE:2 LOAD:2 IFNONNULL:8 "
                "ACONST_NULL GOTO:10 LOAD:2 opposite ARETURN")


def preferred_source(methods, base, name, field):
    """Dispatch the trusted Create neighbor query, not a mod's unrelated method of the same name."""
    body = methods.get((base, name, _PREF), [])
    context = [("LOAD","1"), ("INVOKEVIRTUAL",_PLACE_CTX,"getLevel","()Lnet/minecraft/world/level/Level;"),
               ("LOAD","1"), ("INVOKEVIRTUAL",_PLACE_CTX,"getClickedPos","()Lnet/minecraft/core/BlockPos;"),
               ("LOAD","6"), ("INVOKEVIRTUAL","net/minecraft/core/BlockPos","relative",
                              f"(L{_DIR};)Lnet/minecraft/core/BlockPos;")]
    rotate = _KBASE + "IRotate"
    block = ("INVOKEVIRTUAL",_STATE,"getBlock","()Lnet/minecraft/world/level/block/Block;")
    expected = [
        ("INSTANCE",),("ACONST_NULL",),("STORE","2"),
        ("GETSTATIC","net/createmod/catnip/data/Iterate",field,f"[L{_DIR};"),
        ("STORE","3"),("LOAD","3"),("ARRAYLENGTH",),("STORE","4"),("INT","0"),("STORE","5"),
        ("LOAD","5"),("LOAD","4"),("IF_ICMPGE","56"),("LOAD","3"),("LOAD","5"),("AALOAD",),("STORE","6"),
        *context,("INVOKEVIRTUAL","net/minecraft/world/level/Level","getBlockState",f"(Lnet/minecraft/core/BlockPos;)L{_STATE};"),
        ("STORE","7"),("LOAD","7"),block,("INSTANCEOF",rotate),("IFEQ","54"),
        ("LOAD","7"),block,("CHECKCAST",rotate),*context,("LOAD","7"),("LOAD","6"),
        ("INVOKEVIRTUAL",_DIR,"getOpposite",f"()L{_DIR};"),("INVOKEINTERFACE",rotate,"hasShaftTowards",_FACE_DESC),
        ("IFEQ","54"),("LOAD","2"),("IFNULL","52"),("LOAD","2"),_GET_AXIS,
        ("LOAD","6"),_GET_AXIS,("IF_ACMPEQ","52"),("ACONST_NULL",),("STORE","2"),("GOTO","56"),
        ("LOAD","6"),("STORE","2"),("INC","5","1"),("GOTO","9"),("LOAD","2"),("ARETURN",),
    ]
    if body != expected:
        raise ValueError("unrecognized kinetic neighbor query: " + base)


def placement_profile(methods, cls):
    for base,prop,pref,order in (
            (_OWN,"FACING","getPreferredFacing","directions"),
            (_HORIZ,"HORIZONTAL_FACING","getPreferredHorizontalFacing","horizontalDirections")):
        if methods.get((cls,"<type>",base)) is None:
            continue
        preferred_source(methods,base,pref,order)
        typ = f"L{_PROPS}{'DirectionProperty' if prop == 'FACING' else 'Property'};"
        if (any(t[1:] == (prop,typ) for field in ("<fields>","<mutable-properties>")
                for t in methods.get((cls,field,"-"),[]))
                or ("STATIC",prop,typ) not in methods.get((base,"<fields>","-"),[])
                or methods.get((base,"<clinit>","()V")) != [("STATIC",),
                    ("GETSTATIC",_PROPS+"BlockStateProperties",prop,f"L{_PROPS}DirectionProperty;"),
                    ("PUTSTATIC",base,prop,typ),("RETURN",)]):
            raise ValueError("shadowed placement state: " + cls)
        own = placement_words(methods.get((cls,"getStateForPlacement",_PLACE),[]),cls,base,prop)
        override = placement_words(methods.get((cls,pref,_PREF),[]),cls,base,prop)
        if prop == "HORIZONTAL_FACING" and own == _PLACE_HORIZONTAL and not override:
            return "HorizontalAway"
        if prop == "FACING" and placement_words(methods.get((base,"getStateForPlacement",_PLACE),[]),base,base,prop) == _PLACE_BASE:
            if (own == _PLACE_DELEGATE and not override) or (not own and override == _INVERT_PREF):
                # The inherited base inverts a preferred side. The thin subclass first
                # inverts the same side, yielding the same facing as the explicit delegate.
                return "Toward"
            if not own and not override:
                return "Away"
        break
    raise ValueError("unsupported kinetic placement override: " + cls)


def placement_order(jar, member, outer=None):
    """Both the enumerated face order and its upstream library are part of placement."""
    from port_items import nested_methods
    owner = "net/createmod/catnip/data/Iterate"
    methods = nested_methods(jar, member, owner, outer=outer)
    result = f"[L{_DIR};"
    initial = methods.get((owner,"<clinit>","()V"),[])
    for field,source,method in [("directions",_DIR,"values"),("horizontalDirections",owner,"getHorizontals")]:
        writes = [i for i,x in enumerate(initial) if x == ("PUTSTATIC",owner,field,result)]
        if len(writes) != 1 or not writes[0] or initial[writes[0]-1] != ("INVOKESTATIC",source,method,"()"+result):
            raise ValueError("unrecognized kinetic direction order: " + field)
    if methods.get((owner,"getHorizontals","()"+result)) != [
            ("STATIC",),("INT","4"),("ARRAY",_DIR),("STORE","0"),("INT","0"),("STORE","1"),
            ("LOAD","1"),("INT","4"),("IF_ICMPGE","15"),("LOAD","0"),("LOAD","1"),("LOAD","1"),
            ("INVOKESTATIC",_DIR,"from2DDataValue",f"(I)L{_DIR};"),("AASTORE",),("INC","1","1"),
            ("GOTO","5"),("LOAD","0"),("ARETURN",)]:
        raise ValueError("unrecognized horizontal direction order")


def placement_index(out, methods, policy):
    chains = registered_block_chains(methods,policy["owner"],policy["placement"],namespace=policy["namespace"])
    out.extend(["", "use moddedmc_api::services::create_kinetics::FacingPlacement;", ""])
    for name,(factory,_) in sorted(chains.items()):
        variant = placement_profile(methods,kinetic_factory(methods,factory))
        decl = f"pub(crate) const {name.upper()}_PLACEMENT: FacingPlacement ="
        value = f"FacingPlacement::{variant};"
        out.extend([f"{decl} {value}"] if len(decl)+1+len(value) <= 100 else [decl,"    "+value])


def stress_module(jar, policy, expected):
    import zipfile
    from port_jar import Release
    if (not isinstance(policy, dict) or set(policy)-{"helpers","fields","shafts","horizontal_axis","dependency","placement","direction_order"} != {"owner","source","blocks","namespace"}
            or not isinstance(policy["namespace"],str) or not re.fullmatch(r"[a-z0-9_]+",policy["namespace"])
            or not isinstance(policy["owner"],str) or not re.fullmatch(r"[A-Za-z0-9_$/]+",policy["owner"])):
        raise ValueError("invalid reviewed kinetic registration policy")
    verified_helpers(policy)
    if ("placement" in policy) != ("direction_order" in policy):
        raise ValueError("placement needs the released direction-order provider")
    if "shafts" not in policy and ("horizontal_axis" in policy or "dependency" in policy):
        raise ValueError("unused stationary shaft policy")
    release = Release(jar,normalize=False)
    if release.sha256 != expected:
        raise ValueError("release changed while reading kinetic block registrations")
    with zipfile.ZipFile(jar) as archive:
        def mode(owner):
            # Only the trusted inherited neighbor queries need typed INSTANCEOF.
            return "--typed-tables" if "placement" in policy and owner in (_OWN,_HORIZ) else "--tables"
        methods = release_methods(release,archive,mode)
        if "dependency" in policy:
            dep = policy["dependency"]
            path, release_dep = material_dependency(jar,dep)
            if "placement" in policy:
                placement_order(path, policy["direction_order"], release_dep)
            with zipfile.ZipFile(path) as peer:
                methods = material_sources(release,methods,release_dep,release_methods(release_dep,peer,mode),dep["classes"])
                return stress_projection(methods,policy)
        if "placement" in policy:
            placement_order(jar, policy["direction_order"], release)
        return stress_projection(methods,policy)


def stress_projection(methods,policy):
    owner = policy["owner"]
    if policy["source"] in ("create_settings", "registered_constants"):
        setting = policy["source"] == "create_settings"
        source_owner = STRESS_SETTINGS if setting else owner
        for field in ("IMPACTS", "CAPACITIES"):
            verify_stress_transform(methods, source_owner, field, setting)
        if setting and (methods.get((source_owner, "getName", "()Ljava/lang/String;")) != [
                ("INSTANCE",), ("STRING", "stressValues.v2"), ("ARETURN",)]
                or methods.get((source_owner, "setNoImpact", f"()L{API}/util/nullness/NonNullUnaryOperator;")) != [
                    ("STATIC",), ("DOUBLE", "0.0"), ("INVOKESTATIC", source_owner, "setImpact",
                        f"(D)L{API}/util/nullness/NonNullUnaryOperator;"), ("ARETURN",)]):
            raise ValueError("review kinetic configuration identity")
    rows = stress_rows(methods, policy)
    if policy["source"] == "registered_settings":
        used = {f"{source[0]}.{source[1]}" for _, source in rows.values()}
        if not isinstance(policy.get("fields"), dict) or policy["fields"].keys() != used:
            raise ValueError("expected an exact native setting binding for every kinetic supplier")
    elif "fields" in policy:
        raise ValueError("literal kinetic registrations do not read add-on settings")
    out = ["// Generated by scripts/port_registrate.py from the released block registration chain."]
    for name, (role, source) in sorted(rows.items()):
        symbol = f"{name}_{role}".upper()
        if policy["source"] == "registered_settings":
            owner, field, divisor = source
            target = policy.get("fields",{}).get(f"{owner}.{field}")
            if not isinstance(target,str) or not re.fullmatch("[a-z][a-z0-9_]*",target):
                raise ValueError("unbound kinetic settings source: " + field)
            amount = f"settings.{target} as f32" + (f" / {divisor}" if divisor is not None else "")
            out.extend(["",f"pub(crate) fn {symbol.lower()}(settings: &crate::config::Settings) -> f32 {{", f"    {amount}", "}"])
        elif policy["source"] == "create_settings":
            out.extend(["", f"pub(crate) static {symbol}: crate::server_settings::StressValue =",
                        f'    crate::server_settings::StressValue::new("{role}", "{name}", {source});'])
        else:
            out.append(f"pub(crate) const {symbol}: f32 = {source};")
    stress_index(out, rows, policy["source"], policy["namespace"])
    if "shafts" in policy:
        shaft_index(out, methods, policy)
    if "placement" in policy:
        placement_index(out, methods, policy)
    return ("\n".join(out)+"\n").encode()


def presentation_association(methods, factory):
    """A builder transform whose only effect is registering a typed display source by block."""
    owner = CREATE.rsplit("/",1)[0] + "/api/behaviour/display/DisplaySource"
    entry = f"L{API}/util/entry/RegistryEntry;"
    op = f"L{API}/util/nullness/NonNullUnaryOperator;"
    after = ("INVOKEVIRTUAL", BLOCK_BUILDER, "onRegisterAfter",
             f"(Lnet/minecraft/resources/ResourceKey;L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;")
    if factory != ("INVOKESTATIC", owner, "displaySource", f"({entry}){op}"):
        return False
    make = methods.get(factory[1:], [])
    if (len(make)!=4 or make[:2]!=[("STATIC",),("LOAD","0")] or make[-1]!=("ARETURN",)
            or make[2][:5]!=("LAMBDA","apply",f"({entry}){op}","STATIC",owner)):
        return False
    apply = methods.get(make[2][4:], [])
    reg = CREATE.rsplit("/",1)[0]+"/api/registry/"
    if (len(apply)!=8 or apply[:4]!=[("STATIC",),("LOAD","1"),("GETSTATIC",reg+"CreateRegistries","DISPLAY_SOURCE","Lnet/minecraft/resources/ResourceKey;"),("LOAD","0")]
            or apply[4][:5]!=("LAMBDA","accept",f"({entry})L{API}/util/nullness/NonNullConsumer;","STATIC",owner)
            or apply[5:]!=[after,("CHECKCAST",BLOCK_BUILDER),("ARETURN",)]):
        return False
    return methods.get(apply[4][4:],[]) == [
        ("STATIC",),("GETSTATIC",owner,"BY_BLOCK",f"L{reg}SimpleRegistry$Multi;"),("LOAD","1"),("LOAD","0"),
        ("INVOKEVIRTUAL",f"{API}/util/entry/RegistryEntry","get","()Ljava/lang/Object;"),("CHECKCAST",owner),
        ("INVOKEINTERFACE",reg+"SimpleRegistry$Multi","add","(Ljava/lang/Object;Ljava/lang/Object;)V"),("RETURN",)]


def description_callback(methods, steps, i):
    """A terminal item-localization callback; do not ignore arbitrary post-registration mutations."""
    callback = steps[i-1] if i else ()
    if (i < 2 or steps[i-2] != ("GETSTATIC","net/minecraft/core/registries/Registries","ITEM","Lnet/minecraft/resources/ResourceKey;")
            or callback[:4] != ("LAMBDA","accept",f"()L{API}/util/nullness/NonNullConsumer;","STATIC")):
        return False
    body = methods.get(callback[4:], [])
    return (len(body)==5 and body[:2]==[("STATIC",),("LOAD","0")]
            and body[2][:1]==("GETSTATIC",) and body[2][-1]==BLOCK_ENTRY
            and body[3]==("INVOKESTATIC",CREATE.rsplit("/",1)[0]+"/foundation/item/ItemDescription","referKey",
                         "(Lnet/minecraft/world/level/ItemLike;Ljava/util/function/Supplier;)V")
            and body[-1]==("RETURN",))


def material_rows(methods, owner, requested, namespace=None, helpers=None):
    """Project a proved Registrate donor + ordered modifiers, never its collision or mining tags."""
    import port_blocks as blocks
    settings, block = blocks.SETTINGS, blocks.BLOCK
    props = f"L{settings};"
    ctor = "(" + props + ")V"
    operator = f"L{API}/util/nullness/NonNullUnaryOperator;"
    supplier = f"L{API}/util/nullness/NonNullSupplier;"
    builder = f"L{BLOCK_BUILDER};"
    sub = ("INVOKESTATIC", settings, "ofFullCopy", f"(L{blocks.BEHAVIOUR};){props}")

    def forwarded(factory):
        supplied = 1
        if factory[3] == "CONSTRUCTOR" and factory[-2:] == ("<init>", ctor):
            key = factory[4:]
        elif factory[3] == "STATIC":
            # Factory flags may select a variant, but the material itself must reach
            # the new object's constructor unmodified and occur at exactly one argument.
            code = methods.get(factory[4:], [])
            if (len(code) < 6 or code[0] != ("STATIC",) or code[1][0] != "NEW"
                    or code[2] != ("DUP",) or code[-1] != ("ARETURN",)
                    or code[-2][:3] != ("INVOKESPECIAL", code[1][1], "<init>")
                    or factory[-1] != f"({props})L{code[1][1]};"):
                raise ValueError("review material factory result")
            args = re.fullmatch(r"\(([^()]*)\)V", code[-2][3])
            types = re.findall(r"L[^;]+;|[IZBCS]", args[1]) if args else []
            inputs = code[3:-2]
            bounds = {"Z": (0, 1), "B": (-128, 127), "C": (0, 65535),
                      "S": (-32768, 32767), "I": (-2147483648, 2147483647)}
            def admitted(arg, operand):
                if arg == props:
                    return operand == ("LOAD","0")
                return (arg in bounds and len(operand) == 2 and operand[0] == "INT"
                        and re.fullmatch(r"-?[0-9]{1,10}", operand[1]) is not None
                        and bounds[arg][0] <= int(operand[1]) <= bounds[arg][1])
            if (not args or "".join(types) != args[1] or types.count(props) != 1 or len(inputs) != len(types)
                    or not all(admitted(arg, operand) for arg, operand in zip(types,inputs))):
                raise ValueError("review material factory operand")
            supplied = types.index(props) + 1
            key = code[-2][1:]
        else:
            raise ValueError("review non-forwarded material factory")
        seen = set()
        while key[0] not in {block, blocks.BASE + "RotatedPillarBlock"}:
            if key in seen or len(seen) >= 16:
                raise ValueError("review material constructor ancestry")
            seen.add(key)
            code = methods.get(key, [])
            if (len(code) < 5 or code[:3] != [("INSTANCE",), ("LOAD","0"), ("LOAD",str(supplied))]
                    or code[3][0] != "INVOKESPECIAL" or code[3][2:] != ("<init>",ctor)
                    or any(x == ("LOAD",str(supplied)) for x in code[4:])):
                raise ValueError("review material-changing constructor: " + key[0])
            key, supplied = code[3][1:], 1

    rows = {}
    for name, (factory, steps) in registered_block_chains(methods, owner, requested, namespace=namespace).items():
        forwarded(factory)
        steps = expand_builder_helpers(methods, steps, helpers)
        donor, changes = None, []
        for i, inst in enumerate(steps):
            if inst[:2] != ("INVOKEVIRTUAL", BLOCK_BUILDER):
                continue
            prev = steps[i-1] if i else ()
            if inst == ("INVOKEVIRTUAL",BLOCK_BUILDER,"initialProperties",f"({supplier}){builder}"):
                if donor is not None or prev[:4] != ("LAMBDA","get","()"+supplier,"STATIC"):
                    raise ValueError("ambiguous material donor: " + name)
                body = methods.get(prev[4:], [])
                if (len(body) != 3 or body[0] != ("STATIC",) or body[-1] != ("ARETURN",)
                        or body[1][:2] != ("GETSTATIC",blocks.BASE+"Blocks") or body[1][-1] != "L"+block+";"):
                    raise ValueError("expected a direct vanilla material donor: " + name)
                donor = body[1]
            elif inst == ("INVOKEVIRTUAL",BLOCK_BUILDER,"properties",f"({operator}){builder}"):
                if prev[:3] != ("LAMBDA","apply","()"+operator):
                    raise ValueError("review material modifier: " + name)
                if prev[3:5] == ("VIRTUAL",settings) and prev[-1] == "()"+props:
                    changes.append(("INVOKEVIRTUAL", *prev[4:]))
                else:
                    body = methods.get(prev[4:], [])
                    if (prev[3] != "STATIC" or prev[-1] != f"({props}){props}"
                            or body[:2] != [("STATIC",), ("LOAD","0")] or body[-1:] != [("ARETURN",)]):
                        raise ValueError("review material modifier function: " + name)
                    changes.extend(body[2:-1])
            elif inst == BLOCK_TRANSFORM:
                if prev[:2] == ("INVOKESTATIC", STRESS_SETTINGS) and prev[2] in ("setImpact","setNoImpact","setCapacity"):
                    verify_stress_transform(methods, STRESS_SETTINGS,
                                            "CAPACITIES" if prev[2]=="setCapacity" else "IMPACTS", True)
                    if prev[2] == "setNoImpact" and methods.get(prev[1:]) != [
                            ("STATIC",),("DOUBLE","0.0"),("INVOKESTATIC",STRESS_SETTINGS,"setImpact",f"(D){operator}"),("ARETURN",)]:
                        raise ValueError("review zero stress material transform")
                elif prev[:1] != ("INVOKESTATIC",) or not (presentation_association(methods,prev) or block_tag_transform(methods, prev)):
                    raise ValueError("review block-changing transform: " + name)
            elif (inst == ("INVOKEVIRTUAL", BLOCK_BUILDER, "onRegisterAfter",
                          f"(Lnet/minecraft/resources/ResourceKey;L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;")
                  and description_callback(methods, steps, i)):
                continue
            elif (inst[2] in ("initialProperties","properties","transform") or inst[2] not in
                  {"tag","simpleItem","blockstate","item","addLayer","onRegister","register","lang"}):
                raise ValueError("review block builder operation: " + str(inst[2]))
            elif inst[2] == "onRegister" and not (
                prev[:2] == ("INVOKESTATIC",REGISTRATE) and prev[2] in {"blockModel","connectedTextures","casingConnectivity"}
                or prev[:3] == ("INVOKESTATIC",STRESS_API,"setGeneratorSpeed")
                or prev[:2] == ("LAMBDA","accept") and prev[4:6] == ("com/simibubi/create/foundation/block/ItemUseOverrides","addBlock")):
                raise ValueError("review registration callback: " + name)
        if donor is None:
            raise ValueError("missing proved material donor: " + name)
        rows[name] = blocks.material([donor, sub, *changes], {}, "material_only")
    return rows

def release_methods(release, archive, mode="--tables"):
    """Bounded access to the pinned registration owner and its actual method dependencies."""
    from port_factory_receivers import ClassIndex
    from port_jar import MAX_MEMBER

    class Methods(dict):
        def __init__(self):
            super().__init__()
            self.loaded = set()
            self.indexes = {}

        def get(self, key, fallback=None):
            owner = key[0]
            if owner not in self.loaded:
                path = owner + ".class"
                if len(self.loaded) >= 64 or ("class", path) not in release.hashes:
                    raise ValueError("missing release-local registration class: " + owner)
                info = archive.getinfo(path)
                if info.file_size > MAX_MEMBER:
                    raise ValueError("oversized registration class")
                dialect = mode(owner) if callable(mode) else mode
                options = (dialect,) if dialect else ()
                if options not in self.indexes:
                    marker = "<type>" if dialect in {"--tables", "--typed-tables"} else None
                    # Use the same exact JDK/member cache and shadow refusal
                    # as other registration passes, preserving this reader's
                    # original maximum class size and total owner bound.
                    self.indexes[options] = ClassIndex(
                        archive, release.hashes, {options: marker}, max_classes=64, max_member=MAX_MEMBER)
                index = self.indexes[options]
                index.require([owner])
                self.update((k, v) for k, v in index.tables[options].items() if k[0] == owner)
                self.loaded.add(owner)
            return super().get(key, fallback)

    return Methods()


def material_sources(local, methods, dependency, inherited, classes):
    """Import only the reviewed class owners; never shadow a class bundled in the port."""
    if (not isinstance(classes, list) or not 1 <= len(classes) <= 24
            or any(not isinstance(c, str) or not re.fullmatch(r"(?:[A-Za-z_$][\w$]*/)+[A-Za-z_$][\w$]*", c, re.ASCII)
                   for c in classes) or len(set(classes)) != len(classes)):
        raise ValueError("invalid material dependency classes")
    allowed = frozenset(classes)
    for owner in allowed:
        key = ("class", owner + ".class")
        if key in local.hashes or key not in dependency.hashes:
            raise ValueError("shadowed or missing material dependency class: " + owner)

    class Methods:
        def get(self, key, default=None):
            return (inherited if key[0] in allowed else methods).get(key, default)

    return Methods()


def material_dependency(jar, rule):
    """A reviewed sibling input, not a classpath search or an ambient mod installation."""
    from port_jar import Release, sibling_release_path

    if not isinstance(rule, dict) or set(rule) != {"jar", "sha256", "classes"}:
        raise ValueError("invalid material dependency pin")
    path = sibling_release_path(jar, rule["jar"], rule["sha256"])
    release = Release(path, normalize=False)
    if release.sha256 != rule["sha256"]:
        raise ValueError("material dependency release changed: " + rule["jar"])
    return path, release


def material_specs(jar, policy, expected):
    import zipfile
    from port_jar import Release

    if (not isinstance(policy, dict) or set(policy) - {"dependency","helpers"} != {"namespace","owner","blocks"}
            or not isinstance(policy["namespace"], str) or not re.fullmatch(r"[a-z0-9_]+",policy["namespace"])
            or not isinstance(policy["owner"], str) or not re.fullmatch(r"[A-Za-z0-9_$/]+",policy["owner"])):
        raise ValueError("invalid block material policy")
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("release changed while reading material registrations")
    # Do not let a policy bind one released builder to another mod's namespace.
    from port_probe import java_ids
    if not isinstance(policy["blocks"],list) or policy["namespace"] not in java_ids(jar) or any(
        ("assets", f"assets/{policy['namespace']}/blockstates/{name}.json") not in release.hashes
        for name in policy["blocks"]
    ):
        raise ValueError("material namespace or released blockstate is missing")
    with zipfile.ZipFile(jar) as archive:
        methods = release_methods(release, archive)
        helpers = verified_helpers(policy)
        if "dependency" not in policy:
            return material_rows(methods, policy["owner"], policy["blocks"], policy["namespace"], helpers)
        rule = policy["dependency"]
        path, dependency = material_dependency(jar, rule)
        with zipfile.ZipFile(path) as peer:
            methods = material_sources(release, methods, dependency, release_methods(dependency, peer), rule["classes"])
            return material_rows(methods, policy["owner"], policy["blocks"], policy["namespace"], helpers)


def material_module(jar, policy, expected):
    import json
    rows = material_specs(jar, policy, expected)
    q = json.dumps
    lines = ["// Generated from released Registrate block material builders and constructors.",
             "use moddedmc_api::block_physics::MaterialProfile;", "", "#[rustfmt::skip]",
             "pub(crate) const MATERIALS: &[MaterialProfile] = &["]
    for name, row in sorted(rows.items()):
        color = "Some("+q(row["map_color"])+")" if "map_color" in row else "None"
        fields = (q(policy["namespace"]+":"+name),q(row["template"]),color,repr(float(row["hardness"])),
                  repr(float(row["resistance"])),str(row["tool"]).lower(),q(row["sound"]))
        lines.append("    MaterialProfile::new("+", ".join(fields)+"),")
    return ("\n".join([*lines, "];", ""])).encode()


def constant_burn(name, formulas, fields, signature, pending=()):
    if name in pending or len(pending)>16:
        raise ValueError("cyclic or overly nested fuel")
    ops=formulas[name]
    if len(ops)==3 and ops[:1]==[("INSTANCE",)] and ops[1][0]=="INT" and ops[-1]==("IRETURN",):
        value=int(ops[1][1])
    elif (len(ops)==10 and ops[0]==("INSTANCE",) and ops[1][0]=="GETSTATIC"
          and ops[1][1:] in fields and ops[1][-1]=="L"+ENTRY+";" and ops[7][0]=="INT"):
        child,klass=fields[ops[1][1:]]
        if (ops[2:7]!=[("INVOKEVIRTUAL",ENTRY,"get","()Ljava/lang/Object;"),("CHECKCAST",klass),
                       ("LOAD","1"),("LOAD","2"),("INVOKEVIRTUAL",klass,"getBurnTime",signature)]
                or ops[-2:]!=[("IMUL",),("IRETURN",)]):
            raise ValueError("review delegated fuel arguments: "+name)
        value=constant_burn(child, formulas, fields, signature, (*pending, name)) * int(ops[7][1])
    else:
        raise ValueError("non-constant or recipe-dependent furnace fuel: "+name)
    if not 1 <= value <= 2**31-1:
        raise ValueError("invalid or overflowing furnace fuel")
    return value


def item_burn_times(release, namespace, owners):
    """Resolve ordinary Registrate item factories, and block items that delegate to one of them."""
    import zipfile

    if (not isinstance(owners, dict) or not 1 <= len(owners) <= 128
            or any(not isinstance(name,str) or not re.fullmatch("[a-z][a-z0-9_]*", name)
                   or not isinstance(owner,str) or not re.fullmatch("[A-Za-z0-9_$/]+", owner)
                   for name,owner in owners.items())):
        raise ValueError("expected reviewed registry owners")
    props = "Lnet/minecraft/world/item/Item$Properties;"
    block = "Lnet/minecraft/world/level/block/Block;"
    signature = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/crafting/RecipeType;)I"
    with zipfile.ZipFile(release.source_path) as jar:
        methods = release_methods(release, jar)
        fields, formulas = {}, {}
        for name, owner in owners.items():
            init = methods.get((owner,"<clinit>","()V"),[])
            starts = [i for i,v in enumerate(init) if v == ("STRING",name)]
            if len(starts) != 1 or starts[0] < 1:
                raise ValueError("missing or ambiguous fuel registration: "+name)
            i = starts[0]
            end = next((k for k in range(i+1,min(i+128,len(init))) if init[k][0]=="PUTSTATIC"),None)
            holder = init[i-1]
            if (end is None or holder[:1]!=("GETSTATIC",) or holder[-1]!="L"+REGISTRATE+";"
                    or init[end][1]!=owner or init.count(init[end]) != 1):
                raise ValueError("review fuel registry: "+name)
            if registered_namespace(methods, holder) != namespace:
                raise ValueError("fuel registry namespace mismatch: "+name)
            chain = init[i+1:end]
            if len(chain)==3 and chain[1:]==[ITEM,REGISTER] and init[end][3]=="L"+ENTRY+";":
                factory = chain[0]
                expected=("()L"+API+"/util/nullness/NonNullFunction;", "("+props+")V")
            else:
                creator = ("INVOKEVIRTUAL",REGISTRATE,"block",f"(Ljava/lang/String;L{API}/util/nullness/NonNullFunction;)L{BLOCK_BUILDER};")
                apply_item = ("INVOKEVIRTUAL",BLOCK_BUILDER,"item",f"(L{API}/util/nullness/NonNullBiFunction;)L{BUILDER};")
                tail = [apply_item,("INVOKESTATIC","com/simibubi/create/foundation/data/ModelGen","customItemModel",
                                    f"()L{API}/util/nullness/NonNullFunction;"),
                        ("INVOKEVIRTUAL",BUILDER,"transform",f"(L{API}/util/nullness/NonNullFunction;)L{API}/builders/Builder;"),
                        ("CHECKCAST",BLOCK_BUILDER),BLOCK_REGISTER]
                if (len(chain)<8 or chain[1]!=creator or chain[-5:]!=tail or init[end][3]!=BLOCK_ENTRY
                        or chain.count(apply_item)!=1 or any(v[0] not in {"LAMBDA","INVOKEVIRTUAL","INVOKESTATIC"}
                            or v[0]=="INVOKEVIRTUAL" and (v[1]!=BLOCK_BUILDER or v[2] not in {"initialProperties","properties","blockstate"})
                            or v[0]=="INVOKESTATIC" and not v[-1].endswith("/NonNullBiConsumer;")
                            for v in chain[2:-6])):
                    raise ValueError("review registered block item fuel: "+name)
                factory = chain[-6]
                expected=("()L"+API+"/util/nullness/NonNullBiFunction;", "("+block+props+")V")
            if (len(factory)!=7 or factory[:4]!=("LAMBDA","apply",expected[0],"CONSTRUCTOR")
                    or factory[-2:]!=("<init>",expected[1])):
                raise ValueError("review stored fuel factory: "+name)
            klass=factory[4]
            fields[init[end][1:]]=(name,klass)
            formulas[name]=methods.get((klass,"getBurnTime",signature),[])

        return {namespace+":"+name:constant_burn(name, formulas, fields, signature) for name in owners}


def tool_builder(methods, owner, chain):
    """Read the item's constructor and ordered property transformers; unknown callbacks stay manual."""
    from port_item_profiles import PROPS, constructor_wear, load, tool_properties
    desc = f"(L{PROPS};)V"
    if len(chain) < 3:
        raise ValueError("missing registered item constructor")
    ctor = chain[0]
    if (chain[1] != ITEM or chain[-1] != REGISTER or len(ctor) != 7
            or ctor[:4] != ("LAMBDA","apply",f"()L{API}/util/nullness/NonNullFunction;","CONSTRUCTOR")
            or ctor[-2:] != ("<init>",desc)):
        raise ValueError("review registered item constructor")
    props = None
    code = [("ANEWARRAY", *op[1:]) if op[0] == "ARRAY" else op for op in chain[2:-1]]
    while code:
        if len(code) >= 2 and code[1] == PROPERTIES:
            fn = code[0]
            if (len(fn) != 7 or fn[:4] != ("LAMBDA","apply",f"()L{API}/util/nullness/NonNullUnaryOperator;","STATIC")
                    or fn[-1] != f"(L{PROPS};)L{PROPS};"):
                raise ValueError("review item properties transformer")
            body = methods.get(tuple(fn[-3:]), [])
            if body[:2] != [("STATIC",),load(0)] or body[-1:] != [("ARETURN",)]:
                raise ValueError("review returned properties instance")
            props, code = tool_properties(body[2:-1], props), code[2:]
        elif (end := tag_array(code, 0)) is not None and code[end:end+1] == [TAGS]:
            code = code[end+1:]
        elif (len(code) >= 2 and code[0][0] == "INVOKESTATIC"
              and code[0][-1] == f"()L{API}/util/nullness/NonNullBiConsumer;"
              and code[1] == ("INVOKEVIRTUAL",BUILDER,"model",f"(L{API}/util/nullness/NonNullBiConsumer;)L{BUILDER};")):
            code = code[2:]
        elif (len(code) >= 3 and code[0][:4] == ("LAMBDA","accept",f"()L{API}/util/nullness/NonNullConsumer;","STATIC")
              and code[1:3] == [("INVOKEVIRTUAL",BUILDER,"onRegister",f"(L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;"),
                                ("CHECKCAST",BUILDER)]):
            body = methods.get(tuple(code[0][-3:]), [])
            if (len(body) != 5 or body[:2] != [("STATIC",),load(0)]
                    or body[2][:2] != ("GETSTATIC",owner) or body[2][-1] != f"L{ENTRY};"
                    or body[3:] != [("INVOKESTATIC","com/simibubi/create/foundation/item/ItemDescription","referKey",
                                     "(Lnet/minecraft/world/level/ItemLike;Ljava/util/function/Supplier;)V"),("RETURN",)]):
                raise ValueError("post-registration callback is not a tooltip alias")
            code = code[3:]
        else:
            raise ValueError("review unknown item builder operation")
    return constructor_wear(methods, ctor[4], props), None
