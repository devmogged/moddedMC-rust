"""Translate literal food declarations into 26.3 consumable components and meat tags."""

import struct

from port_classfile import builder_call, constructor, initializers

FOOD = "net/minecraft/world/food/FoodProperties"
BUILDER = FOOD + "$Builder"
ITEM = "net/minecraft/world/item/Item"
EFFECT = "net/minecraft/world/effect/MobEffect"
EFFECT_INSTANCE = EFFECT + "Instance"
# Direct named vanilla fields with verified registry IDs; no legacy guesses.
NAMED_REMAINDERS = {"BOWL", "BUCKET", "GLASS_BOTTLE", "NAUTILUS_SHELL", "STICK", "TURTLE_SCUTE"}
# Vanilla fields in Mojang mappings and Forge 1.20.1 SRG mappings. Mod effect
# holders need a port of their own and must never fall through to these IDs.
EFFECT_IDS = {name: "minecraft:" + key for named, srg, key in (
    ("SLOW_FALLING", "f_19591_", "slow_falling"),
    ("MOVEMENT_SPEED", "f_19596_", "speed"),
    ("MOVEMENT_SLOWDOWN", "f_19597_", "slowness"),
    ("DIG_SPEED", "f_19598_", "haste"),
    ("DIG_SLOWDOWN", "f_19599_", "mining_fatigue"),
    ("DAMAGE_BOOST", "f_19600_", "strength"),
    ("JUMP", "f_19603_", "jump_boost"),
    ("CONFUSION", "f_19604_", "nausea"),
    ("REGENERATION", "f_19605_", "regeneration"),
    ("DAMAGE_RESISTANCE", "f_19606_", "resistance"),
    ("FIRE_RESISTANCE", "f_19607_", "fire_resistance"),
    ("WATER_BREATHING", "f_19608_", "water_breathing"),
    ("INVISIBILITY", "f_19609_", "invisibility"),
    ("BLINDNESS", "f_19610_", "blindness"),
    ("NIGHT_VISION", "f_19611_", "night_vision"),
    ("HUNGER", "f_19612_", "hunger"),
    ("WEAKNESS", "f_19613_", "weakness"),
    ("POISON", "f_19614_", "poison"),
    ("ABSORPTION", "f_19617_", "absorption"),
    ("GLOWING", "f_19619_", "glowing"),
    ("LUCK", "f_19621_", "luck"),
) for name in (named, srg)} | {
    # Only the named vanilla field is verified for this effect.
    "HEALTH_BOOST": "minecraft:health_boost",
}


def effect_instance(body, holders=None):
    if (len(body) not in (5, 6, 8) or body[:2] != [("NEW", EFFECT_INSTANCE), ("DUP",)]
            or body[2][0] != "GETSTATIC" or len(body[2]) != 4
            or body[2][3] not in {f"L{EFFECT};", "Lnet/minecraft/core/Holder;"}
            or any(op[0] != "INT" for op in body[3:-1])):
        raise ValueError("custom food effect")
    owner, name, descriptor = body[2][1:]
    if owner == EFFECT + "s":
        effect = EFFECT_IDS.get(name)
    else:
        effect = (holders or {}).get((owner, name, descriptor))
    if not effect:
        raise ValueError("custom food effect")
    args = [int(op[1]) for op in body[3:-1]]
    signature = {1: "I", 2: "II", 4: "IIZZ"}[len(args)]
    if body[-1] != ("INVOKESPECIAL", EFFECT_INSTANCE, "<init>", f"({body[2][3]}{signature})V"):
        raise ValueError("custom effect constructor")
    duration = args[0]
    amplifier = args[1] if len(args) >= 2 else 0
    ambient, visible = args[2:] if len(args) == 4 else (0, 1)
    if duration < 1 or not 0 <= amplifier <= 255 or ambient not in (0, 1) or visible not in (0, 1):
        raise ValueError("invalid food effect")
    return dict(id=effect, duration=duration, amplifier=amplifier,
                ambient=bool(ambient), show_particles=bool(visible), show_icon=bool(visible))


def effect_supplier(supplier, methods, holders):
    body = methods.get(supplier, [])
    if supplier[2] != f"()L{EFFECT_INSTANCE};" or body[-1:] != [("ARETURN",)]:
        raise ValueError("unresolved food effect supplier")
    body = body[:-1]
    if body and body[-1][0] == "INVOKESTATIC":
        # javac may emit a literal-only call to a same-class constructor helper.
        # Evaluate one call, with no control flow or computed arguments; pass the
        # substituted body back through the same strict effect/holder checks.
        target = body[-1][1:]
        args = body[:-1]
        if (len(target) != 3 or target[0] != supplier[0] or not 1 <= len(args) <= 4
                or target[2] != f"({'I' * len(args)})L{EFFECT_INSTANCE};"
                or any(len(op) != 2 or op[0] != "INT" for op in args)):
            raise ValueError("unresolved food effect helper")
        helper = methods.get(target, [])
        if helper[-1:] != [("ARETURN",)]:
            raise ValueError("unresolved food effect helper")
        loads = {(f"ILOAD_{slot}",): value for slot, value in enumerate(args)}
        loads.update({("ILOAD", str(slot)): value for slot, value in enumerate(args)})
        body = [loads.get(op, op) for op in helper[:-1]]
    return effect_instance(body, holders)


