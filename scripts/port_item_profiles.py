"""Recognize reviewed thin item subclasses from a supplied dependency."""

import struct
from typing import NamedTuple

ITEM = "net/minecraft/world/item/Item"
PROPS = ITEM + "$Properties"
CONSUMABLE = "vectorwing/farmersdelight/common/item/ConsumableItem"
# Farmer's Delight 1.3.4's inspected parent. Its constructors only initialize
# tooltip flags, affectConsumer is empty, and finishUsingItem returns the
# crafting container. A changed or shadowed parent needs a fresh review.
REVIEWED_PARENT = "8af6c2428e80b5d321794c39a18e07cf0603a635c51bee9a49e416f5d295cbdd"
PROFILE_NAMES = (b"getUseAnimation", b"getUseDuration", CONSUMABLE.encode())
MAX_PROFILE_BYTES = 2 << 20

STACK = f"L{ITEM}Stack;"
PLAYER = "net/minecraft/world/entity/player/Player"
LIVING = "Lnet/minecraft/world/entity/LivingEntity;"
LEVEL = "Lnet/minecraft/world/level/Level;"
HAND = "Lnet/minecraft/world/InteractionHand;"
FOOD = "net/minecraft/world/food/FoodProperties"
USE_ANIM = "net/minecraft/world/item/UseAnim"
RESULT = "net/minecraft/world/InteractionResultHolder"
ANIMATION = ("getUseAnimation", f"({STACK})L{USE_ANIM};")
DURATION = ("getUseDuration", f"({STACK}{LIVING})I")
USE = ("use", f"({LEVEL}L{PLAYER};{HAND})L{RESULT};")
CONSTRUCTORS = {f"(L{PROPS};{flags})V": flags for flags in ("", "Z", "ZZ")}


def load(slot):
    return "LOAD", str(slot)


def use_result(name):
    return "INVOKESTATIC", RESULT, name, f"(Ljava/lang/Object;)L{RESULT};"


FOOD_GET = ("INVOKEVIRTUAL", ITEM + "Stack", "getFoodProperties", f"({LIVING})L{FOOD};")
DRINK_GUARD = [
    ("INSTANCE",), load(2), load(3),
    ("INVOKEVIRTUAL", PLAYER, "getItemInHand", f"({HAND}){STACK}"),
    ("STORE", "4"), load(4), load(2), FOOD_GET, ("IFNULL", "24"),
    load(2), load(4), load(2), FOOD_GET, ("INVOKEVIRTUAL", FOOD, "canAlwaysEat", "()Z"),
    ("INVOKEVIRTUAL", PLAYER, "canEat", "(Z)Z"), ("IFEQ", "21"),
    load(2), load(3), ("INVOKEVIRTUAL", PLAYER, "startUsingItem", f"({HAND})V"),
    load(4), use_result("consume"), ("ARETURN",),
    load(4), use_result("fail"), ("ARETURN",),
    load(1), load(2), load(3),
    ("INVOKESTATIC", "net/minecraft/world/item/ItemUtils", "startUsingInstantly", USE[1]),
    ("ARETURN",),
]


class DrinkProfile(NamedTuple):
    constructors: frozenset[str]
    ticks: int


class Candidates:
    """Only send likely subclasses to the finite-method reader, never load them."""

    def __init__(self):
        self.classes = bytearray()
        self.exceeded = False

    def __call__(self, kind, path, raw):
        if (kind == "class" and not self.exceeded and not path.startswith("META-INF/")
                and all(marker in raw for marker in PROFILE_NAMES)):
            if len(self.classes) + 4 + len(raw) > MAX_PROFILE_BYTES:
                self.classes.clear()
                self.exceeded = True
                return
            self.classes.extend(struct.pack(">I", len(raw)))
            self.classes.extend(raw)


