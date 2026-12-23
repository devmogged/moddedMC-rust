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


DRINK_TIMING_MODULE = "src/release_drink_timing.rs"
DRINK_TIMING_RULES = "drink_timing-rules.json"
DRINK_ANIMATIONS = {ANIMATION, ("m_6164_", ANIMATION[1])}
DRINK_DURATIONS = {DURATION, ("getUseDuration", f"({STACK})I"), ("m_8105_", f"({STACK})I")}


def release_drink_timing(methods, item_class, getter_class):
    """Read the effective literal use clock, not an inferred admission or finish rule."""
    signatures = DRINK_ANIMATIONS | DRINK_DURATIONS
    names = {name for name, _ in signatures}
    if item_class != getter_class and (
        methods.get((item_class, "<type>", getter_class)) != []
        or any(owner == item_class and name in names for owner, name, _ in methods)
    ):
        raise ValueError("drink timeline has an unreviewed effective override or parent")
    if not any(owner == getter_class and name == "<type>" for owner, name, _ in methods):
        raise ValueError("missing released drink clock owner")
    owned = {(name, desc): body for (owner, name, desc), body in methods.items()
             if owner == getter_class and name in names}
    animations = owned.keys() & DRINK_ANIMATIONS
    durations = owned.keys() & DRINK_DURATIONS
    if len(owned) != 2 or len(animations) != 1 or len(durations) != 1:
        raise ValueError("review ambiguous or incomplete drink timing signatures")
    if owned[next(iter(animations))] != [
        ("INSTANCE",), ("GETSTATIC", USE_ANIM, "DRINK", f"L{USE_ANIM};"), ("ARETURN",),
    ]:
        raise ValueError("expected released vanilla drink animation")
    duration = owned[next(iter(durations))]
    if (len(duration) != 3 or duration[0] != ("INSTANCE",) or duration[2] != ("IRETURN",)
            or len(duration[1]) != 2 or duration[1][0] != "INT"
            or not duration[1][1].isdigit() or not 1 <= int(duration[1][1]) <= 600):
        raise ValueError("expected a bounded literal drink duration")
    return int(duration[1][1])


def released_drink_module(jar, policy, expected=None):
    """Emit use metadata for real native registrants. Finish handlers remain Rust-owned."""
    import re
    import zipfile

    from port_factory_receivers import ClassIndex, OWNER
    from port_hooks import reviewed_gameplay_archive
    from port_jar import Release

    if (not isinstance(policy, dict) or policy.keys() - {"archive", "profiles"}
            or not isinstance(policy.get("profiles"), dict) or not 1 <= len(policy["profiles"]) <= 16):
        raise ValueError("expected named, reviewed drink timeline profiles")
    if "archive" in policy:
        jar, expected = reviewed_gameplay_archive(jar, policy["archive"])
    if not expected:
        raise ValueError("drink timeline requires an exact release pin")
    release = Release(jar, normalize=False)
    if release.sha256 != expected:
        raise ValueError("source release does not match the drink timeline pin")

    profiles, owners = policy["profiles"], set()
    for name, row in profiles.items():
        if (not isinstance(name, str) or not re.fullmatch(r"[A-Z][A-Z0-9_]{0,63}", name)
                or not isinstance(row, dict) or row.keys() != {"item_class", "getter_class"}
                or any(not isinstance(owner, str) or not OWNER.fullmatch(owner) for owner in row.values())):
            raise ValueError("invalid drink timeline class binding")
        owners.update(row.values())
    with zipfile.ZipFile(jar) as archive:
        index = ClassIndex(archive, release.hashes, {"--tables": "<type>"})
        index.add(owners)
        methods = index.tables["--tables"]
    lines = ["//! Generated from pinned literal drink getters; admission and finish are separate.", ""]
    for name, row in sorted(profiles.items()):
        ticks = release_drink_timing(methods, row["item_class"], row["getter_class"])
        lines.append(f'pub(crate) const {name}: (u16, &str) = ({ticks}, "drink");')
    return ("\n".join(lines) + "\n").encode()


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


def enchantability_value(methods, owner):
    """Read a literal getter or the same nullable item donor on both arms."""
    choices = [body for name in ("getEnchantmentValue", "m_6473_")
               if (body := methods.get((owner, name, "()I"))) is not None]
    if len(choices) != 1:
        return
    code, = choices
    if len(code) == 3 and code[0] == ("INSTANCE",) and code[1][0] == "INT" and code[2] == ("IRETURN",):
        value = int(code[1][1])
        return value if 0 <= value <= 255 else None
    if len(code) != 12 or code[:2] != [("INSTANCE",), load(0)] or code[1:4] != code[5:8]:
        return
    first, second = code[2:4]
    if (len(first) != 4 or first[:2] != ("GETFIELD", owner)
            or not first[3].startswith("L") or not first[3].endswith(";")
            or len(second) != 4 or second[:2] != ("GETFIELD", first[3][1:-1])
            or second[3] != f"L{ITEM};" or code[4] != ("IFNULL", "9")
            or code[8:] != [("INVOKEVIRTUAL", ITEM, "getEnchantmentValue", "()I"),
                           ("GOTO", "10"), ("INT", "0"), ("IRETURN",)]):
        return
    return first[1:], second[1:]


def checked_enchantable_item(methods, owner):
    """Only states equivalent to a native single-stack enchantable default."""
    desc = f"({STACK})Z"
    options = [body for name in ("isEnchantable", "m_8120_")
               if (body := methods.get((owner, name, desc))) is not None]
    if len(options) != 1:
        return False
    code, = options
    if code == [("INSTANCE",), ("INT", "1"), ("IRETURN",)]:
        return True
    return (len(code) == 9 and code[:2] == [("INSTANCE",), load(1)]
            and code[2] in {("INVOKEVIRTUAL", ITEM + "Stack", name, "()I")
                            for name in ("getCount", "m_41613_")}
            and code[3:] == [("INT", "1"), ("IF_ICMPNE", "6"), ("INT", "1"),
                             ("GOTO", "7"), ("INT", "0"), ("IRETURN",)])