def food_effect(code, i, methods, holders=None):
    if code[i][0] == "SUPPLIER":
        effect = effect_supplier(code[i][1:], methods, holders)
        argument = "Ljava/util/function/Supplier;"
        i += 1
    else:
        end = next((j for j in range(i + 3, min(i + 8, len(code))) if code[j][0] == "INVOKESPECIAL"), None)
        if end is None:
            raise ValueError("incomplete food effect")
        effect = effect_instance(code[i:end + 1], holders)
        argument = f"L{EFFECT_INSTANCE};"
        i = end + 1
    if (i + 1 >= len(code) or code[i][0] != "FLOAT" or not 0 <= float(code[i][1]) <= 1
            or not builder_call(code[i + 1], BUILDER, {"effect", "m_38762_"}, argument + "F")):
        raise ValueError("custom food effect probability")
    return dict(type="apply_effects", probability=float(code[i][1]), effects=[effect]), i + 1


def named_remainder(op):
    # Legacy Forge 1.20.1 mapped Items.BUCKET, not a name heuristic.
    if op == ("GETSTATIC", ITEM + "s", "f_42446_", f"L{ITEM};"):
        return "minecraft:bucket"
    if (len(op) == 4 and op[:2] == ("GETSTATIC", ITEM + "s")
            and op[2] in NAMED_REMAINDERS and op[3] == f"L{ITEM};"):
        return "minecraft:" + op[2].lower()
    return None


def food_profile(nutrition, saturation, always, seconds, meat=False, effects=(), use_remainder=None):
    if not 0 <= nutrition <= 100 or not 0 <= saturation <= 20_000 or not 0 < seconds <= 30:
        raise ValueError("invalid food values")
    consumable = {"consume_seconds": seconds, "animation": "eat", "has_consume_particles": True}
    if effects:
        consumable["on_consume_effects"] = effects
    components = {"minecraft:food": {"nutrition": nutrition, "saturation": saturation, "can_always_eat": always},
                  "minecraft:consumable": consumable}
    if use_remainder:
        components["minecraft:use_remainder"] = {"id": use_remainder, "count": 1}
    return components, meat


def food(code, methods, holders=None):
    # The 1.21 record stores absolute saturation and a duration in seconds.
    if (len(code) == 9 and code[:2] == [("NEW", FOOD), ("DUP",)]
            and [op[0] for op in code[2:6]] == ["INT", "FLOAT", "INT", "FLOAT"]
            and code[4][1] in {"0", "1"} and code[6:] == [
                ("INVOKESTATIC", "java/util/Optional", "empty", "()Ljava/util/Optional;"),
                ("INVOKESTATIC", "java/util/List", "of", "()Ljava/util/List;"),
                ("INVOKESPECIAL", FOOD, "<init>", "(IFZFLjava/util/Optional;Ljava/util/List;)V")]):
        return food_profile(int(code[2][1]), float(code[3][1]), code[4][1] == "1", float(code[5][1]))
    # Mojang names and the corresponding 1.20.1 Forge SRG names.
    if code[:3] != constructor(BUILDER):
        raise ValueError("custom food factory")
    nutrition = modifier = None
    use_remainder = None
    fast = always = meat = False
    effects = []
    i = 3
    while i < len(code):
        op = code[i]
        if op[0] in {"INT", "FLOAT"} and i + 1 < len(code):
            i += 1
            if op[0] == "INT" and builder_call(code[i], BUILDER, {"nutrition", "m_38760_"}, "I"):
                nutrition = int(op[1])
            elif op[0] == "FLOAT" and builder_call(code[i], BUILDER, {"saturationModifier", "m_38758_"}, "F"):
                modifier = float(op[1])
            else:
                raise ValueError("custom food builder")
        elif op[0] == "SUPPLIER" or op == ("NEW", EFFECT_INSTANCE):
            effect, i = food_effect(code, i, methods, holders)
            effects.append(effect)
        elif builder_call(op, BUILDER, {"meat", "m_38757_"}):
            meat = True
        elif builder_call(op, BUILDER, {"alwaysEdible", "m_38765_"}):
            always = True
        elif builder_call(op, BUILDER, {"fast", "m_38766_"}):
            fast = True
        elif (i + 1 < len(code) and (target := named_remainder(op))
              and builder_call(code[i + 1], BUILDER, {"usingConvertsTo"}, "Lnet/minecraft/world/level/ItemLike;")):
            if use_remainder:
                raise ValueError("duplicate food conversion")
            use_remainder = target
            i += 1
        elif (op[:2] == ("INVOKEVIRTUAL", BUILDER) and op[2] in {"build", "m_38767_"}
              and op[3] == f"()L{FOOD};" and i == len(code) - 1):
            if nutrition is None or modifier is None:
                # The pinned 1.21.1 named builder leaves both fields at JVM
                # zero and build reads them directly. Do not apply that evidence
                # to a chain using the separately mapped older SRG operations.
                if any(len(step) == 4 and step[:2] == ("INVOKEVIRTUAL", BUILDER)
                       and step[2].startswith("m_") for step in code[3:]):
                    raise ValueError("invalid nutrition or saturation modifier")
                nutrition = 0 if nutrition is None else nutrition
                modifier = 0.0 if modifier is None else modifier
            if not 0 <= nutrition <= 100 or not 0 <= modifier <= 100:
                raise ValueError("invalid nutrition or saturation modifier")
            # Preserve Java float multiplication before formatting the generated literals.
            def f32(value):
                return struct.unpack(">f", struct.pack(">f", value))[0]

            return food_profile(nutrition, f32(nutrition * f32(modifier) * 2), always,
                                0.8 if fast else 1.6, meat, effects, use_remainder)
        else:
            raise ValueError("food effects or extra properties")
        i += 1
    raise ValueError("incomplete food builder")


def foods(methods, holders=None):
    values = {}
    for code in initializers(methods):
        start = 0
        for i, op in enumerate(code):
            if op[0] != "PUTSTATIC":
                continue
            if op[3] == f"L{FOOD};":
                try:
                    values[op[1:]] = food(code[start:i], methods, holders)
                except ValueError:
                    values[op[1:]] = None
            start = i + 1
    return values