def reviewed(methods, hashes):
    if hashes.get(("class", CONSUMABLE + ".class")) != REVIEWED_PARENT:
        return {}
    by_owner = {}
    for (owner, name, desc), body in methods.items():
        by_owner.setdefault(owner, {})[name, desc] = body
    result = {}
    for owner, rows in by_owner.items():
        if ("class", owner + ".class") not in hashes:
            continue
        rows = dict(rows)
        if rows.pop(("<type>", CONSUMABLE), None) != [] or rows.pop(("<fields>", "-"), None) != []:
            continue
        if rows.pop(ANIMATION, None) != [
                ("INSTANCE",), ("GETSTATIC", USE_ANIM, "DRINK", f"L{USE_ANIM};"), ("ARETURN",)]:
            continue
        duration = rows.pop(DURATION, [])
        if (len(duration) != 3 or duration[0] != ("INSTANCE",) or duration[2] != ("IRETURN",)
                or len(duration[1]) != 2 or duration[1][0] != "INT"):
            continue
        if not duration[1][1].isdigit() or not 1 <= (ticks := int(duration[1][1])) <= 600:
            continue
        if rows.pop(USE, None) != DRINK_GUARD or not rows:
            continue
        constructors = set()
        for (name, desc), body in rows.items():
            if name != "<init>" or desc not in CONSTRUCTORS:
                break
            loads = [load(i) for i in range(2 + len(CONSTRUCTORS[desc]))]
            if body != [("INSTANCE",), *loads, ("INVOKESPECIAL", CONSUMABLE, "<init>", desc), ("RETURN",)]:
                break
            constructors.add(desc)
        else:
            result[owner] = DrinkProfile(frozenset(constructors), ticks)
    return result


def component_properties(code, current):
    """Read a straight-line Item.Properties chain; a default is not an overwrite."""
    rarity = "net/minecraft/world/item/Rarity"
    fire = False
    while code:
        arg = code[0]
        if len(code) >= 2 and arg[0] == "INT" and code[1][:2] == ("INVOKEVIRTUAL", PROPS):
            name, desc = code[1][2:]
            value = int(arg[1])
            if desc != f"(I)L{PROPS};" or not 1 <= value <= 65535:
                raise ValueError("unrepresentable tool property")
            if name in {"durability", "m_41503_"}:
                current = value
            elif name in {"defaultDurability", "m_41499_"}:
                current = value if current is None else current
            elif name not in {"stacksTo", "m_41487_"} or value != 1:
                raise ValueError("unreviewed stack or numeric setter")
            code = code[2:]
        elif (len(code) >= 2 and arg[0] == "GETSTATIC" and arg[-1] == f"L{rarity};"
              and code[1][:2] == ("INVOKEVIRTUAL", PROPS) and code[1][2] in {"rarity", "m_41497_"}
              and code[1][-1] == f"(L{rarity};)L{PROPS};"):
            code = code[2:]
        elif (arg[:2] == ("INVOKEVIRTUAL", PROPS) and arg[2] in {"fireResistant", "m_41486_"}
              and arg[3] == f"()L{PROPS};"):
            fire = True
            code = code[1:]
        elif arg == ("INVOKEVIRTUAL", PROPS, "useBlockDescriptionPrefix", f"()L{PROPS};"):
            code = code[1:]
        else:
            raise ValueError("review computed or unknown tool property")
    return current, fire


def tool_properties(code, current):
    return component_properties(code, current)[0]


def constructor_wear(methods, klass, current):
    """Follow the actual Properties instance into Item, not an adjacent integer."""
    desc = f"(L{PROPS};)V"
    body = methods.get((klass, "<init>", desc), [])
    if body[:3] != [("INSTANCE",), load(0), load(1)]:
        raise ValueError("review tool constructor")
    parent = ("INVOKESPECIAL", ITEM, "<init>", desc)
    if body.count(parent) != 1:
        raise ValueError("review inherited tool constructor")
    i = body.index(parent)
    if (body[-1] != ("RETURN",) or any(op == load(1) or PROPS in op for op in body[i+1:])
            or any(op[0] in {"IFNULL", "GOTO", "RETURN", "ATHROW"} for op in body[3:i])):
        raise ValueError("review modified or escaping tool properties")
    return tool_properties(body[3:i], current)