def enchantment_additions(methods, owner):
    """Exact positive named-holder tests followed by an unchanged parent query."""
    import re

    holder = "net/minecraft/core/Holder"
    key = "Lnet/minecraft/resources/ResourceKey;"
    desc = f"({STACK}L{holder};)Z"
    getter = "supportsEnchantment"
    code = methods.get((owner, getter, desc), [])
    if not 6 <= len(code) <= 42 or code[0] != ("INSTANCE",):
        return
    parent = [name for cls, kind, name in methods if cls == owner and kind == "<type>"]
    if (len(parent) != 1 or code[-5:] != [load(0), load(1), load(2),
                                        ("INVOKESPECIAL", parent[0], getter, desc), ("IRETURN",)]):
        return
    end = len(code) - 5
    if (end - 1) % 6:
        return
    result = []
    for i in range(1, end, 6):
        row = code[i:i+6]
        field = row[1]
        if (row[0] != load(2) or len(field) != 4
                or field[:2] != ("GETSTATIC", "net/minecraft/world/item/enchantment/Enchantments")
                or field[3] != key or not re.fullmatch(r"[A-Z][A-Z0-9_]*", field[2])
                or row[2:] != [("INVOKEINTERFACE", holder, "is", f"({key})Z"),
                               ("IFEQ", str(i + 5)), ("INT", "1"), ("IRETURN",)]):
            return
        result.append("minecraft:" + field[2].lower())
    return tuple(result) if len(set(result)) == len(result) else None


def registered_tool_chain(methods, owner, path):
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
    return holder, code[i + 1:end], code[end]


def registered_tool(methods, owner, namespace, path, forwarded_parent):
    import port_registrate as reg

    holder, chain, result = registered_tool_chain(methods, owner, path)
    if holder[-1] == f"L{reg.REGISTRATE};":
        if reg.registered_namespace(methods, holder) != namespace or result[-1] != f"L{reg.ENTRY};":
            raise ValueError("Registrate tool namespace/entry mismatch")
        return reg.tool_builder(methods, owner, chain)

    factory = deferred_item_factory(methods, holder, chain, namespace, path)
    return deferred_wear(methods, factory, forwarded_parent)


def registered_enchantability(methods, owner, namespace, path):
    holder, chain, _ = registered_tool_chain(methods, owner, path)
    factory = deferred_item_factory(methods, holder, chain, namespace, path)
    code = methods.get(factory[-3:], [])
    if (len(code) < 5 or code[0] != ("STATIC",) or code[1][0] != "NEW" or code[2] != ("DUP",)
            or code[-2][:3] != ("INVOKESPECIAL", code[1][1], "<init>")
            or code[-1] != ("ARETURN",) or any(op[0].startswith(("IF", "GOTO", "RETURN")) for op in code[:-1])
            or sum(op[0] == "ARETURN" for op in code) != 1):
        raise ValueError("review registered enchantable item factory: " + path)
    result = enchantability_value(methods, code[1][1])
    if type(result) is not int or not checked_enchantable_item(methods, code[1][1]):
        raise ValueError("review released enchantability admission: " + path)
    return result


def field_initializer(methods, field):
    """Find a unique, unconditional assignment in its declaring static initializer."""
    code = methods.get((field[0], "<clinit>", "()V"), [])
    stores = [i for i, op in enumerate(code) if op == ("PUTSTATIC", *field)]
    if len(stores) != 1:
        return
    end, = stores
    start = max((i for i in range(end) if code[i][0] == "PUTSTATIC"), default=0) + 1
    if not conditional_registration(code, start, end):
        return code[start:end]


def constructor_field_input(methods, ctor, field):
    body = methods.get(ctor, [])
    stores = [i for i, op in enumerate(body) if op == ("PUTFIELD", *field)]
    if (len(stores) != 1 or not body or body[-1] != ("RETURN",)
            or any(op[0].startswith(("IF", "GOTO")) for op in body)):
        return
    target, = stores
    if (target >= 2 and body[target - 2] == load(0) and body[target - 1][0] == "LOAD"
            and body[target - 1][1].isdigit()):
        local = int(body[target - 1][1])
        if local and not any(op[0] in ("STORE", "INC") and op[1] == str(local) for op in body):
            return local


def configured_enchantability_donor(methods, owner, event, path):
    """Follow a reviewed loader registration through its variant and vanilla Item delegate."""
    code = methods.get((owner, *event), [])
    positions = [i for i, op in enumerate(code) if op == ("STRING", path)]
    if len(positions) != 1 or positions[0] < 2:
        raise ValueError("missing registered donor-backed item: " + path)
    i, = positions
    seed = code[i - 1]
    factory_sites = [j for j in range(i + 1, min(i + 9, len(code))) if code[j][:2] == ("INVOKEVIRTUAL", owner)]
    if (len(factory_sites) != 1 or code[i - 2] != load(0) or seed[:2] != ("GETSTATIC", owner)):
        raise ValueError("review backed item variant registration: " + path)
    j, = factory_sites
    _, _, name, desc = code[j]
    args, _, result = desc[1:].partition(")")
    if (not args.startswith(seed[3] + "Ljava/lang/String;") or not result.startswith("L")
            or conditional_registration(code, i - 2, j)
            or any(op[0] not in {"LAMBDA", "GETSTATIC"} for op in code[i + 1:j])):
        raise ValueError("review backed item registration arguments: " + path)
    cls = result[1:-1]
    resolved = enchantability_value(methods, cls)
    if not isinstance(resolved, tuple):
        raise ValueError("review registered item donor getter: " + path)
    member, equivalent = resolved
    body = methods.get((owner, name, desc), [])
    ctors = [k for k, op in enumerate(body) if op[:3] == ("INVOKESPECIAL", cls, "<init>")]
    if len(ctors) != 1 or body.count(("NEW", cls)) != 1 or body[-1:] != [("ARETURN",)]:
        raise ValueError("unproven backed item allocation: " + path)
    k, = ctors
    allocation = body.index(("NEW", cls))
    ctor = tuple(body[k][1:])
    ctor_args = java_parameters(ctor[2])
    local = constructor_field_input(methods, ctor, member)
    if (not ctor_args or ctor_args[0] != "Ljava/lang/String;" or ctor_args[-1] != seed[3]
            or local != parameter_slots(ctor_args, 1)[-1] or body[k - 1] != load(1)
            or body[allocation:allocation + 3] != [("NEW", cls), ("DUP",), load(2)]
            or conditional_registration(body, allocation, k)):
        raise ValueError("registered variant is not the released item's actual receiver: " + path)
    variant_code = field_initializer(methods, tuple(seed[1:]))
    if (not variant_code or variant_code[:2] != [("NEW", equivalent[0]), ("DUP",)]
            or variant_code[-1][:3] != ("INVOKESPECIAL", equivalent[0], "<init>")):
        raise ValueError("review variant default constructor: " + path)
    variant_ctor = tuple(variant_code[-1][1:])
    ctor_args = java_parameters(variant_ctor[2])
    source = constructor_field_input(methods, variant_ctor, equivalent)
    if (not ctor_args or source not in parameter_slots(ctor_args, 1)
            or len(variant_code[2:-1]) != len(ctor_args)
            or any(op[0] not in {"GETSTATIC", "INT", "DOUBLE", "FLOAT", "LONG"} for op in variant_code[2:-1])):
        raise ValueError("review backed variant default inputs: " + path)
    n = parameter_slots(ctor_args, 1).index(source)
    operand = variant_code[n + 2]
    if (ctor_args[n] != f"L{ITEM};" or len(operand) != 4
            or operand[:2] != ("GETSTATIC", ITEM + "s") or operand[-1] != f"L{ITEM};"
            or not operand[2].isascii() or not operand[2].replace("_", "A").isalnum() or not operand[2].isupper()):
        raise ValueError("backed item's default donor is not a named vanilla item: " + path)
    additions = enchantment_additions(methods, cls)
    if additions is None:
        raise ValueError("review supported enchantment additions: " + path)
    return "minecraft:" + operand[2].lower(), additions


