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


def tag_array(code, i):
    """Only accept an array literal of tag fields. Tags themselves come from release data."""
    if i + 1 >= len(code) or code[i][0] != "INT" or code[i + 1] != ("ANEWARRAY", TAG[1:-1]):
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


BLOCK_BUILDER = API + "/builders/BlockBuilder"
BLOCK_ENTRY = "L" + API + "/util/entry/BlockEntry;"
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


def stress_rows(methods, policy):
    """Read direct Registrate block builders, not constants elsewhere in a registry class."""
    owner, dialect = policy["owner"], policy["source"]
    if dialect not in ("create_settings", "registered_constants", "registered_settings"):
        raise ValueError("unknown kinetic provider")
    requested = policy["blocks"]
    if (not isinstance(requested, list) or not 1 <= len(requested) <= 256 or
            any(not isinstance(b, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", b) for b in requested)
            or len(set(requested)) != len(requested)):
        raise ValueError("expected distinct reviewed kinetic blocks")
    block = ("INVOKEVIRTUAL", REGISTRATE, "block", f"(Ljava/lang/String;L{API}/util/nullness/NonNullFunction;)L{BLOCK_BUILDER};")
    hook = ("INVOKEVIRTUAL", BLOCK_BUILDER, "onRegister", f"(L{API}/util/nullness/NonNullConsumer;)L{API}/builders/Builder;")
    class_init = methods.get((owner, "<clinit>", "()V"), [])
    rows = {}
    for i, op in enumerate(class_init):
        if (op != block or i < 2 or class_init[i-2][0] != "STRING" or class_init[i-2][1] not in requested):
            continue
        name = class_init[i-2][1]
        factory = class_init[i-1]
        if factory[:3] != ("LAMBDA", "apply", f"()L{API}/util/nullness/NonNullFunction;"):
            raise ValueError("review kinetic block factory: " + name)
        end = next((k for k in range(i+1, min(len(class_init),i+256)) if class_init[k][0] == "PUTSTATIC"), None)
        if (not end or class_init[end-1] != BLOCK_REGISTER or class_init[end][1] != owner
                or class_init[end][3] != BLOCK_ENTRY or name in rows):
            raise ValueError("ambiguous kinetic block registration: " + name)
        segments = class_init[i+1:end]
        if any(t == block or t[0] not in {"INVOKEVIRTUAL", "INVOKESTATIC", "CHECKCAST", "LAMBDA", "INT", "DOUBLE",
                                            "DUP", "GETSTATIC", "ARRAY", "GETFIELD", "AASTORE", "NEW", "INVOKESPECIAL",
                                            "STRING", "ACONST_NULL"} for t in segments):
            raise ValueError("review non-linear kinetic registration: " + name)
        # Additional unrelated suppliers inside a builder are common (tags, models,
        # item properties). A foreign builder or fresh builder returned by a helper
        # is not authority for the block that eventually reaches register().
        builder_types = {f"L{t};" for t in (BLOCK_BUILDER, BUILDER, API + "/builders/Builder")}
        for t in segments:
            if (t[0] == "NEW" and "L" + t[1] + ";" in builder_types
                    or len(t) == 4 and t[0] in ("GETFIELD", "GETSTATIC") and t[3] in builder_types
                    or len(t) == 4 and t[0].startswith("INVOKE") and t[3].partition(")")[2] in builder_types
                    and not (t[0] == "INVOKEVIRTUAL" and t[1] in (BLOCK_BUILDER, BUILDER)
                             and t[2] in ("transform","item","addLayer","blockstate","initialProperties",
                                          "onRegister","properties","simpleItem","tag"))):
                raise ValueError("review foreign kinetic builder: " + name)
        found = []
        literal_owner = STRESS_SETTINGS if dialect == "create_settings" else owner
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
    if rows.keys() != set(requested):
        raise ValueError("missing kinetic registrations: " + ", ".join(sorted(set(requested)-rows.keys())))
    return rows


def stress_module(jar, policy, expected):
    from port_items import Registrations, method_groups
    from port_jar import Release
    if (not isinstance(policy, dict) or set(policy) not in ({"owner","source","blocks"},{"owner","source","blocks","fields"})
            or not isinstance(policy.get("owner"),str) or not re.fullmatch(r"[A-Za-z0-9_$/]+",policy["owner"])):
        raise ValueError("invalid reviewed kinetic registration policy")
    owner = policy["owner"]
    only = Registrations()
    owners = {owner} | ({STRESS_SETTINGS} if policy["source"] == "create_settings" else set())
    paths = {entry + ".class" for entry in owners}
    only.markers = tuple(entry.encode() for entry in owners)
    release = Release(jar, normalize=False, visit=lambda kind, name, raw:
                      only(kind, name, raw) if kind == "class" and name in paths else None)
    if release.sha256 != expected:
        raise ValueError("release changed while reading kinetic block registrations")
    methods = next(method_groups([only], "--tables"))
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
    return ("\n".join(out)+"\n").encode()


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
    import hashlib
    import struct
    import zipfile
    from port_items import Registrations, method_groups
    from port_jar import MAX_MEMBER

    if (not isinstance(owners, dict) or not 1 <= len(owners) <= 128
            or any(not isinstance(name,str) or not re.fullmatch("[a-z][a-z0-9_]*", name)
                   or not isinstance(owner,str) or not re.fullmatch("[A-Za-z0-9_$/]+", owner)
                   for name,owner in owners.items())):
        raise ValueError("expected reviewed registry owners")
    classes = {}
    props = "Lnet/minecraft/world/item/Item$Properties;"
    block = "Lnet/minecraft/world/level/block/Block;"
    signature = "(Lnet/minecraft/world/item/ItemStack;Lnet/minecraft/world/item/crafting/RecipeType;)I"
    with zipfile.ZipFile(release.source_path) as jar:
        def methods(owner):
            if owner not in classes:
                path = owner+".class"
                if (len(classes) >= 128 or ("class",path) not in release.hashes
                        or jar.getinfo(path).file_size > MAX_MEMBER):
                    raise ValueError("missing or oversized fuel class: "+owner)
                raw = jar.read(path)
                if hashlib.sha256(raw).hexdigest() != release.hashes["class",path]:
                    raise ValueError("fuel class changed during extraction")
                reg=Registrations()
                reg.classes.extend(struct.pack(">I",len(raw))+raw)
                classes[owner] = next(method_groups([reg],"--tables"))
            return classes[owner]

        fields, formulas = {}, {}
        for name, owner in owners.items():
            init = methods(owner).get((owner,"<clinit>","()V"),[])
            starts = [i for i,v in enumerate(init) if v == ("STRING",name)]
            if len(starts) != 1 or starts[0] < 1:
                raise ValueError("missing or ambiguous fuel registration: "+name)
            i = starts[0]
            end = next((k for k in range(i+1,min(i+128,len(init))) if init[k][0]=="PUTSTATIC"),None)
            holder = init[i-1]
            if (end is None or holder[:1]!=("GETSTATIC",) or holder[-1]!="L"+REGISTRATE+";"
                    or init[end][1]!=owner or init.count(init[end]) != 1):
                raise ValueError("review fuel registry: "+name)
            registry = methods(holder[1]).get((holder[1],"<clinit>","()V"),[])
            normalized=[("CHECKCAST",) if v[0]=="CHECKCAST" else ("FACTORY",*v[4:]) if v[0]=="LAMBDA" else v
                        for v in registry]
            if registry.count(("PUTSTATIC",*holder[1:]))!=1 or registries([normalized]).get(holder[1:])!=namespace:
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
            formulas[name]=methods(klass).get((klass,"getBurnTime",signature),[])

        return {namespace+":"+name:constant_burn(name, formulas, fields, signature) for name in owners}