def deferred_wear(methods, factory, forwarded_parent):
    """Support fresh Forge Properties or a NeoForge literal holder constructor."""
    code = methods.get(tuple(factory[-3:]), [])
    if len(code) < 7 or code[0] != ("STATIC",) or code[1][0] != "NEW" or code[2] != ("DUP",):
        raise ValueError("review registered tool item factory")
    klass = code[1][1]
    desc = f"(L{PROPS};)V"
    if (code[3:6] == [("NEW", PROPS), ("DUP",), ("INVOKESPECIAL", PROPS, "<init>", "()V")]
            and code[-2:] == [("INVOKESPECIAL", klass, "<init>", desc), ("ARETURN",)]):
        return constructor_wear(methods, klass, tool_properties(code[6:-2], None)), None
    ints = f"(L{PROPS};IZ)V"
    if (not forwarded_parent or len(code) != 8 or code[3] != load(0) or code[4][0] != "INT"
            or code[5] not in [("INT", "0"), ("INT", "1")]
            or code[6:] != [("INVOKESPECIAL", klass, "<init>", ints), ("ARETURN",)]):
        raise ValueError("review forwarded constructor arguments")
    body = methods.get((klass, "<init>", ints), [])
    if (len(body) != 10 or body[:6] != [("INSTANCE",), load(0), load(1), load(2),
            ("INVOKEVIRTUAL", PROPS, "durability", f"(I)L{PROPS};"),
            ("INVOKESPECIAL", forwarded_parent, "<init>", desc)]
            or body[6:8] != [load(0), load(3)] or body[8][:2] != ("PUTFIELD", klass)
            or body[8][-1] != "Z" or body[9] != ("RETURN",)):
        raise ValueError("review durability/foil constructor flow")
    field = body[8][1:]
    foil = methods.get((klass, "isFoil", "(Lnet/minecraft/world/item/ItemStack;)Z"), [])
    if foil != [("INSTANCE",), load(0), ("GETFIELD", *field), ("IRETURN",)]:
        raise ValueError("constructor flag is not the released foil result")
    return int(code[4][1]), code[5][1] == "1"


def conditional_registration(code, start, end):
    """Does a branch skip, re-enter, or jump into the selected registration?"""
    for origin, op in enumerate(code):
        if op[0].startswith("IF") or op[0] == "GOTO":
            targets = op[1:]
        elif op[0] in {"TABLESWITCH", "LOOKUPSWITCH"}:
            targets = op[1::2]  # default instruction index, then key/target pairs
        else:
            continue
        if any(min(origin, int(t)) <= start <= max(origin, int(t))
               or start < int(t) <= end for t in targets):
            return True
    return False


def registered_tool(methods, owner, namespace, path, forwarded_parent):
    import port_registrate as reg

    code = methods.get((owner, "<clinit>", "()V"), [])
    sites = [i for i, op in enumerate(code) if op == ("STRING", path)]
    if len(sites) != 1 or sites[0] < 1:
        raise ValueError("missing or ambiguous tool: " + path)
    i = sites[0]
    end = next((j for j in range(i + 1, min(i + 128, len(code))) if code[j][0] == "PUTSTATIC"), None)
    if end is None or conditional_registration(code, i, end):
        raise ValueError("missing or conditional tool registration: " + path)
    holder = code[i - 1]
    if holder[0] != "GETSTATIC" or code[end][1] != owner or code.count(code[end]) != 1:
        raise ValueError("review tool holder: " + path)
    chain = code[i + 1:end]
    if holder[-1] == f"L{reg.REGISTRATE};":
        if reg.registered_namespace(methods, holder) != namespace or code[end][-1] != f"L{reg.ENTRY};":
            raise ValueError("Registrate tool namespace/entry mismatch")
        return reg.tool_builder(methods, owner, chain)

    factory = deferred_item_factory(methods, holder, chain, namespace, path)
    return deferred_wear(methods, factory, forwarded_parent)