def java_parameters(descriptor):
    from re import findall
    args, sep, _ = descriptor[1:].partition(")")
    if not descriptor.startswith("(") or not sep:
        return
    fields = findall(r"\[*L[^;()]+;|\[*[ZBCSIJFD]", args)
    return fields if "".join(fields) == args else None


def parameter_slots(params, first):
    slots = []
    for param in params:
        slots.append(first)
        first += 2 if param in ("J", "D") else 1
    return slots


def literal_armor_array(code):
    """Read a dense, bounded JVM armor-slot array and leave later operands alone."""
    if len(code) < 2 or code[0] not in (("INT", "4"), ("INT", "5")):
        raise ValueError("review literal armor array length")
    boxed = code[1] in (("ARRAY", "java/lang/Integer"), ("ANEWARRAY", "java/lang/Integer"))
    if not boxed and code[1] != ("NEWARRAY",):
        raise ValueError("review literal armor array type")
    store = ([("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;"), ("AASTORE",)]
             if boxed else [("IASTORE",)])
    stride = 3 + len(store)
    count = int(code[0][1])
    values = []
    for slot in range(count):
        start = 2 + slot * stride
        row = code[start:start + stride]
        if (len(row) != stride or row[:2] != [("DUP",), ("INT", str(slot))]
                or row[2][0] != "INT" or not 0 <= int(row[2][1]) <= 65535
                or row[3:] != store):
            raise ValueError("review literal armor array operand")
        values.append(int(row[2][1]))
    return tuple(values), code[2 + count * stride:]


class ArmorDefaults(NamedTuple):
    defense: tuple[int, ...]
    durability: tuple[int, ...] | None
    enchantability: int
    toughness: float
    knockback: float


def armor_number(operand, opcode, ceiling):
    if len(operand) != 2 or operand[0] != opcode:
        raise ValueError("review computed armor property")
    value = float(operand[1]) if opcode == "FLOAT" else int(operand[1])
    if not 0 <= value <= ceiling:
        raise ValueError("unrepresentable armor property")
    return value


def legacy_armor_defaults(methods, owner, field, klass):
    """Follow a literal material through 1.20 armor getter slots, not array adjacency."""
    alloc = field_initializer(methods, (owner, field, f"L{klass};"))
    if (not alloc or len(alloc) < 9 or alloc[:2] != [("NEW", klass), ("DUP",)]
            or alloc[2][0] != "STRING" or alloc[-1][:3] != ("INVOKESPECIAL", klass, "<init>")):
        raise ValueError("review original armor material constructor: " + field)
    ctor = tuple(alloc[-1][1:])
    params = java_parameters(ctor[2])
    prefix = ["Ljava/lang/String;", "I", "[I", "I", "Lnet/minecraft/sounds/SoundEvent;", "F"]
    if params not in (prefix, [*prefix, "F"]):
        raise ValueError("review legacy armor material signature: " + field)
    defense, args = literal_armor_array(alloc[4:-1])
    if len(defense) != 4 or len(args) != len(params) - 3 or args[1][0] != "GETSTATIC":
        raise ValueError("invalid released armor material operands: " + field)
    enchantment = armor_number(args[0], "INT", 255)
    toughness = armor_number(args[2], "FLOAT", 64)
    knockback = armor_number(args[3], "FLOAT", 16) if len(args) == 4 else 0.0
    multiplier = armor_number(alloc[3], "INT", 65535)
    armor_type = "net/minecraft/world/item/ArmorItem$Type"
    slot = f"(L{armor_type};)I"
    ordinal = ("INVOKEVIRTUAL", armor_type, "ordinal", "()I")
    durability = methods.get((klass, "m_266425_", slot), [])
    protection = methods.get((klass, "m_7366_", slot), [])
    if (len(durability) != 9 or durability[0] != ("INSTANCE",)
            or durability[1][:2] != ("GETSTATIC", klass) or durability[1][-1] != "[I"
            or durability[2:6] != [load(1), ordinal, ("IALOAD",), load(0)]
            or durability[6][:2] != ("GETFIELD", klass) or durability[6][-1] != "I"
            or durability[7:] != [("IMUL",), ("IRETURN",)]
            or len(protection) != 7 or protection[:2] != [("INSTANCE",), load(0)]
            or protection[2][:2] != ("GETFIELD", klass) or protection[2][-1] != "[I"
            or protection[3:] != [load(1), ordinal, ("IALOAD",), ("IRETURN",)]):
        raise ValueError("review actual legacy armor slot lookups: " + field)
    durability_unit, rest = literal_armor_array(field_initializer(methods, durability[1][1:]) or [])
    if rest or len(durability_unit) != 4 or any(not 1 <= unit * multiplier <= 65535 for unit in durability_unit):
        raise ValueError("review released slot durability: " + field)
    scalar = []
    for method, kind in [("m_6646_", "I"), ("m_6651_", "F"), ("m_6649_", "F")]:
        body = methods.get((klass, method, "()" + kind), [])
        if (len(body) != 4 or body[:2] != [("INSTANCE",), load(0)]
                or body[2][:2] != ("GETFIELD", klass) or body[2][-1] != kind
                or body[3] != (kind + "RETURN",)):
            raise ValueError("review released armor getter: " + method)
        scalar.append(body[2][1:])
    for member, expected in zip((durability[6][1:], protection[2][1:], *scalar[:2]), (2, 3, 4, 6), strict=True):
        if constructor_field_input(methods, ctor, member) != expected:
            raise ValueError("released armor constructor changes an operand: " + field)
    if len(args) == 4:
        # Permit a zero pre-write only before the one final literal parameter assignment.
        zeros = [[load(0), ("FLOAT", "0.0"), ("PUTFIELD", *scalar[2])],
                 [load(0), ("FLOAT", "-0.0"), ("PUTFIELD", *scalar[2])]]
        finish = [load(0), load(7), ("PUTFIELD", *scalar[2]), ("RETURN",)]
        body = methods.get(ctor, [])
        earlier = [i for i, op in enumerate(body[:-4]) if op == finish[2]]
        if (body[-4:] != finish or any(body[i-2:i+1] not in zeros for i in earlier)
                or any(op[0] in {"INC", "STORE"} and op[1] == "7" for op in body)):
            raise ValueError("review released knockback operand: " + field)
    else:
        body = methods.get(ctor, [])
        stores = [i for i, op in enumerate(body) if op == ("PUTFIELD", *scalar[2])]
        if not stores or any(body[i-2:i] != [load(0), ("FLOAT", "0.0")] for i in stores):
            raise ValueError("unreadable legacy armor knockback default: " + field)
    return ArmorDefaults(defense, tuple(unit * multiplier for unit in durability_unit),
                         enchantment, toughness, knockback)


