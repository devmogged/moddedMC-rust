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


def tool_properties(code, current):
    """Read a straight-line Item.Properties chain; a default is not an overwrite."""
    rarity = "net/minecraft/world/item/Rarity"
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
            code = code[1:]
        else:
            raise ValueError("review computed or unknown tool property")
    return current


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
    import port_items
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
        raise ValueError("review deferred tool registration: " + path)
    return deferred_wear(methods, chain[0], forwarded_parent)


def released_tool_module(jar, rules):
    """Compile selected original tool registrations; neither identity nor damage is inferred from a name."""
    import re
    import zipfile

    from port_jar import Release
    from port_registrate import release_methods

    if (not isinstance(rules, dict) or rules.keys() - {"sha256", "namespace", "owner", "tools", "forwarded_parent"}
            or not all(isinstance(rules.get(key), str) for key in ("sha256", "namespace", "owner"))
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rules["namespace"]) or rules["namespace"] == "minecraft"
            or not re.fullmatch(r"[\w$/]+", rules["owner"], re.ASCII)
            or ("forwarded_parent" in rules and (not isinstance(rules["forwarded_parent"], str)
                or not re.fullmatch(r"[\w$/]+", rules["forwarded_parent"], re.ASCII)))
            or not isinstance(rules.get("tools"), list) or not 1 <= len(rules["tools"]) <= 128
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
    return ("\n".join(output) + "\n").encode()