def deferred_item_factory(methods, holder, chain, namespace, path):
    import port_items

    supplier, fn, string = "Ljava/util/function/Supplier;", "Ljava/util/function/Function;", "Ljava/lang/String;"
    registrations = {
        ("INVOKEVIRTUAL", port_items.FORGE, "register",
         f"({string}{supplier})Lnet/minecraftforge/registries/RegistryObject;"): ("get", "()" + supplier),
        ("INVOKEVIRTUAL", port_items.NEO + "$Items", "registerItem",
         f"({string}{fn})Lnet/neoforged/neoforge/registries/DeferredItem;"): ("apply", "()" + fn),
    }
    registry = methods.get((holder[1], "<clinit>", "()V"), [])
    if (len(chain) != 2 or chain[1] not in registrations or len(chain[0]) != 7
            or chain[0][0] != "LAMBDA" or chain[0][1:3] != registrations[chain[1]]
            or chain[0][3] != "STATIC" or holder[-1] != f"L{chain[1][1]};"
            or registry.count(("PUTSTATIC", *holder[1:])) != 1
            or port_items.registries(methods, "ITEM").get(holder[1:]) != namespace):
        raise ValueError("review deferred item registration: " + path)
    return chain[0]


def registered_fire_opt_in(methods, owner, namespace, path):
    """Read the opt-in on the actual registered item's Properties, not a netherite name or class-wide flag."""
    import port_items
    code = methods.get((owner, "<clinit>", "()V"), [])
    registries = port_items.registries(methods, "ITEM")
    sites = [i for i in range(1, len(code)-3) if code[i] == ("STRING", path)
             and code[i-1][:1] == ("GETSTATIC",) and registries.get(code[i-1][1:]) == namespace]
    if len(sites) != 1:
        raise ValueError("missing or ambiguous registered fire item: " + path)
    i = sites[0]
    field = code[i+3]
    if (field[:2] != ("PUTSTATIC", owner) or code.count(field) != 1 or conditional_registration(code, i, i+3)):
        raise ValueError("review conditional or unsealed fire item: " + path)
    factory = deferred_item_factory(methods, code[i-1], code[i+1:i+3], namespace, path)
    v = methods.get(factory[4:], [])
    if (len(v) < 7 or v[0] != ("STATIC",) or v[1][0] != "NEW" or v[2] != ("DUP",)
            or v[-1] != ("ARETURN",) or v[-2][:3] != ("INVOKESPECIAL", v[1][1], "<init>")):
        raise ValueError("review registered fire item factory: " + path)
    fresh = [("NEW", PROPS), ("DUP",), ("INVOKESPECIAL", PROPS, "<init>", "()V")]
    props = f"L{PROPS};"
    if v[3:6] == fresh and v[-2][3] == f"({props})V":
        return component_properties(v[6:-2], None)[1]
    # A NeoForge BlockItem factory borrows the registered block and modifies its own incoming Properties.
    if (v[3][:1] == ("GETSTATIC",) and v[3][-1] == "Ljava/util/function/Supplier;"
            and v[4] == ("INVOKEINTERFACE", "java/util/function/Supplier", "get", "()Ljava/lang/Object;")
            and v[5][0] == "CHECKCAST" and v[6] == load(0)
            and v[-2][3] in {f"(Lnet/minecraft/world/level/block/Block;{props})V", f"(L{v[5][1]};{props})V"}):
        return component_properties(v[7:-2], None)[1]
    return applied_fire_operator(methods, v, props)