_SLOT_FIELDS = ("boots", "leggings", "chestplate", "helmet")
_BOX_INT = ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")
_BINTS = "[Ljava/lang/Integer;"
_CFG_STATS = (("toughness", "F"), ("knockbackResistance", "F"))
_CFG_ALL_SLOTS = tuple((suffix, [f"{slot}{suffix}" for slot in _SLOT_FIELDS])
                       for suffix in ("Durability", "Defense"))


def configured_armor_rows(methods, config, member):
    """Read an initially populated armor config after proving each slot's backing field."""
    loc = f"L{config};"
    constructor = methods.get((config, "<init>", "()V"), [])
    if (len(constructor) != 10 or constructor[:4] != [
            ("INSTANCE",), load(0), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"), load(0)]
            or constructor[4][0] != "NEW"
            or constructor[-2:] != [("PUTFIELD", config, member, "Ljava/util/Map;"), ("RETURN",)]):
        raise ValueError("review original armor config defaults")
    table = constructor[4][1]
    if constructor[5:8] != [("DUP",), load(0), ("INVOKESPECIAL", table, "<init>", f"({loc})V")]:
        raise ValueError("review owned armor defaults map")
    code = methods.get((table, "<init>", f"({loc})V"), [])
    entry = ("INVOKEVIRTUAL", table, "put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;")
    parent = ("INVOKESPECIAL", "java/util/LinkedHashMap", "<init>", "()V")
    if len(code) < 18 or code[8] != parent or code[-1] != ("RETURN",):
        raise ValueError("review armor defaults map initialization")
    results, variants = {}, set()
    start = 9
    while start < len(code) - 1:
        source = code[start:start+4]
        if len(source) != 4 or source[0] != load(0) or source[1][0] != "STRING":
            raise ValueError("review nonliteral default armor rows")
        key = source[1][1]
        if not key or key in results:
            raise ValueError("missing or ambiguous default armor row")
        toughness, knockback = (armor_number(op, "FLOAT", limit)
                                for op, limit in zip(source[2:], (64, 16), strict=True))
        wear, rest = literal_armor_array(code[start+4:])
        defense, tail = literal_armor_array(rest)
        if len(wear) != 4 or len(defense) != 4 or len(tail) < 5 or tail[3:5] != [entry, ("POP",)]:
            raise ValueError("review owner-config armor slot row")
        enchant = armor_number(tail[0], "INT", 255)
        enabled = armor_number(tail[1], "INT", 1)
        call = tail[2]
        if (call[0] != "INVOKESTATIC" or not call[3].startswith(f"(FF{_BINTS}{_BINTS}IZ)L")
                or call[3] != f"(FF{_BINTS}{_BINTS}IZ)L{call[1]};"):
            raise ValueError("review default armor config field receiver")
        variants.add(tuple(call[1:]))
        results[key] = ArmorDefaults(defense, wear, enchant, toughness, knockback), bool(enabled)
        start = len(code) - len(tail) + 5
    if len(variants) != 1 or not results:
        raise ValueError("review mixed default armor config value factories")
    factory, = variants
    klass = factory[0]
    getter = methods.get((config, "get", f"(Ljava/lang/String;)L{klass};"), [])
    if getter != [("INSTANCE",), load(0), ("GETFIELD", config, member, "Ljava/util/Map;"), load(1),
                  ("INVOKEINTERFACE", "java/util/Map", "get", "(Ljava/lang/Object;)Ljava/lang/Object;"),
                  ("CHECKCAST", klass), ("ARETURN",)]:
        raise ValueError("review the actual armor config getter")
    store = methods.get(factory, [])
    expected = [("STATIC",), ("NEW", klass), ("DUP",), ("INVOKESPECIAL", klass, "<init>", "()V"),
                ("STORE", "6")]
    for i, (name, typ) in enumerate(_CFG_STATS):
        expected.extend([load(6), load(i), ("PUTFIELD", klass, name, typ)])
    for param, (_, fields) in enumerate(_CFG_ALL_SLOTS, 2):
        for slot, name in enumerate(fields):
            expected.extend([load(6), load(param), ("INT", str(slot)), ("AALOAD",),
                             ("INVOKEVIRTUAL", "java/lang/Integer", "intValue", "()I"),
                             ("PUTFIELD", klass, name, "I")])
    expected.extend([load(6), load(4), ("PUTFIELD", klass, "enchantmentValue", "I"), load(6), load(5),
                     ("PUTFIELD", klass, "enabled", "Z"), load(6), ("ARETURN",)])
    if store != expected:
        raise ValueError("armor config field setter no longer forwards slot values")
    return klass, results


def modern_armor_constructor(methods, edge):
    """Prove the selected native material receives the box array under correct slot keys."""
    material = edge[1]
    root = "net/minecraft/world/item/equipment/"
    armor, slot = root + "ArmorMaterial", root + "ArmorType"
    key, tag, holder = ("Lnet/minecraft/resources/ResourceKey;", "Lnet/minecraft/tags/TagKey;",
                        "Lnet/minecraft/core/Holder;")
    identity = "Lnet/minecraft/resources/Identifier;"
    params = [identity, identity, "F", "F", _BINTS, _BINTS, "I", holder, "Z", "Z"]
    tagged = f"({''.join(params)}{tag})V"
    if edge[3] != tagged:
        alias = methods.get(tuple(edge[1:]), [])
        spelling = java_parameters(edge[3])
        if (spelling not in (params, [*params, "Ljava/lang/String;"])
                or len(alias) < 18 or alias[:12] != [("INSTANCE",), *(load(i) for i in range(11))]
                or alias[12] != ("GETSTATIC", "net/minecraft/core/registries/Registries", "ITEM", key)
                or alias[-3:] != [("INVOKESTATIC", "net/minecraft/tags/TagKey", "create", f"({key}{identity}){tag}"),
                                  ("INVOKESPECIAL", material, "<init>", tagged), ("RETURN",)]):
            raise ValueError("review armor constructor forwarding the active slot data")
        asset = alias[13:-3]
        name = "net/minecraft/resources/Identifier"
        if spelling == params:
            if (len(asset) != 3 or any(op[0] != "STRING" for op in asset[:2])
                    or asset[2] != ("INVOKESTATIC", name, "fromNamespaceAndPath",
                                    f"(Ljava/lang/String;Ljava/lang/String;){identity}")):
                raise ValueError("review fixed armor repair tag operand")
        elif asset != [load(11), ("INVOKESTATIC", name, "parse", f"(Ljava/lang/String;){identity}")]:
            raise ValueError("review delegated armor repair tag operand")
    body = methods.get((material, "<init>", tagged), [])
    defense = [("INSTANCE",), load(0), ("INVOKESPECIAL", "java/lang/Object", "<init>", "()V"),
               load(0), ("NEW", armor), ("DUP",), ("INT", "1")]
    slot_fields = ("BOOTS", "LEGGINGS", "CHESTPLATE", "HELMET")
    for role, index in zip((*slot_fields, "BODY"), (0, 1, 2, 3, 2), strict=True):
        defense.extend([("GETSTATIC", slot, role, f"L{slot};"), load(6), ("INT", str(index)), ("AALOAD",)])
    defense.extend([("INVOKESTATIC", "java/util/Map", "of",
                     "(" + "Ljava/lang/Object;" * 10 + ")Ljava/util/Map;"),
                    *(load(i) for i in (7, 8, 3, 4, 11)),
                    ("GETSTATIC", root + "EquipmentAssets", "ROOT_ID", key), load(1),
                    ("INVOKESTATIC", "net/minecraft/resources/ResourceKey", "create", f"({key}{identity}){key}"),
                    ("INVOKESPECIAL", armor, "<init>", f"(ILjava/util/Map;I{holder}FF{tag}{key})V"),
                    ("PUTFIELD", material, "material", f"L{armor};")])
    if body[:len(defense)] != defense:
        raise ValueError("review registered armor's actual defense and protection state")
    tail = body[-14:]
    if (len(tail) != 14 or tail[:6] != [
            load(0), ("NEW", "java/util/EnumMap"), ("DUP",), ("CLASS", f"L{slot};"),
            ("INVOKESPECIAL", "java/util/EnumMap", "<init>", "(Ljava/lang/Class;)V"), load(5)]
            or tail[6][:5] != ("LAMBDA", "accept", f"({_BINTS})Ljava/util/function/Consumer;", "STATIC", material)
            or tail[7:] != [
                ("INVOKESTATIC", "net/minecraft/util/Util", "make",
                 "(Ljava/lang/Object;Ljava/util/function/Consumer;)Ljava/lang/Object;"),
                ("CHECKCAST", "java/util/EnumMap"), ("PUTFIELD", material, "durability", "Ljava/util/EnumMap;"),
                load(0), load(9), ("PUTFIELD", material, "enabled", "Z"), ("RETURN",)]):
        raise ValueError("review registered armor's actual durability source")
    durability = [("STATIC",)]
    for role, index in zip((*slot_fields[:3], "BODY", "HELMET"), (0, 1, 2, 2, 3), strict=True):
        durability.extend([load(1), ("GETSTATIC", slot, role, f"L{slot};"),
                           load(0), ("INT", str(index)), ("AALOAD",),
                           ("INVOKEVIRTUAL", "java/util/EnumMap", "put",
                            "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"), ("POP",)])
    durability.append(("RETURN",))
    if methods.get(tuple(tail[6][-3:]), []) != durability:
        raise ValueError("registered armor reverses or computes durability slots")


def bound_configured_armor(methods, owner, namespace, field, material, config_member):
    """Bind defaults to the registry field that consumes the configuration, not a guessed name."""
    alloc = field_initializer(methods, (owner, field, f"L{material};"))
    name = "net/minecraft/resources/Identifier"
    if (not alloc or len(alloc) < 9 or alloc[0] != ("STRING", namespace) or alloc[1][0] != "STRING"
            or alloc[2] != ("INVOKESTATIC", name, "fromNamespaceAndPath",
                            f"(Ljava/lang/String;Ljava/lang/String;)L{name};")
            or alloc[-1][:2] != ("INVOKESTATIC", owner)):
        raise ValueError("review configured armor registry field: " + field)
    checks = [i for i, op in enumerate(alloc)
              if op[0] == "INVOKEVIRTUAL" and op[2] == "get" and op[3].startswith("(Ljava/lang/String;)L")]
    if len(checks) != 1 or checks[0] < 2:
        raise ValueError("review selected armor config key: " + field)
    i, = checks
    source, key, getter = alloc[i-2:i+1]
    if source[:2] != ("GETSTATIC", owner) or source[3] != f"L{getter[1]};" or key[0] != "STRING":
        raise ValueError("review live armor config source: " + field)
    init = field_initializer(methods, source[1:])
    if (not init or len(init) != 2 or init[0][0] != "GETSTATIC" or init[1][0] != "GETFIELD"
            or init[1][2:] != (config_member, source[3]) or init[0][3] != f"L{init[1][1]};"):
        raise ValueError("review actual registered armor config bridge: " + field)
    klass, candidates = configured_armor_rows(methods, getter[1], config_member)
    if getter[3] != f"(Ljava/lang/String;)L{klass};" or key[1] not in candidates:
        raise ValueError("missing selected armor defaults: " + field)
    factory = methods.get(tuple(alloc[-1][1:]), [])
    prefix = [("STATIC",), ("NEW", material), ("DUP",), load(0), load(1)]
    for label, typ in _CFG_STATS:
        prefix.extend([load(2), ("GETFIELD", klass, label, typ)])
    for _, fields in _CFG_ALL_SLOTS:
        prefix.extend([("INT", "4"), ("ARRAY", "java/lang/Integer")])
        for slot, label in enumerate(fields):
            prefix.extend([("DUP",), ("INT", str(slot)), load(2), ("GETFIELD", klass, label, "I"),
                           _BOX_INT, ("AASTORE",)])
    prefix.extend([load(2), ("GETFIELD", klass, "enchantmentValue", "I"), load(3), load(2),
                   ("GETFIELD", klass, "enabled", "Z"), load(4)])
    if (factory[:len(prefix)] != prefix or factory[-2][:3] != ("INVOKESPECIAL", material, "<init>")
            or factory[len(prefix):-2] not in ([], [load(5)]) or factory[-1] != ("ARETURN",)):
        raise ValueError("armor factory changes the released default fields: " + field)
    modern_armor_constructor(methods, factory[-2])
    defaults, enabled = candidates[key[1]]
    if not enabled:
        raise ValueError("released armor is not enabled: " + field)
    sounds = {"IRON", "CHAIN", "LEATHER", "GOLD", "DIAMOND", "NETHERITE", "TURTLE", "GENERIC"}
    sound = alloc[i+1]
    if (sound[:2] != ("GETSTATIC", "net/minecraft/sounds/SoundEvents")
            or sound[3] != "Lnet/minecraft/core/Holder;"
            or not sound[2].startswith("ARMOR_EQUIP_")
            or (kind := sound[2].removeprefix("ARMOR_EQUIP_")) not in sounds):
        raise ValueError("review registered armor equip sound: " + field)
    return defaults, "minecraft:item.armor.equip_" + kind.lower()


def registrate_armor_defaults(methods, owner, namespace, field):
    """Bind the official slot map and passed properties of a deferred armor material."""
    material = "net/minecraft/world/item/ArmorMaterial"
    holder = "Lnet/minecraft/core/Holder;"
    string, supplier, vec = "Ljava/lang/String;", "Ljava/util/function/Supplier;", "Ljava/util/List;"
    deferred = "net/neoforged/neoforge/registries/DeferredRegister"
    alloc = field_initializer(methods, (owner, field, holder))
    params = (string, "[I", "I", holder, "F", "F", supplier)
    if (not alloc or len(alloc) < 10 or alloc[0][0] != "STRING" or alloc[1][0] != "INT"
            or alloc[2] != ("NEWARRAY",) or alloc[-1][:2] != ("INVOKESTATIC", owner)
            or alloc[-1][3] != "(" + "".join(params) + ")" + holder):
        raise ValueError("review registered armor material allocation: " + field)
    defense, args = literal_armor_array(alloc[1:-1])
    if not args or args[0][0] != "INT" or not 0 <= (value := int(args[0][1])) <= 255:
        raise ValueError("review armor enchantability operand: " + field)
    tail = args[1:]
    if (len(tail) not in (4, 5) or tail[0][0] != "GETSTATIC"
            or (len(tail) == 4 and tail[0][-1] != holder)
            or (len(tail) == 5 and (tail[1][0] != "INVOKEVIRTUAL" or tail[1][-1] != "()" + holder))
            or any(op[0] != "FLOAT" for op in tail[-3:-1]) or tail[-1][:3] != ("LAMBDA", "get", "()" + supplier)):
        raise ValueError("review armor material argument types: " + field)
    outer = methods.get(tuple(alloc[-1][1:]), [])
    forward_desc = "(" + "".join(params) + vec + ")" + holder
    forward = ("INVOKESTATIC", owner, alloc[-1][2], forward_desc)
    tail_loads = [load(i) for i in range(8)]
    if (outer[-10:] != [*tail_loads, forward, ("ARETURN",)]
            or sum(op[0] == "ARETURN" for op in outer) != 1
            or any(op[0] in ("STORE", "INC", "LOAD") and op[1] in {"1", "2", "4", "5"}
                   for op in outer[:-10])):
        raise ValueError("review forwarded armor enchantability: " + field)
    inner = methods.get(forward[1:], [])
    if (len(inner) < 12 or inner[-1] != ("ARETURN",) or sum(op[0] == "ARETURN" for op in inner) != 1
            or inner[-2] != ("INVOKEVIRTUAL", deferred, "register", f"({string}{supplier})Lnet/neoforged/neoforge/registries/DeferredHolder;")
            or inner[-3][:2] != ("LAMBDA", "get") or inner[-3][3:5] != ("STATIC", owner)):
        raise ValueError("review material registry/supplier: " + field)
    capture = java_parameters(inner[-3][2])
    constructor = java_parameters(inner[-3][-1])
    if (capture is None or len(capture) != 7 or constructor != capture or capture[1] != "I"
            or inner[-3][2] != "(" + "".join(capture) + ")" + supplier
            or not inner[-3][-1].endswith(f")L{material};")
            or inner[-9] != load(2) or inner[-11] != load(0) or inner[-12][:2] != ("GETSTATIC", owner)
            or any(op[0] in ("STORE", "INC") and op[1] in ("0", "2") for op in inner)):
        raise ValueError("material registration does not capture the unchanged enchantability: " + field)
    registry = field_initializer(methods, tuple(inner[-12][1:]))
    registry_key = "Lnet/minecraft/resources/ResourceKey;"
    if registry != [
            ("GETSTATIC", "net/minecraft/core/registries/Registries", "ARMOR_MATERIAL", registry_key),
            ("STRING", namespace),
            ("INVOKESTATIC", deferred, "create", f"({registry_key}{string})L{deferred};")]:
        raise ValueError("armor registration namespace mismatch: " + field)
    lam = methods.get(inner[-3][-3:], [])
    vanilla = ("Ljava/util/Map;", "I", holder, supplier, vec, "F", "F")
    if (lam != [("STATIC",), ("NEW", material), ("DUP",), *(load(i) for i in range(7)),
                ("INVOKESPECIAL", material, "<init>", "(" + "".join(vanilla) + ")V"), ("ARETURN",)]):
        raise ValueError("material constructor does not preserve its wrapped inputs: " + field)
    armor_type = "net/minecraft/world/item/ArmorItem$Type"
    box = ("INVOKESTATIC", "java/lang/Integer", "valueOf", "(I)Ljava/lang/Integer;")
    map_cells = [
        ("STATIC",), ("NEW", "java/util/EnumMap"), ("DUP",), ("CLASS", f"L{armor_type};"),
        ("INVOKESPECIAL", "java/util/EnumMap", "<init>", "(Ljava/lang/Class;)V"), ("STORE", "8"),
        ("INVOKESTATIC", armor_type, "values", f"()[L{armor_type};"), ("STORE", "9"),
        load(9), ("ARRAYLENGTH",), ("STORE", "10"), ("INT", "0"), ("STORE", "11"),
        load(11), load(10), ("IF_ICMPGE", "30"), load(9), load(11), ("AALOAD",), ("STORE", "12"),
        load(8), load(12), load(1), load(12), ("INVOKEVIRTUAL", armor_type, "ordinal", "()I"),
        ("IALOAD",), box, ("INVOKEVIRTUAL", "java/util/EnumMap", "put",
                           "(Ljava/lang/Enum;Ljava/lang/Object;)Ljava/lang/Object;"),
        ("POP",), ("INC", "11", "1"), ("GOTO", "12"),
    ]
    if inner[:-12] != map_cells or inner[-10:-3] != [load(i) for i in (8, 2, 3, 6, 7, 4, 5)]:
        raise ValueError("material values reordered before registry supplier: " + field)
    return ArmorDefaults(defense[:4], None, value, armor_number(tail[-3], "FLOAT", 64),
                         armor_number(tail[-2], "FLOAT", 16))


def armor_enchantability(methods, owner, namespace, field):
    return registrate_armor_defaults(methods, owner, namespace, field).enchantability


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


def released_enchantability_lines(methods, rules, policy):
    import re

    def names(values):
        if (not isinstance(values, list) or len(values) > 128
                or any(not isinstance(v, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", v) for v in values)
                or len(values) != len(set(values))):
            raise ValueError("expected unique released enchantability names")
        return sorted(values)

    if (not isinstance(policy, dict) or not policy or policy.keys() - {"items", "materials", "delegates"}):
        raise ValueError("invalid enchantability sources")
    lines = []
    for item in names(policy.get("items", [])):
        value = registered_enchantability(methods, rules["owner"], rules["namespace"], item)
        lines.append(f"pub(crate) const {item.upper()}_ENCHANTABILITY: i32 = {value};")
    materials = policy.get("materials", {})
    if not isinstance(materials, dict):
        raise ValueError("invalid enchantable material sources")
    for name in names(list(materials)):
        source = materials[name]
        if (not isinstance(source, dict) or source.keys() != {"owner", "field"}
                or not isinstance(source["owner"], str) or not re.fullmatch(r"[\w$/]+", source["owner"], re.ASCII)
                or not isinstance(source["field"], str) or not re.fullmatch(r"[A-Za-z_]\w*", source["field"], re.ASCII)):
            raise ValueError("invalid enchantable material binding: " + name)
        value = armor_enchantability(methods, source["owner"], rules["namespace"], source["field"])
        lines.append(f"pub(crate) const {name.upper()}_ENCHANTABILITY: i32 = {value};")
    if "delegates" in policy:
        group = policy["delegates"]
        if (not isinstance(group, dict) or group.keys() != {"event", "items"}
                or not isinstance(group["event"], list) or len(group["event"]) != 2
                or not all(isinstance(v, str) for v in group["event"])
                or not re.fullmatch(r"[A-Za-z_$][\w$]*", group["event"][0], re.ASCII)
                or java_parameters(group["event"][1]) is None or not group["event"][1].endswith(")V")):
            raise ValueError("invalid delegated enchantability registration")
        for item in names(group["items"]):
            donor, additions = configured_enchantability_donor(methods, rules["owner"], group["event"], item)
            lines.append(f'pub(crate) const {item.upper()}_ENCHANTABILITY_DONOR: &str = "{donor}";')
            joined = ", ".join(f'"{ident}"' for ident in additions)
            lines.append(f"pub(crate) const {item.upper()}_ENCHANTMENT_ADDITIONS: &[&str] = &[{joined}];")
    symbols = [line.split()[2].rstrip(":") for line in lines]
    if not lines or len(symbols) != len(set(symbols)):
        raise ValueError("empty or ambiguous enchantability bindings")
    return lines


def armor_color_operand(code):
    """Recognize a trailing color operand that cannot own the armor material."""
    map_color = "net/minecraft/world/level/material/MapColor"
    dye = "net/minecraft/world/item/DyeColor"
    extract = ("GETFIELD", map_color, "col", "I")
    if len(code) == 1:
        return code[0][0] == "INT"
    if len(code) == 2:
        return code[0][:2] == ("GETSTATIC", map_color) and code[0][3] == f"L{map_color};" and code[1] == extract
    return (len(code) == 3 and code[0][:2] == ("GETSTATIC", dye) and code[0][3] == f"L{dye};"
            and code[1:] == [("INVOKEVIRTUAL", dye, "getMapColor", f"()L{map_color};"), extract])


def registered_configured_piece(methods, namespace, group, item):
    """Follow the real armor item's material holder and literal equipment slot."""
    owner, provider, materials, material, member = (
        group[k] for k in ("owner", "provider", "materials", "material", "config_member"))
    slot = "net/minecraft/world/item/equipment/ArmorType"
    supplier = "Ldev/architectury/registry/registries/RegistrySupplier;"
    holder = "Ldev/architectury/registry/registries/DeferredRegister;"
    props = f"L{PROPS};"
    fixed = ["Ljava/lang/String;", f"L{material};", f"L{slot};", props]
    source = methods.get((owner, "<clinit>", "()V"), [])
    matches = []
    for index in range(1, len(source) - 7):
        if source[index] != ("STRING", item) or source[index-1] != ("GETSTATIC", owner, "INSTANCE", f"L{owner};"):
            continue
        fields = source[index+1:index+5]
        if (fields[0][:2] != ("GETSTATIC", materials) or fields[0][3] != f"L{material};"
                or fields[1][:2] != ("GETSTATIC", slot) or fields[1][3] != f"L{slot};"
                or fields[2:] != [("STRING", item), ("INVOKESTATIC", owner, "properties",
                                                     f"(Ljava/lang/String;){props}")]):
            continue
        for call_at in range(index + 5, min(index + 9, len(source)-1)):
            call = source[call_at]
            after = java_parameters(call[3]) if call[:2] == ("INVOKEVIRTUAL", owner) else None
            if (after not in (fixed, [*fixed, "I"]) or not call[3].endswith(")"+supplier)
                    or source[call_at+1][:2] != ("PUTSTATIC", owner)
                    or source[call_at+1][-1] != supplier
                    or conditional_registration(source, index-1, call_at+1)):
                continue
            extra = source[index+5:call_at]
            if (after == fixed and extra or after != fixed and not armor_color_operand(extra)):
                continue
            matches.append((fields[0][2], fields[1][2], call, len(after)))
    if len(matches) != 1:
        raise ValueError("review missing or ambiguous registered armor: " + item)
    field, selected, call, argc = matches[0]
    slots = {"BOOTS": ("Feet", 0), "LEGGINGS": ("Legs", 1),
             "CHESTPLATE": ("Chest", 2), "HELMET": ("Head", 3)}
    if selected not in slots or methods.get((owner, call[2], call[3])) is not None:
        raise ValueError("review selected armor slot/overridden factory: " + item)
    actual = methods.get((provider, call[2], call[3]), [])
    register = "(" + holder + call[3][1:]
    targets = [i for i, op in enumerate(actual) if op[0] == "INVOKESTATIC" and op[-1] == register]
    if len(targets) != 1 or not call[2].startswith("add"):
        raise ValueError("review live armor provider factory: " + item)
    at, = targets
    width = argc + 2
    if (at < width or at + 1 >= len(actual) or actual[at-width:at] != [load(0), ("GETFIELD", provider, "items", holder),
                               *(load(i) for i in range(1, argc+1))]
            or actual[at][2] != "register" + call[2][3:]
            or actual[at+1] != ("STORE", str(argc+1))):
        raise ValueError("armor provider changes the actual registered slot or profile: " + item)
    result, sound = bound_configured_armor(methods, materials, namespace, field, material, member)
    role, index = slots[selected]
    if result.durability is None or result.durability[index] == 0:
        raise ValueError("armor material does not provide the registered item slot: " + item)
    return (role, result.defense[index], result.durability[index],
            result.enchantability, result.toughness, result.knockback, sound)


def released_armor_piece_lines(methods, rules, policy):
    import re

    required = {"owner", "provider", "materials", "material", "config_member", "items"}
    if (not isinstance(policy, dict) or policy.keys() != required
            or not all(isinstance(policy[k], str) and re.fullmatch(r"[\w$/]+", policy[k], re.ASCII)
                       for k in required - {"items"})
            or not isinstance(policy["items"], list) or not 1 <= len(policy["items"]) <= 128
            or not all(isinstance(name, str) and re.fullmatch(r"[a-z][a-z0-9_]*", name)
                       for name in policy["items"])
            or len(set(policy["items"])) != len(policy["items"])):
        raise ValueError("expected reviewed registered armor pieces")
    lines = ["#[rustfmt::skip]", "pub(crate) mod armor_pieces {",
             "    use moddedmc_api::items::{ArmorPieceDefaults as Piece, ArmorSlot::*};", ""]
    for item in sorted(policy["items"]):
        slot, defense, durability, enchant, toughness, knockback, sound = registered_configured_piece(
            methods, rules["namespace"], policy, item)
        lines.append(f"    pub(crate) const {item.upper()}: (Piece, &str) = (Piece {{ slot: {slot}, "
                     f"defense: {defense}, durability: Some({durability}), enchantability: {enchant}, "
                     f'toughness: {toughness}, knockback: {knockback} }}, "{sound}");')
    return [*lines, "}"]


def released_armor_lines(methods, namespace, policy):
    """Compile only named materials with a recognized source, not a guessed catalog."""
    import re

    groups = {"legacy": {"type"}, "registered": set(), "configured": {"type", "config_member"}}
    if not isinstance(policy, dict) or not 1 <= len(policy) <= 128:
        raise ValueError("expected selected released armor registrations")
    kinds = {"owner", "field", "kind"}
    lines = []
    for name, row in sorted(policy.items()):
        if (not re.fullmatch(r"[a-z][a-z0-9_]*", name) or not isinstance(row, dict)
                or row.get("kind") not in groups or row.keys() != kinds | groups[row["kind"]]
                or not all(isinstance(value, str) for value in row.values())
                or not re.fullmatch(r"[\w$/]+", row["owner"], re.ASCII)
                or not re.fullmatch(r"[A-Za-z_]\w*", row["field"], re.ASCII)
                or "type" in row and not re.fullmatch(r"[\w$/]+", row["type"], re.ASCII)
                or "config_member" in row and not re.fullmatch(r"[A-Za-z_]\w*", row["config_member"], re.ASCII)):
            raise ValueError("invalid released armor binding: " + name)
        owner, field = row["owner"], row["field"]
        if row["kind"] == "legacy":
            stats = legacy_armor_defaults(methods, owner, field, row["type"])
        elif row["kind"] == "registered":
            stats = registrate_armor_defaults(methods, owner, namespace, field)
        else:
            stats, _ = bound_configured_armor(methods, owner, namespace, field, row["type"], row["config_member"])
        if lines:
            lines.append("")
        profile = "ArmorDefaults"
        wear = "None" if stats.durability is None else f"Some({list(stats.durability)})"
        lines.extend([
            f"pub(crate) const {name.upper()}_PROFILE: {profile} = {profile} {{",
            f"    defense: {list(stats.defense)},",
            f"    durability: {wear},",
            f"    enchantability: {stats.enchantability},",
            f"    toughness: {stats.toughness},",
            f"    knockback: {stats.knockback},",
            "};",
        ])
    return lines


def released_tool_module(jar, rules):
    """Compile original item properties; neither identity nor defaults are inferred from names."""
    import re
    import zipfile

    from port_jar import Release
    from port_registrate import release_methods

    if (not isinstance(rules, dict) or rules.keys() - {"sha256", "namespace", "owner", "tools", "forwarded_parent",
                                                    "fire_opt_ins", "enchantability", "armor", "armor_pieces"}
            or not all(isinstance(rules.get(key), str) for key in ("sha256", "namespace", "owner"))
            or not re.fullmatch(r"[a-z][a-z0-9_]*", rules["namespace"]) or rules["namespace"] == "minecraft"
            or not re.fullmatch(r"[\w$/]+", rules["owner"], re.ASCII)
            or ("forwarded_parent" in rules and (not isinstance(rules["forwarded_parent"], str)
                or not re.fullmatch(r"[\w$/]+", rules["forwarded_parent"], re.ASCII)))
            or not isinstance(rules.get("tools"), list) or len(rules["tools"]) > 128
            or not any(rules.get(key) for key in ("tools", "fire_opt_ins", "enchantability", "armor", "armor_pieces"))
            or any(not isinstance(path, str) or not re.fullmatch(r"[a-z][a-z0-9_]*", path) for path in rules["tools"])
            or len(set(rules["tools"])) != len(rules["tools"])):
        raise ValueError("expected pinned, named tool registration policy")
    release = Release(jar, normalize=False)
    if release.sha256 != rules["sha256"]:
        raise ValueError("tool registrations require the exact gameplay release")
    output = ["// Generated from original registered item properties by scripts/port_factories.py --tools.", ""]
    if "armor" in rules:
        output.extend(["use moddedmc_api::items::ArmorDefaults;", ""])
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
        if "enchantability" in rules:
            names = released_enchantability_lines(release_methods(release, archive, "--typed-tables"),
                                                  rules, rules["enchantability"])
            if symbols & {line.split()[2].rstrip(":") for line in names}:
                raise ValueError("tool and enchantability symbols collide")
            if output[-1]:
                output.append("")
            output.extend(names)
        if "armor" in rules:
            armor = released_armor_lines(release_methods(release, archive, "--typed-tables"),
                                         rules["namespace"], rules["armor"])
            previous = {line.split()[2].rstrip(":") for line in output if line.startswith("pub(crate) const ")}
            if previous & {line.split()[2].rstrip(":") for line in armor if line.startswith("pub(crate) const ")}:
                raise ValueError("tool and armor symbols collide")
            if output[-1]:
                output.append("")
            output.extend(armor)
        if "armor_pieces" in rules:
            if output[-1]:
                output.append("")
            output.extend(released_armor_piece_lines(release_methods(release, archive, "--typed-tables"),
                                                     rules, rules["armor_pieces"]))
    return ("\n".join(output) + "\n").encode()
