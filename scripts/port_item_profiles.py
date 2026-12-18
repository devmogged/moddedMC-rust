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