def applied_fire_operator(methods, v, props):
    # A bound no-argument Properties operator is a value, not proof of application.
    # Require the constructor to invoke it on its unique incoming Properties and pass
    # the returned object immediately to its item superclass. Captured suppliers may
    # refer to other values but cannot see either the Properties or the operator.
    op = "Ljava/util/function/UnaryOperator;"
    desc = v[-2][3]
    if (not desc.endswith(op+props+")V") or v[-3] != load(0) or v[-4] != (
            "LAMBDA","apply","()"+op,"VIRTUAL",PROPS,"fireResistant","()"+props)):
        raise ValueError("review registered fire operator")
    captures = v[3:-4]
    # javac null-checks bound suppliers; no capture may replace the allocated
    # item below them or access the original constructor settings.
    available, i = 0, 0
    while i < len(captures):
        t = captures[i]
        if t[0] == "GETSTATIC":
            available += 1
        elif t[0] == "GETFIELD" and available:
            pass
        elif available and captures[i:i+3] == [
                ("DUP",),("INVOKESTATIC","java/util/Objects","requireNonNull","(Ljava/lang/Object;)Ljava/lang/Object;"),("POP",)]:
            i += 2
        elif (available and t[:2] == ("LAMBDA","getAsInt") and t[3] == "VIRTUAL"
              and t[-1] == "()I" and t[2] == f"(L{t[4]};)Ljava/util/function/IntSupplier;"):
            pass
        else:
            raise ValueError("review captured property-operator arguments")
        i += 1
    import re
    captures = desc[1:-2]
    params = re.findall(r"L[^;]+;", captures)
    if ("".join(params) != captures or params.count(props) != 1 or params.count(op) != 1
            or len(params) != available + 2):
        raise ValueError("review fire operator operands")
    body = methods.get(v[-2][1:], [])
    apply = ("INVOKEINTERFACE","java/util/function/UnaryOperator","apply","(Ljava/lang/Object;)Ljava/lang/Object;")
    if (len(body) < 8 or body[:4] != [("INSTANCE",),load(0),load(len(params)-1),load(len(params))]
            or body.count(apply) != 1):
        raise ValueError("unapplied registered fire operator")
    edge = body.index(apply)
    if (edge + 3 >= len(body) or body[edge+1:edge+2] != [("CHECKCAST",PROPS)] or body[edge+2][:1] != ("INVOKESPECIAL",)
            or body[edge+2][2:] != ("<init>",f"({props})V")
            or body[-1] != ("RETURN",)
            or any(x in [load(len(params)-1),load(len(params))] for x in body[4:])):
        raise ValueError("registered fire operator result not forwarded")
    # Constructors may compose other vanilla item defaults before applying the operator.
    # Interpret only the operand origins. Unknown helpers may build *other* component
    # values, but must never receive the settings, operator, receiver or another copy.
    stack = ["this","op","properties"]
    for t in body[4:edge]:
        if t[0] in {"GETSTATIC","INT","STRING","FLOAT","DOUBLE"}:
            stack.append("other")
            continue
        if t[0] not in {"INVOKESTATIC","INVOKEVIRTUAL","INVOKEINTERFACE"}:
            raise ValueError("review branch, alias or effect before item operator")
        args, sep, result = t[3][1:].partition(")")
        types = re.findall(r"\[*L[^;()]+;|\[*[ZBCSIJFD]",args)
        if not sep or "".join(types) != args:
            raise ValueError("review pre-operator descriptor")
        n = len(types)+(t[0] != "INVOKESTATIC")
        if n > len(stack)-2:
            raise ValueError("pre-operator call consumes tracked receiver")
        operands = stack[-n:] if n else []
        if n:
            del stack[-n:]
        if "properties" in operands:
            if (t[0] != "INVOKEVIRTUAL" or t[1] != PROPS or result != props
                    or operands != ["properties"]+["other"]*len(types)
                    or t[2] not in {"stacksTo","component","rarity","useBlockDescriptionPrefix"}):
                raise ValueError("registered fire settings escape")
            stack.append("properties")
        elif result != "V":
            stack.append("other")
    if stack != ["this","op","properties"]:
        raise ValueError("operator applied to different item settings")
    return True


def released_tool_module(jar, rules):
    """Compile original item properties; neither identity nor defaults are inferred from names."""
    import re
    import zipfile

    from port_jar import Release
    from port_registrate import release_methods

    if (not isinstance(rules, dict) or rules.keys() - {"sha256", "namespace", "owner", "tools", "forwarded_parent", "fire_opt_ins"}
            or not all(isinstance(rules.get(key), str) for key in ("sha256", "namespace", "owner"))
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rules["namespace"]) or rules["namespace"] == "minecraft"
            or not re.fullmatch(r"[\w$/]+", rules["owner"], re.ASCII)
            or ("forwarded_parent" in rules and (not isinstance(rules["forwarded_parent"], str)
                or not re.fullmatch(r"[\w$/]+", rules["forwarded_parent"], re.ASCII)))
            or not isinstance(rules.get("tools"), list) or len(rules["tools"]) > 128
            or not rules["tools"] and not rules.get("fire_opt_ins")
            or any(not isinstance(path, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", path) for path in rules["tools"])
            or len(set(rules["tools"])) != len(rules["tools"])):
        raise ValueError("expected pinned, named tool registration policy")
    release = Release(jar, normalize=False)
    if release.sha256 != rules["sha256"]:
        raise ValueError("tool registrations require the exact gameplay release")
    output = ["// Generated from original registered item properties by scripts/port_factories.py --tools.", ""]
    symbols = set()
    with zipfile.ZipFile(jar) as archive:
        methods = release_methods(release, archive)
        for path in sorted(rules["tools"]):
            maximum, foil = registered_tool(methods, rules["owner"], rules["namespace"], path, rules.get("forwarded_parent"))
            if type(maximum) is not int or not 1 <= maximum <= 65535:
                raise ValueError("no representable released maximum: " + path)
            name = path.upper()
            names = {name} if foil is None else {name, name + "_FOIL"}
            if symbols & names:
                raise ValueError("tool names collide in generated Rust: " + path)
            symbols.update(names)
            output.append(f"pub(crate) const {name}: u16 = {maximum};")
            if foil is not None:
                output.append(f"pub(crate) const {name}_FOIL: bool = {str(foil).lower()};")
        if "fire_opt_ins" in rules:
            group = rules["fire_opt_ins"]
            if (not isinstance(group, dict) or group.keys() != {"owner","items"}
                    or not isinstance(group["owner"],str) or not re.fullmatch(r"[\w$/]+",group["owner"],re.ASCII)
                    or not isinstance(group["items"],list) or not 1 <= len(group["items"]) <= 128
                    or any(not isinstance(n,str) or not re.fullmatch(r"[a-z][a-z0-9_]*",n) for n in group["items"])
                    or len(group["items"]) != len(set(group["items"]))):
                raise ValueError("expected reviewed fire-resistant item registrations")
            if output[-1]:
                output.append("")
            output.append("/// Items whose original registered factory opts its own settings into fire resistance.")
            declaration = "pub(crate) const FIRE_RESISTANT: &[&str] = &["
            literals = []
            for n in sorted(group["items"]):
                if not registered_fire_opt_in(methods, group["owner"], rules["namespace"], n):
                    raise ValueError("factory does not set released fire resistance: " + n)
                literals.append(f'"{rules["namespace"]}:{n}"')
            inline = declaration + ", ".join(literals) + "];"
            if len(literals) == 1 and len(inline) <= 100:
                output.append(inline)
            else:
                output.extend([declaration, *(f"    {v}," for v in literals), "];"])
    return ("\n".join(output) + "\n").encode()
